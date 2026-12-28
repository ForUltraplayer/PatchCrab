//! @file mod.rs
//! @brief 가짜 winget과 임시 폴더로 만든 시험용 PC(여러 통합 시험이 함께 씀)
#![allow(dead_code)]

use patchcrab_core::detect::merge::merge_sources;
use patchcrab_core::detect::registry::RegistryRawEntry;
use patchcrab_core::model::{
    AppConfig, AppEntry, AppStatus, InstallerFacts, InstallerKind, InventorySnapshot, ManagementChannel,
    SCHEMA_VERSION, SourceKind, UpgradeBehavior, WingetInfo,
};
use patchcrab_core::state::{AppPaths, InventoryStore};
use patchcrab_core::update::{
    RunControl, UpdateExecuteOptions, UpdateItemResult, UpdatePlan, UpdateRunSummary, UpdateRuntime,
    execute_update_plan_with_runtime, prepare_update_plan_with_client,
};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

pub const FAILED: i32 = 0x8A15_0006_u32 as i32;

/// 제거 목록을 `arp` 폴더의 파일로 대신한다. 파일 이름이 등록 이름이고 내용이 버전이다.
/// `user#`로 시작하면 현재 사용자용 등록이다.
pub struct Pc {
    pub dir: tempfile::TempDir,
    pub paths: AppPaths,
}

pub fn entry(file: &str, version: &str) -> RegistryRawEntry {
    let (root, name) = file.split_once('#').map_or(("Machine", file), |(_, name)| ("User", name));
    RegistryRawEntry {
        arp_id: format!(r"ARP\{root}\X64\{name}"),
        subkey: name.into(),
        display_name: name.into(),
        display_version: Some(version.into()),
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
    }
}

impl Pc {
    pub fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("arp")).unwrap();
        fs::write(dir.path().join("arp").join("Unrelated"), "9").unwrap();
        let paths = AppPaths::from_root(dir.path().join("data"));
        Self { dir, paths }
    }

    pub fn path(&self, relative: &str) -> PathBuf {
        self.dir.path().join(relative)
    }

    /// 설치 위치는 등록되지 않았고 실행 파일 자리에는 제거 프로그램이 등록된 프로그램
    pub fn install(&self, name: &str) -> AppEntry {
        let folder = self.path(name);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("Uninstall.exe"), b"x").unwrap();
        fs::write(self.path("arp").join(name), "1.0.0").unwrap();
        let mut raw = entry(name, "1.0.0");
        raw.executable_path = Some(folder.join("Uninstall.exe").to_string_lossy().into());
        let mut app = merge_sources(vec![raw], vec![], vec![], &HashMap::new(), &AppConfig::default()).remove(0);
        app.sources.push(SourceKind::Winget);
        app.management = ManagementChannel::Winget;
        app.status = AppStatus::Outdated;
        app.latest_version_raw = Some("2.0.0".into());
        app.winget = Some(WingetInfo {
            package_id: format!("Acme.{name}"),
            installed_version: Some("1.0.0".into()),
            available_version: Some("2.0.0".into()),
            source: Some("winget".into()),
            installed_scope: Some("Machine".into()),
            installer_category: Some("exe".into()),
            upgrade_behavior: Some(UpgradeBehavior::Install),
            found_by_id: Some(true),
            ..Default::default()
        });
        app
    }

    /// 설치 파일의 위치가 근거에 섞이지 않게 등록과 winget의 범위만 남긴다.
    pub fn install_in(&self, scope: &str, name: &str, facts: Option<InstallerFacts>) -> AppEntry {
        let file = if scope == "User" { format!("user#{name}") } else { name.to_string() };
        fs::write(self.path("arp").join(&file), "1.0.0").unwrap();
        let template = self.install(name);
        if scope == "User" {
            fs::remove_file(self.path("arp").join(name)).unwrap();
        }
        let mut app = merge_sources(vec![entry(&file, "1.0.0")], vec![], vec![], &HashMap::new(), &AppConfig::default()).remove(0);
        app.sources = template.sources;
        (app.management, app.status) = (template.management, template.status);
        app.latest_version_raw = template.latest_version_raw;
        app.winget = template.winget.map(|w| WingetInfo { installed_scope: Some(scope.into()), installer: facts, ..w });
        app
    }

    pub fn save(&self, apps: Vec<AppEntry>) {
        let snapshot: InventorySnapshot = serde_json::from_value(serde_json::json!({
            "schema_version": SCHEMA_VERSION, "scanned_at": "2026-12-26T00:00:00Z", "checked_at": null,
            "min_release_age_days": 3, "winget_error": null, "warnings": [], "apps": apps
        }))
        .unwrap();
        InventoryStore::new(self.paths.inventory_path()).save(&snapshot).unwrap();
    }

    pub fn winget(&self, upgrade: &str) -> PathBuf {
        let path = self.path("winget.cmd");
        let body = format!("@echo off\r\nif \"%1\"==\"list\" exit /b -1978335212\r\necho Starting package install...\r\n{upgrade}\r\n");
        fs::write(&path, body).unwrap();
        path
    }

    pub fn runtime(&self, upgrade: &str) -> UpdateRuntime {
        let arp = self.path("arp");
        UpdateRuntime {
            winget_exe: Some(self.winget(upgrade).to_string_lossy().into()),
            mock_running_processes: Some(vec![]),
            mock_running_as_admin: Some(false),
            mock_other_account: Some(false),
            mock_internet_lost: Some(false),
            read_registry: Some(Arc::new(move || {
                fs::read_dir(&arp)
                    .unwrap()
                    .flatten()
                    .map(|f| entry(&f.file_name().to_string_lossy(), &fs::read_to_string(f.path()).unwrap_or_default()))
                    .collect()
            })),
            manifest_dir: Some(self.path("manifests-cache")),
            leftover_limit: Some(Duration::from_secs(20)),
            settle_grace: Some(Duration::from_millis(300)),
            ..Default::default()
        }
    }

    pub async fn plan(&self, apps: Vec<AppEntry>, runtime: &UpdateRuntime) -> UpdatePlan {
        let ids: Vec<_> = apps.iter().map(|a| a.id.clone()).collect();
        self.save(apps);
        prepare_update_plan_with_client(&self.paths, &ids, &HashMap::new(), None, Some(runtime)).await.unwrap()
    }

    pub async fn run(&self, plan: &UpdatePlan, options: &UpdateExecuteOptions, runtime: &UpdateRuntime) -> UpdateRunSummary {
        let control = RunControl::default();
        execute_update_plan_with_runtime(&self.paths, &plan.plan_id, options, control, runtime, None).await.unwrap()
    }

    pub async fn run_one(&self, app: AppEntry, runtime: &UpdateRuntime) -> UpdateItemResult {
        let plan = self.plan(vec![app], runtime).await;
        self.run(&plan, &UpdateExecuteOptions::default(), runtime).await.results.remove(0)
    }
}
