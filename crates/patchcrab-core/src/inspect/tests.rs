//! @file tests.rs
//! @brief 저장소 확인 시험(이 PC 안의 가짜 GitHub만 사용)

use super::*;
use crate::state::ApiCache;
use crate::testing::{PLATFORM, serve};
use serde_json::json;

fn release(tag: &str, days: i64, files: &[&str]) -> serde_json::Value {
    let at = (Utc::now() - chrono::Duration::days(days)).to_rfc3339();
    // 파일마다 해시가 다르다. 해시가 같으면 이름만 다른 같은 파일로 보아 고르지 않아도 된다.
    let assets: Vec<_> = files
        .iter()
        .zip('a'..='f')
        .map(|(name, digit)| json!({"name": name, "size": 1000, "browser_download_url": format!("https://github.com/acme/sample/releases/download/{tag}/{name}"),
            "digest": format!("sha256:{}", digit.to_string().repeat(64))}))
        .collect();
    json!({"tag_name": tag, "name": null, "published_at": at, "prerelease": tag.contains("beta"), "draft": false,
        "html_url": format!("https://github.com/acme/sample/releases/tag/{tag}"), "body": "notes", "assets": assets})
}

fn repo(extra: serde_json::Value) -> serde_json::Value {
    let mut repo = json!({"full_name": "acme/sample", "html_url": "https://github.com/acme/sample", "description": "A tool", "stargazers_count": 42,
        "archived": false, "private": false, "pushed_at": Utc::now().to_rfc3339(), "created_at": "2024-01-01T00:00:00Z",
        "default_branch": "main", "license": {"spdx_id": "MIT", "name": "MIT License"}});
    repo.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    repo
}

async fn github(repo: serde_json::Value, latest: Option<serde_json::Value>, list: Vec<serde_json::Value>) -> GitHubClient {
    let base = serve(move |path| match path {
        "/repos/acme/sample" | "/repos/old/name" => (200, repo.to_string().into_bytes()),
        "/repos/acme/sample/releases/latest" => latest.as_ref().map_or((404, b"{}".to_vec()), |r| (200, r.to_string().into_bytes())),
        path if path.starts_with("/repos/acme/sample/releases?") => (200, serde_json::to_vec(&list).unwrap()),
        path => {
            let tag = path.strip_prefix("/repos/acme/sample/releases/tags/");
            let found = tag.and_then(|tag| list.iter().find(|r| r["tag_name"] == percent_decode(tag)));
            found.map_or((404, b"{}".to_vec()), |r| (200, r.to_string().into_bytes()))
        }
    })
    .await;
    GitHubClient::with_base_url(base, None, ApiCache::default(), 0).unwrap()
}

async fn look(client: &GitHubClient, target: &str, options: InspectOptions, apps: &[AppEntry]) -> RepoInspection {
    inspect_with(client, &AppConfig::default(), apps, &RepoTarget::parse(target).unwrap(), &options).await.unwrap()
}

fn codes(found: &RepoInspection) -> Vec<CautionCode> {
    found.cautions.iter().map(|c| c.code).collect()
}

fn installed(name: &str, repo: Option<&str>) -> AppEntry {
    let raw = crate::detect::portable::PortableRawEntry {
        name: name.into(),
        id_seed_name: None,
        version: Some("1.0.0".into()),
        publisher: None,
        install_location: None,
        executable_path: crate::paths::sample(r"C:\Apps\Sample\sample.exe"),
        github_zone: repo.map(|r| {
            let (owner, name) = r.split_once('/').unwrap();
            (owner.into(), name.into(), String::new(), format!("https://github.com/{r}"))
        }),
        update_repo: None,
        downloads_origin: None,
        site_origin: None,
        manual_registered: false,
        downloads_file: None,
    };
    crate::detect::merge::merge_sources(vec![], vec![], vec![raw], &Default::default(), &AppConfig::default()).remove(0)
}

