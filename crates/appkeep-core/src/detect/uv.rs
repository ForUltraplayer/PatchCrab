//! @file uv.rs
//! @brief uv 도구 폴더의 `uv-receipt.toml`과 dist-info에서 이름 · 버전 · 설치 출처 판정

use super::tool_command::{self, ToolRawEntry, ToolScan, new_info};
use crate::model::{
    CommandUnavailable, PackageCommandParts, PackageManager, PackageOrigin, ToolScanErrorCode,
};
use std::fs;
use std::path::{Path, PathBuf};
use toml::{Table, Value};
use url::Url;

const PYPI_HOST: &str = "pypi.org";

/// uv가 없으면 빈 결과를 돌려준다.
pub async fn scan_uv() -> ToolScan {
    let Some(uv) = tool_command::find_on_path(if cfg!(windows) { "uv.exe" } else { "uv" }) else {
        return ToolScan::default();
    };
    match tool_command::run(&uv, &["tool", "dir", "--color", "never"]).await {
        Ok(text) => {
            let root = PathBuf::from(text.trim());
            if root.is_absolute() {
                ToolScan {
                    entries: scan_tool_dir(&root),
                    error: None,
                }
            } else {
                ToolScan::failed(ToolScanErrorCode::InvalidOutput)
            }
        }
        Err(code) => ToolScan::failed(code),
    }
}

fn scan_tool_dir(root: &Path) -> Vec<ToolRawEntry> {
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|e| read_tool(&e.file_name().to_string_lossy(), e.path()))
        .collect()
}

/// PEP 503 이름 정규화.
fn normalize_name(raw: &str) -> String {
    raw.split(['-', '_', '.'])
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-")
        .to_ascii_lowercase()
}

pub fn is_safe_package_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

fn read_tool(dir_name: &str, path: PathBuf) -> Option<ToolRawEntry> {
    let receipt: Table = fs::read_to_string(path.join("uv-receipt.toml")).ok()?.parse().ok()?;
    let tool = receipt.get("tool")?.as_table()?;
    let name = normalize_name(dir_name);
    let requirements: Vec<&Table> = tool
        .get("requirements")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_table)
        .collect();
    // 함께 설치한 패키지(`--with`)가 앞에 올 수 있으므로 폴더 이름과 같은 항목을 본 패키지로 본다.
    let main_index = requirements.iter().position(|r| {
        r.get("name")
            .and_then(Value::as_str)
            .is_some_and(|n| normalize_name(n) == name)
    });
    let dist_info = find_dist_info(&path, &name);
    let main = main_index.map(|i| requirements[i]);
    let origin = decide_origin(tool, main, dist_info.as_ref().map(|(dir, _)| dir.as_path()), &name);

    let mut info = new_info(PackageManager::Uv, name, origin);
    if origin.is_public() {
        match command_parts(tool, &requirements, main_index) {
            Some(parts) => info.command_parts = Some(parts),
            None => info.command_unavailable = Some(CommandUnavailable::CustomInstallOptions),
        }
    }
    Some(ToolRawEntry {
        info,
        version: dist_info.map(|(_, version)| version),
        install_path: path,
    })
}

/// 설치된 버전은 요구 조건이 아니라 실제 설치 기록(dist-info)에서 읽는다.
fn find_dist_info(tool_path: &Path, name: &str) -> Option<(PathBuf, String)> {
    let mut site_dirs = vec![tool_path.join("Lib").join("site-packages")];
    if let Ok(entries) = fs::read_dir(tool_path.join("lib")) {
        site_dirs.extend(entries.flatten().map(|e| e.path().join("site-packages")));
    }
    site_dirs
        .iter()
        .filter_map(|d| fs::read_dir(d).ok())
        .flat_map(|entries| entries.flatten())
        .find_map(|e| {
            let file = e.file_name().to_string_lossy().into_owned();
            let (dist, version) = file.strip_suffix(".dist-info")?.rsplit_once('-')?;
            (normalize_name(dist) == name).then(|| (e.path(), version.to_string()))
        })
}

