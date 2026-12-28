//! @file tests.rs
//! @brief 자체 업데이트 시험. 이 PC 안의 가짜 GitHub와 임시 폴더만 쓰고 실행 중인 시험 파일이나 설치된 앱은 바꾸지 않음

use super::apply::start_installer_with;
use super::*;
use crate::install::InstallConsent;
use crate::message::MessageCode;
use crate::state::ApiCache;
use crate::testing::serve;
use crate::update::system::{Elevation, SystemRunner};
use crate::update::{HistoryOutcome, HistoryStore, RunControl, RunLock, RunningProcess};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::io::Write;
use std::sync::Mutex;
use std::sync::atomic::Ordering;

const NONE: InstallConsent = InstallConsent { allow_recent: false, allow_unverified: false, allow_unsigned: false, allow_elevated: false, allow_system_changes: false };

/// 시험에서는 파일의 내용이 곧 버전이다.
fn text_version(file: &Path) -> Option<String> {
    fs::read_to_string(file).ok()?.strip_prefix("PatchCrab ").map(Into::into)
}

fn portable_zip(app: &str) -> Vec<u8> {
    let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let files = [(product::app_file(), app), (format!("bin/{}", product::cli_file()), "new cli"), ("licenses/new.txt".into(), "new")];
    for (name, body) in files {
        writer.start_file(format!("PatchCrab/{name}"), zip::write::SimpleFileOptions::default()).unwrap();
        writer.write_all(body.as_bytes()).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

/// 릴리스에 무엇이 올라와 있는지
struct Release {
    version: &'static str,
    age_days: i64,
    body: Vec<u8>,
    /// `SHA256SUMS.txt`의 내용. 없으면 받을 파일의 실제 해시를 적는다.
    sums: Option<String>,
    has_sums: bool,
    has_file: bool,
    digest: Option<String>,
}

impl Release {
    fn new(body: Vec<u8>) -> Self {
        Self { version: "0.3.0", age_days: 30, body, sums: None, has_sums: true, has_file: true, digest: None }
    }
}

struct Pc {
    dir: tempfile::TempDir,
    paths: AppPaths,
    client: GitHubClient,
    host: OwnHost,
}

impl Pc {
    async fn new(form: OwnForm, release: Release) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Tools").join("PatchCrab");
        let app = root.join(product::app_file());
        let files = [(app.clone(), "PatchCrab 0.2.0"), (root.join("bin").join(product::cli_file()), "old cli"), (root.join("my-notes.txt"), "mine")];
        for (path, body) in &files {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, body).unwrap();
        }
        let location = if form == OwnForm::AppImage { app.clone() } else { root };
        let file = form.asset_name(release.version, "x64");
        let hash = hex::encode(Sha256::digest(&release.body));
        let sums = release.sums.unwrap_or_else(|| format!("{hash}  {file}\n{}  other.zip\n", "0".repeat(64)));
        let published = (Utc::now() - chrono::Duration::days(release.age_days)).to_rfc3339();
        let base = std::sync::Arc::new(std::sync::OnceLock::<String>::new());
        let own = base.clone();
        let (tag, digest, body) = (format!("v{}", release.version), release.digest, release.body);
        let url = serve(move |path| {
            let base = own.get().cloned().unwrap_or_default();
            let asset = |name: &str, size: usize, to: &str, digest: &Option<String>| json!({"name": name, "size": size,
                "browser_download_url": format!("{base}/{to}"), "digest": digest.as_ref().map(|d| format!("sha256:{d}"))});
            let assets: Vec<_> = [release.has_file.then(|| asset(&file, body.len(), "file", &digest)), release.has_sums.then(|| asset(CHECKSUM_FILE, sums.len(), "sums", &None))]
                .into_iter().flatten().collect();
            match path {
                "/repos/ForUltraplayer/PatchCrab" => (200, json!({"full_name": "ForUltraplayer/PatchCrab", "html_url": product::REPOSITORY}).to_string().into_bytes()),
                "/repos/ForUltraplayer/PatchCrab/releases/latest" => (200, json!({"tag_name": tag, "name": null, "published_at": published, "prerelease": false,
                    "draft": false, "html_url": format!("{}/releases/tag/{tag}", product::REPOSITORY), "body": null, "assets": assets}).to_string().into_bytes()),
                "/file" => (200, body.clone()),
                "/sums" => (200, sums.clone().into_bytes()),
                _ => (404, b"{}".to_vec()),
            }
        })
        .await;
        base.set(url.clone()).unwrap();
        let host = OwnHost {
            exe: Some(app),
            registered: Vec::new(),
            version: "0.2.0".into(),
            arch: "x64",
            read_version: text_version,
            fixed: Some(OwnInstall { form, location }),
        };
        let paths = AppPaths::from_root(dir.path().join("data"));
        Self { client: GitHubClient::with_base_url(url, None, ApiCache::default(), 0).unwrap(), dir, paths, host }
    }

    async fn plan(&self) -> SelfUpdatePlan {
        self.plan_with(&UpdateRuntime::default()).await
    }

    async fn plan_with(&self, runtime: &UpdateRuntime) -> SelfUpdatePlan {
        prepare_self_update_with(&self.paths, &self.client, &self.host, runtime).await.unwrap()
    }

    async fn run_with(&self, plan: &SelfUpdatePlan, consent: InstallConsent, control: RunControl, runtime: UpdateRuntime) -> SelfUpdateResult {
        let lock = RunLock::hold(&self.paths).unwrap();
        let runtime = UpdateRuntime {
            allow_insecure_localhost: true,
            mock_running_as_admin: Some(false),
            mock_running: runtime.mock_running.clone().or(Some(Vec::new())),
            ..runtime
        };
        execute_self_update_with(&lock, &self.paths, &plan.plan_id, consent, control, &self.host, &runtime, None).await.unwrap()
    }

    async fn run(&self, plan: &SelfUpdatePlan) -> SelfUpdateResult {
        self.run_with(plan, NONE, RunControl::default(), UpdateRuntime::default()).await
    }

    fn read(&self, file: &str) -> Option<String> {
        fs::read_to_string(self.dir.path().join("Tools").join("PatchCrab").join(file)).ok()
    }

    fn app(&self) -> String {
        self.read(&product::app_file()).unwrap()
    }

    fn is_unchanged(&self) -> bool {
        let cli = self.read(&format!("bin/{}", product::cli_file()));
        self.app() == "PatchCrab 0.2.0" && cli.as_deref() == Some("old cli") && self.read("licenses/new.txt").is_none()
    }

    fn settle(&self, version: &str) -> Option<SettledSelfUpdate> {
        settle(&self.paths, &OwnHost { version: version.into(), ..self.host.clone() })
    }

    fn history(&self) -> Vec<HistoryOutcome> {
        HistoryStore::new(self.paths.history_path()).load().unwrap().into_iter().map(|r| r.outcome).collect()
    }
}

