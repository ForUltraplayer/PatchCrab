//! @file tests.rs
//! @brief 새로 설치하는 시험. 이 PC 안의 가짜 GitHub와 임시 폴더만 쓰고 실제 설치 파일은 실행하지 않음

use super::*;
use crate::detect::registry::RegistryRawEntry;
use crate::github::GitHubClient;
use crate::message::MessageCode;
use crate::model::{AppEntry, AppStatus, InstallerKind, InventorySnapshot, SignatureInfo, SignatureReasonCode, SignatureStatus};
use crate::state::ApiCache;
use crate::testing::{PLATFORM, exe_name, program, serve};
use crate::update::{FailureCode, HistoryOutcome, HistoryStore, RunControl, RunLock, UpdateRuntime};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::io::Write;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, body) in files {
        writer.start_file(*name, zip::write::SimpleFileOptions::default().unix_permissions(0o755)).unwrap();
        writer.write_all(body).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

/// 저장소 하나와 배포 파일 하나가 있는 가짜 GitHub, 그리고 빈 PC
struct Pc {
    dir: tempfile::TempDir,
    paths: AppPaths,
    client: GitHubClient,
    downloads: Arc<AtomicUsize>,
}

impl Pc {
    async fn new(file: &str, body: Vec<u8>, age_days: i64, digest: Option<String>) -> Self {
        let digest = digest.or_else(|| Some(hex::encode(Sha256::digest(&body)))).filter(|d| !d.is_empty());
        let downloads = Arc::new(AtomicUsize::new(0));
        let base = Arc::new(std::sync::OnceLock::<String>::new());
        let (count, own, file) = (downloads.clone(), base.clone(), file.to_string());
        let published = (Utc::now() - chrono::Duration::days(age_days)).to_rfc3339();
        let url = serve(move |path| {
            let base = own.get().cloned().unwrap_or_default();
            match path {
                "/repos/acme/sample" => (200, json!({"id": 7, "full_name": "acme/sample", "html_url": "https://github.com/acme/sample", "stargazers_count": 5,
                    "pushed_at": Utc::now().to_rfc3339()}).to_string().into_bytes()),
                "/repos/acme/sample/releases/latest" | "/repos/acme/sample/releases/tags/v1.1.0" | "/repos/acme/sample/releases/tags/v1.0.0" => {
                    let (tag, id) = match path.rsplit('/').next() {
                        Some("v1.1.0") => ("v1.1.0", 11),
                        Some("v1.0.0") => ("v1.0.0", 10),
                        _ => ("v1.2.0", 12),
                    };
                    (200, json!({"id": id, "tag_name": tag, "name": null, "published_at": published, "prerelease": false, "draft": false,
                    "html_url": format!("https://github.com/acme/sample/releases/tag/{tag}"), "body": null, "assets": [{"id": id * 10, "name": file, "size": body.len(),
                    "browser_download_url": format!("{base}/file"), "digest": digest.as_ref().map(|d| format!("sha256:{d}"))}]}).to_string().into_bytes())
                }
                "/repos/acme/sample/releases/assets/120" | "/repos/acme/sample/releases/assets/100" => (200, json!({"id": 120, "name": file, "size": body.len(),
                    "browser_download_url": format!("{base}/file"), "digest": digest.as_ref().map(|d| format!("sha256:{d}"))}).to_string().into_bytes()),
                "/file" => {
                    count.fetch_add(1, Ordering::Relaxed);
                    (200, body.clone())
                }
                _ => (404, b"{}".to_vec()),
            }
        })
        .await;
        base.set(url.clone()).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(dir.path().join("data"));
        let pc = Self { client: GitHubClient::with_base_url(url, None, ApiCache::default(), 0).unwrap(), dir, paths, downloads };
        pc.save(vec![]);
        pc
    }

    fn save(&self, apps: Vec<AppEntry>) {
        let snapshot: InventorySnapshot = serde_json::from_value(json!({"schema_version": SCHEMA_VERSION, "scanned_at": Utc::now().to_rfc3339(),
            "checked_at": null, "min_release_age_days": 3, "winget_error": null, "warnings": [], "apps": []})).unwrap();
        InventoryStore::new(self.paths.inventory_path()).save(&InventorySnapshot { apps, ..snapshot }).unwrap();
    }

    fn apps(&self) -> Vec<AppEntry> {
        InventoryStore::new(self.paths.inventory_path()).load().unwrap().unwrap().apps
    }

    fn target(&self) -> PathBuf {
        self.dir.path().join("Apps").join("Sample")
    }

    async fn plan(&self, options: InstallOptions) -> InstallPlan {
        self.plan_for("https://github.com/acme/sample", options).await
    }

    async fn plan_for(&self, target: &str, options: InstallOptions) -> InstallPlan {
        let target = RepoTarget::parse(target).unwrap();
        let options = InstallOptions { dir: options.dir.or(Some(self.target())), ..options };
        let looked = InspectOptions { form: options.form, asset: options.asset.clone(), expected_repo_id: options.expected_repo_id, ..Default::default() };
        let config = crate::load_config(&self.paths).unwrap();
        let found = inspect::inspect_with(&self.client, &config, &self.apps(), &target, &looked).await.unwrap();
        let plan = plan_from(found, &target, &options, &config);
        InstallPlanStore::new(&self.paths).save(&plan).unwrap();
        plan
    }

    async fn run(&self, plan: &InstallPlan, consent: InstallConsent, runtime: UpdateRuntime) -> InstallResult {
        let lock = RunLock::hold(&self.paths).unwrap();
        let runtime = UpdateRuntime {
            allow_insecure_localhost: true,
            github: Some(self.client.clone()),
            mock_running_as_admin: Some(false),
            read_signature: Some(Arc::new(|_| SignatureInfo { status: SignatureStatus::Unsigned, signer: None, reason_code: None })),
            settle_grace: Some(Duration::from_millis(400)),
            leftover_limit: Some(Duration::from_secs(5)),
            ..runtime
        };
        execute_install_plan_with_runtime(&lock, &self.paths, &plan.plan_id, consent, RunControl::default(), &runtime, None).await.unwrap()
    }

    fn left(&self) -> Vec<String> {
        let names = |dir: PathBuf| fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned());
        names(self.paths.downloads_staging_dir()).filter(|n| n != "partial").chain(names(self.dir.path().join("Apps"))).collect()
    }
}

