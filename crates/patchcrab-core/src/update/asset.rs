//! @file asset.rs
//! @brief 릴리스에서 이 PC에 맞는 배포 파일 선택 및 SHA-256 체크섬 파일 탐색·파싱

use crate::detect::registry::is_pure_guid_subkey;
use crate::message::Message;
use crate::model::{AppEntry, InstallScope, InstallerKind, ReleaseAsset, SourceKind};
use crate::version::{self, VersionCompare};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

/// Windows에서도 시험하도록 늘 컴파일한다.
pub mod linux;

static ASSET_VERSION_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:^|[-_\s.])v?(\d+\.\d+(?:\.\d+){0,2})(?:$|[-_\s.])")
        .expect("valid asset version regex")
});

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssetKind {
    InstallerExe,
    InstallerMsi,
    PortableZip,
    PortableExe,
    UnsupportedArchive,
    AppImage,
    PortableTar,
    Deb,
    /// 설치 파일이 든 ZIP. 하나뿐인지는 받은 뒤에 확인한다.
    InstallerZip,
}

/// 지금 설치된 프로그램의 형태. 새로 설치할 때는 받을 파일의 형태로 정한다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowsForm {
    Portable,
    /// 설치 파일로 설치한 프로그램. 알고 있는 설치 형식을 먼저 고른다.
    Installed(InstallerKind),
}

/// 선택에 쓰는 이 PC와 설치본의 정보
#[derive(Debug, Clone, Copy)]
pub struct WindowsHost<'a> {
    pub arch: &'a str,
    pub form: WindowsForm,
}

/// 점수 차이가 이 값 이하이면 사용자가 고르게 한다.
const TIE_MARGIN: i32 = 10;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssetChoice {
    pub name: String,
    pub size: u64,
    pub download_url: String,
    pub digest: Option<String>,
    pub kind: AssetKind,
    pub score: i32,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reason_i18n: Vec<Message>,
}

/// GitHub API `digest` 필드(`sha256:<64hex>`)에서 소문자 64자 SHA-256 해시를 추출한다.
pub fn parse_sha256_digest(raw: Option<&str>) -> Option<String> {
    let trimmed = raw?.trim();
    let hex_part = trimmed
        .strip_prefix("sha256:")
        .or_else(|| trimmed.strip_prefix("SHA256:"))?;
    if hex_part.len() == 64 && hex_part.chars().all(|c| c.is_ascii_hexdigit()) {
        Some(hex_part.to_ascii_lowercase())
    } else {
        None
    }
}

pub fn is_checksum_file_name(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    lower == "sha256sums"
        || lower == "sha2-256sums"
        || lower == "sha256sums.txt"
        || lower == "sha256.txt"
        || lower == "checksums.txt"
        || lower == "checksum.txt"
        || lower == "hashes.txt"
        || lower.ends_with(".sha256")
        || lower.ends_with(".sha256sum")
        || lower.ends_with(".sha256.txt")
}

/// 대상 자산과 같은 릴리스의 SHA-256 체크섬 자산을 찾는다.
pub fn find_checksum_asset<'a>(
    assets: &'a [ReleaseAsset],
    target_name: &str,
) -> Option<&'a ReleaseAsset> {
    let target_lower = target_name.to_ascii_lowercase();
    // 1. `<asset>.sha256` 또는 `<asset>.sha256.txt` 정확 매칭 우선
    for a in assets {
        let lower = a.name.to_ascii_lowercase();
        if lower == format!("{target_lower}.sha256")
            || lower == format!("{target_lower}.sha256sum")
            || lower == format!("{target_lower}.sha256.txt")
        {
            return Some(a);
        }
    }
    // 2. 공용 체크섬 목록 파일
    let preferred = [
        "sha256sums.txt",
        "sha256sums",
        "sha2-256sums",
        "checksums.txt",
        "sha256.txt",
        "checksum.txt",
        "hashes.txt",
    ];
    for p in preferred {
        if let Some(found) = assets.iter().find(|a| a.name.eq_ignore_ascii_case(p)) {
            return Some(found);
        }
    }
    assets.iter().find(|a| {
        let lower = a.name.to_ascii_lowercase();
        !lower.ends_with(".sig")
            && !lower.ends_with(".asc")
            && lower.contains("sha256")
            && !lower.ends_with(".exe")
            && !lower.ends_with(".msi")
            && !lower.ends_with(".zip")
    })
}

/// 체크섬 본문에서 지정 파일의 SHA-256(64자 hex)을 추출한다.
pub fn parse_checksum_for_asset(content: &str, target_name: &str) -> Option<String> {
    let target_lower = target_name.to_ascii_lowercase();
    let mut single_hash: Option<String> = None;
    let mut line_count = 0usize;

    for raw in content.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        line_count += 1;

        // BSD 형식: `SHA256 (filename.zip) = <64hex>`
        if let Some(rest) = line.strip_prefix("SHA256 (").or_else(|| line.strip_prefix("sha256 ("))
            && let Some((fname, hash_part)) = rest.split_once(") =")
        {
            let clean_name = fname
                .trim()
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or(fname)
                .to_ascii_lowercase();
            let h = hash_part.trim().split_whitespace().next().unwrap_or("");
            if clean_name == target_lower && is_sha256_hex(h) {
                return Some(h.to_ascii_lowercase());
            }
            continue;
        }

        // 단일 64hex 라인
        if is_sha256_hex(line) {
            single_hash = Some(line.to_ascii_lowercase());
            continue;
        }

        // GNU 형식: `<64hex>  filename` 또는 `<64hex> *filename`
        let mut parts = line.splitn(2, |c: char| c.is_whitespace());
        let first = parts.next().unwrap_or("");
        let rest = parts.next().unwrap_or("").trim().trim_start_matches('*');
        if is_sha256_hex(first) {
            let file_only = rest
                .trim_start_matches("./")
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or(rest)
                .to_ascii_lowercase();
            if file_only == target_lower {
                return Some(first.to_ascii_lowercase());
            }
        }
    }

    if line_count == 1 {
        return single_hash;
    }
    None
}

fn is_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit())
}

fn is_non_windows_asset(lower: &str) -> bool {
    let bad_exts = [
        ".deb", ".rpm", ".appimage", ".dmg", ".pkg", ".apk", ".tar.gz", ".tar.xz", ".tar.bz2",
        ".tgz", ".whl", ".jar", ".sig", ".asc", ".blockmap", ".pdb", ".txt", ".md", ".json",
        ".sha256", ".sha512", ".sha256sum",
    ];
    if bad_exts.iter().any(|e| lower.ends_with(e)) {
        return true;
    }
    if is_checksum_file_name(lower) {
        return true;
    }
    // `darwin`에도 `win`이 들어 있다.
    let has_win_marker = lower.replace("darwin", "").contains("win")
        || lower.ends_with(".msi")
        || lower.ends_with(".exe");
    let non_win_os = [
        "linux", "darwin", "macos", "osx", "android", "freebsd", "openbsd", "netbsd", "solaris",
        "musl", "ubuntu", "debian", "fedora", "archlinux", "ios",
    ];
    let is_mac = lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|word| matches!(word, "mac" | "mac64" | "macarm64" | "macx64"));
    !has_win_marker && (is_mac || non_win_os.iter().any(|os| lower.contains(os)))
}

/// 배포 파일 이름에 적힌 CPU 구조.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FileArch {
    Arm64,
    Arm32,
    X64,
    X86,
}

/// `arm64`를 `arm-64`처럼 나누어 쓴 것. `charm-64`처럼 앞에 글자가 이어지면 다른 이름이다.
static SPLIT_ARM64_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:^|[^a-z])arm[-_]64").expect("valid arch regex"));

fn file_arch(lower: &str) -> Option<FileArch> {
    let has = |marks: &[&str]| marks.iter().any(|m| lower.contains(m));
    if has(&["arm64", "aarch64"]) || SPLIT_ARM64_RE.is_match(lower) {
        Some(FileArch::Arm64)
    } else if has(&["armv7"]) {
        Some(FileArch::Arm32)
    } else if has(&["x64", "x86_64", "x86-64", "amd64", "win64"]) {
        Some(FileArch::X64)
    } else if has(&["x86", "win32", "ia32", "i686", "i386"]) {
        Some(FileArch::X86)
    } else {
        None
    }
}

