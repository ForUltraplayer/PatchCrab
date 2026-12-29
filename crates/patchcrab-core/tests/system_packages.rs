//! @file system_packages.rs
//! @brief 가짜 apt · flatpak · snap 명령으로 배포판 패키지의 업데이트 · 되돌리기 · 삭제 규칙을 확인하는 시험
#![cfg(not(windows))]

#[path = "common/program.rs"]
mod program;

use patchcrab_core::detect::merge::add_system_packages;
use patchcrab_core::detect::system::{self, Tools};
use patchcrab_core::message::MessageCode;
use patchcrab_core::model::{AppConfig, AppEntry, AppStatus, InventorySnapshot, SCHEMA_VERSION};
use patchcrab_core::state::{AppPaths, InventoryStore};
use patchcrab_core::status::evaluate_app;
use patchcrab_core::uninstall::{UninstallBlock, UninstallRuntime, execute_uninstall_with, prepare_uninstall_with};
use patchcrab_core::update::run_lock::RunLock;
use patchcrab_core::update::system::{Elevation, SystemRunner};
use patchcrab_core::update::{
    AppConsents, BlockCode, Consent, HistoryOutcome, UpdateExecuteOptions, UpdatePlan, UpdateRunSummary, UpdateRuntime,
    execute_update_plan_with_runtime, prepare_update_plan_with_client, rollback_any,
};
use chrono::Utc;
use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::os::unix::net::UnixListener;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use tempfile::TempDir;

/// 이 시험을 실행하는 PC의 CPU. 배포 파일은 이 CPU용만 고른다.
const ARCH: &str = if cfg!(target_arch = "aarch64") { "arm64" } else { "amd64" };

/// 배포판 하나를 흉내 내는 폴더. `state/<패키지>`에 설치된 버전, `new/<패키지>`에 저장소의 버전을 둔다.
/// `stopped/<패키지>`에는 중간에 멈춘 상태를, `prio/<패키지>`에는 중요도를 적는다.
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
  s=ii; [ -e "$D/hold/$p" ] && s=hi; [ -e "$D/stopped/$p" ] && s=$(cat "$D/stopped/$p")
  r=optional; [ -e "$D/prio/$p" ] && r=$(cat "$D/prio/$p")
  printf '%s' "$p$u$p$u"ARCH"$u$(cat "$f")$u"utils"$u$r$u$e$u$s $u${u}Demo$u$p tool$u"
  printf '\n'
done
"#;
const APT_CACHE: &str = r#"
shift
for p in "$@"; do
  printf '%s:\n  Installed: %s\n  Candidate: %s\n  Version table:\n' "$p" "$(cat "$D/state/$p")" "$(cat "$D/new/$p")"
  if [ -e "$D/local/$p" ]; then printf ' *** %s 100\n        100 /var/lib/dpkg/status\n' "$(cat "$D/state/$p")"
  else printf '     %s 500\n        500 http://archive.example.org/demo noble/main ARCH Packages\n' "$(cat "$D/new/$p")"; fi
