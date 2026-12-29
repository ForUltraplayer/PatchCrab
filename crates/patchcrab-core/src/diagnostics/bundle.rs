//! @file bundle.rs
//! @brief 제보할 때 붙이는 진단 파일(ZIP)과 짧은 문제 정보
//!
//! 문제가 난 프로그램의 자료만 넣는다. 메모, 받은 파일의 출처, 다른 프로그램의 이름은 넣지 않는다.
//! 만들기만 하고 어디에도 보내지 않는다.

use super::log::log_files;
use super::redact::Redactor;
use super::run::{PRIVATE, is_private_tool};
use super::winget_log::excerpt_dir;
use crate::detect::{tool_command, winget_manifest};
use crate::github::GitHubClient;
use crate::model::{AppConfig, AppEntry, InventorySnapshot, PackageManager, SCHEMA_VERSION};
use crate::state::{ApiCache, AppPaths, CacheStore, InventoryStore};
use crate::product::{COMMAND, NAME, REPOSITORY};
use crate::update::backup::{HistoryOutcome, HistoryRecord, HistoryStore};
use crate::update::runner::UpdatePlan;
use crate::update::sys;
use crate::{PatchCrabError, DEFAULT_CACHE_TTL_SECS, Result, load_config};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// 빌드할 때의 커밋. Git 없이 빌드하면 `unknown`이다.
pub const COMMIT: &str = env!("PATCHCRAB_COMMIT");
/// 저장소를 공개하기 전에는 제보하기 단추를 보여 주지 않는다.
pub const REPORTS_OPEN: bool = true;
/// 문제가 난 프로그램을 고를 때 볼 최근 기록의 수
const RECENT_RECORDS: usize = 50;
const MAX_LOG_LINES: usize = 3000;
const TOOL_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Default)]
pub struct Options<'a> {
    /// 지정하지 않으면 최근 기록에서 마지막 결과가 실패한 프로그램을 넣는다.
    pub app_id: Option<&'a str>,
    /// 전체 프로그램의 요약도 넣는다. 화면에는 없고 CLI에서만 고를 수 있다.
    pub all_apps: bool,
    pub language: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BundleFile {
    pub name: String,
    pub bytes: usize,
    #[serde(skip)]
    text: String,
}

/// 만들기 전에 보여 줄 내용. 저장할 때 다시 모으지 않고 이 내용을 그대로 쓴다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Bundle {
    pub files: Vec<BundleFile>,
    pub total_bytes: usize,
    /// 가린 곳의 수
    pub redactions: usize,
    /// 자료를 넣은 프로그램의 이름
    pub apps: Vec<String>,
}

struct Builder {
    redactor: Redactor,
    files: Vec<BundleFile>,
    redactions: usize,
}

impl Builder {
    fn push(&mut self, name: &str, text: String) {
        // 로그를 쓸 때 이미 가린 곳도 사용자에게는 가려진 곳이다.
        self.redactions += ["<user>", "<computer>", "<domain>", "<redacted>", "<sid>", "<email>", "<repo>", "<internal>", "<server>", "<folder>", PRIVATE]
            .iter()
            .map(|mark| text.matches(mark).count())
            .sum::<usize>();
        self.files.push(BundleFile { name: name.to_string(), bytes: text.len(), text });
    }

    fn json(&mut self, name: &str, mut value: Value) {
        self.redactor.apply_json(&mut value);
        self.push(name, serde_json::to_string_pretty(&value).unwrap_or_default());
    }
}

