//! @file update_e2e.rs
//! @brief 2단계 업데이트 실행 경로 통합 검증(임시 가짜 프로그램 · 로컬 모의 서버 · 가짜 winget)

#[path = "common/program.rs"]
mod sample;

use patchcrab_core::model::{
    AppConfig, AppEntry, AppStatus, CheckMeta, InstallerKind, InventorySnapshot, LinkEvidence,
    ManagementChannel, ReleaseAsset, ReleaseInfo, RepoLink, SCHEMA_VERSION, SourceKind,
};
#[cfg(windows)]
use patchcrab_core::model::WingetInfo;
use patchcrab_core::message::MessageCode;
use patchcrab_core::state::{AppPaths, InventoryStore};
use patchcrab_core::update::{
    BlockCode, HistoryOutcome, UpdateExecuteOptions, UpdateMethod, UpdateProgressEvent,
    UpdateRuntime, execute_update_plan_with_runtime, prepare_update_plan_with_client, rollback_app,
    rollback_app_with_runtime, stored_backups,
};
#[cfg(windows)]
use patchcrab_core::update::SignerComparison;
use chrono::Utc;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs;
#[cfg(windows)]
use std::fs::File;
use std::io::Write;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use tokio::io::AsyncWriteExt;
use tokio::net::TcpListener;
use zip::write::SimpleFileOptions;
use zip::ZipWriter;
use sample::{PLATFORM, exe_name, program, write_program};

fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    hex::encode(h.finalize())
}

fn make_zip_bytes(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut buf = Vec::new();
    {
        let mut zw = ZipWriter::new(std::io::Cursor::new(&mut buf));
        for (name, data) in entries {
            zw.start_file(*name, SimpleFileOptions::default()).unwrap();
            zw.write_all(data).unwrap();
        }
        zw.finish().unwrap();
    }
    buf
}

/// 시험을 실행하는 PC의 권한, 계정, 네트워크에 따라 결과가 달라지지 않게 한다. GitHub 실행기는 관리자 권한이다.
fn fixed_runtime() -> UpdateRuntime {
    UpdateRuntime {
        mock_running_as_admin: Some(false),
        mock_other_account: Some(false),
        mock_internet_lost: Some(false),
        ..Default::default()
    }
}

/// 시험은 일반 권한이라 관리자만 쓸 수 있는 폴더를 읽을 수 없으므로 보통 폴더로 대신한다.
#[cfg(windows)]
fn new_folder_in(root: &std::path::Path) -> patchcrab_core::update::staging::MakeProtected {
    let folder = root.join("protected");
    Arc::new(move || fs::create_dir(&folder).map(|()| folder.clone()))
}

async fn spawn_asset_server(files: HashMap<String, Vec<u8>>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let files = Arc::new(files);
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let files_ref = Arc::clone(&files);
            tokio::spawn(async move {
                let Some(req) = sample::read_request(&mut sock).await else { return };
                let path = req
                    .lines()
                    .next()
                    .unwrap_or("")
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or("/");
                if let Some(body) = files_ref.get(path) {
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                    let _ = sock.write_all(body).await;
                } else {
                    let _ = sock
                        .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                        .await;
                }
                sample::reply(sock, b"").await;
            });
        }
    });
    format!("http://127.0.0.1:{}", addr.port())
}

fn portable_app(id: &str, dir: &str, asset_url: String, digest: Option<String>, owner_changed: bool) -> AppEntry {
    let exe = std::path::Path::new(dir).join("demo.exe").to_string_lossy().into_owned();
    AppEntry {
        pin: None,
        id: id.into(),
        canonical_key: format!("portable:{exe}"),
        name: "FakePortable".into(),
        publisher: Some("Example".into()),
        installed_version_raw: Some("1.0.0".into()),
        installed_version_display: Some("1.0.0".into()),
        latest_version_raw: Some("v2.0.0".into()),
        latest_version_display: Some("2.0.0".into()),
        status: AppStatus::Outdated,
        status_reason: "GitHub 새 릴리스 있음".into(),
        status_reason_i18n: None,
        management: ManagementChannel::Github,
        sources: vec![SourceKind::Portable],
        install_location: Some(dir.into()),
        executable_path: Some(exe),
        display_icon: None,
        registry_arp_id: None,
        installer_kind: InstallerKind::Portable,
        owner_url_hint: None,
        winget: None,
        github: Some(RepoLink {
            repo_id: None,
            repo_replaced: false,
            owner: "new-org".into(),
            repo: "fake-portable".into(),
            full_name: "new-org/fake-portable".into(),
            html_url: "https://github.com/new-org/fake-portable".into(),
            original_full_name: owner_changed.then(|| "old-org/fake-portable".into()),
            owner_changed,
            repo_renamed: false,
            archived: None,
            evidence: LinkEvidence::UserManual,
            package: None,
            packages: Vec::new(),
        }),
        release: Some(ReleaseInfo {
            id: None,
            tag_name: "v2.0.0".into(),
            display_version: "2.0.0".into(),
            name: None,
            published_at: Some("2026-12-01T00:00:00Z".into()),
            age_days: Some(20),
            prerelease: false,
            html_url: "https://github.com/new-org/fake-portable/releases/tag/v2.0.0".into(),
            release_notes: None,
            assets: vec![ReleaseAsset {
                id: None,
                name: format!("FakePortable-{PLATFORM}-portable.zip"),
                size: 128,
                download_url: asset_url,
                digest,
                content_type: None,
            }],
            file_version: None,
        }),
        candidates: vec![],
        ignored: false,
        skipped_version: None,
        suggest_checked_at: None,
        earlier_result_at: None,
        suggest_eligible: false,
        disambiguator: None,
        disambiguator_i18n: None,
        protected: false,
        modified_warning: None,
        modified_warning_i18n: None,
        update_risk: patchcrab_core::model::UpdateRiskInfo::default(),
        installed_at: None,
        first_seen_at: None,
        signature: None,
        origin: patchcrab_core::model::OriginSummary::default(),
        origin_site: None,
        origin_candidates: vec![],
        note: None,
        descriptions: vec![],
        origin_hidden: false,
        unknown_origin_exclusion: None,
        manual_registered: false,
        package: None,
        security: Default::default(),
        status_code: None,
        version_evidence: None,
        downloads_file: None,
        received_file: None,
        received_copies: Vec::new(),
        system_package: None,
        itself: false,
        no_update_file: false,
        executable_version: None,
        installed_release: None,
        own_version: None,
        install_scope: Default::default(),
        install_health: None,
        superseded_by: None,
        winget_unlinked: false,
        unlinked_winget_id: None,
        other_winget: None,
        found_location: None,
        setup: None,
        check_meta: CheckMeta::default(),
    }
}

fn save_snap(paths: &AppPaths, apps: Vec<AppEntry>) {
    let now = Utc::now().to_rfc3339();
    InventoryStore::new(paths.inventory_path())
        .save(&InventorySnapshot {
            schema_version: SCHEMA_VERSION.into(),
            scanned_at: now.clone(),
            checked_at: Some(now),
            min_release_age_days: 3,
            winget_error: None,
            winget_error_i18n: None,
            tool_scan_errors: Vec::new(),
            system_scan_errors: Vec::new(),
            warnings: vec![],
            warnings_i18n: Vec::new(),
            apps,
            download_archives: vec![],
        })
        .unwrap();
}

#[tokio::test]
async fn portable_update_succeeds_preserves_data_and_rolls_back() {
    let tmp = tempfile::tempdir().unwrap();
    let paths = AppPaths::from_root(tmp.path().join("data"));
    let app_dir = tmp.path().join("app");
    fs::create_dir_all(&app_dir).unwrap();
    fs::write(app_dir.join("demo.exe"), program(b"v1")).unwrap();
    fs::write(app_dir.join("config.ini"), b"keep=me").unwrap();

    let zip_bytes = make_zip_bytes(&[
        ("FakePortable-v2/demo.exe", &program(b"v2")),
        ("FakePortable-v2/extra.dll", b"new-dll"),
    ]);
    let digest = format!("sha256:{}", sha256_hex(&zip_bytes));
    let mut files = HashMap::new();
    files.insert("/pkg.zip".into(), zip_bytes);
    let base = spawn_asset_server(files).await;

    let app = portable_app(
        "fake-port-11111111",
        &app_dir.to_string_lossy(),
        format!("{base}/pkg.zip"),
        Some(digest),
        false,
    );
    save_snap(&paths, vec![app]);

    let plan = prepare_update_plan_with_client(
        &paths,
        &["fake-port-11111111".into()],
        &HashMap::new(),
        None,
        Some(&UpdateRuntime {
            mock_running_processes: Some(vec![]),
            ..fixed_runtime()
        }),
    )
    .await
    .unwrap();
    assert_eq!(plan.items[0].method, UpdateMethod::GithubPortable);
    assert!(plan.items[0].can_rollback);

    let rt = UpdateRuntime {
        allow_insecure_localhost: true,
        mock_running_processes: Some(vec![]),
        mock_reprobed_version: Some("2.0.0".into()),
        ..fixed_runtime()
    };
    let run = execute_update_plan_with_runtime(
        &paths,
        &plan.plan_id,
        &UpdateExecuteOptions::default(),
        Arc::new(AtomicBool::new(false)),
        &rt,
        None,
    )
    .await
    .unwrap();
    assert_eq!(run.succeeded, 1);
    assert_eq!(fs::read(app_dir.join("demo.exe")).unwrap(), program(b"v2"));
    assert_eq!(fs::read(app_dir.join("config.ini")).unwrap(), b"keep=me");
    assert!(app_dir.join("extra.dll").exists());

    // 되돌리기 검증
    rollback_app(&paths, "fake-port-11111111", run.results[0].backup_id.as_deref()).unwrap();
    assert_eq!(fs::read(app_dir.join("demo.exe")).unwrap(), program(b"v1"));
    assert!(!app_dir.join("extra.dll").exists());
    assert_eq!(fs::read(app_dir.join("config.ini")).unwrap(), b"keep=me");
}

#[tokio::test]
async fn portable_blocks_plan_drift_running_app_owner_change_and_restores_on_mid_failure() {
    let tmp = tempfile::tempdir().unwrap();
    let paths = AppPaths::from_root(tmp.path().join("data"));
    let app_dir = tmp.path().join("app");
    fs::create_dir_all(&app_dir).unwrap();
    fs::write(app_dir.join("demo.exe"), program(b"v1")).unwrap();
    fs::write(app_dir.join("user.dat"), b"safe").unwrap();

    let zip_bytes = make_zip_bytes(&[("demo.exe", &program(b"v2")), ("sub.dll", b"dll")]);
    let digest = format!("sha256:{}", sha256_hex(&zip_bytes));
    let mut files = HashMap::new();
    files.insert("/pkg.zip".into(), zip_bytes);
    let base = spawn_asset_server(files).await;

    // 1. 실행 중 차단
    let app = portable_app(
        "fake-port-22222222",
        &app_dir.to_string_lossy(),
        format!("{base}/pkg.zip"),
        Some(digest.clone()),
        false,
    );
    save_snap(&paths, vec![app.clone()]);
    let plan = prepare_update_plan_with_client(
        &paths,
        &["fake-port-22222222".into()],
        &HashMap::new(),
        None,
        Some(&UpdateRuntime {
            mock_running_processes: Some(vec![]),
            ..fixed_runtime()
        }),
    )
    .await
    .unwrap();
    let running_res = execute_update_plan_with_runtime(
        &paths,
        &plan.plan_id,
        &UpdateExecuteOptions::default(),
        Arc::new(AtomicBool::new(false)),
        &UpdateRuntime {
            allow_insecure_localhost: true,
            mock_running_processes: Some(vec!["demo.exe".into()]),
            ..fixed_runtime()
        },
        None,
    )
    .await
    .unwrap();
    assert_eq!(running_res.failed, 1);
    assert!(running_res.results[0].reason.contains("실행 중"));

    // 2. 교체 중 실패 -> 자동 복원
    let mid_fail = execute_update_plan_with_runtime(
        &paths,
        &plan.plan_id,
        &UpdateExecuteOptions::default(),
        Arc::new(AtomicBool::new(false)),
        &UpdateRuntime {
            allow_insecure_localhost: true,
            mock_running_processes: Some(vec![]),
            fail_portable_on_rel: Some("sub.dll".into()),
            ..fixed_runtime()
        },
        None,
    )
    .await
    .unwrap();
    assert_eq!(mid_fail.failed, 1);
    assert_eq!(fs::read(app_dir.join("demo.exe")).unwrap(), program(b"v1"));
    assert!(!app_dir.join("sub.dll").exists());
    assert_eq!(fs::read(app_dir.join("user.dat")).unwrap(), b"safe");

    // 3. 계획 생성 후 버전 변경 -> 실행 거부
    let mut drifted = app.clone();
    drifted.latest_version_raw = Some("v2.1.0".into());
    save_snap(&paths, vec![drifted]);
    let drift_res = execute_update_plan_with_runtime(
        &paths,
        &plan.plan_id,
        &UpdateExecuteOptions::default(),
        Arc::new(AtomicBool::new(false)),
        &UpdateRuntime {
            allow_insecure_localhost: true,
            mock_running_processes: Some(vec![]),
            ..fixed_runtime()
        },
        None,
    )
    .await
    .unwrap();
    assert_eq!(drift_res.failed, 1);
    assert!(drift_res.results[0].reason.contains("바뀌어"));

    // 4. 소유자 변경 + 검증 없음 차단
    let owner_app = portable_app(
        "fake-port-33333333",
        &app_dir.to_string_lossy(),
        format!("{base}/pkg.zip"),
        None,
        true,
    );
    save_snap(&paths, vec![owner_app]);
    let o_plan = prepare_update_plan_with_client(
        &paths,
        &["fake-port-33333333".into()],
        &HashMap::new(),
        None,
        Some(&UpdateRuntime {
            mock_running_processes: Some(vec![]),
            ..fixed_runtime()
        }),
    )
    .await
    .unwrap();
    let o_block = execute_update_plan_with_runtime(
        &paths,
        &o_plan.plan_id,
        &UpdateExecuteOptions::default(),
        Arc::new(AtomicBool::new(false)),
        &UpdateRuntime {
            allow_insecure_localhost: true,
            mock_running_processes: Some(vec![]),
            ..fixed_runtime()
        },
        None,
    )
    .await
    .unwrap();
    assert_eq!(o_block.failed, 1);
    assert!(o_block.results[0].reason.contains("소유자"));
}

