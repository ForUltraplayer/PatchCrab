//! @file winget.rs
//! @brief `winget list --details --output-locale en-US` 구조화 파싱 · 조회

use crate::message::{Message, MessageCode};
use std::collections::HashMap;
use std::time::Duration;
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
    pub installed_architecture: Option<String>,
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
/// 결과가 없다는 안내 문장은 화면 언어를 따르므로 여기서 판정하지 않는다.
pub fn parse_winget_details(
    output: &str,
    expect_upgrades: bool,
) -> Result<Vec<WingetRawEntry>, Message> {
    if output.trim().is_empty() {
        return Ok(Vec::new());
    }

    let mut entries = Vec::new();
    let mut current: Option<WingetRawEntry> = None;
    let mut in_upgrades = false;
    let mut non_header_lines = 0usize;
    let mut recognized_fields = 0usize;

    let mut lines = output.lines().filter(|line| !line.trim().is_empty()).peekable();
    while let Some(line) = lines.next() {
        let trimmed = line.trim();
        // 헤더 예: `(98/308) Sample App (x64) [Acme.SampleApp]`. 결과가 하나이면 `(1/1)` 없이 `이름 [ID]`만 나온다.
        let only = || {
            let has_details = lines.peek().is_some_and(|next| next.starts_with("Version:"));
            (current.is_none() && has_details).then(|| split_name_and_id(trimmed)).flatten()
        };
        if let Some((name, id)) = parse_header_line(trimmed).or_else(only) {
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
            "Installed Architecture" => {
                recognized_fields += 1;
                if !val.is_empty() {
                    entry.installed_architecture = Some(val.to_string());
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
    split_name_and_id(rest[close_paren + 2..].trim())
}

/// `Sample App (x64) [Acme.SampleApp]`
fn split_name_and_id(body: &str) -> Option<(String, String)> {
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
    // 모든 사용자용과 현재 사용자용이 함께 설치되어 있거나, 버전마다 따로 등록하는 프로그램이면 ID가 같은 항목이 여럿 나온다.
    // 하나로 합치면 뒤에 나온 이전 버전이 새 버전의 연결을 지우므로 제거 목록의 등록까지 같을 때만 같은 항목으로 본다.
    let key_of = |e: &WingetRawEntry| {
        let lower = |text: &Option<String>| text.as_deref().unwrap_or_default().to_ascii_lowercase();
        let entry = lower(&e.local_identifier);
        (e.id.to_ascii_lowercase(), lower(&e.installed_scope), if entry.starts_with(r"arp\") { entry } else { String::new() })
    };
    let mut by_id: HashMap<(String, String, String), WingetRawEntry> = HashMap::new();
    let mut order = Vec::new();
    for mut entry in all_entries {
        entry.available_version = None;
        entry.upgrade_source = None;
        let key = key_of(&entry);
        if !by_id.contains_key(&key) {
            order.push(key.clone());
        }
        by_id.insert(key, entry);
    }
    for up in upgrade_entries {
        let mut key = key_of(&up);
        // 한쪽 조회에만 설치 범위나 등록이 없으면 ID가 같은 항목이 하나일 때만 같은 것으로 본다.
        let compatible = |a: &str, b: &str| a == b || a.is_empty() || b.is_empty();
        if !by_id.contains_key(&key)
            && let [only] = order.iter().filter(|(id, ..)| *id == key.0).collect::<Vec<_>>().as_slice()
            && compatible(&key.1, &only.1)
            && compatible(&key.2, &only.2)
        {
            key = (*only).clone();
        }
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
            if existing.installed_architecture.is_none() {
                existing.installed_architecture = up.installed_architecture;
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

/// winget에서 읽은 설치 목록
#[derive(Debug, Default)]
pub struct WingetScan {
    pub entries: Vec<WingetRawEntry>,
    pub error: Option<Message>,
    /// 새 버전 목록을 읽었는지. 읽지 못했으면 새 버전이 적히지 않은 항목도 최신인지 알 수 없다.
    pub upgrades_read: bool,
}

/// winget 전체 목록과 업그레이드 가능 목록(`--include-unknown`)을 병렬 조회한다.
/// 형식 불일치나 실행 실패 시 빈 목록을 정상으로 간주하지 않고 오류를 반환한다.
pub async fn scan_winget() -> WingetScan {
    if cfg!(not(windows)) {
        return WingetScan { upgrades_read: true, ..Default::default() };
    }
    scan_winget_with(&resolve_winget_exe()).await
}

async fn scan_winget_with(exe: &str) -> WingetScan {
    let list = |options: &'static [&'static str]| {
        let args = [&["list"], options, &["--details", "--output-locale", "en-US", "--disable-interactivity", "--accept-source-agreements"]].concat();
        async move {
            retry_once(|| async {
                let output = run_exe_with_code(exe, &args).await?;
                parse_list_output(&output, !options.is_empty())
            })
            .await
        }
    };
    let (all, upgrades) = tokio::join!(list(&[]), list(&["--upgrade-available", "--include-unknown"]));
    let upgrades_read = upgrades.is_ok();
    let error = match (all.as_ref().err(), upgrades.as_ref().err()) {
        // 두 조회가 같은 이유로 실패하므로 한 번만 알린다.
        (Some(e), _) | (_, Some(e)) if e.find(MessageCode::WingetNotInstalled).is_some() => Some(msg!(WingetNotInstalled)),
        (Some(first), Some(second)) => Some(msg!(
            WingetBothFailed,
            first = msg!(WingetListFailed, detail = first),
            second = msg!(WingetUpgradeListFailed, detail = second)
        )),
        (Some(e), None) => Some(msg!(WingetListFailed, detail = e)),
        (None, Some(e)) => Some(msg!(WingetUpgradeListFailed, detail = e)),
        (None, None) => None,
    };
    WingetScan {
        entries: combine_winget_lists(all.unwrap_or_default(), upgrades.unwrap_or_default()),
        error,
        upgrades_read,
    }
}

/// winget 조회는 잠시 실패했다가 곧 정상으로 돌아올 때가 있다. 설치되어 있지 않은 것은 다시 해도 같다.
const RETRY_DELAY: Duration = Duration::from_millis(if cfg!(test) { 20 } else { 2000 });

async fn retry_once<T, F: Future<Output = Result<T, Message>>>(query: impl Fn() -> F) -> Result<T, Message> {
    match query().await {
        Err(e) if e.find(MessageCode::WingetNotInstalled).is_none() => {
            tokio::time::sleep(RETRY_DELAY).await;
            query().await
        }
        done => done,
    }
}

/// 목록 조회의 성공과 실패를 가린다. 안내 문장은 화면 언어를 따르므로 문장의 뜻으로 판정하지 않는다.
fn parse_list_output(output: &WingetOutput, only_upgrades: bool) -> Result<Vec<WingetRawEntry>, Message> {
    let WingetOutput { code, stdout, stderr } = output;
    if *code == Some(EXIT_NO_APPLICATIONS_FOUND) {
        return Ok(Vec::new());
    }
    let failed = |detail: &str| Err(exit_error(*code, detail));
    let lines = || stdout.lines().map(str::trim).filter(|line| !line.is_empty());
    // 출처를 검색하지 못하면 그 결과를 빼고 종료 코드 0으로 끝난다. 이때 목록보다 먼저 나오는 경고는 어느 언어에서나 출처 이름으로 끝난다.
    if let Some(warning) = lines()
        .take_while(|line| !line.ends_with(']'))
        .find(|line| line.trim_end_matches(['\'', '"', '.']).ends_with("winget"))
    {
        return failed(warning);
    }
    // 새 버전이 없으면 종료 코드 0과 안내 문장만 나온다. 표나 항목이 있으면 형식이 바뀐 것이다.
    let is_sentence = |line: &str| !line.ends_with(']') && !line.starts_with("---");
    if only_upgrades && *code == Some(0) && lines().next().is_some() && lines().all(is_sentence) {
        return Ok(Vec::new());
    }
    match parse_winget_details(stdout, only_upgrades) {
        // 경고가 섞여 실패로 끝나도 목록이 끝까지 나왔으면 쓴다.
        Ok(entries) if !entries.is_empty() && (*code == Some(0) || entries.len() >= listed_total(stdout)) => Ok(entries),
        Err(e) if *code == Some(0) => Err(e),
        _ => failed(if stderr.is_empty() { lines().next().unwrap_or_default() } else { stderr }),
    }
}

/// `(98/308)`의 뒤쪽 수
fn listed_total(stdout: &str) -> usize {
    let header = stdout.lines().map(str::trim).find(|line| parse_header_line(line).is_some());
    header.and_then(|line| line.split_once('/')?.1.split_once(')')?.0.parse().ok()).unwrap_or(1)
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

/// `APPINSTALLER_CLI_ERROR_NO_APPLICATIONS_FOUND`. 안내 문장은 화면 언어를 따르므로 종료 코드로 판정한다.
const EXIT_NO_APPLICATIONS_FOUND: i32 = -1978335212;

/// ID 하나를 `--id --exact`로 조회한다. 설치본이 없으면 빈 목록, 조회하지 못하면 오류이다.
/// 스토어 앱처럼 다른 출처일 수 있으면 `source`를 비운다.
pub async fn query_installed_id(package_id: &str, source: Option<&str>) -> Result<Vec<WingetRawEntry>, Message> {
    query_installed_id_with(&resolve_winget_exe(), package_id, source).await
}

/// 실패하면 잠시 뒤 한 번 더 조회한다.
pub async fn query_installed_id_twice(exe: &str, package_id: &str, source: Option<&str>) -> Result<Vec<WingetRawEntry>, Message> {
    retry_once(|| query_installed_id_with(exe, package_id, source)).await
}

/// 시험에서 실제 winget 대신 `exe`를 실행한다.
pub async fn query_installed_id_with(
    exe: &str,
    package_id: &str,
    source: Option<&str>,
) -> Result<Vec<WingetRawEntry>, Message> {
    let mut args = vec![
        "list",
        "--id",
        package_id,
        "--exact",
        "--details",
        "--output-locale",
        "en-US",
        "--disable-interactivity",
        "--accept-source-agreements",
    ];
    args.extend(source.iter().flat_map(|s| ["--source", s]));
    // 동시에 여러 번 실행하면 아무 출력 없이 끝날 때가 있다. 설치되지 않은 것과 구분한다.
    parse_list_output(&run_exe_with_code(exe, &args).await?, false)
}

/// 설치본 하나를 제거하고 종료 코드를 돌려준다.
pub async fn uninstall_id(package_id: &str) -> Result<Option<i32>, Message> {
    run_winget_with_code(&[
        "uninstall",
        "--id",
        package_id,
        "--exact",
        "--disable-interactivity",
        "--accept-source-agreements",
    ])
    .await
    .map(|output| output.code)
}

/// `winget search --name` 표 원문. 찾은 패키지가 없으면 빈 문자열이다.
pub async fn search_by_name(query: &str) -> Result<String, Message> {
    let WingetOutput { code, stdout, stderr } = run_winget_with_code(&[
        "search",
        "--name",
        query,
        "--source",
        "winget",
        "--disable-interactivity",
        "--accept-source-agreements",
    ])
    .await?;
    match code {
        Some(0) => Ok(stdout),
        Some(EXIT_NO_APPLICATIONS_FOUND) => Ok(String::new()),
        _ => Err(exit_error(code, &format!("{} {}", stdout.trim(), stderr.trim()))),
    }
}

/// 소개 조회용. 경고가 섞여 실패로 끝나도 출력에 결과가 있으면 쓴다.
async fn run_winget(args: &[&str]) -> Result<String, Message> {
    let WingetOutput { code, stdout, stderr } = run_winget_with_code(args).await?;
    if code != Some(0) && stdout.trim().is_empty() {
        return Err(exit_error(code, &stderr));
    }
    Ok(stdout)
}

/// winget의 오류는 음수 종료 코드라 문서에 적힌 16진수를 함께 보여 준다.
fn exit_error(code: Option<i32>, detail: &str) -> Message {
    let code = match code {
        Some(code) if code < 0 => format!("{code} (0x{code:08X})"),
        Some(code) => code.to_string(),
        None => "-".to_string(),
    };
    match detail.trim() {
        "" => msg!(WingetExitCodeOnly, code = code),
        detail => msg!(WingetExitCode, code = code, detail = detail),
    }
}

struct WingetOutput {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

/// 종료 코드의 뜻은 명령마다 다르므로 판정하지 않고 그대로 돌려준다. 실행하지 못한 것만 오류이다.
async fn run_winget_with_code(args: &[&str]) -> Result<WingetOutput, Message> {
    run_exe_with_code(&resolve_winget_exe(), args).await
}

async fn run_exe_with_code(exe: &str, args: &[&str]) -> Result<WingetOutput, Message> {
    let mut cmd = Command::new(exe);
    cmd.args(args);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let output = cmd
        .output()
        .await
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => msg!(WingetNotInstalled),
            _ => msg!(WingetLaunchFailed, exe = exe, detail = e),
        })?;
    Ok(WingetOutput {
        code: output.status.code(),
        stdout: String::from_utf8_lossy(&output.stdout).to_string(),
        stderr: String::from_utf8_lossy(&output.stderr).trim().to_string(),
    })
}

pub(super) fn resolve_winget_exe() -> String {
    #[cfg(test)]
    if let Some(exe) = tests::FAKE_WINGET.with(|exe| exe.borrow().clone()) {
        return exe;
    }
    crate::update::sys::resolve_winget_exe()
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

        assert!(list(Some(0), table, true).is_err() && list(Some(0), localized_fields, true).is_err());
    }

    fn list(code: Option<i32>, stdout: &str, only_upgrades: bool) -> Result<Vec<WingetRawEntry>, Message> {
        parse_list_output(&WingetOutput { code, stdout: stdout.into(), stderr: String::new() }, only_upgrades)
    }

    /// 문장은 winget 공개 소스의 언어별 자료에서 옮겼다.
    #[test]
    fn tells_no_updates_from_a_failure_in_any_display_language() {
        const FAILED: Option<i32> = Some(0x8A15_0001_u32 as i32);
        for (none, warning, unexpected) in [
            ("No installed package found matching input criteria.", "Failed when searching source; results will not be included: winget", "An unexpected error occurred while executing the command:"),
            ("입력 조건과 일치하는 설치된 패키지를 찾을 수 없습니다.", "원본을 검색하는 동안 실패했습니다. 결과가 포함되지 않습니다. winget", "명령을 실행하는 동안 예기치 않은 오류가 발생했습니다."),
            ("入力条件に一致するインストール済みのパッケージが見つかりませんでした。", "ソースの検索中にエラーが発生しました;結果は含まれません: winget", "コマンドの実行中に予期しないエラーが発生しました:"),
            ("Non è stato trovato alcun pacchetto installato.", "Errore durante la ricerca nell'origine; i risultati non verranno inclusi: 'winget'", "Si è verificato un errore imprevisto durante l'esecuzione del comando:"),
        ] {
            assert_eq!(list(Some(0), none, true), Ok(vec![]));
            let pinned = format!("{none}\r\n2 package(s) have pins that prevent upgrade. Use the 'winget pin' command to view and edit pins.\r\n");
            assert_eq!(list(Some(0), &pinned, true), Ok(vec![]));
            // 전체 목록이 비는 것은 정상이 아니다.
            assert!(list(Some(0), none, false).is_err());
            assert!(list(FAILED, unexpected, true).is_err() && list(FAILED, none, true).is_err() && list(FAILED, "", true).is_err());
            let entry = "(1/1) Sample [Acme.Sample]\nVersion: 1.0\nAvailable Upgrades:\n  winget [2.0]\n";
            assert!(list(Some(0), &format!("{warning}\n{none}"), true).is_err());
            assert!(list(Some(0), &format!("{warning}\n{entry}"), true).is_err() && list(Some(0), &format!("{warning}\n{entry}"), false).is_err());
            // 스토어를 막아 둔 PC에서도 winget 패키지의 결과는 쓴다.
            assert_eq!(list(Some(0), &format!("{}\n{entry}", warning.replace("winget", "msstore")), true).unwrap().len(), 1);
        }
        // 실패로 끝났으면 목록이 끝까지 나왔을 때만 쓴다.
        let first = "(1/2) A [Acme.A]\nVersion: 1.0\nAvailable Upgrades:\n  winget [2.0]\n";
        assert!(list(FAILED, first, true).is_err());
        assert_eq!(list(FAILED, &format!("{first}(2/2) B [Acme.B]\nVersion: 1.0\nAvailable Upgrades:\n  winget [2.0]\n"), true).unwrap().len(), 2);
    }

    /// 실제 winget 1.30은 결과가 하나이면 개수를 적지 않는다.
    #[test]
    fn reads_a_list_with_exactly_one_update() {
        let found = list(Some(0), "Sample [x64] [Acme.Sample]\r\nVersion: 1.0\r\nOrigin Source: winget\r\nAvailable Upgrades:\r\n  winget [2.0]\r\n", true).unwrap();
        assert_eq!((found.len(), found[0].id.as_str(), found[0].name.as_str()), (1, "Acme.Sample", "Sample [x64]"));
        assert_eq!(found[0].available_version.as_deref(), Some("2.0"));
    }

    /// 부를 때마다 차례로 정해진 결과를 내는 가짜 winget. 전체 목록과 새 버전 목록을 따로 센다.
    #[cfg(windows)]
    fn fake_lists(dir: &std::path::Path, all: &[(&str, i32)], upgrades: &[(&str, i32)]) -> String {
        for (kind, steps) in [("all", all), ("up", upgrades)] {
            for (i, (text, code)) in steps.iter().enumerate() {
                std::fs::write(dir.join(format!("{kind}{i}.txt")), text).unwrap();
                std::fs::write(dir.join(format!("{kind}{i}.code")), code.to_string()).unwrap();
            }
        }
        let script = "@echo off\r\nsetlocal enabledelayedexpansion\r\nset kind=all\r\nif \"%2\"==\"--upgrade-available\" set kind=up\r\n\
            set n=0\r\n:next\r\nif exist \"%~dp0!kind!!n!.ran\" (set /a n+=1\r\ngoto next)\r\n\
            type nul > \"%~dp0!kind!!n!.ran\"\r\nset /p code=<\"%~dp0!kind!!n!.code\"\r\ntype \"%~dp0!kind!!n!.txt\"\r\nexit /b !code!\r\n";
        let exe = dir.join("winget.cmd");
        std::fs::write(&exe, script).unwrap();
        exe.to_string_lossy().into_owned()
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn retries_a_failed_list_once_and_never_calls_a_failure_up_to_date() {
        let all = "(1/2) A [Acme.A]\nVersion: 1.0\n(2/2) B [Acme.B]\nVersion: 1.0\n";
        let up = "A [Acme.A]\nVersion: 1.0\nAvailable Upgrades:\n  winget [2.0]\n";
        let failed = ("명령을 실행하는 동안 예기치 않은 오류가 발생했습니다.", 0x8A15_0001_u32 as i32);
        let runs = |dir: &std::path::Path, kind: &str| (0..5).filter(|i| dir.join(format!("{kind}{i}.ran")).exists()).count();

        // 한 번 실패 뒤 성공: 성공한 쪽은 다시 부르지 않는다.
        let dir = tempfile::tempdir().unwrap();
        let scan = scan_winget_with(&fake_lists(dir.path(), &[(all, 0)], &[failed, (up, 0)])).await;
        assert_eq!((scan.error, scan.upgrades_read, scan.entries.len()), (None, true, 2));
        assert_eq!(scan.entries[0].available_version.as_deref(), Some("2.0"));
        assert_eq!((runs(dir.path(), "all"), runs(dir.path(), "up")), (1, 2));

        // 계속 실패: 두 번만 부르고, 읽은 설치 목록은 살리되 새 버전은 모르는 것으로 둔다.
        let dir = tempfile::tempdir().unwrap();
        let scan = scan_winget_with(&fake_lists(dir.path(), &[(all, 0)], &[failed, failed, (up, 0)])).await;
        assert_eq!((scan.upgrades_read, scan.entries.len(), runs(dir.path(), "up")), (false, 2, 2));
        let error = scan.error.unwrap();
        assert!(error.code == MessageCode::WingetUpgradeListFailed && error.to_string().contains("-1978335231 (0x8A150001)"), "{error}");

        // 둘 다 계속 실패
        let dir = tempfile::tempdir().unwrap();
        let scan = scan_winget_with(&fake_lists(dir.path(), &[failed, failed], &[failed, failed])).await;
        assert_eq!((scan.error.unwrap().code, scan.upgrades_read, scan.entries.len()), (MessageCode::WingetBothFailed, false, 0));

        // 새 버전이 없는 일본어 Windows
        let dir = tempfile::tempdir().unwrap();
        let none = "入力条件に一致するインストール済みのパッケージが見つかりませんでした。";
        let scan = scan_winget_with(&fake_lists(dir.path(), &[(all, 0)], &[(none, 0)])).await;
        assert_eq!((scan.error, scan.upgrades_read, runs(dir.path(), "up")), (None, true, 1));
    }

    #[test]
    fn reads_single_result_without_a_counter() {
        let single = "Sample Editor 3.2.6 [Acme.SampleEditor.3]\r\nVersion: 3.2.6.0\r\nPublisher: Acme\r\n\
                      Local Identifier: ARP\\Machine\\X64\\SampleEditor_is1\r\nProduct Code: sampleeditor_is1\r\n\
                      Available Upgrades:\r\n  winget [3.2.8.0]\r\n\r\n";
        let found = list(Some(0), single, false).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].local_identifier.as_deref(), Some(r"ARP\Machine\X64\SampleEditor_is1"));
        assert_eq!(found[0].available_version.as_deref(), Some("3.2.8.0"));

        let several = "(1/2) Sample [Acme.Sample]\nVersion: 1.0\n\n(2/2) Sample [Acme.Sample]\nVersion: 2.0\n";
        assert_eq!(list(Some(0), several, false).unwrap().len(), 2);

        // 설치본이 없는 것은 종료 코드로만 판정한다. 출력이 없거나 형식을 모르면 조회 실패이다.
        let localized = "입력 조건과 일치하는 설치된 패키지를 찾을 수 없습니다.";
        let none = list(Some(EXIT_NO_APPLICATIONS_FOUND), localized, false);
        assert_eq!(none, Ok(Vec::new()));
        assert!(list(Some(1), "", false).is_err());
        assert!(list(Some(0), localized, false).is_err());
    }

    thread_local! {
        /// 출력 없이 정해진 코드로 끝나는 가짜 winget
        pub(super) static FAKE_WINGET: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn keeps_exit_codes_when_winget_prints_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let fake = dir.path().join("winget.cmd");
        let exits_with = |code: u32| {
            std::fs::write(&fake, format!("@exit /b {}\r\n", code as i32)).unwrap();
            FAKE_WINGET.with(|exe| *exe.borrow_mut() = Some(fake.to_string_lossy().into_owned()));
        };
        exits_with(0x8A15_010C);
        assert_eq!(uninstall_id("Acme.Sample").await, Ok(Some(0x8A15_010Cu32 as i32)));
        exits_with(EXIT_NO_APPLICATIONS_FOUND as u32);
        assert_eq!(query_installed_id("Acme.Sample", None).await, Ok(Vec::new()));
        assert_eq!(search_by_name("Sample").await, Ok(String::new()));
        // 이유를 모르는 빈 출력은 "설치되지 않음"이 아니라 조회 실패이다.
        exits_with(1);
        assert!(query_installed_id("Acme.Sample", None).await.is_err());
        assert!(run_winget(&["list"]).await.is_err());
        FAKE_WINGET.with(|exe| *exe.borrow_mut() = None);
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn a_pc_without_winget_is_reported_once() {
        FAKE_WINGET.with(|exe| *exe.borrow_mut() = Some(r"C:\patchcrab-no-such-folder\winget.exe".into()));
        let scan = scan_winget().await;
        FAKE_WINGET.with(|exe| *exe.borrow_mut() = None);
        assert_eq!((scan.entries.len(), scan.upgrades_read, scan.error), (0, false, Some(msg!(WingetNotInstalled))));
    }

    #[test]
    fn keeps_both_scopes_of_one_package_and_matches_each_new_version() {
        let entry = |scope: Option<&str>, arp: &str, available: Option<&str>| WingetRawEntry {
            id: "Acme.Sample".into(),
            name: "샘플".into(),
            local_identifier: Some(arp.into()),
            installed_scope: scope.map(Into::into),
            available_version: available.map(Into::into),
            ..Default::default()
        };
        let (machine, user) = (r"ARP\Machine\X64\Sample", r"ARP\User\X64\Sample");
        let both = combine_winget_lists(
            vec![entry(Some("Machine"), machine, None), entry(Some("User"), user, None)],
            vec![entry(Some("User"), user, Some("2.0"))],
        );
        let found: Vec<_> = both.iter().map(|e| (e.local_identifier.as_deref(), e.available_version.as_deref())).collect();
        assert_eq!(found, [(Some(machine), None), (Some(user), Some("2.0"))]);
        // 한쪽 조회에 범위가 없어도 하나뿐이면 같은 항목이다.
        let one = combine_winget_lists(vec![entry(Some("User"), user, None)], vec![entry(None, user, Some("2.0"))]);
        assert_eq!((one.len(), one[0].available_version.as_deref()), (1, Some("2.0")));
    }
}
