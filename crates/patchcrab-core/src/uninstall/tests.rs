//! @file tests.rs
//! @brief 삭제 계획 · 실행 시험(임시 폴더와 가짜 제거 프로그램만 사용)

use super::*;
use crate::ConfigStore;
use crate::detect::merge::merge_sources;
use crate::detect::portable::PortableRawEntry;
use crate::detect::registry::{RegistryRawEntry, UninstallInfo};
use crate::detect::tool_command::new_info;
use crate::model::{InstallerKind, PackageOrigin};
use std::collections::HashMap;
#[cfg(windows)]
use std::io::Write;

struct Sandbox {
    dir: tempfile::TempDir,
    paths: AppPaths,
}

impl Sandbox {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(dir.path().join("data"));
        Self { dir, paths }
    }

    fn file(&self, relative: &str, content: &[u8]) -> PathBuf {
        let path = self.dir.path().join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, content).unwrap();
        path
    }

    fn save(&self, apps: Vec<AppEntry>) {
        let snapshot: InventorySnapshot = serde_json::from_value(serde_json::json!({
            "schema_version": SCHEMA_VERSION, "scanned_at": "2026-12-26T00:00:00Z", "checked_at": null,
            "min_release_age_days": 3, "winget_error": null, "warnings": [], "apps": apps
        }))
        .unwrap();
        InventoryStore::new(self.paths.inventory_path()).save(&snapshot).unwrap();
    }

    #[cfg(windows)]
    fn listed(&self) -> Vec<String> {
        let snapshot = InventoryStore::new(self.paths.inventory_path()).load().unwrap().unwrap();
        snapshot.apps.into_iter().map(|a| a.name).collect()
    }

    fn history(&self) -> Vec<HistoryOutcome> {
        let entries = HistoryStore::new(self.paths.history_path()).load().unwrap();
        entries.into_iter().map(|e| e.outcome).collect()
    }
}

fn portable(name: &str, exe: &Path, folder: Option<&Path>) -> AppEntry {
    let raw = PortableRawEntry {
        name: name.into(),
        id_seed_name: None,
        version: Some("1.0".into()),
        publisher: None,
        install_location: folder.map(|f| f.to_string_lossy().into_owned()),
        executable_path: exe.to_string_lossy().into_owned(),
        github_zone: None,
        update_repo: None,
        downloads_origin: None,
        site_origin: None,
        manual_registered: false,
        downloads_file: None,
    };
    merge_sources(vec![], vec![], vec![raw], &HashMap::new(), &AppConfig::default()).remove(0)
}

fn registered(name: &str) -> AppEntry {
    let reg = RegistryRawEntry {
        arp_id: r"ARP\User\X64\PatchCrabTestSample".into(),
        subkey: "PatchCrabTestSample".into(),
        display_name: name.into(),
        display_version: Some("1.0".into()),
        publisher: Some("Acme".into()),
        install_location: None,
        install_date: None,
        executable_path: None,
        display_icon: None,
        installer_kind: InstallerKind::Exe,
        github_repo: None,
        github_owner: None,
        zone_github: None,
        site_origin: None,
    };
    merge_sources(vec![reg], vec![], vec![], &HashMap::new(), &AppConfig::default()).remove(0)
}

fn idle() -> UninstallRuntime {
    UninstallRuntime {
        running_processes: Some(Vec::new()),
        hide_window: true,
        ..UninstallRuntime::default()
    }
}

fn block(sandbox: &Sandbox, app: AppEntry, others: Vec<AppEntry>) -> Option<UninstallBlock> {
    let id = app.id.clone();
    sandbox.save(std::iter::once(app).chain(others).collect());
    prepare_uninstall_with(&sandbox.paths, &id, &idle()).unwrap().block_code
}

