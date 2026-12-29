//! @file product.rs
//! @brief 제품 이름이 한곳에서 정한 값과 같은지, 설치한 자신을 찾아 저장소와 배포 파일을 하나로 고르고 스스로는 업데이트하지 않는지 확인하는 시험

mod common;

use patchcrab_core::detect::merge::merge_sources;
use patchcrab_core::detect::portable::scan_portable_dirs;
use patchcrab_core::model::{AppConfig, AppEntry, AppStatus, InstallerKind, ReleaseAsset, ReleaseInfo, SourceKind};
use patchcrab_core::product;
use patchcrab_core::status::evaluate_app;
use patchcrab_core::update::asset::{self, AssetKind, WindowsForm, WindowsHost};
use patchcrab_core::update::backup::ADMIN_REASONS;
use patchcrab_core::update::{BlockCode, HistoryOutcome, UpdateExecuteOptions, UpdateRuntime};
use common::Pc;
use serde_json::Value;
use std::collections::HashMap;
use std::fs;
use std::path::Path;

fn root() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read_json(file: &str) -> Value {
    serde_json::from_str(&fs::read_to_string(root().join(file)).unwrap()).unwrap()
}

/// 배포 파일 이름의 규칙. `scripts/package.mjs`가 이 이름으로 만든다.
fn release_files(version: &str) -> Vec<ReleaseAsset> {
    let name = product::NAME;
    ["x64", "arm64"]
        .into_iter()
        .flat_map(|arch| {
            [
                format!("{name}_{version}_windows_{arch}-setup.exe"),
                format!("{name}_{version}_windows_{arch}_portable.zip"),
                format!("{name}_{version}_linux_{arch}.deb"),
                format!("{name}_{version}_linux_{arch}.AppImage"),
            ]
        })
        .chain(["SHA256SUMS.txt".to_string()])
        .map(|name| ReleaseAsset {
            id: None,
            download_url: format!("{}/releases/download/v{version}/{name}", product::REPOSITORY),
            name,
            size: 1,
            digest: Some(format!("sha256:{}", "a".repeat(64))),
            content_type: None,
        })
        .collect()
}

#[test]
fn every_place_uses_the_same_product_name() {
    fs::read_dir(root().join("locales")).unwrap().for_each(|folder| {
        let file = folder.unwrap().path().join("shared.json");
        let shared: Value = serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(shared["app_name"], product::NAME, "{}", file.display());
    });
    let tauri = read_json("src-tauri/tauri.conf.json");
    assert_eq!(tauri["productName"], product::NAME);
    assert_eq!(tauri["bundle"]["publisher"], product::NAME);
    assert_eq!(tauri["bundle"]["homepage"], product::REPOSITORY);
    // Tauri는 대문자 앞에 `-`를 넣어 패키지 이름을 만든다.
    let kebab = product::NAME.chars().enumerate().fold(String::new(), |mut text, (i, c)| {
        if c.is_ascii_uppercase() && i > 0 {
            text.push('-');
        }
        text.push(c.to_ascii_lowercase());
        text
    });
    assert_eq!(kebab, product::DEB_PACKAGE);
    assert!(product::USER_AGENT.starts_with(&format!("{}/", product::NAME)), "{}", product::USER_AGENT);
    assert!(product::PROTECTED_PREFIX.starts_with(product::NAME));
    let hooks = fs::read_to_string(root().join("src-tauri/installer/hooks.nsh")).unwrap();
    let defined = |name: &str, value: &str| hooks.contains(&format!("!define {name} \"{value}\""));
    assert!(defined("CLI_NAME", product::COMMAND) && (cfg!(not(windows)) || defined("DATA_FOLDER", product::DATA_FOLDER)));
}