pub async fn build(paths: &AppPaths, options: &Options<'_>) -> Result<Bundle> {
    let snapshot = InventoryStore::new(paths.inventory_path()).load().ok().flatten();
    let apps = snapshot.as_ref().map_or(&[][..], |s| s.apps.as_slice());
    let config = load_config(paths).unwrap_or_default();
    let history = HistoryStore::new(paths.history_path()).load().unwrap_or_default();
    // 업데이트하다 없어진 프로그램은 목록에 없고 기록에만 있다.
    if let Some(id) = options.app_id
        && !apps.iter().any(|a| a.id == id)
        && !history.iter().any(|r| r.app_id == id)
    {
        return Err(PatchCrabError::NotFound(crate::message::Message::external(id)));
    }
    let targets = targets(options.app_id, &history);
    let cache = CacheStore::new(paths.cache_path()).load().unwrap_or_default();
    let has_token = GitHubClient::new(ApiCache::default(), DEFAULT_CACHE_TTL_SECS).is_ok_and(|c| c.has_token());
    // 인증 없이 읽은 저장소는 공개된 것이다. 인증이 있으면 GitHub가 공개라고 답한 것만 이름을 남긴다.
    let public = cache.repos.values().filter(|r| r.private.map_or(!has_token, |private| !private));
    let redactor = Redactor::system().allow_repos(public.map(|r| r.full_name.clone()));
    let mut out = Builder { redactor, files: Vec::new(), redactions: 0 };

    out.json("system.json", system(options.language, &config, snapshot.as_ref(), has_token).await);
    let selected: Vec<&AppEntry> = apps.iter().filter(|a| targets.contains(a.id.as_str())).collect();
    if !selected.is_empty() {
        let public = |full: &str| cache_is_public(&cache, full, has_token);
        out.json("apps.json", selected.iter().map(|a| summary(a, &public)).collect());
        let plans: Vec<Value> = selected.iter().filter_map(|a| last_plan_item(paths, a)).collect();
        if !plans.is_empty() {
            out.json("plan.json", plans.into());
        }
    }
    let records: Vec<&HistoryRecord> =
        history.iter().take(RECENT_RECORDS).filter(|r| targets.contains(r.app_id.as_str())).collect();
    if !records.is_empty() {
        out.json("history.json", records.iter().map(|r| record_value(r, is_private_record(r, apps))).collect());
    }
    let run_ids: HashSet<&str> = records.iter().filter_map(|r| r.run_id.as_deref()).collect();
    let lines: Vec<String> = log_lines(paths, &targets, &run_ids)
        .into_iter()
        .map(|mut event| {
            out.redactor.apply_json(&mut event);
            event.to_string()
        })
        .collect();
    if !lines.is_empty() {
        out.push("log.jsonl", lines.join("\n"));
    }
    records
        .iter()
        .filter_map(|r| r.winget_log.as_deref())
        // 기록 파일이 고쳐졌어도 이 폴더 밖의 파일은 읽지 않는다.
        .filter(|name| Path::new(name).components().count() == 1)
        .filter_map(|name| Some((name, fs::read_to_string(excerpt_dir(paths).join(name)).ok()?)))
        .for_each(|(name, text)| {
            let text = out.redactor.apply(&text).text;
            out.push(&format!("winget/{name}"), text);
        });
    if options.all_apps {
        let public = |full: &str| cache_is_public(&cache, full, has_token);
        out.json("all-apps.json", apps.iter().map(|a| summary(a, &public)).collect());
    }
    let mut listed: HashSet<&str> = selected.iter().map(|a| a.id.as_str()).collect();
    let gone = records.iter().filter(|r| listed.insert(r.app_id.as_str())).map(|r| r.app_name.clone());
    Ok(Bundle {
        total_bytes: out.files.iter().map(|f| f.bytes).sum(),
        redactions: out.redactions,
        apps: selected.iter().map(|a| a.name.clone()).chain(gone).collect(),
        files: out.files,
    })
}

impl Bundle {
    pub fn write(&self, target: &Path) -> Result<()> {
        if !target.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip")) {
            return Err(PatchCrabError::InvalidInput(msg!(DiagnosticsNeedZip)));
        }
        self.write_zip(target).map_err(|e| PatchCrabError::Command(msg!(DiagnosticsWriteFailed, detail = e)))
    }

    fn write_zip(&self, target: &Path) -> zip::result::ZipResult<()> {
        if let Some(parent) = target.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(parent)?;
        }
        let mut zip = ZipWriter::new(File::create(target)?);
        for file in &self.files {
            zip.start_file(&file.name, SimpleFileOptions::default())?;
            zip.write_all(file.text.as_bytes())?;
        }
        zip.finish()?;
        Ok(())
    }
}

fn cache_is_public(cache: &ApiCache, full_name: &str, has_token: bool) -> bool {
    cache
        .repos
        .get(&full_name.to_ascii_lowercase())
        .is_some_and(|r| r.private.map_or(!has_token, |private| !private))
}

