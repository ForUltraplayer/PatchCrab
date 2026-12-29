//! @file received.rs
//! @brief Downloads에 남은 설치 파일 · 이전 실행 파일을 "받은 파일"로 분류

use crate::detect::pe_version::{self, PeMetadata};
use crate::detect::{program, zone};
use crate::model::{AppConfig, AppEntry, DownloadsFileKind, ReceivedCopy, ReceivedFile, ReceivedReason};
use crate::paths::folder_key;
use crate::state::normalize_exe_path_key;
use regex::Regex;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::LazyLock;

static INSTALLER_WORD_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"setup|installer|installation|(?:^|[^a-z])install(?:$|[^a-z])").unwrap());
/// 자동 압축 풀기 설치 파일이 버전 정보에 남기는 원래 파일 이름
const INSTALLER_STUBS: [&str; 5] = ["wextract", "7zs.sfx", "7zs2.sfx", "7zsd.sfx", "packagelauncher"];

static COPY_SUFFIX_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*\(\d+\)$").unwrap());

/// 실행 파일이 Downloads 폴더 안에 있으면 설치 파일인지 바로 실행하는 프로그램인지 판정한다.
pub fn classify_downloads_file(exe_path: &Path, pe: Option<&PeMetadata>) -> Option<DownloadsFileKind> {
    let downloads = zone::downloads_dir()?;
    is_inside(exe_path, &downloads).then(|| file_kind(exe_path, pe))
}

fn is_inside(path: &Path, dir: &Path) -> bool {
    normalize_exe_path_key(&path.to_string_lossy()).starts_with(&folder_key(&dir.to_string_lossy()))
}

fn file_kind(exe_path: &Path, pe: Option<&PeMetadata>) -> DownloadsFileKind {
    let stem = exe_path.file_stem().and_then(|s| s.to_str()).unwrap_or_default();
    if stem.to_ascii_lowercase().contains("portable") {
        return DownloadsFileKind::Program;
    }
    let labels = pe
        .into_iter()
        .flat_map(|m| [&m.file_description, &m.original_filename, &m.internal_name, &m.product_name])
        .flatten()
        .map(String::as_str);
    let installer = std::iter::once(stem).chain(labels).any(|text| {
        // 제거 도구(`... Uninstaller`)는 설치 파일이 아니다.
        let lower = text.to_ascii_lowercase().replace("uninstall", "");
        INSTALLER_WORD_RE.is_match(&lower) || INSTALLER_STUBS.iter().any(|stub| lower.starts_with(stub))
    });
    if installer {
        DownloadsFileKind::Installer
    } else {
        DownloadsFileKind::Program
    }
}

/// 바로 실행하는 프로그램이 아니라 설치 파일인지. 파일 이름과 파일에 적힌 정보로 본다.
/// NSIS로 만든 것이라는 사실만으로는 정하지 않는다. 무설치 프로그램을 NSIS로 묶어 한 파일로 배포하기도 한다.
pub(crate) fn is_installer(path: &Path, pe: Option<&PeMetadata>) -> bool {
    file_kind(path, pe) == DownloadsFileKind::Installer || is_wix_bundle(path)
}

/// WiX로 만든 설치 묶음. 버전 정보에는 프로그램 이름만 적지만 실행 파일 머리의 구역 이름이 정해져 있다.
fn is_wix_bundle(path: &Path) -> bool {
    let mut head = Vec::new();
    let read = File::open(path).and_then(|file| file.take(4096).read_to_end(&mut head));
    let section = b".wixburn";
    read.is_ok() && head.starts_with(b"MZ") && head.windows(section.len()).any(|w| w == section)
}

