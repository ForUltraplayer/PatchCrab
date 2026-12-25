//! @file npm.rs
//! @brief npm 전역 폴더의 `package.json`에서 도구 이름 · 버전 · 설치 출처 판정

use super::tool_command::{self, ToolRawEntry, ToolScan, new_info};
use crate::model::{PackageManager, PackageOrigin, ToolScanErrorCode};
use serde::Deserialize;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use url::Url;

const MAX_PACKAGE_JSON: u64 = 4 * 1024 * 1024;
const PUBLIC_REGISTRY_HOST: &str = "registry.npmjs.org";

/// `npm config ls --json`에서 필요한 값만 남긴 설정. 나머지 값은 저장하지도 기록하지도 않는다.
#[derive(Debug)]
struct NpmConfig {
    prefix: PathBuf,
    registry: String,
    /// `@범위` → 저장소 주소
    scope_registries: HashMap<String, String>,
}

#[derive(Deserialize)]
struct PackageJson {
    name: String,
    version: String,
    #[serde(default)]
    private: bool,
    #[serde(default, rename = "publishConfig")]
    publish_config: Option<PublishConfig>,
}

#[derive(Deserialize)]
struct PublishConfig {
    #[serde(default)]
    registry: Option<String>,
}

/// npm이 없으면 빈 결과를 돌려준다.
///
/// `npm config get prefix` 대신 `npm config ls --json`을 쓴다. 같은 실행 결과에서 전역 위치와
/// 기본 · 범위별 저장소를 함께 읽어야 사설 저장소의 이름을 공개 저장소로 보내지 않을 수 있다.
pub async fn scan_npm() -> ToolScan {
    let Some(npm) = tool_command::find_on_path(if cfg!(windows) { "npm.cmd" } else { "npm" }) else {
        return ToolScan::default();
    };
    // 업데이트 알림을 끄지 않으면 설정만 읽어도 npm이 저장소에 접속할 수 있다.
    match tool_command::run(&npm, &["config", "ls", "--json", "--no-update-notifier"]).await {
        Ok(text) => match parse_config(&text) {
            Some(config) => ToolScan {
                entries: scan_global(&config),
                error: None,
            },
            None => ToolScan::failed(ToolScanErrorCode::InvalidOutput),
        },
        Err(code) => ToolScan::failed(code),
    }
}

fn parse_config(text: &str) -> Option<NpmConfig> {
    let map: HashMap<String, serde_json::Value> = serde_json::from_str(text.trim()).ok()?;
    let get = |key: &str| map.get(key).and_then(|v| v.as_str()).map(str::to_string);
    let prefix = PathBuf::from(get("prefix")?);
    prefix.is_absolute().then(|| NpmConfig {
        prefix,
        registry: get("registry").unwrap_or_default(),
        scope_registries: map
            .iter()
            .filter_map(|(k, v)| {
                let scope = k.strip_suffix(":registry").filter(|s| s.starts_with('@'))?;
                Some((scope.to_ascii_lowercase(), v.as_str()?.to_string()))
            })
            .collect(),
    })
}

fn is_public_registry(raw: &str) -> bool {
    Url::parse(raw)
        .is_ok_and(|u| u.scheme() == "https" && u.host_str() == Some(PUBLIC_REGISTRY_HOST))
}

/// npm 이름 규칙 가운데 주소와 명령에 그대로 써도 되는 글자만 허용한다.
pub fn is_safe_package_name(name: &str) -> bool {
    let part = |s: &str| {
        !s.is_empty()
            && !s.starts_with(['.', '-'])
            && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    };
    match name.strip_prefix('@') {
        Some(scoped) => scoped.split_once('/').is_some_and(|(s, n)| part(s) && part(n)),
        None => part(name),
    }
}

fn scan_global(config: &NpmConfig) -> Vec<ToolRawEntry> {
    let root = if cfg!(windows) {
        config.prefix.join("node_modules")
    } else {
        config.prefix.join("lib").join("node_modules")
    };
    let mut dirs: Vec<(String, PathBuf)> = Vec::new();
    for (name, path) in list_dirs(&root) {
        if name.starts_with('@') {
            dirs.extend(list_dirs(&path).into_iter().map(|(n, p)| (format!("{name}/{n}"), p)));
        } else {
            dirs.push((name, path));
        }
    }
    dirs.into_iter()
        .filter_map(|(dir_name, path)| read_package(config, &dir_name, path))
        .collect()
}

fn list_dirs(root: &Path) -> Vec<(String, PathBuf)> {
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path()))
        .filter(|(name, path)| !name.starts_with('.') && path.is_dir())
        .collect()
}