/// 근거가 모두 PyPI를 가리킬 때만 공개 저장소로 본다.
fn decide_origin(
    tool: &Table,
    main: Option<&Table>,
    dist_info: Option<&Path>,
    name: &str,
) -> PackageOrigin {
    let (Some(main), Some(dist_info)) = (main, dist_info) else {
        return PackageOrigin::Unreadable;
    };
    if main.contains_key("git") {
        return PackageOrigin::Git;
    }
    if ["directory", "path", "editable", "virtual"].iter().any(|k| main.contains_key(*k)) {
        return PackageOrigin::LocalPath;
    }
    if main.contains_key("url") {
        return PackageOrigin::DirectUrl;
    }
    // PEP 610: 색인이 아닌 곳에서 설치하면 `direct_url.json`이 남는다.
    if let Ok(text) = fs::read_to_string(dist_info.join("direct_url.json")) {
        let direct: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
        return if direct.get("vcs_info").is_some() {
            PackageOrigin::Git
        } else if direct.get("dir_info").is_some()
            || direct["url"].as_str().is_some_and(|u| u.starts_with("file:"))
        {
            PackageOrigin::LocalPath
        } else {
            PackageOrigin::DirectUrl
        };
    }
    if !main.keys().all(|k| matches!(k.as_str(), "name" | "specifier" | "extras" | "marker")) {
        return PackageOrigin::OtherIndex;
    }
    let options = tool.get("options").and_then(Value::as_table);
    let option = |key: &str| options.and_then(|o| o.get(key));
    let index_ok = option("index").is_none_or(|v| {
        v.as_array().is_some_and(|items| {
            items
                .iter()
                .all(|i| i.get("url").and_then(Value::as_str).is_some_and(is_pypi_url))
        })
    });
    let urls_ok = ["index-url", "extra-index-url"].iter().all(|k| {
        option(k).is_none_or(|v| match v {
            Value::String(s) => is_pypi_url(s),
            Value::Array(items) => items.iter().all(|i| i.as_str().is_some_and(is_pypi_url)),
            _ => false,
        })
    });
    if !index_ok || !urls_ok || option("find-links").is_some() || option("no-index").is_some() {
        return PackageOrigin::OtherIndex;
    }
    if is_safe_package_name(name) {
        PackageOrigin::Unconfirmed
    } else {
        PackageOrigin::Unreadable
    }
}

fn is_pypi_url(raw: &str) -> bool {
    Url::parse(raw).is_ok_and(|u| u.scheme() == "https" && u.host_str() == Some(PYPI_HOST))
}

/// 같은 설치 옵션을 명령에 옮긴다. `uv tool install`은 적지 않은 `--with` 패키지를 지우므로
/// 옮길 수 없는 옵션이 하나라도 있으면 명령을 만들지 않는다.
fn command_parts(
    tool: &Table,
    requirements: &[&Table],
    main_index: Option<usize>,
) -> Option<PackageCommandParts> {
    let known_keys = ["requirements", "entrypoints", "python", "options"];
    if !tool.keys().all(|k| known_keys.contains(&k.as_str())) {
        return None;
    }
    if tool
        .get("options")
        .and_then(Value::as_table)
        .is_some_and(|o| o.keys().any(|k| k != "index"))
    {
        return None;
    }
    let python = match tool.get("python") {
        None => None,
        Some(v) => Some(
            v.as_str()
                .filter(|s| {
                    !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || ".+_-".contains(c))
                })?
                .to_string(),
        ),
    };
    let extras = extras_of(requirements[main_index?])?;
    let with = requirements
        .iter()
        .enumerate()
        .filter(|(i, _)| Some(*i) != main_index)
        .map(|(_, r)| {
            if !r.keys().all(|k| matches!(k.as_str(), "name" | "specifier" | "extras")) {
                return None;
            }
            let name = r.get("name")?.as_str().filter(|n| is_safe_package_name(n))?;
            let extras = extras_of(r)?;
            let specifier = match r.get("specifier") {
                None => "",
                Some(v) => v.as_str().filter(|s| {
                    s.chars().all(|c| c.is_ascii_alphanumeric() || ".,<>=!~*+- ".contains(c))
                })?,
            };
            let extras = if extras.is_empty() { String::new() } else { format!("[{}]", extras.join(",")) };
            Some(format!("{name}{extras}{specifier}"))
        })
        .collect::<Option<Vec<_>>>()?;
    Some(PackageCommandParts {
        extras,
        with,
        python,
    })
}