#[cfg(windows)]
#[tokio::test]
async fn fake_winget_and_installer_exit_codes_verify_outcomes_strictly() {
    let tmp = tempfile::tempdir().unwrap();
    let paths = AppPaths::from_root(tmp.path().join("data"));

    // 가짜 winget(.cmd) — 실제 winget 절대 호출 안 함
    let fake_winget = tmp.path().join("fake_winget.cmd");
    let mut f = File::create(&fake_winget).unwrap();
    writeln!(f, "@echo off\r\nexit /b 0").unwrap();
    drop(f);

    let wg_app = AppEntry {
        pin: None,
        id: "fake-wg-11111111".into(),
        canonical_key: "winget:acme.fake".into(),
        name: "FakeWingetApp".into(),
        publisher: Some("Acme".into()),
        installed_version_raw: Some("1.0.0".into()),
        installed_version_display: Some("1.0.0".into()),
        latest_version_raw: Some("2.0.0".into()),
        latest_version_display: Some("2.0.0".into()),
        status: AppStatus::Outdated,
        status_reason: "winget 업그레이드 있음".into(),
        status_reason_i18n: None,
        management: ManagementChannel::Both,
        sources: vec![SourceKind::Registry, SourceKind::Winget],
        install_location: None,
        executable_path: None,
        display_icon: None,
        registry_arp_id: Some(r"ARP\User\X64\FakeWingetApp".into()),
        installer_kind: InstallerKind::Exe,
        owner_url_hint: None,
        winget: Some(WingetInfo {
            package_id: "Acme.Fake".into(),
            installed_version: Some("1.0.0".into()),
            available_version: Some("2.0.0".into()),
            source: Some("winget".into()),
            local_identifier: None,
            installed_scope: None,
            installer_category: None,
            confirmed_match: None,
            ..Default::default()
        }),
        github: Some(RepoLink {
            repo_id: None,
            repo_replaced: false,
            owner: "acme".into(),
            repo: "fake".into(),
            full_name: "acme/fake".into(),
            html_url: "https://github.com/acme/fake".into(),
            original_full_name: None,
            owner_changed: false,
            repo_renamed: false,
            archived: None,
            evidence: LinkEvidence::UserManual,
            package: None,
            packages: Vec::new(),
        }),
        release: None,
        candidates: vec![],
        ignored: false,
        skipped_version: None,
        suggest_checked_at: None,
        earlier_result_at: None,
        suggest_eligible: false,
        disambiguator: None,
        disambiguator_i18n: None,
        protected: false,
        modified_warning: None,
        modified_warning_i18n: None,
        update_risk: patchcrab_core::model::UpdateRiskInfo::default(),
        installed_at: None,
        first_seen_at: None,
        signature: None,
        origin: patchcrab_core::model::OriginSummary::default(),
        origin_site: None,
        origin_candidates: vec![],
        note: None,
        descriptions: vec![],
        origin_hidden: false,
        unknown_origin_exclusion: None,
        manual_registered: false,
        package: None,
        security: Default::default(),
        status_code: None,
        version_evidence: None,
        downloads_file: None,
        received_file: None,
        received_copies: Vec::new(),
        system_package: None,
        itself: false,
        no_update_file: false,
        executable_version: None,
        installed_release: None,
        own_version: None,
        install_scope: Default::default(),
        install_health: None,
        superseded_by: None,
        winget_unlinked: false,
        unlinked_winget_id: None,
        other_winget: None,
        found_location: None,
        setup: None,
        check_meta: CheckMeta::default(),
    };
    save_snap(&paths, vec![wg_app]);
    let plan = prepare_update_plan_with_client(
        &paths,
        &["fake-wg-11111111".into()],
        &HashMap::new(),
        None,
        Some(&UpdateRuntime {
            mock_running_processes: Some(vec![]),
            ..fixed_runtime()
        }),
    )
    .await
    .unwrap();
    // 양쪽에 있으면 winget 기본
    assert_eq!(plan.items[0].method, UpdateMethod::Winget);

    // 직접 연결한 저장소와 제작자가 다른 패키지로는 업데이트하지 않는다.
    let other = AppPaths::from_root(tmp.path().join("other"));
    let mut changed = InventoryStore::new(paths.inventory_path()).load().unwrap().unwrap().apps;
    changed[0].winget.as_mut().unwrap().package_id = "OtherMaker.Fake".into();
    let mut config = patchcrab_core::load_config(&other).unwrap();
    config.links.insert(changed[0].canonical_key.clone(), "acme/fake".into());
    std::fs::create_dir_all(&other.data_dir).unwrap();
    std::fs::write(other.config_path(), serde_json::to_string(&config).unwrap()).unwrap();
    save_snap(&other, changed);
    let quiet = UpdateRuntime { mock_running_processes: Some(vec![]), ..fixed_runtime() };
    let own = prepare_update_plan_with_client(&other, &["fake-wg-11111111".into()], &HashMap::new(), None, Some(&quiet)).await.unwrap();
    assert_eq!((own.items[0].method, own.items[0].winget_id.as_deref()), (UpdateMethod::GithubInstaller, None));
    assert_ne!(own.items[0].to_version.as_deref(), Some("2.0.0"));
    assert!(!plan.items[0].can_rollback);

    // 종료 코드 0이지만 버전이 안 바뀌면 NeedsVerification
    let unverified = execute_update_plan_with_runtime(
        &paths,
        &plan.plan_id,
        &UpdateExecuteOptions::default(),
        Arc::new(AtomicBool::new(false)),
        &UpdateRuntime {
            winget_exe: Some(fake_winget.to_string_lossy().into()),
            mock_running_processes: Some(vec![]),
            mock_reprobed_version: Some("1.0.0".into()),
            ..fixed_runtime()
        },
        None,
    )
    .await
    .unwrap();
    assert_eq!(unverified.needs_verification, 1);
    assert_eq!(unverified.succeeded, 0);

    // 가짜 installer 종료 코드: 1223(권한 거부/취소), 3010(재부팅 필요)
    let fake_cancel = tmp.path().join("inst_cancel.cmd");
    fs::write(&fake_cancel, "@echo off\r\nexit /b 1223\r\n").unwrap();
    let fake_reboot = tmp.path().join("inst_reboot.cmd");
    fs::write(&fake_reboot, "@echo off\r\nexit /b 3010\r\n").unwrap();

    let payload = b"fake-setup-exe";
    let digest = format!("sha256:{}", sha256_hex(payload));
    let mut files = HashMap::new();
    files.insert("/setup.exe".into(), payload.to_vec());
    let base = spawn_asset_server(files).await;

    let mut inst_app = portable_app(
        "fake-inst-44444444",
        &tmp.path().join("instdir").to_string_lossy(),
        format!("{base}/setup.exe"),
        Some(digest),
        false,
    );
    inst_app.sources = vec![SourceKind::Registry];
    inst_app.release.as_mut().unwrap().assets[0].name = "FakeApp-win-x64-setup.exe".into();
    save_snap(&paths, vec![inst_app]);
    let i_plan = prepare_update_plan_with_client(
        &paths,
        &["fake-inst-44444444".into()],
        &HashMap::new(),
        None,
        Some(&UpdateRuntime {
            mock_running_processes: Some(vec![]),
            ..fixed_runtime()
        }),
    )
    .await
    .unwrap();
    assert_eq!(i_plan.items[0].method, UpdateMethod::GithubInstaller);

    let c_run = execute_update_plan_with_runtime(
        &paths,
        &i_plan.plan_id,
        &UpdateExecuteOptions::default(),
        Arc::new(AtomicBool::new(false)),
        &UpdateRuntime {
            allow_insecure_localhost: true,
            mock_running_processes: Some(vec![]),
            mock_installer_command_override: Some(fake_cancel.to_string_lossy().into()),
            ..fixed_runtime()
        },
        None,
    )
    .await
    .unwrap();
    assert_eq!(c_run.user_cancelled, 1);

    let r_run = execute_update_plan_with_runtime(
        &paths,
        &i_plan.plan_id,
        &UpdateExecuteOptions::default(),
        Arc::new(AtomicBool::new(false)),
        &UpdateRuntime {
            allow_insecure_localhost: true,
            mock_running_processes: Some(vec![]),
            mock_installer_command_override: Some(fake_reboot.to_string_lossy().into()),
            mock_reprobed_version: Some("2.0.0".into()),
            ..fixed_runtime()
        },
        None,
    )
    .await
    .unwrap();
    assert_eq!(r_run.reboot_required, 1);
    assert_eq!(r_run.results[0].outcome, HistoryOutcome::RebootRequired);
}

#[tokio::test]
async fn portable_single_exe_keeps_name_preserves_config_checks_zip_signer_and_guards_rollback() {
    let tmp = tempfile::tempdir().unwrap();
    let paths = AppPaths::from_root(tmp.path().join("data"));
    let app_dir = tmp.path().join("app");
    fs::create_dir_all(&app_dir).unwrap();
    fs::write(app_dir.join("tool.exe"), program(b"v1")).unwrap();
    fs::write(app_dir.join("config.ini"), b"mode=user").unwrap();

    // 7번: 폴더형 무설치 프로그램에 단일 exe 자산(tool-v2.0-x64.exe)을 받아도 기존 tool.exe로 교체
    let mut files = HashMap::new();
    files.insert("/tool-v2.0-x64.exe".into(), program(b"v2-single"));
    let base = spawn_asset_server(files).await;
    let mut app = portable_app(
        "fake-single-55555555",
        &app_dir.to_string_lossy(),
        format!("{base}/tool-v2.0-x64.exe"),
        Some(format!("sha256:{}", sha256_hex(&program(b"v2-single")))),
        false,
    );
    app.executable_path = Some(app_dir.join("tool.exe").to_string_lossy().to_string());
    app.release.as_mut().unwrap().assets[0].name = exe_name(&format!("tool-v2.0-{PLATFORM}"));
    save_snap(&paths, vec![app.clone()]);

    let plan = prepare_update_plan_with_client(
        &paths,
        &["fake-single-55555555".into()],
        &HashMap::new(),
        None,
        Some(&UpdateRuntime {
            mock_running_processes: Some(vec![]),
            ..fixed_runtime()
        }),
    )
    .await
    .unwrap();
    let run = execute_update_plan_with_runtime(
        &paths,
        &plan.plan_id,
        &UpdateExecuteOptions::default(),
        Arc::new(AtomicBool::new(false)),
        &UpdateRuntime {
            allow_insecure_localhost: true,
            mock_running_processes: Some(vec![]),
            mock_reprobed_version: Some("2.0.0".into()),
            ..fixed_runtime()
        },
        None,
    )
    .await
    .unwrap();
    assert_eq!(run.succeeded, 1);
    assert_eq!(fs::read(app_dir.join("tool.exe")).unwrap(), program(b"v2-single"));
    assert!(!app_dir.join("tool-v2.0-x64.exe").exists());
    let bk_id = run.results[0].backup_id.clone().unwrap();

    // 6번: 되돌리기 — 실행 중 차단, 경로 불일치 차단, 도중 실패 시 직전 상태 복원
    let rb_running = rollback_app_with_runtime(
        &paths,
        "fake-single-55555555",
        Some(&bk_id),
        &UpdateRuntime {
            mock_running_processes: Some(vec!["tool.exe".into()]),
            ..fixed_runtime()
        },
    );
    assert!(rb_running.is_err());

    let mut moved_app = app.clone();
    moved_app.install_location = Some(tmp.path().join("other-dir").to_string_lossy().into());
    save_snap(&paths, vec![moved_app]);
    assert!(rollback_app(&paths, "fake-single-55555555", Some(&bk_id)).is_err());

    save_snap(&paths, vec![app.clone()]);
    let rb_mid_fail = rollback_app_with_runtime(
        &paths,
        "fake-single-55555555",
        Some(&bk_id),
        &UpdateRuntime {
            mock_running_processes: Some(vec![]),
            fail_rollback_on_rel: Some("tool.exe".into()),
            ..fixed_runtime()
        },
    );
    assert!(rb_mid_fail.is_err());
    assert_eq!(fs::read(app_dir.join("tool.exe")).unwrap(), program(b"v2-single"));

    // 5번 + 17번: ZIP 업데이트 설정 보존 + 복원 실패 시 백업 폴더 안내 및 백업 유지
    // (tool.exe가 먼저 덮어씌워진 뒤 z_extra.dll에서 실패하도록 이름순 배치)
    let zip_bytes = make_zip_bytes(&[
        ("tool.exe", &program(b"v3-zip")),
        ("config.ini", b"mode=default"),
        ("z_extra.dll", b"dll"),
    ]);
    let mut files2 = HashMap::new();
    files2.insert("/pkg.zip".into(), zip_bytes.clone());
    let base2 = spawn_asset_server(files2).await;
    let mut zip_app = app.clone();
    zip_app.id = "fake-zip-cfg-66666666".into();
    zip_app.installed_version_raw = Some("2.0.0".into());
    zip_app.latest_version_raw = Some("v3.0.0".into());
    zip_app.release.as_mut().unwrap().tag_name = "v3.0.0".into();
    zip_app.release.as_mut().unwrap().assets[0].name = format!("Tool-v3-{PLATFORM}.zip");
    zip_app.release.as_mut().unwrap().assets[0].download_url = format!("{base2}/pkg.zip");
    zip_app.release.as_mut().unwrap().assets[0].digest =
        Some(format!("sha256:{}", sha256_hex(&zip_bytes)));
    save_snap(&paths, vec![zip_app.clone()]);
    let z_plan = prepare_update_plan_with_client(
        &paths,
        &["fake-zip-cfg-66666666".into()],
        &HashMap::new(),
        None,
        Some(&UpdateRuntime {
            mock_running_processes: Some(vec![]),
            ..fixed_runtime()
        }),
    )
    .await
    .unwrap();

    let rb_fail_run = execute_update_plan_with_runtime(
        &paths,
        &z_plan.plan_id,
        &UpdateExecuteOptions::default(),
        Arc::new(AtomicBool::new(false)),
        &UpdateRuntime {
            allow_insecure_localhost: true,
            mock_running_processes: Some(vec![]),
            fail_portable_on_rel: Some("z_extra.dll".into()),
            fail_rollback_on_rel: Some("tool.exe".into()),
            ..fixed_runtime()
        },
        None,
    )
    .await
    .unwrap();
    assert_eq!(rb_fail_run.failed, 1);
    assert!(rb_fail_run.results[0].reason.contains("자동 복원도 실패"));
    assert!(rb_fail_run.results[0].backup_id.is_some());
    assert!(rb_fail_run.results[0].can_rollback);
    assert!(rb_fail_run.results[0]
        .next_action
        .as_deref()
        .unwrap_or("")
        .contains("backups"));

    // 20번: 손상된 history.json이 있어도 업데이트 결과는 성공하고 경고만 반환됨
    fs::write(paths.history_path(), b"{broken-history").unwrap();
    fs::write(app_dir.join("tool.exe"), program(b"v2-single")).unwrap();
    let cfg_run = execute_update_plan_with_runtime(
        &paths,
        &z_plan.plan_id,
        &UpdateExecuteOptions::default(),
        Arc::new(AtomicBool::new(false)),
        &UpdateRuntime {
            allow_insecure_localhost: true,
            mock_running_processes: Some(vec![]),
            mock_reprobed_version: Some("3.0.0".into()),
            ..fixed_runtime()
        },
        None,
    )
    .await
    .unwrap();
    assert_eq!(cfg_run.succeeded, 1);
    assert_eq!(fs::read(app_dir.join("config.ini")).unwrap(), b"mode=user");
    assert_eq!(cfg_run.results[0].preserved_config_files.len(), 1);
    assert!(!cfg_run.history_warnings.is_empty());

    // 14번: ZIP 안의 서명 없는 실행 파일이 기존 embedded Authenticode 서명 실행 파일을 덮어쓰지 못하게 차단
    #[cfg(windows)]
    {
        let signed_src = [
            r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge_proxy.exe",
            r"C:\Windows\System32\appverif.exe",
        ]
        .into_iter()
        .find(|p| std::path::Path::new(p).is_file());
        if let Some(src) = signed_src {
            let signed_dir = tmp.path().join("signed-app");
            fs::create_dir_all(&signed_dir).unwrap();
            let signed_exe = signed_dir.join("demo.exe");
            fs::copy(src, &signed_exe).unwrap();

            let unsigned_zip = make_zip_bytes(&[("demo.exe", &program(b"MZ-unsigned"))]);
            let mut sfiles = HashMap::new();
            sfiles.insert("/unsigned.zip".into(), unsigned_zip.clone());
            let sbase = spawn_asset_server(sfiles).await;
            let s_app = portable_app(
                "fake-signed-77777777",
                &signed_dir.to_string_lossy(),
                format!("{sbase}/unsigned.zip"),
                Some(format!("sha256:{}", sha256_hex(&unsigned_zip))),
                false,
            );
            save_snap(&paths, vec![s_app]);
            let s_plan = prepare_update_plan_with_client(
                &paths,
                &["fake-signed-77777777".into()],
                &HashMap::new(),
                None,
                Some(&UpdateRuntime {
                    mock_running_processes: Some(vec![]),
                    ..fixed_runtime()
                }),
            )
            .await
            .unwrap();
            let s_run = execute_update_plan_with_runtime(
                &paths,
                &s_plan.plan_id,
                &UpdateExecuteOptions::default(),
                Arc::new(AtomicBool::new(false)),
                &UpdateRuntime {
                    allow_insecure_localhost: true,
                    mock_running_processes: Some(vec![]),
                    mock_reprobed_version: Some("2.0.0".into()),
                    ..fixed_runtime()
                },
                None,
            )
            .await
            .unwrap();
            assert_eq!(s_run.failed, 1);
            assert!(matches!(
                s_run.results[0].signer_comparison,
                SignerComparison::UnsignedNew { .. }
            ));
        }
    }
}

