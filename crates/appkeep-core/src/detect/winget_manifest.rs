//! @file winget_manifest.rs
//! @brief winget 패키지 정보(YAML)에서 설치본에 맞는 항목의 `UpgradeBehavior` 판정
//!
//! `winget show`는 이 값을 출력하지 않는다. winget이 저장해 둔 사본을 먼저 읽고, 없으면 공식 저장소(microsoft/winget-pkgs)의 같은 파일을 읽는다.

use crate::detect::winget_link::is_valid_package_id;
use crate::github::GitHubClient;
use crate::model::{UpgradeBehavior, WingetInfo};
use crate::detect::winget;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use yaml_rust2::{Yaml, YamlLoader};

const MANIFEST_MAX_BYTES: usize = 2 * 1024 * 1024;
const OFFICIAL_SOURCE: &str = "https://raw.githubusercontent.com/microsoft/winget-pkgs/master";

/// 동시에 여러 개를 실행하면 winget이 아무 출력 없이 끝날 때가 있어 수를 줄인다.
const WINGET_CHECK_CONCURRENCY: usize = 3;

/// 업데이트하기 전에 알아야 하는 winget 쪽의 사정.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WingetCheck {
    pub behavior: Option<UpgradeBehavior>,
    pub found_by_id: Option<bool>,
}

/// 비어 있는 곳은 조회하지 않는다. 시험에서는 가짜 winget과 폴더로 바꿔 끼운다.
pub struct WingetCheckSource<'a> {
    pub client: Option<&'a GitHubClient>,
    pub cache_dir: Option<&'a Path>,
    pub winget_exe: Option<String>,
}

/// 새 버전이 있는 항목의 업데이트 방식과, 업데이트 명령이 설치본을 찾는지 확인한다. 이미 읽은 값은 다시 조회하지 않는다.
pub async fn check_updates(
    targets: Vec<(String, WingetInfo)>,
    source: WingetCheckSource<'_>,
) -> HashMap<String, WingetCheck> {
    let limit = Arc::new(Semaphore::new(WINGET_CHECK_CONCURRENCY));
    let mut set = JoinSet::new();
    for (app_id, info) in targets {
        let (limit, client) = (limit.clone(), source.client.cloned());
        let (cache_dir, winget_exe) = (source.cache_dir.map(Path::to_path_buf), source.winget_exe.clone());
        set.spawn(async move {
            let _permit = limit.acquire_owned().await;
            let behavior = match (info.upgrade_behavior, info.available_version.as_deref()) {
                (Some(known), _) if known != UpgradeBehavior::Unknown => known,
                (_, Some(version)) => {
                    read_upgrade_behavior(&info, version, client.as_ref(), cache_dir.as_deref()).await
                }
                (_, None) => UpgradeBehavior::Unknown,
            };
            let found_by_id = match (info.found_by_id, winget_exe) {
                (None, Some(exe)) if winget::is_catalog_package_id(&info.package_id) => {
                    winget::query_installed_id_with(&exe, &info.package_id, info.source.as_deref())
                        .await
                        .ok()
                        .map(|found| !found.is_empty())
                }
                (known, _) => known,
            };
            (app_id, WingetCheck { behavior: Some(behavior), found_by_id })
        });
    }
    set.join_all().await.into_iter().collect()
}

/// winget이 `show` · `upgrade` 때 내려받은 패키지 정보를 두는 폴더. 문서에 없는 위치이므로 없을 수 있다.
fn winget_cache_dir() -> PathBuf {
    std::env::temp_dir().join(r"WinGet\cache\V2_M\Microsoft.Winget.Source_8wekyb3d8bbwe")
}

