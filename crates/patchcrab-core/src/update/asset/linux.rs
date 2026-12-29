//! @file linux.rs
//! @brief Linux 배포 파일의 형식, CPU, C 라이브러리 판정과 이 PC의 설치본에 맞는 파일 선택

use super::{AssetChoice, AssetKind, InstallForm, NewChoice, finish_choices, is_checksum_file_name, is_debug_file, names_the_program, parse_sha256_digest};
use crate::message::Message;
use crate::model::ReleaseAsset;
use regex::Regex;
use std::sync::LazyLock;

/// 지금 설치된 프로그램의 형태. 업데이트는 같은 형태의 파일로만 한다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstalledForm {
    AppImage,
    /// 실행 파일 하나
    SingleFile,
    Folder,
    /// 배포판 패키지로 설치한 `.deb`
    Deb,
}

/// 선택에 쓰는 이 PC와 설치본의 정보
#[derive(Debug, Clone, Copy)]
pub struct LinuxHost<'a> {
    pub arch: &'a str,
    pub form: InstalledForm,
    /// 이 PC의 C 라이브러리가 musl(Alpine 등)
    pub musl_only: bool,
    /// 설치된 파일이 C 라이브러리를 함께 담은 정적 파일
    pub is_static: bool,
}

const ARCHES: [(&str, &[&str]); 9] = [
    ("aarch64", &["aarch64", "arm64", "arm-64", "arm_64", "armv8"]),
    ("arm", &["armv7", "armv7l", "armv6", "armv6l", "armv5", "armhf", "armel", "arm", "arm32", "armv7hf"]),
    ("x86_64", &["x86_64", "amd64", "x64", "linux64", "64bit", "x86-64"]),
    ("x86", &["i386", "i486", "i586", "i686", "x86", "386", "ia32", "linux32", "32bit"]),
    ("riscv64", &["riscv64", "riscv64gc", "riscv"]),
    ("powerpc64", &["ppc64le", "ppc64", "powerpc64le", "powerpc64", "ppc64el", "powerpc", "ppc"]),
    ("s390x", &["s390x"]),
    ("loongarch64", &["loong64", "loongarch64"]),
    ("mips", &["mips", "mips64", "mipsle", "mips64le", "mips64el", "mipsel", "mips64r6", "mips64r6el", "mipsr6", "mipsr6el"]),
];

/// `linuxmusl`처럼 붙여 쓴 것도 나눈다. `x86_64`와 `arm-64`는 하나로 둔다.
static WORDS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"x86[_-]64|arm[_-]64|linux(?:32|64)?|darwin|macos|musl|[a-z]+\d*[a-z]*\d*[a-z]*|\d+[a-z]*").expect("valid word regex"));

fn words(lower: &str) -> Vec<&str> {
    WORDS.find_iter(lower).map(|m| m.as_str()).collect()
}

fn arch_of(words: &[&str]) -> Option<&'static str> {
    ARCHES.iter().find(|(_, marks)| words.iter().any(|w| marks.contains(w))).map(|(name, _)| *name)
}

/// 이 형식과 이름으로 Linux 배포 파일이 확실히 아닌 것
fn is_other_platform(lower: &str, words: &[&str]) -> bool {
    let has = |marks: &[&str]| words.iter().any(|w| marks.contains(w));
    let linux = has(&["linux", "linux64", "linux32", "ubuntu", "debian", "appimage", "manylinux"]);
    [".exe", ".msi", ".msix", ".dmg", ".pkg", ".app.zip"].iter().any(|ext| lower.ends_with(ext))
        || has(&["darwin", "macos", "osx", "mac", "mac64", "macarm64", "macx64", "apple", "android", "ios", "freebsd", "openbsd", "netbsd", "dragonfly", "solaris", "sunos", "illumos", "plan9", "aix", "wasm", "wasm32", "wasi"])
        || (!linux && has(&["windows", "win", "win32", "win64", "win7", "msvc", "mingw", "mingw64"]))
        || (!linux && has(&["src", "source", "sources"]))
        || has(&["sbom", "vendor", "vendored", "completions", "manpages", "docs", "man"])
}

