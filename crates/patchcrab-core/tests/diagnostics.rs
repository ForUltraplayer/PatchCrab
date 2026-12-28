//! @file diagnostics.rs
//! @brief 진단 파일만으로 실패 원인을 찾을 수 있는지, 개인 정보가 없는지, 도중에 꺼진 실행을 알리는지 확인하는 통합 시험

mod common;

use patchcrab_core::diagnostics::bundle::{self, Options};
#[cfg(windows)]
use patchcrab_core::diagnostics::log::log_dir;
use patchcrab_core::diagnostics::log::{RunKind, install_panic_hook, log_files};
use patchcrab_core::diagnostics::run::{Recorder, recover_with};
use patchcrab_core::load_config;
use patchcrab_core::message::MessageCode;
use patchcrab_core::model::AppConfig;
use patchcrab_core::update::{HistoryOutcome, HistoryStore, InstallState, RunLock, backup, stored_backups};
#[cfg(windows)]
use patchcrab_core::update::{UpdateExecuteOptions, UpdateRuntime};
#[cfg(windows)]
use common::FAILED;
use common::Pc;
use serde_json::Value;
use std::fs;
use std::io::Read;
use std::path::Path;

fn unzip(path: &Path) -> Vec<(String, String)> {
    let mut zip = zip::ZipArchive::new(fs::File::open(path).unwrap()).unwrap();
    (0..zip.len())
        .map(|i| {
            let mut file = zip.by_index(i).unwrap();
            let mut text = String::new();
            file.read_to_string(&mut text).unwrap();
            (file.name().unwrap().into_owned(), text)
        })
        .collect()
}