const ALL: InstallConsent = InstallConsent { allow_recent: true, allow_unverified: true, allow_unsigned: true, allow_elevated: true, allow_system_changes: true };

#[tokio::test]
async fn a_portable_app_is_installed_registered_and_tracked() {
    let exe = exe_name("sample");
    let body = zip(&[(&format!("sample-1.2.0/{exe}"), &program(b"v1.2")), ("sample-1.2.0/readme.txt", b"hi")]);
    let pc = Pc::new(&format!("sample-1.2.0-{PLATFORM}.zip"), body, 30, None).await;
    let plan = pc.plan(InstallOptions { reason: Some("Compare  frame\ntimes".into()), ..Default::default() }).await;
    assert_eq!((plan.block_code, plan.form, plan.required_options.len()), (None, Some(InstallForm::Portable), 0));
    assert_eq!(plan.next_command, Some(format!("pcrab install acme/sample --plan {} --yes", plan.plan_id)));
    assert!(!pc.target().exists() && pc.downloads.load(Ordering::Relaxed) == 0, "계획만 만들 때는 아무것도 받지 않는다.");

    if cfg!(windows) {
        let asked = pc.run(&plan, InstallConsent::default(), UpdateRuntime::default()).await;
        assert_eq!((asked.outcome, asked.block_code), (HistoryOutcome::Failed, Some(InstallBlock::ConfirmationRequired)));
        assert_eq!(asked.required_options[0].option, "--allow-unsigned");
        assert!(pc.left().is_empty() && pc.apps().is_empty());
        assert!(!asked.next_command.unwrap().contains("--allow"), "확인하지 않은 옵션을 명령에 붙이지 않는다.");
    }

    let done = pc.run(&plan, ALL, UpdateRuntime::default()).await;
    assert_eq!(done.outcome, HistoryOutcome::Succeeded, "{}", done.reason);
    assert_eq!(pc.downloads.load(Ordering::Relaxed), 1, "승인한 뒤에는 받아 둔 파일을 쓴다.");
    assert_eq!(fs::read(pc.target().join(&exe)).unwrap(), program(b"v1.2"));
    assert_eq!(pc.left(), ["Sample"]);

    let apps = pc.apps();
    let app = &apps[0];
    assert_eq!((apps.len(), done.app_id.as_deref()), (1, Some(app.id.as_str())));
    assert_eq!((app.github.as_ref().unwrap().full_name.as_str(), app.status), ("acme/sample", AppStatus::UpToDate));
    assert_eq!(app.installed_version_display.as_deref(), Some("1.2.0"));
    let setup = app.setup.as_ref().unwrap();
    assert_eq!(setup.reason.as_deref(), Some("Compare frame times"));
    let installed = setup.installed.as_ref().unwrap();
    assert_eq!((installed.asset_pattern.as_str(), installed.tag.as_str()), (format!("sample-*-{PLATFORM}.zip").as_str(), "v1.2.0"));
    assert!(done.next_command.unwrap().starts_with(&format!("pcrab setup-log {}", app.id)));
    let history = HistoryStore::new(pc.paths.history_path()).load().unwrap();
    assert_eq!((history.len(), history[0].outcome, history[0].from_version.clone()), (1, HistoryOutcome::Succeeded, None));

    // 설정을 기록하면 목록에서 바로 보이고, 같은 계획을 다시 실행하지 않는다.
    let step = crate::setup::NewStep { text: "Set theme to dark".into(), source_url: Some("https://github.com/acme/sample#readme".into()), ..Default::default() };
    let (_, step) = crate::setup::record_step(&pc.paths, &app.id, step, false).unwrap();
    assert_eq!(pc.apps()[0].setup.as_ref().unwrap().steps, std::slice::from_ref(&step));
    crate::setup::remove_step(&pc.paths, &app.id, &step.id, false).unwrap();
    assert!(pc.apps()[0].setup.as_ref().unwrap().steps.is_empty());
    let again = pc.run(&plan, ALL, UpdateRuntime::default()).await;
    assert_eq!(again.block_code, Some(InstallBlock::AlreadyInstalled));
    assert_eq!(pc.plan(InstallOptions::default()).await.block_code, Some(InstallBlock::AlreadyInstalled));
}

const OLDER: &str = "https://github.com/acme/sample/releases/tag/v1.1.0";

