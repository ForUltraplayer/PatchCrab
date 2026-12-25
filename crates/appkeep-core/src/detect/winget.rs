//! @file winget.rs
//! @brief `winget list --details --output-locale en-US` 구조화 파싱 · 조회

use crate::message::Message;
use std::collections::HashMap;
use tokio::process::Command;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WingetRawEntry {
    pub id: String,
    pub name: String,
    pub version: Option<String>,
    pub publisher: Option<String>,
    pub local_identifier: Option<String>,
    pub origin_source: Option<String>,
    pub product_code: Option<String>,
    pub package_family_name: Option<String>,
    pub installer_category: Option<String>,
    pub installed_scope: Option<String>,
    pub installed_location: Option<String>,
    pub available_version: Option<String>,
    pub upgrade_source: Option<String>,
}

/// `ARP\` 또는 `MSIX\` 접두가 아닌 실제 winget/msstore 카탈로그 ID인지 판별한다.
pub fn is_catalog_package_id(id: &str) -> bool {
    let trimmed = id.trim();
    !trimmed.is_empty() && !trimmed.starts_with("ARP\\") && !trimmed.starts_with("MSIX\\")
}

/// `winget list --details --output-locale en-US` 출력 문자열을 구조화해 파싱한다.
/// 출력 형식이 바뀌거나 기대한 상세 필드가 없으면 빈 목록 대신 오류를 반환한다.
pub fn parse_winget_details(
    output: &str,
    expect_upgrades: bool,
) -> Result<Vec<WingetRawEntry>, Message> {
    let trimmed_all = output.trim();
    if trimmed_all.is_empty() {
        return Ok(Vec::new());
    }
    let lower_all = trimmed_all.to_ascii_lowercase();
    if lower_all.contains("no installed package found")
        || lower_all.contains("no applicable update found")
        || lower_all.contains("no package found matching input criteria")
        || trimmed_all.contains("일치하는 패키지")
        || trimmed_all.contains("업그레이드할 수 있는 패키지")
    {
        return Ok(Vec::new());
    }

    let mut entries = Vec::new();
    let mut current: Option<WingetRawEntry> = None;
    let mut in_upgrades = false;
    let mut non_header_lines = 0usize;
    let mut recognized_fields = 0usize;

    for raw_line in output.lines() {
        let line = raw_line.trim_end_matches('\r');
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        // 헤더 예: `(98/308) Sample App (x64) [Acme.SampleApp]`
        if let Some((name, id)) = parse_header_line(trimmed) {
            if let Some(prev) = current.take() {
                entries.push(prev);
            }
            current = Some(WingetRawEntry {
                id,
                name,
                ..WingetRawEntry::default()
            });
            in_upgrades = false;
            continue;
        }
        let Some(entry) = current.as_mut() else {
            continue;
        };
        non_header_lines += 1;

        if in_upgrades && line.starts_with([' ', '\t']) {
            if let Some((src, ver)) = parse_upgrade_line(trimmed)
                && entry.available_version.is_none()
            {
                entry.upgrade_source = Some(src);
                entry.available_version = Some(ver);
                recognized_fields += 1;
            }
            continue;
        }
        in_upgrades = false;

        let Some((key, value)) = trimmed.split_once(':') else {
            continue;
        };
        let key = key.trim();
        let val = value.trim();
        match key {
            "Version" => {
                recognized_fields += 1;
                if !val.is_empty() {
                    entry.version = Some(val.to_string());
                }
            }
            "Publisher" => {
                recognized_fields += 1;
                if !val.is_empty() {
                    entry.publisher = Some(val.to_string());
                }
            }
            "Local Identifier" => {
                recognized_fields += 1;
                if !val.is_empty() {
                    entry.local_identifier = Some(val.to_string());
                }
            }
            "Origin Source" => {
                recognized_fields += 1;
                if !val.is_empty() {
                    entry.origin_source = Some(val.to_string());
                }
            }
            "Product Code" => {
                recognized_fields += 1;
                if !val.is_empty() {
                    entry.product_code = Some(val.to_string());
                }
            }
            "Package Family Name" => {
                recognized_fields += 1;
                if !val.is_empty() {
                    entry.package_family_name = Some(val.to_string());
                }
            }
            "Installer Category" => {
                recognized_fields += 1;
                if !val.is_empty() {
                    entry.installer_category = Some(val.to_string());
                }
            }
            "Installed Scope" => {
                recognized_fields += 1;
                if !val.is_empty() {
                    entry.installed_scope = Some(val.to_string());
                }
            }
            "Installed Location" => {
                recognized_fields += 1;
                if !val.is_empty() {
                    entry.installed_location = Some(
                        val.trim_matches('"')
                            .trim_end_matches(['\\', '/'])
                            .to_string(),
                    );
                }
            }
            "Available Upgrades" => {
                recognized_fields += 1;
                in_upgrades = true;
            }
            _ => {}
        }
    }

    if let Some(last) = current.take() {
        entries.push(last);
    }

    if entries.is_empty() {
        return Err(msg!(WingetHeaderMissing));
    }
    if non_header_lines > 0 && recognized_fields == 0 {
        return Err(msg!(WingetFieldsMissing));
    }
    if expect_upgrades && !entries.iter().any(|e| e.available_version.is_some()) {
        return Err(
            msg!(WingetUpgradesMissing),
        );
    }

    Ok(entries)
}