/// 기존 버전을 지운 뒤 새 설치 파일이 코드 2로 끝난 실제 사례(Anaconda3)를 이름만 바꿔 옮겼다.
#[cfg(windows)]
#[tokio::test]
async fn a_bundle_alone_shows_what_failed_and_hides_the_rest() {
    let pc = Pc::new();
    let logs = pc.path("diag");
    fs::create_dir_all(&logs).unwrap();
    let source = pc.path("winget-source.log");
    fs::write(
        &source,
        "1 <I> [CORE] WinGet, version [1.30.320]\n\
         2 <I> [CLI ] WinGet invoked with arguments: 'upgrade' '--id' 'Acme.Snake3' '--exact'\n\
         3 <I> [REPO] Opening database for ReadWrite at 'C:\\Users\\Some Body\\installed.db'\n\
         4 <I> [CLI ] Uninstall log at C:\\Users\\Some Body\\Temp\\x.log\n\
         5 <E> [CLI ] Installer failed with exit code: 2\n\
         6 <E> [CLI ] Terminating context: 0x8a150006\n",
    )
    .unwrap();
    let mut app = pc.install("Snake3");
    app.note = Some("비밀 메모".into());
    let mut other = pc.install("Neighbor");
    other.id = "neighbor-99999999".into();
    let runtime = UpdateRuntime {
        winget_log_dir: Some(logs.clone()),
        ..pc.runtime(&format!(
            "del /q \"%~dp0arp\\Snake3\" \"%~dp0Snake3\\Uninstall.exe\"\r\ncopy /y \"{}\" \"{}\" >nul\r\n\
             echo Installer failed with exit code: 2\r\nexit /b {FAILED}",
            source.display(),
            logs.join("WinGet-new.log").display()
        ))
    };
    let id = app.id.clone();
    pc.save(vec![app, other]);
    let plan = patchcrab_core::update::prepare_update_plan_with_client(
        &pc.paths,
        std::slice::from_ref(&id),
        &Default::default(),
        None,
        Some(&runtime),
    )
    .await
    .unwrap();
    let summary = pc.run(&plan, &UpdateExecuteOptions::default(), &runtime).await;
    assert_eq!(summary.results[0].install_state, Some(InstallState::Removed));

    // 프로그램을 지정하지 않아도 최근에 실패한 것을 고른다.
    let made = bundle::build(&pc.paths, &Options { language: "ko", ..Default::default() }).await.unwrap();
    assert_eq!(made.apps, ["Snake3"]);
    let target = pc.path("진단.zip");
    made.write(&target).unwrap();
    let files = unzip(&target);
    let file = |name: &str| &files.iter().find(|(n, _)| n.starts_with(name)).unwrap_or_else(|| panic!("{name}")).1;

    // 원인: 어느 단계에서 어떤 명령이 어떤 코드로 끝났고, 무엇을 근거로 삭제됨으로 판정했는지
    let events: Vec<Value> = file("log.jsonl").lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    let event = |name: &str| events.iter().find(|e| e["event"] == name).unwrap_or_else(|| panic!("{name}"));
    let command = event("command");
    assert_eq!((command["exit_code"].as_i64(), command["installer_exit_code"].as_str()), (Some(i64::from(FAILED)), Some("2")));
    assert!(command["args"].as_array().unwrap().iter().any(|a| a == "Acme.Snake3"));
    let finished = event("item_finished");
    assert_eq!((&finished["install_state"], &finished["state_basis"]), (&"removed".into(), &"registry_missing".into()));
    assert_eq!(finished["run_id"], summary.run_id.as_str());
    let history: Value = serde_json::from_str(file("history.json")).unwrap();
    assert_eq!(history[0]["run_id"], summary.run_id.as_str());
    let excerpt = file("winget/");
    assert!(excerpt.contains("0x8a150006") && excerpt.contains(r"C:\Users\<user>\Temp\x.log"), "{excerpt}");
    assert!(!excerpt.contains("installed.db"));
    let plan: Value = serde_json::from_str(file("plan.json")).unwrap();
    assert!(plan[0]["item"].get("running").is_none() && plan[0]["item"]["upgrade_behavior"].is_string());
    let system: Value = serde_json::from_str(file("system.json")).unwrap();
    assert!(system["patchcrab"]["commit"].is_string() && system["windows"]["build"].is_string(), "{system}");

    // 들어가면 안 되는 것
    let names = ["USERNAME", "COMPUTERNAME"].map(|n| std::env::var(n).unwrap_or_default().to_lowercase());
    for (name, text) in &files {
        for hidden in ["비밀 메모", "Neighbor", "Some Body"] {
            assert!(!text.contains(hidden), "{name}: {hidden}");
        }
        for own in names.iter().filter(|n| n.len() > 2) {
            assert!(!text.to_lowercase().split(|c: char| !c.is_alphanumeric() && c != '-').any(|w| w == own), "{name}: 이름");
        }
    }
    assert!(made.redactions > 0);

    let text = bundle::problem_text(&pc.paths, &id).unwrap();
    for part in ["Acme.Snake3", "result_app_removed", "0x8A150006", "removed", &summary.run_id] {
        assert!(text.contains(part), "{part}\n{text}");
    }
}