fn is_debug_file(lower: &str) -> bool {
    lower.contains("debug") || lower.contains("symbols")
}

fn is_arm64_host(host_arch: &str) -> bool {
    host_arch.eq_ignore_ascii_case("aarch64") || host_arch.eq_ignore_ascii_case("arm64")
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssetVersionCheck {
    pub detected: Option<String>,
    pub mismatch: bool,
    pub not_newer: bool,
    pub warning: Option<Message>,
}

/// 자산 파일 이름에서 버전 문자열을 추출한다.
pub fn extract_version_from_asset_name(asset_name: &str) -> Option<String> {
    let trimmed = asset_name.trim();
    let lower = trimmed.to_ascii_lowercase();
    let stem = [".exe", ".msi", ".zip", ".7z", ".rar", ".appimage", ".deb", ".tar.gz", ".tgz", ".tar.xz", ".txz"]
        .iter()
        .find_map(|ext| lower.ends_with(ext).then(|| &trimmed[..trimmed.len() - ext.len()]))
        .unwrap_or(trimmed);
    ASSET_VERSION_RE.captures(stem).map(|c| c[1].to_string())
}

/// 이 프로그램이 받을 수 있는 배포 파일의 이름이 모두 같은 버전을 가리키면 그 버전을 돌려준다.
pub fn usable_file_version(app: &AppEntry, assets: &[ReleaseAsset]) -> Option<String> {
    let (_, choices, _) = select_for_host(app, assets);
    let mut versions = choices.iter().filter_map(|c| extract_version_from_asset_name(&c.name));
    let first = versions.next()?;
    versions.all(|v| v == first).then_some(first)
}

/// 자산 파일 이름의 버전을 설치된 버전 및 릴리스 대상 버전과 비교한다.
pub fn check_asset_version(
    asset_name: &str,
    installed_version: Option<&str>,
    target_version: Option<&str>,
) -> AssetVersionCheck {
    let Some(detected) = extract_version_from_asset_name(asset_name) else {
        return AssetVersionCheck {
            detected: None,
            mismatch: false,
            not_newer: false,
            warning: None,
        };
    };

    if let Some(inst) = installed_version.map(str::trim).filter(|s| !s.is_empty())
        && matches!(
            version::compare_versions(&detected, inst),
            VersionCompare::Equal | VersionCompare::Older
        )
    {
        return AssetVersionCheck {
            warning: Some(msg!(AssetNotNewer, asset_version = &detected, installed_version = inst)),
            detected: Some(detected),
            mismatch: true,
            not_newer: true,
        };
    }

    if let Some(target) = target_version.map(str::trim).filter(|s| !s.is_empty())
        && matches!(
            version::compare_versions(&detected, target),
            VersionCompare::Older | VersionCompare::Newer
        )
    {
        let target_disp = version::display_version(target);
        return AssetVersionCheck {
            warning: Some(msg!(AssetVersionMismatch, asset_version = &detected, release_version = target_disp)),
            detected: Some(detected),
            mismatch: true,
            not_newer: false,
        };
    }

    AssetVersionCheck {
        detected: Some(detected),
        mismatch: false,
        not_newer: false,
        warning: None,
    }
}

/// 현재 프로그램의 설치 형식(MSI/EXE/무설치)을 판별한다(기존 인벤토리 하위 호환 포함).
pub fn infer_installer_kind(app: &AppEntry) -> InstallerKind {
    if app.installer_kind != InstallerKind::Unknown {
        return app.installer_kind;
    }
    if app.sources == [SourceKind::Portable] {
        return InstallerKind::Portable;
    }
    if let Some(arp) = app.registry_arp_id.as_deref()
        && let Some(subkey) = arp.rsplit('\\').next()
    {
        if is_pure_guid_subkey(subkey) {
            return InstallerKind::Msi;
        }
        return InstallerKind::Exe;
    }
    InstallerKind::Unknown
}

/// 현재 설치 형식과 다른 설치 파일 형식이 선택되었을 때 중복 설치 경고를 반환한다.
pub fn installer_format_mismatch_warning(app: &AppEntry, selected: &AssetChoice) -> Option<Message> {
    match (infer_installer_kind(app), selected.kind) {
        (InstallerKind::Msi, AssetKind::InstallerExe | AssetKind::PortableExe) => Some(
            msg!(InstallerExeOverMsi),
        ),
        (InstallerKind::Exe, AssetKind::InstallerMsi) => Some(
            msg!(InstallerMsiOverExe),
        ),
        _ => None,
    }
}

static ASSET_SCOPE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:^|[-_.\s])(?:(user|per[-_]?user)|(machine|per[-_]?machine|system|all[-_]?users))(?:[-_]?(?:setup|installer|install))?(?:$|[-_.\s\d])|(usersetup)|(systemsetup)")
        .expect("valid asset scope regex")
});

/// 파일 이름에 적힌 설치 범위. 적혀 있지 않으면 `None`이며, 이때는 설치 파일이 정한다.
/// 프로그램 이름에 들어 있는 낱말(예: "File System Tool")은 설치 범위로 보지 않는다.
pub fn asset_scope(name: &str, app_name: &str) -> Option<InstallScope> {
    let found = ASSET_SCOPE_RE.captures(name)?;
    let word = found.iter().skip(1).flatten().next()?.as_str().to_ascii_lowercase();
    if app_name.to_ascii_lowercase().contains(&word) {
        return None;
    }
    Some(if found.get(1).or(found.get(3)).is_some() { InstallScope::User } else { InstallScope::Machine })
}

/// 이 PC의 운영체제, CPU, 설치 형태에 맞는 배포 파일을 고른다.
/// 반환: `(추천 파일, 전체 후보 목록, 사용자 선택 필요 여부)`
pub fn select_for_host(app: &AppEntry, assets: &[ReleaseAsset]) -> (Option<AssetChoice>, Vec<AssetChoice>, bool) {
    #[cfg(windows)]
    return select_for_windows(&own_names(app), assets, windows_host(app, std::env::consts::ARCH));
    #[cfg(not(windows))]
    linux::select(&own_names(app), assets, linux_host(app))
}

/// 새로 설치하는 방법
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallForm {
    /// 설치 파일을 실행한다.
    Installer,
    /// 압축을 풀거나 실행 파일을 두고 쓴다. AppImage도 여기에 넣는다.
    Portable,
    /// apt로 설치하는 `.deb`
    Deb,
}

impl InstallForm {
    /// CLI의 `--as`에 쓰는 이름
    pub fn option(self) -> &'static str {
        match self {
            Self::Installer => "installer",
            Self::Portable => "portable",
            Self::Deb => "deb",
        }
    }
}

/// 아직 설치하지 않은 프로그램에서 고른 배포 파일
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewChoice {
    pub form: InstallForm,
    pub picked: AssetChoice,
    /// 고른 것과 같은 방법으로 설치하는 파일
    pub candidates: Vec<AssetChoice>,
    pub needs_selection: bool,
}

/// 배포 파일을 받아 쓸 운영체제와 CPU
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target<'a> {
    /// `arch`는 `std::env::consts::ARCH`와 같은 이름이다.
    Windows { arch: &'a str },
    /// `musl_only`는 C 라이브러리가 musl뿐인 배포판(Alpine 등), `has_apt`는 `.deb`를 설치할 수 있는 배포판이다.
    Linux { arch: &'a str, musl_only: bool, has_apt: bool },
}

impl Target<'static> {
    /// 이 PC
    pub fn host() -> Self {
        let arch = std::env::consts::ARCH;
        if cfg!(windows) {
            Self::Windows { arch }
        } else {
            Self::Linux { arch, musl_only: crate::detect::program::is_musl_only(), has_apt: std::path::Path::new("/usr/bin/apt-get").is_file() }
        }
    }
}