#[test]
fn only_a_complete_installation_has_a_form() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("PatchCrab");
    let (app, cli) = (root.join(product::app_file()), root.join("bin").join(product::cli_file()));
    fs::create_dir_all(cli.parent().unwrap()).unwrap();
    let form = |exe: &Path, registered: &[PathBuf]| windows_install(exe, registered).map(|own| own.form);
    fs::write(&app, "x").unwrap();
    assert_eq!(form(&app, &[]), None, "CLI가 없으면 배포한 폴더가 아니다.");
    fs::write(&cli, "x").unwrap();
    assert_eq!(form(&app, &[]), Some(OwnForm::WindowsPortable));
    assert_eq!(windows_install(&cli, &[]).unwrap().location, root, "앱과 CLI는 같은 폴더를 가리킨다.");
    assert_eq!(form(&root.join("renamed.exe"), &[]), None);
    assert_eq!(form(&app, std::slice::from_ref(&root)), None, "등록만 있고 제거 프로그램이 없다.");
    fs::write(root.join("uninstall.exe"), "x").unwrap();
    assert_eq!(form(&app, std::slice::from_ref(&root)), Some(OwnForm::WindowsInstaller));
    assert_eq!(form(&app, &[dir.path().join("Elsewhere")]), None, "설치한 폴더를 복사한 것이다.");
}

/// `scripts/package.mjs`가 만들고 `docs/releasing.md`에 적은 이름과 같아야 새 버전의 파일을 찾는다.
#[test]
fn each_form_takes_the_file_the_release_script_makes() {
    let names = [OwnForm::WindowsInstaller, OwnForm::WindowsPortable, OwnForm::Deb, OwnForm::AppImage].map(|form| form.asset_name("0.3.0", "arm64"));
    assert_eq!(
        names,
        ["PatchCrab_0.3.0_windows_arm64-setup.exe", "PatchCrab_0.3.0_windows_arm64_portable.zip", "PatchCrab_0.3.0_linux_arm64.deb", "PatchCrab_0.3.0_linux_arm64.AppImage"]
    );
}