/// 계정이 `admin`이고 PC가 `MSI`이면 필드 이름, 코드, 패키지 ID에도 같은 낱말이 들어 있다. 가려도 원인을 읽을 수 있어야 한다.
/// 이름은 환경 변수에서 읽으므로 이 시험만 다른 프로세스로 다시 실행한다.
#[cfg(windows)]
#[tokio::test]
async fn common_words_as_names_do_not_break_the_bundle() {
    const CHILD: &str = "PATCHCRAB_TEST_COMMON_NAMES";
    if std::env::var_os(CHILD).is_none() {
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "common_words_as_names_do_not_break_the_bundle", "--nocapture"])
            .envs([(CHILD, "1"), ("USERNAME", "admin"), ("COMPUTERNAME", "MSI"), ("USERDOMAIN", "MSI"), ("USERPROFILE", r"C:\Users\admin")])
            .output()
            .unwrap();
        assert!(out.status.success(), "{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        return;
    }
    let pc = Pc::new();
    let logs = pc.path("diag");
    fs::create_dir_all(&logs).unwrap();
    let source = pc.path("winget-source.log");
    fs::write(
        &source,
        "1 <I> [CLI ] WinGet invoked with arguments: 'upgrade' '--id' 'MSI.Afterburner' '--exact'\n\
         2 <I> [CLI ] Found one app. App id: MSI.Afterburner App name: MSI Afterburner\n\
         3 <I> [CLI ] Manifest fields: Name [MSI Afterburner], Version [2.0.0]\n\
         4 <I> [CLI ] Path: C:\\Users\\admin\\Temp\\MSI.Afterburner.2.0.0\\setup.msi\n\
         5 <E> [CLI ] Installer for MSI.Afterburner started by admin on MSI failed\n",
    )
    .unwrap();
    let mut app = pc.install("Afterburner");
    app.name = "MSI Afterburner".into();
    app.winget.as_mut().unwrap().package_id = "MSI.Afterburner".into();
    app.executable_path = Some(r"C:\Program Files\admin\Afterburner.exe".into());
    let runtime = UpdateRuntime {
        winget_log_dir: Some(logs.clone()),
        ..pc.runtime(&format!("copy /y \"{}\" \"{}\" >nul\r\nexit /b {FAILED}", source.display(), logs.join("WinGet-new.log").display()))
    };
    let id = app.id.clone();
    pc.run_one(app, &runtime).await;
    let made = bundle::build(&pc.paths, &Options { language: "ko", ..Default::default() }).await.unwrap();
    let target = pc.path("a.zip");
    made.write(&target).unwrap();
    let files = unzip(&target);
    let file = |name: &str| files.iter().find(|(n, _)| n.starts_with(name)).unwrap_or_else(|| panic!("{name}")).1.as_str();
    let json = |name: &str| serde_json::from_str::<Value>(file(name)).unwrap();

    assert!(json("system.json")["privileges"]["running_as_admin"].is_boolean(), "{}", file("system.json"));
    let app = &json("apps.json")[0];
    assert_eq!((&app["name"], &app["winget"]["package_id"]), (&"MSI Afterburner".into(), &"MSI.Afterburner".into()));
    assert_eq!(app["executable_path"], r"C:\Program Files\<user>\Afterburner.exe");
    let item = &json("plan.json")[0]["item"];
    assert!(item["requires_admin"].is_boolean() && item["winget_id"] == "MSI.Afterburner", "{item}");
    let record = &json("history.json")[0];
    assert_eq!((&record["app_id"], &record["app_name"]), (&id.as_str().into(), &"MSI Afterburner".into()));
    // winget으로 업데이트한 기록은 이 자리에 패키지 ID를 적는다.
    assert_eq!(record["artifact_name"], "MSI.Afterburner");
    let events: Vec<Value> = file("log.jsonl").lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    let event = |name: &str| events.iter().find(|e| e["event"] == name).unwrap_or_else(|| panic!("{name}"));
    assert!(event("run_started")["running_as_admin"].is_boolean());
    assert_eq!(event("item_started")["app_name"], "MSI Afterburner");
    assert!(event("command")["args"].as_array().unwrap().iter().any(|a| a == "MSI.Afterburner"));
    let excerpt = file("winget/");
    for kept in [
        "'--id' 'MSI.Afterburner'",
        "App id: MSI.Afterburner App name: MSI Afterburner",
        "Name [MSI Afterburner]",
        r"C:\Users\<user>\Temp\MSI.Afterburner.2.0.0\setup.msi",
        "Installer for MSI.Afterburner started by <user> on <computer> failed",
    ] {
        assert!(excerpt.contains(kept), "{kept}\n{excerpt}");
    }
    let text = bundle::problem_text(&pc.paths, &id).unwrap();
    assert!(text.contains("App: MSI Afterburner") && text.contains("winget ID: MSI.Afterburner"), "{text}");
}

