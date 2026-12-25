//! @file update_e2e.rs
//! @brief 2단계 업데이트 실행 경로 통합 검증(임시 가짜 프로그램 · 로컬 모의 서버 · 가짜 winget)

use appkeep_core::model::{
    AppEntry, AppStatus, CheckMeta, InstallerKind, InventorySnapshot, LinkEvidence,
    ManagementChannel, ReleaseAsset, ReleaseInfo, RepoLink, SCHEMA_VERSION, SourceKind, WingetInfo,
};
use appkeep_core::state::{AppPaths, InventoryStore};
use appkeep_core::update::{
    BlockCode, HistoryOutcome, SignerComparison, UpdateExecuteOptions, UpdateMethod, UpdateRuntime,
    execute_update_plan_with_runtime, prepare_update_plan_with_client, rollback_app,
    rollback_app_with_runtime,
};
use chrono::Utc;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Write;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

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
                let mut buf = [0u8; 2048];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                if n == 0 {
                    return;
                }
                let req = String::from_utf8_lossy(&buf[..n]);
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
            });
        }
    });
    format!("http://127.0.0.1:{}", addr.port())
}

fn portable_app(id: &str, dir: &str, asset_url: String, digest: Option<String>, owner_changed: bool) -> AppEntry {
    let exe = format!(r"{dir}\demo.exe");
    AppEntry {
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
            owner: "new-org".into(),
            repo: "fake-portable".into(),
            full_name: "new-org/fake-portable".into(),
            html_url: "https://github.com/new-org/fake-portable".into(),
            original_full_name: owner_changed.then(|| "old-org/fake-portable".into()),
            owner_changed,
            repo_renamed: false,
            evidence: LinkEvidence::UserManual,
        }),
        release: Some(ReleaseInfo {
            tag_name: "v2.0.0".into(),
            display_version: "2.0.0".into(),
            name: None,
            published_at: Some("2026-12-01T00:00:00Z".into()),
            age_days: Some(20),
            prerelease: false,
            html_url: "https://github.com/new-org/fake-portable/releases/tag/v2.0.0".into(),
            release_notes: None,
            assets: vec![ReleaseAsset {
                name: "FakePortable-win-x64-portable.zip".into(),
                size: 128,
                download_url: asset_url,
                digest,
                content_type: None,
            }],
        }),
        candidates: vec![],
        ignored: false,
        skipped_version: None,
        suggest_checked_at: None,
        suggest_eligible: false,
        disambiguator: None,
        protected: false,
        modified_warning: None,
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
            warnings: vec![],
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
    fs::write(app_dir.join("demo.exe"), b"v1").unwrap();
    fs::write(app_dir.join("config.ini"), b"keep=me").unwrap();

    let zip_bytes = make_zip_bytes(&[
        ("FakePortable-v2/demo.exe", b"v2"),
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
            ..Default::default()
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
        ..Default::default()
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
    assert_eq!(fs::read(app_dir.join("demo.exe")).unwrap(), b"v2");
    assert_eq!(fs::read(app_dir.join("config.ini")).unwrap(), b"keep=me");
    assert!(app_dir.join("extra.dll").exists());

    // 되돌리기 검증
    rollback_app(&paths, "fake-port-11111111", run.results[0].backup_id.as_deref()).unwrap();
    assert_eq!(fs::read(app_dir.join("demo.exe")).unwrap(), b"v1");
    assert!(!app_dir.join("extra.dll").exists());
    assert_eq!(fs::read(app_dir.join("config.ini")).unwrap(), b"keep=me");
}

#[tokio::test]
async fn portable_blocks_plan_drift_running_app_owner_change_and_restores_on_mid_failure() {
    let tmp = tempfile::tempdir().unwrap();
    let paths = AppPaths::from_root(tmp.path().join("data"));
    let app_dir = tmp.path().join("app");
    fs::create_dir_all(&app_dir).unwrap();
    fs::write(app_dir.join("demo.exe"), b"v1").unwrap();
    fs::write(app_dir.join("user.dat"), b"safe").unwrap();

    let zip_bytes = make_zip_bytes(&[("demo.exe", b"v2"), ("sub.dll", b"dll")]);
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
            ..Default::default()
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
            ..Default::default()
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
            ..Default::default()
        },
        None,
    )
    .await
    .unwrap();
    assert_eq!(mid_fail.failed, 1);
    assert_eq!(fs::read(app_dir.join("demo.exe")).unwrap(), b"v1");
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
            ..Default::default()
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
            ..Default::default()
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
            ..Default::default()
        },
        None,
    )
    .await
    .unwrap();
    assert_eq!(o_block.failed, 1);
    assert!(o_block.results[0].reason.contains("소유자"));
}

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
        }),
        github: Some(RepoLink {
            owner: "acme".into(),
            repo: "fake".into(),
            full_name: "acme/fake".into(),
            html_url: "https://github.com/acme/fake".into(),
            original_full_name: None,
            owner_changed: false,
            repo_renamed: false,
            evidence: LinkEvidence::UserManual,
        }),
        release: None,
        candidates: vec![],
        ignored: false,
        skipped_version: None,
        suggest_checked_at: None,
        suggest_eligible: false,
        disambiguator: None,
        protected: false,
        modified_warning: None,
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
            ..Default::default()
        }),
    )
    .await
    .unwrap();
    // 양쪽에 있으면 winget 기본
    assert_eq!(plan.items[0].method, UpdateMethod::Winget);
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
            ..Default::default()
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
            ..Default::default()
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
            ..Default::default()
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
            ..Default::default()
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
    fs::write(app_dir.join("tool.exe"), b"v1").unwrap();
    fs::write(app_dir.join("config.ini"), b"mode=user").unwrap();

    // 7번: 폴더형 무설치 프로그램에 단일 exe 자산(tool-v2.0-x64.exe)을 받아도 기존 tool.exe로 교체
    let mut files = HashMap::new();
    files.insert("/tool-v2.0-x64.exe".into(), b"v2-single".to_vec());
    let base = spawn_asset_server(files).await;
    let mut app = portable_app(
        "fake-single-55555555",
        &app_dir.to_string_lossy(),
        format!("{base}/tool-v2.0-x64.exe"),
        Some(format!("sha256:{}", sha256_hex(b"v2-single"))),
        false,
    );
    app.executable_path = Some(app_dir.join("tool.exe").to_string_lossy().to_string());
    app.release.as_mut().unwrap().assets[0].name = "tool-v2.0-x64.exe".into();
    save_snap(&paths, vec![app.clone()]);

    let plan = prepare_update_plan_with_client(
        &paths,
        &["fake-single-55555555".into()],
        &HashMap::new(),
        None,
        Some(&UpdateRuntime {
            mock_running_processes: Some(vec![]),
            ..Default::default()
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
            ..Default::default()
        },
        None,
    )
    .await
    .unwrap();
    assert_eq!(run.succeeded, 1);
    assert_eq!(fs::read(app_dir.join("tool.exe")).unwrap(), b"v2-single");
    assert!(!app_dir.join("tool-v2.0-x64.exe").exists());
    let bk_id = run.results[0].backup_id.clone().unwrap();

    // 6번: 되돌리기 — 실행 중 차단, 경로 불일치 차단, 도중 실패 시 직전 상태 복원
    let rb_running = rollback_app_with_runtime(
        &paths,
        "fake-single-55555555",
        Some(&bk_id),
        &UpdateRuntime {
            mock_running_processes: Some(vec!["tool.exe".into()]),
            ..Default::default()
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
            ..Default::default()
        },
    );
    assert!(rb_mid_fail.is_err());
    assert_eq!(fs::read(app_dir.join("tool.exe")).unwrap(), b"v2-single");

    // 5번 + 17번: ZIP 업데이트 설정 보존 + 복원 실패 시 백업 폴더 안내 및 백업 유지
    // (tool.exe가 먼저 덮어씌워진 뒤 z_extra.dll에서 실패하도록 이름순 배치)
    let zip_bytes = make_zip_bytes(&[
        ("tool.exe", b"v3-zip"),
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
    zip_app.release.as_mut().unwrap().assets[0].name = "Tool-v3-win-x64.zip".into();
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
            ..Default::default()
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
            ..Default::default()
        },
        None,
    )
    .await
    .unwrap();
    assert_eq!(rb_fail_run.failed, 1);
    assert!(rb_fail_run.results[0].reason.contains("자동 복원 실패"));
    assert!(rb_fail_run.results[0].backup_id.is_some());
    assert!(rb_fail_run.results[0].can_rollback);
    assert!(rb_fail_run.results[0]
        .next_action
        .as_deref()
        .unwrap_or("")
        .contains("backups"));

    // 20번: 손상된 history.json이 있어도 업데이트 결과는 성공하고 경고만 반환됨
    fs::write(paths.history_path(), b"{broken-history").unwrap();
    fs::write(app_dir.join("tool.exe"), b"v2-single").unwrap();
    let cfg_run = execute_update_plan_with_runtime(
        &paths,
        &z_plan.plan_id,
        &UpdateExecuteOptions::default(),
        Arc::new(AtomicBool::new(false)),
        &UpdateRuntime {
            allow_insecure_localhost: true,
            mock_running_processes: Some(vec![]),
            mock_reprobed_version: Some("3.0.0".into()),
            ..Default::default()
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

            let unsigned_zip = make_zip_bytes(&[("demo.exe", b"MZ-unsigned")]);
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
                    ..Default::default()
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
                    ..Default::default()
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
        }),
        github: None,
        release: None,
        candidates: vec![],
        ignored: false,
        skipped_version: None,
        suggest_checked_at: None,
        suggest_eligible: false,
        disambiguator: None,
        protected: false,
        modified_warning: None,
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
            ..Default::default()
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
            ..Default::default()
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
            ..Default::default()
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
            ..Default::default()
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
            ..Default::default()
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
            ..Default::default()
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
            ..Default::default()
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
            ..Default::default()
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

    // 13번: 설치형에 zip만 있을 때 우회 불가 차단
    let mut zip_only_app = portable_app(
        "fake-ziponly-20202020",
        &tmp.path().join("inst2").to_string_lossy(),
        "https://example.invalid/installer.zip".into(),
        None,
        false,
    );
    zip_only_app.sources = vec![SourceKind::Registry];
    zip_only_app.installer_kind = InstallerKind::Exe;
    zip_only_app.release.as_mut().unwrap().assets[0].name = "Sample-2.0.0-win-x64-installer.zip".into();
    save_snap(&paths, vec![zip_only_app]);
    let zo_plan = prepare_update_plan_with_client(
        &paths,
        &["fake-ziponly-20202020".into()],
        &HashMap::new(),
        None,
        Some(&UpdateRuntime {
            mock_running_processes: Some(vec![]),
            ..Default::default()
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
            ..Default::default()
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
            ..Default::default()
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
            ..Default::default()
        },
        None,
    )
    .await
    .unwrap();
    assert_eq!(r5.failed, 1);
    assert!(
        r5.results[0]
            .reason
            .contains("설치가 끝나지 않음(취소했거나 실패함")
    );
}

#[tokio::test]
async fn repro_noop_portable_outcomes_delete_unused_backup_and_preserve_prior_backup() {
    let tmp = tempfile::tempdir().unwrap();
    let paths = AppPaths::from_root(tmp.path().join("data"));
    let app_dir = tmp.path().join("app");
    fs::create_dir_all(&app_dir).unwrap();
    fs::write(app_dir.join("demo.exe"), b"v1").unwrap();

    let zip_v2 = make_zip_bytes(&[("demo.exe", b"v2")]);
    let zip_v3 = make_zip_bytes(&[("demo.exe", b"v3"), ("extra.dll", b"dll3")]);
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
            ..Default::default()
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
            ..Default::default()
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
            ..Default::default()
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
            ..Default::default()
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
    let listed = appkeep_core::update::backup::list_backups_for_app(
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
    fs::write(app_dir.join("demo.exe"), b"v1").unwrap();

    let zip_v2 = make_zip_bytes(&[("demo.exe", b"v2")]);
    let zip_v3 = make_zip_bytes(&[("demo.exe", b"v3")]);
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
            ..Default::default()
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
            ..Default::default()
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
            ..Default::default()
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
            ..Default::default()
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
            ..Default::default()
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
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(fs::read(app_dir.join("demo.exe")).unwrap(), b"v2");
    assert!(
        rollback_app_with_runtime(
            &paths,
            "fake-seq-22222222",
            Some(&bk2),
            &UpdateRuntime {
                mock_running_processes: Some(vec![]),
                ..Default::default()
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
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(fs::read(app_dir.join("demo.exe")).unwrap(), b"v1");
}