fn extras_of(requirement: &Table) -> Option<Vec<String>> {
    match requirement.get("extras") {
        None => Some(Vec::new()),
        Some(v) => v
            .as_array()?
            .iter()
            .map(|e| e.as_str().filter(|s| is_safe_package_name(s)).map(str::to_string))
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture(tempfile::TempDir);

    impl Fixture {
        fn new() -> Self {
            Self(tempfile::tempdir().unwrap())
        }

        fn tool(&self, dir: &str, dist: &str, receipt: &str, direct_url: Option<&str>) {
            let root = self.0.path().join(dir);
            let info = root.join("Lib").join("site-packages").join(format!("{dist}.dist-info"));
            fs::create_dir_all(&info).unwrap();
            fs::write(root.join("uv-receipt.toml"), receipt).unwrap();
            if let Some(json) = direct_url {
                fs::write(info.join("direct_url.json"), json).unwrap();
            }
        }

        fn read(&self, dir: &str) -> ToolRawEntry {
            scan_tool_dir(self.0.path())
                .into_iter()
                .find(|e| e.install_path.ends_with(dir))
                .unwrap()
        }
    }

    #[test]
    fn reads_version_from_dist_info_and_keeps_install_options() {
        let f = Fixture::new();
        f.tool(
            "demo-tool",
            "Demo_Tool-1.4.0",
            r#"[tool]
requirements = [
    { name = "helper", specifier = ">=0.1" },
    { name = "demo-tool", extras = ["web"], specifier = ">=1.0" },
]
python = "3.12"
entrypoints = [{ name = "demo", install-path = "C:/bin/demo.exe", from = "demo-tool" }]

[tool.options]
index = [{ url = "https://pypi.org/simple", explicit = false, default = false }]
"#,
            None,
        );
        let e = f.read("demo-tool");
        assert_eq!(e.info.name, "demo-tool");
        assert_eq!(e.version.as_deref(), Some("1.4.0"));
        assert_eq!(e.info.origin, PackageOrigin::Unconfirmed);
        assert_eq!(
            e.info.command_parts,
            Some(PackageCommandParts {
                extras: vec!["web".into()],
                with: vec!["helper>=0.1".into()],
                python: Some("3.12".into()),
            })
        );
    }

    #[test]
    fn non_pypi_sources_are_not_public() {
        let f = Fixture::new();
        let simple = |name: &str| format!("[tool]\nrequirements = [{{ name = \"{name}\" }}]\n");
        f.tool("from-git", "from_git-1.0", "[tool]\nrequirements = [{ name = \"from-git\", git = \"https://github.com/demo/x\" }]\n", None);
        f.tool("from-dir", "from_dir-1.0", "[tool]\nrequirements = [{ name = \"from-dir\", directory = \"C:/src/x\" }]\n", None);
        f.tool("from-direct", "from_direct-1.0", &simple("from-direct"), Some(r#"{"url":"https://example.test/x.whl","archive_info":{}}"#));
        f.tool("from-vcs", "from_vcs-1.0", &simple("from-vcs"), Some(r#"{"url":"https://github.com/demo/x","vcs_info":{"vcs":"git"}}"#));
        f.tool(
            "from-index",
            "from_index-1.0",
            &format!("{}[tool.options]\nindex = [{{ url = \"https://test.pypi.org/simple\" }}, {{ url = \"https://pypi.org/simple\" }}]\n", simple("from-index")),
            None,
        );
        f.tool("mismatch", "other-1.0", &simple("mismatch"), None);

        let origin = |dir: &str| f.read(dir).info.origin;
        assert_eq!(origin("from-git"), PackageOrigin::Git);
        assert_eq!(origin("from-dir"), PackageOrigin::LocalPath);
        assert_eq!(origin("from-direct"), PackageOrigin::DirectUrl);
        assert_eq!(origin("from-vcs"), PackageOrigin::Git);
        assert_eq!(origin("from-index"), PackageOrigin::OtherIndex);
        assert_eq!(origin("mismatch"), PackageOrigin::Unreadable);
    }

    #[test]
    fn unknown_install_options_disable_the_command() {
        let f = Fixture::new();
        f.tool(
            "demo",
            "demo-1.0",
            "[tool]\nrequirements = [{ name = \"demo\" }]\n[tool.options]\nprerelease = \"allow\"\n",
            None,
        );
        f.tool(
            "demo2",
            "demo2-1.0",
            "[tool]\nrequirements = [{ name = \"demo2\" }, { name = \"x\", git = \"https://github.com/demo/x\" }]\n",
            None,
        );
        for dir in ["demo", "demo2"] {
            let e = f.read(dir);
            assert_eq!(e.info.command_parts, None);
            assert_eq!(e.info.command_unavailable, Some(CommandUnavailable::CustomInstallOptions));
        }
    }
}