#[cfg(windows)]
#[tokio::test]
async fn winget_pins_version_classifies_codes_and_blocks_stale_or_zip_installers() {
    let tmp = tempfile::tempdir().unwrap();
    let paths = AppPaths::from_root(tmp.path().join("data"));
    let args_log = tmp.path().join("wg_args.txt");

    // 가짜 winget(.cmd): 전달된 인자를 파일에 기록하고 지정된 코드 반환
    let write_fake_wg = |name: &str, code: i32| {
        let p = tmp.path().join(name);
        fs::write(
            &p,
            format!("@echo off\r\necho %* > \"{}\"\r\nexit /b {code}\r\n", args_log.display()),
        )
        .unwrap();
        p
    };

    let wg_app = AppEntry {
        pin: None,
        id: "fake-wg-99999999".into(),
        canonical_key: "winget:acme.pinned".into(),
        name: "FakePinned".into(),
        publisher: Some("Acme".into()),
        installed_version_raw: Some("1.0.0".into()),
        installed_version_display: Some("1.0.0".into()),
        latest_version_raw: Some("2.0.0".into()),
        latest_version_display: Some("2.0.0".into()),
        status: AppStatus::Outdated,
        status_reason: "winget 업그레이드 있음".into(),
        status_reason_i18n: None,
        management: ManagementChannel::Winget,
        sources: vec![SourceKind::Winget],
        install_location: None,
        executable_path: None,
        display_icon: None,
        registry_arp_id: None,
        installer_kind: InstallerKind::Exe,
        owner_url_hint: None,
        winget: Some(WingetInfo {
            package_id: "Acme.Pinned".into(),
            installed_version: Some("1.0.0".into()),
            available_version: Some("2.0.0".into()),
            source: Some("winget".into()),
            local_identifier: None,
            installed_scope: None,
            installer_category: None,
            confirmed_match: None,
            ..Default::default()
        }),
        github: None,
        release: None,
        candidates: vec![],
        ignored: false,
        skipped_version: None,
        suggest_checked_at: None,
        earlier_result_at: None,
        suggest_eligible: false,
        disambiguator: None,
        disambiguator_i18n: None,
        protected: false,
        modified_warning: None,
        modified_warning_i18n: None,
        update_risk: patchcrab_core::model::UpdateRiskInfo::default(),
        installed_at: None,
        first_seen_at: None,
        signature: None,
        origin: patchcrab_core::model::OriginSummary::default(),
        origin_site: None,
        origin_candidates: vec![],
        note: None,
        descriptions: vec![],
        origin_hidden: false,
        unknown_origin_exclusion: None,
        manual_registered: false,
        package: None,
        security: Default::default(),
        status_code: None,
        version_evidence: None,
        downloads_file: None,
        received_file: None,
        received_copies: Vec::new(),
        system_package: None,
        itself: false,
        no_update_file: false,
        executable_version: None,
        installed_release: None,
        own_version: None,
        install_scope: Default::default(),
        install_health: None,
        superseded_by: None,
        winget_unlinked: false,
        unlinked_winget_id: None,
        other_winget: None,
        found_location: None,
        setup: None,
        check_meta: CheckMeta::default(),
    };
    save_snap(&paths, vec![wg_app]);
    let plan = prepare_update_plan_with_client(
        &paths,
        &["fake-wg-99999999".into()],
        &HashMap::new(),
        None,
        Some(&UpdateRuntime {
            mock_running_processes: Some(vec![]),
            ..fixed_runtime()
        }),
    )
    .await
    .unwrap();

    // 9번: --version 2.0.0 전달 검증 + 10번: 0x8A15010A는 완료가 아닌 재부팅 선행 실패
    let wg_reboot_for_install = write_fake_wg("wg_10a.cmd", 0x8A15_010Au32 as i32);
    let r10a = execute_update_plan_with_runtime(
        &paths,
        &plan.plan_id,
        &UpdateExecuteOptions::default(),
        Arc::new(AtomicBool::new(false)),
        &UpdateRuntime {
            winget_exe: Some(wg_reboot_for_install.to_string_lossy().into()),
            mock_running_processes: Some(vec![]),
            mock_reprobed_version: Some("2.0.0".into()),
            ..fixed_runtime()
        },
        None,
    )
    .await
    .unwrap();
    let passed_args = fs::read_to_string(&args_log).unwrap();
    assert!(passed_args.contains("--version 2.0.0"), "args={passed_args}");
    assert_eq!(r10a.failed, 1);
    assert_eq!(r10a.reboot_required, 0);
    assert_eq!(
        r10a.results[0].block_code,
        Some(BlockCode::RebootRequiredBeforeInstall)
    );

    // 10번: 0x8A15010C 사용자 취소, 0x8A150101 사용 중, 0x8A150102 진행 중, 0x8A150109 재부팅 필요
    let wg_cancel = write_fake_wg("wg_10c.cmd", 0x8A15_010Cu32 as i32);
    let rc = execute_update_plan_with_runtime(
        &paths,
        &plan.plan_id,
        &UpdateExecuteOptions::default(),
        Arc::new(AtomicBool::new(false)),
        &UpdateRuntime {
            winget_exe: Some(wg_cancel.to_string_lossy().into()),
            mock_running_processes: Some(vec![]),
            ..fixed_runtime()
        },
        None,
    )
    .await
    .unwrap();
    assert_eq!(rc.user_cancelled, 1);

    let wg_inuse = write_fake_wg("wg_101.cmd", 0x8A15_0101u32 as i32);
    let ru = execute_update_plan_with_runtime(
        &paths,
        &plan.plan_id,
        &UpdateExecuteOptions::default(),
        Arc::new(AtomicBool::new(false)),
        &UpdateRuntime {
            winget_exe: Some(wg_inuse.to_string_lossy().into()),
            mock_running_processes: Some(vec![]),
            ..fixed_runtime()
        },
        None,
    )
    .await
    .unwrap();
    assert_eq!(ru.results[0].block_code, Some(BlockCode::WingetInUse));

    let wg_prog = write_fake_wg("wg_102.cmd", 0x8A15_0102u32 as i32);
    let rp = execute_update_plan_with_runtime(
        &paths,
        &plan.plan_id,
        &UpdateExecuteOptions::default(),
        Arc::new(AtomicBool::new(false)),
        &UpdateRuntime {
            winget_exe: Some(wg_prog.to_string_lossy().into()),
            mock_running_processes: Some(vec![]),
            ..fixed_runtime()
        },
        None,
    )
    .await
    .unwrap();
    assert_eq!(
        rp.results[0].block_code,
        Some(BlockCode::WingetInstallInProgress)
    );

    let wg_reb = write_fake_wg("wg_109.cmd", 0x8A15_0109u32 as i32);
    let rr = execute_update_plan_with_runtime(
        &paths,
        &plan.plan_id,
        &UpdateExecuteOptions::default(),
        Arc::new(AtomicBool::new(false)),
        &UpdateRuntime {
            winget_exe: Some(wg_reb.to_string_lossy().into()),
            mock_running_processes: Some(vec![]),
            ..fixed_runtime()
        },
        None,
    )
    .await
    .unwrap();
    assert_eq!(rr.reboot_required, 1);

    // 11번: 설치 버전 이하 파일 차단(--allow-unverified, --allow-version-mismatch로도 우회 불가)
    let mut stale_app = portable_app(
        "fake-stale-10101010",
        &tmp.path().join("inst").to_string_lossy(),
        "https://example.invalid/setup.exe".into(),
        Some(format!("sha256:{}", "a".repeat(64))),
        false,
    );
    stale_app.sources = vec![SourceKind::Registry];
    stale_app.installer_kind = InstallerKind::Exe;
    stale_app.installed_version_raw = Some("1.0.1".into());
    stale_app.latest_version_raw = Some("v1.1.0".into());
    stale_app.release.as_mut().unwrap().tag_name = "v1.1.0".into();
    stale_app.release.as_mut().unwrap().assets[0].name = "SampleTool-1.0.1-setup.exe".into();
    save_snap(&paths, vec![stale_app]);
    let s_plan = prepare_update_plan_with_client(
        &paths,
        &["fake-stale-10101010".into()],
        &HashMap::new(),
        None,
        Some(&UpdateRuntime {
            mock_running_processes: Some(vec![]),
            ..fixed_runtime()
        }),
    )
    .await
    .unwrap();
    assert!(s_plan.items[0].asset_version_not_newer);
    assert_eq!(s_plan.items[0].block_code, Some(BlockCode::AssetVersionNotNewer));
    let s_exec = execute_update_plan_with_runtime(
        &paths,
        &s_plan.plan_id,
        &UpdateExecuteOptions {
            allow_unverified: true,
            allow_version_mismatch: true,
            ..Default::default()
        },
        Arc::new(AtomicBool::new(false)),
        &UpdateRuntime {
            mock_running_processes: Some(vec![]),
            ..fixed_runtime()
        },
        None,
    )
    .await
    .unwrap();
    assert_eq!(s_exec.failed, 1);
    assert_eq!(
        s_exec.results[0].block_code,
        Some(BlockCode::AssetVersionNotNewer)
    );

    // 13번: 설치형에 무설치 zip만 있을 때 우회 불가 차단
    let mut zip_only_app = portable_app(
        "fake-ziponly-20202020",
        &tmp.path().join("inst2").to_string_lossy(),
        "https://example.invalid/installer.zip".into(),
        None,
        false,
    );
    zip_only_app.sources = vec![SourceKind::Registry];
    zip_only_app.installer_kind = InstallerKind::Exe;
    zip_only_app.release.as_mut().unwrap().assets[0].name = "Sample-2.0.0-win-x64-portable.zip".into();
    save_snap(&paths, vec![zip_only_app]);
    let zo_plan = prepare_update_plan_with_client(
        &paths,
        &["fake-ziponly-20202020".into()],
        &HashMap::new(),
        None,
        Some(&UpdateRuntime {
            mock_running_processes: Some(vec![]),
            ..fixed_runtime()
        }),
    )
    .await
    .unwrap();
    assert_eq!(
        zo_plan.items[0].block_code,
        Some(BlockCode::UnsupportedAssetFormat)
    );
    let zo_exec = execute_update_plan_with_runtime(
        &paths,
        &zo_plan.plan_id,
        &UpdateExecuteOptions {
            allow_unverified: true,
            ..Default::default()
        },
        Arc::new(AtomicBool::new(false)),
        &UpdateRuntime {
            mock_running_processes: Some(vec![]),
            ..fixed_runtime()
        },
        None,
    )
    .await
    .unwrap();
    assert_eq!(
        zo_exec.results[0].block_code,
        Some(BlockCode::UnsupportedAssetFormat)
    );

    // 19번: NSIS/Inno 등 알 수 없는 0 이외 설치 파일 종료 코드(5) 문구
    let fake_5 = tmp.path().join("inst_5.cmd");
    fs::write(&fake_5, "@echo off\r\nexit /b 5\r\n").unwrap();
    let mut files = HashMap::new();
    files.insert("/setup5.exe".into(), b"fake-exe".to_vec());
    let base = spawn_asset_server(files).await;
    let mut inst5 = portable_app(
        "fake-inst5-30303030",
        &tmp.path().join("inst5").to_string_lossy(),
        format!("{base}/setup5.exe"),
        Some(format!("sha256:{}", sha256_hex(b"fake-exe"))),
        false,
    );
    inst5.sources = vec![SourceKind::Registry];
    inst5.installer_kind = InstallerKind::Exe;
    inst5.release.as_mut().unwrap().assets[0].name = "SampleApp-2.0.0-setup.exe".into();
    save_snap(&paths, vec![inst5]);
    let p5 = prepare_update_plan_with_client(
        &paths,
        &["fake-inst5-30303030".into()],
        &HashMap::new(),
        None,
        Some(&UpdateRuntime {
            mock_running_processes: Some(vec![]),
            ..fixed_runtime()
        }),
    )
    .await
    .unwrap();
    let r5 = execute_update_plan_with_runtime(
        &paths,
        &p5.plan_id,
        &UpdateExecuteOptions::default(),
        Arc::new(AtomicBool::new(false)),
        &UpdateRuntime {
            allow_insecure_localhost: true,
            mock_running_processes: Some(vec![]),
            mock_installer_command_override: Some(fake_5.to_string_lossy().into()),
            ..fixed_runtime()
        },
        None,
    )
    .await
    .unwrap();
    assert_eq!(r5.failed, 1);
    assert!(
        r5.results[0]
            .reason
            .contains("설치가 완료되지 않았습니다. 취소되었거나 실패했습니다")
    );
}

#[tokio::test]
async fn repro_noop_portable_outcomes_delete_unused_backup_and_preserve_prior_backup() {
    let tmp = tempfile::tempdir().unwrap();
    let paths = AppPaths::from_root(tmp.path().join("data"));
    let app_dir = tmp.path().join("app");
    fs::create_dir_all(&app_dir).unwrap();
    fs::write(app_dir.join("demo.exe"), program(b"v1")).unwrap();

    let zip_v2 = make_zip_bytes(&[("demo.exe", &program(b"v2"))]);
    let zip_v3 = make_zip_bytes(&[("demo.exe", &program(b"v3")), ("extra.dll", b"dll3")]);
    let mut files = HashMap::new();
    files.insert("/v2.zip".into(), zip_v2.clone());
    files.insert("/v3.zip".into(), zip_v3.clone());
    let base = spawn_asset_server(files).await;

    let app_v2 = portable_app(
        "fake-noop-11111111",
        &app_dir.to_string_lossy(),
        format!("{base}/v2.zip"),
        Some(format!("sha256:{}", sha256_hex(&zip_v2))),
        false,
    );
    save_snap(&paths, vec![app_v2.clone()]);
    let p2 = prepare_update_plan_with_client(
        &paths,
        &["fake-noop-11111111".into()],
        &HashMap::new(),
        None,
        Some(&UpdateRuntime {
            mock_running_processes: Some(vec![]),
            ..fixed_runtime()
        }),
    )
    .await
    .unwrap();
    let r2 = execute_update_plan_with_runtime(
        &paths,
        &p2.plan_id,
        &UpdateExecuteOptions::default(),
        Arc::new(AtomicBool::new(false)),
        &UpdateRuntime {
            allow_insecure_localhost: true,
            mock_running_processes: Some(vec![]),
            mock_reprobed_version: Some("2.0.0".into()),
            ..fixed_runtime()
        },
        None,
    )
    .await
    .unwrap();
    assert_eq!(r2.succeeded, 1);
    let bk_good = r2.results[0].backup_id.clone().unwrap();

    // v2 -> v3 자동 복원(RolledBack) 시 불필요한 새 백업이 지워지고 bk_good이 최신으로 남아야 함
    let mut app_v3 = app_v2.clone();
    app_v3.installed_version_raw = Some("2.0.0".into());
    app_v3.latest_version_raw = Some("v3.0.0".into());
    app_v3.release.as_mut().unwrap().tag_name = "v3.0.0".into();
    app_v3.release.as_mut().unwrap().assets[0].download_url = format!("{base}/v3.zip");
    app_v3.release.as_mut().unwrap().assets[0].digest =
        Some(format!("sha256:{}", sha256_hex(&zip_v3)));
    save_snap(&paths, vec![app_v3]);
    let p3 = prepare_update_plan_with_client(
        &paths,
        &["fake-noop-11111111".into()],
        &HashMap::new(),
        None,
        Some(&UpdateRuntime {
            mock_running_processes: Some(vec![]),
            ..fixed_runtime()
        }),
    )
    .await
    .unwrap();
    let r3 = execute_update_plan_with_runtime(
        &paths,
        &p3.plan_id,
        &UpdateExecuteOptions::default(),
        Arc::new(AtomicBool::new(false)),
        &UpdateRuntime {
            allow_insecure_localhost: true,
            mock_running_processes: Some(vec![]),
            fail_portable_on_rel: Some("extra.dll".into()),
            ..fixed_runtime()
        },
        None,
    )
    .await
    .unwrap();
    assert_eq!(r3.failed, 1);
    assert!(
        r3.results[0].backup_id.is_none(),
        "복원 완료된 미변경 실행은 backup_id가 없어야 함: {:?}",
        r3.results[0].backup_id
    );
    assert!(!r3.results[0].can_rollback);
    let listed = patchcrab_core::update::backup::list_backups_for_app(
        &paths.backups_dir(),
        "fake-noop-11111111",
    );
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].backup_id, bk_good);
}

