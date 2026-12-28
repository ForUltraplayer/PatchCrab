//! @file winget_link.rs
//! @brief winget이 스스로 연결하지 못한 프로그램의 후보 ID 검색 · 확정 ID 대조

use crate::detect::pe_version;
use crate::detect::winget::{self, WingetRawEntry};
use crate::message::Message;
use crate::model::{AppEntry, SourceKind, WingetCandidate, WingetCandidateReport, WingetInfo, WingetMatch};
use crate::version::{self, VersionCompare};
use regex::Regex;
use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, LazyLock};
use tokio::sync::Semaphore;

/// winget을 8개 동시에 실행하면 일부가 빈 결과로 실패했다(24회 중 2회). 전체 목록 조회 2개와 겹치는 것을 감안한 값이다.
const WINGET_QUERY_CONCURRENCY: usize = 3;
/// 설치본과 대조할 후보 상한. 후보 하나에 조회 한 번(약 0.6초)이 든다.
const CANDIDATE_LIMIT: usize = 12;

static WINGET_ID_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[\p{L}\p{N}][\p{L}\p{N}_+\-]*(?:\.[\p{L}\p{N}_+\-]+)+$").unwrap());
static NUMERIC_VERSION_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[vV]?\d+\.").unwrap());

const EDITION_WORDS: [&str; 17] = [
    "alpha", "arm", "arm64", "beta", "canary", "dev", "development", "developer", "eap", "insider", "insiders",
    "nightly", "preview", "ptb", "rc", "unstable", "x86",
];

pub type WingetQueryResult = Result<Vec<WingetRawEntry>, Message>;

/// `게시자.이름` 형식의 winget 카탈로그 ID인지 확인한다. 명령 인자로 넘기기 전에 쓴다.
pub fn is_valid_package_id(raw: &str) -> bool {
    raw.len() <= 128 && WINGET_ID_RE.is_match(raw)
}