#[tokio::test]
async fn a_development_build_or_unknown_file_is_never_changed() {
    let mut pc = Pc::new(OwnForm::WindowsPortable, Release::new(portable_zip("PatchCrab 0.3.0"))).await;
    pc.host.fixed = None;
    let build = pc.dir.path().join("target").join("debug");
    ["deps", ".fingerprint"].iter().for_each(|name| fs::create_dir_all(build.join(name)).unwrap());
    for (exe, block) in [(build.join(product::app_file()), SelfUpdateBlock::DevelopmentBuild), (pc.dir.path().join("lonely.exe"), SelfUpdateBlock::UnknownInstall)] {
        fs::write(&exe, "x").unwrap();
        pc.host.exe = Some(exe);
        let plan = pc.plan().await;
        assert_eq!((plan.block_code, plan.update_available, plan.next_command.clone()), (Some(block), true, None));
        assert!(load_plan(&pc.paths, &plan.plan_id).is_err(), "막힌 계획은 실행할 수 없다.");
    }
    // 이 시험 파일도 cargo가 만든 것이라, 실제 정보로 확인해도 막힌다.
    assert!(matches!(OwnHost::current().install(&UpdateRuntime::default()).await, Err(SelfUpdateBlock::DevelopmentBuild | SelfUpdateBlock::UnknownInstall)));
}

#[tokio::test]
async fn a_release_without_one_agreed_hash_is_refused() {
    let zip = || portable_zip("PatchCrab 0.3.0");
    let other = Some("a".repeat(64));
    for (release, block) in [
        (Release { version: "0.2.0", ..Release::new(zip()) }, SelfUpdateBlock::UpToDate),
        (Release { version: "0.1.9", ..Release::new(zip()) }, SelfUpdateBlock::UpToDate),
        (Release { has_file: false, ..Release::new(zip()) }, SelfUpdateBlock::AssetMissing),
        (Release { has_sums: false, digest: other.clone(), ..Release::new(zip()) }, SelfUpdateBlock::ChecksumMissing),
        (Release { sums: other.clone(), ..Release::new(zip()) }, SelfUpdateBlock::ChecksumMissing),
        (Release { digest: other.clone(), ..Release::new(zip()) }, SelfUpdateBlock::ChecksumConflict),
    ] {
        let plan = Pc::new(OwnForm::WindowsPortable, release).await.plan().await;
        assert_eq!((plan.block_code, plan.asset), (Some(block), None));
        assert_eq!(plan.update_available, block != SelfUpdateBlock::UpToDate);
    }
}

#[tokio::test]
async fn a_portable_copy_replaces_itself_and_keeps_the_users_files() {
    let pc = Pc::new(OwnForm::WindowsPortable, Release::new(portable_zip("PatchCrab 0.3.0"))).await;
    let plan = pc.plan().await;
    assert_eq!((plan.block_code, plan.current_version.as_str(), plan.latest_version.as_deref()), (None, "0.2.0", Some("0.3.0")));
    assert_eq!(plan.next_command, Some(format!("pcrab self-update --plan {} --yes", plan.plan_id)));
    let done = pc.run(&plan).await;
    assert_eq!((done.outcome, done.restart_required, done.block_code), (SelfUpdateOutcome::Updated, true, None), "{}", done.reason);
    assert_eq!((pc.app().as_str(), pc.read("licenses/new.txt").as_deref(), pc.read("my-notes.txt").as_deref()), ("PatchCrab 0.3.0", Some("new"), Some("mine")));
    assert!(!pc.dir.path().join("Tools/PatchCrab/.patchcrab-update").exists());
    let settled = pc.settle("0.3.0").unwrap();
    assert!(settled.updated && pc.settle("0.3.0").is_none(), "결과는 한 번만 알린다.");
    assert_eq!(pc.history(), [HistoryOutcome::Succeeded]);
}

