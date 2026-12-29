//! @file discover.rs
//! @brief 공개 목록에서 GitHub 프로그램을 찾는 명령. 사실만 보여 주고 받을 파일의 주소는 내보내지 않는다.

use crate::{EXIT_OK, print_json, print_warning};
use clap::{Args, ValueEnum};
use patchcrab_core::Result;
use patchcrab_core::catalog::{self, CatalogItem, CatalogQuery, CatalogView, Category, Feed, PlatformFamily};
use patchcrab_core::state::AppPaths;
use patchcrab_i18n::{Lang, label, message, tr};

#[derive(Debug, Clone, Copy, ValueEnum)]
enum FeedArg {
    Trending,
    New,
    Popular,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum PlatformArg {
    Windows,
    Linux,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CategoryArg {
    Productivity,
    Developer,
    Media,
    Utilities,
    System,
    Network,
    Security,
    Other,
}

#[derive(Debug, Args)]
pub struct DiscoverArgs {
    #[arg(long)]
    feed: Option<FeedArg>,
    #[arg(long)]
    category: Option<CategoryArg>,
    #[arg(long)]
    platform: Option<PlatformArg>,
    #[arg(long)]
    query: Option<String>,
    #[arg(long)]
    refresh: bool,
}

impl DiscoverArgs {
    fn query(self) -> CatalogQuery {
        CatalogQuery {
            feed: self.feed.map(|feed| match feed {
                FeedArg::Trending => Feed::Trending,
                FeedArg::New => Feed::New,
                FeedArg::Popular => Feed::Popular,
            }),
            category: self.category.map(|category| match category {
                CategoryArg::Productivity => Category::Productivity,
                CategoryArg::Developer => Category::Developer,
                CategoryArg::Media => Category::Media,
                CategoryArg::Utilities => Category::Utilities,
                CategoryArg::System => Category::System,
                CategoryArg::Network => Category::Network,
                CategoryArg::Security => Category::Security,
                CategoryArg::Other => Category::Other,
            }),
            platform: self.platform.map(|platform| match platform {
                PlatformArg::Windows => PlatformFamily::Windows,
                PlatformArg::Linux => PlatformFamily::Linux,
            }),
            text: self.query,
        }
    }
}

fn print_item(lang: Lang, item: &CatalogItem) {
    let entry = &item.entry;
    let forms = entry.forms.iter().map(|form| label(lang, "package_form", form)).collect::<Vec<_>>().join(", ");
    let facts = [
        Some(tr!(lang, "discover.stars", count = entry.stars)),
        Some(label(lang, "category", &entry.category)),
        Some(forms),
        item.is_new_repo.then(|| tr!(lang, "discover.new_repo")),
        item.installed.as_ref().map(|app| tr!(lang, "discover.installed", id = &app.app_id)),
    ];
    println!("{} | {}", entry.repo, facts.into_iter().flatten().collect::<Vec<_>>().join(" | "));
    println!("  {}", catalog::blurb(entry, lang.code()));
    if item.installed.is_none() {
        let command = format!("pcrab inspect {} --repo-id {}", entry.repo, entry.repo_id);
        println!("  {}", tr!(lang, "discover.use", command = command));
    }
}

fn print_view(lang: Lang, found: &CatalogView) {
    println!("{}", tr!(lang, "discover.title", time = &found.generated_at, count = found.entries.len()));
    if let Some(error) = &found.refresh_error_i18n {
        print_warning(lang, message(lang, error));
    }
    if found.is_expired {
        print_warning(lang, tr!(lang, "discover.expired"));
    }
    for gone in &found.removed_installed {
        let reason = label(lang, "catalog_removed_reason", &gone.removed.reason);
        let text = tr!(lang, "discover.removed", name = &gone.app_name, id = &gone.app_id, repo = &gone.removed.repo, reason = reason);
        print_warning(lang, text);
    }
    found.entries.iter().for_each(|item| print_item(lang, item));
    if found.entries.is_empty() {
        println!("{}", tr!(lang, "discover.empty"));
    }
}

pub async fn run(paths: &AppPaths, lang: Lang, json: bool, args: DiscoverArgs) -> Result<u8> {
    let found = catalog::open(paths, args.refresh).await?.filtered(&args.query());
    if json {
        print_json(&found)?;
    } else {
        print_view(lang, &found);
    }
    Ok(EXIT_OK)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removal_reasons_are_shown_in_words() {
        for lang in Lang::ALL {
            for code in ["archived_or_removed", "blocked", "no_installable_asset"] {
                assert!(!label(lang, "catalog_removed_reason", &code).contains(code), "{lang:?} {code}");
            }
            assert_eq!(label(lang, "catalog_removed_reason", &"added_later"), "added_later");
        }
    }
}