#[cfg(windows)]
#[tokio::test]
async fn an_update_works_even_when_nothing_can_be_logged() {
    let pc = Pc::new();
    fs::create_dir_all(&pc.paths.cache_dir).unwrap();
    fs::write(log_dir(&pc.paths), b"x").unwrap();
    let runtime = pc.runtime("echo 2.0.0>\"%~dp0arp\\Plain\"\r\nexit /b 0");
    let app = pc.install("Plain");
    let result = pc.run_one(app, &runtime).await;
    assert_eq!(result.outcome, HistoryOutcome::Succeeded, "{}", result.reason);
    let made = bundle::build(&pc.paths, &Options::default()).await.unwrap();
    assert!(made.apps.is_empty() && made.files.iter().all(|f| f.name != "log.jsonl"));
}

/// 프로세스가 강제로 끝나면 Rust의 정리 코드가 실행되지 않는다. `mem::forget`으로 같은 상태를 만든다.
#[tokio::test]
async fn tells_what_happened_to_a_run_that_was_cut_off() {
    let pc = Pc::new();
    let app = pc.install("한글 도구");
    let id = app.id.clone();
    pc.save(vec![app.clone()]);
    let runtime = pc.runtime("exit /b 0");
    let history = || HistoryStore::new(pc.paths.history_path()).load().unwrap();
    let cut_off_by = |method: &str, kind: RunKind, stage: &str, child: Option<(u32, u64)>| {
        let rec = Recorder::start(&pc.paths, kind, 1, None);
        rec.item(&app, method, Some("2.0.0"));
        rec.stage(&id, stage);
        if let Some((pid, at)) = child {
            rec.child(pid, Some(at));
        }
        std::mem::forget(rec);
    };
    let cut_off = |kind, stage: &str, child| cut_off_by("winget", kind, stage, child);
    assert_eq!(recover_with(&pc.paths, &runtime).await, None);

    // Windows의 확인 창이 열려 있을 때까지는 설치 파일이 시작되지 않았다.
    for (i, stage) in ["wait_prompt", "download"].into_iter().enumerate() {
        cut_off_by("githubinstaller", RunKind::Update, stage, None);
        let found = recover_with(&pc.paths, &runtime).await.unwrap();
        assert_eq!((found.install_state, found.still_running), (Some(InstallState::Kept), false));
        assert_eq!((history().len(), history()[0].outcome), (i + 1, HistoryOutcome::Failed), "{stage}");
        assert_eq!(found.message_i18n.code, MessageCode::InterruptedBeforeApply);
    }
    // 업데이트하지 못했으면 지금 버전이 아니라 업데이트하려던 버전을 남긴다.
    let record = &history()[0];
    assert_eq!((record.to_version.as_deref(), record.version_after.as_deref()), (Some("2.0.0"), Some("1.0.0")));
    // 한 번 알린 뒤에는 다시 알리지 않는다.
    assert_eq!(recover_with(&pc.paths, &runtime).await, None);

    // 설치는 끝났는데 결과를 확인하기 전에 꺼졌다.
    fs::write(pc.path("arp").join("한글 도구"), "2.0.0").unwrap();
    cut_off(RunKind::Update, "apply", None);
    let found = recover_with(&pc.paths, &runtime).await.unwrap();
    assert_eq!(found.install_state, Some(InstallState::Changed));
    assert_eq!((history()[0].outcome, history()[0].version_after.as_deref()), (HistoryOutcome::Succeeded, Some("2.0.0")));
    assert_eq!(history()[0].run_id.as_deref(), Some(found.run_id.as_str()));
    // winget은 PatchCrab이 꺼진 뒤에도 혼자 받아 설치하므로, 받는 중에 꺼졌어도 설치된 버전을 다시 읽는다.
    cut_off(RunKind::Update, "download", None);
    let found = recover_with(&pc.paths, &runtime).await.unwrap();
    assert_eq!((found.install_state, history()[0].outcome), (Some(InstallState::Changed), HistoryOutcome::Succeeded));

    // 기존 버전만 지워진 채로 꺼졌다.
    fs::remove_file(pc.path("arp").join("한글 도구")).unwrap();
    fs::remove_file(pc.path("한글 도구").join("Uninstall.exe")).unwrap();
    cut_off(RunKind::Update, "apply", None);
    let found = recover_with(&pc.paths, &runtime).await.unwrap();
    assert_eq!(found.install_state, Some(InstallState::Removed));
    assert!(history()[0].reinstall_command.as_deref().unwrap().contains("winget install --id"));
    cut_off(RunKind::Uninstall, "apply", None);
    recover_with(&pc.paths, &runtime).await.unwrap();
    assert_eq!(history()[0].outcome, HistoryOutcome::Uninstalled);

    // 다른 창이 실행 중이면 끊긴 것이 아니다.
    cut_off(RunKind::Update, "apply", None);
    let lock = RunLock::hold(&pc.paths).unwrap();
    assert_eq!(recover_with(&pc.paths, &runtime).await, None);
    drop(lock);
    assert!(recover_with(&pc.paths, &runtime).await.is_some());
}