#[tokio::test]
async fn a_wrong_or_changed_file_leaves_everything_as_it_was() {
    let (wrong_version, not_ours) = (portable_zip("PatchCrab 0.2.5"), portable_zip("something else"));
    for body in [wrong_version, not_ours, b"not a zip".to_vec()] {
        let pc = Pc::new(OwnForm::WindowsPortable, Release::new(body)).await;
        let done = pc.run(&pc.plan().await).await;
        assert_eq!((done.outcome, done.block_code), (SelfUpdateOutcome::Failed, Some(SelfUpdateBlock::WrongFile)));
        assert!(pc.is_unchanged() && !pc.dir.path().join("Tools/PatchCrab/.patchcrab-update").exists());
    }
    let zip = portable_zip("PatchCrab 0.3.0");
    let sums = format!("{}  {}\n", "b".repeat(64), OwnForm::WindowsPortable.asset_name("0.3.0", "x64"));
    let pc = Pc::new(OwnForm::WindowsPortable, Release { sums: Some(sums), ..Release::new(zip) }).await;
    let done = pc.run(&pc.plan().await).await;
    assert_eq!((done.outcome, done.block_code), (SelfUpdateOutcome::Failed, Some(SelfUpdateBlock::AssetChanged)));
    assert!(pc.is_unchanged());
    assert_eq!(pc.history(), [HistoryOutcome::Failed]);
}

/// 다른 프로그램이 파일을 잡고 있어 하나라도 바꾸지 못하면 이미 바꾼 파일도 되돌린다.
#[cfg(windows)]
#[tokio::test]
async fn a_locked_file_restores_the_previous_version() {
    use std::os::windows::fs::OpenOptionsExt;
    let pc = Pc::new(OwnForm::WindowsPortable, Release::new(portable_zip("PatchCrab 0.3.0"))).await;
    let plan = pc.plan().await;
    let app = pc.host.exe.clone().unwrap();
    // 1은 다른 프로그램이 읽는 것만 허용한다. 앱의 실행 파일은 마지막에 바꾸므로 CLI와 고지는 이미 바뀐 뒤이다.
    let held = fs::File::options().read(true).share_mode(1).open(&app).unwrap();
    let done = pc.run(&plan).await;
    drop(held);
    assert_eq!(done.outcome, SelfUpdateOutcome::Failed);
    assert!(pc.is_unchanged(), "{}", done.reason);
    assert!(pc.settle("0.2.0").is_none());
}

#[tokio::test]
async fn recent_releases_and_cancelling_stop_before_any_change() {
    let pc = Pc::new(OwnForm::WindowsPortable, Release { age_days: 0, ..Release::new(portable_zip("PatchCrab 0.3.0")) }).await;
    let plan = pc.plan().await;
    assert!(plan.is_recent && plan.required_options[0].option == "--allow-recent");
    let asked = pc.run(&plan).await;
    assert_eq!((asked.block_code, asked.required_options.len()), (Some(SelfUpdateBlock::ConfirmationRequired), 1));
    let control = RunControl::default();
    control.cancel.store(true, Ordering::Relaxed);
    let recent = InstallConsent { allow_recent: true, ..NONE };
    let cancelled = pc.run_with(&plan, recent, control, UpdateRuntime::default()).await;
    assert_eq!((cancelled.outcome, cancelled.block_code), (SelfUpdateOutcome::UserCancelled, Some(SelfUpdateBlock::UserCancelled)));
    assert!(pc.is_unchanged() && pc.history().is_empty());
    let done = pc.run_with(&plan, recent, RunControl::default(), UpdateRuntime::default()).await;
    assert_eq!(done.outcome, SelfUpdateOutcome::Updated, "{}", done.reason);
}

#[tokio::test]
async fn an_app_image_keeps_its_name_and_neighbours() {
    let pc = Pc::new(OwnForm::AppImage, Release::new(b"PatchCrab 0.3.0".to_vec())).await;
    let done = pc.run(&pc.plan().await).await;
    assert_eq!(done.outcome, SelfUpdateOutcome::Updated, "{}", done.reason);
    assert_eq!((pc.app().as_str(), pc.read("my-notes.txt").as_deref()), ("PatchCrab 0.3.0", Some("mine")));
    let pc = Pc::new(OwnForm::AppImage, Release::new(b"another program".to_vec())).await;
    let refused = pc.run(&pc.plan().await).await;
    assert!(refused.block_code == Some(SelfUpdateBlock::WrongFile) && pc.is_unchanged());
}