fn parse_header_line(line: &str) -> Option<(String, String)> {
    let rest = line.strip_prefix('(')?;
    let close_paren = rest.find(") ")?;
    let counter = &rest[..close_paren];
    let (left, right) = counter.split_once('/')?;
    if left.is_empty()
        || right.is_empty()
        || !left.chars().all(|c| c.is_ascii_digit())
        || !right.chars().all(|c| c.is_ascii_digit())
    {
        return None;
    }
    let body = rest[close_paren + 2..].trim();
    let close_bracket = body.rfind(']')?;
    if close_bracket != body.len() - 1 {
        return None;
    }
    let open_bracket = body.rfind(" [")?;
    let name = body[..open_bracket].trim().to_string();
    let id = body[open_bracket + 2..close_bracket].trim().to_string();
    if name.is_empty() || id.is_empty() {
        return None;
    }
    Some((name, id))
}

fn parse_upgrade_line(line: &str) -> Option<(String, String)> {
    let close = line.rfind(']')?;
    if close != line.len() - 1 {
        return None;
    }
    let open = line.rfind(" [")?;
    let source = line[..open].trim().to_string();
    let ver = line[open + 2..close].trim().to_string();
    if source.is_empty() || ver.is_empty() {
        return None;
    }
    Some((source, ver))
}

/// `list --details`와 `list --upgrade-available --include-unknown --details` 결과를 병합한다.
/// `available_version`은 `upgrade_entries`에서만 채워 `winget upgrade --include-unknown` 결과와 정확히 일치시킨다.
pub fn combine_winget_lists(
    all_entries: Vec<WingetRawEntry>,
    upgrade_entries: Vec<WingetRawEntry>,
) -> Vec<WingetRawEntry> {
    let mut by_id: HashMap<String, WingetRawEntry> = HashMap::new();
    let mut order = Vec::new();
    for mut entry in all_entries {
        entry.available_version = None;
        entry.upgrade_source = None;
        let key = entry.id.to_ascii_lowercase();
        if !by_id.contains_key(&key) {
            order.push(key.clone());
        }
        by_id.insert(key, entry);
    }
    for up in upgrade_entries {
        let key = up.id.to_ascii_lowercase();
        if let Some(existing) = by_id.get_mut(&key) {
            if up.available_version.is_some() {
                existing.available_version = up.available_version;
                existing.upgrade_source = up.upgrade_source;
            }
            if existing.local_identifier.is_none() {
                existing.local_identifier = up.local_identifier;
            }
            if existing.product_code.is_none() {
                existing.product_code = up.product_code;
            }
            if existing.installed_location.is_none() {
                existing.installed_location = up.installed_location;
            }
            if existing.publisher.is_none() {
                existing.publisher = up.publisher;
            }
            if existing.installed_scope.is_none() {
                existing.installed_scope = up.installed_scope;
            }
            if existing.installer_category.is_none() {
                existing.installer_category = up.installer_category;
            }
        } else {
            order.push(key.clone());
            by_id.insert(key, up);
        }
    }
    order.into_iter().filter_map(|k| by_id.remove(&k)).collect()
}

