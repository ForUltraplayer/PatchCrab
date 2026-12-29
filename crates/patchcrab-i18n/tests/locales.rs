//! @file locales.rs
//! @brief 언어 파일의 키 · 자리표시 일치, 코드 값의 문장 유무, 화면과 CLI 코드에 남은 한국어 문장 검사

use patchcrab_core::message::MessageCode;
use patchcrab_core::model::*;
use patchcrab_core::update::backup::HistoryOutcome;
use patchcrab_core::catalog::{Category, PackageForm};
use patchcrab_core::msg;
use patchcrab_core::releases::Relation;
use patchcrab_core::update::runner::{NotRunReason, UpdateMethod, VerificationKind};
use patchcrab_core::uninstall::{AutostartKind, UninstallMethod};
use patchcrab_i18n::{Entry, Lang, message};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

const LANGS: [&str; Lang::ALL.len()] = {
    let mut codes = [""; Lang::ALL.len()];
    let mut i = 0;
    while i < codes.len() {
        codes[i] = Lang::ALL[i].code();
        i += 1;
    }
    codes
};

type Catalog = BTreeMap<String, Entry>;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn load(lang: &str, files: &[&str]) -> Catalog {
    files
        .iter()
        .flat_map(|file| {
            let path = root().join("locales").join(lang).join(format!("{file}.json"));
            serde_json::from_str::<Catalog>(&std::fs::read_to_string(&path).unwrap())
                .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
        })
        .collect()
}

fn texts(entry: &Entry) -> Vec<&str> {
    match entry {
        Entry::Text(text) => vec![text],
        Entry::Plural { one, other, .. } => vec![one, other],
    }
}

/// 제품 이름 `{app}`은 어느 문장에나 쓸 수 있으므로 비교에서 뺀다.
fn placeholders(text: &str) -> BTreeSet<&str> {
    text.split('{')
        .skip(1)
        .filter_map(|part| part.split_once('}'))
        .map(|(name, _)| name)
        .filter(|name| *name != "app")
        .collect()
}

fn has_hangul(text: &str) -> bool {
    text.chars().any(|c| matches!(c, '가'..='힣' | 'ㄱ'..='ㅣ' | '\u{1100}'..='\u{11ff}'))
}

#[test]
fn three_languages_have_the_same_keys() {
    for file in ["shared", "cli", "ui", "linux"] {
        let ko = load("ko", &[file]).into_keys().collect::<BTreeSet<_>>();
        for lang in LANGS.into_iter().filter(|lang| *lang != "ko") {
            let other = load(lang, &[file]).into_keys().collect::<BTreeSet<_>>();
            let missing = ko.difference(&other).collect::<Vec<_>>();
            let extra = other.difference(&ko).collect::<Vec<_>>();
            assert!(missing.is_empty() && extra.is_empty(), "{lang}/{file}: 빠짐 {missing:?}, 남음 {extra:?}");
        }
    }
}