/// 목록 전체를 보고 "받은 파일"을 다시 정한다. 저장소 연결이나 설정이 바뀔 때마다 부른다.
///
/// 다른 위치에 설치본이 없고 설치 파일도 아닌 프로그램은 Downloads에서 직접 쓰는 것으로 보고 그대로 둔다.
pub fn apply(apps: &mut [AppEntry], config: &AppConfig) {
    for app in apps.iter_mut() {
        app.received_file = None;
        app.received_copies.clear();
    }
    let found: Vec<(usize, ReceivedReason, Option<usize>)> = apps
        .iter()
        .enumerate()
        .filter_map(|(at, file)| {
            let kind = file.downloads_file?;
            if file.ignored || file.manual_registered || config.received_shown.contains(&file.canonical_key) {
                return None;
            }
            let program = apps
                .iter()
                .enumerate()
                .filter(|(_, p)| p.downloads_file.is_none())
                .filter_map(|(i, p)| Some((same_program(file, p)?, i)))
                .min_by_key(|(reason, i)| {
                    // 저장소 하나에 프로그램이 여럿이면 이름이 같은 쪽을 고른다.
                    (*reason as u8, name_key(&apps[*i].name) != name_key(&file.name), *i)
                });
            match program {
                Some((reason, i)) => Some((at, reason, Some(i))),
                None => (kind == DownloadsFileKind::Installer).then_some((at, ReceivedReason::Installer, None)),
            }
        })
        .collect();

    for (at, reason, program) in found {
        let program_id = program.map(|i| apps[i].id.clone());
        apps[at].received_file = Some(ReceivedFile { reason, program_id });
        if let Some(i) = program {
            let file = &apps[at];
            let path = file.executable_path.clone().unwrap_or_default();
            let copy = ReceivedCopy {
                id: file.id.clone(),
                file_name: Path::new(&path)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                path,
                version: file.installed_version_display.clone(),
            };
            apps[i].received_copies.push(copy);
        }
    }
}

/// 이름만 같은 것은 같은 프로그램으로 보지 않는다.
fn same_program(file: &AppEntry, program: &AppEntry) -> Option<ReceivedReason> {
    if let (Some(a), Some(b)) = (&file.github, &program.github) {
        let names = |r: &crate::model::RepoLink| {
            [Some(r.full_name.to_ascii_lowercase()), r.original_full_name.as_ref().map(|n| n.to_ascii_lowercase())]
        };
        let (a, b) = (names(a), names(b));
        // 서로 다른 저장소에 연결되어 있으면 이름이 같아도 다른 프로그램이다.
        return a
            .iter()
            .flatten()
            .any(|n| b.iter().flatten().any(|m| n == m))
            .then_some(ReceivedReason::SameRepo);
    }
    let publisher = |a: &AppEntry| {
        a.publisher
            .as_deref()
            .map(|p| p.trim().to_lowercase())
            .filter(|p| !p.is_empty())
    };
    let name = name_key(&file.name);
    if !name.is_empty() && name == name_key(&program.name) && publisher(file).is_some_and(|p| publisher(program) == Some(p)) {
        return Some(ReceivedReason::SameProduct);
    }
    let repo = program.github.as_ref()?;
    let file_key = file.executable_path.as_deref().and_then(file_name_key)?;
    let (repo_key, file_words) = (compact(&repo.repo), compact(&file_key));
    // `SampleBar.exe`처럼 이름만 같은 것은 근거로 보지 않는다. 배포 종류나 대상 환경까지 적힌 이름만 비교한다.
    (repo_key.len() >= 4
        && file_words.len() > repo_key.len()
        && file_words.contains(&repo_key)
        && program
            .release
            .as_ref()?
            .assets
            .iter()
            .any(|a| file_name_key(&a.name).as_deref() == Some(file_key.as_str())))
    .then_some(ReceivedReason::SameReleaseFile)
}

fn compact(raw: &str) -> String {
    raw.chars().filter(char::is_ascii_alphanumeric).collect::<String>().to_ascii_lowercase()
}

/// 표시 이름 비교용. 한글 등 ASCII가 아닌 이름도 다루며 붙은 버전만 뺀다.
pub(super) fn name_key(raw: &str) -> String {
    let without_parens = raw.split(" (").next().unwrap_or(raw);
    pe_version::strip_version_from_name(without_parens)
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect::<String>()
        .to_lowercase()
}

