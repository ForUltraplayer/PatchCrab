//! @file build.rs
//! @brief 진단 파일에 적을 커밋과, 공식 릴리스가 아닌 빌드에 붙일 표시를 빌드할 때 정함

use std::process::Command;

fn main() {
    let git = |args: &[&str]| {
        let output = Command::new("git").args(args).output().ok().filter(|o| o.status.success())?;
        Some(String::from_utf8_lossy(&output.stdout).trim().to_string()).filter(|s| !s.is_empty())
    };
    let commit = git(&["rev-parse", "--short=12", "HEAD"]).unwrap_or_else(|| "unknown".into());
    println!("cargo:rustc-env=PATCHCRAB_COMMIT={commit}");
    // 공식 릴리스를 만드는 작업(.github/workflows/release.yml)에서만 `1`이다.
    let official = std::env::var("PATCHCRAB_OFFICIAL_RELEASE").is_ok_and(|value| value == "1");
    let short = commit.get(..7).unwrap_or(&commit);
    let label = if official { String::new() } else { format!("dev · {short}") };
    let version = std::env::var("CARGO_PKG_VERSION").unwrap_or_default();
    println!("cargo:rustc-env=PATCHCRAB_BUILD_LABEL={label}");
    println!("cargo:rustc-env=PATCHCRAB_VERSION_LINE={version}{}", if official { String::new() } else { format!(" ({label})") });
    println!("cargo:rerun-if-env-changed=PATCHCRAB_OFFICIAL_RELEASE");
    println!("cargo:rerun-if-changed=build.rs");
    // 커밋하거나 가지를 바꾸면 다시 읽는다. worktree에서는 이 파일들이 `.git` 폴더 밖에 있어 Git에 위치를 묻는다.
    for name in ["HEAD", "logs/HEAD"] {
        if let Some(path) = git(&["rev-parse", "--path-format=absolute", "--git-path", name]) {
            println!("cargo:rerun-if-changed={path}");
        }
    }
}