/// 프로그램마다 마지막 결과만 본다. 실패한 뒤 다시 해서 성공했으면 문제가 난 프로그램이 아니다.
fn targets<'a>(app_id: Option<&'a str>, history: &'a [HistoryRecord]) -> HashSet<&'a str> {
    if let Some(id) = app_id {
        return HashSet::from([id]);
    }
    let mut seen = HashSet::new();
    history
        .iter()
        .take(RECENT_RECORDS)
        .filter(|r| seen.insert(r.app_id.as_str()))
        .filter(|r| matches!(r.outcome, HistoryOutcome::Failed | HistoryOutcome::NeedsVerification))
        .map(|r| r.app_id.as_str())
        .collect()
}

/// 대상 프로그램과 그 실행의 줄, 그리고 특정 프로그램의 것이 아닌 줄(시작, 확인, 오류)만 남긴다.
fn log_lines(paths: &AppPaths, targets: &HashSet<&str>, run_ids: &HashSet<&str>) -> Vec<Value> {
    let mut lines: Vec<Value> = log_files(paths)
        .iter()
        .rev()
        .filter_map(|path| fs::read_to_string(path).ok())
        .flat_map(|text| text.lines().filter_map(|line| serde_json::from_str::<Value>(line).ok()).collect::<Vec<_>>())
        .filter(|event| match event["app_id"].as_str() {
            Some(id) => targets.contains(id),
            None => event["run_id"].as_str().is_none_or(|id| run_ids.contains(id)),
        })
        .collect();
    lines.drain(..lines.len().saturating_sub(MAX_LOG_LINES));
    lines
}

/// 원인을 찾는 데 쓰는 값만 골라 넣는다. 새 필드가 생겨도 저절로 들어가지 않는다.
fn summary(app: &AppEntry, is_public: &dyn Fn(&str) -> bool) -> Value {
    if is_private_tool(app) {
        return json!({
            "name": PRIVATE,
            "management": app.management,
            "status_code": app.status_code,
            "origin": app.package.as_ref().map(|p| p.origin),
        });
    }
    let github = app.github.as_ref().map(|g| {
        json!({
            "full_name": if is_public(&g.full_name) { g.full_name.as_str() } else { "<repo>" },
            "owner_changed": g.owner_changed,
            "renamed": g.repo_renamed,
            "archived": g.archived,
        })
    });
    json!({
        "id": app.id,
        "name": app.name,
        "publisher": app.publisher,
        "installed_version": app.installed_version_raw,
        "latest_version": app.latest_version_raw,
        "status": app.status,
        "status_code": app.status_code,
        "management": app.management,
        "sources": app.sources,
        "installer_kind": app.installer_kind,
        "install_scope": app.install_scope,
        "arp_id": app.registry_arp_id,
        "install_location": app.install_location,
        "executable_path": app.executable_path,
        "executable_version": app.executable_version,
        "ignored": app.ignored,
        "protected": app.protected,
        "winget": app.winget,
        "other_winget": app.other_winget,
        "github": github,
        "release_tag": app.release.as_ref().filter(|_| github.is_some()).map(|r| &r.tag_name),
        "package": app.package.as_ref().map(|p| json!({
            "manager": p.manager, "name": p.name, "origin": p.origin, "latest_version": p.latest_version,
            "command_unavailable": p.command_unavailable,
        })),
        // 저장소 주소에는 회사 안에서만 쓰는 서버 이름이 있을 수 있어 넣지 않는다.
        "system_package": app.system_package.as_ref().map(|p| json!({
            "manager": p.manager, "name": p.name, "available_version": p.available_version, "revision": p.revision,
            "available_revision": p.available_revision, "user_install": p.user_install, "held": p.held, "phased": p.phased,
            "local": p.local, "index_time": p.index_time, "lookup_error": p.lookup_error,
        })),
        "check": {
            "checked_at": app.check_meta.checked_at,
            "stale_due_to_rate_limit": app.check_meta.stale_due_to_rate_limit,
            "rate_limit_reset_at": app.check_meta.rate_limit_reset_at,
            "error": app.check_meta.error,
        },
    })
}

