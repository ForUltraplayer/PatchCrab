//! @file system_packages.rs
//! @brief 가짜 apt · flatpak 명령으로 배포판 패키지의 업데이트 · 되돌리기 · 삭제 규칙을 확인하는 시험
#![cfg(not(windows))]

use appkeep_core::detect::merge::add_system_packages;
use appkeep_core::detect::system::{self, Tools};
use appkeep_core::model::{AppConfig, AppEntry, AppStatus, InventorySnapshot, SCHEMA_VERSION};
use appkeep_core::state::{AppPaths, InventoryStore};
use appkeep_core::status::evaluate_app;
use appkeep_core::uninstall::{UninstallBlock, UninstallRuntime, execute_uninstall_with, prepare_uninstall_with};
use appkeep_core::update::run_lock::RunLock;
use appkeep_core::update::system::{Elevation, SystemRunner};
use appkeep_core::update::{
    BlockCode, HistoryOutcome, UpdateExecuteOptions, UpdatePlan, UpdateRunSummary, UpdateRuntime,
    execute_update_plan_with_runtime, prepare_update_plan_with_client, rollback_any,
};
use chrono::Utc;
use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use tempfile::TempDir;

/// 배포판 하나를 흉내 내는 폴더. `state/<패키지>`에 설치된 버전, `new/<패키지>`에 저장소의 버전을 둔다.
struct Distro {
    dir: TempDir,
    paths: AppPaths,
    runner: SystemRunner,
}