/// winget 전체 목록과 업그레이드 가능 목록(`--include-unknown`)을 병렬 조회한다.
/// 형식 불일치나 실행 실패 시 빈 목록을 정상으로 간주하지 않고 오류를 반환한다.
pub async fn scan_winget() -> (Vec<WingetRawEntry>, Option<Message>) {
    let mut errors = Vec::new();
    let (all_res, up_res) = tokio::join!(
        run_winget(&[
            "list",
            "--details",
            "--output-locale",
            "en-US",
            "--disable-interactivity",
            "--accept-source-agreements",
        ]),
        run_winget(&[
            "list",
            "--upgrade-available",
            "--include-unknown",
            "--details",
            "--output-locale",
            "en-US",
            "--disable-interactivity",
            "--accept-source-agreements",
        ])
    );

    let all_entries = match all_res.and_then(|text| parse_winget_details(&text, false)) {
        Ok(items) => items,
        Err(err) => {
            errors.push(msg!(WingetListFailed, detail = err));
            Vec::new()
        }
    };
    let upgrade_entries = match up_res.and_then(|text| parse_winget_details(&text, true)) {
        Ok(items) => items,
        Err(err) => {
            errors.push(msg!(WingetUpgradeListFailed, detail = err));
            Vec::new()
        }
    };
    let error = errors
        .into_iter()
        .reduce(|first, second| msg!(WingetBothFailed, first = first, second = second));
    (combine_winget_lists(all_entries, upgrade_entries), error)
}

/// `winget show --id <id> --exact --output-locale en-US` 출력에서 패키지 설명 원문을 추출한다.
pub fn parse_winget_show_description(output: &str) -> Option<String> {
    let mut lines = output.lines().peekable();
    let mut short_desc: Option<String> = None;

    while let Some(raw_line) = lines.next() {
        let line = raw_line.trim_end_matches('\r');
        if line.starts_with([' ', '\t']) {
            continue;
        }
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let key_trimmed = key.trim();
        if key_trimmed != "Description" && key_trimmed != "Short Description" {
            continue;
        }
        let mut parts = Vec::new();
        let first = value.trim();
        if !first.is_empty() {
            parts.push(first.to_string());
        }
        while let Some(next_raw) = lines.peek() {
            let next_line = next_raw.trim_end_matches('\r');
            if next_line.trim().is_empty() {
                lines.next();
                continue;
            }
            if next_line.starts_with([' ', '\t']) {
                parts.push(next_line.trim().to_string());
                lines.next();
            } else {
                break;
            }
        }
        let combined = parts.join("\n").trim().to_string();
        if combined.is_empty() {
            continue;
        }
        if key_trimmed == "Description" {
            return Some(combined);
        }
        if short_desc.is_none() {
            short_desc = Some(combined);
        }
    }
    short_desc
}

/// winget 카탈로그 패키지의 소개 원문을 조회한다(실패 시 업데이트 확인을 막지 않고 `None` 반환).
pub async fn fetch_winget_description(package_id: &str) -> Option<String> {
    if !is_catalog_package_id(package_id) {
        return None;
    }
    let output = run_winget(&[
        "show",
        "--id",
        package_id,
        "--exact",
        "--output-locale",
        "en-US",
        "--disable-interactivity",
        "--accept-source-agreements",
    ])
    .await
    .ok()?;
    parse_winget_show_description(&output)
}

async fn run_winget(args: &[&str]) -> Result<String, Message> {
    let exe = resolve_winget_exe();
    let mut cmd = Command::new(&exe);
    cmd.args(args);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let output = cmd
        .output()
        .await
        .map_err(|e| msg!(WingetLaunchFailed, exe = exe, detail = e))?;
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    // 일부 항목이 없거나 경고가 섞여도 stdout에 결과가 있으면 파싱한다.
    if !output.status.success() && stdout.trim().is_empty() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(msg!(WingetExitCode, code = format!("{:?}", output.status.code()), detail = stderr));
    }
    Ok(stdout)
}