/// 이전 릴리스를 골라 설치해도 그 버전을 최신으로 보이지 않는다. 지운 파일은 받지 않고, 다시 해 보라는 명령에는 고른 태그가 남는다.
#[tokio::test]
async fn an_older_release_is_not_shown_as_the_latest() {
    let body = zip(&[(&exe_name("sample"), &program(b"v1.1"))]);
    let pc = Pc::new(&format!("sample-{PLATFORM}.zip"), body, 30, None).await;
    let plan = pc.plan_for(OLDER, InstallOptions::default()).await;
    assert_eq!((plan.version.as_deref(), plan.requested_tag.as_deref()), (Some("1.1.0"), Some("v1.1.0")));
    assert_eq!((plan.repo_id, plan.release_id, plan.asset_id), (Some(7), Some(11), Some(110)));
    assert_eq!(plan.latest_release.as_ref().map(|r| r.tag_name.as_str()), Some("v1.2.0"));

    // 가짜 GitHub에는 이 번호의 파일이 없다.
    let removed = pc.run(&plan, ALL, UpdateRuntime::default()).await;
    assert_eq!((removed.block_code, removed.reason_i18n.code), (Some(InstallBlock::AssetChanged), MessageCode::InstallAssetReplaced));
    assert_eq!(removed.next_command.as_deref(), Some("pcrab inspect acme/sample --tag v1.1.0"));
    assert_eq!(pc.downloads.load(Ordering::Relaxed), 0);

    let same = InstallPlan { asset_id: Some(120), ..plan };
    InstallPlanStore::new(&pc.paths).save(&same).unwrap();
    let done = pc.run(&same, ALL, UpdateRuntime::default()).await;
    assert_eq!(done.outcome, HistoryOutcome::Succeeded, "{}", done.reason);
    let app = &pc.apps()[0];
    assert_eq!((app.installed_version_display.as_deref(), app.status), (Some("1.1.0"), AppStatus::Outdated));
    assert_eq!(app.github.as_ref().unwrap().repo_id, Some(7));
}

/// 고정한 프로그램은 업데이트하지 않고, 사용자가 이전 버전을 골라 확인한 때만 바꾼다. 바꾼 뒤에는 고정도 그 버전으로 옮긴다.
#[tokio::test]
async fn a_pinned_portable_app_moves_only_to_the_chosen_older_version() {
    use crate::model::PinState;
    use crate::update::runner::prepare_version_plan_with;
    use crate::update::{BlockCode, UpdateExecuteOptions, VersionRequest, execute_update_plan_with_runtime, prepare_update_plan_with_client};
    let body = zip(&[(&exe_name("sample"), &program(b"any"))]);
    let pc = Pc::new(&format!("sample-{PLATFORM}.zip"), body, 30, None).await;
    let plan = pc.plan(InstallOptions { pin: true, reason: Some("Newer builds drop my plugin".into()), ..Default::default() }).await;
    assert!(crate::load_config(&pc.paths).unwrap().pinned_versions.is_empty(), "계획만 만들 때는 고정하지 않는다.");
    let done = pc.run(&plan, ALL, UpdateRuntime::default()).await;
    assert_eq!(done.outcome, HistoryOutcome::Succeeded, "{}", done.reason);
    let id = done.app_id.unwrap();
    let pin = pc.apps()[0].pin.clone().unwrap();
    assert_eq!((pin.pin.tag.as_deref(), pin.pin.version.as_str(), pin.state, pin.matches), (Some("v1.2.0"), "1.2.0", PinState::Current, true));

    let quiet = UpdateRuntime {
        allow_insecure_localhost: true,
        github: Some(pc.client.clone()),
        mock_running_processes: Some(vec![]),
        mock_running_as_admin: Some(false),
        ..Default::default()
    };
    let none = std::collections::HashMap::new();
    let ordinary = prepare_update_plan_with_client(&pc.paths, std::slice::from_ref(&id), &none, Some(&pc.client), Some(&quiet)).await.unwrap();
    assert_eq!(ordinary.items[0].block_code, Some(BlockCode::Pinned));
    let ran = execute_update_plan_with_runtime(&pc.paths, &ordinary.plan_id, &UpdateExecuteOptions::default(), RunControl::default(), &quiet, None).await.unwrap();
    assert_eq!(ran.results[0].block_code, Some(BlockCode::Pinned));

    let choose = async |tag: &str| {
        let request = VersionRequest { tag: tag.into(), pin: false };
        prepare_version_plan_with(&pc.paths, &id, &request, &none, &pc.client, Some(&quiet)).await
    };
    let Err(crate::PatchCrabError::NotFound(missing)) = choose("1.0.0").await else { panic!("앞의 v를 저절로 붙이지 않는다.") };
    assert_eq!(missing.code, MessageCode::CautionTagSimilar);
    for tag in [r"..\..\..\..\evil\repo\releases\tags\v1.0", r"v1.0\..\..\latest"] {
        assert!(matches!(choose(tag).await, Err(crate::PatchCrabError::NotFound(m)) if m.code == MessageCode::CautionTagNotFound), "{tag}");
    }
    assert!(choose("v1.2.0").await.is_err(), "이미 설치된 버전이다.");
    let plan = choose("v1.0.0").await.unwrap();
    let item = &plan.items[0];
    let switch = item.switch.as_ref().unwrap();
    assert_eq!((item.block_code, item.from_version.as_deref(), item.to_version.as_deref()), (None, Some("1.2.0"), Some("v1.0.0")));
    assert_eq!((switch.downgrade, switch.cautions[0].code), (true, CautionCode::Downgrade));
    assert_eq!((item.repo_id, item.release_id, item.asset_id), (Some(7), Some(10), Some(100)));

    let run = async |allow_downgrade: bool| {
        let options = UpdateExecuteOptions { allow_downgrade, ..Default::default() };
        execute_update_plan_with_runtime(&pc.paths, &plan.plan_id, &options, RunControl::default(), &quiet, None).await.unwrap().results.remove(0)
    };
    assert_eq!(run(false).await.block_code, Some(BlockCode::Downgrade));
    let done = run(true).await;
    assert_eq!((done.outcome, done.can_rollback), (HistoryOutcome::Succeeded, true), "{}", done.reason);
    let app = &pc.apps()[0];
    let pin = app.pin.as_ref().unwrap();
    assert_eq!((app.status, app.release.as_ref().unwrap().tag_name.as_str()), (AppStatus::Outdated, "v1.2.0"));
    assert_eq!((pin.pin.tag.as_deref(), pin.state, pin.matches), (Some("v1.0.0"), PinState::UpdateAvailable, true));
    assert_eq!(pin.pin.reason.as_deref(), Some("Newer builds drop my plugin"));
    // 같은 계획은 설치된 버전이 달라져 다시 실행되지 않는다.
    assert_eq!(run(true).await.block_code, Some(BlockCode::PlanDrifted));
    let replaced = choose("v1.1.0").await.unwrap();
    let ran = execute_update_plan_with_runtime(&pc.paths, &replaced.plan_id, &UpdateExecuteOptions::default(), RunControl::default(), &quiet, None).await.unwrap();
    assert_eq!(ran.results[0].reason_i18n.as_ref().unwrap().code, MessageCode::InstallAssetReplaced);

    crate::unpin_app(&pc.paths, &id, false).unwrap();
    assert!(pc.apps()[0].pin.is_none());
}

