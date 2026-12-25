//! @file text.rs
//! @brief 보안 정보 · npm/uv 도구 · 상태 코드를 한국어 문장으로 바꾸는 CLI 표시 함수

use appkeep_core::model::{
    AppEntry, Applicability, CommandUnavailable, FixState, LookupError, LookupStatus,
    NeedsCheckReason, NoInformationReason, PackageManager, PackageOrigin, SecurityFinding,
    SecurityInfo, SecurityLevel, SecurityLookup, SecuritySource, Severity, StatusCode,
    ToolScanError, ToolScanErrorCode,
};

pub fn severity_label(severity: Severity) -> &'static str {
    match severity {
        Severity::Critical => "심각",
        Severity::High => "높음",
        Severity::Medium => "보통",
        Severity::Low => "낮음",
        Severity::Unknown => "정보 없음",
    }
}

pub fn security_label(info: &SecurityInfo) -> String {
    match info.level {
        SecurityLevel::KnownExploited => "실제 공격에 쓰임".to_string(),
        SecurityLevel::Vulnerable => format!("설치 버전이 취약함 (심각도 {})", severity_label(info.severity)),
        SecurityLevel::MakerStatedFix => "새 버전에 보안 수정이 있다고 제작자가 적음".to_string(),
        SecurityLevel::AdvisoryNeedsCheck => "보안 공지 있음 (해당 여부 확인 필요)".to_string(),
        SecurityLevel::NoInformation => match info.no_information_reason {
            Some(NoInformationReason::NoData) => "정보 없음 (조회했으나 해당 자료 없음)",
            Some(NoInformationReason::Failed) => "정보 없음 (조회 실패)",
            Some(NoInformationReason::Pending) => "정보 없음 (아직 조회하지 않은 자료가 있음)",
            Some(NoInformationReason::NotCovered) | None => "정보 없음 (조회 대상 아님)",
        }
        .to_string(),
    }
}

pub fn source_label(source: SecuritySource) -> &'static str {
    match source {
        SecuritySource::NpmAdvisory => "npm 보안 공지",
        SecuritySource::Pypi => "PyPI 취약점 정보",
        SecuritySource::GithubAdvisory => "GitHub 저장소 보안 공지",
        SecuritySource::CisaKev => "CISA KEV",
        SecuritySource::Nvd => "NVD",
    }
}

fn lookup_error_label(error: LookupError) -> &'static str {
    match error {
        LookupError::Network => "네트워크 오류",
        LookupError::Timeout => "응답 시간 초과",
        LookupError::RateLimited => "호출 한도 초과",
        LookupError::HttpError => "서버 오류 응답",
        LookupError::NotFound => "대상 없음",
        LookupError::InvalidResponse => "응답 형식 오류",
        LookupError::TooLarge => "응답 크기 초과",
    }
}

fn lookup_line(l: &SecurityLookup) -> String {
    let status = match l.status {
        LookupStatus::Found => "해당 자료 있음",
        LookupStatus::NoData => "해당 자료 없음",
        LookupStatus::Failed => "조회 실패",
        LookupStatus::Pending => "아직 조회하지 않음",
    };
    let mut parts = vec![format!("{}: {status}", source_label(l.source))];
    if let Some(at) = &l.checked_at {
        parts.push(format!("{} {at}", if l.stale { "이전 자료" } else { "확인" }));
    }
    if let Some(e) = l.error {
        parts.push(format!("마지막 조회 실패({})", lookup_error_label(e)));
    }
    if l.remaining > 0 {
        parts.push(format!("다음 확인에서 {}건 이어서 조회", l.remaining));
    }
    parts.join(" · ")
}

fn fix_label(state: FixState) -> &'static str {
    match state {
        FixState::FixedByUpdate => "최신 버전으로 업데이트하면 취약 범위를 벗어남",
        FixState::NotFixedByUpdate => "업데이트로 해결되지 않음",
        FixState::Unknown => "업데이트로 해결되는지 확인되지 않음",
    }
}

fn needs_check_label(reason: NeedsCheckReason) -> &'static str {
    match reason {
        NeedsCheckReason::RangeUnreadable => "취약 버전 표기를 정확히 해석할 수 없음",
        NeedsCheckReason::InstalledVersionUnreadable => "설치 버전을 비교할 수 없음",
        NeedsCheckReason::OtherPackage => "공지가 다른 패키지를 가리킴",
        NeedsCheckReason::NoVersionData => "자료에 버전 범위가 없음",
    }
}

fn finding_lines(f: &SecurityFinding) -> Vec<String> {
    let mut ids = vec![f.id.clone()];
    ids.extend(f.cve_ids.iter().chain(&f.ghsa_ids).filter(|i| **i != f.id).cloned());
    let applies = match f.applicability {
        Applicability::Affected => "설치 버전 해당",
        Applicability::NeedsCheck => "해당 여부 확인 필요",
    };
    let exploited = if f.known_exploited { " · 실제 공격에 쓰임(CISA KEV)" } else { "" };
    let mut lines = vec![format!(
        "  {} · 심각도 {} · {applies}{exploited}",
        ids.join(", "),
        severity_label(f.severity)
    )];
    if let Some(title) = &f.title {
        lines.push(format!("    제목(외부 원문): {}", title.content));
    }
    if let Some(range) = &f.vulnerable_range {
        lines.push(format!("    취약 버전(외부 원문): {}", range.content));
    }
    if !f.fixed_versions.is_empty() {
        lines.push(format!("    수정 버전: {}", f.fixed_versions.join(", ")));
    }
    match (f.applicability, f.needs_check_reason) {
        (Applicability::Affected, _) => lines.push(format!("    {}", fix_label(f.fix_state))),
        (_, Some(reason)) => lines.push(format!("    확인 필요 이유: {}", needs_check_label(reason))),
        _ => {}
    }
    lines.push(format!(
        "    자료: {} · 확인 {}{}",
        source_label(f.source),
        f.checked_at.as_deref().unwrap_or("-"),
        f.url.as_deref().map(|u| format!(" · {u}")).unwrap_or_default()
    ));
    lines
}

