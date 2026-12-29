//! @file tests.rs
//! @brief 찾기 목록 시험(이 PC 안의 가짜 서버만 사용)

use super::*;
use crate::testing::serve;
use serde_json::json;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

fn entry(id: u64, repo: &str) -> serde_json::Value {
    json!({"repo_id": id, "repo": repo, "name": repo.split('/').next_back(), "description": "A tool", "blurbs": {"en": "Edits text", "ko": "글 편집"},
        "category": "developer", "kind": "app", "stars": id, "created_at": "2020-01-01T00:00:00Z", "latest_tag": "v1", "latest_published_at": "2026-01-01T00:00:00Z",
        "platforms": ["windows-x64", "linux-x64", "haiku-x64"], "forms": ["portable", "flatpak"], "has_digest": true, "localized_readmes": {}})
}

fn catalog(generated_at: DateTime<Utc>, entries: Vec<serde_json::Value>) -> serde_json::Value {
    json!({"schema_version": "1", "generated_at": generated_at.to_rfc3339(), "expires_at": (generated_at + Duration::days(7)).to_rfc3339(),
        "feeds": {"trending": [2, 1], "new_releases": [], "popular": [1]}, "removed": [], "entries": entries})
}

/// 요청할 때마다 `bodies`를 차례로 돌려주고, 끝나면 404로 답하는 서버
async fn server(bodies: Vec<serde_json::Value>) -> (String, Arc<AtomicUsize>) {
    let hits = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&hits);
    let url = serve(move |_| bodies.get(count.fetch_add(1, Ordering::Relaxed)).map_or((404, vec![]), |body| (200, body.to_string().into_bytes()))).await;
    (url, hits)
}

fn app(name: &str, repo: &str, repo_id: Option<u64>) -> AppEntry {
    let (owner, name_of_repo) = split_full_name(repo).unwrap();
    let mut app = crate::detect::merge::new_entry(name, format!("portable:{name}"), crate::model::SourceKind::Portable);
    app.github = Some(crate::detect::merge::make_link(owner, name_of_repo, crate::model::LinkEvidence::UserManual));
    app.github.as_mut().unwrap().repo_id = repo_id;
    app
}

#[test]
fn the_bundled_list_is_complete() {
    let found = Catalog::bundled();
    let ids: HashSet<u64> = found.entries.iter().map(|e| e.repo_id).collect();
    assert!(found.entries.len() >= 24 && ids.len() == found.entries.len());
    assert!([&found.feeds.new_releases, &found.feeds.popular].iter().all(|feed| !feed.is_empty()));
    assert!([&found.feeds.trending, &found.feeds.new_releases, &found.feeds.popular].into_iter().flatten().all(|id| ids.contains(id)));
    for e in &found.entries {
        assert!(["en", "ko", "ja"].iter().all(|lang| e.blurbs.get(*lang).is_some_and(|text| !text.is_empty())), "{}", e.repo);
        assert!(!e.platforms.is_empty() && !e.forms.is_empty() && e.category != Category::Other, "{}", e.repo);
        // 목록에 있다고 해서 안전하다고 확인한 것은 아니다.
        let said = e.blurbs.values().map(|t| t.to_lowercase()).collect::<String>();
        assert!(!["safe", "verified", "trusted", "안전", "검증", "安全", "検証"].iter().any(|word| said.contains(word)), "{}", e.repo);
    }
}

/// 하루에 한 번만 받고, 받지 못하면 가지고 있는 목록을 보여 준다.
#[tokio::test]
async fn downloads_once_a_day_and_falls_back_to_what_it_has() {
    let dir = tempfile::tempdir().unwrap();
    let paths = AppPaths::from_root(dir.path().join("data"));
    let now = Utc::now();
    let (url, hits) = server(vec![
        catalog(now, vec![entry(1, "acme/one")]),
        catalog(now + Duration::hours(1), vec![entry(1, "acme/one"), entry(2, "acme/two")]),
        catalog(now - Duration::hours(1), vec![entry(3, "acme/three")]),
        catalog(now + Duration::days(9), vec![entry(3, "acme/three")]),
    ])
    .await;
    let look = async |hours: i64, force: bool| open_with(&paths, force, Ok(url.clone()), now + Duration::hours(hours)).await.unwrap();
    let first = look(0, false).await;
    assert_eq!((first.source, first.entries.len(), first.refresh_error), (CatalogSource::Downloaded, 1, None));
    look(23, false).await;
    assert_eq!(hits.load(Ordering::Relaxed), 1, "하루 안에는 다시 받지 않는다.");
    assert_eq!(look(25, false).await.entries.len(), 2);

    // 더 오래된 목록, 앞선 날짜의 목록, 받지 못한 응답은 쓰지 않는다.
    for _ in 0..3 {
        let kept = look(26, true).await;
        assert_eq!((kept.entries.len(), kept.refresh_error_i18n.map(|m| m.code)), (2, Some(crate::message::MessageCode::CatalogRefreshFailed)));
    }
    assert_eq!(hits.load(Ordering::Relaxed), 5);
    let expired = look(24 * 8, false).await;
    assert_eq!((expired.is_expired, expired.entries.len()), (true, 2), "기간이 지나도 목록은 볼 수 있다.");
    look(24 * 8, false).await;
    assert_eq!(hits.load(Ordering::Relaxed), 6, "받지 못한 뒤에는 바로 다시 시도하지 않는다.");

    let fresh = AppPaths::from_root(dir.path().join("fresh"));
    let bundled = open_with(&fresh, false, Ok(url), now).await.unwrap();
    assert_eq!((bundled.source, bundled.entries.len()), (CatalogSource::Bundled, Catalog::bundled().entries.len()));
}