/// 이전 버전으로 바꿨지만 버전을 확인하지 못해도 요청한 고정은 적용한다. 백업을 보관하지 않아도 확인할 때까지는 백업을 지우지 않는다.
#[tokio::test]
async fn an_unconfirmed_downgrade_is_still_pinned_and_keeps_its_backup() {
    use crate::update::runner::prepare_version_plan_with;
    use crate::update::{BlockCode, UpdateExecuteOptions, VersionRequest, backup, execute_update_plan_with_runtime, prepare_update_plan_with_client};
    let body = zip(&[(&exe_name("sample"), &program(b"any"))]);
    let pc = Pc::new(&format!("sample-{PLATFORM}.zip"), body, 30, None).await;
    let plan = pc.plan(InstallOptions::default()).await;
    let id = pc.run(&plan, ALL, UpdateRuntime::default()).await.app_id.unwrap();
    let mut config = crate::edit_config(&pc.paths, false).unwrap();
    config.keep_backups = false;
    config.write().unwrap();
    drop(config);

    let none = std::collections::HashMap::new();
    let runtime = UpdateRuntime {
        allow_insecure_localhost: true,
        github: Some(pc.client.clone()),
        mock_running_processes: Some(vec![]),
        mock_running_as_admin: Some(false),
        mock_reprobed_version: Some("1.2.0".into()),
        ..Default::default()
    };
    let request = VersionRequest { tag: "v1.0.0".into(), pin: true };
    let plan = prepare_version_plan_with(&pc.paths, &id, &request, &none, &pc.client, Some(&runtime)).await.unwrap();
    let options = UpdateExecuteOptions { allow_downgrade: true, ..Default::default() };
    let done = execute_update_plan_with_runtime(&pc.paths, &plan.plan_id, &options, RunControl::default(), &runtime, None).await.unwrap().results.remove(0);
    assert_eq!((done.outcome, done.can_rollback), (HistoryOutcome::NeedsVerification, false), "{}", done.reason);

    let pin = pc.apps()[0].pin.clone().unwrap();
    assert_eq!((pin.pin.tag.as_deref(), pin.pin.version.as_str(), pin.matches), (Some("v1.0.0"), "1.0.0", false));
    assert_eq!(crate::load_config(&pc.paths).unwrap().pinned_versions.len(), 1);
    let next = prepare_update_plan_with_client(&pc.paths, std::slice::from_ref(&id), &none, Some(&pc.client), Some(&runtime)).await.unwrap();
    assert_eq!(next.items[0].block_code, Some(BlockCode::Pinned), "다음 업데이트가 다시 최신 버전으로 바꾸지 않는다.");

    let left = || backup::list_active_backups_for_app(&pc.paths.backups_dir(), &id);
    let [kept] = &left()[..] else { panic!("{:?}", left()) };
    assert_eq!((Some(&kept.backup_id), kept.delete_after.as_deref()), (done.backup_id.as_ref(), Some("v1.0.0")));
    drop(RunLock::acquire(&pc.paths).await.unwrap());
    assert_eq!(left().len(), 1, "목록의 버전이 그대로이면 지우지 않는다.");
    let mut app = pc.apps().remove(0);
    app.installed_version_raw = Some("1.0.0".into());
    pc.save(vec![app]);
    drop(RunLock::acquire(&pc.paths).await.unwrap());
    assert_eq!(left().len(), 0);
}

/// 다른 번호의 저장소는 이름이 같아도 설치하지 않는다.
#[tokio::test]
async fn a_repo_other_than_the_chosen_one_is_refused() {
    let pc = Pc::new(&format!("sample-{PLATFORM}.zip"), zip(&[("a", b"x")]), 30, None).await;
    let plan = pc.plan(InstallOptions { expected_repo_id: Some(8), ..Default::default() }).await;
    assert_eq!((plan.block_code, plan.next_command.clone()), (Some(InstallBlock::RepoMismatch), None));
    assert_eq!(pc.run(&plan, ALL, UpdateRuntime::default()).await.block_code, Some(InstallBlock::RepoMismatch));
    assert_eq!(pc.plan(InstallOptions { expected_repo_id: Some(7), ..Default::default() }).await.block_code, None);
}