#[test]
fn only_the_own_package_makes_it_a_deb() {
    for own in ["patch-crab: /usr/bin/pcrab\n", "patch-crab:arm64: /usr/bin/pcrab\n", "diversion by other from: /usr/bin/pcrab\npatch-crab: /usr/bin/pcrab\n"] {
        assert!(is_own_package(own), "{own}");
    }
    for other in ["", "patch-crab-tools: /usr/bin/pcrab\n", "other: /opt/patch-crab: /usr/bin/pcrab\n", "dpkg-query: no path found matching pattern /usr/bin/pcrab\n"] {
        assert!(!is_own_package(other), "{other}");
    }
}

/// apt와 dpkg가 없는 PC에서도 계획은 세우고, 받은 파일을 읽지 못하면 설치하지 않는다.
#[tokio::test]
async fn a_deb_copy_plans_its_own_package_and_refuses_what_it_cannot_read() {
    let pc = Pc::new(OwnForm::Deb, Release::new(b"deb".to_vec())).await;
    let plan = pc.plan().await;
    assert_eq!((plan.block_code, plan.asset.as_ref().unwrap().name.as_str()), (None, "PatchCrab_0.3.0_linux_x64.deb"));
    let tools = crate::detect::system::Tools { bin: pc.dir.path().join("no-tools"), root: pc.dir.path().into() };
    let system = Some(SystemRunner { tools, elevation: Elevation::AlreadyRoot });
    let done = pc.run_with(&plan, NONE, RunControl::default(), UpdateRuntime { system, ..Default::default() }).await;
    assert_eq!((done.outcome, done.block_code), (SelfUpdateOutcome::Failed, Some(SelfUpdateBlock::WrongFile)), "{}", done.reason);
    assert_eq!(done.reason_i18n.code, MessageCode::ResultDebUnreadable);
    assert!(pc.is_unchanged() && pc.history() == [HistoryOutcome::Failed]);

    for (release, block) in [
        (Release { has_file: false, ..Release::new(b"deb".to_vec()) }, SelfUpdateBlock::AssetMissing),
        (Release { has_sums: false, ..Release::new(b"deb".to_vec()) }, SelfUpdateBlock::ChecksumMissing),
    ] {
        assert_eq!(Pc::new(OwnForm::Deb, release).await.plan().await.block_code, Some(block));
    }
}

/// 가짜 `dpkg` · `apt` 명령으로 확인하는 `.deb`의 자체 업데이트. 시험용 `.deb`는 이름, 버전, CPU를 한 줄씩 적은 파일이다.
#[cfg(not(windows))]
mod deb {
    use super::*;

    const DPKG_QUERY: &str = r#"case "$1" in --search) echo "$(cat "$D/owner"): $2";; --show) cat "$D/version";; esac"#;
    const DPKG_DEB: &str = r#"for f in "$@"; do :; done; cat "$f""#;
    /// 모의 실행은 `sim`을 출력하고, 실제 실행은 인자를 적은 뒤 `act`를 실행한다.
    const APT_GET: &str = r#"if [ "$1" = -s ]; then cat "$D/sim"; exit 0; fi
printf '%s\n' "$*" >> "$D/log"
. "$D/act""#;
    const OWN: &str = "Inst patch-crab [0.2.0] (0.3.0 local-deb [amd64])\n";

    async fn pc(deb: &str) -> (Pc, UpdateRuntime) {
        let mut pc = Pc::new(OwnForm::Deb, Release::new(deb.into())).await;
        pc.host.fixed = None;
        let root = pc.dir.path().join("distro");
        fs::create_dir_all(root.join("bin")).unwrap();
        for (name, body) in [("dpkg-query", DPKG_QUERY), ("dpkg-deb", DPKG_DEB), ("apt-get", APT_GET)] {
            crate::testing::write_script(&root.join("bin").join(name), &format!("#!/bin/sh\nD='{}'\n{body}\n", root.display()));
        }
        for (name, text) in [("owner", "patch-crab"), ("version", "0.2.0"), ("sim", OWN), ("act", "printf 0.3.0 > \"$D/version\"")] {
            fs::write(root.join(name), text).unwrap();
        }
        let tools = crate::detect::system::Tools { bin: root.join("bin"), root };
        let system = Some(SystemRunner { tools, elevation: Elevation::AlreadyRoot });
        (pc, UpdateRuntime { system, ..Default::default() })
    }