fn read_package(config: &NpmConfig, dir_name: &str, path: PathBuf) -> Option<ToolRawEntry> {
    let file = path.join("package.json");
    if fs::metadata(&file).ok()?.len() > MAX_PACKAGE_JSON {
        return None;
    }
    let text = fs::read_to_string(&file).ok()?;
    let pkg: PackageJson = serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;

    // `npm install -g <폴더>`와 `npm link`는 폴더 연결로 설치된다.
    let is_link = fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink());
    let scope_registry = dir_name
        .split_once('/')
        .and_then(|(scope, _)| config.scope_registries.get(&scope.to_ascii_lowercase()));
    let publishes_elsewhere = pkg
        .publish_config
        .and_then(|c| c.registry)
        .is_some_and(|r| !is_public_registry(&r));
    let origin = if is_link {
        PackageOrigin::LocalPath
    } else if pkg.name != dir_name || !is_safe_package_name(&pkg.name) {
        // `별칭@npm:이름` 설치는 폴더 이름이 달라 같은 명령으로 바꿀 수 없다.
        PackageOrigin::Unreadable
    } else if !is_public_registry(scope_registry.unwrap_or(&config.registry))
        || publishes_elsewhere
        || pkg.private
    {
        PackageOrigin::OtherIndex
    } else {
        PackageOrigin::Unconfirmed
    };
    Some(ToolRawEntry {
        info: new_info(PackageManager::Npm, pkg.name, origin),
        version: Some(pkg.version).filter(|v| !v.trim().is_empty()),
        install_path: path,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_package(root: &Path, dir: &str, json: &str) {
        let path = root.join("node_modules").join(dir);
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("package.json"), json).unwrap();
    }

    fn scan(root: &Path, extra: &str) -> HashMap<String, PackageOrigin> {
        let prefix = serde_json::to_string(&root.to_string_lossy()).unwrap();
        let config =
            parse_config(&format!(r#"{{"prefix":{prefix},"registry":"https://registry.npmjs.org/"{extra}}}"#))
                .unwrap();
        scan_global(&config)
            .into_iter()
            .map(|e| (e.info.name, e.info.origin))
            .collect()
    }

    #[cfg(windows)]
    #[test]
    fn reads_global_packages_and_separates_non_public_sources() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        write_package(root, "demo-cli", r#"{"name":"demo-cli","version":"1.2.3"}"#);
        write_package(root, "@demo/tool", r#"{"name":"@demo/tool","version":"0.4.0-beta.1"}"#);
        write_package(root, "@corp/tool", r#"{"name":"@corp/tool","version":"1.0.0"}"#);
        write_package(root, "alias", r#"{"name":"real-name","version":"1.0.0"}"#);
        write_package(root, "internal", r#"{"name":"internal","version":"1.0.0","private":true}"#);
        write_package(
            root,
            "elsewhere",
            r#"{"name":"elsewhere","version":"1.0.0","publishConfig":{"registry":"https://npm.example.test/"}}"#,
        );
        write_package(root, ".backup-1", r#"{"name":"backup","version":"1.0.0"}"#);
        write_package(root, "broken", "{");

        let found = scan(root, r#","@corp:registry":"https://npm.example.test/""#);
        assert_eq!(found.len(), 6);
        assert_eq!(found["demo-cli"], PackageOrigin::Unconfirmed);
        assert_eq!(found["@demo/tool"], PackageOrigin::Unconfirmed);
        assert_eq!(found["@corp/tool"], PackageOrigin::OtherIndex);
        assert_eq!(found["real-name"], PackageOrigin::Unreadable);
        assert_eq!(found["internal"], PackageOrigin::OtherIndex);
        assert_eq!(found["elsewhere"], PackageOrigin::OtherIndex);
    }

    #[test]
    fn default_private_registry_marks_every_package() {
        assert!(is_public_registry("https://registry.npmjs.org/"));
        assert!(!is_public_registry("https://registry.npmjs.org.example.test/"));
        assert!(!is_public_registry("http://registry.npmjs.org/"));
        assert!(!is_public_registry("https://npm.example.test/"));
        assert!(parse_config(r#"{"registry":"https://registry.npmjs.org/"}"#).is_none());
        assert!(parse_config("not json").is_none());
    }

    #[test]
    fn package_name_rules_block_command_and_url_injection() {
        for ok in ["typescript", "@demo/tool", "a.b_c-d", "JSONStream"] {
            assert!(is_safe_package_name(ok), "{ok}");
        }
        for bad in ["", "@demo", "a b", "a&calc", "../x", "a/b", "@a/b/c", "-g", "a\"b", "a%2f"] {
            assert!(!is_safe_package_name(bad), "{bad}");
        }
    }
}