/// 백업을 보관하지 않아도, 파일을 바꾸는 도중에 꺼졌으면 일부만 바뀌었을 수 있으므로 백업을 지우지 않는다.
#[tokio::test]
async fn keeps_the_only_backup_when_the_app_closed_while_replacing_files() {
    for (stage, left) in [("apply", 1), ("post_verify", 0)] {
        let pc = Pc::new();
        let mut app = pc.install("Demo");
        pc.save(vec![app.clone()]);
        let config = AppConfig { keep_backups: false, ..load_config(&pc.paths).unwrap() };
        fs::write(pc.paths.config_path(), serde_json::to_string(&config).unwrap()).unwrap();
        let rec = Recorder::start(&pc.paths, RunKind::Update, 1, None);
        rec.item(&app, "github_portable", Some("2.0.0"));
        rec.stage(&app.id, stage);
        let mut made = backup::create_portable_backup(&app.id, &app.name, Some("1.0.0"), &pc.path("Demo"), &pc.paths.backups_dir()).unwrap();
        made.overwritten_files = vec!["Uninstall.exe".into()];
        made.delete_after = Some("2.0.0".into());
        backup::save_backup_meta(&made).unwrap();
        std::mem::forget(rec);
        recover_with(&pc.paths, &pc.runtime("exit /b 0")).await.unwrap();
        let record = &HistoryStore::new(pc.paths.history_path()).load().unwrap()[0];
        assert!(!record.can_rollback, "{stage}");

        app.installed_version_raw = Some("2.0.0".into());
        pc.save(vec![app]);
        // 다음 실행을 시작할 때 지우다 만 백업을 정리한다.
        drop(RunLock::acquire(&pc.paths).await.unwrap());
        assert_eq!(stored_backups::list_stored(&pc.paths, &config).backups.len(), left, "{stage}");
    }
}