#[cfg(windows)]
#[test]
fn splits_registered_commands_into_program_and_arguments() {
    let sandbox = Sandbox::new();
    let exe = sandbox.file("Sample App/unins 000.exe", b"");
    let shown = exe.to_string_lossy();
    let split = |raw: &str| split_command(raw).map(|(p, a)| (p, a));
    assert_eq!(split(&format!("\"{shown}\" /S _?=x")), Some((exe.clone(), "/S _?=x".into())));
    assert_eq!(split(&format!("{shown} --remove now")), Some((exe.clone(), "--remove now".into())));
    assert_eq!(split(&shown), Some((exe.clone(), String::new())));
    assert_eq!(
        split("rundll32.exe sample.dll,Remove"),
        Some((system32("rundll32.exe"), "sample.dll,Remove".into()))
    );
    for missing in [r"C:\nope\unins.exe /S", "", "\"", r"..\unins.exe", "unknown-sample.exe", "C:\\nope\\notes.txt"] {
        assert_eq!(split(missing), None, "{missing}");
    }
    assert!(expand_env(r"%SystemRoot%\x 100% %nope%").ends_with(r"\x 100% %nope%"));
}

#[test]
fn reads_product_code_only_for_windows_installer() {
    let code = "{01234567-89AB-CDEF-0123-456789ABCDEF}";
    let info = |command: &str, subkey: &str, windows_installer| UninstallInfo {
        subkey: subkey.into(),
        uninstall_string: Some(command.into()),
        windows_installer,
        no_remove: false,
    };
    // 등록된 명령이 변경 화면(`/I`)이어도 제거로 실행한다.
    assert_eq!(info(&format!("MsiExec.exe /I{code}"), "x", false).msi_product_code().as_deref(), Some(code));
    assert_eq!(info("", code, true).msi_product_code().as_deref(), Some(code));
    assert_eq!(info(r"C:\App\unins.exe", code, false).msi_product_code(), None);
    assert_eq!(info("MsiExec.exe /X\"&calc\"", "x", true).msi_product_code(), None);
}