#[test]
fn values_that_could_mislead_are_dropped() {
    let mut odd = entry(1, "acme/one");
    odd["localized_readmes"] = json!({"ko": "https://github.com/acme/one/blob/main/README.ko.md", "ja": "https://github.com/other/one/README.md", "en": "javascript:alert(1)"});
    odd["homepage"] = json!("http://plain.example");
    odd["category"] = json!("games");
    odd["name"] = json!("One\u{202e}\u{200b}");
    let bad = [entry(2, "acme/one/more"), entry(3, "../evil"), entry(1, "acme/again")];
    let read = Catalog::read(&catalog(Utc::now(), [vec![odd], bad.to_vec()].concat()).to_string()).unwrap();
    let [one] = read.entries.as_slice() else { panic!("{:?}", read.entries) };
    assert_eq!((one.name.as_str(), one.category, one.homepage.clone()), ("One", Category::Other, None));
    assert_eq!(one.localized_readmes.keys().collect::<Vec<_>>(), ["ko"]);
    assert_eq!((one.platforms.len(), one.forms.as_slice()), (2, &[PackageForm::Portable][..]));

    let newer = json!({"schema_version": "2", "entries": "changed"}).to_string();
    assert_eq!(Catalog::read(&newer).unwrap_err().code, crate::message::MessageCode::CatalogUnsupported);
    assert!(Catalog::read("<html>").is_err() && Catalog::read(&catalog(Utc::now(), vec![]).to_string()).is_err());
}

/// 되풀이된 값은 화면의 목록에서 키가 겹치고, 제어 문자는 터미널의 화면을 바꾼다.
#[test]
fn repeated_values_and_control_characters_are_dropped() {
    let mut one = entry(1, "acme/one");
    one["forms"] = json!(["portable", "installer", "portable", "flatpak"]);
    one["platforms"] = json!(["windows-x64", "windows-x64", "linux-x64"]);
    let mut list = catalog(Utc::now(), vec![one, entry(2, "acme/two")]);
    list["feeds"] = json!({"trending": [2, 1, 2], "new_releases": [1, 1], "popular": [2, 2, 1, 1]});
    let removed = |id: u64, repo: &str| json!({"repo_id": id, "repo": repo, "reason": "archived\u{1b}[31m"});
    list["removed"] = json!([removed(7, "acme/\u{1b}gone\u{7}"), removed(7, "acme/again"), removed(8, "acme/\u{1b}[2Jevil"), removed(9, "acme/x\ny"), removed(10, "plain")]);
    let read = Catalog::read(&list.to_string()).unwrap();
    assert_eq!(read.entries[0].forms, [PackageForm::Portable, PackageForm::Installer]);
    assert_eq!(read.entries[0].platforms, [Platform::WindowsX64, Platform::LinuxX64]);
    assert_eq!((read.feeds.trending, read.feeds.new_releases, read.feeds.popular), (vec![2, 1], vec![1], vec![2, 1]));
    assert_eq!(read.removed.iter().map(|r| (r.repo_id, r.repo.as_str(), r.reason.as_str())).collect::<Vec<_>>(), [(7, "acme/gone", "archived[31m")]);
}