#[tokio::test]
async fn nothing_is_left_when_an_install_stops() {
    let good = || zip(&[(&exe_name("sample"), &program(b"x"))]);
    let name = format!("sample-1.2.0-{PLATFORM}.zip");

    let recent = Pc::new(&name, good(), 1, Some(String::new())).await;
    let plan = recent.plan(InstallOptions::default()).await;
    let needed: Vec<_> = plan.required_options.iter().map(|o| o.option.as_str()).collect();
    assert_eq!(needed, ["--allow-recent", "--allow-unverified"]);
    let stopped = recent.run(&plan, InstallConsent { allow_recent: true, ..Default::default() }, UpdateRuntime::default()).await;
    assert_eq!((stopped.block_code, stopped.required_options.len()), (Some(InstallBlock::ConfirmationRequired), 1));
    assert_eq!(recent.downloads.load(Ordering::Relaxed), 0);
    assert!(HistoryStore::new(recent.paths.history_path()).load().unwrap().is_empty());

    let tampered = Pc::new(&name, good(), 30, Some("b".repeat(64))).await;
    let result = tampered.run(&tampered.plan(InstallOptions::default()).await, ALL, UpdateRuntime::default()).await;
    assert_eq!((result.block_code, tampered.left()), (Some(InstallBlock::AssetChanged), vec![]));

    let empty = Pc::new(&name, zip(&[("readme.txt", b"only text")]), 30, None).await;
    let result = empty.run(&empty.plan(InstallOptions::default()).await, ALL, UpdateRuntime::default()).await;
    assert_eq!((result.block_code, empty.left()), (Some(InstallBlock::NoProgram), vec![]));

    let full = Pc::new(&name, good(), 30, None).await;
    let runtime = UpdateRuntime { free_disk: Some(Arc::new(|_| Some(1))), ..Default::default() };
    let result = full.run(&full.plan(InstallOptions::default()).await, ALL, runtime).await;
    assert_eq!((result.block_code, full.downloads.load(Ordering::Relaxed)), (Some(InstallBlock::DiskSpaceLow), 0));

    // 이미 쓰는 폴더에는 풀지 않는다. 계획을 만든 뒤에 생긴 파일도 지우지 않는다.
    fs::create_dir_all(full.target()).unwrap();
    let plan = full.plan(InstallOptions::default()).await;
    assert_eq!(plan.block_code, None, "비어 있는 폴더는 쓸 수 있다.");
    fs::write(full.target().join("mine.txt"), b"mine").unwrap();
    assert_eq!(full.plan(InstallOptions::default()).await.block_code, Some(InstallBlock::FolderNotEmpty));
    let result = full.run(&plan, ALL, UpdateRuntime::default()).await;
    assert_eq!((result.outcome, fs::read(full.target().join("mine.txt")).unwrap()), (HistoryOutcome::Failed, b"mine".to_vec()));
}

#[cfg(windows)]
#[tokio::test]
async fn an_untrusted_signature_needs_consent_and_a_broken_one_is_refused() {
    let pc = Pc::new("sample-1.2.0-win-x64.zip", zip(&[("sample.exe", b"MZ")]), 30, None).await;
    let plan = pc.plan(InstallOptions::default()).await;
    let signed = |reason| UpdateRuntime {
        read_signature: Some(Arc::new(move |_| SignatureInfo { status: SignatureStatus::Unchecked, signer: Some("Acme".into()), reason_code: Some(reason) })),
        ..Default::default()
    };
    let lock = RunLock::hold(&pc.paths).unwrap();
    let run = async |runtime: UpdateRuntime, consent| {
        let runtime = UpdateRuntime { allow_insecure_localhost: true, github: Some(pc.client.clone()), mock_running_as_admin: Some(false), ..runtime };
        execute_install_plan_with_runtime(&lock, &pc.paths, &plan.plan_id, consent, RunControl::default(), &runtime, None).await.unwrap()
    };
    let asked = run(signed(SignatureReasonCode::SignatureNotValid), InstallConsent::default()).await;
    assert_eq!(asked.required_options[0].message_i18n.code, MessageCode::ConfirmUntrusted);
    let refused = run(signed(SignatureReasonCode::VerifyError), ALL).await;
    assert_eq!((refused.block_code, pc.left()), (Some(InstallBlock::SignatureInvalid), vec![]));
}

#[cfg(windows)]
fn entry(name: &str, version: &str) -> RegistryRawEntry {
    RegistryRawEntry {
        arp_id: format!(r"ARP\User\X64\{name}"),
        subkey: name.into(),
        display_name: name.into(),
        display_version: Some(version.into()),
        publisher: Some("Acme".into()),
        install_location: Some(format!(r"C:\Apps\{name}")),
        install_date: None,
        executable_path: None,
        display_icon: None,
        installer_kind: InstallerKind::Exe,
        github_repo: None,
        github_owner: None,
        zone_github: None,
        site_origin: None,
    }
}