/// `manifests/a/Acme/Sample/1.2.0`. 경로를 벗어나거나 주소를 바꾸는 글자가 있으면 `None`이다.
fn manifest_dir(package_id: &str, version: &str) -> Option<String> {
    let safe_version = !version.is_empty()
        && !version.contains("..")
        && version.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+'));
    if !is_valid_package_id(package_id) || !safe_version {
        return None;
    }
    let first = package_id.chars().next()?.to_lowercase();
    Some(format!("manifests/{first}/{}/{version}", package_id.replace('.', "/")))
}

/// 업데이트할 버전의 패키지 정보를 읽어 설치본에 적용되는 방식을 정한다. 읽지 못하면 `Unknown`이다.
/// `cache_dir`은 시험에서 바꿔 끼운다. `client`가 없으면 저장된 사본만 본다.
pub async fn read_upgrade_behavior(
    info: &WingetInfo,
    version: &str,
    client: Option<&GitHubClient>,
    cache_dir: Option<&Path>,
) -> UpgradeBehavior {
    let Some(dir) = manifest_dir(&info.package_id, version) else {
        return UpgradeBehavior::Unknown;
    };
    let cached = cache_dir
        .map_or_else(winget_cache_dir, Path::to_path_buf)
        .join(&dir);
    let text = match newest_file(&cached) {
        Some(text) => text,
        None => {
            let Some(client) = client else {
                return UpgradeBehavior::Unknown;
            };
            let url = format!("{OFFICIAL_SOURCE}/{dir}/{}.installer.yaml", info.package_id);
            let Ok(text) = client.fetch_text_https(&url, MANIFEST_MAX_BYTES).await else {
                return UpgradeBehavior::Unknown;
            };
            text
        }
    };
    behavior_for(&text, info, std::env::consts::ARCH)
}

/// 파일 이름은 내용 해시의 앞부분이다. 같은 버전의 정보가 고쳐지면 여러 개가 남으므로 마지막에 받은 것을 쓴다.
fn newest_file(dir: &Path) -> Option<String> {
    let newest = fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter_map(|e| {
            let meta = e.metadata().ok().filter(|m| m.is_file() && m.len() <= MANIFEST_MAX_BYTES as u64)?;
            Some((meta.modified().ok()?, e.path()))
        })
        .max()?;
    fs::read_to_string(newest.1).ok()
}

struct Installer {
    architecture: String,
    scope: Option<String>,
    category: Option<&'static str>,
    behavior: UpgradeBehavior,
}

/// 항목마다 값이 다를 수 있다. 설치된 범위 · 종류 · 구조로 좁히고도 값이 갈리면 정하지 않는다.
fn behavior_for(manifest: &str, info: &WingetInfo, os_arch: &str) -> UpgradeBehavior {
    let Ok(docs) = YamlLoader::load_from_str(manifest) else {
        return UpgradeBehavior::Unknown;
    };
    let Some(nodes) = docs.first().and_then(|root| root["Installers"].as_vec()) else {
        return UpgradeBehavior::Unknown;
    };
    let root = &docs[0];
    let candidates: Vec<Installer> = nodes
        .iter()
        .map(|node| read_installer(root, node))
        .filter(|i| runs_on(&i.architecture, os_arch))
        .collect();
    let mut installers: Vec<&Installer> = candidates.iter().collect();
    if let Some(scope) = lower(info.installed_scope.as_deref()) {
        installers.retain(|i| i.scope.as_ref().is_none_or(|s| *s == scope));
    }
    if let Some(category) = lower(info.installer_category.as_deref()) {
        installers.retain(|i| i.category.is_none_or(|c| c == category));
    }
    if let Some(arch) = lower(info.installed_architecture.as_deref())
        && installers.iter().any(|i| i.architecture == arch)
    {
        installers.retain(|i| i.architecture == arch);
    }
    match installers.split_first() {
        Some((first, rest)) if rest.iter().all(|i| i.behavior == first.behavior) => first.behavior,
        // 하나로 정하지 못해도 후보에 있는 위험은 알린다. 새 버전의 설치 파일 종류가 바뀌면 맞는 항목이 하나도 없을 수 있다.
        Some(_) => risk_among(installers.iter().copied()),
        None => risk_among(candidates.iter()),
    }
}

