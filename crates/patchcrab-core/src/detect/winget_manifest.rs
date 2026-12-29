//! @file winget_manifest.rs
//! @brief winget 패키지 정보(YAML)에서 설치본에 맞는 항목의 업데이트 방식 · 권한 · 설치 범위 판정
//!
//! `winget show`는 이 값들을 출력하지 않는다. winget이 저장해 둔 사본을 먼저 읽고, 없으면 공식 저장소(microsoft/winget-pkgs)의 같은 파일을 읽는다.

use crate::detect::winget_link::is_valid_package_id;
use crate::github::GitHubClient;
use crate::detect::scope;
use crate::model::{
    AppEntry, ElevationRequirement, InstallScope, InstallerFacts, InstallerFormat, ScopeSupport, UpgradeBehavior, WingetInfo,
};
use crate::detect::winget;
use chrono::NaiveDate;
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
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WingetCheck {
    pub behavior: Option<UpgradeBehavior>,
    pub installer: Option<InstallerFacts>,
    pub installer_locales: Vec<String>,
    pub found_by_id: Option<bool>,
    pub installer_repo: Option<String>,
}

/// 비어 있는 곳은 조회하지 않는다. 시험에서는 가짜 winget과 폴더로 바꿔 끼운다.
pub struct WingetCheckSource<'a> {
    pub client: Option<&'a GitHubClient>,
    pub cache_dir: Option<&'a Path>,
    pub winget_exe: Option<String>,
}

/// 확인할 항목. winget의 정보에 범위가 없으면 제거 목록에서 읽은 범위를 쓴다. winget도 제거 목록의 위치를 범위로 쓴다.
pub fn target(app: &AppEntry) -> Option<(String, WingetInfo)> {
    let mut info = app.listed_winget().cloned()?;
    if info.installed_scope.is_none() {
        info.installed_scope = app.registry_arp_id.as_deref().and_then(scope::of_entry).map(|s| format!("{s:?}"));
    }
    Some((app.id.clone(), info))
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
            let known = info.upgrade_behavior.filter(|_| info.installer.is_some_and(|f| f.format.is_some()) && info.installer_repo.is_some());
            let (behavior, installer, installer_locales, installer_repo) = match (known, info.available_version.as_deref()) {
                (Some(known), _) => (known, info.installer, info.installer_locales.clone(), info.installer_repo.clone()),
                (None, Some(version)) => {
                    match read_manifest(&info, version, client.as_ref(), cache_dir.as_deref()).await {
                        // 이번에 읽지 못해도 같은 버전에서 이미 확인한 방식은 버리지 않는다.
                        (_, None, ..) => (info.upgrade_behavior.unwrap_or(UpgradeBehavior::Unknown), info.installer, info.installer_locales.clone(), info.installer_repo.clone()),
                        read => read,
                    }
                }
                (None, None) => (UpgradeBehavior::Unknown, None, Vec::new(), info.installer_repo.clone()),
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
            (app_id, WingetCheck { behavior: Some(behavior), installer, installer_locales, found_by_id, installer_repo })
        });
    }
    set.join_all().await.into_iter().collect()
}

/// winget이 `show` · `upgrade` 때 내려받은 패키지 정보를 두는 폴더. 문서에 없는 위치이므로 없을 수 있다.
fn winget_cache_dir() -> PathBuf {
    std::env::temp_dir().join(r"WinGet\cache\V2_M\Microsoft.Winget.Source_8wekyb3d8bbwe")
}