/// 업데이트하다 없어진 프로그램은 목록에 없다. 그때도 진단 파일을 만들 수 있고, 공개된 것인지 알 수 없는 도구의 이름은 가린다.
#[tokio::test]
async fn a_program_that_is_gone_can_still_be_diagnosed() {
    let pc = Pc::new();
    pc.save(Vec::new());
    let record = |id: &str, name: &str, method: &str| {
        serde_json::from_value(serde_json::json!({
            "history_id": "hist-1", "app_id": id, "app_name": name, "timestamp": "2026-12-26T00:00:00+00:00",
            "method": method, "from_version": "1.0.0", "to_version": "2.0.0", "artifact_name": null, "sha256": null,
            "outcome": "failed", "message": format!("{name} 실패"), "next_action": null, "backup_id": null, "can_rollback": false,
        }))
        .unwrap()
    };
    let store = HistoryStore::new(pc.paths.history_path());
    store.append(record("snake-1", "Snake3", "winget")).unwrap();
    store.append(record("secret-corp-tool-1", "@secret-corp/tool", "npm")).unwrap();

    let text = |made: &bundle::Bundle| {
        let target = pc.path("gone.zip");
        made.write(&target).unwrap();
        unzip(&target).into_iter().map(|(name, text)| format!("{name}\n{text}")).collect::<String>()
    };
    let one = bundle::build(&pc.paths, &Options { app_id: Some("snake-1"), ..Options::default() }).await.unwrap();
    assert_eq!(one.apps, ["Snake3"]);
    assert!(text(&one).contains("Snake3") && !text(&one).contains("<private>"));

    let all = text(&bundle::build(&pc.paths, &Options::default()).await.unwrap());
    assert!(all.contains("Snake3") && all.contains("<private>") && !all.contains("secret-corp"), "{all}");
    let copied = bundle::problem_text(&pc.paths, "secret-corp-tool-1").unwrap();
    assert!(copied.contains("<private>") && !copied.contains("secret-corp"), "{copied}");
    assert!(bundle::build(&pc.paths, &Options { app_id: Some("none"), ..Options::default() }).await.is_err());
}

/// 공개된 것을 확인하지 못한 도구는 도중에 꺼진 실행을 확인할 때도 이름을 로그에 적지 않는다.
#[tokio::test]
async fn a_cut_off_run_does_not_log_the_name_of_a_private_tool() {
    let pc = Pc::new();
    let mut app = pc.install("secret-corp-tool");
    app.package = serde_json::from_value(serde_json::json!({
        "manager": "npm", "name": "@secret-corp/tool", "origin": "other_index",
    }))
    .unwrap();
    pc.save(vec![app.clone()]);
    let rec = Recorder::start(&pc.paths, RunKind::Update, 1, None);
    rec.item(&app, "npm", Some("2.0.0"));
    std::mem::forget(rec);

    let found = recover_with(&pc.paths, &pc.runtime("exit /b 0")).await.unwrap();
    // 이 PC의 화면에는 어떤 도구인지 알려야 한다.
    assert_eq!(found.app_name, app.name);
    let text = fs::read_to_string(&log_files(&pc.paths)[0]).unwrap();
    assert!(text.contains("interrupted") && text.contains("<private>"), "{text}");
    assert!(!text.contains("secret-corp"), "{text}");
}

/// 앱을 다시 켜지 않고 새 실행을 시작해도, 그 전에 꺼진 실행의 결과를 확인해 남긴 뒤에 시작한다.
#[tokio::test]
async fn a_new_run_settles_the_one_that_was_cut_off_first() {
    let pc = Pc::new();
    let (old, next) = (pc.install("한글 도구"), pc.install("Next"));
    pc.save(vec![old.clone(), next.clone()]);
    let rec = Recorder::start(&pc.paths, RunKind::Update, 1, None);
    let cut_off = rec.run_id.clone();
    rec.item(&old, "winget", Some("2.0.0"));
    rec.stage(&old.id, "download");
    std::mem::forget(rec);

    let (lock, found) = RunLock::acquire(&pc.paths).await.unwrap();
    assert_eq!(found.map(|f| (f.run_id, f.app_name)), Some((cut_off.clone(), old.name.clone())));
    let rec = Recorder::start(&pc.paths, RunKind::Update, 1, None);
    rec.item(&next, "winget", Some("2.0.0"));
    let records = HistoryStore::new(pc.paths.history_path()).load().unwrap();
    assert_eq!(records.iter().map(|r| r.run_id.as_deref()).collect::<Vec<_>>(), [Some(cut_off.as_str())]);
    // 새 실행의 표시는 그대로 있고, 끝나면 이전 실행을 다시 알리지 않는다.
    assert!(pc.paths.cache_dir.join("running.json").is_file());
    drop((rec, lock));
    assert!(RunLock::acquire(&pc.paths).await.unwrap().1.is_none());
}