/// 이전 이름으로 공개한 적이 없으므로 저장소의 어떤 파일에도 남기지 않는다.
#[test]
fn the_previous_name_is_not_left_anywhere() {
    fn files(folder: &Path, found: &mut Vec<std::path::PathBuf>) {
        fs::read_dir(folder).unwrap().flatten().for_each(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            let path = entry.path();
            if entry.file_type().unwrap().is_dir() {
                // 빌드 결과와 받아 온 파일은 보지 않는다.
                if !matches!(name.as_str(), ".git" | "node_modules" | "target" | "dist" | "release" | "verify" | "bundle") {
                    files(&path, found);
                }
            } else if name != ".git" {
                found.push(path);
            }
        });
    }
    // 이 파일도 확인하므로 이전 이름을 나누어 적는다.
    let forms = ["", "-", "_", " "].map(|between| ["app", "keep"].join(between));
    let mut all = Vec::new();
    files(&root(), &mut all);
    assert!(all.len() > 100);
    let left: Vec<_> = all
        .iter()
        .filter(|path| {
            let text = String::from_utf8_lossy(&fs::read(path).unwrap()).to_lowercase();
            let name = path.strip_prefix(root()).unwrap().to_string_lossy().to_lowercase();
            forms.iter().any(|form| text.contains(form) || name.contains(form))
        })
        .map(|path| path.strip_prefix(root()).unwrap().to_string_lossy().replace('\\', "/"))
        .collect();
    assert!(left.is_empty(), "이전 이름이 남은 파일: {left:?}");
}

#[test]
fn one_release_file_fits_each_way_of_installing() {
    let files = release_files("0.2.0");
    let names = [product::NAME.to_string(), "patchcrab-desktop".to_string()];
    for arch in ["x86_64", "aarch64"] {
        let short = if arch == "x86_64" { "x64" } else { "arm64" };
        for (form, expected, kind) in [
            (WindowsForm::Installed(InstallerKind::Exe), format!("_windows_{short}-setup.exe"), AssetKind::InstallerExe),
            (WindowsForm::Portable, format!("_windows_{short}_portable.zip"), AssetKind::PortableZip),
        ] {
            let (chosen, choices, ask) = asset::select_for_windows(&names, &files, WindowsHost { arch, form });
            let chosen = chosen.unwrap();
            assert!(chosen.name.ends_with(&expected) && chosen.kind == kind && !ask, "{arch} {form:?}: {choices:?}");
        }
        for (form, expected) in [
            (asset::linux::InstalledForm::Deb, format!("_linux_{short}.deb")),
            (asset::linux::InstalledForm::AppImage, format!("_linux_{short}.AppImage")),
        ] {
            let host = asset::linux::LinuxHost { arch, form, musl_only: false, is_static: false };
            let (chosen, choices, ask) = asset::linux::select(&names, &files, host);
            assert!(chosen.unwrap().name.ends_with(&expected) && choices.len() == 1 && !ask, "{arch} {form:?}: {choices:?}");
        }
    }
    let sums = asset::find_checksum_asset(&files, &files[0].name).unwrap();
    assert_eq!(sums.name, "SHA256SUMS.txt");
    assert_eq!(asset::extract_version_from_asset_name(&files[0].name).as_deref(), Some("0.2.0"));
}

/// 화면과 CLI의 기록이 같은 항목을 `관리자 권한 필요`로 표시한다.
#[test]
fn the_app_and_the_cli_agree_on_records_that_needed_admin_rights() {
    let source = fs::read_to_string(root().join("src/updateRun.ts")).unwrap();
    let list = source.split("const ADMIN_REASONS = [").nth(1).unwrap().split(']').next().unwrap();
    let in_app: Vec<&str> = list.split('"').skip(1).step_by(2).collect();
    let in_cli = ADMIN_REASONS.map(|code| serde_json::to_value(code).unwrap().as_str().unwrap().to_string());
    assert_eq!(in_app, in_cli);
}