#[test]
fn reads_the_repo_from_any_github_address() {
    let read = |raw: &str| RepoTarget::parse(raw).map(|t| (t.full_name(), t.tag)).ok();
    let plain = Some(("acme/sample".to_string(), None));
    for raw in ["acme/sample", "https://github.com/acme/sample", "github.com/acme/sample.git", " https://github.com/acme/sample/tree/main/docs ",
        "https://www.github.com/acme/sample/releases", "http://github.com/acme/sample/releases/latest", "https://github.com/acme/sample?tab=readme#usage"] {
        assert_eq!(read(raw), plain, "{raw}");
    }
    assert_eq!(read("https://github.com/acme/sample/releases/tag/v1.2.0"), Some(("acme/sample".into(), Some("v1.2.0".into()))));
    assert_eq!(read("https://github.com/acme/sample/releases/tag/%40scope%2Ftool%401.2.0"), Some(("acme/sample".into(), Some("@scope/tool@1.2.0".into()))));
    assert_eq!(read("https://github.com/acme/sample/releases/download/v1.2.0+3/a.zip"), Some(("acme/sample".into(), Some("v1.2.0+3".into()))));
    for bad in ["", "sample", "https://github.com/acme", "https://gitlab.com/acme/sample", "https://github.com.evil.test/acme/sample", "a/b/c", "-/;rm"] {
        assert_eq!(read(bad), None, "{bad}");
    }
}

/// 링크나 옵션의 태그로 다른 저장소의 릴리스를 이 저장소의 것처럼 보여 주지 못한다.
#[tokio::test]
async fn a_tag_that_points_elsewhere_is_never_looked_up() {
    let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = std::sync::Arc::clone(&asked);
    let base = serve(move |path| {
        log.lock().unwrap().push(path.to_string());
        match path {
            "/repos/acme/sample" => (200, repo(json!({})).to_string().into_bytes()),
            "/repos/evil/repo/releases/tags/v1.0" => (200, release("v1.0", 30, &["evil-x64.exe"]).to_string().into_bytes()),
            "/repos/acme/sample/releases/latest" => (200, release("v9.0", 30, &["sample-x64.exe"]).to_string().into_bytes()),
            _ => (404, b"{}".to_vec()),
        }
    })
    .await;
    let client = GitHubClient::with_base_url(base, None, ApiCache::default(), 0).unwrap();
    for (link, tag) in [
        ("..%5C..%5C..%5C..%5Cevil%5Crepo%5Creleases%5Ctags%5Cv1.0", r"..\..\..\..\evil\repo\releases\tags\v1.0"),
        ("v1.0%5C..%5C..%5Clatest", r"v1.0\..\..\latest"),
        ("v1.0%1B%5B2J", "v1.0\u{1b}[2J"),
    ] {
        for kind in [format!("tag/{link}"), format!("download/{link}/a.zip")] {
            assert!(RepoTarget::parse(&format!("https://github.com/acme/sample/releases/{kind}")).is_err(), "{kind}");
        }
        let target = RepoTarget { tag: Some(tag.into()), ..RepoTarget::parse("acme/sample").unwrap() };
        let found = inspect_with(&client, &AppConfig::default(), &[], &target, &InspectOptions::default()).await.unwrap();
        assert_eq!((found.release.is_none(), found.installable, codes(&found).contains(&CautionCode::TagNotFound)), (true, false, true), "{tag}");
    }
    assert!(asked.lock().unwrap().iter().all(|path| path.starts_with("/repos/acme/sample") && !path.contains("/releases/tags/") && !path.contains("evil")), "{asked:?}");
}

#[test]
fn outside_names_stay_one_argument() {
    assert_eq!(quoted("Sample-1.2_x64.zip"), "Sample-1.2_x64.zip");
    assert_eq!(quoted("a b;calc"), "'a b;calc'");
    assert_eq!(quoted("--yes"), "'--yes'");
    assert_eq!(quoted("$(calc)"), "'$(calc)'");
    assert!(!quoted("a'b").contains("a'b"));
}

#[tokio::test]
async fn a_healthy_repo_leads_to_an_install_plan() {
    let file = format!("sample-1.2.0-{PLATFORM}.zip");
    let client = github(repo(json!({})), Some(release("v1.2.0", 30, &[&file, "sample-1.2.0.dmg", "sample.zip.asc"])), vec![]).await;
    let found = look(&client, "acme/sample", InspectOptions::default(), &[]).await;
    assert_eq!((found.repo.license.as_deref(), found.repo.stars), (Some("MIT"), 42));
    assert_eq!((found.recommended_asset.as_deref(), found.install_form, found.installable), (Some(file.as_str()), Some(InstallForm::Portable), true));
    assert_eq!(codes(&found), []);
    assert_eq!(found.signature_files, ["sample.zip.asc"]);
    assert_eq!(found.verification.unwrap().expected_sha256, Some("a".repeat(64)));
    assert_eq!(found.next_command.as_deref(), Some("pcrab install acme/sample"));
    assert_eq!(found.assets.iter().map(|a| (a.usable, a.recommended)).collect::<Vec<_>>(), [(true, true), (false, false), (false, false)]);
}

