//! @file text.rs
//! @brief 보안 정보 · npm/uv 도구 · 상태 코드를 표시 언어의 문장으로 바꾸는 CLI 표시 함수

use appkeep_core::model::{
    AppEntry, Applicability, NoInformationReason, PackageManager, PackageOrigin, SecurityFinding, SystemManager,
    SecurityInfo, SecurityLevel, SecurityLookup, SignatureInfo, SignatureStatus, StatusCode,
    ToolScanErrorCode,
};
use appkeep_core::update::{RunningProcess, started_by};
use appkeep_core::uninstall::{AutostartEntry, UninstallPlan, UninstallResult};
use appkeep_i18n::{Lang, label, message_or, tr};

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
    let restore = if plan.can_restore { "uninstall.can_restore" } else { "uninstall.cannot_restore" };
    println!("  {}", tr!(lang, restore));
    println!("  {}", tr!(lang, "uninstall.leftovers"));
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
    let command = format!("appkeep uninstall {} --plan {} --yes", plan.app_id, plan.plan_id);
    println!("{}", tr!(lang, "update.run_hint", command = command));
}

/// 여러 작업이 함께 쓰는 실행 환경이면 무엇이 쓰고 있는지 알려 준다.
pub fn print_used_by(lang: Lang, processes: &[RunningProcess]) {
    let names = started_by(processes);
    if !names.is_empty() {
        println!("    {}", tr!(lang, "close_used_by", names = names.join(", ")));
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