#[tokio::test]
async fn repro_rollback_enforces_latest_only_sequence_and_marks_used() {
    let tmp = tempfile::tempdir().unwrap();
    let paths = AppPaths::from_root(tmp.path().join("data"));
    let app_dir = tmp.path().join("app");
    fs::create_dir_all(&app_dir).unwrap();
    fs::write(app_dir.join("demo.exe"), program(b"v1")).unwrap();

    let zip_v2 = make_zip_bytes(&[("demo.exe", &program(b"v2"))]);
    let zip_v3 = make_zip_bytes(&[("demo.exe", &program(b"v3"))]);
    let mut files = HashMap::new();
    files.insert("/v2.zip".into(), zip_v2.clone());
    files.insert("/v3.zip".into(), zip_v3.clone());
    let base = spawn_asset_server(files).await;

    let app_v2 = portable_app(
        "fake-seq-22222222",
        &app_dir.to_string_lossy(),
        format!("{base}/v2.zip"),
        Some(format!("sha256:{}", sha256_hex(&zip_v2))),
        false,
    );
    save_snap(&paths, vec![app_v2.clone()]);
    let p2 = prepare_update_plan_with_client(
        &paths,
        &["fake-seq-22222222".into()],
        &HashMap::new(),
        None,
        Some(&UpdateRuntime {
            mock_running_processes: Some(vec![]),
            ..fixed_runtime()
        }),
    )
    .await
    .unwrap();
    let r2 = execute_update_plan_with_runtime(
        &paths,
        &p2.plan_id,
        &UpdateExecuteOptions::default(),
        Arc::new(AtomicBool::new(false)),
        &UpdateRuntime {
            allow_insecure_localhost: true,
            mock_running_processes: Some(vec![]),
            mock_reprobed_version: Some("2.0.0".into()),
            ..fixed_runtime()
        },
        None,
    )
    .await
    .unwrap();
    let bk1 = r2.results[0].backup_id.clone().unwrap();

    std::thread::sleep(std::time::Duration::from_millis(15));
    let mut app_v3 = app_v2.clone();
    app_v3.installed_version_raw = Some("2.0.0".into());
    app_v3.latest_version_raw = Some("v3.0.0".into());
    app_v3.release.as_mut().unwrap().tag_name = "v3.0.0".into();
    app_v3.release.as_mut().unwrap().assets[0].download_url = format!("{base}/v3.zip");
    app_v3.release.as_mut().unwrap().assets[0].digest =
        Some(format!("sha256:{}", sha256_hex(&zip_v3)));
    save_snap(&paths, vec![app_v3]);
    let p3 = prepare_update_plan_with_client(
        &paths,
        &["fake-seq-22222222".into()],
        &HashMap::new(),
        None,
        Some(&UpdateRuntime {
            mock_running_processes: Some(vec![]),
            ..fixed_runtime()
        }),
    )
    .await
    .unwrap();
    let r3 = execute_update_plan_with_runtime(
        &paths,
        &p3.plan_id,
        &UpdateExecuteOptions::default(),
        Arc::new(AtomicBool::new(false)),
        &UpdateRuntime {
            allow_insecure_localhost: true,
            mock_running_processes: Some(vec![]),
            mock_reprobed_version: Some("3.0.0".into()),
            ..fixed_runtime()
        },
        None,
    )
    .await
    .unwrap();
    let bk2 = r3.results[0].backup_id.clone().unwrap();

    // 1. 오래된 백업(bk1) 직접 되돌리기 거부
    let skip_err = rollback_app_with_runtime(
        &paths,
        "fake-seq-22222222",
        Some(&bk1),
        &UpdateRuntime {
            mock_running_processes: Some(vec![]),
            ..fixed_runtime()
        },
    );
    assert!(skip_err.is_err(), "오래된 백업을 바로 되돌릴 수 없어야 함");

    // 2. 최신 백업(bk2) 되돌리기 성공(v3 -> v2) 후 재사용 거부
    rollback_app_with_runtime(
        &paths,
        "fake-seq-22222222",
        Some(&bk2),
        &UpdateRuntime {
            mock_running_processes: Some(vec![]),
            ..fixed_runtime()
        },
    )
    .unwrap();
    assert_eq!(fs::read(app_dir.join("demo.exe")).unwrap(), program(b"v2"));
    assert!(
        rollback_app_with_runtime(
            &paths,
            "fake-seq-22222222",
            Some(&bk2),
            &UpdateRuntime {
                mock_running_processes: Some(vec![]),
                ..fixed_runtime()
            },
        )
        .is_err(),
        "이미 되돌린 백업은 다시 사용할 수 없어야 함"
    );

    // 3. 이제 bk1이 최신 활성 백업이므로 차례로 되돌리기 성공(v2 -> v1)
    rollback_app_with_runtime(
        &paths,
        "fake-seq-22222222",
        Some(&bk1),
        &UpdateRuntime {
            mock_running_processes: Some(vec![]),
            ..fixed_runtime()
        },
    )
    .unwrap();
    assert_eq!(fs::read(app_dir.join("demo.exe")).unwrap(), program(b"v1"));
}

#[tokio::test]
async fn repro_portable_folder_version_no_pe_update_rescan_and_rollback() {
    let tmp = tempfile::tempdir().unwrap();
    let paths = AppPaths::from_root(tmp.path().join("data"));
    let portable_root = tmp.path().join("portable");
    let app_dir = portable_root.join("mirror-win64-v5.1");
    fs::create_dir_all(&app_dir).unwrap();
    let exe_v51 = &program(b"fake-mirror-v5.1");
    let exe_v52 = &program(b"fake-mirror-v5.2");
    let exe_path = write_program(&app_dir, "mirror", b"fake-mirror-v5.1");

    let canonical_key = format!("portable:{}", patchcrab_core::state::normalize_exe_path_key(&exe_path.to_string_lossy()));
    let expected_id = patchcrab_core::model::stable_app_id("mirror-win64-v5.1", &canonical_key);

    let mut cfg = patchcrab_core::model::AppConfig::default();
    cfg.links.insert(canonical_key.clone(), "example/mirror".into());
    let scanned = patchcrab_core::detect::portable::scan_portable_dirs(
        &[(portable_root.clone(), 2)],
        &HashMap::new(),
    );
    let mut apps = patchcrab_core::detect::merge::merge_sources(
        vec![],
        vec![],
        scanned,
        &HashMap::new(),
        &cfg,
    );
    assert_eq!(apps.len(), 1);
    let mut app = apps.pop().unwrap();
    assert_eq!(app.id, expected_id);
    assert_eq!(
        app.name, "mirror-win64",
        "폴더 이름의 옛 버전 꼬리표가 표시 이름에서 제거되어야 함"
    );
    assert_eq!(app.installed_version_raw.as_deref(), Some("5.1"));
    assert_eq!(
        app.github.as_ref().map(|g| g.full_name.as_str()),
        Some("example/mirror")
    );

    let zip_v52 = make_zip_bytes(&[(&format!("mirror-win64-v5.2/{}", exe_name("mirror")), exe_v52)]);
    let digest_v52 = format!("sha256:{}", sha256_hex(&zip_v52));
    let mut files = HashMap::new();
    files.insert("/mirror-v5.2.zip".into(), zip_v52);
    let base = spawn_asset_server(files).await;

    app.release = Some(ReleaseInfo {
        id: None,
        tag_name: "v5.2".into(),
        display_version: "5.2".into(),
        name: None,
        published_at: Some("2026-12-01T00:00:00Z".into()),
        age_days: Some(20),
        prerelease: false,
        html_url: "https://github.com/example/mirror/releases/tag/v5.2".into(),
        release_notes: None,
        assets: vec![ReleaseAsset {
            id: None,
            name: format!("mirror-{PLATFORM}-v5.2.zip"),
            size: 128,
            download_url: format!("{base}/mirror-v5.2.zip"),
            digest: Some(digest_v52),
            content_type: None,
        }],
        file_version: None,
    });
    patchcrab_core::status::evaluate_app(&mut app, 3, Utc::now());
    assert_eq!(app.status, AppStatus::Outdated);
    save_snap(&paths, vec![app]);

    let plan = prepare_update_plan_with_client(
        &paths,
        std::slice::from_ref(&expected_id),
        &HashMap::new(),
        None,
        Some(&UpdateRuntime {
            mock_running_processes: Some(vec![]),
            ..fixed_runtime()
        }),
    )
    .await
    .unwrap();

    let run = execute_update_plan_with_runtime(
        &paths,
        &plan.plan_id,
        &UpdateExecuteOptions::default(),
        Arc::new(AtomicBool::new(false)),
        &UpdateRuntime {
            allow_insecure_localhost: true,
            mock_running_processes: Some(vec![]),
            mock_reprobed_version: None,
            ..fixed_runtime()
        },
        None,
    )
    .await
    .unwrap();

    assert_eq!(run.succeeded, 1, "res={:?}", run.results);
    assert_eq!(run.needs_verification, 0);
    assert_eq!(run.results[0].outcome, HistoryOutcome::Succeeded);
    assert_eq!(run.results[0].verified_version.as_deref(), Some("v5.2"));
    assert!(run.results[0].reason.contains("SHA-256"));
    let bk1 = run.results[0].backup_id.clone().unwrap();

    // 재스캔helper: PortableVersionStore + scan_portable_dirs_with_versions + merge_sources + evaluate_app
    let rescan_one = |release: &ReleaseInfo| -> AppEntry {
        let applied = patchcrab_core::state::PortableVersionStore::new(paths.portable_versions_path())
            .load()
            .unwrap();
        let raw = patchcrab_core::detect::portable::scan_portable_dirs_with_versions(
            &[(portable_root.clone(), 2)],
            &HashMap::new(),
            &applied,
        );
        let mut merged = patchcrab_core::detect::merge::merge_sources(
            vec![],
            vec![],
            raw,
            &HashMap::new(),
            &cfg,
        );
        assert_eq!(merged.len(), 1);
        let mut a = merged.pop().unwrap();
        a.release = Some(release.clone());
        patchcrab_core::status::evaluate_app(&mut a, 3, Utc::now());
        a
    };

    let rel_v52 = ReleaseInfo {
        id: None,
        tag_name: "v5.2".into(),
        display_version: "5.2".into(),
        name: None,
        published_at: Some("2026-12-01T00:00:00Z".into()),
        age_days: Some(20),
        prerelease: false,
        html_url: "https://github.com/example/mirror/releases/tag/v5.2".into(),
        release_notes: None,
        assets: vec![],
        file_version: None,
    };
    let rescanned_v52 = rescan_one(&rel_v52);
    assert_eq!(rescanned_v52.id, expected_id);
    assert_eq!(rescanned_v52.name, "mirror-win64");
    assert_eq!(
        rescanned_v52.github.as_ref().map(|g| g.full_name.as_str()),
        Some("example/mirror")
    );
    assert_eq!(rescanned_v52.installed_version_raw.as_deref(), Some("v5.2"));
    assert_eq!(
        rescanned_v52.installed_version_display.as_deref(),
        Some("5.2")
    );
    assert_eq!(rescanned_v52.status, AppStatus::UpToDate);

    // 외부에서 실행 파일이 변경되어 해시가 달라지면 기록을 무시하고 폴더명 버전(5.1)으로 돌아간다.
    fs::write(&exe_path, program(b"external-custom-build")).unwrap();
    let tampered = rescan_one(&rel_v52);
    assert_eq!(tampered.installed_version_raw.as_deref(), Some("5.1"));
    assert_eq!(tampered.status, AppStatus::Outdated);

    // 원래 v5.2 파일로 복구하면 다시 기록된 v5.2를 사용한다.
    fs::write(&exe_path, exe_v52).unwrap();
    let restored_v52 = rescan_one(&rel_v52);
    assert_eq!(restored_v52.installed_version_raw.as_deref(), Some("v5.2"));

    // 두 번째 업데이트(v5.2 -> v5.3) 수행 후 bk2의 이전 기록(v5.2) 보존 확인
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    let exe_v53 = &program(b"fake-mirror-v5.3");
    let zip_v53 = make_zip_bytes(&[(&format!("mirror-win64-v5.3/{}", exe_name("mirror")), exe_v53)]);
    let digest_v53 = format!("sha256:{}", sha256_hex(&zip_v53));
    let mut files_v53 = HashMap::new();
    files_v53.insert("/mirror-v5.3.zip".into(), zip_v53);
    let base_v53 = spawn_asset_server(files_v53).await;
    let mut app_for_v53 = restored_v52;
    app_for_v53.release = Some(ReleaseInfo {
        id: None,
        tag_name: "v5.3".into(),
        display_version: "5.3".into(),
        name: None,
        published_at: Some("2026-12-01T00:00:00Z".into()),
        age_days: Some(20),
        prerelease: false,
        html_url: "https://github.com/example/mirror/releases/tag/v5.3".into(),
        release_notes: None,
        assets: vec![ReleaseAsset {
            id: None,
            name: format!("mirror-{PLATFORM}-v5.3.zip"),
            size: 128,
            download_url: format!("{base_v53}/mirror-v5.3.zip"),
            digest: Some(digest_v53),
            content_type: None,
        }],
        file_version: None,
    });
    patchcrab_core::status::evaluate_app(&mut app_for_v53, 3, Utc::now());
    assert_eq!(app_for_v53.status, AppStatus::Outdated);
    save_snap(&paths, vec![app_for_v53]);

    let plan_v53 = prepare_update_plan_with_client(
        &paths,
        std::slice::from_ref(&expected_id),
        &HashMap::new(),
        None,
        Some(&UpdateRuntime {
            mock_running_processes: Some(vec![]),
            ..fixed_runtime()
        }),
    )
    .await
    .unwrap();
    let run_v53 = execute_update_plan_with_runtime(
        &paths,
        &plan_v53.plan_id,
        &UpdateExecuteOptions::default(),
        Arc::new(AtomicBool::new(false)),
        &UpdateRuntime {
            allow_insecure_localhost: true,
            mock_running_processes: Some(vec![]),
            mock_reprobed_version: None,
            ..fixed_runtime()
        },
        None,
    )
    .await
    .unwrap();
    assert_eq!(run_v53.succeeded, 1, "res={:?}", run_v53.results);
    let bk2 = run_v53.results[0].backup_id.clone().unwrap();
    let all_bks =
        patchcrab_core::update::backup::list_backups_for_app(&paths.backups_dir(), &expected_id);
    let bk2_meta = all_bks.iter().find(|b| b.backup_id == bk2).unwrap();
    assert_eq!(
        bk2_meta
            .previous_applied_version
            .as_ref()
            .map(|r| r.version.as_str()),
        Some("v5.2")
    );
    assert_eq!(
        rescan_one(&rel_v52).installed_version_raw.as_deref(),
        Some("v5.3")
    );

    // bk2 되돌리기(v5.3 -> v5.2): 기록도 v5.2로 복원
    rollback_app_with_runtime(
        &paths,
        &expected_id,
        Some(&bk2),
        &UpdateRuntime {
            mock_running_processes: Some(vec![]),
            ..fixed_runtime()
        },
    )
    .unwrap();
    assert_eq!(&fs::read(&exe_path).unwrap(), exe_v52);
    assert_eq!(
        rescan_one(&rel_v52).installed_version_raw.as_deref(),
        Some("v5.2")
    );

    // bk1 되돌리기(v5.2 -> v5.1): 기록이 제거되고 폴더명 버전(5.1)으로 돌아감
    rollback_app_with_runtime(
        &paths,
        &expected_id,
        Some(&bk1),
        &UpdateRuntime {
            mock_running_processes: Some(vec![]),
            ..fixed_runtime()
        },
    )
    .unwrap();
    assert_eq!(&fs::read(&exe_path).unwrap(), exe_v51);
    let store = patchcrab_core::state::PortableVersionStore::new(paths.portable_versions_path());
    assert!(store.get(&exe_path.to_string_lossy()).is_none());
    let after_full_rb = rescan_one(&rel_v52);
    assert_eq!(after_full_rb.installed_version_raw.as_deref(), Some("5.1"));
    assert_eq!(after_full_rb.status, AppStatus::Outdated);
}