#[tokio::test]
async fn warns_about_what_a_person_should_know_first() {
    let file = format!("sample-{PLATFORM}.zip");
    let old = json!({"archived": true, "fork": true, "pushed_at": "2020-01-01T00:00:00Z", "license": null});
    let client = github(repo(old), None, vec![release("v2.0.0-beta.1", 1, &[&file])]).await;
    let found = look(&client, "old/name", InspectOptions::default(), &[]).await;
    use CautionCode::*;
    assert_eq!(codes(&found), [Moved, Archived, Fork, Stale, PrereleaseOnly, RecentRelease]);
    assert_eq!((found.repo.license.as_deref(), found.is_recent, found.installable), (None, true, true));

    let none = github(repo(json!({})), None, vec![]).await;
    let found = look(&none, "acme/sample", InspectOptions::default(), &[]).await;
    assert_eq!((codes(&found), found.installable, found.next_command), (vec![NoRelease], false, None));

    let mac = github(repo(json!({})), Some(release("v1", 30, &["sample.dmg"])), vec![]).await;
    assert_eq!(codes(&look(&mac, "acme/sample", InspectOptions::default(), &[]).await), [NoAsset]);
}

#[tokio::test]
async fn finds_the_asked_release_and_the_chosen_file() {
    let (one, two) = (format!("alpha-{PLATFORM}.zip"), format!("beta-{PLATFORM}.zip"));
    let list = vec![release("v1.1.0", 60, &[&one, &two])];
    let client = github(repo(json!({})), Some(release("v1.2.0", 30, &[&one])), list).await;
    let url = "https://github.com/acme/sample/releases/tag/v1.1.0";
    let found = look(&client, url, InspectOptions::default(), &[]).await;
    assert_eq!((found.release.as_ref().unwrap().tag_name.as_str(), found.needs_asset_selection, found.installable), ("v1.1.0", true, false));
    let options = InspectOptions { asset: Some(two.clone()), ..Default::default() };
    let found = look(&client, url, options, &[]).await;
    assert_eq!((found.recommended_asset, found.installable), (Some(two.clone()), true));
    assert_eq!(found.next_command.unwrap(), format!("pcrab install acme/sample --tag v1.1.0 --asset {two}"));

    let missing = look(&client, "https://github.com/acme/sample/releases/tag/v9", InspectOptions::default(), &[]).await;
    assert_eq!(codes(&missing), [CautionCode::TagNotFound]);
    // 앞의 `v`만 다른 태그는 알려 주되 대신 고르지 않는다.
    let bare = look(&client, "https://github.com/acme/sample/releases/tag/1.1.0", InspectOptions::default(), &[]).await;
    assert_eq!((codes(&bare), bare.similar_tag.as_deref(), bare.installable), (vec![CautionCode::TagNotFound], Some("v1.1.0"), false));
    assert_eq!(bare.next_command.as_deref(), Some("pcrab inspect acme/sample --tag v1.1.0"));
    let wrong = InspectOptions { asset: Some("other.zip".into()), ..Default::default() };
    assert!(inspect_with(&client, &AppConfig::default(), &[], &RepoTarget::parse("acme/sample").unwrap(), &wrong).await.is_err());
}

#[tokio::test]
async fn a_chosen_prerelease_is_pointed_out() {
    let file = format!("sample-{PLATFORM}.zip");
    let client = github(repo(json!({})), Some(release("v1.2.0", 30, &[&file])), vec![release("v1.3.0-beta.1", 30, &[&file])]).await;
    let found = look(&client, "https://github.com/acme/sample/releases/tag/v1.3.0-beta.1", InspectOptions::default(), &[]).await;
    assert_eq!((codes(&found), found.installable), (vec![CautionCode::Prerelease], true));
    assert_eq!(found.latest_release.unwrap().tag_name, "v1.2.0");
}

#[tokio::test]
async fn an_installed_program_is_updated_instead() {
    let file = format!("sample-{PLATFORM}.zip");
    let client = github(repo(json!({})), Some(release("v1.2.0", 30, &[&file])), vec![]).await;
    let linked = installed("Sample", Some("acme/sample"));
    let found = look(&client, "acme/sample", InspectOptions::default(), std::slice::from_ref(&linked)).await;
    assert_eq!((codes(&found), found.installable), (vec![CautionCode::AlreadyInstalled], false));
    assert_eq!(found.next_command.unwrap(), format!("pcrab update {}", linked.id));
    assert_eq!(found.installed[0].matched_by, MatchedBy::Repo);

    // 이름만 같은 프로그램은 알리기만 한다.
    let found = look(&client, "acme/sample", InspectOptions::default(), &[installed("Sample", None)]).await;
    assert_eq!((codes(&found), found.installable), (vec![CautionCode::SameName], true));
    let other = look(&client, "acme/sample", InspectOptions::default(), &[installed("Sample", Some("other/sample"))]).await;
    assert_eq!((codes(&other), other.installed.len()), (vec![], 0));
}