/// 설치 파일 대신 `script`를 실행한다. `done.txt`가 생기면 `new`가 등록된 것으로 한다.
#[cfg(windows)]
fn fake_installer(pc: &Pc, script: &str, new: Vec<RegistryRawEntry>) -> UpdateRuntime {
    let (command, done) = (pc.dir.path().join("installer.cmd"), pc.dir.path().join("done.txt"));
    fs::write(&command, format!("@echo off\r\n{script}\r\n")).unwrap();
    UpdateRuntime {
        mock_installer_command_override: Some(command.to_string_lossy().into()),
        read_registry: Some(Arc::new(move || {
            let old = entry("Other", "1.0");
            if done.exists() { [vec![old], new.clone()].concat() } else { vec![old] }
        })),
        installer_log_dir: Some(pc.dir.path().to_path_buf()),
        ..Default::default()
    }
}

#[cfg(windows)]
#[tokio::test]
async fn an_installer_is_registered_from_what_it_added() {
    let pc = Pc::new("Sample-1.2.0-setup.exe", b"MZ installer".to_vec(), 30, None).await;
    let plan = pc.plan(InstallOptions::default()).await;
    assert_eq!((plan.form, plan.target_dir.clone(), plan.elevation), (Some(InstallForm::Installer), None, Some(Elevation::Possible)));
    // 런타임을 함께 설치해도 이름이 맞는 쪽을 등록한다.
    let runtime = fake_installer(&pc, "echo x>\"%~dp0done.txt\"\r\nexit /b 0", vec![entry("Microsoft Runtime", "9"), entry("Sample 1.2.0", "1.2.0")]);
    let done = pc.run(&plan, ALL, runtime).await;
    assert_eq!((done.outcome, done.location.as_deref()), (HistoryOutcome::Succeeded, Some(r"C:\Apps\Sample 1.2.0")), "{}", done.reason);
    let apps = pc.apps();
    assert_eq!((apps.len(), apps[0].name.as_str(), apps[0].status), (1, "Sample 1.2.0", AppStatus::UpToDate));
    assert_eq!(apps[0].canonical_key, r"reg:arp\user\x64\sample 1.2.0");
    assert_eq!(pc.left(), Vec::<String>::new());
}

/// 이름이 다른 등록에는 저장소와 설치 기록을 연결하지 않는다. 하나뿐이어도 런타임이나 그사이 업데이트된 다른 프로그램일 수 있다.
#[cfg(windows)]
#[tokio::test]
async fn an_entry_that_may_be_another_app_is_not_linked() {
    let pc = Pc::new("Sample-1.2.0-setup.exe", b"MZ installer".to_vec(), 30, None).await;
    let plan = pc.plan(InstallOptions::default()).await;
    let run = "echo x>\"%~dp0done.txt\"\r\nexit /b 0";
    let other = |name: &str| RegistryRawEntry { publisher: Some("Someone".into()), ..entry(name, "3") };
    let helper = RegistryRawEntry { publisher: Some("Someone".into()), ..entry("Sample", "9") };
    for (new, shown) in [
        (vec![other("Microsoft Runtime")], "Microsoft Runtime"),
        (vec![other("Sampler Pro")], "Sampler Pro"),
        (vec![other("Runtime A"), other("Runtime B")], "Runtime A, Runtime B"),
        (vec![entry("Sample 1.2.0", "1.2.0"), helper], "Sample 1.2.0, Sample"),
    ] {
        let done = pc.run(&plan, ALL, fake_installer(&pc, run, new)).await;
        assert_eq!((done.outcome, done.reason_i18n.code, done.app_id), (HistoryOutcome::NeedsVerification, MessageCode::InstallEntryUnclear, None), "{shown}");
        assert!(done.reason.ends_with(shown), "{}", done.reason);
        assert!(pc.apps().is_empty() && crate::load_config(&pc.paths).unwrap().links.is_empty());
        fs::remove_file(pc.dir.path().join("done.txt")).unwrap();
    }
    // 이름의 일부만 같아도 게시자가 저장소의 주인이면 이 프로그램이다.
    let done = pc.run(&plan, ALL, fake_installer(&pc, run, vec![other("Runtime A"), entry("Acme Sample Desktop", "1.2.0")])).await;
    assert_eq!((done.outcome, pc.apps()[0].name.as_str()), (HistoryOutcome::Succeeded, "Acme Sample Desktop"), "{}", done.reason);
}

/// 설치 파일이 먼저 끝나도 뒤에서 설치하는 프로세스가 끝난 뒤의 등록을 읽는다.
#[cfg(windows)]
#[tokio::test]
async fn an_entry_is_not_settled_while_the_setup_is_still_working() {
    let pc = Pc::new("Sample-1.2.0-setup.exe", b"MZ installer".to_vec(), 30, None).await;
    let plan = pc.plan(InstallOptions::default()).await;
    let child = "start \"\" /b cmd /c \"ping -n 3 127.0.0.1 >nul & echo x>\"%~dp0final.txt\"\"\r\nping -n 2 127.0.0.1 >nul\r\nexit /b 0";
    let last = pc.dir.path().join("final.txt");
    let runtime = UpdateRuntime {
        read_registry: Some(Arc::new(move || vec![entry("Sample", if last.exists() { "1.2.0" } else { "0.1" })])),
        ..fake_installer(&pc, child, vec![])
    };
    let first = std::sync::atomic::AtomicBool::new(true);
    let read = runtime.read_registry.clone().unwrap();
    // 설치하기 전에는 등록이 없다.
    let runtime = UpdateRuntime { read_registry: Some(Arc::new(move || if first.swap(false, Ordering::Relaxed) { vec![] } else { read() })), ..runtime };
    let done = pc.run(&plan, ALL, runtime).await;
    assert_eq!((done.outcome, done.installed_version.as_deref()), (HistoryOutcome::Succeeded, Some("1.2.0")), "{}", done.reason);
}