#[tokio::test]
async fn portable_legacy_snapshot_strips_version_suffix_preserving_id_and_links() {
    let tmp = tempfile::tempdir().unwrap();
    let paths = AppPaths::from_root(tmp.path().join("data"));
    let app_dir = tmp.path().join("portable").join("mirror-win64-v5.1");
    fs::create_dir_all(&app_dir).unwrap();
    let exe_path = app_dir.join("mirror.exe");
    fs::write(&exe_path, b"old-mirror").unwrap();

    let canonical_key = format!("portable:{}", patchcrab_core::state::normalize_exe_path_key(&exe_path.to_string_lossy()));
    let legacy_id = patchcrab_core::model::stable_app_id("mirror-win64-v5.1", &canonical_key);

    let zip_v52 = make_zip_bytes(&[("mirror-win64-v5.2/mirror.exe", &program(b"new-mirror-v5.2"))]);
    let digest_v52 = format!("sha256:{}", sha256_hex(&zip_v52));
    let mut files = HashMap::new();
    files.insert("/mirror.zip".into(), zip_v52);
    let base = spawn_asset_server(files).await;

    let app = AppEntry {
        pin: None,
        id: legacy_id.clone(),
        canonical_key,
        name: "mirror-win64-v5.1".into(),
        publisher: None,
        installed_version_raw: Some("5.1".into()),
        installed_version_display: Some("5.1".into()),
        latest_version_raw: Some("v5.2".into()),
        latest_version_display: Some("5.2".into()),
        status: AppStatus::Outdated,
        status_reason: "GitHub 새 릴리스 있음".into(),
        status_reason_i18n: None,
        management: ManagementChannel::Github,
        sources: vec![SourceKind::Portable],
        install_location: Some(app_dir.to_string_lossy().to_string()),
        executable_path: Some(exe_path.to_string_lossy().to_string()),
        display_icon: None,
        registry_arp_id: None,
        installer_kind: InstallerKind::Portable,
        owner_url_hint: None,
        winget: None,
        github: Some(RepoLink {
            repo_id: None,
            repo_replaced: false,
            owner: "example".into(),
            repo: "mirror".into(),
            full_name: "example/mirror".into(),
            html_url: "https://github.com/example/mirror".into(),
            original_full_name: None,
            owner_changed: false,
            repo_renamed: false,
            archived: None,
            evidence: LinkEvidence::UserManual,
            package: None,
            packages: Vec::new(),
        }),
        release: Some(ReleaseInfo {
            id: None,
            tag_name: "v5.2".into(),
            display_version: "5.2".into(),
            name: None,
            published_at: Some("2026-12-01T00:00:00Z".into()),
            age_days: Some(20),
            prerelease: false,
            html_url: "https://github.com/example/mirror/releases/tag/v5.2".into(),
            release_notes: None,
            assets: vec![ReleaseAsset {
                id: None,
                name: format!("mirror-{PLATFORM}-v5.2.zip"),
                size: 128,
                download_url: format!("{base}/mirror.zip"),
                digest: Some(digest_v52),
                content_type: None,
            }],
            file_version: None,
        }),
        candidates: vec![],
        ignored: false,
        skipped_version: None,
        suggest_checked_at: None,
        earlier_result_at: None,
        suggest_eligible: false,
        disambiguator: None,
        disambiguator_i18n: None,
        protected: false,
        modified_warning: None,
        modified_warning_i18n: None,
        update_risk: patchcrab_core::model::UpdateRiskInfo::default(),
        installed_at: None,
        first_seen_at: None,
        signature: None,
        origin: patchcrab_core::model::OriginSummary::default(),
        origin_site: None,
        origin_candidates: vec![],
        note: None,
        descriptions: vec![],
        origin_hidden: false,
        unknown_origin_exclusion: None,
        manual_registered: false,
        package: None,
        security: Default::default(),
        status_code: None,
        version_evidence: None,
        downloads_file: None,
        received_file: None,
        received_copies: Vec::new(),
        system_package: None,
        itself: false,
        no_update_file: false,
        executable_version: None,
        installed_release: None,
        own_version: None,
        install_scope: Default::default(),
        install_health: None,
        superseded_by: None,
        winget_unlinked: false,
        unlinked_winget_id: None,
        other_winget: None,
        found_location: None,
        setup: None,
        check_meta: CheckMeta::default(),
    };
    save_snap(&paths, vec![app]);

    let plan = prepare_update_plan_with_client(
        &paths,
        std::slice::from_ref(&legacy_id),
        &HashMap::new(),
        None,
        Some(&UpdateRuntime {
            mock_running_processes: Some(vec![]),
            ..fixed_runtime()
        }),
    )
    .await
    .unwrap();
    let run = execute_update_plan_with_runtime(
        &paths,
        &plan.plan_id,
        &UpdateExecuteOptions::default(),
        Arc::new(AtomicBool::new(false)),
        &UpdateRuntime {
            allow_insecure_localhost: true,
            mock_running_processes: Some(vec![]),
            mock_reprobed_version: None,
            ..fixed_runtime()
        },
        None,
    )
    .await
    .unwrap();
    assert_eq!(run.succeeded, 1);

    let saved = InventoryStore::new(paths.inventory_path())
        .load()
        .unwrap()
        .unwrap();
    let updated = &saved.apps[0];
    assert_eq!(updated.id, legacy_id);
    assert_eq!(updated.name, "mirror-win64");
    assert_eq!(
        updated.github.as_ref().map(|g| g.full_name.as_str()),
        Some("example/mirror")
    );
    assert_eq!(updated.installed_version_raw.as_deref(), Some("v5.2"));
    assert_eq!(updated.status, AppStatus::UpToDate);
}

#[tokio::test]
async fn portable_no_pe_hash_fallback_negative_cases() {
    let tmp = tempfile::tempdir().unwrap();
    let paths = AppPaths::from_root(tmp.path().join("data"));
    let app_dir = tmp.path().join("portable").join("sample-win64-v5.1");
    fs::create_dir_all(&app_dir).unwrap();
    let exe_path = app_dir.join("sample.exe");
    fs::write(&exe_path, b"old-sample").unwrap();

    let zip_v52 = make_zip_bytes(&[("sample-win64-v5.2/sample.exe", &program(b"new-sample-v5.2"))]);
    let digest_v52 = format!("sha256:{}", sha256_hex(&zip_v52));
    let mut files = HashMap::new();
    files.insert("/sample.zip".into(), zip_v52);
    let base = spawn_asset_server(files).await;

    let make_app = |id: &str, digest: Option<String>| AppEntry {
        pin: None,
        id: id.into(),
        canonical_key: format!("portable:{}", patchcrab_core::state::normalize_exe_path_key(&exe_path.to_string_lossy())),
        name: "sample-win64".into(),
        publisher: None,
        installed_version_raw: Some("5.1".into()),
        installed_version_display: Some("5.1".into()),
        latest_version_raw: Some("v5.2".into()),
        latest_version_display: Some("5.2".into()),
        status: AppStatus::Outdated,
        status_reason: "GitHub 새 릴리스 있음".into(),
        status_reason_i18n: None,
        management: ManagementChannel::Github,
        sources: vec![SourceKind::Portable],
        install_location: Some(app_dir.to_string_lossy().to_string()),
        executable_path: Some(exe_path.to_string_lossy().to_string()),
        display_icon: None,
        registry_arp_id: None,
        installer_kind: InstallerKind::Portable,
        owner_url_hint: None,
        winget: None,
        github: Some(RepoLink {
            repo_id: None,
            repo_replaced: false,
            owner: "example".into(),
            repo: "sample".into(),
            full_name: "example/sample".into(),
            html_url: "https://github.com/example/sample".into(),
            original_full_name: None,
            owner_changed: false,
            repo_renamed: false,
            archived: None,
            evidence: LinkEvidence::UserManual,
            package: None,
            packages: Vec::new(),
        }),
        release: Some(ReleaseInfo {
            id: None,
            tag_name: "v5.2".into(),
            display_version: "5.2".into(),
            name: None,
            published_at: Some("2026-12-01T00:00:00Z".into()),
            age_days: Some(20),
            prerelease: false,
            html_url: "https://github.com/example/sample/releases/tag/v5.2".into(),
            release_notes: None,
            assets: vec![ReleaseAsset {
                id: None,
                name: format!("sample-{PLATFORM}-v5.2.zip"),
                size: 128,
                download_url: format!("{base}/sample.zip"),
                digest,
                content_type: None,
            }],
            file_version: None,
        }),
        candidates: vec![],
        ignored: false,
        skipped_version: None,
        suggest_checked_at: None,
        earlier_result_at: None,
        suggest_eligible: false,
        disambiguator: None,
        disambiguator_i18n: None,
        protected: false,
        modified_warning: None,
        modified_warning_i18n: None,
        update_risk: patchcrab_core::model::UpdateRiskInfo::default(),
        installed_at: None,
        first_seen_at: None,
        signature: None,
        origin: patchcrab_core::model::OriginSummary::default(),
        origin_site: None,
        origin_candidates: vec![],
        note: None,
        descriptions: vec![],
        origin_hidden: false,
        unknown_origin_exclusion: None,
        manual_registered: false,
        package: None,
        security: Default::default(),
        status_code: None,
        version_evidence: None,
        downloads_file: None,
        received_file: None,
        received_copies: Vec::new(),
        system_package: None,
        itself: false,
        no_update_file: false,
        executable_version: None,
        installed_release: None,
        own_version: None,
        install_scope: Default::default(),
        install_health: None,
        superseded_by: None,
        winget_unlinked: false,
        unlinked_winget_id: None,
        other_winget: None,
        found_location: None,
        setup: None,
        check_meta: CheckMeta::default(),
    };

    // 1. 미검증 배포 파일(digest 없음, allow_unverified=true) -> NeedsVerification, 기록 미저장
    save_snap(&paths, vec![make_app("fake-unver-10000001", None)]);
    let p1 = prepare_update_plan_with_client(
        &paths,
        &["fake-unver-10000001".into()],
        &HashMap::new(),
        None,
        Some(&UpdateRuntime {
            mock_running_processes: Some(vec![]),
            ..fixed_runtime()
        }),
    )
    .await
    .unwrap();
    let r1 = execute_update_plan_with_runtime(
        &paths,
        &p1.plan_id,
        &UpdateExecuteOptions {
            allow_unverified: true,
            ..Default::default()
        },
        Arc::new(AtomicBool::new(false)),
        &UpdateRuntime {
            allow_insecure_localhost: true,
            mock_running_processes: Some(vec![]),
            mock_reprobed_version: None,
            ..fixed_runtime()
        },
        None,
    )
    .await
    .unwrap();
    assert_eq!(r1.needs_verification, 1);
    assert_eq!(r1.succeeded, 0);
    let store = patchcrab_core::state::PortableVersionStore::new(paths.portable_versions_path());
    assert!(store.get(&exe_path.to_string_lossy()).is_none());

    // 2. 재확인 PE 버전이 여전히 5.1인 경우 -> 해시 일치여도 NeedsVerification, 기록 미저장
    save_snap(&paths, vec![make_app("fake-peold-10000002", Some(digest_v52))]);
    let p2 = prepare_update_plan_with_client(
        &paths,
        &["fake-peold-10000002".into()],
        &HashMap::new(),
        None,
        Some(&UpdateRuntime {
            mock_running_processes: Some(vec![]),
            ..fixed_runtime()
        }),
    )
    .await
    .unwrap();
    let r2 = execute_update_plan_with_runtime(
        &paths,
        &p2.plan_id,
        &UpdateExecuteOptions::default(),
        Arc::new(AtomicBool::new(false)),
        &UpdateRuntime {
            allow_insecure_localhost: true,
            mock_running_processes: Some(vec![]),
            mock_reprobed_version: Some("5.1".into()),
            ..fixed_runtime()
        },
        None,
    )
    .await
    .unwrap();
    assert_eq!(r2.needs_verification, 1);
    assert_eq!(r2.succeeded, 0);
    assert!(store.get(&exe_path.to_string_lossy()).is_none());
}

#[tokio::test]
async fn portable_single_file_no_pe_update_rescan_and_rollback() {
    let tmp = tempfile::tempdir().unwrap();
    let paths = AppPaths::from_root(tmp.path().join("data"));
    let portable_root = tmp.path().join("portable");
    fs::create_dir_all(&portable_root).unwrap();
    let exe_v51 = &program(b"single-tool-v5.1");
    let exe_v52 = &program(b"single-tool-v5.2");
    let exe_path = write_program(&portable_root, "tool-v5.1", b"single-tool-v5.1");

    let canonical_key = format!("portable:{}", patchcrab_core::state::normalize_exe_path_key(&exe_path.to_string_lossy()));
    let expected_id = patchcrab_core::model::stable_app_id("tool-v5.1", &canonical_key);
    let mut cfg = patchcrab_core::model::AppConfig::default();
    cfg.links.insert(canonical_key, "example/tool".into());

    let raw = patchcrab_core::detect::portable::scan_portable_dirs(
        &[(portable_root.clone(), 1)],
        &HashMap::new(),
    );
    let mut apps =
        patchcrab_core::detect::merge::merge_sources(vec![], vec![], raw, &HashMap::new(), &cfg);
    assert_eq!(apps.len(), 1);
    let mut app = apps.pop().unwrap();
    assert_eq!(app.id, expected_id);
    assert_eq!(app.name, "tool");
    assert_eq!(app.installed_version_raw.as_deref(), Some("5.1"));

    let digest_v52 = format!("sha256:{}", sha256_hex(exe_v52));
    let mut files = HashMap::new();
    files.insert("/tool-v5.2.exe".into(), exe_v52.to_vec());
    let base = spawn_asset_server(files).await;

    let rel_v52 = ReleaseInfo {
        id: None,
        tag_name: "v5.2".into(),
        display_version: "5.2".into(),
        name: None,
        published_at: Some("2026-12-01T00:00:00Z".into()),
        age_days: Some(20),
        prerelease: false,
        html_url: "https://github.com/example/tool/releases/tag/v5.2".into(),
        release_notes: None,
        assets: vec![ReleaseAsset {
            id: None,
            name: if cfg!(windows) { "tool-v5.2.exe".into() } else { format!("tool-v5.2-{PLATFORM}") },
            size: exe_v52.len() as u64,
            download_url: format!("{base}/tool-v5.2.exe"),
            digest: Some(digest_v52),
            content_type: None,
        }],
        file_version: None,
    };
    app.release = Some(rel_v52.clone());
    patchcrab_core::status::evaluate_app(&mut app, 3, Utc::now());
    // 실행 파일 하나만 백업하므로 폴더 전체의 크기를 표시하지 않는다.
    fs::write(portable_root.join("unrelated.bin"), vec![0; 4096]).unwrap();
    let expected_backup = stored_backups::estimate_backup_bytes(&app);
    save_snap(&paths, vec![app]);

    let plan = prepare_update_plan_with_client(
        &paths,
        std::slice::from_ref(&expected_id),
        &HashMap::new(),
        None,
        Some(&UpdateRuntime {
            mock_running_processes: Some(vec![]),
            ..fixed_runtime()
        }),
    )
    .await
    .unwrap();
    let run = execute_update_plan_with_runtime(
        &paths,
        &plan.plan_id,
        &UpdateExecuteOptions::default(),
        Arc::new(AtomicBool::new(false)),
        &UpdateRuntime {
            allow_insecure_localhost: true,
            mock_running_processes: Some(vec![]),
            mock_reprobed_version: None,
            ..fixed_runtime()
        },
        None,
    )
    .await
    .unwrap();
    assert_eq!(run.succeeded, 1, "res={:?}", run.results);
    assert!(run.results[0].reason.contains("SHA-256"));
    let stored = stored_backups::list_stored(&paths, &patchcrab_core::load_config(&paths).unwrap()).backups;
    assert_eq!((Some(stored[0].size_bytes), stored[0].size_bytes), (expected_backup, exe_v51.len() as u64));
    let bk_id = run.results[0].backup_id.clone().unwrap();

    // 재스캔 시 기록된 v5.2가 반영되고 이름·ID가 유지된다.
    let applied = patchcrab_core::state::PortableVersionStore::new(paths.portable_versions_path())
        .load()
        .unwrap();
    let raw_after = patchcrab_core::detect::portable::scan_portable_dirs_with_versions(
        &[(portable_root.clone(), 1)],
        &HashMap::new(),
        &applied,
    );
    let mut after_apps = patchcrab_core::detect::merge::merge_sources(
        vec![],
        vec![],
        raw_after,
        &HashMap::new(),
        &cfg,
    );
    let mut after_app = after_apps.pop().unwrap();
    after_app.release = Some(rel_v52.clone());
    patchcrab_core::status::evaluate_app(&mut after_app, 3, Utc::now());
    assert_eq!(after_app.id, expected_id);
    assert_eq!(after_app.name, "tool");
    assert_eq!(after_app.installed_version_raw.as_deref(), Some("v5.2"));
    assert_eq!(after_app.status, AppStatus::UpToDate);

    // 되돌리기 후 재스캔 시 5.1로 복귀한다.
    rollback_app_with_runtime(
        &paths,
        &expected_id,
        Some(&bk_id),
        &UpdateRuntime {
            mock_running_processes: Some(vec![]),
            ..fixed_runtime()
        },
    )
    .unwrap();
    assert_eq!(&fs::read(&exe_path).unwrap(), exe_v51);
    let applied_rb = patchcrab_core::state::PortableVersionStore::new(paths.portable_versions_path())
        .load()
        .unwrap();
    let raw_rb = patchcrab_core::detect::portable::scan_portable_dirs_with_versions(
        &[(portable_root, 1)],
        &HashMap::new(),
        &applied_rb,
    );
    let rb_apps = patchcrab_core::detect::merge::merge_sources(
        vec![],
        vec![],
        raw_rb,
        &HashMap::new(),
        &cfg,
    );
    assert_eq!(rb_apps[0].installed_version_raw.as_deref(), Some("5.1"));
}