#[test]
fn texts_are_filled_and_use_the_same_placeholders() {
    let mut problems = Vec::new();
    for file in ["shared", "cli", "ui", "linux"] {
        let ko = load("ko", &[file]);
        for lang in LANGS {
            for (key, entry) in load(lang, &[file]) {
                let used = texts(&entry).into_iter().flat_map(placeholders).collect::<BTreeSet<_>>();
                let expected = texts(&ko[&key]).into_iter().flat_map(placeholders).collect::<BTreeSet<_>>();
                if used != expected {
                    problems.push(format!("{lang}/{file} {key}: 자리표시 {used:?} != {expected:?}"));
                }
                for text in texts(&entry) {
                    if text.trim().is_empty() {
                        problems.push(format!("{lang}/{file} {key}: 빈 값"));
                    }
                    // 언어 선택 칸에서는 언어 이름을 그 언어로 적는다.
                    if lang != "ko" && key != "language.ko" && has_hangul(text) {
                        problems.push(format!("{lang}/{file} {key}: 한국어가 남음 {text}"));
                    }
                }
                if let Entry::Plural { by, .. } = &entry {
                    let by = by.as_deref().unwrap_or("count");
                    if !expected.contains(by) {
                        problems.push(format!("{lang}/{file} {key}: 단수 · 복수 기준 {by}이 문장에 없음"));
                    }
                }
            }
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// Linux 화면과 CLI에 나오지 않는 문장의 키. winget으로 관리하는 프로그램이나 Windows 설치 파일이 있을 때만 쓴다.
const WINDOWS_ONLY_KEYS: &[&str] = &[
    "winget", "msi", "exe_", "over_", "scope", "admin", "elevation", "installer", "catalog", "pin", "both", "run_key", "generic_windows",
    "com_init", "windows_asset", "only_archives", "failed_but_installed", "behavior.deny", "badge.not_found", "block.not_found", "upgrade_denied",
    "service_stop_failed", "service_not_restored", "windows_upgrade_tool", "wait_prompt", "windows_prompt", "prompt_cancelled",
    "close.service", "blocking_service", "slow_hint", "uninstaller_missing",
];

/// 덮어쓴 뒤에도 Windows에서만 쓰는 말이 남은 문장이 없어야 한다.
#[test]
fn linux_texts_do_not_mention_windows_tools() {
    for lang in LANGS {
        for files in [&["shared", "cli"][..], &["shared", "ui"]] {
            let base = load(lang, files);
            let linux = load(lang, &["linux"]);
            let known = load(lang, &["shared", "cli", "ui"]);
            for (key, entry) in &linux {
                let (own, original) = (texts(entry), texts(&known[key]));
                let expected: BTreeSet<_> = original.iter().flat_map(|t| placeholders(t)).collect();
                assert!(own.iter().flat_map(|t| placeholders(t)).all(|p| expected.contains(p)), "{lang} {key}");
            }
            let problems: Vec<_> = base
                .into_iter()
                .filter(|(key, _)| !WINDOWS_ONLY_KEYS.iter().any(|part| key.contains(part)))
                .map(|(key, entry)| (linux.get(&key).cloned().unwrap_or(entry), key))
                .filter(|(entry, _)| {
                    // 영어의 `windows`(창)와 섞이지 않게 대소문자를 구분한다.
                    let words = ["winget", "Windows", "레지스트리", "registry entry", ".exe", "File Explorer"];
                    texts(entry).iter().any(|text| words.iter().any(|word| text.contains(word)))
                })
                .map(|(entry, key)| format!("{lang} {key}: {:?}", texts(&entry)))
                .collect();
            assert!(problems.is_empty(), "{}", problems.join("\n"));
        }
    }
}

/// `linux.json`은 화면과 CLI에 함께 적용되므로, 두 곳에서 뜻이 다른 키를 덮어쓰면 한쪽에 엉뚱한 문장이 나온다.
#[test]
fn linux_texts_override_only_keys_with_one_meaning() {
    let filled = |entry: &Entry| texts(entry).into_iter().flat_map(placeholders).map(str::to_string).collect::<BTreeSet<_>>();
    let (screen, cli) = (load("ko", &["ui"]), load("ko", &["cli"]));
    let problems = load("ko", &["linux"])
        .into_iter()
        .filter_map(|(key, entry)| Some((filled(&entry), screen.get(&key)?, cli.get(&key)?, key)))
        .filter(|(own, screen, cli, _)| !own.is_subset(&filled(screen)) || !own.is_subset(&filled(cli)))
        .map(|(.., key)| key)
        .collect::<Vec<_>>();
    assert!(problems.is_empty(), "화면과 CLI에서 뜻이 다른 키: {problems:?}");
}

/// `docs/glossary.md`의 "쓰지 않는 말". 다른 낱말의 일부로 걸리지 않는 형태만 넣는다.
const RETIRED_TERMS: [&str; 23] = [
    "새로 확인", "업데이트 구분", "새로 나옴", "덮어쓰지 않음", "출처를 찾지 않음", "출처 검색 제외", "설치 버전",
    "현재 버전", "설치본", "막힌", "사용자 범위", "인벤토리", "캐시", "포터블", "재부팅", "호출 한도", "유력 후보",
    "유력 저장소", "별 수", "Downloads", "업그레이드", "실제 공격에 쓰임", "사용자가 ",
];

#[test]
fn korean_texts_do_not_use_retired_terms_or_varying_particles() {
    let in_files = ["shared", "cli", "ui", "linux"]
        .into_iter()
        .flat_map(|file| load("ko", &[file]).into_iter().map(move |(key, entry)| (format!("{file}: {key}"), entry)))
        .flat_map(|(key, entry)| texts(&entry).into_iter().map(|t| (key.clone(), t.to_string())).collect::<Vec<_>>());
    let in_code = MessageCode::ALL
        .iter()
        .map(|code| (format!("message.rs: {}", code.as_str()), code.compat_template().to_string()));
    let problems = in_files
        .chain(in_code)
        .filter(|(_, text)| {
            RETIRED_TERMS.iter().any(|term| text.contains(term))
                // 받침에 따라 달라지는 조사는 바뀌는 값 바로 뒤에 쓰지 않는다.
                || ["{app}", "{manager}"].iter().any(|slot| {
                    text.split(slot).skip(1).any(|rest| rest.starts_with(['이', '가', '은', '는', '을', '를']))
                })
        })
        .map(|(key, text)| format!("{key}: {text}"))
        .collect::<Vec<_>>();
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// 언어별로 쓰지 않는 말. 제품 이름은 `{app}`으로만 쓴다.
#[test]
fn texts_use_the_app_placeholder_and_glossary_terms() {
    let banned = [
        ("ko", &["PatchCrab", "단추"][..]),
        ("en", &["PatchCrab", "’", "cancelled", "digest"]),
        ("ja", &["PatchCrab", "Downloads", "受信ファイル", "連携", "ユーザー単位", "インストール済みのバージョン", "digest"]),
    ];
    let problems = banned
        .iter()
        .flat_map(|(lang, words)| {
            ["shared", "cli", "ui", "linux"].into_iter().flat_map(move |file| {
                load(lang, &[file])
                    .into_iter()
                    // 자리표시의 이름은 화면에 나오지 않는다.
                    .filter(move |(key, entry)| key != "app_name" && texts(entry).iter().any(|t| words.iter().any(|w| t.replace("{cancelled}", "").contains(w))))
                    .map(move |(key, _)| format!("{lang}/{file}: {key}"))
            })
        })
        .collect::<Vec<_>>();
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// 화면에는 옵션을 넣을 곳이 없으므로 다음 조치에 CLI 옵션을 적지 않는다.
#[test]
fn screen_next_steps_do_not_mention_cli_options() {
    // `sudo dpkg --configure -a`처럼 직접 실행할 명령은 화면에도 나온다.
    let options = ["--allow", "--asset", "--stop-services", "--overwrite-modified"];
    for lang in LANGS {
        let problems = load(lang, &["shared", "ui"])
            .into_iter()
            .chain(load(lang, &["linux"]))
            .filter(|(key, entry)| key.starts_with("core.next_") && texts(entry).iter().any(|t| options.iter().any(|option| t.contains(option))))
            .map(|(key, _)| key)
            .collect::<Vec<_>>();
        assert!(problems.is_empty(), "{lang}: {problems:?}");
    }
}

/// 변형을 빠뜨리면 컴파일되지 않는 목록.
macro_rules! all {
    ($ty:ident { $($name:ident),+ $(,)? }) => {{
        #[allow(dead_code)]
        fn exhaustive(value: $ty) {
            match value { $($ty::$name => (),)+ }
        }
        codes(&[$($ty::$name),+])
    }};
}

fn codes<T: Serialize>(values: &[T]) -> Vec<String> {
    values
        .iter()
        .map(|v| serde_json::to_value(v).unwrap().as_str().unwrap().to_string())
        .collect()
}

/// 값이 딸린 변형은 이름만 필요하므로 빠짐없는 `match`로 코드를 적는다.
fn origin_match_code(reason: &OriginMatchReason) -> &'static str {
    match reason {
        OriginMatchReason::ArchiveInnerExeAndVersion { .. } => "archive_inner_exe_and_version",
        OriginMatchReason::ArchiveInnerExe { .. } => "archive_inner_exe",
        OriginMatchReason::FolderNameExact { .. } => "folder_name_exact",
        OriginMatchReason::FileNameAndVersion { .. } => "file_name_and_version",
        OriginMatchReason::FileNameNormalized { .. } => "file_name_normalized",
    }
}

fn link_evidence_code(evidence: &LinkEvidence) -> &'static str {
    match evidence {
        LinkEvidence::UserManual => "user_manual",
        LinkEvidence::RegistryUrl { .. } => "registry_url",
        LinkEvidence::RegistryOwnerUrl { .. } => "registry_owner_url",
        LinkEvidence::ZoneIdentifier { .. } => "zone_identifier",
        LinkEvidence::DownloadsZoneIdentifier { .. } => "downloads_zone_identifier",
        LinkEvidence::AppImageUpdate { .. } => "app_image_update",
    }
}

#[test]
fn every_core_code_has_text_in_every_language() {
    let s = String::new;
    let origin_match = [
        OriginMatchReason::ArchiveInnerExeAndVersion { file_name: s(), inner_exe: s(), version: s() },
        OriginMatchReason::ArchiveInnerExe { file_name: s(), inner_exe: s() },
        OriginMatchReason::FolderNameExact { file_name: s(), folder_name: s() },
        OriginMatchReason::FileNameAndVersion { file_name: s(), version: s() },
        OriginMatchReason::FileNameNormalized { file_name: s() },
    ]
    .iter()
    .map(|r| {
        assert_eq!(serde_json::to_value(r).unwrap()["code"], origin_match_code(r));
        origin_match_code(r).to_string()
    })
    .collect::<Vec<_>>();
    let link_evidence = [
        LinkEvidence::UserManual,
        LinkEvidence::RegistryUrl { field: s(), url: s() },
        LinkEvidence::RegistryOwnerUrl { field: s(), url: s() },
        LinkEvidence::ZoneIdentifier { file_path: s(), url: s() },
        LinkEvidence::DownloadsZoneIdentifier { archive_path: s(), url: s() },
        LinkEvidence::AppImageUpdate { file_path: s(), url: s() },
    ]
    .iter()
    .map(|e| {
        assert_eq!(serde_json::to_value(e).unwrap()["kind"], link_evidence_code(e));
        link_evidence_code(e).to_string()
    })
    .collect::<Vec<_>>();
    let no_information = all!(NoInformationReason { NotCovered, NoData, Failed, Pending });
    let severity = all!(Severity { Unknown, Low, Medium, High, Critical });
    let package_manager = all!(PackageManager { Npm, Uv });
    let command_unavailable = all!(CommandUnavailable { CustomInstallOptions, UnsafeText });
    // `package_not_public`은 설치 출처 판정(`package_origin`)의 문장을 쓴다.
    let status_code = all!(StatusCode {
        SecurityFixNoWait,
        PackageUpdateAvailable,
        PackageRecent,
        PackageUpToDate,
        PackageNotPublic,
        PackageNotChecked,
        PackageCheckFailed,
        PackageVersionUnreadable,
    })
    .into_iter()
    .filter(|code| code != "package_not_public")
    .collect::<Vec<_>>();

    // 화면과 CLI가 함께 쓰는 묶음
    let shared = [
        ("pin_state", all!(PinState { Current, UpdateAvailable, SecurityFix, Mismatch })),
        ("category", all!(Category { Productivity, Developer, Media, Utilities, System, Network, Security, Other })),
        // 이 버전이 모르는 형식은 목록을 읽을 때 뺀다.
        ("package_form", codes(&[PackageForm::Installer, PackageForm::Portable, PackageForm::AppImage, PackageForm::Deb])),
        ("relation", all!(Relation { Older, Installed, Newer })),
        ("status", all!(AppStatus { Outdated, Recent, NeedsCheck, UpToDate, Untracked, Ignored })),
        ("status_code", status_code),
        ("management", all!(ManagementChannel { Github, Winget, Both, Unmanaged, Npm, Uv, Apt, Flatpak, Snap })),
        ("management", package_manager.clone()),
        ("registry", package_manager),
        ("severity", severity),
        ("security.no_information", no_information),
        ("security_source", all!(SecuritySource { NpmAdvisory, Pypi, GithubAdvisory, CisaKev, Nvd })),
        ("lookup_status", all!(LookupStatus { Found, NoData, Failed, Pending })),
        (
            "lookup_error",
            all!(LookupError {
                Network,
                Timeout,
                RateLimited,
                HttpError,
                NotFound,
                InvalidResponse,
                TooLarge,
            }),
        ),
        ("fix_state", all!(FixState { FixedByUpdate, NotFixedByUpdate, Unknown })),
        ("applicability", all!(Applicability { Affected, NeedsCheck })),
        (
            "needs_check",
            all!(NeedsCheckReason {
                RangeUnreadable,
                InstalledVersionUnreadable,
                OtherPackage,
                NoVersionData,
            }),
        ),
        (
            "package_origin",
            all!(PackageOrigin {
                PublicRegistry,
                Unconfirmed,
                Git,
                LocalPath,
                DirectUrl,
                OtherIndex,
                VersionNotFound,
                Unreadable,
            }),
        ),
        ("tool_scan_error", all!(ToolScanErrorCode { CommandFailed, Timeout, InvalidOutput })),
        ("exclusion", all!(UnknownOriginExclusion { Game, Driver, SystemComponent, HiddenByUser })),
        ("signature", all!(SignatureStatus { Valid, Unsigned, Unchecked })),
        (
            "signature_reason",
            all!(SignatureReasonCode {
                NoExecutable,
                FileMissing,
                SignatureNotValid,
                VerifyError,
                UnsupportedPlatform,
            }),
        ),
        (
            "origin_evidence",
            all!(OriginEvidenceCode {
                UserManual,
                RegistryUrl,
                RegistryOwnerUrl,
                ZoneIdentifier,
                DownloadsZoneIdentifier,
                AppImageUpdate,
                WingetPackage,
                SiteZoneIdentifier,
                SiteRegistryUrl,
                OriginRecordCandidate,
                NpmGlobalFolder,
                UvToolReceipt,
                SystemPackage,
                None,
            }),
        ),
        ("origin_evidence", link_evidence),
        ("origin_match", origin_match),
        ("method", all!(UpdateMethod { Winget, GithubInstaller, GithubPortable, Npm, Uv, Apt, Flatpak, Snap, GithubDeb })),
        (
            "outcome",
            all!(HistoryOutcome {
                Succeeded,
                RebootRequired,
                UserCancelled,
                NeedsVerification,
                Failed,
                RolledBack,
                Uninstalled,
            }),
        ),
        ("verification", all!(VerificationKind { GithubDigest, ChecksumFile, None })),
        ("not_run", all!(NotRunReason { Stopped, Cancelled, NetworkLost })),
        ("install_scope", all!(InstallScope { Machine, User, Unknown })),
        ("scope_source", all!(ScopeSource { UninstallEntry, Winget, FileLocation, SystemPackage })),
        ("winget_match", all!(WingetMatch { Matched, NotMatched, CheckFailed })),
        ("version_evidence", vec!["release_digest".to_string()]),
        ("received_reason", all!(ReceivedReason { Installer, SameRepo, SameProduct, SameReleaseFile })),
        ("uninstall_method", all!(UninstallMethod { Registered, Msi, Winget, RecycleBin, ToolCommand, Apt, Flatpak, Snap })),
        ("autostart", all!(AutostartKind { RunKey, StartupFolder, ScheduledTask, Service })),
        ("core", codes(MessageCode::ALL)),
    ];
    let cli_only = [
        ("register", all!(RegisterOutcome { Registered, AlreadyExists })),
        ("package.no_command", command_unavailable.clone()),
        // 나머지 두 단계는 심각도를 함께 넣는 `security.vulnerable`과 `security.no_information`을 쓴다.
        (
            "security",
            all!(SecurityLevel {
                KnownExploited,
                Vulnerable,
                MakerStatedFix,
                AdvisoryNeedsCheck,
                NoInformation,
            })
            .into_iter()
            .filter(|code| code != "no_information")
            .collect(),
        ),
    ];
    let ui_only = [("command.unavailable", command_unavailable)];

    let mut missing = Vec::new();
    for lang in LANGS {
        for (file, own) in [("cli", &cli_only[..]), ("ui", &ui_only[..])] {
            let catalog = load(lang, &["shared", file]);
            missing.extend(
                shared
                    .iter()
                    .chain(own)
                    .flat_map(|(group, codes)| codes.iter().map(move |code| format!("{group}.{code}")))
                    .filter(|key| !catalog.contains_key(key))
                    .map(|key| format!("{lang}/{file}: {key}")),
            );
        }
    }
    assert!(missing.is_empty(), "{}", missing.join("\n"));
}

/// 화면 문장이 쓰는 값은 핵심 코드가 실제로 넘기는 값이어야 한다. 호환 문장의 자리표시가 그 목록이다.
#[test]
fn core_texts_use_only_params_the_core_sends() {
    let ko = load("ko", &["shared"]);
    let problems = MessageCode::ALL
        .iter()
        .flat_map(|code| {
            let sent = placeholders(code.compat_template());
            let key = format!("core.{}", code.as_str());
            texts(&ko[&key])
                .into_iter()
                .flat_map(placeholders)
                // 이 코드는 기존 JSON 문장에 없던 계획 ID를 함께 넘긴다.
                .filter(|name| !sent.contains(name) && (key.as_str(), *name) != ("core.cli_plan_mismatch", "plan_id"))
                .map(|name| format!("{key}: {{{name}}}"))
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// 명령이 아무것도 출력하지 않고 실패했을 때 쓰는 문장에는 빈 괄호가 없어야 한다.
#[test]
fn a_failed_step_without_output_has_no_empty_parentheses() {
    let step = msg!(BackgroundStepExitOnly, command = "schtasks /Query", code = "1");
    for (lang, expected) in [
        (Lang::En, "Couldn't check the schedule: schtasks /Query failed with exit code 1"),
        (Lang::Ja, "スケジュールを確認できませんでした: schtasks /Query 終了コード 1"),
        (Lang::Ko, "예약 작업을 확인하지 못했습니다: schtasks /Query 종료 코드 1"),
    ] {
        assert_eq!(message(lang, &msg!(BackgroundQueryFailed, detail = step.clone())), expected);
    }
}

/// 주석을 지운다. 문자열 안의 `//`와 `/*`는 주석이 아니다.
fn strip_comments(source: &str, rust: bool) -> String {
    let c = source.chars().collect::<Vec<_>>();
    let at = |i: usize| c.get(i).copied().unwrap_or('\0');
    let mut out = String::new();
    let mut i = 0;
    while i < c.len() {
        // 원시 문자열 r"..." · r#"..."#
        let hashes = c[i..].iter().skip(1).take_while(|ch| **ch == '#').count();
        let raw = rust
            && c[i] == 'r'
            && at(i + 1 + hashes) == '"'
            && (i == 0 || !(at(i - 1).is_alphanumeric() || at(i - 1) == '_'));
        // Rust의 '는 글자 하나일 때만 따옴표이고 나머지는 수명 표기이다.
        let quoted = c[i] == '"'
            || (!rust && matches!(c[i], '\'' | '`'))
            || (rust && c[i] == '\'' && (at(i + 1) == '\\' || at(i + 2) == '\''));
        if raw {
            let end = format!("\"{}", "#".repeat(hashes)).chars().collect::<Vec<_>>();
            let body = i + 2 + hashes;
            let close = (body..c.len()).find(|j| c[*j..].starts_with(&end)).unwrap_or(c.len());
            out.extend(&c[i..close]);
            i = close + end.len();
        } else if quoted {
            let quote = c[i];
            out.push(quote);
            i += 1;
            while i < c.len() && c[i] != quote && (rust || quote == '`' || c[i] != '\n') {
                let step = if c[i] == '\\' { 2 } else { 1 };
                out.extend(&c[i..(i + step).min(c.len())]);
                i += step;
            }
            out.push(quote);
            i += 1;
        } else if c[i] == '/' && at(i + 1) == '/' && (rust || i == 0 || at(i - 1).is_whitespace()) {
            i = (i..c.len()).find(|j| c[*j] == '\n').unwrap_or(c.len());
        } else if c[i] == '/' && at(i + 1) == '*' {
            let close = (i + 2..c.len()).find(|j| c[*j..].starts_with(&['*', '/'])).unwrap_or(c.len());
            out.extend(c[i..close.min(c.len())].iter().filter(|ch| **ch == '\n'));
            i = close + 2;
        } else {
            out.push(c[i]);
            i += 1;
        }
    }
    out
}

fn sources(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .flat_map(|path| if path.is_dir() { sources(&path) } else { vec![path] })
        .filter(|path| path.extension().is_some_and(|e| e == "rs" || e == "ts" || e == "tsx"))
        .collect()
}

/// 화면과 CLI의 소스에서 주석과 시험 코드를 뺀 내용
fn user_facing_sources() -> Vec<(PathBuf, String)> {
    let files = ["src", "src-tauri/src", "crates/patchcrab-cli/src", "crates/patchcrab-i18n/src"]
        .iter()
        .flat_map(|dir| sources(&root().join(dir)))
        .map(|path| {
            let rust = path.extension().is_some_and(|e| e == "rs");
            let source = strip_comments(&std::fs::read_to_string(&path).unwrap(), rust);
            let shipped = source.split("#[cfg(test)]").next().unwrap_or_default().to_string();
            (path, shipped)
        })
        .collect::<Vec<_>>();
    assert!(files.len() > 15, "소스를 찾지 못함: {}개", files.len());
    files
}

#[test]
fn no_korean_text_outside_locales() {
    let left = user_facing_sources()
        .iter()
        .flat_map(|(path, source)| {
            source
                .lines()
                .enumerate()
                .filter(|(_, line)| has_hangul(line))
                .map(|(i, line)| format!("{}:{} {}", path.display(), i + 1, line.trim()))
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    assert!(left.is_empty(), "번역을 거치지 않은 문장:\n{}", left.join("\n"));
}

#[test]
fn comment_stripper_keeps_strings_and_drops_comments() {
    let ts = "const a = \"https://x 문자열\"; // 주석\n/* 여러\n줄 */ <p>본문</p> `틀 ${a}`";
    let kept = strip_comments(ts, false);
    assert!(["문자열", "본문", "틀"].iter().all(|w| kept.contains(w)), "{kept}");
    assert!(["주석", "여러", "줄"].iter().all(|w| !kept.contains(w)), "{kept}");
    let rs = "fn f<'a>(c: char) { r#\"원시 \" // 안\"#; '\"'; \"끝\\\" // 안\" } /// 설명\n";
    let kept = strip_comments(rs, true);
    assert!(kept.contains("원시") && kept.contains("끝") && !kept.contains("설명"), "{kept}");
}

/// 쓰지 않는 키가 쌓이지 않도록, 코드에 이름이 있거나 코드 값으로 찾는 묶음에 든 키만 둔다.
#[test]
fn every_key_is_used_and_every_used_key_exists() {
    let files = user_facing_sources();
    let of = |ts: bool| {
        files
            .iter()
            .filter(|(path, _)| path.extension().is_some_and(|e| e == "rs") != ts)
            .map(|(_, source)| source.as_str())
            .collect::<Vec<_>>()
            .join("\n")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    };
    let (ts, rs) = (of(true), of(false));
    let group = |key: &str| key.rsplit_once('.').map_or(String::new(), |(g, _)| g.to_string());
    let in_ts = |key: &str| ts.contains(&format!("\"{key}\"")) || ts.contains(&format!("`{}.${{", group(key)));
    let in_rs = |key: &str| {
        rs.contains(&format!("\"{key}\"")) || rs.contains(&format!("lang, \"{}\"", group(key)))
    };
    // 핵심 코드의 문장과 도움말은 코드 값과 명령 이름으로 찾는다.
    let by_code = |key: &str| key.starts_with("core.") || key.starts_with("help.") || key == "app_name";
    let unused = [("ui", true, false), ("cli", false, true), ("shared", true, true)]
        .into_iter()
        .flat_map(|(file, screen, cli)| {
            load("ko", &[file])
                .into_keys()
                .filter(|key| !by_code(key) && !(screen && in_ts(key)) && !(cli && in_rs(key)))
                .map(|key| format!("{file}: {key}"))
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    assert!(unused.is_empty(), "쓰지 않는 키:\n{}", unused.join("\n"));

    // 화면 쪽은 tsc가 키 이름을 검사하므로 Rust 쪽만 확인한다.
    let cli = load("ko", &["shared", "cli"]);
    let absent = rs
        .split("tr!(")
        .skip(1)
        .filter_map(|rest| rest.split_once(',')?.1.trim_start().strip_prefix('"')?.split_once('"'))
        .map(|(key, _)| key)
        .filter(|key| !cli.contains_key(*key))
        .collect::<Vec<_>>();
    assert!(absent.is_empty(), "언어 파일에 없는 키: {absent:?}");
}

/// 언어를 더하거나 뺄 때 한 곳이라도 빠지면 그 언어를 고를 수 없거나 화면이 비므로 모두 `Lang`과 대조한다.
#[test]
fn every_place_supports_the_same_languages() {
    let codes = BTreeSet::from(LANGS.map(String::from));
    let folders = std::fs::read_dir(root().join("locales"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect::<BTreeSet<_>>();
    assert_eq!(folders, codes, "locales");

    let screen = std::fs::read_to_string(root().join("src/languages.ts")).unwrap();
    let list = screen.split_once("LANGUAGES = [").and_then(|(_, rest)| rest.split_once(']')).unwrap().0;
    let listed = list.split(',').map(|code| code.trim().trim_matches('"').to_string()).filter(|code| !code.is_empty());
    assert_eq!(listed.collect::<Vec<_>>(), LANGS, "src/languages.ts");

    // 설정에 적힌 언어를 알아보지 못하면 말없이 시스템 언어로 바뀐다.
    for lang in Lang::ALL {
        let setting: LanguageSetting = serde_json::from_value(lang.code().into()).unwrap();
        assert_ne!(setting, LanguageSetting::System, "{}", lang.code());
        assert_eq!(Lang::resolve(setting), lang);
        assert!(LANGS.iter().all(|shown| load(shown, &["ui"]).contains_key(&format!("language.{}", lang.code()))));
    }

    let tauri: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root().join("src-tauri/tauri.conf.json")).unwrap()).unwrap();
    let installer = tauri["bundle"]["windows"]["nsis"]["languages"].as_array().unwrap();
    // 설치 파일은 NSIS가 쓰는 이름으로 적는다. 언어를 더하면 여기에도 이름을 적는다.
    let nsis_names = LANGS.map(|code| match code {
        "ko" => "Korean",
        "en" => "English",
        "ja" => "Japanese",
        _ => panic!("no NSIS language name for {code}"),
    });
    assert_eq!(installer.iter().map(|name| name.as_str().unwrap()).collect::<BTreeSet<_>>(), BTreeSet::from(nsis_names), "tauri.conf.json");
}