pub fn print_security(app: &AppEntry) {
    let info = &app.security;
    println!("보안: {}", security_label(info));
    if app.status_code == Some(StatusCode::SecurityFixNoWait) {
        println!("  보안 수정이라 기다리지 않는 편이 나음");
    }
    if let Some(m) = &info.maker_statement {
        let ids = if m.mentioned_ids.is_empty() {
            String::new()
        } else {
            format!(" ({})", m.mentioned_ids.join(", "))
        };
        println!("  제작자가 {} 릴리스 노트에 보안 수정이라고 적음{ids}. 확인된 취약점과 별개임", m.version);
    }
    info.findings
        .iter()
        .flat_map(finding_lines)
        .for_each(|line| println!("{line}"));
    info.lookups
        .iter()
        .for_each(|l| println!("  조회 — {}", lookup_line(l)));
}

/// 상태 코드가 있으면 코드로 문장을 만들고, 없으면 기존 `status_reason`을 쓴다.
pub fn status_reason_text(app: &AppEntry) -> String {
    match app.status_code {
        Some(StatusCode::SecurityFixNoWait) => {
            "새 버전 있음. 보안 수정이라 기다리지 않는 편이 나음".to_string()
        }
        Some(StatusCode::PackageUpdateAvailable) if app.status_reason.is_empty() => "새 버전 있음".to_string(),
        Some(StatusCode::PackageRecent) => format!(
            "출시 후 {}일 경과",
            app.package.as_ref().and_then(|p| p.age_days).unwrap_or(0)
        ),
        Some(StatusCode::PackageUpToDate) => "최신".to_string(),
        Some(StatusCode::PackageNotPublic) => app
            .package
            .as_ref()
            .map(|p| package_origin_label(p.manager, p.origin))
            .unwrap_or_default(),
        Some(StatusCode::PackageNotChecked) => "최신 버전을 아직 확인하지 않음".to_string(),
        Some(StatusCode::PackageCheckFailed) => format!(
            "최신 버전 조회 실패 ({})",
            app.package
                .as_ref()
                .and_then(|p| p.lookup_error)
                .map_or("원인 없음", lookup_error_label)
        ),
        Some(StatusCode::PackageVersionUnreadable) => "버전 비교 불가".to_string(),
        Some(StatusCode::PackageUpdateAvailable) | None => app.status_reason.clone(),
    }
}

pub fn manager_label(manager: PackageManager) -> &'static str {
    match manager {
        PackageManager::Npm => "npm",
        PackageManager::Uv => "uv",
    }
}

pub fn package_origin_label(manager: PackageManager, origin: PackageOrigin) -> String {
    let registry = match manager {
        PackageManager::Npm => "npm 공개 저장소",
        PackageManager::Uv => "PyPI",
    };
    match origin {
        PackageOrigin::PublicRegistry => registry.to_string(),
        PackageOrigin::Unconfirmed => format!("{registry} (설치 버전 확인 전)"),
        PackageOrigin::Git => format!("출처가 {registry}가 아님 (git)"),
        PackageOrigin::LocalPath => format!("출처가 {registry}가 아님 (로컬 폴더)"),
        PackageOrigin::DirectUrl => format!("출처가 {registry}가 아님 (파일 주소)"),
        PackageOrigin::OtherIndex => format!("출처가 {registry}가 아님 (다른 저장소)"),
        PackageOrigin::VersionNotFound => format!("출처가 {registry}가 아님 (설치 버전이 저장소에 없음)"),
        PackageOrigin::Unreadable => format!("출처가 {registry}인지 확인할 수 없음"),
    }
}

pub fn print_package(app: &AppEntry) {
    let Some(pkg) = &app.package else { return };
    println!(
        "{} 도구: {} · 출처: {}",
        manager_label(pkg.manager),
        pkg.name,
        package_origin_label(pkg.manager, pkg.origin)
    );
    if let Some(path) = &app.install_location {
        println!("설치 위치: {path}");
    }
    if let Some(at) = &pkg.published_at {
        println!("최신 버전 배포: {at}");
    }
    match (&pkg.update_command, pkg.command_unavailable) {
        (Some(cmd), _) => println!("업데이트 명령 (AppKeep이 실행하지 않음): {cmd}"),
        (None, Some(CommandUnavailable::CustomInstallOptions)) => {
            println!("업데이트 명령: 설치할 때 쓴 옵션을 옮길 수 없어 만들지 않음");
        }
        (None, Some(CommandUnavailable::UnsafeText)) => {
            println!("업데이트 명령: 이름이나 버전에 명령으로 쓸 수 없는 문자가 있어 만들지 않음");
        }
        (None, None) => {}
    }
}

pub fn tool_scan_error_text(e: &ToolScanError) -> String {
    let reason = match e.code {
        ToolScanErrorCode::CommandFailed => "명령 실행 실패",
        ToolScanErrorCode::Timeout => "응답 시간 초과",
        ToolScanErrorCode::InvalidOutput => "출력 형식 오류",
    };
    format!("{} 전역 도구 목록을 읽지 못함 ({reason})", manager_label(e.manager))
}