#[cfg(windows)]
#[tokio::test]
async fn winget_admin_context_blocks_user_portable_and_classifies_admin_and_type_mismatch_codes() {
    let tmp = tempfile::tempdir().unwrap();
    let paths = AppPaths::from_root(tmp.path().join("data"));
    let args_log = tmp.path().join("wg_admin_args.log");

    let details = "\
(1/2) User Portable Tool [Example.UserPortable]
Version: 1.0.0
Publisher: Example Org
Origin Source: winget
Installed Scope: User
Installer Category: portable
Available Upgrades:
  winget [2.0.0]
(2/2) Machine Installer Tool [Example.MachineInstaller]
Version: 2.0.0
Publisher: Example Org
Origin Source: winget
Installed Scope: Machine
Installer Category: msi
Available Upgrades:
  winget [3.0.0]
";
    let parsed = patchcrab_core::detect::winget::parse_winget_details(details, true).unwrap();
    assert_eq!(parsed.len(), 2);
    let mut apps = patchcrab_core::detect::merge::merge_sources(
        vec![],
        parsed,
        vec![],
        &HashMap::new(),
        &patchcrab_core::model::AppConfig::default(),
    );
    for a in &mut apps {
        patchcrab_core::status::evaluate_app(a, 3, Utc::now());
    }
    let user_app = apps
        .iter()
        .find(|a| a.winget.as_ref().is_some_and(|w| w.package_id == "Example.UserPortable"))
        .unwrap();
    let machine_app = apps
        .iter()
        .find(|a| a.winget.as_ref().is_some_and(|w| w.package_id == "Example.MachineInstaller"))
        .unwrap();
    assert_eq!(
        user_app.winget.as_ref().and_then(|w| w.installed_scope.as_deref()),
        Some("User")
    );
    assert_eq!(
        user_app.winget.as_ref().and_then(|w| w.installer_category.as_deref()),
        Some("portable")
    );
    assert_eq!(
        machine_app.winget.as_ref().and_then(|w| w.installed_scope.as_deref()),
        Some("Machine")
    );
    assert_eq!(
        machine_app.winget.as_ref().and_then(|w| w.installer_category.as_deref()),
        Some("msi")
    );
    let user_id = user_app.id.clone();
    let machine_id = machine_app.id.clone();
    save_snap(&paths, apps);

    // 1. 관리자 권한 계획: running_as_admin=true 기록, 사용자 범위 portable만 차단
    let admin_plan = prepare_update_plan_with_client(
        &paths,
        &[user_id.clone(), machine_id.clone()],
        &HashMap::new(),
        None,
        Some(&UpdateRuntime {
            mock_running_processes: Some(vec![]),
            mock_running_as_admin: Some(true),
            ..fixed_runtime()
        }),
    )
    .await
    .unwrap();
    assert!(admin_plan.running_as_admin);
    let plan_json: serde_json::Value = serde_json::to_value(&admin_plan).unwrap();
    assert_eq!(plan_json["running_as_admin"], true);
    assert_eq!(
        plan_json["items"][0]["update_risk"]["tier"],
        "one_by_one"
    );

    let user_plan_item = admin_plan.items.iter().find(|i| i.app_id == user_id).unwrap();
    let machine_plan_item = admin_plan.items.iter().find(|i| i.app_id == machine_id).unwrap();
    assert_eq!(
        user_plan_item.block_code,
        Some(BlockCode::AdminContextProhibited)
    );
    assert!(user_plan_item.blocked_reason.is_some());
    assert_eq!(machine_plan_item.block_code, None);
    assert!(machine_plan_item.blocked_reason.is_none());

    // 2. 관리자 권한 실행 시 우회 옵션(allow_*)을 모두 켜도 winget을 호출하지 않고 차단
    let write_fake_wg = |name: &str, code: i32| {
        let p = tmp.path().join(name);
        let body = format!(
            "@echo off\r\necho %*>>\"{}\"\r\nexit /b {}\r\n",
            args_log.display(),
            code
        );
        fs::write(&p, body).unwrap();
        p
    };
    let wg_ok = write_fake_wg("wg_admin_ok.cmd", 0);
    let blocked_exec = execute_update_plan_with_runtime(
        &paths,
        &admin_plan.plan_id,
        &UpdateExecuteOptions {
            allow_unverified: true,
            allow_owner_change: true,
            allow_protected: true,
            allow_recent: true,
            allow_version_mismatch: true,
            ..Default::default()
        },
        Arc::new(AtomicBool::new(false)),
        &UpdateRuntime {
            winget_exe: Some(wg_ok.to_string_lossy().into()),
            mock_running_processes: Some(vec![]),
            mock_running_as_admin: Some(true),
            mock_reprobed_version: Some("3.0.0".into()),
            ..fixed_runtime()
        },
        None,
    )
    .await
    .unwrap();
    let user_res = blocked_exec.results.iter().find(|r| r.app_id == user_id).unwrap();
    assert_eq!(user_res.block_code, Some(BlockCode::AdminContextProhibited));
    assert!(
        user_res
            .next_action
            .as_deref()
            .is_some_and(|s| s.contains("일반 권한") && s.contains("제외"))
    );
    let logged = fs::read_to_string(&args_log).unwrap_or_default();
    assert!(!logged.contains("Example.UserPortable"), "args={logged}");

    // 3. 막힌 항목을 제외하고 Machine 패키지만 다시 계획하면 차단 없음
    let excluded_plan = prepare_update_plan_with_client(
        &paths,
        std::slice::from_ref(&machine_id),
        &HashMap::new(),
        None,
        Some(&UpdateRuntime {
            mock_running_processes: Some(vec![]),
            mock_running_as_admin: Some(true),
            ..fixed_runtime()
        }),
    )
    .await
    .unwrap();
    assert!(excluded_plan.running_as_admin);
    assert!(excluded_plan.items.iter().all(|i| i.block_code.is_none()));

    // 4. 일반 권한 계획에서는 Example.UserPortable 차단 없음
    let normal_plan = prepare_update_plan_with_client(
        &paths,
        std::slice::from_ref(&user_id),
        &HashMap::new(),
        None,
        Some(&UpdateRuntime {
            mock_running_processes: Some(vec![]),
            mock_running_as_admin: Some(false),
            ..fixed_runtime()
        }),
    )
    .await
    .unwrap();
    assert!(!normal_plan.running_as_admin);
    assert_eq!(normal_plan.items[0].block_code, None);
    assert!(normal_plan.items[0].blocked_reason.is_none());

    // 5. 종료 코드 0x8A15007D, 0x8A150056(관리자 권한 거부) · 0x8A15008E(설치 형식 불일치)
    for code in [0x8A15_007Du32 as i32, 0x8A15_0056u32 as i32] {
        let hex_label = format!("0x{:08X}", code as u32);
        let wg_admin = write_fake_wg(&format!("wg_{:x}.cmd", code as u32), code);
        let res = execute_update_plan_with_runtime(
            &paths,
            &normal_plan.plan_id,
            &UpdateExecuteOptions::default(),
            Arc::new(AtomicBool::new(false)),
            &UpdateRuntime {
                winget_exe: Some(wg_admin.to_string_lossy().into()),
                mock_running_processes: Some(vec![]),
                mock_running_as_admin: Some(false),
                ..fixed_runtime()
            },
            None,
        )
        .await
        .unwrap();
        assert_eq!(res.failed, 1);
        assert_eq!(
            res.results[0].block_code,
            Some(BlockCode::AdminContextProhibited)
        );
        assert!(
            res.results[0].reason.contains(&hex_label)
                && res.results[0].reason.contains("관리자 권한"),
            "reason={}",
            res.results[0].reason
        );
        assert!(
            res.results[0]
                .next_action
                .as_deref()
                .is_some_and(|s| s.contains("앱을 닫고 일반 권한으로 다시 연")),
            "next_action={:?}",
            res.results[0].next_action
        );
    }

    let wg_mismatch = write_fake_wg("wg_8a15008e.cmd", 0x8A15_008Eu32 as i32);
    let res_mm = execute_update_plan_with_runtime(
        &paths,
        &normal_plan.plan_id,
        &UpdateExecuteOptions::default(),
        Arc::new(AtomicBool::new(false)),
        &UpdateRuntime {
            winget_exe: Some(wg_mismatch.to_string_lossy().into()),
            mock_running_processes: Some(vec![]),
            mock_running_as_admin: Some(false),
            ..fixed_runtime()
        },
        None,
    )
    .await
    .unwrap();
    assert_eq!(res_mm.failed, 1);
    assert_eq!(
        res_mm.results[0].block_code,
        Some(BlockCode::WingetInstallerTypeMismatch)
    );
    assert!(
        res_mm.results[0].reason.contains("0x8A15008E")
            && res_mm.results[0].reason.contains("설치 형식"),
        "reason={}",
        res_mm.results[0].reason
    );
    assert!(res_mm.results[0].next_action.is_some());
}

#[cfg(windows)]
#[tokio::test]
async fn progress_reports_position_finished_counts_and_waiting() {
    use patchcrab_core::update::{OutcomeCounts, ProgressWait, UpdateProgressEvent};
    let tmp = tempfile::tempdir().unwrap();
    let paths = AppPaths::from_root(tmp.path().join("data"));
    let details = "\
(1/3) Sample Notes [Example.Notes]
Version: 1.0.0
Publisher: Example Org
Origin Source: winget
Installed Scope: User
Installer Category: exe
Available Upgrades:
  winget [2.0.0]
(2/3) Sample Broken [Example.Broken]
Version: 1.0.0
Publisher: Example Org
Origin Source: winget
Installed Scope: Machine
Installer Category: exe
Available Upgrades:
  winget [2.0.0]
(3/3) Sample Gone [Example.Gone]
Version: 1.0.0
Publisher: Example Org
Origin Source: winget
Installed Scope: User
Installer Category: exe
Available Upgrades:
  winget [2.0.0]
";
    let mut apps = patchcrab_core::detect::merge::merge_sources(
        vec![],
        patchcrab_core::detect::winget::parse_winget_details(details, true).unwrap(),
        vec![],
        &HashMap::new(),
        &patchcrab_core::model::AppConfig::default(),
    );
    for (app, name) in apps.iter_mut().zip(["Notes", "Broken", "Gone"]) {
        assert!(app.name.ends_with(name));
        patchcrab_core::status::evaluate_app(app, 3, Utc::now());
    }
    apps[1].registry_arp_id = Some(r"ARP\Machine\X64\SampleBroken".into());

    let setup = b"fake-setup".to_vec();
    let digest = format!("sha256:{}", sha256_hex(&setup));
    let base = spawn_asset_server(HashMap::from([("/setup.exe".to_string(), setup)])).await;
    let mut installer = portable_app("sample-setup-1", r"C:\Sample\Setup", format!("{base}/setup.exe"), Some(digest), false);
    installer.sources = vec![SourceKind::Registry];
    installer.release.as_mut().unwrap().assets[0].name = "FakePortable-2.0.0-setup.exe".into();
    apps.push(installer);

    let ids = apps.iter().map(|a| a.id.clone()).collect::<Vec<_>>();
    save_snap(&paths, apps.clone());
    let planning = UpdateRuntime {
        mock_running_processes: Some(vec![]),
        mock_running_as_admin: Some(false),
        ..fixed_runtime()
    };
    let plan = prepare_update_plan_with_client(&paths, &ids, &HashMap::new(), None, Some(&planning)).await.unwrap();
    // 계획을 만든 뒤 목록에서 없어진 프로그램은 진행 알림 없이 실패로 끝난다.
    apps.remove(2);
    save_snap(&paths, apps);

    let fake_winget = tmp.path().join("winget.cmd");
    fs::write(&fake_winget, "@echo off\r\necho Starting package install...\r\necho %* | findstr Broken >nul && exit /b 1\r\nexit /b 0\r\n").unwrap();
    let fake_setup = tmp.path().join("setup.cmd");
    fs::write(&fake_setup, "@exit /b 0\r\n").unwrap();
    let run = |admin: bool| {
        let (paths, plan_id) = (paths.clone(), plan.plan_id.clone());
        let runtime = UpdateRuntime {
            allow_insecure_localhost: true,
            winget_exe: Some(fake_winget.to_string_lossy().into()),
            mock_installer_command_override: Some(fake_setup.to_string_lossy().into()),
            mock_running_processes: Some(vec![]),
            mock_reprobed_version: Some("2.0.0".into()),
            mock_running_as_admin: Some(admin),
            make_protected: Some(new_folder_in(tmp.path())),
            ..fixed_runtime()
        };
        async move {
            let events = std::sync::Mutex::new(Vec::<UpdateProgressEvent>::new());
            let record = |event| events.lock().unwrap().push(event);
            let summary = execute_update_plan_with_runtime(
                &paths,
                &plan_id,
                // 관리자 권한에서는 현재 사용자용 프로그램의 범위를 따로 확인받는다. 여기서는 진행 표시만 본다.
                &UpdateExecuteOptions { allow_scope_change: admin, ..Default::default() },
                Arc::new(AtomicBool::new(false)),
                &runtime,
                Some(&record),
            )
            .await
            .unwrap();
            assert_eq!((summary.succeeded, summary.failed), (2, 2), "{:?}", summary.results);
            events.into_inner().unwrap()
        }
    };

    let events = run(false).await;
    let counts = |succeeded, failed| OutcomeCounts { succeeded, failed, ..Default::default() };
    let mut seen = events.iter().map(|e| (e.item_index, e.item_total, e.completed)).collect::<Vec<_>>();
    seen.dedup();
    // 권한 확인이나 설치 창이 필요할 수 있는 항목(시스템 전체용 winget, 설치 파일)을 먼저 실행한다.
    assert_eq!(seen, [(1, 4, counts(0, 0)), (2, 4, counts(0, 1)), (3, 4, counts(1, 1))]);
    let waits = |events: &[UpdateProgressEvent]| {
        events.iter().filter(|e| e.stage == "apply").map(|e| e.waiting_for).collect::<Vec<_>>()
    };
    assert_eq!(waits(&events), [Some(ProgressWait::AdminApproval), Some(ProgressWait::InstallerWindow), None]);
    assert!(events.iter().filter(|e| e.stage != "apply").all(|e| e.waiting_for.is_none()));

    // 이미 관리자 권한으로 실행 중이면 권한 확인 창이 뜨지 않는다.
    assert_eq!(waits(&run(true).await), [None, Some(ProgressWait::InstallerWindow), None]);
}

/// SubtitleEdit 5.5.0처럼 이름이 다른 도구와 본체를 함께 올린 릴리스
#[tokio::test]
async fn plan_says_when_the_file_must_be_chosen() {
    let tmp = tempfile::tempdir().unwrap();
    let paths = AppPaths::from_root(tmp.path().join("data"));
    let dir = tmp.path().join("app");
    write_program(&dir, "demo", b"v1");
    let mut app = portable_app("demo-11111111", &dir.to_string_lossy(), "https://example.invalid/a.zip".into(), None, false);
    let mut plan_for = async |name: &str| {
        app.name = name.into();
        let assets = &mut app.release.as_mut().unwrap().assets;
        assets.truncate(1);
        assets.push(assets[0].clone());
        (assets[0].name, assets[1].name) = (format!("SeConv-{PLATFORM}.zip"), format!("SubtitleEdit-{PLATFORM}.zip"));
        save_snap(&paths, vec![app.clone()]);
        let runtime = UpdateRuntime { mock_running_processes: Some(vec![]), ..fixed_runtime() };
        prepare_update_plan_with_client(&paths, &["demo-11111111".into()], &HashMap::new(), None, Some(&runtime)).await.unwrap().items.remove(0)
    };
    let named = plan_for("Subtitle Edit").await;
    assert_eq!(named.selected_asset.unwrap().name, format!("SubtitleEdit-{PLATFORM}.zip"));
    assert_eq!((named.needs_asset_selection, named.block_code), (false, None));
    let unnamed = plan_for("Other").await;
    assert_eq!((unnamed.needs_asset_selection, unnamed.block_code), (true, Some(BlockCode::AssetSelectionRequired)));
    assert_eq!((unnamed.asset_candidates.len(), unnamed.blocked_reason), (2, None));
}