/// 레지스트리에는 있으나 winget이 스스로 연결하지 않은 프로그램만 ID를 확정할 수 있다.
pub fn is_linkable(app: &AppEntry) -> bool {
    // 연결을 끊은 스토어 프로그램은 winget이 알려 준 식별자로 대조할 수 있다.
    (app.sources.contains(&SourceKind::Registry) || app.winget_unlinked)
        && app.registry_arp_id.is_some()
        && app
            .winget
            .as_ref()
            .is_none_or(|w| w.package_id.is_empty() || w.confirmed_match.is_some())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WingetSearchRow {
    pub name: String,
    pub id: String,
    pub version: Option<String>,
}

/// `winget search` 표를 읽는다.
///
/// 열 머리는 화면 언어를 따르고 가장 긴 이름 뒤에는 공백이 하나만 있어, 열 위치 대신 ID 형식의 낱말을 기준으로 나눈다.
pub fn parse_search_table(output: &str) -> Vec<WingetSearchRow> {
    output
        .lines()
        .skip_while(|line| !line.trim_end().ends_with("-----"))
        .skip(1)
        .filter_map(|line| {
            let words: Vec<&str> = line.split_whitespace().collect();
            let at = words
                .iter()
                .rposition(|w| is_valid_package_id(w) && !NUMERIC_VERSION_RE.is_match(w))?;
            (at > 0).then(|| WingetSearchRow {
                name: words[..at].join(" "),
                id: words[at].to_string(),
                version: words.get(at + 1..).map(|v| v.join(" ")).filter(|v| !v.is_empty()),
            })
        })
        .collect()
}

/// 확정 ID 조회 결과가 이 설치본을 가리키는지 판정한다.
/// 조회 실패를 "설치되지 않음"으로 읽지 않는다.
pub fn match_installed(app: &AppEntry, package_id: &str, result: &WingetQueryResult) -> WingetInfo {
    let base = WingetInfo {
        package_id: package_id.to_string(),
        installed_version: None,
        available_version: None,
        source: Some("winget".to_string()),
        local_identifier: None,
        installed_scope: None,
        installer_category: None,
        confirmed_match: Some(WingetMatch::CheckFailed),
        lookup_failed: result.is_err(),
        ..Default::default()
    };
    let Ok(entries) = result else {
        return base;
    };
    let arp_id = app.registry_arp_id.as_deref().unwrap_or_default();
    let subkey = arp_id.rsplit('\\').next().unwrap_or_default();
    let same = |value: &Option<String>, expected: &str| {
        !expected.is_empty() && value.as_deref().is_some_and(|v| v.eq_ignore_ascii_case(expected))
    };
    let found = entries.iter().find(|w| {
        w.id.eq_ignore_ascii_case(package_id)
            && (same(&w.local_identifier, arp_id) || same(&w.product_code, subkey))
    });
    match found {
        Some(w) => WingetInfo {
            installed_version: w.version.clone(),
            available_version: w.available_version.clone(),
            source: w.upgrade_source.clone().or(base.source),
            local_identifier: w.local_identifier.clone(),
            installed_scope: w.installed_scope.clone(),
            installer_category: w.installer_category.clone(),
            installed_architecture: w.installed_architecture.clone(),
            // 이 결과 자체가 `--id --exact` 조회로 찾은 것이다.
            found_by_id: Some(true),
            confirmed_match: Some(WingetMatch::Matched),
            package_id: base.package_id,
            ..Default::default()
        },
        None => WingetInfo {
            confirmed_match: Some(WingetMatch::NotMatched),
            ..base
        },
    }
}

/// 확정한 ID들을 `--id --exact`로 조회한다. 실패한 조회는 한 번만 다시 시도한다.
pub async fn query_installed_ids(ids: BTreeSet<String>) -> HashMap<String, WingetQueryResult> {
    query_installed_ids_with(winget::resolve_winget_exe(), ids).await
}

/// 시험에서 실제 winget 대신 `exe`를 실행한다.
pub(crate) async fn query_installed_ids_with(exe: String, ids: BTreeSet<String>) -> HashMap<String, WingetQueryResult> {
    let sem = Arc::new(Semaphore::new(WINGET_QUERY_CONCURRENCY));
    let handles: Vec<_> = ids
        .into_iter()
        .map(|id| {
            let (sem, exe) = (Arc::clone(&sem), exe.clone());
            tokio::spawn(async move {
                let _permit = sem.acquire().await.expect("semaphore closed");
                let result = winget::query_installed_id_twice(&exe, &id, Some("winget")).await;
                (id, result)
            })
        })
        .collect();
    let mut results = HashMap::new();
    for handle in handles {
        if let Ok((id, result)) = handle.await {
            results.insert(id, result);
        }
    }
    results
}

/// 이름으로 후보를 찾고 각 후보를 설치본과 대조한다. 연결은 하지 않는다.
pub async fn find_candidates(app: &AppEntry) -> Result<WingetCandidateReport, Message> {
    let query = search_query(&app.name);
    let rows = parse_search_table(&winget::search_by_name(&query).await?);
    let (rows, unchecked) = rank_rows(&query, rows);
    let results = query_installed_ids(rows.iter().map(|r| r.id.clone()).collect()).await;
    let candidates = build_candidates(app, rows, &results);
    Ok(WingetCandidateReport { query, candidates, unchecked })
}

/// `Sample Editor 3.2.4 (x64)`처럼 붙은 버전과 괄호 설명을 뺀 검색어.
fn search_query(name: &str) -> String {
    let without_parens = name.split(" (").next().unwrap_or(name);
    pe_version::strip_version_from_name(without_parens)
}

fn is_other_edition(installed_name: &str, row: &WingetSearchRow) -> bool {
    let words = |text: &str| -> BTreeSet<String> {
        text.to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| EDITION_WORDS.contains(w))
            .map(str::to_string)
            .collect()
    };
    let installed = words(installed_name);
    words(&row.id).union(&words(&row.name)).any(|w| !installed.contains(w))
}

fn rank_rows(query: &str, rows: Vec<WingetSearchRow>) -> (Vec<WingetSearchRow>, usize) {
    let query = query.to_lowercase();
    let mut seen = BTreeSet::new();
    let mut rows: Vec<_> = rows
        .into_iter()
        .filter(|r| seen.insert(r.id.to_lowercase()))
        .collect();
    rows.sort_by_cached_key(|r| {
        let name = r.name.to_lowercase();
        let rank = if name == query {
            0
        } else if name.starts_with(&query) {
            1
        } else {
            2
        };
        (rank, name.chars().count())
    });
    let unchecked = rows.len().saturating_sub(CANDIDATE_LIMIT);
    rows.truncate(CANDIDATE_LIMIT);
    (rows, unchecked)
}