done
"#;
/// `upgrade`의 모의 실행은 단계적으로 배포 중인 패키지를 알려 주는 `phased`를 출력한다.
/// 모의 실행은 `simsh`가 있으면 실행하고 `sim`을 그대로 출력하며, 실제 실행은 인자를 적은 뒤 `act`를 실행한다.
const APT_GET: &str = r#"
case " $* " in *" upgrade "*) cat "$D/phased" 2>/dev/null; exit 0;; esac
if [ "$1" = "-s" ]; then [ -e "$D/simsh" ] && . "$D/simsh"; cat "$D/sim" 2>/dev/null; exit 0; fi
printf '%s\n' "$*" >> "$D/log"
echo "Reading package lists..."
if [ -e "$D/act" ]; then . "$D/act"; fi
for a in "$@"; do case "$a" in *=*:*|-*|*::*) ;; *=*) printf '%s' "${a#*=}" > "$D/state/${a%%=*}";; esac; done
"#;
const FLATPAK: &str = r#"
c=$(cat "$D/flatpak" 2>/dev/null)
case "$1" in
  list) if [ "$2" = --runtime ]; then
      [ -e "$D/runtime" ] && printf 'org.example.Platform\tx86_64\t26\t%s\tsystem\tflathub\n' "$(cat "$D/runtime")"
    else [ -n "$c" ] && printf 'org.example.App\tstable\tx86_64\t%s\tflathub\tsystem\t%s\tExample\tAn app\n' "$c" "$(printf %064d "${c%%.*}")"; fi;;
  remote-ls) [ "$c" = 1.0 ] && printf 'org.example.App\tstable\t2.0\t%064d\tapp/org.example.App/x86_64/stable\n' 2
    [ "$(cat "$D/runtime" 2>/dev/null)" = aaaaaaaaaaaa ] && printf 'org.example.Platform\t26\t\tbbbbbbbbbbbb\truntime/org.example.Platform/x86_64/26\n';;
  *) printf 'flatpak %s\n' "$*" >> "$D/log"; echo done
     case "$*" in *runtime/*) printf bbbbbbbbbbbb > "$D/runtime";; *--commit=*1\ *) printf 1.0 > "$D/flatpak";; uninstall*) rm "$D/flatpak";; *) printf 2.0 > "$D/flatpak";; esac;;
esac
exit 0
"#;
/// 리비전 하나를 올리거나 내린다. 설치된 리비전은 `snap`에 있다.
const SNAP: &str = r#"
printf 'snap %s\n' "$*" >> "$D/log"; echo done
case "$1" in refresh) printf 2 > "$D/snap";; revert) printf 1 > "$D/snap";; remove) rm "$D/snap";; esac
"#;
/// 시험용 `.deb`는 이름, 버전, CPU를 한 줄씩 적은 파일이다.
const DPKG_DEB: &str = r#"for f in "$@"; do :; done; cat "$f""#;

impl Distro {
    /// `(이름, 설치된 버전, 저장소의 버전)`
    fn new(packages: &[(&str, &str, &str)]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for name in ["bin", "state", "new", "hold", "stopped", "prio", "local", "data", "run"] {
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
        let scripts = [
            ("dpkg-query", DPKG_QUERY),
            ("apt-cache", APT_CACHE),
            ("apt-mark", apt_mark),
            ("apt-get", APT_GET),
            ("flatpak", FLATPAK),
            ("snap", SNAP),
            ("dpkg-deb", DPKG_DEB),
            ("dpkg", "echo ARCH"),
        ];
        for (name, body) in scripts {
            let path = root.join("bin").join(name);
            program::write_script(&path, &format!("#!/bin/sh\nD='{}'\n{}", root.display(), body.replace("ARCH", ARCH)));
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
        self.save(apps)
    }

    fn save(&self, apps: Vec<AppEntry>) -> Vec<AppEntry> {
        let now = Utc::now();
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
            allow_insecure_localhost: true,
            ..UpdateRuntime::default()
        }
    }

    async fn plan(&self, apps: &[AppEntry]) -> UpdatePlan {
        let ids: Vec<String> = apps.iter().map(|a| a.id.clone()).collect();
        prepare_update_plan_with_client(&self.paths, &ids, &HashMap::new(), None, Some(&self.runtime())).await.unwrap()
    }

    async fn execute(&self, plan: &UpdatePlan, consent: impl Into<Consent>) -> UpdateRunSummary {
        let stop = Arc::new(AtomicBool::new(false));
        execute_update_plan_with_runtime(&self.paths, &plan.plan_id, consent, stop, &self.runtime(), None).await.unwrap()
    }

    fn uninstall_runtime(&self) -> UninstallRuntime {
        UninstallRuntime { system: self.runner.clone(), running_processes: Some(Vec::new()), ..UninstallRuntime::default() }
    }
}

fn allow() -> UpdateExecuteOptions {
    UpdateExecuteOptions { allow_system_changes: true, ..UpdateExecuteOptions::default() }
}

fn outcome(run: &UpdateRunSummary, app: &AppEntry) -> HistoryOutcome {
    run.results.iter().find(|r| r.app_id == app.id).unwrap().outcome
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
    assert!(log[0].starts_with("install -y ") && log[0].ends_with("--no-remove --only-upgrade alpha=2.0 beta=1.1-1"), "{log:?}");
    // 한 명령으로 묶은 항목은 모두 새 버전으로 목록에 남는다.
    let saved = InventoryStore::new(distro.paths.inventory_path()).load().unwrap().unwrap().apps;
    assert_eq!(named(&saved, "alpha").installed_version_raw.as_deref(), Some("2.0"));
    assert!(["alpha", "beta"].iter().all(|name| named(&saved, name).system_package.as_ref().unwrap().available_version.is_none()));
    assert_eq!(named(&saved, "beta").installed_version_raw.as_deref(), Some("1.1-1"));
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
async fn an_update_in_phased_rollout_waits_unless_allowed() {
    let distro = Distro::new(&[("alpha", "1.0", "2.0"), ("beta", "1.0", "2.0")]);
    distro.write("phased", "Calculating upgrade...\nThe following upgrades have been deferred due to phasing:\n  alpha\nThe following packages will be upgraded:\n  beta\n");
    distro.write("sim", "Inst alpha [1.0] (2.0 Demo:1 [amd64])\n");
    let apps = distro.scan().await;
    let alpha = named(&apps, "alpha");
    assert_eq!((alpha.status, named(&apps, "beta").status), (AppStatus::Recent, AppStatus::Outdated));
    assert_eq!(alpha.status_reason_i18n.as_ref().unwrap().code, MessageCode::SystemPackagePhased);
    // 다른 항목 때문에 보낸 최근 출시 동의로는 설치하지 않는다.
    for allow_recent in [false, true] {
        let plan = distro.plan(&apps).await;
        let phased = |name: &str| plan.items.iter().find(|i| i.app_name == name).unwrap().phased;
        assert_eq!((phased("alpha"), phased("beta")), (true, false));
        let plan = distro.plan(std::slice::from_ref(alpha)).await;
        let run = distro.execute(&plan, &UpdateExecuteOptions { allow_recent, ..UpdateExecuteOptions::default() }).await;
        assert_eq!(run.results[0].block_code, Some(BlockCode::RecentRelease));
        assert_eq!(run.results[0].reason_i18n.as_ref().unwrap().code, MessageCode::SystemPackagePhased);
        assert!(distro.log().is_empty());
    }
    let plan = distro.plan(std::slice::from_ref(alpha)).await;
    let run = distro.execute(&plan, &UpdateExecuteOptions { allow_phased: true, ..UpdateExecuteOptions::default() }).await;
    assert_eq!(run.succeeded, 1, "{:?}", run.results);
    assert!(distro.log()[0].ends_with("alpha=2.0"));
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
    assert_eq!(outcome(&run, named(&apps, "alpha")), HistoryOutcome::NeedsVerification);
    assert_eq!(outcome(&run, named(&apps, "beta")), HistoryOutcome::Failed);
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
    assert!(distro.log()[1].ends_with("1 org.example.App/x86_64/stable"), "{:?}", distro.log());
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
    assert!(distro.log()[0].starts_with("remove -y ") && distro.log()[0].ends_with(" alpha"), "{:?}", distro.log());
    assert!(result.reason.contains("beta"), "{}", result.reason);

    let distro = Distro::new(&[("alpha", "1.0", "1.0")]);
    distro.write("sim", "Remv dpkg [1.22]\nRemv alpha [1.0]\n");
    let apps = distro.scan().await;
    let plan = prepare_uninstall_with(&distro.paths, &apps[0].id, &distro.uninstall_runtime()).unwrap();
    assert_eq!(plan.block_code, Some(UninstallBlock::EssentialPackage));
}

#[tokio::test]
async fn one_conflicting_package_does_not_block_the_others() {
    let distro = Distro::new(&[("alpha", "1.0", "2.0"), ("beta", "1.0", "2.0"), ("gamma", "1.0", "2.0")]);
    // beta를 넣으면 모의 실행이 실패하고, gamma를 넣으면 고르지 않은 패키지가 하나 더 바뀐다.
    distro.write("simsh", "case \"$*\" in *beta=*) echo 'E: Broken packages' >&2; exit 100;; *gamma=*) echo 'Inst extra (1.0 Demo:1)';; esac");
    let apps = distro.scan().await;
    let plan = distro.plan(&apps).await;
    let blocked: Vec<_> = plan.items.iter().filter(|i| i.block_code == Some(BlockCode::SystemConflict)).map(|i| &i.app_id).collect();
    assert_eq!(blocked, [&named(&apps, "beta").id]);
    assert_eq!(plan.also_changed.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["extra"]);
    let run = distro.execute(&plan, &allow()).await;
    assert_eq!(run.succeeded, 2, "{:?}", run.results);
    assert!(distro.log()[0].ends_with("alpha=2.0 gamma=2.0"), "{:?}", distro.log());
}

#[tokio::test]
async fn a_protected_package_left_out_of_the_run_does_not_change_the_plan() {
    let distro = Distro::new(&[("alpha", "1.0", "2.0"), ("beta", "1.0", "2.0")]);
    // alpha는 beta도 바꾼다. beta가 함께 실행되지 않으면 고르지 않은 변경이 된다.
    distro.write("sim", "Inst alpha [1.0] (2.0 Demo:1)\nInst beta [1.0] (2.0 Demo:1)\n");
    let mut apps = distro.scan().await;
    apps.iter_mut().filter(|a| a.system_package.as_ref().unwrap().name == "beta").for_each(|a| a.protected = true);
    let apps = distro.save(apps);
    let plan = distro.plan(&apps).await;
    assert_eq!(plan.also_changed.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["beta"]);
    let run = distro.execute(&plan, &allow()).await;
    assert_eq!(outcome(&run, named(&apps, "alpha")), HistoryOutcome::Succeeded, "{:?}", run.results);
    assert_eq!(run.results.iter().filter_map(|r| r.block_code).collect::<Vec<_>>(), [BlockCode::ProtectedApp]);
}

#[tokio::test]
async fn removing_a_chosen_or_important_package_is_never_run() {
    for (removed, important) in [("beta", false), ("other", true)] {
        let distro = Distro::new(&[("alpha", "1.0", "2.0"), ("beta", "1.0", "2.0"), ("other", "1.0", "1.0")]);
        if important {
            distro.write("prio/other", "important");
        }
        distro.write("simsh", &format!("case \"$*\" in *alpha=*beta=*) echo 'Remv {removed} [1.0]';; esac"));
        let apps = distro.scan().await;
        let chosen = [named(&apps, "alpha").clone(), named(&apps, "beta").clone()];
        let plan = distro.plan(&chosen).await;
        assert_eq!(plan.items.iter().filter(|i| i.block_code.is_some()).count(), 1, "{removed}");
        assert_eq!(distro.execute(&plan, &allow()).await.succeeded, 1);
        assert_eq!(distro.log().len(), 1);
    }
}

#[tokio::test]
async fn a_package_stopped_halfway_is_neither_updated_nor_removed() {
    let distro = Distro::new(&[("alpha", "1.0", "2.0")]);
    distro.write("sim", "Inst alpha [1.0] (2.0 Demo:1)\n");
    distro.write("act", "printf 2.0 > \"$D/state/alpha\"; printf iF > \"$D/stopped/alpha\"; echo 'E: Sub-process returned an error code (1)' >&2; exit 100");
    let apps = distro.scan().await;
    let run = distro.execute(&distro.plan(&apps).await, &UpdateExecuteOptions::default()).await;
    assert_eq!((run.results[0].outcome, run.results[0].verified_version.as_deref()), (HistoryOutcome::NeedsVerification, Some("2.0")));
    assert!(run.results[0].next_action.as_deref().unwrap().contains("dpkg --configure -a"));

    let apps = distro.scan().await;
    assert_eq!(apps[0].status, AppStatus::NeedsCheck);
    distro.write("sim", "Remv alpha [2.0]\n");
    distro.write("act", "printf rH > \"$D/stopped/alpha\"; exit 100");
    let plan = prepare_uninstall_with(&distro.paths, &apps[0].id, &distro.uninstall_runtime()).unwrap();
    let result = execute_uninstall_with(&distro.paths, &apps[0].id, &plan.plan_id, distro.uninstall_runtime()).await.unwrap();
    assert_eq!(result.outcome, HistoryOutcome::NeedsVerification, "{}", result.reason);
    // 지우다 멈춘 패키지는 직접 설치한 것으로 나오지 않아도 목록에 남는다.
    distro.write("manual", "");
    assert_eq!(distro.scan().await[0].status, AppStatus::NeedsCheck);
}

#[tokio::test]
async fn a_restart_mark_that_was_already_there_is_noticed_again() {
    let distro = Distro::new(&[("alpha", "1.0", "2.0")]);
    fs::create_dir_all(distro.dir.path().join("var/run")).unwrap();
    distro.write("var/run/reboot-required", "");
    distro.write("var/run/reboot-required.pkgs", "alpha\n");
    distro.write("sim", "Inst alpha [1.0] (2.0 Demo:1)\n");
    distro.write("act", "sleep 0.05; touch \"$D/var/run/reboot-required\"");
    let apps = distro.scan().await;
    let run = distro.execute(&distro.plan(&apps).await, &UpdateExecuteOptions::default()).await;
    assert_eq!(run.results[0].outcome, HistoryOutcome::RebootRequired);
}

/// 받은 `.deb`를 설치했던 프로그램과, 그 저장소의 새 배포 파일 하나
async fn deb_app(distro: &Distro, name: &str, deb: &str) -> AppEntry {
    distro.write(&format!("local/{name}"), "");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/demo_2.0_{ARCH}.deb", listener.local_addr().unwrap());
    let body = deb.replace("ARCH", ARCH);
    let size = body.len();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let _ = stream.read(&mut [0; 2048]);
            let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
    let mut app = named(&distro.scan().await, name).clone();
    app.github = serde_json::from_value(serde_json::json!({
        "owner": "demo", "repo": "demo", "full_name": "demo/demo", "html_url": "https://github.com/demo/demo",
        "original_full_name": null, "owner_changed": false, "repo_renamed": false, "archived": null, "evidence": {"kind": "user_manual"}
    }))
    .unwrap();
    app.release = serde_json::from_value(serde_json::json!({
        "tag_name": "v2.0", "display_version": "2.0", "name": null, "published_at": "2026-12-01T00:00:00Z", "age_days": 20,
        "prerelease": false, "html_url": "https://github.com/demo/demo/releases/tag/v2.0", "release_notes": null,
        "assets": [{"name": format!("demo_2.0_{ARCH}.deb"), "size": size, "download_url": url}]
    }))
    .unwrap();
    evaluate_app(&mut app, 3, Utc::now());
    distro.save(vec![app]).remove(0)
}

#[tokio::test]
async fn a_deb_is_installed_only_when_it_is_newer_and_really_installed() {
    let unverified = || UpdateExecuteOptions { allow_unverified: true, ..allow() };
    let install = "for a in \"$@\"; do case \"$a\" in *.deb) printf 2.0 > \"$D/state/demo\";; esac; done";
    for (installed, deb, act, expected) in [
        ("1.0", "demo\n2.0\nARCH\n", install, HistoryOutcome::Succeeded),
        ("1.0", "demo\n2.0\nall\n", install, HistoryOutcome::Succeeded),
        // 명령이 성공했는데 버전이 그대로이다.
        ("1.0", "demo\n2.0\nARCH\n", "exit 0", HistoryOutcome::Failed),
        ("1.0", "demo\n1.0\nARCH\n", install, HistoryOutcome::Failed),
        ("1.0", "demo\n2.0\nriscv64\n", install, HistoryOutcome::Failed),
        ("1.0", "other\n2.0\nARCH\n", install, HistoryOutcome::Failed),
    ] {
        let distro = Distro::new(&[("demo", installed, installed)]);
        distro.write("act", act);
        let app = deb_app(&distro, "demo", deb).await;
        let run = distro.execute(&distro.plan(std::slice::from_ref(&app)).await, &unverified()).await;
        assert_eq!(run.results[0].outcome, expected, "{deb:?} {:?}", run.results[0]);
        let log = distro.log();
        assert_eq!(log.len(), usize::from(deb.starts_with("demo\n2.0") && !deb.contains("riscv")), "{deb:?}");
        assert!(log.iter().all(|line| line.split(' ').next_back().unwrap().starts_with('/')), "{log:?}");
    }
}

/// 패키지를 읽거나 모의 실행하는 동안 취소하면 apt를 실행하지 않는다.
#[tokio::test]
async fn cancelling_while_a_deb_is_checked_never_starts_apt() {
    for step in ["dpkg-deb", "apt-get"] {
        let distro = Distro::new(&[("demo", "1.0", "1.0")]);
        let app = deb_app(&distro, "demo", "demo\n2.0\nARCH\n").await;
        let plan = distro.plan(&[app]).await;
        let root = distro.dir.path().to_path_buf();
        let wait = format!("touch '{0}/checking'; while [ ! -e '{0}/cancelled' ]; do sleep 0.02; done\n", root.display());
        match step {
            "dpkg-deb" => program::write_script(&root.join("bin/dpkg-deb"), &format!("#!/bin/sh\n{wait}{DPKG_DEB}")),
            _ => distro.write("simsh", &wait),
        }
        let stop = Arc::new(AtomicBool::new(false));
        let cancel = stop.clone();
        let watch = std::thread::spawn(move || {
            while !root.join("checking").exists() {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            cancel.store(true, std::sync::atomic::Ordering::Relaxed);
            fs::write(root.join("cancelled"), "").unwrap();
        });
        let consent = UpdateExecuteOptions { allow_unverified: true, ..allow() };
        let run = execute_update_plan_with_runtime(&distro.paths, &plan.plan_id, &consent, stop, &distro.runtime(), None).await.unwrap();
        watch.join().unwrap();
        let done = &run.results[0];
        assert_eq!((done.outcome, done.block_code), (HistoryOutcome::UserCancelled, Some(BlockCode::UserCancelled)), "{step}: {done:?}");
        assert!(distro.log().is_empty(), "{step}: {:?}", distro.log());
    }
}

fn only(apps: &[(&AppEntry, UpdateExecuteOptions)]) -> AppConsents {
    AppConsents(apps.iter().map(|(app, given)| (app.id.clone(), given.clone())).collect())
}

/// 함께 바뀌는 패키지를 apt 목록이나 다른 `.deb`에서 확인받았어도, 처음 설치하는 `.deb`는 그 결과를 본 뒤에 따로 확인받는다.
#[tokio::test]
async fn a_new_deb_is_not_covered_by_the_consent_of_other_apps() {
    let distro = Distro::new(&[("alpha", "1.0", "2.0"), ("fresh", "1.0", "1.0"), ("retried", "1.0", "1.0")]);
    distro.write("simsh", "case \"$*\" in *alpha=*) echo 'Remv old [1.0]';; *.deb*) echo 'Inst extra (1.0 Demo:1)';; esac");
    distro.write("act", "for a in \"$@\"; do case \"$a\" in *.deb) printf 2.0 > \"$D/state/$(head -n 1 \"$a\")\";; esac; done");
    let retried = deb_app(&distro, "retried", "retried\n2.0\nARCH\n").await;
    let fresh = deb_app(&distro, "fresh", "fresh\n2.0\nARCH\n").await;
    let alpha = named(&distro.scan().await, "alpha").clone();
    let apps = distro.save(vec![fresh.clone(), retried.clone(), alpha.clone()]);
    let plan = distro.plan(&apps).await;
    let unverified = UpdateExecuteOptions { allow_unverified: true, ..UpdateExecuteOptions::default() };
    let both = UpdateExecuteOptions { allow_unverified: true, ..allow() };
    let run = distro.execute(&plan, only(&[(&fresh, unverified), (&retried, both), (&alpha, allow())])).await;
    let blocked: Vec<_> = run.results.iter().filter_map(|r| r.block_code.map(|code| (&r.app_id, code))).collect();
    assert_eq!(blocked, [(&fresh.id, BlockCode::SystemChanges)], "{:?}", run.results);
    assert_eq!(run.succeeded, 2, "{:?}", run.results);
    assert_eq!(fs::read_to_string(distro.dir.path().join("state/fresh")).unwrap(), "1.0");
    assert_eq!(distro.log().len(), 2, "{:?}", distro.log());
}

/// 확인받은 apt 항목과 그렇지 않은 항목을 한 명령으로 묶지 않는다.
#[tokio::test]
async fn an_apt_app_without_consent_does_not_join_the_command() {
    for (first, second) in [("alpha", "beta"), ("beta", "alpha")] {
        let distro = Distro::new(&[("alpha", "1.0", "2.0"), ("beta", "1.0", "2.0")]);
        distro.write("simsh", "case \"$*\" in *alpha=*) echo 'Remv old-alpha [1.0]';; esac; case \"$*\" in *beta=*) echo 'Remv old-beta [1.0]';; esac");
        let apps = distro.scan().await;
        let plan = distro.plan(&apps).await;
        assert_eq!(plan.also_changed.len(), 2);
        let run = distro.execute(&plan, only(&[(named(&apps, first), allow())])).await;
        assert_eq!(outcome(&run, named(&apps, first)), HistoryOutcome::Succeeded, "{:?}", run.results);
        let blocked = run.results.iter().find(|r| r.app_id == named(&apps, second).id).unwrap();
        assert_eq!(blocked.block_code, Some(BlockCode::SystemChanges));
        assert!(distro.log().len() == 1 && distro.log()[0].ends_with(&format!(" {first}=2.0")), "{:?}", distro.log());
    }
}

#[tokio::test]
async fn a_deb_replaced_after_the_check_is_not_installed() {
    let distro = Distro::new(&[("demo", "1.0", "1.0")]);
    // 모의 실행까지 마친 뒤 받은 파일이 바뀐 상황
    distro.write("simsh", "for f in \"$@\"; do :; done; echo changed >> \"$f\"");
    let app = deb_app(&distro, "demo", "demo\n2.0\nARCH\n").await;
    let options = UpdateExecuteOptions { allow_unverified: true, ..allow() };
    let run = distro.execute(&distro.plan(std::slice::from_ref(&app)).await, &options).await;
    assert_eq!(run.results[0].outcome, HistoryOutcome::Failed);
    assert!(distro.log().is_empty());
}

#[tokio::test]
async fn runtimes_are_updated_as_one_item() {
    let distro = Distro::new(&[]);
    distro.write("flatpak", "2.0");
    distro.write("runtime", "aaaaaaaaaaaa");
    let apps = distro.scan().await;
    let runtimes = named(&apps, "runtimes");
    assert_eq!((apps.len(), runtimes.status), (2, AppStatus::Outdated));
    assert_eq!(named(&apps, "org.example.App").status, AppStatus::UpToDate);
    let plan = distro.plan(std::slice::from_ref(runtimes)).await;
    assert!(!plan.items[0].can_rollback);
    let run = distro.execute(&plan, &UpdateExecuteOptions::default()).await;
    assert_eq!(run.succeeded, 1, "{:?}", run.results);
    assert!(distro.log()[0].ends_with("runtime/org.example.Platform/x86_64/26"), "{:?}", distro.log());
    let plan = prepare_uninstall_with(&distro.paths, &runtimes.id, &distro.uninstall_runtime()).unwrap();
    assert_eq!(plan.block_code, Some(UninstallBlock::EssentialPackage));
    assert_eq!(named(&distro.scan().await, "runtimes").status, AppStatus::UpToDate);
}

#[tokio::test]
async fn snap_updates_returns_to_the_previous_revision_and_is_removed() {
    let distro = Distro::new(&[]);
    distro.write("snap", "1");
    let listener = UnixListener::bind(distro.dir.path().join("run/snapd.socket")).unwrap();
    let state = distro.dir.path().join("snap");
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut request = Vec::new();
            let mut part = [0; 512];
            while !request.ends_with(b"\r\n\r\n") {
                let read = stream.read(&mut part).unwrap();
                request.extend_from_slice(&part[..read]);
            }
            let finds = String::from_utf8_lossy(&request).contains("/v2/find");
            let installed = fs::read_to_string(&state).ok();
            let snap = |revision: &str| {
                serde_json::json!({"name": "demo", "version": format!("{revision}.0"), "revision": revision, "status": "active",
                    "type": "app", "apps": [{"name": "demo"}]})
            };
            let snaps: Vec<_> = match installed.as_deref() {
                Some("1") if finds => vec![snap("2")],
                Some(revision) if !finds => vec![snap(revision)],
                _ => Vec::new(),
            };
            let _ = write!(stream, "HTTP/1.0 200 OK\r\n\r\n{}", serde_json::json!({"type": "sync", "result": snaps}));
        }
    });
    let apps = distro.scan().await;
    assert_eq!(apps[0].status, AppStatus::Outdated);
    let run = distro.execute(&distro.plan(&apps).await, &UpdateExecuteOptions::default()).await;
    assert_eq!((run.succeeded, run.results[0].can_rollback), (1, true), "{:?}", run.results);
    let (lock, _) = RunLock::acquire(&distro.paths).await.unwrap();
    rollback_any(&lock, &distro.paths, &apps[0].id, None, &distro.runner).await.unwrap();
    drop(lock);
    let plan = prepare_uninstall_with(&distro.paths, &apps[0].id, &distro.uninstall_runtime()).unwrap();
    let result = execute_uninstall_with(&distro.paths, &apps[0].id, &plan.plan_id, distro.uninstall_runtime()).await.unwrap();
    assert_eq!(result.outcome, HistoryOutcome::Uninstalled, "{}", result.reason);
    assert_eq!(distro.log(), ["snap refresh demo", "snap revert demo --revision 1", "snap remove demo"]);
}

#[tokio::test]
async fn missing_tools_are_not_errors() {
    let empty = tempfile::tempdir().unwrap();
    let tools = Tools { bin: empty.path().join("bin"), root: Path::new(empty.path()).to_path_buf() };
    let scan = system::scan(&tools).await;
    assert!(scan.entries.is_empty() && scan.errors.is_empty());
}