#[tokio::test]
async fn skips_only_the_app_that_does_not_fit_and_reports_run_totals() {
    let tmp = tempfile::tempdir().unwrap();
    let paths = AppPaths::from_root(tmp.path().join("data"));
    let zip = make_zip_bytes(&[("demo.exe", &program(b"v2"))]);
    let digest = format!("sha256:{}", sha256_hex(&zip));
    let base = spawn_asset_server(HashMap::from([("/pkg.zip".to_string(), zip)])).await;
    let ids = ["large-11111111", "small-22222222"];
    let apps = ids.map(|id| {
        let dir = tmp.path().join(id);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("demo.exe"), program(b"v1")).unwrap();
        let mut app =
            portable_app(id, &dir.to_string_lossy(), format!("{base}/pkg.zip"), Some(digest.clone()), false);
        app.name = id.into();
        app.release.as_mut().unwrap().assets[0].size = if id.starts_with("large") { 1 << 40 } else { 128 };
        app
    });
    save_snap(&paths, apps.to_vec());
    let runtime = UpdateRuntime {
        allow_insecure_localhost: true,
        mock_running_processes: Some(vec![]),
        mock_reprobed_version: Some("2.0.0".into()),
        free_disk: Some(Arc::new(|_| Some(1 << 30))),
        ..fixed_runtime()
    };
    let plan = prepare_update_plan_with_client(&paths, &ids.map(String::from), &HashMap::new(), None, Some(&runtime))
        .await
        .unwrap();
    assert_eq!((plan.download.known_bytes, plan.download.unknown_items), ((1 << 40) + 128, 0));
    assert_eq!(plan.download.shortages[0].app_id, ids[0]);

    let totals = std::sync::Mutex::new(Vec::new());
    let on_progress = |ev: UpdateProgressEvent| totals.lock().unwrap().push((ev.run_downloaded_bytes, ev.run_total_bytes));
    let run = execute_update_plan_with_runtime(
        &paths,
        &plan.plan_id,
        &UpdateExecuteOptions::default(),
        Arc::new(AtomicBool::new(false)),
        &runtime,
        Some(&on_progress),
    )
    .await
    .unwrap();
    let of = |id: &str| run.results.iter().find(|r| r.app_id == id).unwrap();
    assert_eq!(of(ids[0]).block_code, Some(BlockCode::DiskSpaceLow));
    assert_eq!(fs::read(tmp.path().join(ids[0]).join("demo.exe")).unwrap(), program(b"v1"));
    assert_eq!(of(ids[1]).outcome, HistoryOutcome::Succeeded, "{}", of(ids[1]).reason);
    assert!(totals.into_inner().unwrap().iter().all(|(done, total)| done <= total && *total == plan.download.known_bytes));
    assert_eq!(fs::read_dir(paths.downloads_staging_dir()).map_or(0, Iterator::count), 0);
}

/// 설치 파일을 ZIP으로만 배포하는 릴리스(CapFrameX 1.9.3)와, 릴리스를 읽지 못한 프로그램
#[cfg(windows)]
#[tokio::test]
async fn runs_the_only_installer_in_a_zip_and_tells_an_unread_release_apart() {
    let tmp = tempfile::tempdir().unwrap();
    let paths = AppPaths::from_root(tmp.path().join("data"));
    let ran = tmp.path().join("ran.txt");
    let installer = tmp.path().join("run.cmd");
    fs::write(&installer, format!("@echo off\r\necho %~1>>\"{0}\"\r\nmore < \"%~1:Zone.Identifier\" >>\"{0}\"\r\nexit /b 0\r\n", ran.display())).unwrap();
    let good = make_zip_bytes(&[("CapFrameXBootstrapper.exe", b"installer".as_slice()), ("README.txt", b"x")]);
    let mixed = make_zip_bytes(&[("setup.exe", b"installer".as_slice()), ("tool.exe", b"x")]);
    let files = HashMap::from([("/good.zip".to_string(), good.clone()), ("/mixed.zip".to_string(), mixed.clone())]);
    let base = spawn_asset_server(files).await;
    let runtime = UpdateRuntime {
        allow_insecure_localhost: true,
        mock_running_processes: Some(vec![]),
        mock_installer_command_override: Some(installer.to_string_lossy().into()),
        mock_reprobed_version: Some("2.0.0".into()),
        ..fixed_runtime()
    };
    let app = |zip: &str, bytes: &[u8]| {
        let url = format!("{base}/{zip}.zip");
        let mut app = portable_app("fake-zip-10101010", &tmp.path().join("inst").to_string_lossy(), url, Some(format!("sha256:{}", sha256_hex(bytes))), false);
        (app.sources, app.installer_kind) = (vec![SourceKind::Registry], InstallerKind::Exe);
        let assets = &mut app.release.as_mut().unwrap().assets;
        let portable = patchcrab_core::model::ReleaseAsset { name: "release_2.0.0_portable.zip".into(), ..assets[0].clone() };
        assets[0].name = "release_2.0.0_installer.zip".into();
        assets.insert(0, portable);
        app
    };
    let plan = async |app: AppEntry| {
        save_snap(&paths, vec![app]);
        prepare_update_plan_with_client(&paths, &["fake-zip-10101010".into()], &HashMap::new(), None, Some(&runtime)).await.unwrap()
    };
    let run = async |plan_id: &str| {
        let options = UpdateExecuteOptions::default();
        execute_update_plan_with_runtime(&paths, plan_id, &options, Arc::new(AtomicBool::new(false)), &runtime, None).await.unwrap().results.remove(0)
    };

    let ready = plan(app("good", &good)).await;
    assert_eq!(ready.items[0].asset_candidates.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["release_2.0.0_installer.zip"]);
    assert_eq!((ready.items[0].block_code, ready.items[0].needs_asset_selection), (None, false));
    let done = run(&ready.plan_id).await;
    assert_eq!(done.outcome, HistoryOutcome::Succeeded, "{}", done.reason);
    assert_eq!((done.artifact_name.as_deref(), done.sha256), (Some("release_2.0.0_installer.zip"), Some(sha256_hex(&good))));
    let log = fs::read_to_string(&ran).unwrap();
    assert!(log.contains("CapFrameXBootstrapper.exe") && log.contains("ZoneId=3"), "{log}");
    assert!(log.starts_with(&*paths.downloads_staging_dir().to_string_lossy()), "{log}");
    fs::remove_file(&ran).unwrap();

    // 관리자 권한이면 관리자만 쓸 수 있는 새 폴더에서 받아 실행하고 지운다. 만들 수 없으면 사용자 폴더로 대신하지 않는다.
    let as_admin = |make| UpdateRuntime { mock_running_as_admin: Some(true), make_protected: Some(make), ..runtime.clone() };
    let run_as_admin = async |runtime: UpdateRuntime| {
        // 관리자 권한에서는 설치 범위를 따로 확인받는다. 여기서는 받은 파일의 위치만 본다.
        let (options, stop) = (UpdateExecuteOptions { allow_scope_change: true, ..Default::default() }, Arc::new(AtomicBool::new(false)));
        execute_update_plan_with_runtime(&paths, &ready.plan_id, &options, stop, &runtime, None).await.unwrap().results.remove(0)
    };
    let done = run_as_admin(as_admin(new_folder_in(tmp.path()))).await;
    assert_eq!(done.outcome, HistoryOutcome::Succeeded, "{}", done.reason);
    let (log, protected) = (fs::read_to_string(&ran).unwrap(), tmp.path().join("protected"));
    assert!(log.starts_with(&*protected.to_string_lossy()) && !protected.exists(), "{log}");
    fs::remove_file(&ran).unwrap();
    // 누가 같은 이름의 폴더를 미리 만들어 두면 쓰지 않는다.
    fs::create_dir(&protected).unwrap();
    let refused = run_as_admin(as_admin(new_folder_in(tmp.path()))).await;
    assert_eq!(refused.outcome, HistoryOutcome::Failed);
    assert!(!ran.exists() && fs::read_dir(&protected).unwrap().next().is_none());
    assert_eq!(fs::read_dir(paths.downloads_staging_dir()).map_or(0, Iterator::count), 0);

    let refused = run(&plan(app("mixed", &mixed)).await.plan_id).await;
    assert_eq!((refused.outcome, refused.block_code), (HistoryOutcome::Failed, Some(BlockCode::UnsupportedAssetFormat)));
    assert!(refused.reason.contains("setup.exe, tool.exe") && !ran.exists(), "{}", refused.reason);

    // 요청 한도로 읽지 못한 릴리스를 배포 파일이 없는 것으로 알리지 않는다.
    let mut unread = app("good", &good);
    unread.release = None;
    unread.check_meta.set_error(Some(patchcrab_core::msg!(GithubRateLimited)));
    let unread = plan(unread).await;
    assert_eq!(unread.items[0].block_code, Some(BlockCode::ReleaseUnread));
    let result = run(&unread.plan_id).await;
    assert_eq!(result.block_code, Some(BlockCode::ReleaseUnread));
    assert!(result.reason.contains("요청 한도"), "{}", result.reason);
}

/// 이전 업데이트에서 넣은 파일이 새 버전에 없으면 이름을 알리고 그대로 둔다.
#[tokio::test]
async fn names_files_that_the_new_version_no_longer_has() {
    let tmp = tempfile::tempdir().unwrap();
    let paths = AppPaths::from_root(tmp.path().join("data"));
    let dir = tmp.path().join("app");
    fs::create_dir_all(&dir).unwrap();
    let main = |version: &[u8]| program(version);
    fs::write(dir.join("demo.exe"), main(b"v1")).unwrap();
    fs::write(dir.join("from-user.dll"), "mine").unwrap();
    fs::write(dir.join("first-install.dll"), "old").unwrap();
    let old: &[&[(&str, &[u8])]] = &[
        &[("demo.exe", &main(b"v2")), ("kept.dll", b"a"), ("플러그인/gone.dll", b"b"), ("edited.dll", b"c")],
        &[("demo.exe", &main(b"v3")), ("KEPT.dll", b"a3")],
        &[("demo.exe", &main(b"v4"))],
    ];
    let zips: Vec<_> = old.iter().map(|files| make_zip_bytes(files)).collect();
    let base = spawn_asset_server(zips.iter().enumerate().map(|(i, zip)| (format!("/{i}.zip"), zip.clone())).collect()).await;
    let update = async |index: usize| {
        let digest = Some(format!("sha256:{}", sha256_hex(&zips[index])));
        let app = portable_app("fake-left-11111111", &dir.to_string_lossy(), format!("{base}/{index}.zip"), digest, false);
        save_snap(&paths, vec![app]);
        let runtime = UpdateRuntime {
            allow_insecure_localhost: true,
            mock_running_processes: Some(vec![]),
            mock_reprobed_version: Some("2.0.0".into()),
            ..fixed_runtime()
        };
        let ids = ["fake-left-11111111".to_string()];
        let plan = prepare_update_plan_with_client(&paths, &ids, &HashMap::new(), None, Some(&runtime)).await.unwrap();
        let (options, stop) = (UpdateExecuteOptions::default(), Arc::new(AtomicBool::new(false)));
        let result = execute_update_plan_with_runtime(&paths, &plan.plan_id, &options, stop, &runtime, None).await.unwrap().results.remove(0);
        assert_eq!(result.outcome, HistoryOutcome::Succeeded, "{}", result.reason);
        result
    };

    // 처음에는 목록이 없으므로 무엇이 남았는지 알 수 없다.
    assert!(update(0).await.leftover_files.is_empty());
    fs::write(dir.join("edited.dll"), "changed by the user").unwrap();
    let second = update(1).await;
    // Linux에서는 대소문자가 다르면 다른 파일이다.
    let expected: &[&str] = if cfg!(windows) { &["플러그인/gone.dll"] } else { &["kept.dll", "플러그인/gone.dll"] };
    assert_eq!(second.leftover_files, expected);
    assert!(["플러그인/gone.dll", "edited.dll", "from-user.dll", "first-install.dll"].iter().all(|file| dir.join(file).exists()));

    // 되돌리면 목록도 이전 버전의 것으로 돌아간다.
    let idle = UpdateRuntime { mock_running_processes: Some(vec![]), ..fixed_runtime() };
    rollback_app_with_runtime(&paths, "fake-left-11111111", second.backup_id.as_deref(), &idle).unwrap();
    assert_eq!(update(2).await.leftover_files, ["kept.dll", "플러그인/gone.dll"]);
}

/// 백업을 보관하지 않으면 실패할 때 되돌리는 데만 쓰고, 새 버전을 확인하면 바로 지운다.
#[tokio::test]
async fn without_kept_backups_an_update_still_restores_on_failure_and_leaves_nothing_behind() {
    let tmp = tempfile::tempdir().unwrap();
    let paths = AppPaths::from_root(tmp.path().join("data"));
    let app_dir = tmp.path().join("app");
    fs::create_dir_all(&app_dir).unwrap();
    fs::write(app_dir.join("demo.exe"), program(b"v1")).unwrap();
    fs::write(app_dir.join("user.dat"), b"safe").unwrap();
    let zip = make_zip_bytes(&[("demo.exe", &program(b"v2")), ("sub.dll", b"dll")]);
    let digest = format!("sha256:{}", sha256_hex(&zip));
    let base = spawn_asset_server(HashMap::from([("/pkg.zip".to_string(), zip)])).await;
    let id = "fake-keep-11111111";
    save_snap(&paths, vec![portable_app(id, &app_dir.to_string_lossy(), format!("{base}/pkg.zip"), Some(digest), false)]);

    let idle = || UpdateRuntime { allow_insecure_localhost: true, mock_running_processes: Some(vec![]), ..fixed_runtime() };
    let keep = |on: bool| {
        let config = AppConfig { keep_backups: on, backup_max_count: 1, ..patchcrab_core::load_config(&paths).unwrap() };
        fs::write(paths.config_path(), serde_json::to_string(&config).unwrap()).unwrap();
    };
    let update = |runtime: UpdateRuntime| {
        let paths = &paths;
        async move {
            let plan = prepare_update_plan_with_client(paths, &[id.into()], &HashMap::new(), None, Some(&runtime)).await.unwrap();
            let stop = Arc::new(AtomicBool::new(false));
            let run = execute_update_plan_with_runtime(paths, &plan.plan_id, &UpdateExecuteOptions::default(), stop, &runtime, None).await.unwrap();
            (plan.items[0].can_rollback, run.results.into_iter().next().unwrap())
        }
    };
    let stored = || stored_backups::list_stored(&paths, &patchcrab_core::load_config(&paths).unwrap()).backups;
    let v2 = || UpdateRuntime { mock_reprobed_version: Some("2.0.0".into()), ..idle() };

    keep(false);
    assert!(stored().is_empty());
    let (offered, failed) = update(UpdateRuntime { fail_portable_on_rel: Some("sub.dll".into()), ..idle() }).await;
    assert_eq!((offered, failed.outcome, failed.can_rollback), (false, HistoryOutcome::Failed, false));
    assert_eq!(fs::read(app_dir.join("demo.exe")).unwrap(), program(b"v1"));
    assert!(!app_dir.join("sub.dll").exists() && stored().is_empty());

    // 새 버전을 확인하지 못하면 백업을 남기지만, 되돌리기는 제공하지 않는다.
    let (_, unsure) = update(UpdateRuntime { mock_reprobed_version: Some("1.0.0".into()), ..idle() }).await;
    assert_eq!((unsure.outcome, unsure.can_rollback, unsure.backup_id), (HistoryOutcome::NeedsVerification, false, None));
    assert_eq!(unsure.next_action_i18n.unwrap().code, MessageCode::NextCheckVersionManually);
    let left = stored();
    assert_eq!(left.len(), 1);
    assert!(stored_backups::restorable_by_app(&paths).is_empty());
    rollback_app_with_runtime(&paths, id, Some(&left[0].backup_id), &idle()).unwrap();
    assert_eq!(fs::read(app_dir.join("demo.exe")).unwrap(), program(b"v1"));

    // 전에 보관한 백업은 개수 한도가 1이어도 그대로 있고, 그 백업으로 되돌리면 이번에 바뀐 파일도 돌아간다.
    keep(true);
    let apps = InventoryStore::new(paths.inventory_path()).load().unwrap().unwrap().apps;
    let expected = stored_backups::estimate_backup_bytes(&apps[0]);
    let (offered, kept) = update(v2()).await;
    assert_eq!((offered, kept.can_rollback), (true, true));
    assert_eq!(stored().iter().find(|b| Some(&b.backup_id) == kept.backup_id.as_ref()).map(|b| b.size_bytes), expected);
    keep(false);
    fs::remove_file(app_dir.join("sub.dll")).unwrap();
    fs::write(app_dir.join("demo.exe"), program(b"v1")).unwrap();
    let before: Vec<_> = stored().into_iter().map(|b| b.backup_id).collect();
    let (_, done) = update(v2()).await;
    assert_eq!((done.outcome, done.can_rollback, done.backup_id), (HistoryOutcome::Succeeded, false, None));
    assert_eq!(fs::read(app_dir.join("demo.exe")).unwrap(), program(b"v2"));
    assert_eq!(stored().into_iter().map(|b| b.backup_id).collect::<Vec<_>>(), before);
    rollback_app_with_runtime(&paths, id, kept.backup_id.as_deref(), &idle()).unwrap();
    assert_eq!(fs::read(app_dir.join("demo.exe")).unwrap(), program(b"v1"));
    assert!(!app_dir.join("sub.dll").exists());
    assert_eq!(fs::read(app_dir.join("user.dat")).unwrap(), b"safe");
}

