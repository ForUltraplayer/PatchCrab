//! @file text.rs
//! @brief 보안 정보 · npm/uv 도구 · 상태 코드를 표시 언어의 문장으로 바꾸는 CLI 표시 함수

use patchcrab_core::model::{
    AppEntry, Applicability, NoInformationReason, PackageManager, PackageOrigin, SecurityFinding, SystemManager,
    SecurityInfo, SecurityLevel, SecurityLookup, SignatureInfo, SignatureStatus, StatusCode,
    ToolScanErrorCode,
};
use patchcrab_core::update::{RunningProcess, UpdateItemResult, UpdateMethod, UpdatePlanItem, UpdateRunSummary, VerificationKind, started_by};
use patchcrab_core::uninstall::{AutostartEntry, UninstallPlan, UninstallResult};
use patchcrab_i18n::{Lang, label, message_or, tr};

/// 1 GB보다 작으면 MB로 적는다.
pub fn size(bytes: u64) -> String {
    let megabytes = bytes as f64 / (1024.0 * 1024.0);
    if megabytes < 1024.0 { format!("{megabytes:.1} MB") } else { format!("{:.1} GB", megabytes / 1024.0) }
}

/// 받은 파일을 확인하는 방법. 업데이트 창(`UpdateItemCard.tsx`)과 같은 문장을 쓴다.
pub fn verification(lang: Lang, item: &UpdatePlanItem) -> String {
    use UpdateMethod::{Apt, Flatpak, Npm, Snap, Uv};
    let info = &item.verification;
    if item.needs_asset_selection {
        tr!(lang, "update.after_pick")
    } else if matches!(item.method, Npm | Uv | Apt | Flatpak | Snap) {
        let manager = serde_json::json!(item.method);
        tr!(lang, "update.tool_verified", manager = manager.as_str().unwrap_or_default())
    } else if let (VerificationKind::ChecksumFile, Some(name)) = (info.kind, &info.checksum_asset_name) {
        let source = message_or(lang, info.checksum_asset_name_i18n.as_ref(), name);
        tr!(lang, "verification.checksum_file_named", source = source)
    } else {
        label(lang, "verification", &info.kind)
    }
}

pub fn security_label(lang: Lang, info: &SecurityInfo) -> String {
    match info.level {
        SecurityLevel::NoInformation => label(
            lang,
            "security.no_information",
            &info.no_information_reason.unwrap_or(NoInformationReason::NotCovered),
        ),
        SecurityLevel::Vulnerable => tr!(
            lang,
            "security.vulnerable",
            severity = label(lang, "severity", &info.severity)
        ),
        level => label(lang, "security", &level),
    }
}