/// `deny`가 섞여 있어도 이 설치본이 막혔다는 뜻은 아니므로, 모든 후보가 막혔을 때만 `Deny`로 본다.
fn risk_among<'a>(mut candidates: impl Iterator<Item = &'a Installer> + Clone) -> UpgradeBehavior {
    if candidates.clone().next().is_some() && candidates.clone().all(|i| i.behavior == UpgradeBehavior::Deny) {
        UpgradeBehavior::Deny
    } else if candidates.any(|i| i.behavior == UpgradeBehavior::UninstallPrevious) {
        UpgradeBehavior::MayUninstallPrevious
    } else {
        UpgradeBehavior::Unknown
    }
}

fn lower(value: Option<&str>) -> Option<String> {
    value.map(|v| v.trim().to_ascii_lowercase()).filter(|v| !v.is_empty())
}

/// 항목에 없는 값은 최상위 값을 따른다.
fn read_installer(root: &Yaml, node: &Yaml) -> Installer {
    let field = |name: &str| node[name].as_str().or_else(|| root[name].as_str());
    let kind = lower(field("InstallerType"));
    // 압축 파일은 안에 든 설치 파일의 종류로 비교한다.
    let kind = match kind.as_deref() {
        Some("zip") => lower(field("NestedInstallerType")),
        _ => kind,
    };
    Installer {
        architecture: lower(field("Architecture")).unwrap_or_default(),
        scope: lower(field("Scope")),
        category: kind.as_deref().and_then(|kind| match kind {
            "exe" | "inno" | "nullsoft" | "burn" => Some("exe"),
            "msi" | "wix" => Some("msi"),
            "msix" | "appx" => Some("msix"),
            "portable" => Some("portable"),
            _ => None,
        }),
        behavior: match lower(field("UpgradeBehavior")).as_deref() {
            // 공식 형식에서 생략하면 `install`이다.
            None | Some("install") => UpgradeBehavior::Install,
            Some("uninstallprevious") => UpgradeBehavior::UninstallPrevious,
            Some("deny") => UpgradeBehavior::Deny,
            Some(_) => UpgradeBehavior::Unknown,
        },
    }
}