/// `.deb`를 읽거나 모의 실행하는 동안 취소하면 apt로 아무것도 바꾸지 않는다.
#[cfg(not(windows))]
#[tokio::test]
async fn cancelling_while_a_deb_is_checked_never_starts_apt() {
    use crate::update::system::{Elevation, SystemRunner};
    for script in ["dpkg-deb", "apt-get"] {
        let arch = if std::env::consts::ARCH == "aarch64" { "arm64" } else { "amd64" };
        let deb = format!("sample\n1.2.0\n{arch}\n");
        let pc = Pc::new(&format!("sample_1.2.0_{arch}.deb"), deb.into_bytes(), 30, None).await;
        let plan = pc.plan(InstallOptions::default()).await;
        assert_eq!((plan.form, plan.block_code), (Some(InstallForm::Deb), None));
        let (root, control) = (pc.dir.path().join("distro"), RunControl::default());
        let shown = root.display();
        fs::create_dir_all(root.join("bin")).unwrap();
        let wait = format!("touch '{shown}/checking'; while [ ! -e '{shown}/cancelled' ]; do sleep 0.02; done\n");
        let bodies = [
            ("dpkg", format!("echo {arch}")),
            ("dpkg-deb", "for f in \"$@\"; do :; done; cat \"$f\"".to_string()),
            ("apt-get", format!("if [ \"$1\" = -s ]; then echo 'Inst sample (1.2.0 local-deb [{arch}])'; exit 0; fi\necho \"$*\" >> '{shown}/log'")),
        ];
        for (name, body) in bodies {
            crate::testing::write_script(&root.join("bin").join(name), &format!("#!/bin/sh\n{}{body}\n", if name == script { wait.as_str() } else { "" }));
        }
        let tools = crate::detect::system::Tools { bin: root.join("bin"), root: root.clone() };
        let runtime = UpdateRuntime {
            allow_insecure_localhost: true,
            github: Some(pc.client.clone()),
            mock_running_as_admin: Some(false),
            system: Some(SystemRunner { tools, elevation: Elevation::AlreadyRoot }),
            ..Default::default()
        };
        let (cancel, log) = (control.cancel.clone(), root.join("log"));
        let watch = std::thread::spawn(move || {
            // 확인하기 전에 설치가 끝나면 파일이 생기지 않으므로 끝없이 기다리지 않는다.
            let started = std::time::Instant::now();
            while !root.join("checking").exists() && started.elapsed() < Duration::from_secs(30) {
                std::thread::sleep(Duration::from_millis(10));
            }
            cancel.store(true, Ordering::Relaxed);
            fs::write(root.join("cancelled"), "").unwrap();
            root.join("checking").exists()
        });
        let lock = RunLock::hold(&pc.paths).unwrap();
        let done = execute_install_plan_with_runtime(&lock, &pc.paths, &plan.plan_id, ALL, control, &runtime, None).await.unwrap();
        assert!(watch.join().unwrap(), "{script} 실행 전에 끝남: {}", done.reason);
        assert_eq!((done.outcome, done.block_code), (HistoryOutcome::UserCancelled, Some(InstallBlock::UserCancelled)), "{script}: {}", done.reason);
        assert!(!log.exists() && pc.apps().is_empty(), "{script}");
    }
}

#[cfg(windows)]
#[tokio::test]
async fn a_failed_installer_says_why_and_registers_nothing() {
    let pc = Pc::new("Sample-1.2.0-setup.exe", b"MZ installer".to_vec(), 30, None).await;
    let plan = pc.plan(InstallOptions::default()).await;
    let script = ">\"%~dp0Sample_1.log\" echo Sample-1.2.0-setup.exe: Sample requires the .NET 11 Desktop Runtime ^(x64^)\r\nexit /b 1603";
    let failed = pc.run(&plan, ALL, fake_installer(&pc, script, vec![])).await;
    let failure = failed.failure.unwrap();
    assert_eq!((failed.outcome, failed.exit_code, failure.code), (HistoryOutcome::Failed, Some(1603), FailureCode::MissingComponent));
    assert_eq!(failure.component.as_deref(), Some(".NET 11 Desktop Runtime (x64)"));
    assert!(pc.apps().is_empty() && crate::load_config(&pc.paths).unwrap().setups.is_empty());

    let silent = pc.run(&plan, ALL, fake_installer(&pc, "exit /b 0", vec![])).await;
    assert_eq!((silent.outcome, silent.reason_i18n.code), (HistoryOutcome::NeedsVerification, MessageCode::InstallEntryNotFound));
    let cancelled = pc.run(&plan, ALL, fake_installer(&pc, "exit /b 1602", vec![])).await;
    assert_eq!((cancelled.outcome, cancelled.block_code), (HistoryOutcome::UserCancelled, Some(InstallBlock::UserCancelled)));
}

#[cfg(windows)]
#[tokio::test]
async fn an_installer_that_asks_for_rights_needs_consent_first() {
    let pc = Pc::new("Sample-1.2.0-setup.exe", b"MZ <requestedExecutionLevel level=\"requireAdministrator\"/>".to_vec(), 30, None).await;
    let plan = pc.plan(InstallOptions::default()).await;
    let runtime = fake_installer(&pc, "echo x>\"%~dp0ran.txt\"\r\nexit /b 0", vec![]);
    let asked = pc.run(&plan, InstallConsent { allow_elevated: false, ..ALL }, runtime).await;
    assert_eq!(asked.required_options.iter().map(|o| o.kind).collect::<Vec<_>>(), [ConsentKind::Elevated]);
    assert!(!pc.dir.path().join("ran.txt").exists());
    assert!(asked.next_command.unwrap().contains("--allow-unsigned"), "이미 받은 확인은 다시 적는다.");
}