/// 설치된 패키지를 `dpkg-query`의 출력 형식으로 적는다.
const DPKG_QUERY: &str = r#"
[ "$1" = "-S" ] && exit 1
for f in "$D"/state/*; do
  p=$(basename "$f"); u=$(printf '\037'); e=no; [ "$p" = dpkg ] && e=yes
  s=ii; [ -e "$D/hold/$p" ] && s=hi
  printf '%s' "$p$u$p$u"amd64"$u$(cat "$f")$u"utils"$u"optional"$u$e$u$s $u${u}Demo$u$p tool$u"
  printf '\n'
done
"#;
const APT_CACHE: &str = r#"
shift
for p in "$@"; do
  printf '%s:\n  Installed: %s\n  Candidate: %s\n  Version table:\n' "$p" "$(cat "$D/state/$p")" "$(cat "$D/new/$p")"
  printf '     %s 500\n        500 http://archive.example.org/demo noble/main amd64 Packages\n' "$(cat "$D/new/$p")"
done
"#;
/// 모의 실행은 `sim`을 그대로 출력하고, 실제 실행은 인자를 적은 뒤 `act`를 실행한다.
const APT_GET: &str = r#"
case " $* " in *" upgrade "*) exit 0;; esac
if [ "$1" = "-s" ]; then cat "$D/sim" 2>/dev/null; exit 0; fi
printf '%s\n' "$*" >> "$D/log"
echo "Reading package lists..."
if [ -e "$D/act" ]; then . "$D/act"; fi
for a in "$@"; do case "$a" in *=*:*|-*|*::*) ;; *=*) printf '%s' "${a#*=}" > "$D/state/${a%%=*}";; esac; done
"#;
const FLATPAK: &str = r#"
c=$(cat "$D/flatpak" 2>/dev/null)
case "$1" in
  list) [ -n "$c" ] && printf 'org.example.App\tstable\tx86_64\t%s\tflathub\tsystem\t%s\tExample\tAn app\n' "$c" "commit${c%%.*}";;
  remote-ls) [ "$c" = 1.0 ] && printf 'org.example.App\tstable\t2.0\tcommit2\n';;
  *) printf 'flatpak %s\n' "$*" >> "$D/log"; echo done
     case "$*" in *--commit=commit1*) printf 1.0 > "$D/flatpak";; uninstall*) rm "$D/flatpak";; *) printf 2.0 > "$D/flatpak";; esac;;
esac
exit 0
"#;

impl Distro {
    /// `(이름, 설치된 버전, 저장소의 버전)`
    fn new(packages: &[(&str, &str, &str)]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for name in ["bin", "state", "new", "hold", "data"] {
            fs::create_dir(root.join(name)).unwrap();
        }
        for (name, installed, new) in packages.iter().chain(&[("dpkg", "1.22", "1.22")]) {
            fs::write(root.join("state").join(name), installed).unwrap();
            fs::write(root.join("new").join(name), new).unwrap();
        }
        fs::create_dir_all(root.join("var/lib/apt/lists")).unwrap();
        fs::write(root.join("var/lib/apt/lists/archive_Packages"), "").unwrap();
        let list = packages.iter().map(|(name, ..)| format!("{name}\n")).collect::<String>();
        fs::write(root.join("manual"), list).unwrap();
        let apt_mark = "cat \"$D/manual\"";
        let scripts =
            [("dpkg-query", DPKG_QUERY), ("apt-cache", APT_CACHE), ("apt-mark", apt_mark), ("apt-get", APT_GET), ("flatpak", FLATPAK)];
        for (name, body) in scripts {
            let path = root.join("bin").join(name);
            fs::write(&path, format!("#!/bin/sh\nD='{}'\n{body}", root.display())).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let tools = Tools { bin: root.join("bin"), root: root.to_path_buf() };
        let paths = AppPaths::from_root(root.join("data"));
        Self { runner: SystemRunner { tools, elevation: Elevation::AlreadyRoot }, paths, dir }
    }

    fn write(&self, name: &str, text: &str) {
        fs::write(self.dir.path().join(name), text).unwrap();
    }

    /// 실제로 실행한 명령. 모의 실행은 들어 있지 않다.
    fn log(&self) -> Vec<String> {
        fs::read_to_string(self.dir.path().join("log")).unwrap_or_default().lines().map(str::to_string).collect()
    }

    async fn scan(&self) -> Vec<AppEntry> {
        let scan = system::scan(&self.runner.tools).await;
        assert_eq!(scan.errors, []);
        let mut apps = Vec::new();
        add_system_packages(&mut apps, scan.entries, &AppConfig::default());
        let now = Utc::now();
        system::check_updates(&self.runner.tools, &mut apps, None, now).await;
        for app in &mut apps {
            evaluate_app(app, 3, now);
        }
        let snapshot: InventorySnapshot = serde_json::from_value(serde_json::json!({
            "schema_version": SCHEMA_VERSION, "scanned_at": now.to_rfc3339(), "checked_at": now.to_rfc3339(),
            "min_release_age_days": 3, "winget_error": null, "warnings": [], "apps": apps
        }))
        .unwrap();
        InventoryStore::new(self.paths.inventory_path()).save(&snapshot).unwrap();
        snapshot.apps
    }

    fn runtime(&self) -> UpdateRuntime {
        UpdateRuntime {
            system: Some(self.runner.clone()),
            mock_running_as_admin: Some(false),
            mock_other_account: Some(false),
            mock_internet_lost: Some(false),
            ..UpdateRuntime::default()
        }
    }

    async fn plan(&self, apps: &[AppEntry]) -> UpdatePlan {
        let ids: Vec<String> = apps.iter().map(|a| a.id.clone()).collect();
        prepare_update_plan_with_client(&self.paths, &ids, &HashMap::new(), None, Some(&self.runtime())).await.unwrap()
    }

    async fn execute(&self, plan: &UpdatePlan, options: &UpdateExecuteOptions) -> UpdateRunSummary {
        let stop = Arc::new(AtomicBool::new(false));
        execute_update_plan_with_runtime(&self.paths, &plan.plan_id, options, stop, &self.runtime(), None).await.unwrap()
    }

    fn uninstall_runtime(&self) -> UninstallRuntime {
        UninstallRuntime { system: self.runner.clone(), running_processes: Some(Vec::new()), ..UninstallRuntime::default() }
    }
}

fn allow() -> UpdateExecuteOptions {
    UpdateExecuteOptions { allow_system_changes: true, ..UpdateExecuteOptions::default() }
}

fn named<'a>(apps: &'a [AppEntry], name: &str) -> &'a AppEntry {
    apps.iter().find(|a| a.system_package.as_ref().is_some_and(|p| p.name == name)).unwrap()
}

#[tokio::test]
async fn chosen_apt_packages_are_updated_by_one_command_with_pinned_versions() {
    let distro = Distro::new(&[("alpha", "1.0", "2.0"), ("beta", "1.0-1", "1.1-1"), ("gamma", "3.0", "3.0")]);
    distro.write("sim", "Inst alpha [1.0] (2.0 Demo:1 [amd64])\nInst beta [1.0-1] (1.1-1 Demo:1 [amd64])\n");
    let apps = distro.scan().await;
    assert_eq!(apps.len(), 3, "필수 패키지는 목록에 넣지 않는다");
    assert_eq!(named(&apps, "gamma").status, AppStatus::UpToDate);
    let chosen = [named(&apps, "alpha").clone(), named(&apps, "beta").clone()];
    let plan = distro.plan(&chosen).await;
    assert!(plan.also_changed.is_empty());
    let run = distro.execute(&plan, &UpdateExecuteOptions::default()).await;
    assert_eq!(run.succeeded, 2, "{:?}", run.results);
    let log = distro.log();
    assert_eq!(log.len(), 1, "{log:?}");
    assert!(log[0].contains("--no-remove install --only-upgrade alpha=2.0 beta=1.1-1"), "{log:?}");
}

#[tokio::test]
async fn changes_to_other_packages_need_approval_and_must_match_the_plan() {
    let distro = Distro::new(&[("alpha", "1.0", "2.0")]);
    let known = "Remv old [1.0]\nInst alpha [1.0] (2.0 Demo:1 [amd64])\n";
    distro.write("sim", known);
    let apps = distro.scan().await;
    let plan = distro.plan(&apps).await;
    assert_eq!(plan.also_changed.iter().map(|c| (c.name.as_str(), c.to.is_none())).collect::<Vec<_>>(), [("old", true)]);

    let run = distro.execute(&plan, &UpdateExecuteOptions::default()).await;
    assert_eq!(run.results[0].block_code, Some(BlockCode::SystemChanges));
    // 계획을 확인한 뒤에 지워지는 패키지가 늘었으면 허용했더라도 실행하지 않는다.
    distro.write("sim", &format!("Remv another [1.0]\n{known}"));
    let run = distro.execute(&plan, &allow()).await;
    assert_eq!(run.results[0].block_code, Some(BlockCode::PlanDrifted));
    assert!(distro.log().is_empty());

    distro.write("sim", known);
    assert_eq!(distro.execute(&plan, &allow()).await.succeeded, 1);
    assert!(!distro.log()[0].contains("--no-remove"));
}

#[tokio::test]
async fn held_and_essential_changes_are_never_run() {
    let distro = Distro::new(&[("alpha", "1.0", "2.0")]);
    distro.write("hold/alpha", "");
    let apps = distro.scan().await;
    assert_eq!(apps[0].status, AppStatus::Ignored);
    fs::remove_file(distro.dir.path().join("hold/alpha")).unwrap();
    distro.write("sim", "WARNING: The following essential packages will be removed.\nRemv dpkg [1.22]\nInst alpha [1.0] (2.0 Demo:1)\n");
    let apps = distro.scan().await;
    let plan = distro.plan(&apps).await;
    assert_eq!(plan.items[0].block_code, Some(BlockCode::SystemConflict));
    distro.execute(&plan, &allow()).await;
    assert!(distro.log().is_empty());
}

#[tokio::test]
async fn a_failed_command_is_reported_per_package_from_the_reread_version() {
    let distro = Distro::new(&[("alpha", "1.0", "2.0"), ("beta", "1.0", "2.0")]);
    distro.write("sim", "Inst alpha [1.0] (2.0 Demo:1)\nInst beta [1.0] (2.0 Demo:1)\n");
    distro.write("act", "printf 2.0 > \"$D/state/alpha\"; echo 'E: Sub-process /usr/bin/dpkg returned an error code (1)' >&2; exit 100");
    let apps = distro.scan().await;
    let run = distro.execute(&distro.plan(&apps).await, &UpdateExecuteOptions::default()).await;
    let outcome = |name: &str| run.results.iter().find(|r| r.app_id == named(&apps, name).id).unwrap().outcome;
    assert_eq!(outcome("alpha"), HistoryOutcome::NeedsVerification);
    assert_eq!(outcome("beta"), HistoryOutcome::Failed);
}

#[tokio::test]
async fn a_package_changed_after_the_plan_stops_the_whole_command() {
    let distro = Distro::new(&[("alpha", "1.0", "2.0"), ("beta", "1.0", "2.0")]);
    distro.write("sim", "Inst alpha [1.0] (2.0 Demo:1)\nInst beta [1.0] (2.0 Demo:1)\n");
    let apps = distro.scan().await;
    let plan = distro.plan(&apps).await;
    distro.write("state/beta", "1.5");
    let run = distro.execute(&plan, &UpdateExecuteOptions::default()).await;
    assert!(run.results.iter().all(|r| r.block_code == Some(BlockCode::PlanDrifted)), "{:?}", run.results);
    assert!(distro.log().is_empty());
}

#[tokio::test]
async fn flatpak_updates_and_returns_to_the_previous_commit() {
    let distro = Distro::new(&[]);
    distro.write("flatpak", "1.0");
    let apps = distro.scan().await;
    assert_eq!(apps[0].status, AppStatus::Outdated);
    let run = distro.execute(&distro.plan(&apps).await, &UpdateExecuteOptions::default()).await;
    assert_eq!(run.succeeded, 1, "{:?}", run.results);
    assert!(run.results[0].can_rollback);
    let (lock, _) = RunLock::acquire(&distro.paths).await.unwrap();
    rollback_any(&lock, &distro.paths, &apps[0].id, None, &distro.runner).await.unwrap();
    assert_eq!(fs::read_to_string(distro.dir.path().join("flatpak")).unwrap(), "1.0");
    assert!(distro.log()[1].contains("--commit=commit1 org.example.App/x86_64/stable"), "{:?}", distro.log());
    let snapshot = InventoryStore::new(distro.paths.inventory_path()).load().unwrap().unwrap();
    assert_eq!((snapshot.apps[0].installed_version_raw.as_deref(), snapshot.apps[0].status), (Some("1.0"), AppStatus::Outdated));
}

#[tokio::test]
async fn uninstall_shows_what_goes_with_it_and_refuses_essential_packages() {
    let distro = Distro::new(&[("alpha", "1.0", "1.0"), ("beta", "1.0", "1.0")]);
    distro.write("sim", "Remv beta [1.0]\nRemv alpha [1.0]\n");
    let apps = distro.scan().await;
    let id = &named(&apps, "alpha").id;
    let plan = prepare_uninstall_with(&distro.paths, id, &distro.uninstall_runtime()).unwrap();
    assert_eq!(plan.also_removed, ["beta"]);
    assert_eq!(plan.command.as_deref(), Some("apt-get remove alpha"));
    // 함께 지워지는 패키지가 달라지면 다시 확인받는다.
    distro.write("sim", "Remv beta [1.0]\nRemv more [1.0]\nRemv alpha [1.0]\n");
    execute_uninstall_with(&distro.paths, id, &plan.plan_id, distro.uninstall_runtime()).await.unwrap_err();
    assert!(distro.log().is_empty());
    distro.write("sim", "Remv beta [1.0]\nRemv alpha [1.0]\n");
    distro.write("act", "rm \"$D/state/alpha\" \"$D/state/beta\"; exit 0");
    let result = execute_uninstall_with(&distro.paths, id, &plan.plan_id, distro.uninstall_runtime()).await.unwrap();
    assert_eq!(result.outcome, HistoryOutcome::Uninstalled);
    assert!(distro.log()[0].ends_with("remove alpha"), "{:?}", distro.log());

    let distro = Distro::new(&[("alpha", "1.0", "1.0")]);
    distro.write("sim", "Remv dpkg [1.22]\nRemv alpha [1.0]\n");
    let apps = distro.scan().await;
    let plan = prepare_uninstall_with(&distro.paths, &apps[0].id, &distro.uninstall_runtime()).unwrap();
    assert_eq!(plan.block_code, Some(UninstallBlock::EssentialPackage));
}

#[tokio::test]
async fn missing_tools_are_not_errors() {
    let empty = tempfile::tempdir().unwrap();
    let tools = Tools { bin: empty.path().join("bin"), root: Path::new(empty.path()).to_path_buf() };
    let scan = system::scan(&tools).await;
    assert!(scan.entries.is_empty() && scan.errors.is_empty());
}