fn resolve_winget_exe() -> String {
    #[cfg(windows)]
    {
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            let candidate = std::path::PathBuf::from(local)
                .join("Microsoft")
                .join("WindowsApps")
                .join("winget.exe");
            if candidate.exists() {
                return candidate.to_string_lossy().to_string();
            }
        }
        "winget.exe".to_string()
    }
    #[cfg(not(windows))]
    {
        "winget".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_korean_names_unknown_and_less_than_versions() {
        let sample = "\
(1/4) 한글 터미널 도구 [Example.KoreanTerm]
Version: 1.24.0
Publisher: Example Org
Local Identifier: MSIX\\Example.KoreanTerm_1.24.0_x64__abc
Installer Category: msix
Installed Location: C:\\Apps\\KoreanTerm
Available Upgrades:
  winget [1.25.0]
(2/4) 긴 이름의 유틸리티 (x64) [Example.UnknownTool]
Version: Unknown
Publisher: Example
Local Identifier: ARP\\Machine\\X86\\UnknownTool
Installed Scope: Machine
Available Upgrades:
  winget [2.0.0]
(3/4) Sample Client [Example.Client]
Version: < 3.4.0.100
Origin Source: winget
Available Upgrades:
  winget [3.4.0.100]
(4/4) Plain Tool [ARP\\Machine\\X64\\PlainTool]
Version: 1.0.0
Installed Location: \"C:\\Program Files\\Plain Tool\"
";
        let items = parse_winget_details(sample, true).expect("valid details output");
        assert_eq!(items.len(), 4);
        assert_eq!(items[0].name, "한글 터미널 도구");
        assert_eq!(items[0].id, "Example.KoreanTerm");
        assert_eq!(items[0].available_version.as_deref(), Some("1.25.0"));
        assert_eq!(items[0].upgrade_source.as_deref(), Some("winget"));

        assert_eq!(items[1].version.as_deref(), Some("Unknown"));
        assert_eq!(items[1].available_version.as_deref(), Some("2.0.0"));

        assert_eq!(items[2].version.as_deref(), Some("< 3.4.0.100"));
        assert!(is_catalog_package_id(&items[2].id));

        assert_eq!(
            items[3].installed_location.as_deref(),
            Some(r"C:\Program Files\Plain Tool")
        );
        assert!(!is_catalog_package_id(&items[3].id));
    }

    #[test]
    fn combines_full_and_upgrade_lists_without_losing_unknown_only_items() {
        let all = parse_winget_details(
            "(1/2) App A [Acme.AppA]\nVersion: 1.0.0\nOrigin Source: winget\n(2/2) SideBySide [Acme.Runtime]\nVersion: 1.0\nAvailable Upgrades:\n  winget [2.0]\n",
            false,
        )
        .unwrap();
        let up = parse_winget_details(
            "(1/2) App A [Acme.AppA]\nVersion: 1.0.0\nAvailable Upgrades:\n  winget [1.2.0]\n(2/2) App B [Acme.AppB]\nVersion: Unknown\nAvailable Upgrades:\n  winget [3.0.0]\n",
            true,
        )
        .unwrap();
        let merged = combine_winget_lists(all, up);
        assert_eq!(merged.len(), 3);
        assert_eq!(merged[0].available_version.as_deref(), Some("1.2.0"));
        assert_eq!(merged[1].id, "Acme.Runtime");
        assert_eq!(merged[1].available_version, None);
        assert_eq!(merged[2].id, "Acme.AppB");
        assert_eq!(merged[2].available_version.as_deref(), Some("3.0.0"));
    }

    #[test]
    fn parses_winget_show_description_single_and_multiline() {
        let single = "Found Tool [Acme.Tool]\nVersion: 1.0\nDescription: A compact utility.\nHomepage: https://example.org\n";
        assert_eq!(
            parse_winget_show_description(single).as_deref(),
            Some("A compact utility.")
        );

        let multi = "Found Tool [Acme.Tool]\nDescription:\n  First line.\n  Second line.\nLicense: MIT\n";
        assert_eq!(
            parse_winget_show_description(multi).as_deref(),
            Some("First line.\nSecond line.")
        );

        let short_only = "Found Tool [Acme.Tool]\nShort Description: Short text.\nTags:\n  cli\n";
        assert_eq!(
            parse_winget_show_description(short_only).as_deref(),
            Some("Short text.")
        );

        assert_eq!(parse_winget_show_description("Found Tool [Acme.Tool]\nVersion: 1.0\n"), None);
    }

    #[test]
    fn rejects_unexpected_winget_formats_instead_of_returning_empty() {
        let table = "Name             Id               Version   Available\n----------------------------------------------------\nSample           Acme.Sample      1.0.0     2.0.0\n";
        assert!(parse_winget_details(table, false).is_err());

        let localized_fields = "(1/1) Sample [Acme.Sample]\n버전: 1.0.0\n게시자: Acme\n";
        assert!(parse_winget_details(localized_fields, false).is_err());

        let missing_upgrades = "(1/1) Sample [Acme.Sample]\nVersion: 1.0.0\nPublisher: Acme\n";
        assert!(parse_winget_details(missing_upgrades, true).is_err());

        assert_eq!(
            parse_winget_details("No applicable update found.", true).unwrap(),
            vec![]
        );
    }
}