/// 이 프로그램이 들어 있는 가장 최근 계획. 고른 파일과 다른 후보의 점수, 막힌 이유를 볼 수 있다.
fn last_plan_item(paths: &AppPaths, app: &AppEntry) -> Option<Value> {
    if is_private_tool(app) {
        return None;
    }
    let mut plans: Vec<_> = fs::read_dir(paths.plans_dir())
        .ok()?
        .flatten()
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    plans.sort_by(|a, b| b.0.cmp(&a.0));
    plans.into_iter().take(RECENT_RECORDS).find_map(|(_, path)| {
        let plan: UpdatePlan = serde_json::from_str(&fs::read_to_string(path).ok()?).ok()?;
        let item = plan.items.into_iter().find(|i| i.app_id == app.id)?;
        let mut value = serde_json::to_value(item).ok()?;
        // 실행 중인 프로세스는 이름(`running_processes`)만 남기고, 실행한 다른 프로그램과 경로는 뺀다.
        value.as_object_mut()?.remove("running");
        Some(json!({ "plan_id": plan.plan_id, "created_at": plan.created_at, "also_changed": plan.also_changed, "item": value }))
    })
}

/// 목록에서 없어진 npm · uv 도구는 공개된 것인지 확인할 수 없어 이름을 가린다.
fn is_private_record(record: &HistoryRecord, apps: &[AppEntry]) -> bool {
    match apps.iter().find(|a| a.id == record.app_id) {
        Some(app) => is_private_tool(app),
        None => matches!(record.method.as_str(), "npm" | "uv"),
    }
}

fn record_value(record: &HistoryRecord, private: bool) -> Value {
    let mut value = serde_json::to_value(record).unwrap_or_default();
    let Some(fields) = value.as_object_mut() else {
        return value;
    };
    // 코드와 값이 있으면 언어에 따라 달라지는 문장은 뺀다.
    for (sentence, code) in [("message", "message_i18n"), ("next_action", "next_action_i18n")] {
        if fields.contains_key(code) {
            fields.remove(sentence);
        }
    }
    if private {
        for name in ["app_id", "app_name", "artifact_name", "message", "message_i18n", "next_action", "next_action_i18n", "reinstall_command"] {
            if let Some(field) = fields.get_mut(name).filter(|v| !v.is_null()) {
                *field = PRIVATE.into();
            }
        }
    }
    value
}

async fn system(language: &str, config: &AppConfig, snapshot: Option<&InventorySnapshot>, has_token: bool) -> Value {
    let tool = |manager| async move {
        match tool_command::managers(manager).into_iter().next() {
            Some(exe) => command_version(&exe).await,
            None => None,
        }
    };
    let (platform, npm, uv) = tokio::join!(platform_tools(), tool(PackageManager::Npm), tool(PackageManager::Uv));
    let mut tools = json!({ "npm": npm, "uv": uv });
    platform.into_iter().for_each(|(name, version)| tools[name] = json!(version));
    let limited = snapshot.map(|s| {
        s.apps.iter().filter(|a| a.check_meta.stale_due_to_rate_limit).map(|a| a.check_meta.rate_limit_reset_at.clone()).collect::<Vec<_>>()
    });
    json!({
        "schema_version": SCHEMA_VERSION,
        "created_at": chrono::Utc::now().to_rfc3339(),
        "patchcrab": { "version": VERSION, "commit": COMMIT, "arch": std::env::consts::ARCH },
        (std::env::consts::OS): os_version(),
        "privileges": { "running_as_admin": sys::is_process_elevated(), "other_account": sys::is_other_account() },
        "tools": tools,
        "language": { "display": language, "code_pages": code_pages() },
        "github": {
            "authenticated": has_token,
            "rate_limited_apps": limited.as_ref().map(Vec::len),
            "rate_limit_reset_at": limited.and_then(|l| l.into_iter().flatten().max()),
        },
        "winget_manifest_cache": winget_manifest::has_local_cache(),
        // 폴더 이름, 연결한 저장소, 메모는 넣지 않고 개수만 적는다.
        "settings": {
            "min_release_age_days": config.min_release_age_days,
            "include_prerelease": config.include_prerelease,
            "show_download_archives": config.show_download_archives,
            "keep_backups": config.keep_backups,
            "backup_max_count": config.backup_max_count,
            "backup_max_mb": config.backup_max_mb,
            "portable_dirs": config.portable_dirs.len(),
            "links": config.links.len(),
            "ignored": config.ignored.len(),
        },
        "inventory": snapshot.map(|s| json!({
            "apps": s.apps.len(),
            "scanned_at": s.scanned_at,
            "checked_at": s.checked_at,
            "winget_error": s.winget_error_i18n,
            "tool_scan_errors": s.tool_scan_errors,
        })),
    })
}