/// 공개 목록은 언어별 README를 저장소 안의 경로로 적는다. 저장소 밖으로 나가는 값은 버린다.
#[test]
fn readme_paths_become_links_inside_the_repository() {
    for path in ["README.ja_JP.md", "README-ko.md", "docs/README_en.md", "docs/README-ko.md"] {
        assert_eq!(readme_url(path, "acme/one").unwrap(), format!("https://github.com/acme/one/blob/HEAD/{path}"));
    }
    let full = "https://github.com/acme/one/blob/main/docs/i18n/README.ko.md";
    assert_eq!(readme_url(full, "acme/one").as_deref(), Some(full));
    let bad = [
        "", ".", "..", "docs/", "docs/..", "../README.md", "docs/../README.md", "/README.md", "//evil.example/README.md", "a/README.md", "docs/a/README.md",
        "README.md?plain=1", "README.md#top", "README%2e.md", "README ko.md", "README\\ko.md", "javascript:alert(1)", "https://github.com/other/one/blob/main/README.md",
    ];
    for value in bad {
        assert_eq!(readme_url(value, "acme/one"), None, "{value}");
    }

    let mut listed = entry(1, "acme/one");
    listed["localized_readmes"] = json!({"ko": "README.ko.md", "ja": "docs/README-ja.md", "en": "../README.md"});
    let read = Catalog::read(&catalog(Utc::now(), vec![listed]).to_string()).unwrap();
    let links = read.entries[0].localized_readmes.iter().map(|(lang, url)| (lang.as_str(), url.as_str())).collect::<Vec<_>>();
    assert_eq!(links, [("ja", "https://github.com/acme/one/blob/HEAD/docs/README-ja.md"), ("ko", "https://github.com/acme/one/blob/HEAD/README.ko.md")]);
}

/// 공개 저장소의 실제 목록 파일을 읽어 버려지는 값이 없는지 확인한다. 파일은 `PATCHCRAB_TEST_CATALOG`로 지정한다.
#[test]
#[ignore = "PATCHCRAB_TEST_CATALOG에 지정한 목록 파일이 있어야 함"]
fn a_published_list_loses_nothing() {
    let text = std::fs::read_to_string(std::env::var("PATCHCRAB_TEST_CATALOG").unwrap()).unwrap();
    let raw: serde_json::Value = serde_json::from_str(&text).unwrap();
    let read = Catalog::read(&text).unwrap();
    let listed = raw["entries"].as_array().unwrap();
    assert_eq!(read.entries.len(), listed.len());
    let mut links = 0;
    for (entry, raw) in read.entries.iter().zip(listed) {
        let count = |key: &str| raw[key].as_array().map_or_else(|| raw[key].as_object().map_or(0, |map| map.len()), Vec::len);
        assert_eq!((entry.localized_readmes.len(), entry.platforms.len(), entry.forms.len()), (count("localized_readmes"), count("platforms"), count("forms")), "{}", entry.repo);
        assert!(entry.localized_readmes.values().all(|url| is_repo_url(url, &entry.repo)), "{}", entry.repo);
        assert_eq!(serde_json::to_value(entry.category).unwrap(), raw["category"], "{}", entry.repo);
        links += entry.localized_readmes.len();
    }
    println!("entries {}, localized READMEs {links}, removed {}", read.entries.len(), read.removed.len());
}

#[test]
fn installed_apps_are_matched_by_the_repo_number() {
    let now = Utc::now();
    let mut new_repo = entry(2, "acme/two");
    new_repo["created_at"] = json!((now - Duration::days(29)).to_rfc3339());
    let mut list = catalog(now, vec![entry(1, "acme/one"), new_repo, entry(3, "acme/three")]);
    list["removed"] = json!([{"repo_id": 9, "repo": "acme/gone", "reason": "Repository deleted", "removed_at": "2026-01-01T00:00:00Z"}]);
    let apps = [app("One", "acme/one", None), app("Two", "old/name", Some(2)), app("Three", "acme/three", Some(33)), app("Gone", "acme/gone", None)];
    let shown = view(Catalog::read(&list.to_string()).unwrap(), CatalogSource::Downloaded, &apps, now);
    let names: Vec<_> = shown.entries.iter().map(|i| i.installed.as_ref().map(|a| a.name.as_str())).collect();
    assert_eq!(names, [Some("One"), Some("Two"), None], "번호가 다르면 이름이 같아도 다른 저장소이다.");
    assert_eq!(shown.entries.iter().map(|i| i.is_new_repo).collect::<Vec<_>>(), [false, true, false]);
    assert_eq!((shown.removed_installed.len(), shown.removed_installed[0].app_name.as_str()), (1, "Gone"));

    let ids = |query: CatalogQuery| shown.clone().filtered(&query).entries.iter().map(|i| i.entry.repo_id).collect::<Vec<_>>();
    assert_eq!(ids(CatalogQuery::default()), [3, 2, 1]);
    assert_eq!(ids(CatalogQuery { feed: Some(Feed::Trending), ..Default::default() }), [2, 1]);
    assert_eq!(ids(CatalogQuery { text: Some("편집 ONE".into()), ..Default::default() }), [1]);
    assert!(ids(CatalogQuery { category: Some(Category::Media), ..Default::default() }).is_empty());
    assert_eq!(ids(CatalogQuery { platform: Some(PlatformFamily::Linux), ..Default::default() }).len(), 3);
    assert_eq!((blurb(&shown.entries[0].entry, "ko"), blurb(&shown.entries[0].entry, "ja")), ("글 편집", "Edits text"));
}