/// 여기에 없는 형식(rpm 등)은 고르지 않는다. 확장자가 없는 파일은 이름에 Linux나 CPU 표시가 있을 때만 실행 파일로 본다.
fn kind_of(lower: &str, words: &[&str]) -> Option<AssetKind> {
    let ends = |list: &[&str]| list.iter().any(|ext| lower.ends_with(ext));
    if ends(&[".appimage"]) {
        return Some(AssetKind::AppImage);
    } else if ends(&[".deb"]) {
        return Some(AssetKind::Deb);
    } else if ends(&[".tar.gz", ".tgz", ".tar.xz", ".txz"]) {
        return Some(AssetKind::PortableTar);
    } else if ends(&[".zip"]) {
        return Some(AssetKind::PortableZip);
    } else if ends(&[".tar.bz2", ".tbz", ".tar.zst", ".tar", ".7z"]) {
        return Some(AssetKind::UnsupportedArchive);
    }
    let last = lower.rsplit('.').next().unwrap_or_default();
    // `tool-1.2.3-linux-amd64`의 `3-linux-amd64`는 확장자가 아니다.
    let no_extension = !lower.contains('.')
        || last.contains(['-', '_'])
        || last.chars().all(|c| c.is_ascii_digit())
        || ["x86_64", "amd64", "aarch64", "arm64", "linux"].contains(&last);
    let marked = words.iter().any(|w| w.starts_with("linux")) || arch_of(words).is_some();
    (no_extension && marked).then_some(AssetKind::PortableExe)
}

/// 압축 형식만 다른 같은 배포 파일인지 비교하는 이름
fn without_archive_extension(lower: &str) -> &str {
    [".tar.gz", ".tgz", ".tar.xz", ".txz", ".zip"].iter().find_map(|ext| lower.strip_suffix(ext)).unwrap_or(lower)
}

/// `names`는 이 프로그램을 부르는 이름들이다. 같은 릴리스에 함께 올린 다른 도구와 구분할 때 쓴다.
pub fn select(names: &[String], assets: &[ReleaseAsset], host: LinuxHost<'_>) -> (Option<AssetChoice>, Vec<AssetChoice>, bool) {
    // 이름에 CPU나 운영체제가 적혀 있지 않아 이 PC용인지 확신할 수 없는 파일
    let mut unsure = Vec::new();
    let mut choices = Vec::new();
    for asset in assets {
        let lower = asset.name.to_ascii_lowercase();
        let words = words(&lower);
        if is_checksum_file_name(&lower) || is_other_platform(&lower, &words) {
            continue;
        }
        let Some(kind) = kind_of(&lower, &words) else { continue };
        let fits = match host.form {
            InstalledForm::AppImage => kind == AssetKind::AppImage,
            InstalledForm::Deb => kind == AssetKind::Deb,
            InstalledForm::Folder | InstalledForm::SingleFile => {
                matches!(kind, AssetKind::PortableTar | AssetKind::PortableZip | AssetKind::PortableExe)
            }
        };
        let arch = arch_of(&words);
        let any_arch = kind == AssetKind::Deb && words.contains(&"all");
        if !fits || arch.is_some_and(|a| a != host.arch) {
            continue;
        }
        let musl = words.iter().any(|w| w.starts_with("musl") || *w == "alpine");
        let gnu = words.iter().any(|w| w.starts_with("gnu") || *w == "glibc");
        if host.musl_only && gnu {
            continue;
        }

        let mut score = 100i32;
        let mut reasons = Vec::new();
        let linux = words.iter().any(|w| w.starts_with("linux")) || matches!(kind, AssetKind::AppImage | AssetKind::Deb);
        if linux {
            score += 15;
            reasons.push(Message::external("Linux"));
        }
        if let Some(arch) = arch {
            score += 40;
            reasons.push(Message::external(match arch {
                "x86_64" => "x64",
                "aarch64" => "ARM64",
                other => other,
            }));
        }
        if musl {
            // 정적 파일은 glibc가 오래된 PC에서도 실행된다. 지금 쓰는 파일이 정적 파일이면 같은 종류를 고른다.
            score += if host.musl_only || host.is_static { 25 } else { -25 };
            reasons.push(Message::external("musl"));
        }
        // 폴더에 다른 파일도 있을 수 있어, 압축 파일이 없을 때만 실행 파일 하나를 바꾼다.
        if host.form == InstalledForm::Folder && kind == AssetKind::PortableExe {
            score -= 40;
        }
        if is_debug_file(&lower) {
            score -= 60;
        }
        let (points, reason) = match kind {
            AssetKind::AppImage => (45, Message::external("AppImage")),
            AssetKind::Deb => (45, Message::external("deb")),
            AssetKind::PortableExe => (45, msg!(AssetSingleExe)),
            AssetKind::PortableTar => (30, msg!(AssetPortableArchive)),
            _ => (28, msg!(AssetPortableArchive)),
        };
        score += points;
        reasons.push(reason);
        if names_the_program(names, &asset.name) {
            score += 20;
        }
        // CPU를 적지 않은 AppImage와 deb, 이름에 linux만 적은 압축과 실행 파일은 대개 x64용이다. 받은 뒤 교체하기 전에 CPU를 다시 확인한다.
        let assumed_x64 = host.arch == "x86_64" && linux;
        if arch.is_none() && !any_arch && !assumed_x64 {
            unsure.push(asset.name.clone());
        }
        choices.push(AssetChoice {
            name: asset.name.clone(),
            size: asset.size,
            download_url: asset.download_url.clone(),
            digest: parse_sha256_digest(asset.digest.as_deref()),
            kind,
            score,
            reason: reasons.iter().map(Message::to_string).collect::<Vec<_>>().join(" · "),
            reason_i18n: reasons,
        });
    }
    let (picked, choices, close) = finish_choices(names, choices);
    let same_file = |a: &AssetChoice, b: &AssetChoice| {
        // 이전 이름으로도 받을 수 있게 같은 파일을 두 이름으로 올리는 릴리스가 있다.
        (a.digest.is_some() && a.digest == b.digest)
            || without_archive_extension(&a.name.to_ascii_lowercase()) == without_archive_extension(&b.name.to_ascii_lowercase())
    };
    let needs = picked.as_ref().is_some_and(|top| {
        unsure.contains(&top.name)
            || (close && choices.iter().skip(1).any(|c| top.score - c.score <= super::TIE_MARGIN && !same_file(top, c)))
    });
    (picked, choices, needs)
}