/// 이 PC에 새로 설치할 파일을 고른다.
pub fn select_new_for_host(name: &str, assets: &[ReleaseAsset], wanted: Option<InstallForm>) -> Option<NewChoice> {
    select_new(name, assets, Target::host(), wanted)
}

/// `target`에 새로 설치할 파일을 고른다. `wanted`가 없으면 설치 파일, 무설치 파일 순으로 찾는다.
/// 설치된 프로그램이 없어 형태를 맞출 수 없으므로 배포 파일의 형태로 정한다.
pub fn select_new(name: &str, assets: &[ReleaseAsset], target: Target<'_>, wanted: Option<InstallForm>) -> Option<NewChoice> {
    match target {
        Target::Windows { arch } => select_new_for_windows(name, assets, arch, wanted),
        Target::Linux { arch, musl_only, has_apt } => {
            let host = linux::LinuxHost { arch, form: linux::InstalledForm::Folder, musl_only, is_static: false };
            linux::select_new(name, assets, host, has_apt, wanted)
        }
    }
}

fn select_new_for_windows(name: &str, assets: &[ReleaseAsset], arch: &str, wanted: Option<InstallForm>) -> Option<NewChoice> {
    let names = [name.to_string()];
    let of_kind = |kinds: &[AssetKind]| -> Vec<ReleaseAsset> {
        let kind = |a: &ReleaseAsset| classify_asset(&a.name.to_ascii_lowercase());
        assets.iter().filter(|a| kind(a).is_some_and(|k| kinds.contains(&k))).cloned().collect()
    };
    let choose = |form, assets: &[ReleaseAsset], windows_form| {
        let (picked, candidates, needs_selection) = select_for_windows(&names, assets, WindowsHost { arch, form: windows_form });
        Some(NewChoice { form, picked: picked?, candidates, needs_selection })
    };
    let installed = WindowsForm::Installed(InstallerKind::Unknown);
    let installer = || {
        // 같은 프로그램을 .exe와 .msi로 함께 올린 릴리스가 많다. 관리자 권한 없이 설치할 수 있는 경우가 많은 .exe를 먼저 고른다.
        let found = choose(InstallForm::Installer, &of_kind(&[AssetKind::InstallerExe]), installed)
            .or_else(|| choose(InstallForm::Installer, &of_kind(&[AssetKind::InstallerMsi]), installed))
            .or_else(|| choose(InstallForm::Installer, &of_kind(&[AssetKind::PortableZip]), installed))?;
        Some(prefer_user_scope(name, found))
    };
    let portable = || choose(InstallForm::Portable, assets, WindowsForm::Portable);
    match wanted {
        Some(InstallForm::Installer) => installer(),
        Some(InstallForm::Portable) => portable(),
        Some(InstallForm::Deb) => None,
        None => installer().or_else(portable),
    }
    .map(|found| prefer_usual_build(name, found))
}

/// 이름이 CPU나 컴파일러 표시만 다른 짝이면 64비트와 MSVC로 만든 것을 고른다. Rust 프로그램이 이렇게 여러 벌을 올린다.
/// 이름이 같은 `.zip`과 `.exe`가 함께 있으면 `.zip`을 고른다. 이런 `.exe`는 설치 파일일 때가 많은데 이름만으로는 알 수 없다.
/// `Sample-CLI-…`처럼 `CLI`만 덧붙인 짝에서는 저장소 이름의 프로그램을 고른다.
fn prefer_usual_build(name: &str, found: NewChoice) -> NewChoice {
    const PAIRS: [(&str, &str); 3] = [("-gnu", "-msvc"), ("i686", "x86_64"), ("win32", "win64")];
    let near: Vec<&AssetChoice> = found.candidates.iter().filter(|c| found.picked.score - c.score <= TIE_MARGIN).collect();
    let names: Vec<String> = near.iter().map(|c| c.name.to_ascii_lowercase()).collect();
    let stem = |file: &str| file.strip_suffix(".exe").or(file.strip_suffix(".zip")).unwrap_or(file).to_string();
    let has_cli_name = name.to_ascii_lowercase().contains("cli");
    let has_better = |file: &String| {
        PAIRS.iter().any(|(less, more)| file.contains(less) && names.contains(&file.replace(less, more)))
            || file.strip_suffix(".exe").is_some_and(|stem| !stem.contains("portable") && names.contains(&format!("{stem}.zip")))
            || (!has_cli_name && file.contains("-cli-") && names.iter().any(|other| stem(other) == stem(&file.replacen("-cli-", "-", 1))))
    };
    let left: Vec<&AssetChoice> = near.iter().zip(&names).filter(|(_, name)| !has_better(name)).map(|(c, _)| *c).collect();
    match left.as_slice() {
        [one] if found.needs_selection => NewChoice { picked: (*one).clone(), needs_selection: false, ..found },
        _ => found,
    }
}

/// `UserSetup`과 `SystemSetup`처럼 설치 범위만 다른 파일이면 관리자 권한이 필요 없는 현재 사용자용을 고른다.
fn prefer_user_scope(name: &str, found: NewChoice) -> NewChoice {
    let near: Vec<&AssetChoice> = found.candidates.iter().filter(|c| found.picked.score - c.score <= TIE_MARGIN).collect();
    let of = |scope| near.iter().filter(|c| asset_scope(&c.name, name) == Some(scope)).count();
    let user = near.iter().find(|c| asset_scope(&c.name, name) == Some(InstallScope::User));
    match user {
        Some(user) if found.needs_selection && of(InstallScope::User) == 1 && of(InstallScope::Machine) + 1 == near.len() => {
            NewChoice { picked: (*user).clone(), needs_selection: false, ..found }
        }
        _ => found,
    }
}

/// 배포 파일의 형식. 이 운영체제의 파일이 아니면 `None`이다.
pub fn kind_for_host(name: &str) -> Option<AssetKind> {
    let lower = name.to_ascii_lowercase();
    if cfg!(windows) {
        (!is_non_windows_asset(&lower)).then(|| classify_asset(&lower)).flatten()
    } else {
        linux::kind(&lower)
    }
}

/// 받을 수 있는 파일은 없지만 이 PC용으로 나온 다른 형식의 파일이 있는지 확인한다.
pub fn has_only_other_formats(assets: &[ReleaseAsset], is_portable_install: bool) -> bool {
    if cfg!(windows) {
        has_only_non_executable_windows_archives(assets, is_portable_install, std::env::consts::ARCH)
    } else {
        linux::has_only_unsupported(assets, std::env::consts::ARCH)
    }
}

fn windows_host<'a>(app: &AppEntry, arch: &'a str) -> WindowsHost<'a> {
    let form = if app.sources == [SourceKind::Portable] {
        WindowsForm::Portable
    } else {
        WindowsForm::Installed(infer_installer_kind(app))
    };
    WindowsHost { arch, form }
}

#[cfg(not(windows))]
fn linux_host(app: &AppEntry) -> linux::LinuxHost<'static> {
    use crate::detect::program::{self, Binary};
    use linux::InstalledForm;
    let exe = app.executable_path.as_deref().map(std::path::Path::new);
    let form = if app.system_package.is_some() {
        InstalledForm::Deb
    } else if exe.and_then(program::read_binary) == Some(Binary::AppImage) {
        InstalledForm::AppImage
    } else if app.install_location.is_some() {
        InstalledForm::Folder
    } else {
        InstalledForm::SingleFile
    };
    linux::LinuxHost {
        arch: std::env::consts::ARCH,
        form,
        musl_only: program::is_musl_only(),
        is_static: exe.is_some_and(program::is_static),
    }
}