    fn write(pc: &Pc, name: &str, text: &str) {
        fs::write(pc.dir.path().join("distro").join(name), text).unwrap();
    }

    /// 실제로 실행한 apt 명령
    fn log(pc: &Pc) -> Vec<String> {
        fs::read_to_string(pc.dir.path().join("distro/log")).unwrap_or_default().lines().map(Into::into).collect()
    }

    #[tokio::test]
    async fn installs_the_checked_package_with_apt() {
        let (pc, runtime) = pc("patch-crab\n0.3.0\namd64\n").await;
        let plan = pc.plan_with(&runtime).await;
        assert_eq!((plan.form, plan.block_code, plan.location.as_deref()), (Some(OwnForm::Deb), None, pc.host.exe.as_deref().and_then(Path::to_str)));
        let done = pc.run_with(&plan, NONE, RunControl::default(), runtime).await;
        assert_eq!((done.outcome, done.restart_required), (SelfUpdateOutcome::Updated, true), "{}", done.reason);
        let log = log(&pc);
        assert!(log.len() == 1 && log[0].starts_with("install -y ") && log[0].contains("--no-remove") && log[0].ends_with("PatchCrab_0.3.0_linux_x64.deb"), "{log:?}");
        assert!(pc.settle("0.3.0").unwrap().updated);
        assert_eq!(pc.history(), [HistoryOutcome::Succeeded]);
    }

    #[tokio::test]
    async fn a_file_of_another_package_has_no_form() {
        let (pc, runtime) = pc("patch-crab\n0.3.0\namd64\n").await;
        let plan = pc.plan_with(&runtime).await;
        write(&pc, "owner", "someone-else");
        assert_eq!(pc.plan_with(&runtime).await.block_code, Some(SelfUpdateBlock::UnknownInstall));
        let done = pc.run_with(&plan, NONE, RunControl::default(), runtime).await;
        assert_eq!((done.block_code, log(&pc)), (Some(SelfUpdateBlock::UnknownInstall), vec![]), "계획한 뒤 설치 형태가 바뀌었다.");
    }

    #[tokio::test]
    async fn refuses_a_package_with_another_name_or_version() {
        for deb in ["other-tool\n0.3.0\namd64\n", "patch-crab\n0.2.5\namd64\n", "not a package"] {
            let (pc, runtime) = pc(deb).await;
            let plan = pc.plan_with(&runtime).await;
            let done = pc.run_with(&plan, NONE, RunControl::default(), runtime).await;
            assert_eq!((done.outcome, done.block_code, log(&pc)), (SelfUpdateOutcome::Failed, Some(SelfUpdateBlock::WrongFile), vec![]), "{deb}");
        }
    }

    #[tokio::test]
    async fn asks_before_apt_changes_other_packages_and_never_removes_itself() {
        let (pc, runtime) = pc("patch-crab\n0.3.0\namd64\n").await;
        let plan = pc.plan_with(&runtime).await;
        write(&pc, "sim", &format!("Remv old-lib [1.0]\n{OWN}"));
        let asked = pc.run_with(&plan, NONE, RunControl::default(), runtime.clone()).await;
        assert_eq!((asked.block_code, asked.required_options[0].option.as_str()), (Some(SelfUpdateBlock::ConfirmationRequired), "--allow-system-changes"));
        assert!(asked.required_options[0].message.contains("old-lib") && log(&pc).is_empty() && pc.history().is_empty());

        let allowed = InstallConsent { allow_system_changes: true, ..NONE };
        write(&pc, "sim", "Remv patch-crab [0.2.0]\n");
        let refused = pc.run_with(&plan, allowed, RunControl::default(), runtime.clone()).await;
        assert_eq!((refused.block_code, log(&pc)), (Some(SelfUpdateBlock::SystemConflict), vec![]), "{}", refused.reason);

        write(&pc, "sim", &format!("Remv old-lib [1.0]\n{OWN}"));
        let done = pc.run_with(&plan, allowed, RunControl::default(), runtime).await;
        assert_eq!(done.outcome, SelfUpdateOutcome::Updated, "{}", done.reason);
        assert!(!log(&pc)[0].contains("--no-remove"));
    }