/// 새로 설치할 파일을 고른다. 권한이 필요 없는 AppImage와 압축 파일을 먼저 찾고, 없을 때만 apt로 설치하는 `.deb`를 고른다.
pub fn select_new(name: &str, assets: &[ReleaseAsset], host: LinuxHost<'_>, has_apt: bool, wanted: Option<InstallForm>) -> Option<NewChoice> {
    let names = [name.to_string()];
    let choose = |form, installed| {
        let (picked, candidates, needs_selection) = select(&names, assets, LinuxHost { form: installed, ..host });
        Some(NewChoice { form, picked: picked?, candidates, needs_selection })
    };
    let portable = || {
        choose(InstallForm::Portable, InstalledForm::AppImage).or_else(|| choose(InstallForm::Portable, InstalledForm::SingleFile))
    };
    let deb = || has_apt.then(|| choose(InstallForm::Deb, InstalledForm::Deb)).flatten();
    match wanted {
        Some(InstallForm::Portable) => portable(),
        Some(InstallForm::Deb) => deb(),
        Some(InstallForm::Installer) => None,
        None => portable().or_else(deb),
    }
}

/// 배포 파일의 형식. Linux용이 아니면 `None`이다.
pub fn kind(lower: &str) -> Option<AssetKind> {
    let words = words(lower);
    (!is_checksum_file_name(lower) && !is_other_platform(lower, &words)).then(|| kind_of(lower, &words)).flatten()
}

/// 이 프로그램에 쓸 수 없는 형식의 파일만 있는지 확인한다.
pub fn has_only_unsupported(assets: &[ReleaseAsset], arch: &str) -> bool {
    assets.iter().any(|asset| {
        let lower = asset.name.to_ascii_lowercase();
        let words = words(&lower);
        !is_checksum_file_name(&lower)
            && !is_other_platform(&lower, &words)
            && arch_of(&words).is_none_or(|a| a == arch)
            && (lower.ends_with(".rpm") || kind_of(&lower, &words).is_some())
    })
}

#[cfg(test)]
mod tests {
    use super::super::own_names;
    use super::super::tests::{asset, dummy_app};
    use super::*;
    use crate::model::SourceKind;

    fn pick(name: &str, form: InstalledForm, arch: &str, files: &[&str]) -> (Option<String>, bool) {
        let mut app = dummy_app(vec![SourceKind::Portable]);
        app.name = name.into();
        let assets: Vec<_> = files.iter().map(|f| ReleaseAsset { digest: None, ..asset(f) }).collect();
        let (best, _, needs) = select(&own_names(&app), &assets, LinuxHost { arch, form, musl_only: false, is_static: false });
        (best.map(|b| b.name), needs)
    }

