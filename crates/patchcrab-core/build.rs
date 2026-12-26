//! @file build.rs
//! @brief 진단 파일에 적을 커밋을 빌드할 때 읽음

use std::process::Command;

fn main() {
    let git = |args: &[&str]| {
        let output = Command::new("git").args(args).output().ok().filter(|o| o.status.success())?;
        Some(String::from_utf8_lossy(&output.stdout).trim().to_string()).filter(|s| !s.is_empty())
    };
    let commit = git(&["rev-parse", "--short=12", "HEAD"]).unwrap_or_else(|| "unknown".into());
    println!("cargo:rustc-env=PATCHCRAB_COMMIT={commit}");
    println!("cargo:rerun-if-changed=build.rs");
    // 커밋하거나 가지를 바꾸면 다시 읽는다. worktree에서는 이 파일들이 `.git` 폴더 밖에 있어 Git에 위치를 묻는다.
    for name in ["HEAD", "logs/HEAD"] {
        if let Some(path) = git(&["rev-parse", "--path-format=absolute", "--git-path", name]) {
            println!("cargo:rerun-if-changed={path}");
        }
    }
}