    #[tokio::test]
    async fn only_the_registered_version_counts_as_updated() {
        for act in ["exit 0", "echo 'E: Sub-process /usr/bin/dpkg returned an error code (1)' >&2; exit 100"] {
            let (pc, runtime) = pc("patch-crab\n0.3.0\namd64\n").await;
            let plan = pc.plan_with(&runtime).await;
            write(&pc, "act", act);
            let done = pc.run_with(&plan, NONE, RunControl::default(), runtime).await;
            assert_eq!((done.outcome, log(&pc).len()), (SelfUpdateOutcome::Failed, 1), "{act}");
            assert!(pc.settle("0.2.0").is_none() && pc.history() == [HistoryOutcome::Failed]);
        }
    }
}

/// 설치 파일은 실행하지 않는다. 무엇을 어떤 인자로 시작하려 했는지만 확인한다.
#[tokio::test]
async fn an_installed_copy_hands_over_to_the_checked_setup() {
    let pc = Pc::new(OwnForm::WindowsInstaller, Release::new(b"setup".to_vec())).await;
    let plan = pc.plan().await;
    let other = RunningProcess { pid: 1, name: product::cli_file(), ..Default::default() };
    let busy = pc.run_with(&plan, NONE, RunControl::default(), UpdateRuntime { mock_running: Some(vec![other]), ..Default::default() }).await;
    assert_eq!(busy.block_code, Some(SelfUpdateBlock::AppRunning));

    let ready = pc.run(&plan).await;
    assert_eq!((ready.outcome, ready.restart_required), (SelfUpdateOutcome::ReadyToInstall, false), "{}", ready.reason);
    assert!(pc.is_unchanged() && pc.history().is_empty(), "받아서 확인만 했다.");
    let calls = Mutex::new(Vec::new());
    let launch = |file: &Path, args: &str| {
        calls.lock().unwrap().push((file.to_path_buf(), args.to_string()));
        true
    };
    let held = RunLock::hold(&pc.paths).unwrap();
    assert!(start_installer_with(&pc.paths, true, &launch).is_err(), "잠금이 남아 있으면 설치 파일이 설치하지 않고 끝난다.");
    drop(held);
    assert!(start_installer_with(&pc.paths, true, &launch).unwrap());
    assert!(!start_installer_with(&pc.paths, true, &launch).unwrap(), "두 번 시작하지 않는다.");
    let calls = calls.into_inner().unwrap();
    assert_eq!((calls.len(), calls[0].1.as_str()), (1, "/P /UPDATE /R"));
    assert_eq!(fs::read(&calls[0].0).unwrap(), b"setup");

    assert!(pc.settle("0.2.0").is_none(), "아직 설치하는 중일 수 있다.");
    assert!(pc.settle("0.3.0").unwrap().updated);
    assert!(!calls[0].0.exists(), "끝난 설치 파일은 지운다.");
    assert_eq!(pc.history(), [HistoryOutcome::Succeeded]);
}

#[tokio::test]
async fn a_setup_changed_after_the_check_is_not_run() {
    let pc = Pc::new(OwnForm::WindowsInstaller, Release::new(b"setup".to_vec())).await;
    pc.run(&pc.plan().await).await;
    let text = fs::read_to_string(pc.paths.self_update_path()).unwrap();
    let setup: serde_json::Value = serde_json::from_str(&text).unwrap();
    fs::write(setup["setup"]["path"].as_str().unwrap(), "changed").unwrap();
    assert!(start_installer_with(&pc.paths, false, &|_, _| panic!("실행하면 안 된다.")).is_err());
    assert!(pc.settle("0.2.0").is_none());
}

#[tokio::test]
async fn an_installer_that_never_finished_is_reported_later() {
    let pc = Pc::new(OwnForm::WindowsInstaller, Release::new(b"setup".to_vec())).await;
    pc.run(&pc.plan().await).await;
    assert!(start_installer_with(&pc.paths, false, &|_, args| args == "/P /UPDATE").unwrap());
    let path = pc.paths.self_update_path();
    let mut record: serde_json::Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    record["at"] = json!((Utc::now() - chrono::Duration::minutes(11)).to_rfc3339());
    fs::write(&path, record.to_string()).unwrap();
    let settled = pc.settle("0.2.0").unwrap();
    assert!(!settled.updated && !path.exists());
    assert_eq!(pc.history(), [HistoryOutcome::NeedsVerification]);
}