    /// jq 1.8.2는 `jq-linux-amd64`와 이전 이름인 `jq-linux64`로 같은 파일을 올린다.
    #[test]
    fn the_same_file_under_two_names_needs_no_choice() {
        let mut app = dummy_app(vec![SourceKind::Portable]);
        app.name = "jq".into();
        let host = LinuxHost { arch: "x86_64", form: InstalledForm::SingleFile, musl_only: false, is_static: true };
        let file = |name: &str, digest: char| ReleaseAsset { digest: Some(format!("sha256:{}", digest.to_string().repeat(64))), ..asset(name) };
        let others = ["jq-linux-mips64r6el", "jq-linux-ppc64el", "jq-1.8.2.tar.gz"].map(|name| file(name, 'c'));
        let mut files = [vec![file("jq-linux64", 'a'), file("jq-linux-amd64", 'a')], others.to_vec()].concat();
        let (best, list, needs) = select(&own_names(&app), &files, host);
        assert_eq!((best.unwrap().name.as_str(), list.len(), needs), ("jq-linux-amd64", 3, false));
        files[0] = file("jq-linux64", 'b');
        assert!(select(&own_names(&app), &files, host).2);
    }

    #[test]
    fn a_new_install_prefers_files_that_need_no_rights() {
        let host = LinuxHost { arch: "x86_64", form: InstalledForm::Folder, musl_only: false, is_static: false };
        let pick = |files: &[&str], apt, wanted| {
            let assets: Vec<_> = files.iter().map(|f| ReleaseAsset { digest: None, ..asset(f) }).collect();
            select_new("Sample", &assets, host, apt, wanted).map(|c| (c.picked.name, c.form))
        };
        let all = ["Sample-1.2.AppImage", "sample_1.2_amd64.deb", "sample-1.2-linux-x64.tar.gz", "Sample-Setup.exe"];
        let some = |name: &str, form| Some((name.to_string(), form));
        assert_eq!(pick(&all, true, None), some(all[0], InstallForm::Portable));
        assert_eq!(pick(&all, true, Some(InstallForm::Deb)), some(all[1], InstallForm::Deb));
        assert_eq!(pick(&all[1..], true, None), some(all[2], InstallForm::Portable));
        assert_eq!(pick(&all[1..2], true, None), some(all[1], InstallForm::Deb));
        assert_eq!(pick(&all[1..2], false, None), None);
        assert_eq!(pick(&all[3..], true, None), None);
    }

    #[test]
    fn picks_the_same_form_for_this_cpu() {
        use InstalledForm::{AppImage, Deb, Folder, SingleFile};
        let desktop = [
            "Sample-1.2.0-arm64.AppImage", "Sample-1.2.0.AppImage", "sample_1.2.0_amd64.deb", "sample_1.2.0_arm64.deb", "sample-1.2.0.x86_64.rpm",
            "Sample-1.2.0-mac.zip", "Sample-1.2.0-arm64-mac.zip", "Sample-Setup-1.2.0.exe", "sample-1.2.0.tar.gz", "latest-linux.yml",
            "Sample-1.2.0.AppImage.blockmap",
        ];
        let rust = [
            "sample-1.2.0-aarch64-apple-darwin.tar.gz", "sample-1.2.0-aarch64-unknown-linux-gnu.tar.gz", "sample-1.2.0-arm-unknown-linux-gnueabihf.tar.gz",
            "sample-1.2.0-i686-unknown-linux-gnu.tar.gz", "sample-1.2.0-x86_64-apple-darwin.tar.gz", "sample-1.2.0-x86_64-pc-windows-msvc.zip",
            "sample-1.2.0-x86_64-unknown-linux-gnu.tar.gz", "sample-1.2.0-x86_64-unknown-linux-musl.tar.gz", "sample-1.2.0-x86_64-unknown-linux-gnu.tar.gz.sha256",
        ];
        let go = [
            "sample_Darwin_x86_64.tar.gz", "sample_Linux_arm64.tar.gz", "sample_Linux_i386.tar.gz", "sample_Linux_x86_64.tar.gz", "sample_Linux_x86_64.tar.xz",
            "sample-linux-amd64", "sample-linux-arm64", "sample-windows-amd64.exe", "sample_checksums.txt",
        ];
        for (form, arch, files, expected) in [
            (AppImage, "x86_64", &desktop[..], "Sample-1.2.0.AppImage"),
            (AppImage, "aarch64", &desktop, "Sample-1.2.0-arm64.AppImage"),
            (Deb, "x86_64", &desktop, "sample_1.2.0_amd64.deb"),
            (Deb, "aarch64", &desktop, "sample_1.2.0_arm64.deb"),
            (Folder, "x86_64", &rust, "sample-1.2.0-x86_64-unknown-linux-gnu.tar.gz"),
            (Folder, "aarch64", &rust, "sample-1.2.0-aarch64-unknown-linux-gnu.tar.gz"),
            (SingleFile, "x86_64", &go, "sample-linux-amd64"),
            (SingleFile, "aarch64", &go, "sample-linux-arm64"),
            (Folder, "x86_64", &go, "sample_Linux_x86_64.tar.gz"),
        ] {
            assert_eq!(pick("Sample", form, arch, files), (Some(expected.into()), false), "{form:?} {arch}");
        }
    }