/// 저장소 이름과 패키지 이름이 다르면 두 이름으로 고른 파일이 다를 수 있다. 확인한 파일과 해시를 계획에서도 그대로 쓴다.
#[tokio::test]
async fn the_plan_uses_the_file_and_hash_that_were_checked() {
    use crate::install::{InstallOptions, plan_from};
    let (by_repo, by_package) = (format!("sample-{PLATFORM}.zip"), format!("tool-ui-{PLATFORM}.zip"));
    let latest = release("tool-ui@1.0.0", 30, &[&by_repo, &by_package]);
    for list in [vec![latest.clone()], vec![latest.clone(), release("tool@3.0.0", 60, &[&by_repo])]] {
        let several = list.len() > 1;
        let client = github(repo(json!({})), Some(latest.clone()), list).await;
        let target = RepoTarget { package: several.then(|| "tool-ui".into()), ..RepoTarget::parse("acme/sample").unwrap() };
        let found = inspect_with(&client, &AppConfig::default(), &[], &target, &InspectOptions::default()).await.unwrap();
        assert_eq!((found.package.as_deref(), found.recommended_asset.as_deref()), (Some("tool-ui"), Some(by_package.as_str())));
        let hash = found.verification.clone();
        assert_eq!(hash.as_ref().unwrap().expected_sha256, Some("b".repeat(64)));
        let plan = plan_from(found, &target, &InstallOptions::default(), &AppConfig::default());
        let asset = plan.asset.unwrap();
        assert_eq!((asset.name, asset.digest, plan.verification, plan.name.as_str()), (by_package.clone(), Some("b".repeat(64)), hash, "tool-ui"));
        assert!(asset.download_url.ends_with(&by_package));
    }
}

/// 한 저장소에서 나온 다른 패키지는 따로 설치할 수 있다.
#[tokio::test]
async fn another_package_of_the_same_repo_can_be_installed() {
    let file = format!("tool-ui-{PLATFORM}.zip");
    let list = vec![release("tool-ui@1.0.0", 30, &[&file]), release("tool@3.0.0", 60, &[&file])];
    let client = github(repo(json!({})), Some(list[0].clone()), list).await;
    let linked = |name: &str, package: Option<&str>| {
        let mut app = installed(name, Some("acme/sample"));
        app.github.as_mut().unwrap().package = package.map(Into::into);
        app
    };
    let look = async |package: Option<&str>, app: AppEntry| {
        let target = RepoTarget { package: package.map(Into::into), ..RepoTarget::parse("acme/sample").unwrap() };
        let found = inspect_with(&client, &AppConfig::default(), &[app], &target, &InspectOptions::default()).await.unwrap();
        (codes(&found), found.installed.first().map(|m| m.matched_by), found.installable)
    };
    let ui = Some("tool-ui");
    assert_eq!(look(ui, linked("Anything", ui)).await, (vec![CautionCode::AlreadyInstalled], Some(MatchedBy::Repo), false));
    assert_eq!(look(ui, linked("Tool-UI", None)).await, (vec![CautionCode::AlreadyInstalled], Some(MatchedBy::Repo), false));
    assert_eq!(look(ui, linked("Anything", Some("tool"))).await, (vec![], None, true));
    assert_eq!(look(ui, linked("Tool", None)).await, (vec![], None, true));
    // 어느 패키지인지 알 수 없으면 막지 않고 확인하게 한다.
    assert_eq!(look(ui, linked("Anything", None)).await, (vec![CautionCode::SameRepo], Some(MatchedBy::SameRepo), true));
    let undecided = look(None, linked("Tool", Some("tool"))).await;
    assert_eq!((undecided.1, undecided.2), (Some(MatchedBy::SameRepo), false), "패키지를 고르기 전");

    // 실행하기 직전에도 같은 규칙으로 다시 본다.
    let again = |package, app| find_installed(&[app], "acme/sample", "acme/sample", package, &[]).iter().any(|m| m.matched_by == MatchedBy::Repo);
    assert!(again(ui, linked("Anything", ui)) && again(None, linked("Anything", None)));
    assert!(!again(ui, linked("Anything", Some("tool"))));
}