/// 기호와 빈칸을 뺀 이름
fn plain(text: &str) -> Vec<char> {
    text.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// 배포 파일 이름에 프로그램이나 실행 파일의 이름이 낱말로 들어 있는지 확인한다.
/// 한 릴리스에 함께 올린 다른 도구를 고르지 않게 한다. `rg`는 `target`에, `go`는 `cargo`에 들어 있어도 같은 이름이 아니다.
/// `Subtitle Edit`과 `SubtitleEdit`처럼 띄어 쓴 것과 붙여 쓴 것은 같은 이름으로 본다.
fn names_the_program(names: &[String], file: &str) -> bool {
    // 기호를 뺀 이름과, 그 이름에서 낱말이 시작하는 자리
    let (mut letters, mut starts) = (Vec::new(), Vec::new());
    let mut before = None;
    for c in file.chars() {
        if c.is_alphanumeric() {
            let joined = before.is_some_and(|b: char| b.is_alphanumeric() && b.is_numeric() == c.is_numeric() && !(b.is_lowercase() && c.is_uppercase()));
            if !joined {
                starts.push(letters.len());
            }
            letters.extend(c.to_lowercase());
        }
        before = Some(c);
    }
    starts.push(letters.len());
    // `samplex64.exe`나 `samplesetup.exe`처럼 뒤에 표시를 붙여 쓰거나 `samplev2.zip`처럼 버전을 붙여 쓰는 이름도 많다.
    let ends = |at: usize| {
        let rest: String = letters[at..].iter().take(9).collect();
        starts.contains(&at)
            || ["x64", "x86", "arm64", "amd64", "linux", "setup", "portable", "installer"].iter().any(|mark| rest.starts_with(mark))
            // `win`은 `window`의 앞부분이기도 하므로 낱말이 끝날 때만 표시로 본다.
            || (rest.starts_with("win") && starts.contains(&(at + 3)))
            || rest.strip_prefix('v').is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
    };
    names.iter().map(|name| plain(name)).filter(|name| name.len() >= 2).any(|name| {
        starts.iter().any(|&at| letters[at..].starts_with(&name) && ends(at + name.len()))
    })
}

/// 버전과 플랫폼 표시를 뺀 프로그램 이름과 실행 파일 이름
fn own_names(app: &AppEntry) -> Vec<String> {
    use crate::detect::{pe_version, program};
    let exe = app.executable_path.as_deref().map(|p| program::stem(std::path::Path::new(p)));
    std::iter::once(app.name.clone())
        .chain(exe.filter(|name| !pe_version::is_helper_exe(std::path::Path::new(&format!("{name}.exe")))))
        .map(|name| program::without_platform(&pe_version::strip_version_from_name(&name)))
        .collect()
}

/// 점수가 높은 순서로 놓고, 가까운 점수의 다른 파일이 있으면 사용자가 고르게 한다.
fn finish_choices(names: &[String], mut choices: Vec<AssetChoice>) -> (Option<AssetChoice>, Vec<AssetChoice>, bool) {
    let exact = |choice: &AssetChoice| {
        let file = plain(&choice.name);
        names.iter().map(|name| plain(name)).any(|name| !name.is_empty() && file.starts_with(&name))
    };
    choices.sort_by(|a, b| {
        b.score.cmp(&a.score).then_with(|| exact(b).cmp(&exact(a))).then_with(|| a.name.cmp(&b.name))
    });
    let needs_selection = choices.len() >= 2 && choices[0].score - choices[1].score <= TIE_MARGIN;
    (choices.first().cloned(), choices, needs_selection)
}

/// 설치형 프로그램에 실행 가능한 파일은 없고 Windows 압축 파일(.zip/.7z/.rar)만 있는지 확인한다.
pub fn has_only_non_executable_windows_archives(
    assets: &[ReleaseAsset],
    is_portable_install: bool,
    host_arch: &str,
) -> bool {
    if is_portable_install {
        return false;
    }
    assets.iter().any(|a| {
        let lower = a.name.to_ascii_lowercase();
        if is_non_windows_asset(&lower) {
            return false;
        }
        match file_arch(&lower) {
            Some(FileArch::Arm32) => return false,
            Some(FileArch::Arm64) if !is_arm64_host(host_arch) => return false,
            _ => {}
        }
        matches!(
            classify_asset(&lower),
            Some(AssetKind::PortableZip | AssetKind::UnsupportedArchive)
        )
    })
}

fn classify_asset(lower: &str) -> Option<AssetKind> {
    let is_installer_word = lower.contains("setup")
        || lower.contains("installer")
        || lower.contains("install");

    if lower.ends_with(".msi") {
        Some(AssetKind::InstallerMsi)
    } else if lower.ends_with(".exe") {
        if is_installer_word {
            Some(AssetKind::InstallerExe)
        } else {
            Some(AssetKind::PortableExe)
        }
    } else if lower.ends_with(".zip") {
        // .zip은 직접 실행할 수 없으므로 이름이 installer여도 압축 파일로 분류한다.
        Some(AssetKind::PortableZip)
    } else if lower.ends_with(".7z") || lower.ends_with(".rar") {
        Some(AssetKind::UnsupportedArchive)
    } else {
        None
    }
}

/// 설치하지 않고 쓰는 프로그램(`noinstall` · `no-install`)과 제거 도구. `piano-installer`처럼 앞에 글자가 이어지면 해당하지 않는다.
static NOT_INSTALLER_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"uninstall|noinstall|(?:^|[^a-z])no[-_. ]install").expect("valid installer word regex")
});

/// 이름에 설치 파일이라고 적힌 ZIP. 그 밖의 ZIP은 대부분 무설치 프로그램이라 받지 않는다.
fn installer_zips(assets: &[ReleaseAsset]) -> Vec<Candidate<'_>> {
    let named = |lower: &str| {
        ["setup", "install", "bootstrap"].iter().any(|word| lower.contains(word))
            && !["portable", "source", "src"].iter().any(|word| lower.contains(word))
            && !NOT_INSTALLER_RE.is_match(lower)
            && !is_debug_file(lower)
    };
    assets
        .iter()
        .map(|a| (a, a.name.to_ascii_lowercase()))
        .filter(|(_, lower)| lower.ends_with(".zip") && !is_non_windows_asset(lower) && named(lower))
        .map(|(a, lower)| {
            let arch = file_arch(&lower);
            (a, lower, AssetKind::InstallerZip, arch)
        })
        .collect()
}

type Candidate<'a> = (&'a ReleaseAsset, String, AssetKind, Option<FileArch>);

