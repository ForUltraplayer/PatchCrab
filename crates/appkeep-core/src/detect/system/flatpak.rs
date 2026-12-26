//! @file flatpak.rs
//! @brief flatpak으로 설치한 앱과 저장소의 새 커밋을 읽음. 런타임은 앱과 함께 관리되므로 보여 주지 않음

use super::{SystemRawEntry, Tools, Update, new_package};
use crate::model::{SystemManager, SystemPackage, ToolScanErrorCode};
use std::path::{Path, PathBuf};

pub async fn scan(tools: &Tools) -> Result<Vec<SystemRawEntry>, ToolScanErrorCode> {
    if !tools.has("flatpak") {
        return Ok(Vec::new());
    }
    let columns = "--columns=application:f,branch:f,arch:f,version:f,origin:f,installation:f,active:f,name:f,description:f";
    let text = tools.read("flatpak", &["list", "--app", columns]).await?;
    let system = tools.file("/var/lib/flatpak");
    let user = std::env::var_os("FLATPAK_USER_DIR").map(PathBuf::from).or_else(|| {
        let data = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()).map(PathBuf::from);
        Some(data.or_else(|| Some(Path::new(&std::env::var_os("HOME")?).join(".local/share")))?.join("flatpak"))
    });
    Ok(parse_list(&text, &system, user.as_deref()))
}

/// 다른 위치에 따로 만든 설치(`--installation`)는 명령에 이름을 더 넘겨야 하므로 다루지 않는다.
fn parse_list(text: &str, system: &Path, user: Option<&Path>) -> Vec<SystemRawEntry> {
    text.lines()
        .filter_map(|line| {
            let [id, branch, arch, version, origin, installation, active, name, description] =
                line.split('\t').map(str::trim).collect::<Vec<_>>().try_into().ok()?;
            let user_install = installation == "user";
            let base = if user_install { user } else { Some(system).filter(|_| installation == "system") };
            let folder = base?.join("app").join(id);
            // 목록에는 커밋의 앞부분만 나온다. 되돌릴 때는 전체가 필요하다.
            let full = std::fs::read_link(folder.join(arch).join(branch).join("active"))
                .ok()
                .and_then(|link| link.file_name().map(|n| n.to_string_lossy().into_owned()))
                .filter(|commit| commit.starts_with(active));
            let some = |text: &str| Some(text.to_string()).filter(|t| !t.is_empty());
            Some(SystemRawEntry {
                info: SystemPackage {
                    branch: some(branch),
                    arch: some(arch),
                    user_install,
                    origin: some(origin),
                    revision: full.or_else(|| some(active)),
                    ..new_package(SystemManager::Flatpak, id)
                },
                version: some(version),
                title: some(name),
                publisher: None,
                description: some(description),
                homepage: None,
                install_location: Some(folder.to_string_lossy().into_owned()),
                executable_path: None,
                icon: None,
            })
        })
        .collect()
}

pub async fn updates(tools: &Tools, user: bool) -> Result<Vec<Update>, ToolScanErrorCode> {
    let scope = if user { "--user" } else { "--system" };
    let columns = "--columns=application:f,branch:f,version:f,commit:f";
    Ok(parse_updates(&tools.read("flatpak", &["remote-ls", "--updates", "--app", scope, columns]).await?))
}

fn parse_updates(text: &str) -> Vec<Update> {
    let some = |text: &str| Some(text.trim().to_string()).filter(|t| !t.is_empty());
    text.lines()
        .filter_map(|line| {
            let [id, branch, version, commit] = line.split('\t').collect::<Vec<_>>().try_into().ok()?;
            Some(Update { name: some(id)?, branch: some(branch), version: some(version), revision: some(commit) })
        })
        .collect()
}

/// `앱 ID/CPU/가지`. 같은 앱의 다른 가지를 함께 바꾸지 않게 한다.
pub fn reference(package: &SystemPackage) -> String {
    format!("{}/{}/{}", package.name, package.arch.as_deref().unwrap_or_default(), package.branch.as_deref().unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_separates_installations_and_updates_keep_missing_versions() {
        let text = "org.example.App\tstable\tx86_64\t1.2\tflathub\tsystem\tabc123\tExample\tAn app\n\
                    org.example.App\tbeta\tx86_64\t\tflathub\tuser\tdef456\tExample\t\n\
                    org.example.Other\tstable\tx86_64\t1\tflathub\textra\tffff\tOther\t\n";
        let apps = parse_list(text, Path::new("/var/lib/flatpak"), Some(Path::new("/home/u/.local/share/flatpak")));
        assert_eq!(apps.len(), 2);
        assert_eq!(apps[0].info.revision.as_deref(), Some("abc123"));
        assert!(!apps[0].info.user_install && apps[1].info.user_install);
        assert_eq!((apps[1].version.as_deref(), apps[1].info.branch.as_deref()), (None, Some("beta")));
        assert_eq!(reference(&apps[1].info), "org.example.App/x86_64/beta");
        let updates = parse_updates("org.example.App\tstable\t\ta47258e007d5\n");
        assert_eq!((updates[0].version.as_deref(), updates[0].revision.as_deref()), (None, Some("a47258e007d5")));
    }
}