/// 버전과 브라우저가 붙인 `(1)`을 뺀 실행 파일 이름. 실행 파일의 이름이 아니면 `None`이다.
fn file_name_key(raw: &str) -> Option<String> {
    let path = Path::new(raw);
    if cfg!(windows) {
        path.extension().filter(|e| e.eq_ignore_ascii_case("exe"))?;
    } else if program::archive_stem(raw).is_some() {
        return None;
    }
    let stem = program::stem(path);
    Some(pe_version::strip_version_from_name(&COPY_SUFFIX_RE.replace(&stem, "")).to_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detect::merge::{assign_disambiguators, merge_sources};
    use crate::detect::portable::PortableRawEntry;
    use crate::model::{ReleaseAsset, ReleaseInfo};
    use crate::paths::sample;
    use std::collections::HashMap;

    /// `localsend/localsend` v1.19.1의 실제 버전 정보. 파일 이름만으로는 둘을 구분할 수 없다.
    #[test]
    fn version_details_tell_an_unmarked_installer_from_a_program() {
        let details = |description: &str, original: &str| PeMetadata {
            file_description: Some(description.into()),
            product_name: Some("LocalSend".into()),
            original_filename: Some(original.into()),
            ..PeMetadata::default()
        };
        let judge = |name: &str, pe| is_installer(Path::new(name), Some(&pe));
        assert!(judge("LocalSend-1.19.1-windows-x86-64.exe", details("LocalSend Setup", "")));
        assert!(!judge("LocalSend-CLI-1.19.1-windows-x86-64.exe", details("LocalSend CLI", "localsend-cli.exe")));
    }

    /// 이 운영체제에서 내려받아 바로 실행하는 파일의 이름
    fn own(name: &str) -> String {
        if cfg!(windows) { name.into() } else { name.replace(".exe", ".AppImage") }
    }

    fn exe(name: &str, publisher: Option<&str>, version: &str, path: &str, repo: Option<&str>) -> AppEntry {
        let path = &own(path);
        let raw = PortableRawEntry {
            name: name.into(),
            id_seed_name: None,
            version: Some(version.into()),
            publisher: publisher.map(Into::into),
            install_location: None,
            executable_path: sample(path),
            github_zone: repo.map(|r| {
                let (owner, name) = r.split_once('/').unwrap();
                (owner.into(), name.into(), sample(path), format!("https://github.com/{r}"))
            }),
            update_repo: None,
            downloads_origin: None,
            site_origin: None,
            manual_registered: false,
            downloads_file: path
                .contains(r"\Downloads\")
                .then(|| file_kind(Path::new(&sample(path)), None)),
        };
        merge_sources(vec![], vec![], vec![raw], &HashMap::new(), &AppConfig::default()).remove(0)
    }

    fn with_release_file(mut app: AppEntry, name: &str) -> AppEntry {
        app.release = Some(ReleaseInfo {
            assets: vec![ReleaseAsset {
                id: None,
                name: own(name),
                size: 1,
                download_url: String::new(),
                digest: None,
                content_type: None,
            }],
            ..serde_json::from_value(serde_json::json!({
                "tag_name": "v0.3.8", "display_version": "0.3.8", "name": null, "published_at": null,
                "age_days": null, "prerelease": false, "html_url": "", "release_notes": null
            }))
            .unwrap()
        });
        app
    }

    fn reasons(apps: &[AppEntry]) -> Vec<Option<ReceivedReason>> {
        apps.iter().map(|a| a.received_file.as_ref().map(|r| r.reason)).collect()
    }

    const TOOLS: &str = r"D:\Tools\SampleBar\SampleBar.exe";
    const OLD: &str = r"C:\Users\demo\Downloads\SampleBar-0.3.4.exe";

    #[test]
    fn groups_old_download_of_a_program_used_elsewhere() {
        let used = with_release_file(
            exe("SampleBar", None, "0.3.8", TOOLS, Some("acme/samplebar")),
            "SampleBar-stable-0.3.8-win-x64.exe",
        );
        let mut apps = vec![
            used,
            exe("SampleBar", None, "0.3.4", OLD, Some("Acme/SampleBar")),
            // 이름이 달라 저장소에 연결되지 않은 이전 배포 파일
            exe(
                "SampleBar-stable-win-x64",
                None,
                "0.3.5",
                r"C:\Users\demo\Downloads\SampleBar-stable-0.3.5-win-x64 (1).exe",
                None,
            ),
        ];
        apply(&mut apps, &AppConfig::default());
        assert_eq!(
            reasons(&apps),
            vec![None, Some(ReceivedReason::SameRepo), Some(ReceivedReason::SameReleaseFile)]
        );
        assert_eq!(apps[1].received_file.as_ref().unwrap().program_id.as_deref(), Some(apps[0].id.as_str()));
        let old = [own("SampleBar-0.3.4.exe"), own("SampleBar-stable-0.3.5-win-x64 (1).exe")];
        let copies: Vec<_> = apps[0]
            .received_copies
            .iter()
            .map(|c| (c.file_name.as_str(), c.version.as_deref().unwrap_or("")))
            .collect();
        assert_eq!(
            copies,
            vec![(old[0].as_str(), "0.3.4"), (old[1].as_str(), "0.3.5")]
        );

        // 사용자가 목록으로 되돌린 파일은 다시 묶지 않는다.
        let config = AppConfig {
            received_shown: [apps[1].canonical_key.clone()].into(),
            ..AppConfig::default()
        };
        apply(&mut apps, &config);
        assert_eq!(reasons(&apps), vec![None, None, Some(ReceivedReason::SameReleaseFile)]);
        assert_eq!(apps[0].received_copies.len(), 1);
    }

    #[test]
    fn keeps_a_portable_program_used_from_downloads() {
        let mut apps = vec![exe("SampleBar", None, "0.3.4", OLD, Some("acme/samplebar"))];
        apply(&mut apps, &AppConfig::default());
        assert_eq!(reasons(&apps), vec![None]);
        // 설치 파일은 설치본이 없어도 묶는다.
        let mut setup = vec![exe("SampleBar", None, "1.0", r"C:\Users\demo\Downloads\SampleBar_Setup.exe", None)];
        apply(&mut setup, &AppConfig::default());
        assert_eq!(reasons(&setup), vec![Some(ReceivedReason::Installer)]);
        assert_eq!(setup[0].received_file.as_ref().unwrap().program_id, None);
    }

    #[test]
    fn does_not_group_a_different_program_with_the_same_name() {
        for (publisher, repo) in [
            (Some("Other Studio"), None),
            (None, None),
            (Some("Acme"), Some("other/samplebar")),
        ] {
            let mut apps = vec![
                exe("SampleBar", Some("Acme"), "0.3.8", TOOLS, Some("acme/samplebar")),
                exe("SampleBar", publisher, "0.3.4", OLD, repo),
            ];
            apply(&mut apps, &AppConfig::default());
            assert_eq!(reasons(&apps), vec![None, None], "{publisher:?} {repo:?}");
        }
        // 연결된 저장소의 배포 파일과 이름이 같아도 `SampleBar.exe`만으로는 같은 프로그램인지 알 수 없다.
        let mut named = vec![
            with_release_file(exe("SampleBar", None, "0.3.8", TOOLS, Some("acme/samplebar")), "SampleBar.exe"),
            exe("SampleBar", None, "0.3.4", r"C:\Users\demo\Downloads\SampleBar.exe", None),
        ];
        apply(&mut named, &AppConfig::default());
        assert_eq!(reasons(&named), vec![None, None]);

        let mut same = vec![
            exe("SampleBar 0.3.8", Some("Acme"), "0.3.8", TOOLS, Some("acme/samplebar")),
            exe("SampleBar", Some("ACME"), "0.3.4", OLD, None),
        ];
        apply(&mut same, &AppConfig::default());
        assert_eq!(reasons(&same), vec![None, Some(ReceivedReason::SameProduct)]);
    }

    #[test]
    fn recognizes_installers_by_name_or_version_resource() {
        let meta = |field: &str| PeMetadata {
            original_filename: Some(field.into()),
            ..PeMetadata::default()
        };
        let kind = |name: &str, pe: Option<PeMetadata>| file_kind(Path::new(name), pe.as_ref());
        for (name, pe) in [
            ("SampleAppSetup.exe", None),
            ("sample-installer-x64.exe", None),
            ("install.exe", None),
            ("Sample_1.2.exe", Some(meta("SetUp.exe"))),
            ("Sample_1.2.exe", Some(meta("WEXTRACT.EXE            .MUI"))),
            ("Sample_1.2.exe", Some(meta("7zS2.sfx.exe"))),
        ] {
            assert_eq!(kind(name, pe), DownloadsFileKind::Installer, "{name}");
        }
        for (name, pe) in [
            ("SampleBar.exe", None),
            ("Sample-Portable-Setup.exe", None),
            ("Sample Uninstaller.exe", None),
            ("Installed Viewer.exe", Some(meta("viewer.exe"))),
        ] {
            assert_eq!(kind(name, pe), DownloadsFileKind::Program, "{name}");
        }
    }

    #[test]
    fn shows_folder_for_programs_with_the_same_name() {
        let mut apps = vec![
            exe("SampleBar", None, "0.3.8", TOOLS, None),
            exe("SampleBar", None, "0.3.4", OLD, None),
        ];
        apps[0].install_location = Some(sample(r"D:\Tools\SampleBar"));
        assign_disambiguators(&mut apps);
        assert_eq!(apps[0].disambiguator, Some(format!("무설치 · {}", sample(r"Tools\SampleBar"))));
        assert_eq!(apps[1].disambiguator.as_deref(), Some("무설치 · Downloads"));
    }
}