/// 이름만으로는 무설치 프로그램처럼 보이는 설치 파일은 폴더에 넣지도 실행하지도 않는다. 설치 파일로 만든 계획을 확인받아야 실행하고 목록에 등록한다.
#[cfg(windows)]
#[tokio::test]
async fn a_program_file_that_is_an_installer_runs_only_after_an_installer_plan() {
    let (file, zip) = ("Sample-1.2.0-windows-x86-64.exe", "Sample-1.2.0-windows-x86-64.zip");
    let pc = Pc::new(file, b"MZ .text .wixburn installer".to_vec(), 30, None).await;
    let options = InstallOptions { asset: Some(file.into()), reason: Some("Share files at home".into()), pin: true, ..Default::default() };
    let mut plan = pc.plan(options.clone()).await;
    assert_eq!((plan.form, plan.target_dir.is_some(), plan.elevation), (Some(InstallForm::Portable), true, Some(Elevation::NotNeeded)));
    let files = &mut plan.release.as_mut().unwrap().assets;
    let other = crate::model::ReleaseAsset { name: zip.into(), ..files[0].clone() };
    files.push(other);
    InstallPlanStore::new(&pc.paths).save(&plan).unwrap();
    let runtime = || fake_installer(&pc, "echo x>\"%~dp0done.txt\"\r\nexit /b 0", vec![entry("Sample 1.2.0", "1.2.0")]);
    let ran = pc.dir.path().join("done.txt");

    // 다른 확인을 모두 받았어도 설치 파일을 실행하는 데 동의한 것은 아니다.
    let asked = pc.run(&plan, ALL, runtime()).await;
    assert_eq!((asked.outcome, asked.block_code), (HistoryOutcome::Failed, Some(InstallBlock::AssetIsInstaller)), "{}", asked.reason);
    assert!(!ran.exists() && pc.left().is_empty() && pc.apps().is_empty());
    assert!(HistoryStore::new(pc.paths.history_path()).load().unwrap().is_empty(), "아직 아무것도 하지 않았으므로 실패로 기록하지 않는다.");
    assert_eq!((asked.reason_i18n.code, asked.next_action_i18n.unwrap().code), (MessageCode::InstallFileIsInstaller, MessageCode::NextInstallAsInstaller));
    assert_eq!(asked.other_asset.as_deref(), Some(zip));
    let command = |options: &str, file| format!("pcrab install acme/sample --repo-id 7 --pin --reason 'Share files at home' {options} --asset {file}");
    let commands: Vec<_> = asked.next_steps.iter().filter_map(|s| s.command.clone()).collect();
    let dir = quoted(&pc.target().to_string_lossy());
    assert_eq!(commands, [command("--as installer", file), command(&format!("--dir {dir}"), zip)]);

    let plan = pc.plan(InstallOptions { form: Some(InstallForm::Installer), ..options }).await;
    let kind = plan.asset.as_ref().map(|a| a.kind);
    assert_eq!((plan.form, plan.target_dir.clone(), kind), (Some(InstallForm::Installer), None, Some(crate::update::asset::AssetKind::InstallerExe)));
    assert_eq!((plan.elevation, plan.block_code), (Some(Elevation::Possible), None));
    let asked = pc.run(&plan, InstallConsent::default(), runtime()).await;
    assert_eq!(asked.block_code, Some(InstallBlock::ConfirmationRequired));
    assert!(!ran.exists());

    let done = pc.run(&plan, ALL, runtime()).await;
    assert_eq!((done.outcome, ran.exists()), (HistoryOutcome::Succeeded, true), "{}", done.reason);
    assert_eq!(pc.downloads.load(Ordering::Relaxed), 1, "받아서 확인한 파일을 다시 받지 않는다.");
    let app = &pc.apps()[0];
    assert_eq!((app.name.as_str(), app.github.as_ref().unwrap().full_name.as_str(), app.pin.is_some()), ("Sample 1.2.0", "acme/sample", true));
    assert_eq!(app.canonical_key, r"reg:arp\user\x64\sample 1.2.0");
    let setup = app.setup.as_ref().unwrap();
    assert_eq!((setup.reason.as_deref(), setup.installed.as_ref().unwrap().kind.as_str()), (Some("Share files at home"), "githubinstaller"));
    assert!(!pc.target().exists());
}

#[cfg(windows)]
#[tokio::test]
async fn folder_names_avoid_reserved_words() {
    for (name, expected) in [("sample", "sample"), ("aux", "aux-app"), ("com1.tool", "com1.tool-app"), (".hidden", "hidden"), ("console", "console")] {
        assert_eq!(folder_name(name), expected);
    }
    let config = AppConfig::default();
    let blocked = |path: &str| check_folder(Path::new(path), &config).map(|b| b.0);
    assert_eq!(blocked(r"C:\"), Some(InstallBlock::FolderNotAllowed));
    assert_eq!(blocked(r"relative\path"), Some(InstallBlock::FolderNotAllowed));
    assert_eq!(blocked(r"C:\Windows\Sample"), Some(InstallBlock::FolderNotAllowed));
    assert_eq!(blocked(r"C:\Program Files"), Some(InstallBlock::FolderNotEmpty));
    assert!(InstallPlanStore::new(&AppPaths::from_root("x".into())).load("../config").is_err());
}