/// 저장된 패키지 정보가 있는지. 없으면 공식 저장소에서 읽으므로 네트워크가 있어야 한다.
pub fn has_local_cache() -> bool {
    winget_cache_dir().is_dir()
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

/// 업데이트할 버전의 패키지 정보를 읽어 설치본에 적용되는 값을 정한다. 읽지 못하면 `Unknown`과 `None`이다.
/// `cache_dir`은 시험에서 바꿔 끼운다. `client`가 없으면 저장된 사본만 본다.
pub async fn read_manifest(
    info: &WingetInfo,
    version: &str,
    client: Option<&GitHubClient>,
    cache_dir: Option<&Path>,
) -> Judged {
    let unread = (UpgradeBehavior::Unknown, None, Vec::new(), None);
    let Some(dir) = manifest_dir(&info.package_id, version) else {
        return unread;
    };
    let cached = cache_dir
        .map_or_else(winget_cache_dir, Path::to_path_buf)
        .join(&dir);
    let text = match newest_file(&cached) {
        Some(text) => text,
        None => {
            let Some(client) = client else {
                return unread;
            };
            let url = format!("{OFFICIAL_SOURCE}/{dir}/{}.installer.yaml", info.package_id);
            let Ok(text) = client.fetch_text_https(&url, MANIFEST_MAX_BYTES).await else {
                return unread;
            };
            text
        }
    };
    judge(&text, info, std::env::consts::ARCH)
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

/// 업데이트 방식, 설치 권한과 범위, 쓸 수 있는 설치 파일의 언어, 설치 파일을 받는 GitHub 저장소
type Judged = (UpgradeBehavior, Option<InstallerFacts>, Vec<String>, Option<String>);

struct Installer {
    architecture: String,
    scope: Option<String>,
    category: Option<&'static str>,
    format: InstallerFormat,
    behavior: UpgradeBehavior,
    elevation: Option<ElevationRequirement>,
    packaged_service: bool,
    locale: String,
    released: Option<NaiveDate>,
    repo: String,
}

impl Installer {
    /// winget은 MSIX와 무설치의 패키지 정보에 적힌 범위를 쓰지 않고 두 범위에 모두 설치한다.
    fn fits_any_scope(&self) -> bool {
        matches!(self.category, Some("msix" | "portable"))
    }
}

/// 항목마다 값이 다를 수 있다. 설치된 범위 · 종류 · 구조로 좁히고도 값이 갈리면 정하지 않는다.
fn judge(manifest: &str, info: &WingetInfo, os_arch: &str) -> Judged {
    let Ok(docs) = YamlLoader::load_from_str(manifest) else {
        return (UpgradeBehavior::Unknown, None, Vec::new(), None);
    };
    let Some(nodes) = docs.first().and_then(|root| root["Installers"].as_vec()) else {
        return (UpgradeBehavior::Unknown, None, Vec::new(), None);
    };
    let root = &docs[0];
    let candidates: Vec<Installer> = nodes
        .iter()
        .map(|node| read_installer(root, node))
        .filter(|i| runs_on(&i.architecture, os_arch))
        .collect();
    let mut installers: Vec<&Installer> = candidates.iter().collect();
    if let Some(scope) = lower(info.installed_scope.as_deref()) {
        installers.retain(|i| i.fits_any_scope() || i.scope.as_ref().is_none_or(|s| *s == scope));
    }
    if let Some(category) = lower(info.installer_category.as_deref()) {
        installers.retain(|i| i.category.is_none_or(|c| c == category));
    }
    if let Some(arch) = lower(info.installed_architecture.as_deref())
        && installers.iter().any(|i| i.architecture == arch)
    {
        installers.retain(|i| i.architecture == arch);
    }
    let behavior = match installers.split_first() {
        Some((first, rest)) if rest.iter().all(|i| i.behavior == first.behavior) => first.behavior,
        // 하나로 정하지 못해도 후보에 있는 위험은 알린다. 새 버전의 설치 파일 종류가 바뀌면 맞는 항목이 하나도 없을 수 있다.
        Some(_) => risk_among(installers.iter().copied()),
        None => risk_among(candidates.iter()),
    };
    // 설치 파일의 종류나 범위가 바뀌어 맞는 항목이 없으면 이 PC에서 쓸 수 있는 항목 전체로 정한다.
    let usable = if installers.is_empty() { candidates.iter().collect() } else { installers.clone() };
    let facts = (!candidates.is_empty()).then(|| InstallerFacts {
        // 어느 것을 고를지 모르면 하나라도 관리자 권한이 있어야 하는 쪽으로 본다.
        elevation: usable
            .iter()
            .find_map(|i| i.elevation.filter(|e| *e == ElevationRequirement::ElevationRequired))
            .or_else(|| common(&usable, |i| i.elevation)),
        format: Some(common(&usable, |i| Some(i.format)).unwrap_or_else(|| {
            if usable.iter().all(|i| i.format.asks_for_rights()) { InstallerFormat::AskingMix } else { InstallerFormat::Mixed }
        })),
        listed_scope: common(&usable, |i| match i.scope.as_deref()? {
            "machine" => Some(InstallScope::Machine),
            "user" => Some(InstallScope::User),
            _ => None,
        }),
        scope_support: scope_support(&candidates, &installers, info),
        packaged_service: usable.iter().any(|i| i.packaged_service),
        released: common(&usable, |i| i.released),
    });
    let mut locales: Vec<String> = usable.iter().map(|i| i.locale.clone()).collect();
    locales.sort();
    locales.dedup();
    let repo = (!candidates.is_empty()).then(|| common(&usable, |i| Some(i.repo.clone())).unwrap_or_default());
    (behavior, facts, locales, repo)
}

/// 맞는 설치 파일의 값이 모두 같을 때만 그 값을 돌려준다.
fn common<T: PartialEq>(installers: &[&Installer], value: impl Fn(&Installer) -> Option<T>) -> Option<T> {
    let first = value(installers.first()?)?;
    installers.iter().all(|i| value(i).as_ref() == Some(&first)).then_some(first)
}

/// winget은 설치된 범위를 알면 다른 범위가 적힌 설치 파일을 스스로 뺀다(winget-cli v1.30 `InstalledScopeFilter`).
/// `--scope`를 넘기면 범위가 적히지 않은 설치 파일도 빠지므로, 지금 범위가 있는지는 이 설치본에 맞는 파일(`fitting`)로만 정한다.
fn scope_support(candidates: &[Installer], fitting: &[&Installer], info: &WingetInfo) -> ScopeSupport {
    let Some(installed) = lower(info.installed_scope.as_deref()) else {
        return ScopeSupport::Unlisted;
    };
    let category = lower(info.installer_category.as_deref());
    let own = |i: &Installer| i.scope.as_ref() == Some(&installed);
    // 설치된 것도 무설치나 MSIX이면 winget이 `--scope`를 그대로 따른다. 종류를 모르면 그런지 알 수 없다.
    if fitting.iter().any(|i| if i.fits_any_scope() { category.is_some() } else { own(i) }) {
        return ScopeSupport::Listed;
    }
    let same_kind = |i: &Installer| category.as_deref().is_none_or(|known| i.category.is_none_or(|c| c == known));
    let other = |i: &Installer| !i.fits_any_scope() && i.scope.is_some() && !own(i);
    if candidates.iter().all(other) {
        ScopeSupport::OtherOnly
    } else if candidates.iter().any(|i| other(i) && same_kind(i)) {
        ScopeSupport::OtherPossible
    } else {
        ScopeSupport::Unlisted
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
        format: match kind.as_deref() {
            Some("msi" | "wix") => InstallerFormat::WindowsInstaller,
            Some("burn") => InstallerFormat::Burn,
            Some("exe" | "inno" | "nullsoft") => InstallerFormat::Exe,
            Some("msix" | "appx") => InstallerFormat::Msix,
            Some("portable") => InstallerFormat::Portable,
            _ => InstallerFormat::Mixed,
        },
        behavior: match lower(field("UpgradeBehavior")).as_deref() {
            // 공식 형식에서 생략하면 `install`이다.
            None | Some("install") => UpgradeBehavior::Install,
            Some("uninstallprevious") => UpgradeBehavior::UninstallPrevious,
            Some("deny") => UpgradeBehavior::Deny,
            Some(_) => UpgradeBehavior::Unknown,
        },
        elevation: match lower(field("ElevationRequirement")).as_deref() {
            Some("elevationrequired") => Some(ElevationRequirement::ElevationRequired),
            Some("elevationprohibited") => Some(ElevationRequirement::ElevationProhibited),
            Some("elevatesself") => Some(ElevationRequirement::ElevatesSelf),
            _ => None,
        },
        packaged_service: node["RestrictedCapabilities"]
            .as_vec()
            .or_else(|| root["RestrictedCapabilities"].as_vec())
            .is_some_and(|list| list.iter().any(|c| matches!(c.as_str(), Some("packagedServices" | "localSystemServices")))),
        locale: field("InstallerLocale").unwrap_or_default().trim().to_string(),
        released: field("ReleaseDate").and_then(|date| date.trim().parse().ok()),
        repo: field("InstallerUrl").and_then(release_repo).unwrap_or_default(),
    }
}

/// `https://github.com/owner/repo/releases/...`의 `owner/repo`
fn release_repo(url: &str) -> Option<String> {
    let url = url::Url::parse(url.trim()).ok().filter(|url| url.host_str() == Some("github.com"))?;
    let mut path = url.path_segments()?;
    let (owner, repo) = (path.next()?, path.next()?);
    (path.next() == Some("releases")).then(|| format!("{}/{}", owner.to_ascii_lowercase(), repo.to_ascii_lowercase()))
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

    fn behavior_for(manifest: &str, info: &WingetInfo, os_arch: &str) -> UpgradeBehavior {
        judge(manifest, info, os_arch).0
    }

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

    /// 설치 파일을 받는 저장소로 직접 연결한 저장소와 같은 프로그램인지 가린다.
    #[test]
    fn reads_the_repository_that_the_installer_comes_from() {
        let repo = |urls: &[&str]| {
            let nodes = urls.iter().map(|url| format!("- Architecture: x64\n  InstallerUrl: {url}\n")).collect::<String>();
            judge(&format!("InstallerType: inno\nInstallers:\n{nodes}"), &installed(None, "exe", None), "x86_64").3
        };
        let file = "https://github.com/OtherMaker/Demo/releases/download/v2.1.4/setup.exe";
        assert_eq!(repo(&[file, file]).as_deref(), Some("othermaker/demo"));
        // GitHub가 아니거나 둘로 갈리면 빈 문자열이다. 읽지 못한 것과 구분해 다시 읽지 않는다.
        assert_eq!(repo(&["https://example.test/setup.exe"]).as_deref(), Some(""));
        assert_eq!(repo(&[file, "https://github.com/acme/demo/releases/download/v1/setup.exe"]).as_deref(), Some(""));
        assert_eq!(repo(&["https://github.com.example.test/acme/demo/releases/setup.exe"]).as_deref(), Some(""));
        assert_eq!(judge("", &installed(None, "exe", None), "x86_64").3, None);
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
        let read = |version: &'static str| read_manifest(&info, version, None, Some(dir.path()));
        assert_eq!(read("1.2.0").await.0, UpgradeBehavior::UninstallPrevious);
        assert_eq!(read("1.3.0").await, (UpgradeBehavior::Unknown, None, Vec::new(), None));
        for bad in ["", "../1.2.0", "1.2.0/x", "1.2.0?x", "Un known"] {
            assert_eq!(manifest_dir("Acme.Sample", bad), None, "{bad}");
        }
        assert_eq!(manifest_dir("Acme/../x", "1.0"), None);
        assert_eq!(manifest_dir("7zip.7zip", "26.02").as_deref(), Some("manifests/7/7zip/7zip/26.02"));
    }

    #[test]
    fn reads_scope_support_elevation_and_packaged_services() {
        let facts = |yaml: &str, scope, category| judge(yaml, &installed(scope, category, None), "x86_64").1.unwrap();
        let machine = facts(BY_SCOPE, Some("Machine"), "exe");
        assert_eq!(machine.scope_support, ScopeSupport::Listed);
        assert_eq!(machine.elevation, Some(ElevationRequirement::ElevationRequired));
        assert_eq!(facts(BY_SCOPE, Some("User"), "exe").elevation, None);
        // 범위를 몰라 두 항목이 다 될 수 있으면, 하나라도 관리자 권한이 필요한 것을 따른다.
        assert_eq!(facts(BY_SCOPE, None, "exe").elevation, Some(ElevationRequirement::ElevationRequired));

        let machine_only = "Scope: machine\nInstallerType: wix\nInstallers:\n- Architecture: x64\n";
        assert_eq!(facts(machine_only, Some("User"), "msi").scope_support, ScopeSupport::OtherOnly);
        assert_eq!(facts(machine_only, None, "msi").scope_support, ScopeSupport::Unlisted);
        let plain = "InstallerType: nullsoft\nInstallers:\n- Architecture: x64\n";
        assert_eq!(facts(plain, Some("User"), "exe").scope_support, ScopeSupport::Unlisted);

        // 이 설치본에 쓸 수 없는 구조나 종류에만 범위가 적혀 있으면 근거가 되지 않는다.
        let elsewhere = "InstallerType: nullsoft\nInstallers:\n- Architecture: x64\n- Architecture: x86\n  Scope: machine\n- Architecture: x64\n  InstallerType: wix\n  Scope: machine\n";
        let narrowed = judge(elsewhere, &installed(Some("Machine"), "exe", Some("X64")), "x86_64").1.unwrap();
        assert_eq!(narrowed.scope_support, ScopeSupport::Unlisted);
        assert_eq!(facts(machine_only, Some("Machine"), "exe").scope_support, ScopeSupport::Unlisted);
        let service = "InstallerType: msix\nScope: machine\nInstallers:\n- Architecture: x64\n  RestrictedCapabilities:\n  - runFullTrust\n  - packagedServices\n";
        let msix = facts(service, Some("User"), "msix");
        assert_eq!((msix.scope_support, msix.packaged_service), (ScopeSupport::Listed, true));
        assert!(!facts(&service.replace("packagedServices", "allowElevation"), Some("User"), "msix").packaged_service);
        // 설치된 종류와 맞는 항목이 없어 MSIX로 바뀌는 경우
        assert!(facts(service, Some("Machine"), "exe").packaged_service);
        // 서비스가 든 항목이 이 설치본에 쓸 수 없는 구조이면 세지 않는다.
        let elsewhere = "InstallerType: msix\nInstallers:\n- Architecture: x64\n- Architecture: arm64\n  RestrictedCapabilities:\n  - packagedServices\n";
        assert!(!facts(elsewhere, Some("User"), "msix").packaged_service);
        assert_eq!(judge("a: [", &installed(None, "exe", None), "x86_64").1, None);
    }

    /// winget은 무설치와 MSIX에 적힌 범위를 쓰지 않으므로, 설치된 종류를 모르면 `--scope`를 넘길 근거로 세지 않는다.
    #[test]
    fn a_portable_or_msix_installer_supports_the_scope_only_when_the_installed_kind_matches() {
        let support = |yaml: &str, category| judge(yaml, &installed(Some("Machine"), category, None), "x86_64").1.unwrap().scope_support;
        for kind in ["portable", "msix"] {
            let any = format!("InstallerType: {kind}\nInstallers:\n- Architecture: x64\n");
            assert_eq!(support(&any, ""), ScopeSupport::Unlisted, "{kind}");
            assert_eq!(support(&any, kind), ScopeSupport::Listed, "{kind}");
        }
    }

    /// 실제 패키지 정보에서 관리자 권한 판정에 쓰는 값
    #[test]
    fn reads_format_and_scope_from_real_packages() {
        use {ElevationRequirement::*, InstallerFormat::*};
        let read = |yaml: &str, scope, category| {
            let facts = judge(yaml, &installed(scope, category, None), "x86_64").1.unwrap();
            (facts.format.unwrap(), facts.listed_scope, facts.elevation)
        };
        macro_rules! real {
            ($id:literal) => {
                include_str!(concat!("../../tests/fixtures/winget/", $id, ".yaml"))
            };
        }
        let machine = Some(InstallScope::Machine);
        assert_eq!(read(real!("Parsec.ParsecVUD"), Some("Machine"), "exe"), (Exe, machine, None));
        assert_eq!(read(real!("Tailscale.Tailscale"), Some("Machine"), "msi"), (WindowsInstaller, machine, None));
        assert_eq!(read(real!("Tailscale.Tailscale"), Some("Machine"), "exe"), (Burn, machine, None));
        assert_eq!(read(real!("Tailscale.Tailscale"), Some("Machine"), ""), (AskingMix, machine, None));
        assert_eq!(read(real!("REALiX.HWiNFO"), Some("Machine"), "exe"), (Exe, machine, Some(ElevatesSelf)));
        assert_eq!(read(real!("Microsoft.WSL"), None, "msix"), (Msix, None, Some(ElevationRequired)));
        assert_eq!(read(real!("Microsoft.GameInput"), Some("Machine"), "msi"), (WindowsInstaller, machine, Some(ElevatesSelf)));
        assert_eq!(read(real!("yt-dlp.yt-dlp"), Some("User"), "portable").0, Portable);
        // 설치된 것은 MSI인데 새 버전에는 EXE만 있으면 그 EXE로 판정한다.
        assert_eq!(read(real!("Parsec.ParsecVUD"), Some("Machine"), "msi"), (Exe, machine, None));
    }
}