/// 파일을 바꾸다 실패하고 복원도 하지 못하면, 백업을 보관하지 않는 설정이어도 그 백업이 원래 파일의 하나뿐인 사본이다.
#[tokio::test]
async fn the_backup_of_a_failed_restore_is_never_deleted_on_its_own() {
    let tmp = tempfile::tempdir().unwrap();
    let paths = AppPaths::from_root(tmp.path().join("data"));
    let app_dir = tmp.path().join("app");
    fs::create_dir_all(&app_dir).unwrap();
    fs::write(app_dir.join("demo.exe"), program(b"v1")).unwrap();
    let zip = make_zip_bytes(&[("demo.exe", &program(b"v2")), ("sub.dll", b"dll")]);
    let digest = format!("sha256:{}", sha256_hex(&zip));
    let base = spawn_asset_server(HashMap::from([("/pkg.zip".to_string(), zip)])).await;
    let id = "fake-keep-11111111";
    let mut app = portable_app(id, &app_dir.to_string_lossy(), format!("{base}/pkg.zip"), Some(digest), false);
    save_snap(&paths, vec![app.clone()]);
    let config = AppConfig { keep_backups: false, ..patchcrab_core::load_config(&paths).unwrap() };
    fs::write(paths.config_path(), serde_json::to_string(&config).unwrap()).unwrap();
    let idle = || UpdateRuntime { allow_insecure_localhost: true, mock_running_processes: Some(vec![]), ..fixed_runtime() };
    let runtime = UpdateRuntime { fail_portable_on_rel: Some("sub.dll".into()), fail_rollback_on_rel: Some("demo.exe".into()), ..idle() };
    let plan = prepare_update_plan_with_client(&paths, &[id.into()], &HashMap::new(), None, Some(&runtime)).await.unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let run = execute_update_plan_with_runtime(&paths, &plan.plan_id, &UpdateExecuteOptions::default(), stop, &runtime, None).await.unwrap();
    assert_eq!(run.results[0].reason_i18n.as_ref().unwrap().code, MessageCode::ResultReplaceRestoreFailed);
    assert_eq!(fs::read(app_dir.join("demo.exe")).unwrap(), program(b"v2"));

    // 실행 파일은 새 버전이라 목록에는 업데이트된 것으로 나온다. 다음 실행은 시작하면서 남은 백업을 정리한다.
    app.installed_version_raw = Some("2.0.0".into());
    save_snap(&paths, vec![app]);
    drop(patchcrab_core::update::RunLock::acquire(&paths).await.unwrap());
    let left = stored_backups::list_stored(&paths, &config).backups;
    assert_eq!(left.iter().map(|b| (Some(&b.backup_id), b.restorable)).collect::<Vec<_>>(), [(run.results[0].backup_id.as_ref(), true)]);

    // 되돌리는 데도 실패하면 일부만 바뀐 것이므로 여전히 남긴다.
    rollback_app_with_runtime(&paths, id, None, &idle()).unwrap();
    assert_eq!(fs::read(app_dir.join("demo.exe")).unwrap(), program(b"v1"));
    assert!(!app_dir.join("sub.dll").exists());
}

/// 되돌리기를 시작한 임시 백업은 도중에 멈춰도 저절로 지워지지 않는다.
#[tokio::test]
async fn a_temporary_backup_is_kept_once_a_rollback_starts() {
    let tmp = tempfile::tempdir().unwrap();
    let paths = AppPaths::from_root(tmp.path().join("data"));
    let (app_dir, stage) = (tmp.path().join("app"), tmp.path().join("stage"));
    for (dir, text) in [(&app_dir, b"v1"), (&stage, b"v2")] {
        fs::create_dir_all(dir).unwrap();
        fs::write(dir.join("demo.exe"), program(text)).unwrap();
    }
    let id = "fake-keep-11111111";
    let mut app = portable_app(id, &app_dir.to_string_lossy(), "http://127.0.0.1/pkg.zip".into(), None, false);
    app.installed_version_raw = Some("2.0.0".into());
    save_snap(&paths, vec![app]);
    let mut made = patchcrab_core::update::backup::create_portable_backup(id, "Demo", Some("1.0.0"), &app_dir, &paths.backups_dir()).unwrap();
    patchcrab_core::update::backup::apply_portable_overlay(&stage, &app_dir, &mut made, None).unwrap();
    made.delete_after = Some("2.0.0".into());
    patchcrab_core::update::backup::save_backup_meta(&made).unwrap();
    let runtime = UpdateRuntime { fail_rollback_on_rel: Some("demo.exe".into()), mock_running_processes: Some(vec![]), ..fixed_runtime() };
    assert!(rollback_app_with_runtime(&paths, id, None, &runtime).is_err());
    drop(patchcrab_core::update::RunLock::acquire(&paths).await.unwrap());
    assert_eq!(patchcrab_core::update::backup::list_active_backups_for_app(&paths.backups_dir(), id).len(), 1);
}

/// 제작자가 설치 파일의 버전을 올리지 않은 릴리스. 받은 파일이 그 릴리스의 파일이고 실제로 설치된 흔적이 있을 때만 설치한 것으로 끝낸다.
#[cfg(windows)]
#[tokio::test]
async fn an_installer_that_reports_an_old_version_is_recorded_as_the_release() {
    use patchcrab_core::update::HistoryStore;
    use patchcrab_core::update::install_sign::InstallSign;
    let tmp = tempfile::tempdir().unwrap();
    // 옮긴 파일은 언어 파일(`.mui`)이 없어 다른 버전 값이 읽히므로 복사본에서 읽는다.
    let installer = tmp.path().join("setup.exe");
    fs::copy(std::path::Path::new(&std::env::var("SystemRoot").unwrap()).join("System32").join("lz32.dll"), &installer).unwrap();
    let own = patchcrab_core::detect::pe_version::read_pe_metadata(&installer).unwrap().best_version().unwrap();
    let payload = fs::read(&installer).unwrap();
    let digest = format!("sha256:{}", sha256_hex(&payload));
    let base = spawn_asset_server(HashMap::from([("/setup.exe".to_string(), payload)])).await;
    // 제거 목록 대신 `reg` 폴더에 등록을 둔다. 폴더의 `written`은 등록을 마지막으로 쓴 시각이다.
    let register = "echo 2>\"%~dp0reg\\written\"\r\n";
    let replace_exe = "echo new program>\"%~dp0app\\demo.exe\"\r\n";
    let recreate = format!("rmdir /s /q \"%~dp0reg\"\r\nmkdir \"%~dp0reg\"\r\n{register}{replace_exe}");
    // 설치 창을 띄우는 파일을 따로 실행하고, 그 결과와 관계없이 0으로 끝난다.
    let bootstrap = "start \"\" /b cmd /c exit 1602\r\nping -n 2 127.0.0.1 >nul\r\n";
    use InstallSign::{FileChanged, NotFound, RegistryWritten};
    use MessageCode::{ResultInstalledOwnVersion as Installed, ResultInstallerSaysOldVersion as SaysOld, ResultVersionNotConfirmed as Unsure};
    // (설치 전 등록된 버전, 설치 파일이 하는 일, 종료 코드, GitHub의 해시, 결과, 문장과 확인한 근거)
    let cases = [
        // 등록을 지우고 다시 만드는 설치 파일(Inno Setup, Windows Installer)
        (own.as_str(), recreate.as_str(), 0, Some(&digest), HistoryOutcome::Succeeded, Some((Installed, RegistryWritten))),
        // 등록에 같은 값만 다시 써서 쓰기 시각이 그대로인 설치 파일(NSIS, Squirrel)
        (own.as_str(), replace_exe, 0, Some(&digest), HistoryOutcome::Succeeded, Some((Installed, FileChanged))),
        ("1.0.0", register, 0, Some(&digest), HistoryOutcome::Succeeded, Some((Installed, RegistryWritten))),
        (own.as_str(), register, 0, None, HistoryOutcome::NeedsVerification, Some((SaysOld, RegistryWritten))),
        // 취소했는데 0으로 끝남
        (own.as_str(), "", 0, Some(&digest), HistoryOutcome::NeedsVerification, Some((Unsure, NotFound))),
        ("1.0.0", "", 0, Some(&digest), HistoryOutcome::NeedsVerification, Some((Unsure, NotFound))),
        (own.as_str(), bootstrap, 0, Some(&digest), HistoryOutcome::NeedsVerification, Some((Unsure, NotFound))),
        (own.as_str(), "", 1, Some(&digest), HistoryOutcome::Failed, None),
        (own.as_str(), "", 1223, Some(&digest), HistoryOutcome::UserCancelled, None),
    ];
    for (i, (before, work, exit_code, digest, outcome, expected)) in cases.into_iter().enumerate() {
        let paths = AppPaths::from_root(tmp.path().join(format!("data{i}")));
        let id = "own-version-12345678";
        for (file, text) in [("app\\demo.exe", "old program"), ("reg\\written", "")] {
            fs::create_dir_all(tmp.path().join(file).parent().unwrap()).unwrap();
            fs::write(tmp.path().join(file), text).unwrap();
        }
        let command = tmp.path().join("installer.cmd");
        fs::write(&command, format!("@echo off\r\n{work}exit /b {exit_code}\r\n")).unwrap();
        let mut app = portable_app(id, &tmp.path().join("app").to_string_lossy(), format!("{base}/setup.exe"), digest.cloned(), false);
        app.sources = vec![SourceKind::Registry];
        app.registry_arp_id = Some(r"ARP\User\X64\Own".into());
        app.executable_path = Some(tmp.path().join("app").join("demo.exe").to_string_lossy().into_owned());
        app.installed_version_raw = Some(before.into());
        let written = tmp.path().join("reg").join("written");
        let release = app.release.as_mut().unwrap();
        release.tag_name = "v99.0".into();
        release.assets[0].name = "FakeApp-win-x64-setup.exe".into();
        app.latest_version_raw = Some("v99.0".into());
        save_snap(&paths, vec![app]);
        let quiet = || UpdateRuntime { mock_running_processes: Some(vec![]), ..fixed_runtime() };
        let plan = prepare_update_plan_with_client(&paths, &[id.into()], &HashMap::new(), None, Some(&quiet())).await.unwrap();
        let run = execute_update_plan_with_runtime(
            &paths,
            &plan.plan_id,
            &UpdateExecuteOptions { allow_unverified: true, ..Default::default() },
            Arc::new(AtomicBool::new(false)),
            &UpdateRuntime {
                allow_insecure_localhost: true,
                mock_installer_command_override: Some(command.to_string_lossy().into_owned()),
                mock_reprobed_version: Some(own.clone()),
                read_written_at: Some(Arc::new(move |_| Some(fs::metadata(&written).ok()?.modified().ok()?.into()))),
                ..quiet()
            },
            None,
        )
        .await
        .unwrap();
        let result = &run.results[0];
        assert_eq!(result.outcome, outcome, "{i}: {}", result.reason);
        let saved = &HistoryStore::new(paths.history_path()).load().unwrap()[0];
        assert_eq!(saved.version_after.as_ref(), Some(&own), "{i}");
        if let Some((code, sign)) = expected {
            assert_eq!((result.reason_i18n.as_ref().unwrap().code, result.install_sign, saved.install_sign), (code, Some(sign), Some(sign)), "{i}");
        }
        if outcome == HistoryOutcome::Succeeded {
            assert_eq!((saved.to_version.as_deref(), saved.target_version.as_deref(), saved.exit_code), (Some("v99.0"), Some("v99.0"), Some(0)));
            assert_eq!(result.next_action, None);
        }
    }
}

/// Windows의 확인 창에서 취소하면 설치 파일이 시작되지 않는다. 그사이 버전이 바뀌거나 프로그램이 없어졌어도 이 실행의 결과가 아니다.
#[cfg(windows)]
#[tokio::test]
async fn a_cancelled_windows_prompt_always_ends_as_cancelled() {
    let tmp = tempfile::tempdir().unwrap();
    let base = spawn_asset_server(HashMap::from([("/setup.exe".to_string(), program(b"setup"))])).await;
    for (i, (admin, now)) in [(false, "2.0.0"), (false, "1.0.0"), (true, "2.0.0")].into_iter().enumerate() {
        let paths = AppPaths::from_root(tmp.path().join(format!("data{i}")));
        let id = "prompt-12345678";
        let mut app = portable_app(id, &tmp.path().join("app").to_string_lossy(), format!("{base}/setup.exe"), None, false);
        app.sources = vec![SourceKind::Registry];
        app.release.as_mut().unwrap().assets[0].name = "FakeApp-win-x64-setup.exe".into();
        save_snap(&paths, vec![app]);
        let runtime = UpdateRuntime {
            allow_insecure_localhost: true,
            mock_running_processes: Some(vec![]),
            mock_running_as_admin: Some(admin),
            mock_prompt_cancelled: true,
            mock_reprobed_version: Some(now.into()),
            make_protected: Some(new_folder_in(&paths.cache_dir)),
            ..fixed_runtime()
        };
        let plan = prepare_update_plan_with_client(&paths, &[id.into()], &HashMap::new(), None, Some(&runtime)).await.unwrap();
        fs::create_dir_all(&paths.cache_dir).unwrap();
        let options = UpdateExecuteOptions { allow_unverified: true, allow_scope_change: true, ..Default::default() };
        let stop = Arc::new(AtomicBool::new(false));
        let run = execute_update_plan_with_runtime(&paths, &plan.plan_id, &options, stop, &runtime, None).await.unwrap();
        let result = &run.results[0];
        assert_eq!((result.outcome, result.block_code), (HistoryOutcome::UserCancelled, Some(BlockCode::UserCancelled)), "{i}: {}", result.reason);
        // 어느 창에서 취소했는지 모르므로 관리자 권한을 거절했다고 하지 않는다.
        assert_eq!(result.reason_i18n.as_ref().unwrap().code, MessageCode::ResultPromptCancelled, "{i}");
        assert_eq!((run.user_cancelled, run.failed, run.succeeded), (1, 0, 0));
    }
}

/// 앱을 껐다 켠 뒤 남아 있던 파일을 이어받고, 그 사실을 진행 상황으로 알린다. 관리자 권한이면 그 폴더를 쓰지 않는다.
#[tokio::test]
async fn continues_a_download_left_by_an_earlier_run() {
    for as_admin in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_root(tmp.path().join("data"));
        let zip = make_zip_bytes(&[("demo.exe", &program(b"v2"))]);
        let digest = sha256_hex(&zip);
        let base = spawn_asset_server(HashMap::from([("/pkg.zip".to_string(), zip.clone())])).await;
        let dir = tmp.path().join("app");
        write_program(&dir, "demo", b"v1");
        let url = format!("{base}/pkg.zip");
        let app = portable_app("demo-11111111", &dir.to_string_lossy(), url.clone(), Some(format!("sha256:{digest}")), false);
        save_snap(&paths, vec![app]);

        let left = tmp.path().join("left.zip");
        fs::write(&left, &zip).unwrap();
        let store = patchcrab_core::update::resume::ResumeStore::new(&paths);
        store.keep_finished(&url, &left, &digest);
        assert_eq!(store.find(&url, Some(&digest)).unwrap().downloaded_bytes, zip.len() as u64);

        let runtime = UpdateRuntime {
            allow_insecure_localhost: true,
            mock_running_processes: Some(vec![]),
            mock_running_as_admin: Some(as_admin),
            #[cfg(windows)]
            make_protected: Some(new_folder_in(tmp.path())),
            ..fixed_runtime()
        };
        let plan = prepare_update_plan_with_client(&paths, &["demo-11111111".into()], &HashMap::new(), None, Some(&runtime)).await.unwrap();
        let resumed = std::sync::Mutex::new(None);
        let on_progress = |ev: UpdateProgressEvent| {
            if let Some(from) = ev.resumed_from {
                *resumed.lock().unwrap() = Some(from);
            }
        };
        let (options, stop) = (UpdateExecuteOptions { allow_unverified: true, ..Default::default() }, Arc::new(AtomicBool::new(false)));
        let run = execute_update_plan_with_runtime(&paths, &plan.plan_id, &options, stop, &runtime, Some(&on_progress)).await.unwrap();
        assert_eq!(run.results[0].outcome, HistoryOutcome::Succeeded, "{}", run.results[0].reason);
        assert_eq!(resumed.into_inner().unwrap(), (!as_admin).then_some(zip.len() as u64));
        assert_eq!(store.find(&url, None).is_some(), as_admin, "일반 권한에서 받은 뒤에는 남기지 않는다.");
    }
}