fn build_candidates(
    app: &AppEntry,
    rows: Vec<WingetSearchRow>,
    results: &HashMap<String, WingetQueryResult>,
) -> Vec<WingetCandidate> {
    let mut candidates: Vec<WingetCandidate> = rows
        .into_iter()
        .map(|row| {
            let info = results.get(&row.id).map(|r| match_installed(app, &row.id, r));
            let installed = info
                .as_ref()
                .and_then(|i| i.installed_version.clone())
                .or_else(|| app.installed_version_raw.clone());
            WingetCandidate {
                other_edition: is_other_edition(&app.name, &row),
                catalog_older: matches!(
                    (installed.as_deref(), row.version.as_deref()),
                    (Some(i), Some(c)) if version::compare_versions(i, c) == VersionCompare::Newer
                ),
                match_result: info
                    .as_ref()
                    .and_then(|i| i.confirmed_match)
                    .unwrap_or(WingetMatch::CheckFailed),
                available_version: info.and_then(|i| i.available_version),
                package_id: row.id,
                name: row.name,
                catalog_version: row.version,
            }
        })
        .collect();
    candidates.sort_by_key(|c| {
        let rank = match c.match_result {
            WingetMatch::Matched => 0,
            WingetMatch::CheckFailed => 1,
            WingetMatch::NotMatched => 2,
        };
        (rank, c.other_edition)
    });
    candidates
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detect::merge::merge_sources;
    use crate::detect::registry::RegistryRawEntry;
    use crate::model::{AppConfig, InstallerKind};

    fn installed(name: &str, version: &str, subkey: &str) -> AppEntry {
        let reg = RegistryRawEntry {
            arp_id: format!(r"ARP\Machine\X64\{subkey}"),
            subkey: subkey.into(),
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
        };
        merge_sources(vec![reg], vec![], vec![], &HashMap::new(), &AppConfig::default()).remove(0)
    }

    fn details(id: &str, local: &str, version: &str, available: Option<&str>) -> WingetRawEntry {
        WingetRawEntry {
            id: id.into(),
            name: "Sample Editor".into(),
            version: Some(version.into()),
            local_identifier: Some(local.into()),
            available_version: available.map(Into::into),
            ..WingetRawEntry::default()
        }
    }

    #[test]
    fn reads_search_rows_in_any_header_language() {
        let ko = "이름                 장치 ID               버전\n\
                  -------------------------------------------------\n\
                  Sample Editor        Acme.SampleEditor     3.2.8\n\
                  Paint.NET Viewer     Acme.PaintViewer.3    v4.6.7 Beta 2\n\
                  Plug-in for Sample G Other.Sample-Plug.G   4.0.6\n\
                  샘플 편집기          Acme.SampleKo         1.0\n";
        let rows = parse_search_table(ko);
        let got: Vec<_> = rows
            .iter()
            .map(|r| (r.name.as_str(), r.id.as_str(), r.version.as_deref().unwrap_or("")))
            .collect();
        assert_eq!(
            got,
            vec![
                ("Sample Editor", "Acme.SampleEditor", "3.2.8"),
                ("Paint.NET Viewer", "Acme.PaintViewer.3", "v4.6.7 Beta 2"),
                ("Plug-in for Sample G", "Other.Sample-Plug.G", "4.0.6"),
                ("샘플 편집기", "Acme.SampleKo", "1.0"),
            ]
        );
        assert!(parse_search_table("입력 조건과 일치하는 패키지를 찾을 수 없습니다.\n").is_empty());
    }

    #[test]
    fn separates_match_mismatch_and_failed_query() {
        let app = installed("Sample Editor 3.2.4", "3.2.4", "SampleEditor");
        let ok = match_installed(
            &app,
            "Acme.SampleEditor",
            &Ok(vec![details("Acme.SampleEditor", r"ARP\Machine\X64\SampleEditor", "3.2.4", Some("3.2.8"))]),
        );
        assert_eq!(ok.confirmed_match, Some(WingetMatch::Matched));
        assert_eq!(ok.available_version.as_deref(), Some("3.2.8"));

        // 같은 ID가 다른 설치본(다른 등록 키)을 가리키면 이 프로그램으로 보지 않는다.
        let other = match_installed(
            &app,
            "Acme.SampleEditor",
            &Ok(vec![details("Acme.SampleEditor", r"ARP\User\X64\OtherEditor", "9.0", Some("9.1"))]),
        );
        assert_eq!(other.confirmed_match, Some(WingetMatch::NotMatched));
        assert_eq!(other.available_version, None);

        let none = match_installed(&app, "Acme.SampleEditor", &Ok(vec![]));
        assert_eq!(none.confirmed_match, Some(WingetMatch::NotMatched));

        let failed = match_installed(&app, "Acme.SampleEditor", &Err(Message::external("timeout")));
        assert_eq!(failed.confirmed_match, Some(WingetMatch::CheckFailed));
    }

    #[test]
    fn ranks_exact_names_first_and_reports_unchecked_rows() {
        let row = |name: &str, id: &str| WingetSearchRow {
            name: name.into(),
            id: id.into(),
            version: Some("1.0".into()),
        };
        let mut rows = vec![row("Theme for Sample", "Other.Theme"), row("Sample Nightly", "Acme.Sample.Nightly")];
        rows.extend((0..12).map(|i| row("Extension of Sample pack", &format!("Pack.N{i}"))));
        rows.push(row("Sample", "Acme.Sample"));
        let (ranked, unchecked) = rank_rows("Sample", rows);
        assert_eq!(ranked[0].id, "Acme.Sample");
        assert_eq!(ranked[1].id, "Acme.Sample.Nightly");
        assert_eq!((ranked.len(), unchecked), (CANDIDATE_LIMIT, 3));
        assert_eq!(search_query("Sample Editor 3.2.4 (x64 en-US)"), "Sample Editor");
    }

    #[test]
    fn puts_the_matching_id_first_and_flags_older_catalog() {
        let app = installed("Sample Chat", "2.0.10", "SampleChat");
        let row = |id: &str, version: &str| WingetSearchRow {
            name: "Sample Chat".into(),
            id: id.into(),
            version: Some(version.into()),
        };
        let results = HashMap::from([
            ("Other.Chat".to_string(), Ok(vec![])),
            (
                "Acme.Chat".to_string(),
                Ok(vec![details("Acme.Chat", r"ARP\Machine\X64\SampleChat", "2.0.10", None)]),
            ),
        ]);
        let list = build_candidates(&app, vec![row("Other.Chat", "3.0"), row("Acme.Chat", "1.0.9")], &results);
        assert_eq!(list[0].package_id, "Acme.Chat");
        assert_eq!(list[0].match_result, WingetMatch::Matched);
        assert!(list[0].catalog_older);
        assert_eq!(list[1].match_result, WingetMatch::NotMatched);
        assert!(!list[1].catalog_older);
    }

    #[test]
    fn rejects_ids_that_are_not_catalog_ids() {
        assert!(is_valid_package_id("Acme.Sample-App.3"));
        for bad in ["", "Sample", "--id", "Acme.Sample;x", r"ARP\Machine\X64\Sample", "Acme. Sample"] {
            assert!(!is_valid_package_id(bad), "{bad}");
        }
    }

    #[test]
    fn puts_other_editions_after_the_stable_package() {
        let row = |name: &str, id: &str| WingetSearchRow {
            name: name.into(),
            id: id.into(),
            version: Some("2.0".into()),
        };
        let local = r"ARP\Machine\X64\Sample";
        let results: HashMap<_, _> = ["Acme.Sample.Beta", "Acme.Sample.arm64", "Acme.Sample"]
            .into_iter()
            .map(|id| (id.to_string(), Ok(vec![details(id, local, "1.0", Some("2.0"))])))
            .collect();
        let editions = |name: &str| -> Vec<(String, bool)> {
            let rows = vec![
                row("Sample Beta", "Acme.Sample.Beta"),
                row("Sample", "Acme.Sample.arm64"),
                row("Sample", "Acme.Sample"),
            ];
            build_candidates(&installed(name, "1.0", "Sample"), rows, &results)
                .into_iter()
                .map(|c| (c.package_id, c.other_edition))
                .collect()
        };
        assert_eq!(
            editions("Sample"),
            [("Acme.Sample".into(), false), ("Acme.Sample.Beta".into(), true), ("Acme.Sample.arm64".into(), true)]
        );
        // 시험판을 설치했으면 시험판 패키지가 맞다.
        assert_eq!(editions("Sample Beta")[0], ("Acme.Sample.Beta".into(), false));
    }
}
