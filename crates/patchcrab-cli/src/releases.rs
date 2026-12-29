//! @file releases.rs
//! @brief 저장소나 설치된 프로그램의 릴리스 목록 명령

use crate::{EXIT_OK, print_json};
use clap::Args;
use patchcrab_core::Result;
use patchcrab_core::releases::{ReleaseChoice, ReleaseListing, ReleaseQuery, list_releases};
use patchcrab_core::state::AppPaths;
use patchcrab_i18n::{Lang, label, tr};

#[derive(Debug, Args)]
pub struct ReleasesArgs {
    target: String,
    #[arg(long)]
    package: Option<String>,
    #[arg(long)]
    prerelease: bool,
    #[arg(long, default_value_t = 30, value_parser = clap::value_parser!(u32).range(1..=30))]
    limit: u32,
    #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u32).range(1..))]
    page: u32,
}

fn print_choice(lang: Lang, release: &ReleaseChoice) {
    let date = release.published_at.as_deref().and_then(|at| at.get(..10)).unwrap_or("-");
    let notes = [
        release.relation.map(|relation| label(lang, "relation", &relation)),
        release.prerelease.then(|| tr!(lang, "releases.prerelease")),
        (!release.usable).then(|| tr!(lang, "releases.no_file")),
        (release.usable && !release.has_digest).then(|| tr!(lang, "releases.no_digest")),
    ];
    let notes: String = notes.into_iter().flatten().map(|note| format!(" | {note}")).collect();
    println!("  {} | {date}{notes}", release.tag);
}

fn print_listing(lang: Lang, args: &ReleasesArgs, found: &ReleaseListing) {
    println!("{}", tr!(lang, "releases.title", repo = &found.repo, page = found.page as usize));
    found.releases.iter().for_each(|release| print_choice(lang, release));
    if found.releases.is_empty() {
        println!("{}", tr!(lang, "releases.empty"));
    }
    if found.hidden_prereleases > 0 {
        println!("{}", tr!(lang, "releases.hidden", count = found.hidden_prereleases));
    }
    if found.has_more {
        let prerelease = if args.prerelease { " --prerelease" } else { "" };
        let command = format!("pcrab releases {} --limit {} --page {}{prerelease}", args.target, args.limit, found.page + 1);
        println!("{}", tr!(lang, "releases.more", command = command));
    }
    if !found.releases.is_empty() {
        let command = match &found.app_id {
            Some(id) => format!("pcrab update {id} --to <tag>"),
            None => format!("pcrab install {} --tag <tag>", found.repo),
        };
        println!("{}", tr!(lang, "releases.use", command = command));
    }
}

pub async fn run(paths: &AppPaths, lang: Lang, json: bool, args: ReleasesArgs) -> Result<u8> {
    let query = ReleaseQuery { include_prerelease: args.prerelease, limit: args.limit, page: args.page };
    let found = list_releases(paths, &args.target, args.package.as_deref(), query).await?;
    if json {
        print_json(&found)?;
    } else {
        print_listing(lang, &args, &found);
    }
    Ok(EXIT_OK)
}