/// 설치 파일이 만드는 제거 목록과 폴더의 모양으로 자신을 만든다.
fn installed(pc: &Pc) -> AppEntry {
    let folder = pc.path("Programs").join(product::NAME);
    fs::create_dir_all(folder.join("bin")).unwrap();
    ["patchcrab-desktop.exe", "uninstall.exe", "bin/pcrab.exe"].into_iter().for_each(|file| fs::write(folder.join(file), "MZ").unwrap());
    let mut registered = common::entry(&format!("user#{}", product::NAME), "0.1.0");
    registered.publisher = Some(product::NAME.into());
    registered.install_location = Some(folder.display().to_string());
    registered.executable_path = Some(folder.join("patchcrab-desktop.exe").display().to_string());
    let (owner, repo) = product::REPOSITORY.trim_start_matches("https://github.com/").split_once('/').unwrap();
    registered.github_repo = Some((owner.into(), repo.into(), "URLUpdateInfo".into(), product::REPOSITORY.into()));
    let portable = if cfg!(windows) { scan_portable_dirs(&[(pc.path("Programs"), 3)], &HashMap::new()) } else { vec![] };
    let mut apps = merge_sources(vec![registered], vec![], portable, &HashMap::new(), &AppConfig::default());
    assert_eq!(apps.len(), 1, "앱과 CLI가 다른 프로그램으로 나뉨: {apps:?}");
    let mut app = apps.remove(0);
    let release = serde_json::json!({
        "tag_name": "v0.2.0", "display_version": "0.2.0", "html_url": format!("{}/releases/tag/v0.2.0", product::REPOSITORY),
        "published_at": "2026-01-01T00:00:00Z", "prerelease": false,
    });
    let mut release: ReleaseInfo = serde_json::from_value(release).unwrap();
    release.assets = release_files("0.2.0");
    app.release = Some(release);
    evaluate_app(&mut app, 3, chrono::Utc::now());
    app
}

#[tokio::test]
async fn the_installed_app_is_listed_once_and_does_not_update_itself() {
    let pc = Pc::new();
    let app = installed(&pc);
    assert_eq!((app.name.as_str(), app.status, app.itself), (product::NAME, AppStatus::Outdated, true));
    assert!(app.sources.contains(&SourceKind::Registry), "{:?}", app.sources);
    assert!(product::REPOSITORY.ends_with(&app.github.as_ref().unwrap().full_name));
    if cfg!(windows) {
        let (chosen, choices, ask) = asset::select_for_host(&app, &app.release.as_ref().unwrap().assets);
        assert!(chosen.is_some() && choices.len() == 1 && !ask, "{choices:?}");
    }

    // 이 PC의 기본 CPU와 다른 `.deb`에는 이름 뒤에 CPU가 붙는다. 이름이 같은 다른 관리자의 패키지는 자신이 아니다.
    let package = |manager: &str, name: &str| {
        let mut app = app.clone();
        app.system_package = Some(serde_json::from_value(serde_json::json!({ "manager": manager, "name": name })).unwrap());
        product::is_itself(&app)
    };
    assert!(package("apt", "patch-crab") && package("apt", "patch-crab:arm64"));
    assert!(!package("apt", "patch-crab-tools") && !package("snap", "patch-crab"));

    let runtime = UpdateRuntime::default();
    let plan = pc.plan(vec![app], &runtime).await;
    assert_eq!(plan.items[0].block_code, Some(BlockCode::OwnApp));
    assert_eq!(plan.items[0].blocked_reason.as_deref(), Some(format!("{} 새 버전은 자체 업데이트로 설치합니다.", product::NAME).as_str()));
    let run = pc.run(&plan, &UpdateExecuteOptions::default(), &runtime).await;
    assert_eq!((run.results[0].outcome, run.results[0].block_code), (HistoryOutcome::Failed, Some(BlockCode::OwnApp)));
    assert_eq!(run.results[0].next_action.as_deref(), Some(format!("{} 자체 업데이트를 실행하세요.", product::NAME).as_str()));
}