/// 이 PC에서 실행할 수 있는 구조의 파일만 남긴다.
fn for_this_pc(files: Vec<Candidate<'_>>, arm64_host: bool, is_portable_install: bool) -> Vec<Candidate<'_>> {
    // 디버그용이거나 설치형 프로그램의 무설치 실행 파일은 정식 배포 파일로 보지 않는다.
    let has_proper = |wanted: FileArch| {
        files.iter().any(|(_, lower, kind, arch)| {
            *arch == Some(wanted)
                && !is_debug_file(lower)
                && (is_portable_install || *kind != AssetKind::PortableExe)
        })
    };
    let use_arm64 = arm64_host
        && files.iter().any(|(.., arch)| *arch == Some(FileArch::Arm64))
        && (has_proper(FileArch::Arm64) || !has_proper(FileArch::X64));
    let other_arch = if use_arm64 { FileArch::X64 } else { FileArch::Arm64 };
    files.into_iter().filter(|(.., arch)| *arch != Some(FileArch::Arm32) && *arch != Some(other_arch)).collect()
}

/// OS·아키텍처·설치 방식·설치 형식에 맞는 Windows 자산을 점수화해 고른다.
/// ARM64 PC에서는 정식 ARM64 파일이 없고 정식 x64 파일이 있을 때만 x64 파일을 후보에 넣는다(Windows 11이 에뮬레이션으로 실행).
/// 반환: `(추천 자산, 전체 후보 목록, 사용자 선택 필요 여부)`
pub fn select_for_windows(
    names: &[String],
    assets: &[ReleaseAsset],
    host: WindowsHost<'_>,
) -> (Option<AssetChoice>, Vec<AssetChoice>, bool) {
    let host_arch = host.arch;
    let (is_portable_install, current_kind) = match host.form {
        WindowsForm::Portable => (true, InstallerKind::Portable),
        WindowsForm::Installed(kind) => (false, kind),
    };

    let mut usable = Vec::new();
    for a in assets {
        let lower = a.name.to_ascii_lowercase();
        if is_non_windows_asset(&lower) {
            continue;
        }
        let Some(kind) = classify_asset(&lower) else {
            continue;
        };
        if kind == AssetKind::UnsupportedArchive {
            continue;
        }
        if is_portable_install {
            if !matches!(kind, AssetKind::PortableZip | AssetKind::PortableExe) {
                continue;
            }
        } else if !matches!(
            kind,
            AssetKind::InstallerExe | AssetKind::InstallerMsi | AssetKind::PortableExe
        ) {
            // 설치형 프로그램에는 바로 실행할 수 있는 .exe와 .msi를 먼저 찾는다. 없으면 아래에서 설치 파일이 든 ZIP을 찾는다.
            continue;
        }

        let arch = file_arch(&lower);
        usable.push((a, lower, kind, arch));
    }

    let arm64_host = is_arm64_host(host_arch);
    let mut usable = for_this_pc(usable, arm64_host, is_portable_install);
    if usable.is_empty() && !is_portable_install {
        usable = for_this_pc(installer_zips(assets), arm64_host, is_portable_install);
    }
    let mut choices = Vec::new();
    for (a, lower, kind, arch) in usable {
        let mut score = 100i32;
        let mut reasons = Vec::new();

        if lower.contains("win") {
            score += 15;
            reasons.push(Message::external("Windows"));
        }
        match arch {
            Some(FileArch::Arm64) => {
                score += 40;
                reasons.push(Message::external("ARM64"));
            }
            Some(FileArch::X64) => {
                score += 40;
                reasons.push(if arm64_host { msg!(AssetX64OnArm64) } else { Message::external("x64") });
            }
            Some(FileArch::X86) => {
                score -= 30;
                reasons.push(Message::external("x86"));
            }
            Some(FileArch::Arm32) | None => {}
        }
        if is_debug_file(&lower) {
            score -= 60;
        }
        if names_the_program(names, &a.name) {
            score += 20;
        }

        if is_portable_install {
            match kind {
                AssetKind::PortableZip => {
                    score += if lower.contains("portable") { 45 } else { 30 };
                    reasons.push(msg!(AssetPortableArchive));
                }
                AssetKind::PortableExe => {
                    score += 25;
                    reasons.push(msg!(AssetSingleExe));
                }
                _ => {}
            }
        } else {
            match (current_kind, kind) {
                (InstallerKind::Msi, AssetKind::InstallerMsi) => {
                    score += 55;
                    reasons.push(msg!(AssetMsiSameFormat));
                }
                (InstallerKind::Msi, AssetKind::InstallerExe) => {
                    score += 15;
                    reasons.push(msg!(AssetExeDiffersMsi));
                }
                (InstallerKind::Msi, AssetKind::PortableExe) => {
                    score += 5;
                    reasons.push(msg!(AssetExecutableDiffersMsi));
                }
                (InstallerKind::Exe, AssetKind::InstallerExe) => {
                    score += 55;
                    reasons.push(msg!(AssetInstallerSameFormat));
                }
                (InstallerKind::Exe, AssetKind::InstallerMsi) => {
                    score += 15;
                    reasons.push(msg!(AssetMsiDiffersExe));
                }
                (InstallerKind::Exe, AssetKind::PortableExe) => {
                    score += 25;
                    reasons.push(msg!(AssetExecutable));
                }
                (_, AssetKind::InstallerExe) => {
                    score += 40;
                    reasons.push(msg!(AssetInstaller));
                }
                (_, AssetKind::InstallerZip) => reasons.push(msg!(AssetInstallerZip)),
                (_, AssetKind::InstallerMsi) => {
                    score += 35;
                    reasons.push(msg!(AssetMsiInstaller));
                }
                (_, AssetKind::PortableExe) => {
                    score += 15;
                    reasons.push(msg!(AssetExecutable));
                }
                _ => {}
            }
        }

        if reasons.is_empty() {
            reasons.push(msg!(AssetGenericWindows));
        }
        choices.push(AssetChoice {
            name: a.name.clone(),
            size: a.size,
            download_url: a.download_url.clone(),
            digest: parse_sha256_digest(a.digest.as_deref()),
            kind,
            score,
            reason: reasons
                .iter()
                .map(Message::to_string)
                .collect::<Vec<_>>()
                .join(" · "),
            reason_i18n: reasons,
        });
    }

    finish_choices(names, choices)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn select_assets_for_app(app: &AppEntry, assets: &[ReleaseAsset], arch: &str) -> (Option<AssetChoice>, Vec<AssetChoice>, bool) {
        select_for_windows(&own_names(app), assets, windows_host(app, arch))
    }

    use crate::model::{AppStatus, CheckMeta, ManagementChannel};

    pub(super) fn dummy_app(sources: Vec<SourceKind>) -> AppEntry {
        AppEntry {
            pin: None,
            id: "demo-11111111".into(),
            canonical_key: "reg:demo".into(),
            name: "Demo".into(),
            publisher: None,
            installed_version_raw: Some("1.0.0".into()),
            installed_version_display: Some("1.0.0".into()),
            latest_version_raw: Some("v2.0.0".into()),
            latest_version_display: Some("2.0.0".into()),
            status: AppStatus::Outdated,
            status_reason: String::new(),
            status_reason_i18n: None,
            management: ManagementChannel::Github,
            sources,
            install_location: None,
            executable_path: None,
            display_icon: None,
            registry_arp_id: None,
            installer_kind: InstallerKind::Unknown,
            owner_url_hint: None,
            winget: None,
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
            update_risk: crate::model::UpdateRiskInfo::default(),
            installed_at: None,
            first_seen_at: None,
            signature: None,
            origin: crate::model::OriginSummary::default(),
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

    pub(super) fn asset(name: &str) -> ReleaseAsset {
        ReleaseAsset {
            id: None,
            name: name.into(),
            size: 1024,
            download_url: format!("https://github.com/acme/demo/releases/download/v2.0.0/{name}"),
            digest: Some(format!("sha256:{}", "a".repeat(64))),
            content_type: None,
        }
    }

    /// 이 PC와 관계없이 정한 운영체제와 CPU의 파일을 고른다.
    #[test]
    fn picks_a_file_for_the_given_platform_not_for_this_pc() {
        let files = ["tool-1.0-x86_64-pc-windows-msvc.zip", "tool-1.0-aarch64-pc-windows-msvc.zip", "tool-1.0-x86_64-unknown-linux-gnu.tar.gz", "tool_1.0_arm64.deb"];
        let assets: Vec<_> = files.iter().map(|f| asset(f)).collect();
        let pick = |target| select_new("tool", &assets, target, None).map(|c| (c.picked.name, c.form));
        let linux = |arch, has_apt| Target::Linux { arch, musl_only: false, has_apt };
        assert_eq!(pick(Target::Windows { arch: "x86_64" }), Some((files[0].into(), InstallForm::Portable)));
        assert_eq!(pick(Target::Windows { arch: "aarch64" }), Some((files[1].into(), InstallForm::Portable)));
        assert_eq!(pick(linux("x86_64", true)), Some((files[2].into(), InstallForm::Portable)));
        assert_eq!(pick(linux("aarch64", true)), Some((files[3].into(), InstallForm::Deb)));
        assert_eq!(pick(linux("aarch64", false)), None);
    }

    #[test]
    fn a_new_install_takes_the_installer_first_and_asks_only_when_unclear() {
        let pick = |name: &str, files: &[&str], wanted| {
            let assets: Vec<_> = files.iter().map(|f| asset(f)).collect();
            select_new_for_windows(name, &assets, "x86_64", wanted).map(|c| (c.picked.name, c.form, c.needs_selection))
        };
        use InstallForm::{Installer, Portable};
        let both = ["Sample-1.2-win-x64.zip", "Sample-1.2-setup-x64.exe", "Sample-1.2-x64.msi", "Sample-1.2-linux.AppImage", "SHA256SUMS.txt"];
        let some = |name: &str, form, needs| Some((name.to_string(), form, needs));
        assert_eq!(pick("Sample", &both, None), some("Sample-1.2-setup-x64.exe", Installer, false));
        assert_eq!(pick("Sample", &both, Some(Portable)), some("Sample-1.2-win-x64.zip", Portable, false));
        assert_eq!(pick("jq", &["jq-win64.exe", "jq-linux-amd64"], None), some("jq-win64.exe", Portable, false));
        // 설치 파일을 ZIP으로만 올린 릴리스
        assert_eq!(pick("CapFrameX", &["release_1.9.3_installer.zip"], None), some("release_1.9.3_installer.zip", Installer, false));
        let scopes = ["CodeUserSetup-x64-1.2.exe", "CodeSetup-x64-1.2.exe"];
        assert_eq!(pick("Editor", &["Editor-user-setup-x64.exe", "Editor-machine-setup-x64.exe"], None), some("Editor-user-setup-x64.exe", Installer, false));
        assert!(pick("Other", &scopes, None).is_some());
        assert_eq!(pick("Other", &["ToolA-win-x64.zip", "ToolB-win-x64.zip"], None).map(|p| p.2), Some(true));
        assert_eq!(pick("Sample", &["sample.dmg", "sample.deb"], None), None);
        let builds = ["fd-v10-i686-pc-windows-msvc.zip", "fd-v10-x86_64-pc-windows-gnu.zip", "fd-v10-x86_64-pc-windows-msvc.zip"];
        assert_eq!(pick("fd", &builds, None), some(builds[2], Portable, false));
    }

    /// `localsend/localsend` v1.19.1에 올라온 파일 전체. CPU를 `arm-64`와 `x86-64`로 나누어 쓰고, 설치 파일에 설치 파일이라는 표시가 없다.
    const LOCALSEND: [&str; 23] = [
        "LocalSend-1.19.1-android-arm32v7.apk", "LocalSend-1.19.1-android-arm64v8.apk", "LocalSend-1.19.1-android-google-play.apk",
        "LocalSend-1.19.1-android-x64.apk", "LocalSend-1.19.1-linux-arm-64.deb", "LocalSend-1.19.1-linux-arm-64.tar.gz",
        "LocalSend-1.19.1-linux-x86-64.AppImage", "LocalSend-1.19.1-linux-x86-64.AppImage.zsync", "LocalSend-1.19.1-linux-x86-64.deb",
        "LocalSend-1.19.1-linux-x86-64.rpm", "LocalSend-1.19.1-linux-x86-64.tar.gz", "LocalSend-1.19.1-windows-arm-64.zip",
        "LocalSend-1.19.1-windows-x86-64.exe", "LocalSend-1.19.1-windows-x86-64.zip", "LocalSend-1.19.1.dmg",
        "LocalSend-CLI-1.19.1-linux-arm-64-musl.tar.gz", "LocalSend-CLI-1.19.1-linux-arm-64.tar.gz", "LocalSend-CLI-1.19.1-linux-x86-64-musl.tar.gz",
        "LocalSend-CLI-1.19.1-linux-x86-64.tar.gz", "LocalSend-CLI-1.19.1-macos-arm-64.tar.gz", "LocalSend-CLI-1.19.1-macos-x86-64.tar.gz",
        "LocalSend-CLI-1.19.1-windows-arm-64.exe", "LocalSend-CLI-1.19.1-windows-x86-64.exe",
    ];

    #[test]
    fn a_release_that_writes_arm_64_offers_only_files_for_this_cpu() {
        let assets: Vec<_> = LOCALSEND.iter().map(|name| asset(name)).collect();
        let found = |arch, wanted| {
            let found = select_new_for_windows("localsend", &assets, arch, wanted)?;
            let mut names: Vec<_> = found.candidates.into_iter().map(|c| c.name).collect();
            names.sort();
            Some((found.picked.name, found.form, found.needs_selection, names))
        };
        let (zip, exe, cli) = ("LocalSend-1.19.1-windows-x86-64.zip", "LocalSend-1.19.1-windows-x86-64.exe", "LocalSend-CLI-1.19.1-windows-x86-64.exe");
        let on_x64 = Some((zip.to_string(), InstallForm::Portable, false, vec![exe.to_string(), zip.into(), cli.into()]));
        assert_eq!(found("x86_64", None), on_x64);
        assert_eq!(found("x86_64", Some(InstallForm::Portable)), on_x64);
        assert_eq!(found("x86_64", Some(InstallForm::Installer)), None, "이름만으로는 설치 파일을 찾을 수 없다.");

        let (zip, cli) = ("LocalSend-1.19.1-windows-arm-64.zip", "LocalSend-CLI-1.19.1-windows-arm-64.exe");
        assert_eq!(found("aarch64", None), Some((zip.into(), InstallForm::Portable, false, vec![zip.into(), cli.into()])));

        for (name, arch) in [
            ("sample-arm-64.zip", Some(FileArch::Arm64)), ("sample_arm_64.zip", Some(FileArch::Arm64)), ("sample-x86-64.zip", Some(FileArch::X64)),
            ("sample-x86.zip", Some(FileArch::X86)), ("charm-64bit.zip", None),
        ] {
            assert_eq!(file_arch(name), arch, "{name}");
        }
    }

    /// 같은 이름의 ZIP이 없거나 이름에 무설치라고 적힌 실행 파일은 그대로 후보로 둔다.
    #[test]
    fn a_zip_is_preferred_only_over_an_unmarked_program_file_of_the_same_name() {
        let pick = |name: &str, files: &[&str]| {
            let assets: Vec<_> = files.iter().map(|f| asset(f)).collect();
            select_new_for_windows(name, &assets, "x86_64", None).map(|c| (c.picked.name, c.needs_selection)).unwrap()
        };
        assert_eq!(pick("sample", &["sample-x64.exe", "sample-x64.zip"]), ("sample-x64.zip".into(), false));
        assert!(pick("sample", &["sample-x64.exe", "sample-tools-x64.zip"]).1);
        assert!(pick("sample", &["sample-portable-x64.exe", "sample-portable-x64.zip"]).0.ends_with(".zip"));
        assert_eq!(pick("sample", &["sample-x64.exe"]), ("sample-x64.exe".into(), false));
        assert_eq!(pick("sample-cli", &["sample-cli-x64.zip", "sample-x64.zip"]), ("sample-cli-x64.zip".into(), false));
    }

    #[test]
    fn picks_matching_arch_and_install_mode_and_flags_ties() {
        let assets = vec![
            asset("Demo-2.0.0-linux-x86_64.AppImage"),
            asset("Demo-2.0.0-win-arm64-setup.exe"),
            asset("Demo-2.0.0-win-x64-setup.exe"),
            asset("Demo-2.0.0-win-x64-portable.zip"),
        ];

        let (best_inst, _, needs_inst) =
            select_assets_for_app(&dummy_app(vec![SourceKind::Registry]), &assets, "x86_64");
        assert_eq!(
            best_inst.unwrap().name,
            "Demo-2.0.0-win-x64-setup.exe"
        );
        assert!(!needs_inst);

        let (best_port, _, needs_port) =
            select_assets_for_app(&dummy_app(vec![SourceKind::Portable]), &assets, "x86_64");
        assert_eq!(
            best_port.unwrap().name,
            "Demo-2.0.0-win-x64-portable.zip"
        );
        assert!(!needs_port);

        let tied = vec![
            asset("Demo-2.0.0-win-x64-installer.exe"),
            asset("Demo-2.0.0-win-x64-setup.msi"),
        ];
        let (_, list, needs_sel) =
            select_assets_for_app(&dummy_app(vec![SourceKind::Registry]), &tied, "x86_64");
        assert_eq!(list.len(), 2);
        assert!(needs_sel);
    }

    /// CapFrameX 1.9.3과, 무설치 ZIP만 있는 릴리스
    #[test]
    fn takes_a_zip_only_when_it_says_it_holds_an_installer() {
        let installed = dummy_app(vec![SourceKind::Registry]);
        let picked = |app: &AppEntry, names: &[&str]| {
            let files: Vec<_> = names.iter().map(|n| asset(n)).collect();
            select_assets_for_app(app, &files, "x86_64").1.into_iter().map(|c| (c.name, c.kind)).collect::<Vec<_>>()
        };
        let release = ["release_1.9.3_installer.zip", "release_1.9.3_portable.zip", "SHA256SUMS.txt"];
        assert_eq!(picked(&installed, &release), [("release_1.9.3_installer.zip".to_string(), AssetKind::InstallerZip)]);
        assert_eq!(picked(&installed, &["zizmor-x86_64-pc-windows-msvc.zip", "sample-installer-src.zip", "sample-installer-macos.zip"]), []);
        for name in ["sample-noinstall-x64.zip", "sample-no-install.zip", "sample_no_install.zip", "sample-uninstall.zip"] {
            assert_eq!(picked(&installed, &[name]), [], "{name}");
        }
        assert_eq!(picked(&installed, &["piano-installer.zip"]).len(), 1);
        // 다른 구조의 설치 파일만 있으면 이 PC용 ZIP을 찾는다.
        let mixed = ["App-arm64-setup.exe", "App-x64-installer.zip", "App-arm64-installer.zip"];
        assert_eq!(picked(&installed, &mixed), [("App-x64-installer.zip".to_string(), AssetKind::InstallerZip)]);
        let on_arm64 = |names: &[&str]| {
            let files: Vec<_> = names.iter().map(|n| asset(n)).collect();
            select_assets_for_app(&installed, &files, "aarch64").0.map(|c| c.name)
        };
        assert_eq!(on_arm64(&mixed).as_deref(), Some("App-arm64-setup.exe"));
        assert_eq!(on_arm64(&mixed[1..2]).as_deref(), Some("App-x64-installer.zip"));
        // 바로 실행할 수 있는 설치 파일이 있으면 ZIP은 후보가 아니다.
        assert_eq!(picked(&installed, &["sample-setup.exe", "sample-setup.zip"]), [("sample-setup.exe".to_string(), AssetKind::InstallerExe)]);
        assert_eq!(picked(&dummy_app(vec![SourceKind::Portable]), &release[1..2]), [("release_1.9.3_portable.zip".to_string(), AssetKind::PortableZip)]);
    }

    #[test]
    fn names_match_whole_words_only() {
        let matches = |name: &str, file: &str| names_the_program(&[name.to_string()], file);
        for (name, file) in [
            ("rg", "rg-14.1.0-x86_64.zip"), ("go", "go1.25.1.windows-amd64.zip"), ("fd", "fd-v10.2.0-x86_64-pc-windows-msvc.zip"),
            ("uv", "uv-x86_64-unknown-linux-gnu.tar.gz"), ("bat", "bat_0.26.0_amd64.deb"), ("Subtitle Edit", "SubtitleEdit-Windows-x64.zip"),
            ("SubtitleEdit", "Subtitle.Edit-5.5.0.zip"), ("OBS Studio", "OBS-Studio-31.0-Windows-x64.zip"), ("Sample", "SampleSetup-1.2.exe"),
            ("sample", "samplex64.exe"), ("sample", "samplesetup.exe"), ("sample", "samplev12.zip"),
            ("myapp", "myappinstaller.exe"), ("myapp", "myappportable.zip"), ("myapp", "myappwin.exe"), ("myapp", "myappwin64.exe"), ("jq", "jq-linux64"), ("Files", "myFiles-1.0.zip"),
        ] {
            assert!(matches(name, file), "{name} {file}");
        }
        for (name, file) in [
            ("rg", "target-x64.zip"), ("go", "cargo-1.0-x64.zip"), ("fd", "pdfdump-x64.exe"), ("uv", "uvicorn-x64.zip"), ("bat", "combat-x64.zip"),
            ("bat", "battery-x64.zip"), ("go", "gowindow-x64.zip"), ("a", "a-x64.zip"), ("Sample", "Samples-x64.zip"),
        ] {
            assert!(!matches(name, file), "{name} {file}");
        }
    }

    #[test]
    fn names_joined_with_a_mark_are_not_pushed_behind_other_tools() {
        let mut app = dummy_app(vec![SourceKind::Registry]);
        app.name = "myapp".into();
        let files = [asset("myapp-helper.exe"), asset("myappinstaller.exe")];
        assert_eq!(select_assets_for_app(&app, &files, "x86_64").0.unwrap().name, "myappinstaller.exe");
    }

    #[test]
    fn equal_scores_put_the_file_that_starts_with_the_name_first() {
        let choice = |name: &str| AssetChoice {
            name: name.into(),
            ..select_assets_for_app(&dummy_app(vec![SourceKind::Registry]), &[asset("Demo-setup.exe")], "x86_64").0.unwrap()
        };
        let first = |name: &str| finish_choices(&[name.to_string()], vec![choice("A-Tool.exe"), choice("SubtitleEdit-Setup.exe")]).1[0].name.clone();
        assert_eq!(first("Subtitle Edit"), "SubtitleEdit-Setup.exe");
        // 이름이 비었거나 기호뿐이면 어느 파일도 앞세우지 않는다.
        assert_eq!((first(""), first("-")), ("A-Tool.exe".into(), "A-Tool.exe".into()));
    }

    /// SubtitleEdit v5.5.0에서 점수가 같은 별도 변환 도구를 먼저 고른 결함(2026-12)
    #[test]
    fn prefers_files_named_after_the_program_and_asks_when_still_tied() {
        let files = [asset("SeConv-Windows-x64.zip"), asset("SubtitleEdit-Windows-x64.zip")];
        let mut app = dummy_app(vec![SourceKind::Portable]);
        for (name, exe) in [("Subtitle Edit", None), ("자막 편집기", Some(r"C:\Tools\SubtitleEdit.exe"))] {
            app.name = name.into();
            app.executable_path = exe.map(crate::paths::sample);
            if cfg!(not(windows)) {
                app.executable_path = app.executable_path.map(|p| p.replace(".exe", ""));
            }
            let (best, list, needs) = select_assets_for_app(&app, &files, "x86_64");
            assert_eq!((best.unwrap().name.as_str(), list.len(), needs), ("SubtitleEdit-Windows-x64.zip", 2, false), "{name}");
        }
        // 어느 쪽 이름도 맞지 않거나 양쪽 모두 맞으면 사용자가 고른다.
        app.name = "Other".into();
        app.executable_path = None;
        assert!(select_assets_for_app(&app, &files, "x86_64").2);
        app.name = "SubtitleEdit".into();
        let both = [asset("SubtitleEdit-CLI-Windows-x64.zip"), asset("SubtitleEdit-Windows-x64.zip")];
        assert!(select_assets_for_app(&app, &both, "x86_64").2);
    }

    #[test]
    fn arm64_prefers_native_files_and_falls_back_to_x64() {
        let pick = |source: SourceKind, names: &[&str], host: &str| {
            let assets: Vec<_> = names.iter().map(|n| asset(n)).collect();
            let (best, list, needs) = select_assets_for_app(&dummy_app(vec![source]), &assets, host);
            let names: Vec<_> = list.into_iter().map(|c| c.name).collect();
            (best.map(|b| (b.name, b.reason_i18n[1].clone())), names, needs)
        };
        let both = ["Demo-win-x64-setup.exe", "Demo-win-x86-setup.exe", "Demo-win-arm64-setup.exe"];
        let (best, list, needs) = pick(SourceKind::Registry, &both, "aarch64");
        assert_eq!(best, Some(("Demo-win-arm64-setup.exe".into(), Message::external("ARM64"))));
        assert_eq!(list, ["Demo-win-arm64-setup.exe", "Demo-win-x86-setup.exe"]);
        assert!(!needs);

        // ARM64 파일이 없으면 x64 PC와 같은 순서로 고르고 이유에 표시한다.
        let (best, list, _) = pick(SourceKind::Registry, &both[..2], "aarch64");
        assert_eq!(best, Some(("Demo-win-x64-setup.exe".into(), msg!(AssetX64OnArm64))));
        assert_eq!(list, both[..2]);

        // 받을 수 없는 형식의 ARM64 파일만 있으면 x64 설치 파일을 고른다.
        let zip_arm = ["Demo-win-arm64.zip", "Demo-win-x64-setup.exe"];
        assert_eq!(pick(SourceKind::Registry, &zip_arm, "aarch64").1, zip_arm[1..]);

        // ARM64 쪽이 디버그용이거나 무설치 실행 파일뿐이면 정식 x64 설치 파일을 고른다.
        for arm in ["Demo-win-arm64-debug-setup.exe", "Demo-win-arm64.exe"] {
            let (best, list, _) = pick(SourceKind::Registry, &[arm, "Demo-win-x64-setup.exe"], "aarch64");
            assert_eq!(best.map(|b| b.0).as_deref(), Some("Demo-win-x64-setup.exe"), "{arm}");
            assert_eq!(list, ["Demo-win-x64-setup.exe"]);
        }
        // x64 쪽에도 정식 설치 파일이 없으면 ARM64 파일을 고른다.
        let bare = ["Demo-win-arm64.exe", "Demo-win-x64.exe"];
        assert_eq!(pick(SourceKind::Registry, &bare, "aarch64").1, bare[..1]);
        let debug = ["Demo-win-arm64-debug.zip", "Demo-win-x64.zip"];
        assert_eq!(pick(SourceKind::Portable, &debug, "aarch64").1, debug[1..]);

        // macOS용(darwin) 파일과 32비트 ARM 파일은 고르지 않는다.
        let mac = ["demo-darwin-arm64.zip", "demo-win-armv7.zip", "demo-win-x64.zip"];
        assert_eq!(pick(SourceKind::Portable, &mac, "aarch64").1, mac[2..]);
        assert_eq!(pick(SourceKind::Portable, &["demo-darwin-x64.zip", "demo-win-x64.zip"], "x86_64").1, mac[2..]);

        // Electron 앱은 macOS 파일 이름에 `mac`만 쓴다. 제품 이름 속의 mac은 운영체제로 보지 않는다.
        let electron = ["App-1.0.0-arm64-mac.zip", "App-1.0.0-mac.zip", "App-1.0.0-x64-win.zip"];
        assert_eq!(pick(SourceKind::Portable, &electron, "aarch64").1, electron[2..]);
        assert_eq!(pick(SourceKind::Portable, &electron, "x86_64").1, electron[2..]);
        assert_eq!(pick(SourceKind::Portable, &["Emacs-arm64.zip"], "aarch64").1, ["Emacs-arm64.zip"]);

        // x64 PC에서는 ARM64 파일을 고르지 않는다.
        assert_eq!(pick(SourceKind::Registry, &both[2..], "x86_64").0, None);
        assert!(has_only_non_executable_windows_archives(&[asset("Demo-win-x64.zip")], false, "aarch64"));
        assert!(!has_only_non_executable_windows_archives(&[asset("Demo-win-arm64.zip")], false, "x86_64"));
    }

    #[test]
    fn parses_gnu_bsd_and_single_checksum_formats() {
        let h1 = "0123456789abcdef".repeat(4);
        let h2 = "fedcba9876543210".repeat(4);
        let gnu = format!("{h1}  demo-win-x64.zip\n{h2} *other.exe\n");
        assert_eq!(
            parse_checksum_for_asset(&gnu, "demo-win-x64.zip"),
            Some(h1.clone())
        );
        assert_eq!(
            parse_checksum_for_asset(&gnu, "other.exe"),
            Some(h2.clone())
        );

        let bsd = format!("SHA256 (demo-win-x64.zip) = {h1}\n");
        assert_eq!(
            parse_checksum_for_asset(&bsd, "demo-win-x64.zip"),
            Some(h1.clone())
        );

        assert_eq!(
            parse_checksum_for_asset(&format!("{h2}\n"), "anything.exe"),
            Some(h2)
        );
        assert_eq!(
            parse_sha256_digest(Some(&format!("sha256:{}", h1.to_ascii_uppercase()))),
            Some(h1)
        );
        assert_eq!(parse_sha256_digest(Some("sha256:short")), None);
    }

    #[test]
    fn checks_asset_version_mismatch_and_blocks_not_newer() {
        let stale = check_asset_version("SampleTool-1.0.1-setup.exe", Some("1.0.1"), Some("v1.1.0"));
        assert_eq!(stale.detected.as_deref(), Some("1.0.1"));
        assert!(stale.not_newer);
        assert!(stale.mismatch);
        assert!(stale.warning.is_some());

        let diff = check_asset_version("SampleTool-1.1.0-setup.exe", Some("1.0.0"), Some("v1.2.0"));
        assert!(diff.mismatch);
        assert!(!diff.not_newer);
        assert!(diff.warning.is_some());

        let ok = check_asset_version(
            "SampleTool-0.18.2-100-windows-x64-setup.exe",
            Some("0.15.6"),
            Some("v0.18.2"),
        );
        assert_eq!(ok.detected.as_deref(), Some("0.18.2"));
        assert!(!ok.mismatch);
        assert!(!ok.not_newer);
        assert!(ok.warning.is_none());
    }

    #[test]
    fn matches_existing_installer_format_and_rejects_zip_for_installed_apps() {
        let both = vec![
            asset("Sample-2.0.0-windows-x86_64-setup.exe"),
            asset("Sample-2.0.0-windows-x86_64.msi"),
        ];
        let mut exe_app = dummy_app(vec![SourceKind::Registry]);
        exe_app.installer_kind = InstallerKind::Exe;
        let (best_exe, _, needs_exe) = select_assets_for_app(&exe_app, &both, "x86_64");
        assert_eq!(best_exe.as_ref().unwrap().kind, AssetKind::InstallerExe);
        assert!(!needs_exe);
        assert!(installer_format_mismatch_warning(&exe_app, &best_exe.unwrap()).is_none());

        let mut msi_app = dummy_app(vec![SourceKind::Registry]);
        msi_app.installer_kind = InstallerKind::Msi;
        let (best_msi, all_msi, needs_msi) = select_assets_for_app(&msi_app, &both, "x86_64");
        assert_eq!(best_msi.as_ref().unwrap().kind, AssetKind::InstallerMsi);
        assert!(!needs_msi);
        let alt_exe = all_msi
            .iter()
            .find(|c| c.kind == AssetKind::InstallerExe)
            .unwrap();
        assert!(installer_format_mismatch_warning(&msi_app, alt_exe).is_some());

        // 설치형에 무설치 .zip만 있을 때 선택 차단
        let zip_only = vec![
            asset("Sample-2.0.0-win-x64-portable.zip"),
            asset("Sample-2.0.0-win-x64.zip"),
        ];
        let (picked_zip, list_zip, _) = select_assets_for_app(&exe_app, &zip_only, "x86_64");
        assert!(picked_zip.is_none());
        assert!(list_zip.is_empty());
        assert!(has_only_non_executable_windows_archives(&zip_only, false, "x86_64"));

        // Windows 배포 파일 0개
        let linux_only = vec![asset("Sample-2.0.0-linux-x86_64.AppImage")];
        let (picked_none, _, _) = select_assets_for_app(&exe_app, &linux_only, "x86_64");
        assert!(picked_none.is_none());
        assert!(!has_only_non_executable_windows_archives(&linux_only, false, "x86_64"));
    }

    #[test]
    fn reads_the_install_scope_only_when_the_name_says_it() {
        for (name, scope) in [
            ("Sample-user-x64.msi", Some(InstallScope::User)),
            ("sample_1.2.0_per-machine.msi", Some(InstallScope::Machine)),
            ("SampleUserSetup-x64-1.2.exe", Some(InstallScope::User)),
            ("Sample-System-Setup.exe", Some(InstallScope::Machine)),
            ("Sample-allusers.exe", Some(InstallScope::Machine)),
            ("Sample-setup.exe", None),
            ("superuser-1.2.exe", None),
            ("SystemInformer-setup.exe", None),
        ] {
            assert_eq!(asset_scope(name, "Sample"), scope, "{name}");
        }
        assert_eq!(asset_scope("File-System-Tool-1.2.exe", "File System Tool"), None);
    }
}