    /// `arm-64`를 32비트 ARM으로 읽지 않는다.
    #[test]
    fn reads_a_cpu_name_split_by_a_hyphen() {
        use InstalledForm::{AppImage, Deb, Folder};
        let files = [
            "LocalSend-1.19.1-linux-arm-64.deb", "LocalSend-1.19.1-linux-arm-64.tar.gz", "LocalSend-1.19.1-linux-x86-64.AppImage", "LocalSend-1.19.1-linux-x86-64.deb",
            "LocalSend-1.19.1-linux-x86-64.tar.gz", "LocalSend-1.19.1-windows-arm-64.zip", "LocalSend-1.19.1-windows-x86-64.zip",
        ];
        for (form, arch, expected) in [
            (Deb, "aarch64", Some(files[0])), (Folder, "aarch64", Some(files[1])), (AppImage, "aarch64", None), (AppImage, "x86_64", Some(files[2])),
            (Deb, "x86_64", Some(files[3])), (Folder, "x86_64", Some(files[4])), (Folder, "arm", None),
        ] {
            assert_eq!(pick("LocalSend", form, arch, &files), (expected.map(String::from), false), "{form:?} {arch}");
        }
    }

    #[test]
    fn asks_instead_of_guessing() {
        use InstalledForm::{AppImage, Folder, SingleFile};
        // CPU가 적혀 있지 않은 파일은 ARM64 PC에서 확신할 수 없다.
        assert_eq!(pick("Sample", AppImage, "aarch64", &["Sample-1.2.AppImage"]), (Some("Sample-1.2.AppImage".into()), true));
        // 소스 압축일 수 있는 이름
        assert_eq!(pick("Sample", Folder, "x86_64", &["sample-1.2.tar.gz"]), (Some("sample-1.2.tar.gz".into()), true));
        // 이름과 형식이 같은 다른 도구
        assert!(pick("Sample", SingleFile, "x86_64", &["sample-cli-linux-x64", "sample-gui-linux-x64"]).1);
        assert_eq!(
            pick("Sample", Folder, "x86_64", &["other-linux-x64.tar.gz", "sample-linux-x64.tar.gz"]),
            (Some("sample-linux-x64.tar.gz".into()), false)
        );
        // 다른 CPU용, 다른 운영체제용, rpm만 있으면 고르지 않는다.
        for files in [["sample-linux-arm64.tar.gz"], ["sample-darwin-x64.tar.gz"], ["sample-1.2.x86_64.rpm"], ["sample-linux-riscv64.tar.gz"]] {
            assert_eq!(pick("Sample", Folder, "x86_64", &files), (None, false), "{files:?}");
        }
        assert!(has_only_unsupported(&[asset("sample-1.2.x86_64.rpm")], "x86_64"));
        assert!(!has_only_unsupported(&[asset("sample-1.2.exe")], "x86_64"));
    }

    #[test]
    fn follows_the_c_library_of_the_installed_file() {
        let app = dummy_app(vec![SourceKind::Portable]);
        let assets = [asset("demo-x86_64-linux-gnu.tar.gz"), asset("demo-x86_64-linux-musl.tar.gz")];
        let best = |musl_only, is_static| {
            let host = LinuxHost { arch: "x86_64", form: InstalledForm::Folder, musl_only, is_static };
            let (best, _, needs) = select(&own_names(&app), &assets, host);
            assert!(!needs);
            best.unwrap().name
        };
        assert_eq!(best(false, false), assets[0].name);
        assert_eq!(best(false, true), assets[1].name);
        assert_eq!(best(true, false), assets[1].name);
        // glibc PC에서도 musl 파일만 있으면 쓸 수 있다.
        let host = LinuxHost { arch: "x86_64", form: InstalledForm::Folder, musl_only: false, is_static: false };
        assert_eq!(select(&own_names(&app), &assets[1..], host).0.unwrap().name, assets[1].name);
    }
}