#[test]
fn moves_only_the_file_or_a_folder_that_belongs_to_the_program() {
    let sandbox = Sandbox::new();
    let root_exe = sandbox.file("Tools/single.exe", b"12345");
    sandbox.file("Tools/other.txt", b"keep");
    let exe = sandbox.file("Tools/Sample/bin/sample.exe", b"123");
    sandbox.file("Tools/Sample/config.ini", b"12");
    let tools = sandbox.dir.path().join("Tools");
    let folder = tools.join("Sample");

    let single = portable("single", &root_exe, None);
    let sample = portable("Sample", &exe, Some(&folder));
    let (single_id, sample_id) = (single.id.clone(), sample.id.clone());
    sandbox.save(vec![single, sample]);
    let plan = |id: &str| prepare_uninstall_with(&sandbox.paths, id, &idle()).unwrap();
    let one = plan(&single_id);
    assert_eq!(one.target_path.as_deref(), root_exe.to_str());
    assert_eq!((one.file_count, one.total_bytes, one.can_restore), (1, 5, true));
    let all = plan(&sample_id);
    assert_eq!(all.target_path.as_deref(), folder.to_str());
    assert_eq!((all.file_count, all.total_bytes), (2, 5));
    assert_eq!(all.files, ["config.ini".to_string(), crate::paths::sample(r"bin\sample.exe")]);

    // 다른 프로그램이 안에 있거나 탐색 폴더 · 상위 폴더이면 옮기지 않는다.
    let inner = portable("Inner", &sandbox.file("Tools/Sample/Inner/inner.exe", b"1"), Some(&folder.join("Inner")));
    assert_eq!(
        block(&sandbox, portable("Sample", &exe, Some(&folder)), vec![inner]),
        Some(UninstallBlock::SharedFolder)
    );
    let config = AppConfig {
        portable_dirs: vec![folder.to_string_lossy().into_owned()],
        ..AppConfig::default()
    };
    ConfigStore::new(sandbox.paths.config_path()).save(&config).unwrap();
    for holder in [&folder, &tools] {
        assert_eq!(
            block(&sandbox, portable("Sample", &exe, Some(holder)), vec![]),
            Some(UninstallBlock::ProtectedFolder)
        );
    }
    ConfigStore::new(sandbox.paths.config_path()).save(&AppConfig::default()).unwrap();
    #[cfg(windows)]
    let shared = {
        let profile = PathBuf::from(std::env::var("USERPROFILE").unwrap());
        [PathBuf::from(r"C:\"), profile.clone(), profile.join("AppData")]
    };
    #[cfg(not(windows))]
    let shared = [PathBuf::from("/opt"), PathBuf::from("/usr"), PathBuf::from("/etc")];
    let own_exe = std::env::current_exe().unwrap();
    for dir in shared {
        assert_eq!(
            block(&sandbox, portable("Sample", &dir.join("sample.exe"), Some(&dir)), vec![]),
            // 저장소가 C 드라이브에 있으면 `C:\`에는 이 시험의 실행 파일도 들어 있다.
            Some(if own_exe.starts_with(&dir) { UninstallBlock::ThisApp } else { UninstallBlock::ProtectedFolder }),
            "{}",
            dir.display()
        );
    }
    // 실행 파일이 폴더 밖에 있으면 그 폴더를 옮기지 않는다.
    assert_eq!(
        block(&sandbox, portable("Sample", &root_exe, Some(&folder)), vec![]),
        Some(UninstallBlock::ProtectedFolder)
    );
    assert_eq!(
        block(&sandbox, portable("Gone", &tools.join("gone.exe"), None), vec![]),
        Some(UninstallBlock::FileMissing)
    );
}

#[test]
fn blocks_kinds_that_other_programs_or_windows_need() {
    let sandbox = Sandbox::new();
    let blocked = |change: &dyn Fn(&mut AppEntry)| {
        let mut app = registered("Sample");
        change(&mut app);
        block(&sandbox, app, vec![])
    };
    assert_eq!(blocked(&|a| a.name = "PatchCrab".into()), Some(UninstallBlock::ThisApp));
    assert_eq!(blocked(&|a| a.name = "Sample Audio Driver".into()), Some(UninstallBlock::Driver));
    assert_eq!(blocked(&|a| a.name = "Sample C++ Redistributable".into()), Some(UninstallBlock::Runtime));
    assert_eq!(
        blocked(&|a| {
            a.name = "Microsoft Edge".into();
            a.publisher = Some("Microsoft Corporation".into());
        }),
        Some(UninstallBlock::WindowsComponent)
    );
    let own = std::env::current_exe().unwrap();
    assert_eq!(
        blocked(&|a| a.executable_path = Some(own.to_string_lossy().into_owned())),
        Some(UninstallBlock::ThisApp)
    );
    // 등록 정보가 없어진 프로그램
    assert_eq!(blocked(&|_| {}), Some(UninstallBlock::FileMissing));

    let app = registered("Sample");
    let id = app.id.clone();
    sandbox.save(vec![app]);
    let with_info = |info: UninstallInfo| {
        let runtime = UninstallRuntime {
            read_info: Arc::new(move |_| Some(info.clone())),
            ..idle()
        };
        prepare_uninstall_with(&sandbox.paths, &id, &runtime).unwrap()
    };
    let locked = with_info(UninstallInfo { no_remove: true, ..UninstallInfo::default() });
    assert_eq!(locked.block_code, Some(UninstallBlock::NoRemove));
    let missing = with_info(UninstallInfo {
        uninstall_string: Some(r"C:\nope\unins.exe".into()),
        ..UninstallInfo::default()
    });
    assert_eq!(missing.block_code, Some(UninstallBlock::NoUninstaller));

    let mut packaged = registered("Sample");
    packaged.winget = Some(crate::model::WingetInfo {
        package_id: "Acme.SampleCli".into(),
        installed_version: None,
        available_version: None,
        source: None,
        local_identifier: None,
        installed_scope: None,
        installer_category: None,
        confirmed_match: None,
        ..Default::default()
    });
    sandbox.save(vec![packaged]);
    let by_winget = with_info(UninstallInfo {
        uninstall_string: Some("winget uninstall --product-code Acme.SampleCli_Source".into()),
        ..UninstallInfo::default()
    });
    assert_eq!(by_winget.block_code, None);
    assert_eq!(by_winget.command.as_deref(), Some("winget uninstall --id Acme.SampleCli --exact"));
}

#[test]
fn shows_a_copyable_command_for_tools_with_safe_names_only() {
    let sandbox = Sandbox::new();
    let plan = |manager, name: &str| {
        let mut app = registered("Sample");
        app.sources = vec![if manager == PackageManager::Npm { SourceKind::Npm } else { SourceKind::Uv }];
        app.package = Some(new_info(manager, name.into(), PackageOrigin::Unconfirmed));
        let id = app.id.clone();
        sandbox.save(vec![app]);
        prepare_uninstall_with(&sandbox.paths, &id, &idle()).unwrap()
    };
    let npm = plan(PackageManager::Npm, "@demo/tool");
    assert_eq!(npm.command.as_deref(), Some("npm uninstall -g @demo/tool"));
    assert_eq!(npm.block_code, Some(UninstallBlock::ToolCommandOnly));
    assert_eq!(plan(PackageManager::Uv, "demo-tool").command.as_deref(), Some("uv tool uninstall demo-tool"));
    assert_eq!(plan(PackageManager::Npm, "demo & calc").command, None);
}

/// 표시 파일이 있는 동안 설치된 것으로 보는 가짜 프로그램. 제거 프로그램은 `cmd`로 대신한다.
#[cfg(windows)]
fn fake_installed(marker: &Path, command: String) -> UninstallRuntime {
    let marker = marker.to_path_buf();
    UninstallRuntime {
        read_info: Arc::new(move |_| {
            marker.exists().then(|| UninstallInfo {
                subkey: "PatchCrabTestSample".into(),
                uninstall_string: Some(command.clone()),
                ..UninstallInfo::default()
            })
        }),
        ..idle()
    }
}

#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
async fn confirms_removal_instead_of_trusting_the_exit_code() {
    let cases = [
        ("removed", "cmd.exe /c del \"{marker}\"", HistoryOutcome::Uninstalled),
        // 자신을 다시 실행하고 먼저 끝나는 제거 프로그램
        (
            "child",
            "cmd.exe /c start /b cmd /c \"ping -n 3 127.0.0.1 >nul & del \"{marker}\"\"",
            HistoryOutcome::Uninstalled,
        ),
        ("closed", "cmd.exe /c exit 0", HistoryOutcome::NeedsVerification),
        ("cancelled", "cmd.exe /c exit 1602", HistoryOutcome::UserCancelled),
        ("reboot", "cmd.exe /c exit 3010", HistoryOutcome::RebootRequired),
    ];
    let runs = cases.map(|(label, command, expected)| tokio::spawn(async move {
        let sandbox = Sandbox::new();
        let marker = sandbox.file("installed.marker", b"");
        let runtime = fake_installed(&marker, command.replace("{marker}", &marker.to_string_lossy()));
        let app = registered("Sample");
        let id = app.id.clone();
        sandbox.save(vec![app, portable("Other", Path::new(r"C:\nope\other.exe"), None)]);
        let plan = prepare_uninstall_with(&sandbox.paths, &id, &runtime).unwrap();
        assert_eq!((plan.method, plan.block_code), (Some(UninstallMethod::Registered), None));
        let result = execute_uninstall_with(&sandbox.paths, &id, &plan.plan_id, runtime).await.unwrap();
        assert_eq!(result.outcome, expected, "{label}");
        assert_eq!(sandbox.history(), [expected], "{label}");
        let listed = sandbox.listed();
        assert_eq!(listed.contains(&"Sample".to_string()), expected != HistoryOutcome::Uninstalled, "{label}");
        assert!(listed.contains(&"Other".to_string()));
    }));
    for run in runs {
        run.await.unwrap();
    }
}

#[tokio::test]
async fn refuses_to_run_when_open_or_changed_after_the_plan() {
    let sandbox = Sandbox::new();
    let exe = sandbox.file("Sample/sample.exe", b"123");
    let app = portable("Sample", &exe, exe.parent());
    let id = app.id.clone();
    sandbox.save(vec![app]);
    let plan = prepare_uninstall_with(&sandbox.paths, &id, &idle()).unwrap();

    let running = UninstallRuntime {
        running_processes: Some(vec!["sample.exe".into()]),
        ..idle()
    };
    let error = execute_uninstall_with(&sandbox.paths, &id, &plan.plan_id, running).await.unwrap_err();
    assert!(error.to_string().contains("sample.exe"));
    // 계획을 확인한 뒤 새 파일이 생기면 그 파일까지 옮기지 않는다.
    sandbox.file("Sample/new-document.txt", b"important");
    assert!(execute_uninstall_with(&sandbox.paths, &id, &plan.plan_id, idle()).await.is_err());
    assert!(execute_uninstall_with(&sandbox.paths, &id, "uninstall-none", idle()).await.is_err());
    assert!(exe.exists());
    assert!(sandbox.history().is_empty());
}

/// 휴지통의 `$I` 파일에는 원래 경로가 적혀 있고, 같은 이름의 `$R`이 옮긴 파일이다.
/// 임시 폴더가 `RUNNER~1` 같은 짧은 이름이어도 `$I`에는 긴 이름이 적히므로 긴 이름으로 바꿔 비교한다.
/// 찾지 못하면 오류에 읽지 못한 항목과 이 시험 폴더의 항목을 적는다. 다른 항목은 사용자의 것일 수 있어 수만 센다.
#[cfg(windows)]
fn find_in_recycle_bin(recorded: &Path) -> std::result::Result<PathBuf, String> {
    let drive = recorded.to_string_lossy()[..2].to_string();
    let folder = recorded.parent().unwrap().to_string_lossy().into_owned();
    let (mut read, mut nearby, mut errors) = (0, Vec::new(), std::collections::BTreeMap::new());
    let mut failed = |what: &str, error: std::io::Error| *errors.entry(format!("{what} {:?}", error.kind())).or_insert(0) += 1;
    for bin in fs::read_dir(format!(r"{drive}\$Recycle.Bin")).unwrap() {
        let entries = match bin.and_then(|bin| fs::read_dir(bin.path())) {
            Ok(entries) => entries,
            Err(e) => {
                failed("bin", e);
                continue;
            }
        };
        for entry in entries {
            let info = match entry {
                Ok(entry) => entry.path(),
                Err(e) => {
                    failed("entry", e);
                    continue;
                }
            };
            if !info.file_name().is_some_and(|n| n.to_string_lossy().starts_with("$I")) {
                continue;
            }
            let bytes = match fs::read(&info) {
                Ok(bytes) => bytes,
                Err(e) => {
                    failed("$I", e);
                    continue;
                }
            };
            read += 1;
            let units: Vec<u16> = bytes
                .get(28..)
                .unwrap_or_default()
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .take_while(|c| *c != 0)
                .collect();
            let original = String::from_utf16_lossy(&units);
            if original == recorded.to_string_lossy() {
                return Ok(info);
            }
            if original.to_lowercase().starts_with(&folder.to_lowercase()) {
                nearby.push(original);
            }
        }
    }
    Err(format!("{read} $I read, errors {errors:?}, under the test folder {nearby:?}"))
}

/// 휴지통에 실제로 옮기는 시험은 하나씩 실행한다. 앱도 실행 잠금으로 삭제를 하나씩만 한다.
#[cfg(windows)]
static RECYCLE_BIN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// GitHub의 Windows ARM64 실행기에서 옮긴 파일을 한 번 찾지 못했다. 원인은 확인하지 못해 5초까지 다시 찾고,
/// 늦게 찾은 것도 알 수 있게 시험의 출력 가로채기를 거치지 않고 적는다.
#[cfg(windows)]
fn restore_from_recycle_bin(original: &Path) {
    let folder = original.parent().unwrap().canonicalize().unwrap();
    let recorded = recycle::plain_path(&folder).join(original.file_name().unwrap());
    let started = std::time::Instant::now();
    let mut first_miss = None;
    let info = loop {
        match find_in_recycle_bin(&recorded) {
            Ok(info) => break info,
            Err(why) if started.elapsed() < Duration::from_secs(5) => {
                first_miss.get_or_insert(why);
                std::thread::sleep(Duration::from_millis(200));
            }
            Err(why) => panic!("not in the Recycle Bin: {}\nfirst: {}\nlast: {why}", recorded.display(), first_miss.unwrap_or_default()),
        }
    };
    if let Some(why) = first_miss {
        let late = started.elapsed();
        let _ = writeln!(std::io::stderr(), "found in the Recycle Bin only after {late:?}: {why}");
    }
    let name = info.file_name().unwrap().to_string_lossy().replacen("$I", "$R", 1);
    fs::rename(info.with_file_name(name), original).unwrap();
    fs::remove_file(info).unwrap();
}

#[cfg(windows)]
#[tokio::test]
async fn moves_a_portable_folder_to_the_recycle_bin_and_it_can_be_restored() {
    let _bin = RECYCLE_BIN.lock().await;
    let sandbox = Sandbox::new();
    let exe = sandbox.file("샘플 & 도구 (v1)/sample.exe", b"123");
    sandbox.file("샘플 & 도구 (v1)/설정/config.ini", b"keep");
    let folder = exe.parent().unwrap().to_path_buf();
    let app = portable("샘플 & 도구", &exe, Some(&folder));
    let id = app.id.clone();
    let config = AppConfig {
        manual_apps: vec![crate::model::ManualAppRegistration {
            executable_path: exe.to_string_lossy().into_owned(),
            install_location: Some(folder.to_string_lossy().into_owned()),
            name: None,
            registered_at: "2026-12-26T00:00:00Z".into(),
        }],
        ..AppConfig::default()
    };
    ConfigStore::new(sandbox.paths.config_path()).save(&config).unwrap();
    sandbox.save(vec![app]);

    let plan = prepare_uninstall_with(&sandbox.paths, &id, &idle()).unwrap();
    assert_eq!((plan.method, plan.block_code), (Some(UninstallMethod::RecycleBin), None));
    let result = execute_uninstall_with(&sandbox.paths, &id, &plan.plan_id, idle()).await.unwrap();
    assert_eq!(result.outcome, HistoryOutcome::Uninstalled);
    assert!(!folder.exists());
    assert!(sandbox.listed().is_empty());
    assert!(load_config(&sandbox.paths).unwrap().manual_apps.is_empty());

    restore_from_recycle_bin(&folder);
    assert_eq!(fs::read(folder.join("설정").join("config.ini")).unwrap(), b"keep");
}

#[test]
fn keeps_failed_queries_apart_from_removed_winget_apps() {
    let outcome = |code: i32, gone| classify_winget(Some(code), gone).0;
    assert_eq!(outcome(0, Ok(true)), HistoryOutcome::Uninstalled);
    assert_eq!(outcome(0, Ok(false)), HistoryOutcome::NeedsVerification);
    assert_eq!(outcome(0, Err(Message::external("timeout"))), HistoryOutcome::NeedsVerification);
    assert_eq!(outcome(0x8A15_010Cu32 as i32, Ok(false)), HistoryOutcome::UserCancelled);
    assert_eq!(outcome(1, Ok(false)), HistoryOutcome::Failed);
}

#[cfg(windows)]
#[test]
fn does_not_recycle_where_windows_would_delete_for_good() {
    let check = |path: &str, bytes, longest| recycle::check_available(Path::new(path), bytes, longest).is_ok();
    assert!(check(r"C:\sample.exe", 1, 13));
    assert!(!check(r"\\server\share\sample.exe", 1, 26));
    assert!(!check(r"C:\sample", 1, 260));
    // 새 사용자 계정에는 용량 기록이 없을 수 있어 이 PC의 설정을 읽지 않고 비교만 시험한다.
    let mb = 1024 * 1024;
    assert!(recycle::exceeds_capacity(Some(10), 10 * mb + 1));
    assert!(!recycle::exceeds_capacity(Some(10), 10 * mb));
    assert!(!recycle::exceeds_capacity(None, u64::MAX));
}

#[cfg(windows)]
#[test]
fn blocks_folders_with_paths_the_recycle_bin_cannot_hold() {
    let sandbox = Sandbox::new();
    let exe = sandbox.file("Sample/sample.exe", b"1");
    let folder = exe.parent().unwrap();
    // 폴더 경로는 짧지만 안쪽 파일 경로는 260자를 넘는다.
    let deep = PathBuf::from(format!(r"\\?\{}\{}\{}", folder.display(), "a".repeat(120), "b".repeat(120)));
    fs::create_dir_all(&deep).unwrap();
    fs::write(deep.join("deep.txt"), b"keep").unwrap();
    let app = portable("Sample", &exe, Some(folder));
    let id = app.id.clone();
    sandbox.save(vec![app]);
    let plan = prepare_uninstall_with(&sandbox.paths, &id, &idle()).unwrap();
    assert_eq!(plan.block_code, Some(UninstallBlock::RecycleUnavailable));
    assert!(deep.join("deep.txt").exists());
}

#[cfg(windows)]
#[tokio::test]
async fn moves_a_file_registered_with_a_verbatim_path() {
    let _bin = RECYCLE_BIN.lock().await;
    let sandbox = Sandbox::new();
    let exe = sandbox.file("verbatim-sample.exe", b"123");
    let app = portable("Sample", Path::new(&format!(r"\\?\{}", exe.display())), None);
    let id = app.id.clone();
    sandbox.save(vec![app]);
    let plan = prepare_uninstall_with(&sandbox.paths, &id, &idle()).unwrap();
    assert_eq!((plan.block_code, plan.target_path.as_deref()), (None, exe.to_str()));
    let result = execute_uninstall_with(&sandbox.paths, &id, &plan.plan_id, idle()).await.unwrap();
    assert_eq!(result.outcome, HistoryOutcome::Uninstalled);
    restore_from_recycle_bin(&exe);
    assert_eq!(recycle::plain_path(Path::new(r"\\?\UNC\server\share")), Path::new(r"\\?\UNC\server\share"));
}

/// 취소한 뒤 안내 브라우저 같은 프로그램이 남아 있는 경우
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
async fn stops_waiting_for_helpers_left_behind_without_closing_them() {
    let helper = "cmd.exe /c start /b ping -n 12 127.0.0.1 >nul";
    let window = "cmd.exe /c ping -n 12 127.0.0.1 >nul";
    // 첫 경우는 상한으로, 둘째 경우는 제거 창이 열려 있을 때 사용자가 멈춰서 끝난다.
    for (command, limit, stop) in [(helper, 1, false), (window, 600, true)] {
        let sandbox = Sandbox::new();
        let marker = sandbox.file("installed.marker", b"");
        let runtime = UninstallRuntime {
            child_wait_limit: Duration::from_secs(limit),
            ..fake_installed(&marker, command.into())
        };
        let app = registered("Sample");
        let id = app.id.clone();
        sandbox.save(vec![app]);
        let plan = prepare_uninstall_with(&sandbox.paths, &id, &runtime).unwrap();
        let stop_flag = Arc::clone(&runtime.stop_waiting);
        if stop {
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_secs(1)).await;
                stop_flag.store(true, std::sync::atomic::Ordering::Relaxed);
            });
        }
        let started = std::time::Instant::now();
        let result = execute_uninstall_with(&sandbox.paths, &id, &plan.plan_id, runtime).await.unwrap();
        assert!(started.elapsed() < Duration::from_secs(6), "{command}: {:?}", started.elapsed());
        assert_eq!(result.outcome, HistoryOutcome::NeedsVerification);
        assert_eq!(result.reason_i18n.unwrap().code, crate::message::MessageCode::UninstallStillRunning);
        assert_eq!(sandbox.listed(), ["Sample"]);
    }
}