#[tokio::test]
async fn waits_for_an_installer_that_outlived_the_app() {
    let pc = Pc::new();
    let app = pc.install("Slow");
    pc.save(vec![app.clone()]);
    let (program, args): (_, &[&str]) = if cfg!(windows) { ("ping", &["-n", "60", "127.0.0.1"]) } else { ("sleep", &["60"]) };
    let mut installer = std::process::Command::new(program)
        .args(args)
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    // 시험을 실행하는 프로세스가 직접 시작했으므로 시작 시각을 읽을 수 있다.
    let mut watch = patchcrab_core::update::sys::ProcessWatch::start(None);
    let rec = std::sync::Arc::new(Recorder::start(&pc.paths, RunKind::Update, 1, None));
    rec.item(&app, "winget", Some("2.0.0"));
    rec.stage(&app.id, "apply");
    let children = rec.clone();
    watch = watch.with_on_root(std::sync::Arc::new(move |pid, at| children.child(pid, at)));
    watch.add_root(installer.id());
    std::mem::forget((rec, watch));

    let runtime = pc.runtime("exit /b 0");
    let found = recover_with(&pc.paths, &runtime).await.unwrap();
    assert!(found.still_running && found.install_state.is_none());
    // 그 설치 프로그램이 끝나기 전에는 새 업데이트도 시작하지 않는다.
    assert!(RunLock::acquire(&pc.paths).await.is_err());
    assert!(HistoryStore::new(pc.paths.history_path()).load().unwrap().is_empty());
    installer.kill().unwrap();
    installer.wait().unwrap();
    // 끝난 뒤에는 결과를 확인하고 기록에 남긴다.
    let found = recover_with(&pc.paths, &runtime).await.unwrap();
    assert_eq!((found.still_running, found.install_state), (false, Some(InstallState::Kept)));
    assert!(RunLock::acquire(&pc.paths).await.unwrap().1.is_none());
}

#[test]
fn a_panic_leaves_its_place_and_reason_without_personal_paths() {
    let pc = Pc::new();
    install_panic_hook(pc.paths.clone());
    let _ = std::thread::spawn(|| panic!("열 수 없음: C:\\Users\\Some Body\\a.json")).join();
    drop(std::panic::take_hook());
    let text = fs::read_to_string(log_files(&pc.paths).remove(0)).unwrap();
    let event: Value = serde_json::from_str(text.lines().find(|l| l.contains("Users")).unwrap()).unwrap();
    assert_eq!((&event["event"], &event["message"]), (&"panic".into(), &r"열 수 없음: C:\Users\<user>\a.json".into()));
    assert!(event["location"].as_str().unwrap().starts_with("diagnostics.rs:"));
}

/// 11차까지의 기록에는 실행 ID, 실행 뒤 버전, winget 로그가 없다.
#[test]
fn reads_history_saved_by_earlier_versions() {
    let pc = Pc::new();
    let old = r#"{"schema_version":"2.0","entries":[{"history_id":"hist-1","app_id":"a","app_name":"A","timestamp":"2026-01-01T00:00:00Z","method":"winget","from_version":"1","to_version":"2","artifact_name":null,"sha256":null,"outcome":"failed","message":"x","next_action":null,"backup_id":null,"can_rollback":false}]}"#;
    fs::create_dir_all(&pc.paths.cache_dir).unwrap();
    fs::write(pc.paths.history_path(), old).unwrap();
    let entries = HistoryStore::new(pc.paths.history_path()).load().unwrap();
    assert_eq!((entries.len(), &entries[0].run_id, &entries[0].winget_log), (1, &None, &None));
}