async fn command_version(exe: &Path) -> Option<String> {
    let mut cmd = tokio::process::Command::new(exe);
    cmd.arg("--version").stdin(Stdio::null()).kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000);
    let output = tokio::time::timeout(TOOL_TIMEOUT, cmd.output()).await.ok()?.ok()?;
    let text = String::from_utf8_lossy(&output.stdout);
    text.lines().map(str::trim).find(|l| !l.is_empty()).map(|l| l.chars().take(60).collect())
}

#[cfg(windows)]
async fn platform_tools() -> Vec<(&'static str, Option<String>)> {
    vec![("winget", command_version(Path::new(&sys::resolve_winget_exe())).await), ("webview2", webview2_version())]
}

#[cfg(not(windows))]
async fn platform_tools() -> Vec<(&'static str, Option<String>)> {
    let version = |tool: &'static str| async move { command_version(&Path::new("/usr/bin").join(tool)).await };
    let (apt, flatpak, snap) = tokio::join!(version("apt-get"), version("flatpak"), version("snap"));
    vec![("apt", apt), ("flatpak", flatpak), ("snap", snap)]
}

#[cfg(windows)]
fn os_version() -> Value {
    use winreg::RegKey;
    use winreg::enums::HKEY_LOCAL_MACHINE;
    let key = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion").ok();
    let text = |name: &str| key.as_ref().and_then(|k| k.get_value::<String, _>(name).ok());
    json!({
        "build": text("CurrentBuildNumber"),
        "revision": key.as_ref().and_then(|k| k.get_value::<u32, _>("UBR").ok()),
        "display_version": text("DisplayVersion"),
        "edition": text("EditionID"),
        "arch": std::env::var("PROCESSOR_ARCHITEW6432").or_else(|_| std::env::var("PROCESSOR_ARCHITECTURE")).ok(),
    })
}

#[cfg(not(windows))]
fn os_version() -> Value {
    let release = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
    json!({
        "id": release_value(&release, "ID"),
        "version": release_value(&release, "VERSION_ID"),
        "name": release_value(&release, "PRETTY_NAME"),
        "kernel": std::fs::read_to_string("/proc/sys/kernel/osrelease").ok().map(|v| v.trim().to_string()),
        "desktop": std::env::var("XDG_CURRENT_DESKTOP").ok(),
        "session": std::env::var("XDG_SESSION_TYPE").ok(),
        "app_image": std::env::var_os("APPIMAGE").is_some(),
    })
}

#[cfg(not(windows))]
fn release_value(text: &str, key: &str) -> Option<String> {
    text.lines()
        .find_map(|line| line.split_once('=').filter(|(name, _)| *name == key))
        .map(|(_, value)| value.trim_matches(['"', '\'']).to_string())
}

/// 짧은 정보에 적는 운영체제의 이름과 버전
fn os_row() -> (&'static str, Option<String>) {
    let os = os_version();
    if cfg!(windows) {
        ("Windows", os["build"].as_str().map(|b| format!("{b}.{}", os["revision"])))
    } else {
        ("Linux", os["name"].as_str().map(str::to_string))
    }
}

#[cfg(windows)]
fn webview2_version() -> Option<String> {
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    const CLIENT: &str = r"Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}";
    [
        (HKEY_LOCAL_MACHINE, format!(r"SOFTWARE\WOW6432Node\{CLIENT}")),
        (HKEY_LOCAL_MACHINE, format!(r"SOFTWARE\{CLIENT}")),
        (HKEY_CURRENT_USER, format!(r"Software\{CLIENT}")),
    ]
    .into_iter()
    .find_map(|(root, path)| RegKey::predef(root).open_subkey(path).ok()?.get_value::<String, _>("pv").ok())
    .filter(|v| v != "0.0.0.0")
}

/// 배치 파일과 설치 프로그램의 출력이 깨지는 문제를 찾을 때 쓴다.
#[cfg(windows)]
fn code_pages() -> Value {
    use windows_sys::Win32::Globalization::{GetACP, GetOEMCP};
    unsafe { json!({ "ansi": GetACP(), "oem": GetOEMCP() }) }
}