fn runs_on(architecture: &str, os_arch: &str) -> bool {
    match os_arch {
        "x86_64" => architecture != "arm64" && architecture != "arm",
        "x86" => matches!(architecture, "x86" | "neutral"),
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 사용자용은 막고 시스템용은 먼저 지우는 패키지. 두 항목의 주소와 해시는 같다.
    const BY_SCOPE: &str = "\
InstallerType: nullsoft
Installers:
- Architecture: x64
  InstallerUrl: https://example.test/setup.exe
  Scope: user
  UpgradeBehavior: deny
- Architecture: x64
  ElevationRequirement: elevationRequired
  InstallerUrl: https://example.test/setup.exe
  Scope: machine
  UpgradeBehavior: uninstallPrevious
ReleaseNotes: 'Line one


  UpgradeBehavior: install'
";

    fn installed(scope: Option<&str>, category: &str, arch: Option<&str>) -> WingetInfo {
        WingetInfo {
            package_id: "Acme.Sample".into(),
            installed_scope: scope.map(Into::into),
            installer_category: Some(category.into()),
            installed_architecture: arch.map(Into::into),
            ..Default::default()
        }
    }

    #[test]
    fn uses_the_entry_that_matches_the_installed_scope() {
        let read = |info: &WingetInfo| behavior_for(BY_SCOPE, info, "x86_64");
        assert_eq!(read(&installed(Some("Machine"), "exe", None)), UpgradeBehavior::UninstallPrevious);
        assert_eq!(read(&installed(Some("User"), "exe", Some("X64"))), UpgradeBehavior::Deny);
        // 범위를 모르거나 새 버전의 설치 파일 종류가 바뀌었으면 하나로 정하지 않고, 후보에 있는 위험은 알린다.
        assert_eq!(read(&installed(None, "exe", None)), UpgradeBehavior::MayUninstallPrevious);
        assert_eq!(read(&installed(Some("Machine"), "msi", None)), UpgradeBehavior::MayUninstallPrevious);
        // 사용자용과 시스템용의 종류가 모두 다르고 둘 다 막혀 있으면 막힌 것으로 본다.
        let all_denied = BY_SCOPE.replace("uninstallPrevious", "deny");
        let msi = installed(Some("Machine"), "msi", None);
        assert_eq!(behavior_for(&all_denied, &msi, "x86_64"), UpgradeBehavior::Deny);
        let harmless = BY_SCOPE.replace("uninstallPrevious", "install");
        assert_eq!(behavior_for(&harmless, &msi, "x86_64"), UpgradeBehavior::Unknown);
    }

    #[test]
    fn root_value_applies_unless_the_entry_overrides_it() {
        let yaml = "\
InstallerType: inno
Scope: machine
UpgradeBehavior: deny
Installers:
  - Architecture: x86
  - Architecture: x64
    UpgradeBehavior: install
  - Architecture: arm64
    UpgradeBehavior: uninstallPrevious
";
        let read = |arch| behavior_for(yaml, &installed(Some("Machine"), "exe", arch), "x86_64");
        assert_eq!(read(Some("X86")), UpgradeBehavior::Deny);
        assert_eq!(read(Some("X64")), UpgradeBehavior::Install);
        assert_eq!(read(None), UpgradeBehavior::Unknown);
    }

    #[test]
    fn missing_value_means_install_but_unreadable_data_does_not() {
        let plain = "InstallerType: portable\nInstallers:\n- Architecture: x64\n- Architecture: x86\n";
        let zipped = "InstallerType: zip\nNestedInstallerType: portable\nInstallers:\n- Architecture: x64\n";
        let info = installed(Some("User"), "portable", None);
        assert_eq!(behavior_for(plain, &info, "x86_64"), UpgradeBehavior::Install);
        assert_eq!(behavior_for(zipped, &info, "x86_64"), UpgradeBehavior::Install);
        for broken in ["", "Installers: text", "a: [", "UpgradeBehavior: deny", "Installers:\n- Architecture: arm64\n"] {
            assert_eq!(behavior_for(broken, &info, "x86_64"), UpgradeBehavior::Unknown, "{broken}");
        }
        let newer = "UpgradeBehavior: somethingNew\nInstallers:\n- Architecture: x64\n";
        assert_eq!(behavior_for(newer, &info, "x86_64"), UpgradeBehavior::Unknown);
    }

    #[tokio::test]
    async fn reads_the_latest_saved_copy_and_never_leaves_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let saved = dir.path().join("manifests/a/Acme/Sample/1.2.0");
        fs::create_dir_all(&saved).unwrap();
        fs::write(saved.join("16cd"), BY_SCOPE).unwrap();
        let info = installed(Some("Machine"), "exe", None);
        let read = |version: &'static str| read_upgrade_behavior(&info, version, None, Some(dir.path()));
        assert_eq!(read("1.2.0").await, UpgradeBehavior::UninstallPrevious);
        assert_eq!(read("1.3.0").await, UpgradeBehavior::Unknown);
        for bad in ["", "../1.2.0", "1.2.0/x", "1.2.0?x", "Un known"] {
            assert_eq!(manifest_dir("Acme.Sample", bad), None, "{bad}");
        }
        assert_eq!(manifest_dir("Acme/../x", "1.0"), None);
        assert_eq!(manifest_dir("7zip.7zip", "26.02").as_deref(), Some("manifests/7/7zip/7zip/26.02"));
    }
}