fn lookup_line(lang: Lang, l: &SecurityLookup) -> String {
    let source = label(lang, "security_source", &l.source);
    [
        Some(format!("{source}: {}", label(lang, "lookup_status", &l.status))),
        l.checked_at.as_ref().map(|at| {
            if l.stale {
                tr!(lang, "security.lookup_stale", time = at)
            } else {
                tr!(lang, "security.lookup_checked", time = at)
            }
        }),
        l.error.map(|e| {
            tr!(lang, "security.lookup_failed", reason = label(lang, "lookup_error", &e))
        }),
        (l.remaining > 0).then(|| tr!(lang, "security.lookup_remaining", count = l.remaining)),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ")
}

fn finding_lines(lang: Lang, f: &SecurityFinding) -> Vec<String> {
    let mut ids = vec![f.id.clone()];
    ids.extend(f.cve_ids.iter().chain(&f.ghsa_ids).filter(|i| **i != f.id).cloned());
    let exploited = if f.known_exploited {
        format!(" · {}", tr!(lang, "security.exploited"))
    } else {
        String::new()
    };
    let mut lines = vec![format!(
        "  {}{exploited}",
        tr!(
            lang,
            "security.finding",
            ids = ids.join(", "),
            severity = label(lang, "severity", &f.severity),
            applies = label(lang, "applicability", &f.applicability)
        )
    )];
    if let Some(title) = &f.title {
        lines.push(format!("    {}", tr!(lang, "security.title", text = &title.content)));
    }
    if let Some(range) = &f.vulnerable_range {
        lines.push(format!("    {}", tr!(lang, "security.range", text = &range.content)));
    }
    if !f.fixed_versions.is_empty() {
        let versions = f.fixed_versions.join(", ");
        lines.push(format!("    {}", tr!(lang, "security.fixed_versions", versions = versions)));
    }
    match (f.applicability, f.needs_check_reason) {
        (Applicability::Affected, _) => {
            lines.push(format!("    {}", label(lang, "fix_state", &f.fix_state)));
        }
        (_, Some(reason)) => lines.push(format!(
            "    {}",
            tr!(lang, "security.needs_check_reason", reason = label(lang, "needs_check", &reason))
        )),
        _ => {}
    }
    lines.push(format!(
        "    {}{}",
        tr!(
            lang,
            "security.source",
            source = label(lang, "security_source", &f.source),
            time = f.checked_at.as_deref().unwrap_or("-")
        ),
        f.url.as_deref().map(|u| format!(" · {u}")).unwrap_or_default()
    ));
    lines
}

pub fn print_security(lang: Lang, app: &AppEntry) {
    let info = &app.security;
    println!("{}", tr!(lang, "line.security", label = security_label(lang, info)));
    if app.status_code == Some(StatusCode::SecurityFixNoWait) {
        println!("  {}", tr!(lang, "security.no_wait"));
    }
    if let Some(m) = &info.maker_statement {
        let line = if m.mentioned_ids.is_empty() {
            tr!(lang, "security.maker_statement", version = &m.version)
        } else {
            tr!(
                lang,
                "security.maker_statement_ids",
                version = &m.version,
                ids = m.mentioned_ids.join(", ")
            )
        };
        println!("  {line}");
    }
    info.findings
        .iter()
        .flat_map(|f| finding_lines(lang, f))
        .for_each(|line| println!("{line}"));
    info.lookups.iter().for_each(|l| {
        println!("  {}", tr!(lang, "security.lookup", text = lookup_line(lang, l)));
    });
}

/// 상태 코드가 있으면 코드로 문장을 만들고, 없으면 `status_reason`의 코드나 저장된 문장을 쓴다.
pub fn status_reason_text(lang: Lang, app: &AppEntry) -> String {
    let stored = || message_or(lang, app.status_reason_i18n.as_ref(), &app.status_reason);
    let package = app.package.as_ref();
    match app.status_code {
        None => stored(),
        Some(StatusCode::PackageUpdateAvailable) if !app.status_reason.is_empty() => stored(),
        Some(StatusCode::PackageRecent) => tr!(
            lang,
            "status_code.package_recent",
            count = package.and_then(|p| p.age_days).unwrap_or(0)
        ),
        Some(StatusCode::PackageNotPublic) => package
            .map(|p| package_origin_label(lang, p.manager, p.origin))
            .unwrap_or_default(),
        Some(code @ StatusCode::PackageCheckFailed) => {
            match package.and_then(|p| p.lookup_error) {
                Some(e) => tr!(
                    lang,
                    "status_code.package_check_failed_reason",
                    reason = label(lang, "lookup_error", &e)
                ),
                None => label(lang, "status_code", &code),
            }
        }
        Some(code) => label(lang, "status_code", &code),
    }
}

pub fn package_origin_label(lang: Lang, manager: PackageManager, origin: PackageOrigin) -> String {
    let code = serde_json::json!({
        "code": origin,
        "registry": label(lang, "registry", &manager),
    });
    label(lang, "package_origin", &code)
}

pub fn print_package(lang: Lang, app: &AppEntry) {
    if let Some(package) = &app.system_package {
        println!("{}", tr!(lang, "system_package.name", manager = package.manager.name(), name = &package.name));
        if let Some(origin) = &package.origin {
            println!("{}", tr!(lang, "system_package.origin", origin = origin));
        }
        if let Some(time) = &package.index_time {
            println!("{}", tr!(lang, "system_package.index_time", time = time));
        }
        if let Some(revision) = &package.revision {
            println!("{}", tr!(lang, "system_package.revision", revision = revision));
        }
    }
    let Some(pkg) = &app.package else { return };
    println!(
        "{}",
        tr!(
            lang,
            "package.tool",
            manager = label(lang, "management", &pkg.manager),
            name = &pkg.name,
            origin = package_origin_label(lang, pkg.manager, pkg.origin)
        )
    );
    if let Some(path) = &app.install_location {
        println!("{}", tr!(lang, "package.location", path = path));
    }
    if let Some(at) = &pkg.published_at {
        println!("{}", tr!(lang, "package.published", time = at));
    }
    match (&pkg.update_command, pkg.command_unavailable) {
        (Some(cmd), _) => println!("{}", tr!(lang, "package.command", command = cmd)),
        (None, Some(reason)) => println!("{}", label(lang, "package.no_command", &reason)),
        (None, None) => {}
    }
}

pub fn system_scan_error_text(lang: Lang, manager: SystemManager, code: ToolScanErrorCode) -> String {
    tr!(lang, "system_scan_failed", manager = manager.name(), reason = label(lang, "tool_scan_error", &code))
}

pub fn tool_scan_error_text(lang: Lang, manager: PackageManager, code: ToolScanErrorCode) -> String {
    tr!(
        lang,
        "tool_scan_failed",
        manager = label(lang, "management", &manager),
        reason = label(lang, "tool_scan_error", &code)
    )
}

pub fn signature_label(lang: Lang, sig: &SignatureInfo) -> String {
    match (sig.status, &sig.signer, sig.reason_code) {
        (SignatureStatus::Valid, Some(signer), _) => signer.clone(),
        (SignatureStatus::Unchecked, _, Some(reason)) => tr!(
            lang,
            "detail.signature_reason",
            reason = label(lang, "signature_reason", &reason)
        ),
        (status, ..) => label(lang, "signature", &status),
    }
}

pub fn print_uninstall_plan(lang: Lang, plan: &UninstallPlan) {
    println!(
        "{}",
        tr!(
            lang,
            "uninstall.plan",
            name = &plan.app_name,
            version = plan.version.as_deref().unwrap_or("-"),
            plan_id = &plan.plan_id
        )
    );
    if let Some(path) = &plan.location {
        println!("  {}", tr!(lang, "package.location", path = path));
    }
    if let Some(method) = &plan.method {
        println!("  {}", tr!(lang, "uninstall.method", method = label(lang, "uninstall_method", method)));
    }
    if let Some(command) = &plan.command {
        println!("  {}", tr!(lang, "uninstall.command", command = command));
    }
    if let Some(reason) = &plan.blocked_reason {
        let reason = message_or(lang, plan.blocked_reason_i18n.as_ref(), reason);
        println!("  {}", tr!(lang, "update.blocked", reason = reason));
        return;
    }
    if let Some(path) = &plan.target_path {
        let megabytes = format!("{:.1}", plan.total_bytes as f64 / 1_048_576.0);
        println!(
            "  {}",
            tr!(lang, "uninstall.target", path = path, count = plan.file_count, megabytes = megabytes)
        );
        for file in &plan.files {
            println!("    {file}");
        }
        if plan.file_count > plan.files.len() {
            println!("    {}", tr!(lang, "uninstall.more_files", count = plan.file_count - plan.files.len()));
        }
    }
    if !plan.other_programs.is_empty() {
        println!("  {}", tr!(lang, "uninstall.other_programs", files = plan.other_programs.join(", ")));
    }
    if !plan.also_removed.is_empty() {
        println!("  {}", tr!(lang, "uninstall.also_removed", count = plan.also_removed.len(), names = plan.also_removed.join(", ")));
    }
    let restore = if plan.can_restore { "uninstall.can_restore_cli" } else { "uninstall.cannot_restore" };
    println!("  {}", tr!(lang, restore));
    print_autostart(lang, "uninstall.autostart", &plan.autostart);
    if !plan.running_processes.is_empty() {
        println!("  {}", tr!(lang, "uninstall.close_first", processes = plan.running_processes.join(", ")));
        match &plan.close_block {
            Some(block) => println!("  {}", label(lang, "close_block", block)),
            None => println!("  {}", tr!(lang, "uninstall.close_option")),
        }
        print_used_by(lang, &plan.running);
    } else if plan.running_unknown {
        println!("  {}", tr!(lang, "update.running_unknown"));
    }
    let command = format!("pcrab uninstall {} --plan {} --yes", plan.app_id, plan.plan_id);
    println!("{}", tr!(lang, "update.run_hint", command = command));
}

/// 결과별 개수. 관리자 권한이 없어 시작하지 않은 항목은 실패와 나누어 센다. JSON과 종료 코드에서는 실패로 센다.
pub fn run_summary(lang: Lang, run: &UpdateRunSummary) -> String {
    let admin = run.results.iter().filter(|r| r.not_started_for_admin()).count();
    let services = run.results.iter().filter(|r| r.service_left_stopped()).count();
    let counts = tr!(
        lang,
        "update.result",
        plan_id = &run.plan_id,
        succeeded = run.succeeded,
        reboot = run.reboot_required,
        cancelled = run.user_cancelled,
        unverified = run.needs_verification,
        failed = run.failed - admin
    );
    let extra = [(tr!(lang, "outcome.admin_required"), admin), (tr!(lang, "outcome.service_check"), services)];
    std::iter::once(counts)
        .chain(extra.into_iter().filter(|(_, count)| *count > 0).map(|(label, count)| format!("{label} {count}")))
        .collect::<Vec<_>>()
        .join(" · ")
}

pub fn result_label(lang: Lang, result: &UpdateItemResult) -> String {
    let outcome = if result.not_started_for_admin() {
        tr!(lang, "outcome.admin_required")
    } else {
        label(lang, "outcome", &result.outcome)
    };
    if result.service_left_stopped() { format!("{outcome} · {}", tr!(lang, "outcome.service_check")) } else { outcome }
}

/// 기록에는 GitHub 방법이 밑줄 없이(`githubportable`) 저장되어 있어 문구의 이름에 맞춘다.
pub fn history_method(lang: Lang, method: &str) -> String {
    match method.strip_prefix("github") {
        Some(kind) => label(lang, "method", &format!("github_{}", kind.trim_start_matches('_'))),
        None => label(lang, "method", &method),
    }
}

/// 여러 작업이 함께 쓰는 실행 환경이면 무엇이 쓰고 있는지 알려 준다.
pub fn print_used_by(lang: Lang, processes: &[RunningProcess]) {
    let names = started_by(processes);
    if !names.is_empty() {
        println!("    {}", tr!(lang, "close_used_by", names = names.join(", ")));
    }
}

/// 창을 닫는 것만으로는 끝나지 않는 프로세스에서, 먼저 멈춰야 할 프로그램이나 서비스를 적는다.
pub fn print_restarters(lang: Lang, processes: &[RunningProcess]) {
    let names = |pick: fn(&RunningProcess) -> Option<&String>| {
        let mut names: Vec<&str> = processes.iter().filter_map(pick).map(String::as_str).collect();
        names.sort_unstable();
        names.dedup();
        names.join(", ")
    };
    let parents = names(|p| p.parent_name.as_ref().filter(|_| p.respawned));
    let services = names(|p| p.service_display_name.as_ref());
    if !parents.is_empty() {
        println!("    {}", tr!(lang, "core.next_close_parent", parent = parents));
    }
    if !services.is_empty() {
        println!("    {}", tr!(lang, "core.next_stop_service", service = services));
    }
}

fn print_autostart(lang: Lang, heading: &str, entries: &[AutostartEntry]) {
    if entries.is_empty() {
        return;
    }
    println!("  {}", tr!(lang, heading, count = entries.len()));
    for entry in entries {
        println!("    {}: {}", label(lang, "autostart", &entry.kind), entry.name);
    }
}

pub fn print_uninstall_result(lang: Lang, result: &UninstallResult) {
    println!(
        "{} ({}): {} — {}",
        result.app_name,
        result.app_id,
        label(lang, "outcome", &result.outcome),
        message_or(lang, result.reason_i18n.as_ref(), &result.reason)
    );
    if let Some(next) = &result.next_action {
        let next = message_or(lang, result.next_action_i18n.as_ref(), next);
        println!("  {}", tr!(lang, "update.next_action", action = next));
    }
    print_autostart(lang, "uninstall.autostart_left", &result.remaining_autostart);
    if let Some(warning) = &result.history_warning {
        let warning = message_or(lang, result.history_warning_i18n.as_ref(), warning);
        println!("{}", tr!(lang, "warning_prefix", message = warning));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn result(outcome: &str, extra: Value) -> Value {
        let mut value = json!({
            "app_id": "a", "app_name": "Sample", "method": "winget", "from_version": null, "to_version": null, "verified_version": null,
            "outcome": outcome, "reason": "", "next_action": null, "artifact_name": null, "sha256": null,
            "signer_comparison": { "status": "skipped" }, "backup_id": null, "can_rollback": false,
        });
        value.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        value
    }

    #[test]
    fn recorded_github_methods_are_shown_in_words() {
        let shown = ["githubinstaller", "githubportable", "githubdeb", "npm"].map(|method| history_method(Lang::Ko, method));
        assert_eq!(shown, ["GitHub 설치 파일 실행", "GitHub 무설치 파일 교체", "GitHub .deb 설치", "npm 업데이트"]);
    }

    #[test]
    fn the_check_of_the_download_reads_like_the_update_window() {
        let item = |extra: serde_json::Value| -> UpdatePlanItem {
            let mut plan = json!({
                "app_id": "a", "app_name": "a", "management": "winget", "method": "winget", "fingerprint": "",
                "asset_candidates": [], "needs_asset_selection": false, "verification": { "kind": "none" }, "requires_admin": false,
                "can_rollback": false, "running_processes": [], "is_recent": false, "owner_changed": false, "protected": false,
            });
            plan.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            serde_json::from_value(plan).unwrap()
        };
        let source = json!({ "kind": "checksum_file", "checksum_asset_name": "x", "checksum_asset_name_i18n": { "code": "checksum_winget_manifest" } });
        assert_eq!(verification(Lang::Ko, &item(json!({ "verification": source }))), "SHA-256 (winget 패키지 정보 해시 검증)");
        assert_eq!(verification(Lang::Ko, &item(json!({ "method": "npm" }))), "npm에서 저장소의 체크섬과 대조");
        assert_eq!(verification(Lang::Ko, &item(json!({ "method": "github_installer" }))), "검증 정보 없음");
    }

    #[test]
    fn items_stopped_for_admin_and_stopped_services_are_counted_apart() {
        let service = |restore: &str, code: &str| {
            json!({ "services": [{ "name": "S", "display_name": "S", "restore": restore, "warning": "", "warning_i18n": { "code": code } }] })
        };
        let run: UpdateRunSummary = serde_json::from_value(json!({
            "schema_version": "2.0", "plan_id": "p", "total": 5, "succeeded": 2, "reboot_required": 0, "user_cancelled": 0,
            "needs_verification": 0, "failed": 3,
            "results": [
                result("failed", json!({ "block_code": "admin_required" })),
                // 실행했다가 권한 때문에 실패한 항목은 실패이다.
                result("failed", json!({ "block_code": "admin_required", "state_basis": "winget_found", "install_state": "kept" })),
                result("failed", json!({})),
                result("succeeded", service("not_started", "service_not_restored")),
                // 새 버전에서 없어진 서비스는 켤 것이 없다.
                result("succeeded", service("gone", "service_not_in_new_version")),
            ],
        }))
        .unwrap();
        let summary = run_summary(Lang::Ko, &run);
        assert!(summary.ends_with("완료 2 · 다시 시작 필요 0 · 취소 0 · 결과 확인 필요 0 · 실패 2 · 관리자 권한 필요 1 · 서비스 확인 필요 1"), "{summary}");
        let labels: Vec<String> = run.results.iter().map(|r| result_label(Lang::Ko, r)).collect();
        assert_eq!(labels, ["관리자 권한 필요", "실패", "실패", "완료 · 서비스 확인 필요", "완료"]);
    }
}