#[cfg(not(windows))]
fn code_pages() -> Value {
    Value::Null
}

/// 메신저나 메일에 바로 붙일 수 있는 짧은 정보. 번역하지 않은 코드 값으로 적는다.
pub fn problem_text(paths: &AppPaths, app_id: &str) -> Result<String> {
    let history = HistoryStore::new(paths.history_path()).load()?;
    let record = history
        .iter()
        .find(|r| r.app_id == app_id)
        .ok_or_else(|| PatchCrabError::NotFound(crate::message::Message::external(app_id)))?;
    let snapshot = InventoryStore::new(paths.inventory_path()).load().ok().flatten();
    let apps = snapshot.as_ref().map_or(&[][..], |s| s.apps.as_slice());
    let app = apps.iter().find(|a| a.id == app_id);
    let private = is_private_record(record, apps);
    let rows = [
        (NAME, Some(format!("{VERSION} ({COMMIT}, {})", std::env::consts::ARCH))),
        os_row(),
        ("App", Some(if private { PRIVATE.to_string() } else { record.app_name.clone() })),
        (
            "winget ID",
            app.and_then(|a| a.winget.as_ref()).map(|w| w.package_id.clone()).filter(|id| !id.is_empty()),
        ),
        ("Package", app.and_then(|a| a.system_package.as_ref()).map(|p| format!("{}: {}", code(&p.manager), p.name))),
        ("Method", Some(record.method.clone())),
        ("Scope", app.map(|a| code(&a.install_scope.scope))),
        (
            "Version",
            Some(format!(
                "{} -> {} (now {})",
                record.from_version.as_deref().unwrap_or("-"),
                record.to_version.as_deref().unwrap_or("-"),
                record.version_after.as_deref().unwrap_or("-")
            )),
        ),
        ("Outcome", Some(code(&record.outcome))),
        ("Reason", record.message_i18n.as_ref().map(|m| code(&m.code))),
        ("Exit code", record.exit_code.map(|c| format!("{c} (0x{:08X})", c as u32))),
        ("Installer exit code", record.installer_exit_code.clone()),
        ("Install state", record.install_state.map(|s| code(&s))),
        ("Basis", record.state_basis.map(|s| code(&s))),
        ("Time", Some(record.timestamp.clone())),
        ("Run ID", record.run_id.clone()),
    ];
    let text: Vec<String> = rows.into_iter().filter_map(|(name, value)| Some(format!("{name}: {}", value?))).collect();
    Ok(Redactor::system().apply_coded(&text.join("\n")).text)
}

fn code<T: Serialize>(value: &T) -> String {
    serde_json::to_value(value).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()
}

/// 새 이슈 화면의 주소. 버전과 오류 코드만 넣고, 나머지는 사용자가 진단 파일로 직접 붙인다.
pub fn report_url(code: Option<&str>) -> Option<String> {
    REPORTS_OPEN.then(|| issue_url(code))
}

fn issue_url(code: Option<&str>) -> String {
    let safe = |text: &str| -> String {
        text.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')).take(60).collect()
    };
    let code = code.map(|c| format!("&code={}", safe(c))).unwrap_or_default();
    format!("{REPOSITORY}/issues/new?template=bug.yml&version={}{code}", safe(VERSION))
}

/// 저장 창에 먼저 적어 둘 이름
pub fn suggested_name() -> String {
    format!("{COMMAND}-diagnostics-{}.zip", chrono::Local::now().format("%Y%m%d-%H%M%S"))
}

#[cfg(all(test, not(windows)))]
mod tests {
    use super::*;

    #[test]
    fn reads_the_release_file_with_or_without_quotes() {
        let text = "PRETTY_NAME=\"Ubuntu 24.04.5 LTS\"\nID=ubuntu\nID_LIKE=debian\nVERSION_ID='24.04'\n";
        assert_eq!(release_value(text, "PRETTY_NAME").as_deref(), Some("Ubuntu 24.04.5 LTS"));
        assert_eq!(release_value(text, "ID").as_deref(), Some("ubuntu"));
        assert_eq!(release_value(text, "VERSION_ID").as_deref(), Some("24.04"));
        assert_eq!(release_value(text, "NAME"), None);
        assert_eq!(os_row().0, "Linux");
    }
}
