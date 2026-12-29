/**
 * @file sample.mjs
 * @brief 화면 점검용 예시 자료(실제 PC의 프로그램 정보는 쓰지 않음)
 */
const message = (code, params = {}) => ({ code, params });

function app(id, name, from, to, extra = {}) {
  return {
    id,
    canonical_key: `sample:${id}`,
    name,
    publisher: "Example",
    installed_version_raw: from,
    installed_version_display: from,
    latest_version_raw: to,
    latest_version_display: to,
    status: "outdated",
    status_reason: "",
    status_reason_i18n: message("winget_upgrade_available"),
    management: "winget",
    sources: ["registry", "winget"],
    install_location: `C:\\Sample\\${id}`,
    executable_path: `C:\\Sample\\${id}\\${id}.exe`,
    display_icon: null,
    registry_arp_id: `ARP\\User\\X64\\${id}`,
    winget: { package_id: `Example.${id}`, installed_version: from, available_version: to, source: "winget", local_identifier: null },
    github: null,
    release: null,
    candidates: [],
    ignored: false,
    skipped_version: null,
    update_risk: { tier: "easy", reason: "", reason_i18n: message("risk_utility"), source: "auto" },
    check_meta: { checked_at: "2026-12-26T03:00:00Z", from_cache: false, stale_due_to_rate_limit: false, rate_limit_reset_at: null, error: null },
    ...extra,
  };
}

/** 영향의 등급과 이유는 `risk.rs`가 같은 이름과 조건에서 정하는 값이다. */
const risk = (tier, code) => ({ tier, reason: "", reason_i18n: message(code), source: "auto" });
const REMOVES_FIRST = risk("when_needed", "risk_removes_first");

const withWinget = (entry, fields) => ({ ...entry, winget: { ...entry.winget, ...fields } });

const APPS = [
  app("notes", "Sample Notes", "1.4.0", "1.5.0"),
  withWinget(app("snake3", "Snake3 2025.12-1", "2025.12-1", "2026.07-1", { update_risk: REMOVES_FIRST }), { upgrade_behavior: "uninstall_previous" }),
  withWinget(app("studio", "Sample Studio", "2026.1.1", "2026.2.0"), { upgrade_behavior: "deny" }),
  withWinget(app("shell", "Sample Shell 7-x64", "7.6.10.0", "7.6.11.0"), { found_by_id: false }),
  app("player", "Sample Player", "3.0.1", "3.1.0", {
    install_scope: {
      scope: "unknown",
      evidence: [
        { source: "uninstall_entry", scope: "machine" },
        { source: "winget", scope: "machine" },
        { source: "file_location", scope: "user" },
      ],
    },
  }),
  app("game", "Sample Game", "0.0.0.74", "0.0.6.212", {
    status: "up_to_date",
    executable_version: { version: "0.0.6.903", same_product: true },
    status_reason_i18n: message("executable_up_to_date", {
      name: "sample_launcher.exe",
      file: "0.0.6.903",
      latest: "0.0.6.212",
      installed: "0.0.0.74",
    }),
  }),
];

function item(id, name, extra = {}) {
  return {
    app_id: id,
    app_name: name,
    from_version: "1.4.0",
    to_version: "1.5.0",
    management: "winget",
    method: "winget",
    winget_id: `Example.${id}`,
    winget_source: "winget",
    selected_asset: null,
    asset_candidates: [],
    needs_asset_selection: false,
    verification: { kind: "checksum_file", expected_sha256: null, checksum_asset_name: "winget", checksum_asset_name_i18n: message("checksum_winget_manifest"), warning: null },
    requires_admin: false,
    needs_attention: false,
    upgrade_behavior: "install",
    running_processes: [],
    can_rollback: false,
    owner_changed: false,
    owner_change_detail: null,
    is_recent: false,
    release_age_days: 20,
    protected: false,
    modified_warning: null,
    update_risk: { tier: "easy", reason: "", reason_i18n: message("risk_utility"), source: "auto" },
    fingerprint: `f-${id}`,
    ...extra,
  };
}

const plan = (items) => ({
  schema_version: "2.0",
  plan_id: "plan-sample",
  created_at: "2026-12-26T03:00:00Z",
  fullscreen_active: false,
  running_as_admin: false,
  items,
});

const fifty = Array.from({ length: 50 }, (_, i) =>
  item(`app-${i + 1}`, `Sample App ${String(i + 1).padStart(2, "0")}`, {
    requires_admin: i < 31,
    needs_attention: i < 31,
    is_recent: [12, 30, 44].includes(i),
    // 새 버전 대기 기간은 확인란이 없으므로, 확인란이 필요한 항목이 섞인 목록으로 점검한다.
    owner_changed: [12, 30, 44].includes(i),
    owner_change_detail: [12, 30, 44].includes(i) ? "old-org → new-org" : null,
    release_age_days: [12, 30, 44].includes(i) ? 1 : 20,
  }),
);

const allChecks = fifty.map((it, i) => ({
  ...it,
  protected: i === 3,
  owner_changed: i === 4,
  scope_warning: i === 7 ? "x" : null,
  scope_warning_i18n: i === 7 ? message("asset_scope_differs", { file_scope: message("scope_all_users"), scope: message("scope_current_user") }) : null,
  install_scope: i === 0 ? "machine" : i === 7 ? "user" : "unknown",
  both_scopes: i === 0,
  owner_change_detail: i === 4 ? "old-org → new-org" : null,
  upgrade_behavior: i === 6 ? "may_uninstall_previous" : it.upgrade_behavior,
  update_risk: i === 6 ? risk("when_needed", "risk_may_remove_first") : it.update_risk,
  ...(i === 5 && {
    method: "github_portable",
    asset_version_mismatch: true,
    selected_asset: { name: "sample-app-1.5.0-win-x64.zip", size: 45120000, download_url: "", digest: null, kind: "portable_zip", score: 1, reason: "" },
    verification: { kind: "none", expected_sha256: null, checksum_asset_name: null, warning: null },
  }),
}));

const risky = [
  item("snake3", "Snake3 2025.12-1", {
    from_version: "2025.12-1",
    to_version: "2026.07-1",
    requires_admin: true,
    needs_attention: true,
    upgrade_behavior: "uninstall_previous",
    update_risk: REMOVES_FIRST,
    running_processes: ["python.exe"],
    running: [{ pid: 1000, started_at: "1", name: "python.exe", path: "C:\\Sample\\python.exe", started_by: "sample-agent.exe" }],
    close_block: "shared_runtime",
  }),
  item("studio", "Sample Studio", {
    upgrade_behavior: "deny",
    block_code: "winget_upgrade_denied",
    blocked_reason: "x",
    blocked_reason_i18n: message("winget_upgrade_denied_plan"),
  }),
  item("shell", "Sample Shell 7-x64", {
    block_code: "winget_package_not_found",
    blocked_reason: "x",
    blocked_reason_i18n: message("winget_package_not_found_plan"),
  }),
  item("unread", "Sample Unread", { upgrade_behavior: "unknown", running_unknown: true }),
];

/** 관리자 권한이 필요한 항목이 섞인 계획과, 그 항목만 모아 다시 확인하는 계획 */
const adminItem = (extra) =>
  item("driver", "Sample Virtual Display Driver", { requires_admin: true, needs_attention: true, driver: true, install_scope: "machine", update_risk: risk("when_needed", "risk_device_driver"), ...extra });
const needsAdmin = [
  adminItem({ block_code: "admin_required", blocked_reason: "x", blocked_reason_i18n: message("admin_undeclared") }),
  item("subsystem", "Sample Subsystem", { block_code: "admin_required", blocked_reason: "x", blocked_reason_i18n: message("admin_required_by_package") }),
  item("notes", "Sample Notes"),
];
/** 관리자 권한과 다른 이유로 막힌 항목이 섞인 계획 */
const mixedBlocks = [needsAdmin[0], needsAdmin[1], risky[2], { ...risky[1], running_processes: ["sample-studio.exe"] }, item("notes", "Sample Notes")];

/** 점수가 같은 배포 파일이 둘이라 하나를 골라야 하는 항목. 첫 파일이 골라진 채로 오지만 정해진 것은 아니다. */
const asset = (name, size, reason) => ({ name, size, download_url: "", digest: null, kind: "portable_zip", score: 50, reason: "", reason_i18n: [message(reason)] });
const files = [asset("sample-tool-1.5.0-win-x64.zip", 23400000, "asset_portable_archive"), asset("sample-tool-cli-1.5.0-win-x64.zip", 8100000, "asset_portable_archive")];
const pickFile = item("tool", "Sample Tool", {
  management: "github",
  method: "github_portable",
  winget_id: null,
  winget_source: null,
  upgrade_behavior: undefined,
  selected_asset: files[0],
  asset_candidates: files,
  needs_asset_selection: true,
  block_code: "asset_selection_required",
  verification: { kind: "github_digest", expected_sha256: null, checksum_asset_name: null, warning: null },
  can_rollback: true,
});

/** 카드에 나오는 경고를 하나씩 담은 항목과 경고가 없는 항목. 접힌 줄에 경고가 숨지 않는지 본다. */
const plain = (id, extra = {}) => item(id, `Sample ${id}`, extra);
const mixedWarnings = [
  plain("calm-1", { requires_admin: true, needs_attention: true, install_scope: "machine" }),
  plain("running", { running_processes: ["sample.exe"] }),
  plain("running-unknown", { running_unknown: true }),
  plain("calm-2"),
  plain("unverified", { method: "github_portable", selected_asset: asset("sample.zip", 1000000, "asset_portable_archive"), verification: { kind: "none" } }),
  plain("uninstall-first", { upgrade_behavior: "uninstall_previous" }),
  plain("behavior-unknown", { upgrade_behavior: "unknown" }),
  plain("both-scopes", { install_scope: "user", both_scopes: true }),
  plain("services", { services: [{ name: "SampleService", display_name: "Sample Service", process: "sample-svc.exe" }] }),
  plain("driver", { driver: true }),
  plain("modified-portable", { modified_portable: { file: "sample.exe" } }),
  plain("locale", { locale_change: { installed: "ko-KR", new: "en-US" } }),
  plain("asset-version", { asset_version_warning: "x" }),
  plain("installer-format", { installer_format_warning: "x" }),
  plain("scope", { scope_warning: "x" }),
  plain("owner", { owner_changed: true, owner_change_detail: "old-org → new-org" }),
  plain("recent", { is_recent: true, release_age_days: 1 }),
  plain("protected", { protected: true }),
  plain("modified", { modified_warning: "x" }),
  plain("scripts", { method: "npm", command: "npm install -g sample@1.5.0" }),
  plain("high", { update_risk: risk("when_needed", "risk_device_driver") }),
  plain("blocked", { blocked_reason: "x", block_code: "winget_upgrade_denied" }),
  plain("disk"),
  plain("calm-3", { update_risk: risk("one_by_one", "risk_language_runtime") }),
];

const closing = ["Editor", "Paint", "Music", "Chat", "Reader", "Board"].map((name) =>
  item(name.toLowerCase(), `Sample ${name}`, { running_processes: [`sample-${name.toLowerCase()}.exe`] }),
);
const process = (name) => [{ pid: 1000, started_at: "1", name: `sample-${name}.exe`, path: `C:\\Sample\\sample-${name}.exe` }];

const counts = { succeeded: 0, reboot_required: 0, user_cancelled: 0, needs_verification: 0, failed: 0 };
const progress = (extra) => ({
  app_id: "app-3",
  app_name: "Sample App 03",
  item_index: 3,
  item_total: 50,
  completed: { ...counts, succeeded: 1, failed: 1 },
  waiting_for: null,
  stage: "apply",
  cancellable: false,
  downloaded_bytes: 0,
  total_bytes: null,
  message: "",
  message_i18n: message("progress_winget_run", { package_id: "Example.App03" }),
  ...extra,
});

const explained = (code, hex, installer) =>
  installer
    ? message("result_winget_explained_installer", { reason: message(code), code: hex, installer_code: installer })
    : message("result_winget_explained", { reason: message(code), code: hex });

function result(id, name, outcome, reason, extra = {}) {
  return {
    app_id: id,
    app_name: name,
    method: "winget",
    from_version: "1.4.0",
    to_version: "1.5.0",
    verified_version: null,
    outcome,
    reason: "x",
    reason_i18n: reason,
    next_action: null,
    artifact_name: null,
    sha256: null,
    signer_comparison: { status: "skipped" },
    backup_id: null,
    can_rollback: false,
    ...extra,
  };
}
const next = (code, params) => ({ next_action: "x", next_action_i18n: message(code, params) });

const removed = result(
  "snake3",
  "Snake3 2025.12-1",
  "failed",
  message("result_app_removed", { reason: explained("winget_installer_failed", "8A150006", "2") }),
  {
    install_state: "removed",
    reinstall_command: "winget install --id Example.Snake3 --exact --scope machine",
    ...next("next_reinstall_command_leftover", { path: "C:\\ProgramData\\snake3" }),
  },
);
const results = [
  removed,
  result("tool", "Sample Tool", "failed", explained("winget_packaged_service_needs_admin", "80073D28"), {
    install_state: "kept",
    verified_version: "1.4.0",
    ...next("next_run_as_admin_or_own_updater"),
  }),
  result("odd", "Sample Odd", "failed", message("result_winget_failed", { exit_code: -1978335000, code: "8A1500E8" }), {
    install_state: "kept",
    verified_version: "1.4.0",
    ...next("next_unknown_code"),
  }),
  result("late", "Sample Late", "needs_verification", message("result_leftover_running", { reason: explained("winget_installer_failed", "8A150006") }), {
    install_state: "unknown",
    ...next("next_finish_then_refresh"),
  }),
  result("mirror", "Sample Mirror", "needs_verification", message("result_installer_says_old_version", { file_version: "1.2", target: "1.3" }), {
    install_state: "kept",
    verified_version: "1.2",
    ...next("next_skip_this_version"),
  }),
  result("notes", "Sample Notes", "succeeded", message("result_version_confirmed"), { verified_version: "1.5.0" }),
];
const run = (list, extra = {}) => ({
  schema_version: "2.0",
  plan_id: "plan-sample",
  total: list.length,
  succeeded: list.filter((r) => r.outcome === "succeeded").length,
  reboot_required: 0,
  user_cancelled: 0,
  needs_verification: list.filter((r) => r.outcome === "needs_verification").length,
  failed: list.filter((r) => r.outcome === "failed").length,
  removed: list.filter((r) => r.install_state === "removed").length,
  results: list,
  ...extra,
});

const history = {
  entries: [
    {
      history_id: "h1",
      app_id: "snake3",
      app_name: removed.app_name,
      timestamp: "2026-12-26T04:55:06Z",
      method: "winget",
      from_version: "2025.12-1",
      to_version: "2026.07-1",
      artifact_name: "Example.Snake3",
      sha256: null,
      outcome: "failed",
      message: "x",
      message_i18n: removed.reason_i18n,
      next_action: "x",
      next_action_i18n: removed.next_action_i18n,
      backup_id: null,
      can_rollback: false,
      install_state: "removed",
      reinstall_command: removed.reinstall_command,
    },
    {
      history_id: "h2",
      app_id: "notes",
      app_name: "Sample Notes",
      timestamp: "2026-12-26T04:50:00Z",
      method: "github_portable",
      from_version: "1.4.0",
      to_version: "1.5.0",
      artifact_name: "sample-notes-1.5.0-win-x64.zip",
      sha256: null,
      outcome: "succeeded",
      message: "x",
      message_i18n: message("result_version_confirmed"),
      next_action: null,
      backup_id: "bk-1",
      can_rollback: true,
    },
  ],
  backups_by_app: { notes: [{ backup_id: "bk-1", app_id: "notes", app_name: "Sample Notes" }] },
};

const uninstall = {
  player: {
    plan_id: "u1",
    app_id: "player",
    app_name: "Sample Player",
    version: "3.0.1",
    location: "C:\\Sample\\player",
    method: "registered",
    command: '"C:\\Sample\\player\\uninstall.exe"',
    target_path: null,
    files: [],
    file_count: 0,
    total_bytes: 0,
    other_programs: [],
    can_restore: false,
    requires_admin: false,
    running_processes: ["player.exe"],
    autostart: [],
    block_code: null,
    blocked_reason: null,
  },
};

const candidate = (full_name, stars) => ({
  full_name,
  html_url: `https://github.com/${full_name}`,
  owner: full_name.split("/")[0],
  stars,
  strong_match: true,
  match_reason: "",
  latest_release_tag: "v2.1.0",
  latest_release_date: "2026-12-01T00:00:00Z",
});
const statuses = ["outdated", "recent", "needs_check", "up_to_date", "untracked", "ignored"];
const counted = (apps) => ({ total: apps.length, ...Object.fromEntries(statuses.map((s) => [s, apps.filter((a) => a.status === s).length])) });
const MB = 1024 * 1024;
const backup = (id, app_id, app_name, version, megabytes, created_at, extra = {}) => ({
  backup_id: id, app_id, app_name, version, created_at, size_bytes: Math.round(megabytes * MB), restorable: true, leftover: false, ...extra,
});
const BACKUPS = [
  backup("bk-1", "subtitles", "Sample Subtitle Editor", "4.0.10", 2309, "2026-12-20T03:00:00Z"),
  backup("bk-2", "notes", "Sample Notes", "1.4.0", 64.2, "2026-12-22T03:00:00Z"),
  backup("bk-3", "notes", "Sample Notes", "1.3.0", 61.5, "2026-11-30T03:00:00Z"),
  backup("bk-4", "viewer", "Sample Viewer with a rather long product name", "2026.11.1", 30, "2026-11-28T03:00:00Z"),
  backup("bk-5", "viewer", "Sample Viewer with a rather long product name", "2026.10.2", 24, "2026-10-28T03:00:00Z", { restorable: false }),
  backup("bk-6", "paint", "Sample Paint", null, 1.8, null, { restorable: false, leftover: true }),
  backup("bk-7", "clock", "Sample Clock", "0.9", 0.6, "2026-10-01T03:00:00Z"),
];
const backupList = (backups, extra = {}) => ({ total_bytes: backups.reduce((sum, b) => sum + b.size_bytes, 0), keep_backups: true, max_count: 3, max_mb: 1024, over_limit: false, backups, ...extra });
const portable = (id, name, extra = {}) => item(id, name, { method: "github_portable", management: "github", winget_id: null, winget_source: null, can_rollback: true, ...extra });
const base = {
  config: {
    schema_version: "2.0",
    min_release_age_days: 3,
    include_prerelease: false,
    portable_dirs: [],
    links: {},
    unlinked: [],
    ignored: [],
    skipped_versions: {},
  },
  snapshot: {
    schema_version: "2.0",
    scanned_at: "2026-12-26T03:00:00Z",
    checked_at: "2026-12-26T03:00:00Z",
    min_release_age_days: 3,
    winget_error: null,
    warnings: [],
    apps: APPS,
  },
  summary: {
    ...counted(APPS),
    winget_upgrades: 5,
    github_linked: 0,
    partial_failures: 0,
  },
};

/** GitHub 릴리스로 업데이트하는 무설치 프로그램 */
const githubApp = (id, name, from, to, days, extra = {}) => {
  const repo = `example-labs/${id}`;
  const url = `https://github.com/${repo}`;
  return app(id, name, from, to, {
    publisher: "Example Labs",
    management: "github",
    sources: ["portable"],
    registry_arp_id: null,
    winget: null,
    status_reason_i18n: message("github_release_available"),
    github: { owner: "example-labs", repo: id, full_name: repo, html_url: url, original_full_name: null, owner_changed: false, repo_renamed: false, archived: false, evidence: { kind: "zone_identifier", file_path: `C:\\Tools\\${id}\\${id}.exe`, url: `${url}/releases/download/v${from}/${id}-win-x64.zip` } },
    origin: { kind: "github", confirmed: true, repo, url, evidence_code: "zone_identifier" },
    release: { tag_name: `v${to}`, display_version: to, name: `${name} ${to}`, published_at: "2026-12-06T03:00:00Z", age_days: days, prerelease: false, html_url: `${url}/releases/tag/v${to}`, release_notes: { untrusted: true, warning: "", source: "GitHub", content: "- Faster start\n- Export to SVG and PNG" } },
    install_location: `C:\\Tools\\${id}`,
    executable_path: `C:\\Tools\\${id}\\${id}.exe`,
    ...extra,
  });
};

/** README의 화면 그림에 쓰는 목록. 출처, 영향, 표시가 고르게 나오게 한다. */
const PREVIEW_APPS = (() => {
  const tool = (manager, name, from, to, days) =>
    app(name, name, from, to, {
      publisher: null,
      management: manager,
      sources: [manager],
      registry_arp_id: null,
      winget: null,
      status_reason_i18n: message("package_update_available"),
      update_risk: risk("one_by_one", "risk_dev_tool"),
      package: { manager, name, origin: "public_registry", latest_version: to, published_at: "2026-12-10T03:00:00Z", age_days: days, checked_at: "2026-12-26T03:00:00Z", lookup_error: null, update_command: `${manager} install ${name}@${to}` },
    });
  return [
    githubApp("canvas-note", "Canvas Note", "1.2.0", "1.4.0", 20, {
      descriptions: [{ untrusted: true, warning: "", source: "github_repo_description", content: "Offline diagram scratchpad with plain SVG export." }],
    }),
    githubApp("clip-shelf", "Clip Shelf", "0.8.1", "0.9.0", 12),
    tool("npm", "@example/build-tool", "3.1.0", "3.4.2", 16),
    tool("uv", "example-linter", "0.6.1", "0.9.0", 9),
    app("terminal", "Sample Terminal", "1.22.0", "1.23.1", { update_risk: risk("one_by_one", "risk_dev_tool") }),
    app("player", "Sample Player", "3.0.1", "3.1.0"),
    withWinget(app("studio", "Sample Studio", "2026.1.1", "2026.2.0", { update_risk: REMOVES_FIRST }), { upgrade_behavior: "uninstall_previous" }),
    app("vault", "Sample Vault", "5.2.0", "5.3.0", { protected: true }),
    githubApp("photo-sorter", "Photo Sorter", "2.0.0", "2.1.0", 1, { status: "recent", status_reason_i18n: message("release_too_recent", { age: 1, min_days: 3 }) }),
    ...["Sample Notes", "Sample Backup", "Sample Reader", "Sample Mixer"].map((name) => app(name, name, "2.4.0", "2.4.0", { status: "up_to_date", status_reason_i18n: message("winget_up_to_date") })),
  ];
})();

/** 배포판 패키지로 설치한 프로그램(Linux) */
function packaged(manager, id, name, from, to, fields = {}, extra = {}) {
  return app(id, name, from, to, {
    canonical_key: `${manager}:${id}`,
    status_reason_i18n: message("system_update_available", { manager }),
    management: manager,
    sources: [manager],
    install_location: manager === "apt" ? null : manager === "snap" ? `/snap/${id}` : `/var/lib/flatpak/app/${id}`,
    executable_path: manager === "apt" ? `/usr/bin/${id}` : null,
    registry_arp_id: null,
    winget: null,
    system_package: {
      manager,
      name: id,
      user_install: false,
      origin: { apt: "http://packages.example.test/ubuntu noble/main", flatpak: "flathub", snap: "latest/stable" }[manager],
      available_version: to,
      held: false,
      phased: false,
      auto_update: manager === "snap",
      waiting_for_close: false,
      essential: false,
      local: false,
      index_time: manager === "apt" ? "2026-12-10T03:00:00Z" : null,
      ...fields,
    },
    ...extra,
  });
}

const LINUX_APPS = [
  packaged("apt", "sample-editor", "Sample Editor", "1.4.0-1ubuntu1", "1.5.0-1ubuntu1"),
  packaged("apt", "sample-archive", "Sample Archive", "3.0-13", "3.0-14", { held: true }, { status: "ignored", status_reason_i18n: message("system_package_held", { manager: "apt" }) }),
  packaged("apt", "sample-agent", "Sample Agent", "1.8.1", "1.8.2", { phased: true }, { status: "recent", status_reason_i18n: message("system_package_phased") }),
  packaged("flatpak", "org.example.Viewer", "Sample Viewer", "0.40.0", "0.41.0", { revision: "0f".repeat(32), available_revision: "1f".repeat(32) }),
  packaged("flatpak", "runtimes", "Flatpak Runtime", null, null, { essential: true, revision: Array.from({ length: 12 }, (_, i) => `org.example.Platform/x86_64/${i} 0f0f0f0f0f0f`).join(", ") }, { status: "up_to_date", status_reason_i18n: message("system_up_to_date", { manager: "flatpak" }), install_location: null, update_risk: risk("one_by_one", "risk_language_runtime") }),
  packaged("snap", "sample-player", "Sample Player", "20.1", "22.0", { revision: "101", available_revision: "120", waiting_for_close: true }, { status_reason_i18n: message("snap_waiting_for_close") }),
  app("sample-tool", "Sample Tool", "1.4.0", "1.5.0", {
    management: "github",
    sources: ["portable"],
    status_reason_i18n: message("github_new_version"),
    install_location: "/home/user/Applications",
    executable_path: "/home/user/Applications/Sample-Tool.AppImage",
    registry_arp_id: null,
    winget: null,
  }),
];

const systemItem = (id, name, method, extra = {}) =>
  item(id, name, {
    management: method,
    method,
    winget_id: null,
    winget_source: null,
    verification: { kind: "tool_managed", expected_sha256: null, checksum_asset_name: null, warning: null },
    ...extra,
  });

const LINUX_PLAN = {
  ...plan([
    systemItem("sample-editor", "Sample Editor", "apt", { from_version: "1.4.0-1ubuntu1", to_version: "1.5.0-1ubuntu1", command: "apt-get install --only-upgrade sample-editor=1.5.0-1ubuntu1", requires_admin: true, needs_attention: true }),
    systemItem("org.example.Viewer", "Sample Viewer", "flatpak", { from_version: "0.40.0", to_version: "0.41.0", command: "flatpak update --system app/org.example.Viewer/x86_64/stable", requires_admin: true, needs_attention: true, can_rollback: true }),
  ]),
  also_changed: [
    { name: "libsample1", from: "1.4.0", to: "1.5.0" },
    { name: "libsample-data", from: null, to: "1.5.0" },
    { name: "sample-old", from: "1.0", to: null },
  ],
};

/** 배포판이 일부 PC부터 나누어 배포하는 패키지와 방금 출시된 프로그램 */
const PHASED_PLAN = plan([
  systemItem("sample-agent", "Sample Agent", "apt", { from_version: "1.8.1", to_version: "1.8.2", command: "apt-get install --only-upgrade sample-agent=1.8.2", requires_admin: true, needs_attention: true, is_recent: true, phased: true, release_age_days: null }),
  item("sample-tool", "Sample Tool", { management: "github", method: "github_portable", winget_id: null, winget_source: null, upgrade_behavior: null, is_recent: true, release_age_days: 1, verification: { kind: "github_digest", expected_sha256: null, checksum_asset_name: null, warning: null } }),
]);

/** 관리자 권한이 필요하고 영향이 크며 방금 출시된 원격 접속 프로그램 하나 */
const remote = (extra) =>
  item("remote", "Sample Remote Access", {
    management: "github",
    method: "github_installer",
    winget_id: null,
    winget_source: null,
    is_recent: true,
    release_age_days: 1,
    requires_admin: true,
    needs_attention: true,
    update_risk: risk("when_needed", "risk_remote_access"),
    selected_asset: { name: "sample-remote-setup-1.5.0.exe", size: 45120000, download_url: "", digest: null, kind: "installer_exe", score: 1, reason: "" },
    verification: { kind: "github_digest", expected_sha256: null, checksum_asset_name: null, warning: null },
    ...extra,
  });

/** 업데이트 출처가 없는 프로그램 */
const unmanaged = (id, name, extra = {}) =>
  app(id, name, "2.0", null, {
    status: "untracked",
    status_reason_i18n: message("no_update_source"),
    management: "unmanaged",
    sources: ["registry"],
    winget: null,
    signature: { status: "unsigned" },
    ...extra,
  });
const GROUPED_APPS = [
  app("notes", "Sample Notes", "1.4.0", "1.5.0"),
  app("editor", "Sample Editor", "3.0", "3.0", {
    status: "up_to_date",
    status_reason_i18n: message("winget_up_to_date"),
    security: { level: "no_information", severity: "unknown", no_information_reason: "no_data", findings: [], lookups: [{ source: "nvd", status: "no_data", checked_at: "2026-12-26T03:00:00Z" }] },
  }),
  unmanaged("viewer", "Sample Viewer"),
  unmanaged("board", "Sample Board", { signature: { status: "valid", signer: "Example" } }),
  unmanaged("hidden-tool", "Sample Hidden Tool", { origin_hidden: true, unknown_origin_exclusion: "hidden_by_user" }),
  unmanaged("chess", "Sample Chess", { unknown_origin_exclusion: "game" }),
  unmanaged("setup", "Sample Notes Setup", {
    sources: ["portable"],
    executable_path: "C:\\Users\\sample\\Downloads\\sample-notes-setup-1.5.0.exe",
    received_file: { reason: "installer", program_id: "notes" },
  }),
];
const ARCHIVE = {
  id: "archive-1",
  file_name: "sample-tool-1.4.0-win-x64.zip",
  archive_path: "C:\\Users\\sample\\Downloads\\sample-tool-1.4.0-win-x64.zip",
  size_bytes: 23400000,
  extracted_version: "1.4.0",
  github_full_name: "sample-org/tool",
  source_url: "https://github.com/sample-org/tool",
  latest_version: "1.5.0",
  latest_release_url: "https://github.com/sample-org/tool/releases/tag/v1.5.0",
  has_update: true,
};

/** 실사용 의견의 진행 상태. winget의 다운로드는 전체 크기를 모르는 채로 멈춘 듯할 수 있다. */
const slowProgress = (extra = {}) =>
  progress({
    stage: "download",
    cancellable: true,
    downloaded_bytes: 1258291,
    total_bytes: null,
    run_downloaded_bytes: 62000000,
    run_total_bytes: 345120000,
    run_total_incomplete: true,
    elevation_needed: true,
    download_slow: true,
    stalled_secs: 45,
    downloader: "delivery_optimization",
    downloader_hint: "wininet",
    message_i18n: message("progress_winget_download_slow", { package_id: "Example.App03", seconds: 45 }),
    ...extra,
  });
const mixedTools = plan([item("app-3", "Sample App 03"), item("scripts", "sample-scripts", { method: "npm", management: "npm", command: "npm install -g sample-scripts@1.5.0" })]);

const serviceProcess = (name, extra = {}) => ({ pid: 1200, started_at: "1", name, path: `C:\\Sample\\${name}`, ...extra });
const VM = serviceProcess("sample-vm.exe", { is_service: true, service_name: "SampleVMService", service_display_name: "Sample VM Service", close_block: "service" });
const HELPER = serviceProcess("sample-helper.exe", { respawned: true, parent_name: "Sample Desktop", parent_pid: 900 });

/** 새 버전이 따로 설치된 것, 백신이 막은 것, 닫아서는 끝나지 않는 프로세스 때문에 시작하지 못한 것 */
const feedbackResults = run([
  result("notes", "Sample Notes", "succeeded", message("result_installed_separately", { name: "Sample Notes 2", version: "2.0.0" }), {
    verified_version: "2.0.0",
    separate_install: { name: "Sample Notes 2", version: "2.0.0", identifier: "arp", package_id: "Example.notes", previous_remains: true },
    ...next("next_remove_old_version", { name: "Sample Notes" }),
  }),
  result("antivirus", "Sample Guarded", "failed", message("result_antivirus_blocked", { code: "0x800700E1" }), { block_code: "antivirus_blocked", retry_recommended: false, install_state: "kept", ...next("next_check_antivirus") }),
  result("tool", "Sample Tool", "failed", message("result_winget_failed", { exit_code: -1978335000, code: "8A1500E8" }), { install_state: "kept", retry_recommended: true, ...next("next_unknown_code") }),
  result("assistant", "Sample Assistant", "failed", message("result_service_process_running", { processes: "sample-vm.exe", service: "Sample VM Service" }), { block_code: "running_process", blocking_processes: [VM], ...next("next_stop_service", { service: "Sample VM Service" }) }),
  result("desktop", "Sample Desktop App", "failed", message("result_process_reopened", { processes: "sample-helper.exe", parent: "Sample Desktop" }), { block_code: "running_process", blocking_processes: [HELPER, VM], ...next("next_close_parent", { parent: "Sample Desktop" }) }),
]);

/** 닫아서는 끝나지 않는 프로세스가 있는 확인 창 */
const restartItems = [
  item("assistant", "Sample Assistant", { running_processes: ["sample-vm.exe"], running: [VM], close_block: "service" }),
  item("desktop", "Sample Desktop App", { running_processes: ["sample-helper.exe"], running: [serviceProcess("sample-helper.exe")] }),
];

/** 파일이 없는 항목, 새 버전이 따로 설치된 항목, winget 연결을 끊은 항목 */
const HEALTH_APPS = [
  app("broken", "Sample Broken", "1.0", "1.5", {
    status: "needs_check",
    status_reason_i18n: message("install_files_missing", { path: "C:\\Sample\\broken\\broken.exe" }),
    install_health: { missing_files: true, missing: [{ role: "uninstaller", path: "C:\\Sample\\broken\\uninstall.exe" }] },
  }),
  app("old", "Sample Old", "1.0", null, {
    status: "untracked",
    management: "unmanaged",
    winget: null,
    status_reason_i18n: message("superseded_by_separate", { name: "Sample New", version: "2.0" }),
    superseded_by: { app_id: "new", name: "Sample New", version: "2.0" },
    install_health: { missing_files: false, missing: [{ role: "display_icon", path: "C:\\Sample\\old\\old.ico" }] },
  }),
  app("new", "Sample New", "2.0", "2.0", { status: "up_to_date", status_reason_i18n: message("winget_up_to_date") }),
  // 버전 표기가 분명하지 않아 확인이 필요하지만 설치된 버전과 새 버전이 같은 항목
  app("same", "Sample Same", "2.0", "2.0", {
    status: "needs_check",
    status_reason_i18n: message("release_version_format_differs", { installed: "2.0", latest: "2.0" }),
    management: "github",
    sources: ["portable"],
    registry_arp_id: null,
    winget: null,
    github: { owner: "example-labs", repo: "same", full_name: "example-labs/same", html_url: "https://github.com/example-labs/same", original_full_name: null, owner_changed: false, repo_renamed: false, archived: false, evidence: { kind: "user_manual" } },
  }),
  app("unlinked", "Sample Unlinked", "1.0", null, { status: "untracked", status_reason_i18n: message("no_update_source"), management: "unmanaged", sources: ["registry"], winget: null, winget_unlinked: true, unlinked_winget_id: "Example.unlinked" }),
];

/** 주소의 `qaData=/sample-<이름>.json`으로 불러오는 자료 */
/** 저장소 소유자가 바뀌어 확인란이 하나 필요한 항목 */
const owned = (id, name, extra = {}) => item(id, name, { owner_changed: true, owner_change_detail: "old-org → new-org", ...extra });


/* 0.2.0의 화면: GitHub 링크 설치, 설정 기록, 정렬, 자체 업데이트, 주기적 확인 */

const RELEASE = {
  tag_name: "v1.4.0",
  display_version: "1.4.0",
  name: "Canvas Note 1.4.0",
  published_at: "2026-12-25T03:00:00Z",
  age_days: 1,
  prerelease: false,
  html_url: "https://github.com/example-labs/canvas-note/releases/tag/v1.4.0",
  release_notes: null,
};
const consent = (kind, code, params) => ({ kind, option: `--allow-${kind}`, message: "x", message_i18n: message(code, params) });
const caution = (code, key, params) => ({ code, message: "x", message_i18n: message(key, params) });
const ZIP = "canvas-note-1.4.0-windows-x86_64.zip";

const inspection = {
  schema_version: "2.0",
  inspected_at: "2026-12-26T03:00:00Z",
  repo: {
    full_name: "example-labs/canvas-note",
    html_url: "https://github.com/example-labs/canvas-note",
    description: { untrusted: true, warning: "", source: "github_repo_description", content: "Offline diagram scratchpad with plain SVG export." },
    stars: 1284,
    license: "MIT",
    archived: false,
    disabled: false,
    fork: false,
    private: false,
    created_at: "2025-01-01T00:00:00Z",
    pushed_at: "2026-12-25T00:00:00Z",
    default_branch: "main",
  },
  release: RELEASE,
  package: null,
  packages: [],
  is_recent: true,
  min_release_age_days: 3,
  os: "windows",
  arch: "x86_64",
  assets: [
    { name: ZIP, size: 23400000, kind: "portable_zip", usable: true, recommended: true, elevation: "not_needed" },
    { name: "canvas-note-1.4.0-windows-x86_64-setup.exe", size: 31200000, kind: "installer_exe", usable: true, recommended: false, elevation: "possible" },
  ],
  recommended_asset: ZIP,
  install_form: "portable",
  needs_asset_selection: false,
  verification: { kind: "none", expected_sha256: null, checksum_asset_name: null, warning: null },
  signature_files: [],
  installed: [{ app_id: "notes", name: "Sample Notes", version: "1.4.0", location: null, matched_by: "name", files_missing: false }],
  cautions: [caution("recent_release", "caution_recent_release", { age: 1 }), caution("unverified", "caution_unverified"), caution("fork", "caution_fork")],
  installable: true,
  readme_url: "https://github.com/example-labs/canvas-note#readme",
  next_command: null,
  next_steps: [],
};

const installPlan = {
  schema_version: "2.0",
  plan_id: "install-sample",
  created_at: "2026-12-26T03:00:00Z",
  repo: "example-labs/canvas-note",
  repo_url: inspection.repo.html_url,
  package: null,
  name: "canvas-note",
  version: "1.4.0",
  release: RELEASE,
  form: "portable",
  asset: { name: ZIP, size: 23400000, download_url: "", digest: null, kind: "portable_zip", score: 50, reason: "" },
  asset_candidates: [],
  needs_asset_selection: false,
  verification: inspection.verification,
  elevation: "not_needed",
  target_dir: "C:\\Users\\sample\\AppData\\Local\\Programs\\canvas-note",
  reason: "Diagrams for meeting notes",
  cautions: inspection.cautions,
  required_options: [consent("recent", "confirm_recent", { age: 1 }), consent("unverified", "confirm_unverified")],
  possible_options: ["--allow-unsigned"],
  installed: inspection.installed,
  block_code: null,
  blocked_reason: null,
  blocked_reason_i18n: null,
  next_action: null,
  next_action_i18n: null,
  readme_url: inspection.readme_url,
  next_command: null,
  next_steps: [],
};

const installResult = (fields) => ({
  schema_version: "2.0",
  plan_id: "install-sample",
  run_id: "run-sample",
  repo: "example-labs/canvas-note",
  name: "canvas-note",
  version: "1.4.0",
  outcome: "failed",
  block_code: null,
  required_options: [],
  reason: "x",
  reason_i18n: message("install_needs_consent"),
  next_action: null,
  next_action_i18n: null,
  failure: null,
  exit_code: null,
  artifact_name: ZIP,
  sha256: null,
  signature: null,
  app_id: null,
  installed_version: null,
  location: null,
  executable_path: null,
  warnings: [],
  next_command: null,
  next_steps: [],
  ...fields,
});

// 이름에 설치 파일이라는 표시가 없는 .exe와 같은 이름의 ZIP을 함께 올린 릴리스
const UNMARKED = "canvas-note-1.4.0-windows-x86-64.exe";
const UNMARKED_ZIP = UNMARKED.replace(".exe", ".zip");
const unmarkedPlan = {
  ...installPlan,
  asset: { ...installPlan.asset, name: UNMARKED, size: 19900000, kind: "portable_exe" },
  verification: { kind: "github_digest", expected_sha256: "a".repeat(64), checksum_asset_name: null, warning: null },
  cautions: [],
  required_options: [consent("recent", "confirm_recent", { age: 1 })],
  repo_id: 7,
};
const unmarkedInstaller = { ...unmarkedPlan, plan_id: "install-sample-2", form: "installer", target_dir: null, elevation: "possible", asset: { ...unmarkedPlan.asset, kind: "installer_exe" } };

const RUNTIME = ".NET 11 Desktop Runtime (x64)";
const failure = {
  code: "missing_component",
  component: RUNTIME,
  component_url: "https://dotnet.microsoft.com/download/dotnet/11.0",
  detail: "[0A1C:2F30] You must install or update .NET to run this application. Framework: 'Microsoft.WindowsDesktop.App', version '11.0.0' (x64)",
  source: "installer_log",
  message: "x",
  message_i18n: message("failure_needs_component", { component: RUNTIME }),
  next_action: "x",
  next_action_i18n: message("next_install_component", { component: RUNTIME }),
};

const INSTALL_ANSWERS = {
  confirm: installResult({
    block_code: "confirmation_required",
    required_options: [consent("unsigned", "confirm_unsigned")],
    next_action: "x",
    next_action_i18n: message("next_confirm_options"),
  }),
  done: installResult({
    outcome: "succeeded",
    reason_i18n: message("install_done", { name: "canvas-note", version: "1.4.0" }),
    app_id: "notes",
    location: installPlan.target_dir,
  }),
  failed: installResult({ reason_i18n: failure.message_i18n, next_action: "x", next_action_i18n: failure.next_action_i18n, failure }),
};

const STAGE2_APPS = [
  app("patchcrab", "PatchCrab", "0.1.0", "0.2.0", {
    itself: true,
    management: "github",
    winget: null,
    status_reason_i18n: message("github_new_version"),
    installed_at: "2026-12-20T03:00:00Z",
  }),
  ...APPS.map((a, i) => ({ ...a, installed_at: i === 0 ? null : `2026-1${i % 3}-0${i + 1}T03:00:00Z` })),
  app("canvas", "Canvas Note", "1.4.0", "1.4.0", {
    status: "up_to_date",
    status_reason_i18n: message("github_up_to_date"),
    management: "github",
    sources: ["portable"],
    winget: null,
    install_location: null,
    installed_at: "2026-12-25T03:00:00Z",
    found_location: { path: "C:\\Users\\sample\\AppData\\Local\\Programs\\canvas-note", source: "start_menu" },
    setup: {
      reason: "Diagrams for meeting notes",
      installed: {
        repo: "example-labs/canvas-note",
        tag: "v1.4.0",
        version: "1.4.0",
        asset: ZIP,
        asset_pattern: "canvas-note-*-windows-x86_64.zip",
        kind: "portable_zip",
        location: "C:\\Users\\sample\\AppData\\Local\\Programs\\canvas-note",
        installed_at: "2026-12-25T03:00:00Z",
      },
      steps: [
        { id: "s1", recorded_at: "2026-12-25T03:10:00Z", kind: "environment", text: "CANVAS_HOME=D:\\Notes\\diagrams", how_to_revert: "Delete the CANVAS_HOME variable.", source_url: "https://github.com/example-labs/canvas-note#readme" },
        { id: "s2", recorded_at: "2026-12-25T03:12:00Z", kind: "startup", text: "Added a shortcut to shell:startup so it opens at sign-in." },
      ],
    },
  }),
  app("same", "Sample Same", "2.0", "v2.0", { status: "up_to_date", status_reason_i18n: message("winget_up_to_date") }),
  app("fresh", "Sample Fresh", "3.0.0", "3.1.0", { status: "recent", status_reason_i18n: message("release_too_recent", { age: 1, min_days: 3 }), first_seen_at: "2026-12-26T03:00:00Z" }),
];

const stage2History = {
  entries: [
    {
      history_id: "f1",
      app_id: "notes",
      app_name: "Sample Notes",
      timestamp: "2026-12-26T04:55:06Z",
      method: "github_installer",
      from_version: "1.4.0",
      to_version: "1.5.0",
      artifact_name: "sample-notes-1.5.0-setup.exe",
      sha256: null,
      outcome: "failed",
      message: "x",
      message_i18n: failure.message_i18n,
      next_action: "x",
      next_action_i18n: failure.next_action_i18n,
      backup_id: null,
      can_rollback: false,
      failure,
    },
    {
      history_id: "f2",
      app_id: "snake3",
      app_name: "Snake3 2025.12-1",
      timestamp: "2026-12-26T04:40:00Z",
      method: "github_installer",
      from_version: "2025.12-1",
      to_version: "2026.07-1",
      artifact_name: "snake3-2026.07-1-setup.exe",
      sha256: null,
      outcome: "failed",
      message: "x",
      message_i18n: message("result_version_not_confirmed"),
      next_action: "x",
      next_action_i18n: message("next_check_installed_yourself"),
      backup_id: null,
      can_rollback: false,
      failure,
    },
  ],
  backups_by_app: {},
};

/** 자체 업데이트를 마친 뒤의 목록. PatchCrab만 최신으로 바뀐다. */
const UPDATED_APPS = STAGE2_APPS.map((a) =>
  a.id === "patchcrab"
    ? app("patchcrab", "PatchCrab", "0.2.0", "0.2.0", { itself: true, management: "github", winget: null, status: "up_to_date", status_reason_i18n: message("github_up_to_date"), installed_at: a.installed_at })
    : a,
);

const stage2 = {
  ...base,
  snapshot: { ...base.snapshot, apps: STAGE2_APPS },
  summary: { ...base.summary, ...counted(STAGE2_APPS) },
  qaHistory: stage2History,
  qaPlan: plan([item("notes", "Sample Notes"), item("snake3", "Snake3 2025.12-1")]),
  qaRun: run([
    result("notes", "Sample Notes", "failed", failure.message_i18n, { failure, next_action: "x", next_action_i18n: failure.next_action_i18n }),
    result("snake3", "Snake3 2025.12-1", "failed", message("result_version_not_confirmed"), { failure, ...next("next_check_installed_yourself") }),
  ]),
};

const downloading = (extra) =>
  progress({
    app_id: "canvas-note",
    app_name: "canvas-note",
    item_index: 1,
    item_total: 1,
    stage: "download",
    cancellable: true,
    downloaded_bytes: 14 * MB,
    total_bytes: 23400000,
    message_i18n: message("progress_download", { file: ZIP }),
    resumed_from: 9 * MB,
    ...extra,
  });

const NOTES_SETUP = "sample-notes-1.5.0-setup.exe";

const selfPlan = {
  schema_version: "2.0",
  plan_id: "self-sample",
  created_at: "2026-12-26T03:00:00Z",
  form: "windows_portable",
  location: "C:\\Tools\\PatchCrab",
  current_version: "0.1.0",
  latest_version: "0.2.0",
  update_available: true,
  release: { ...RELEASE, tag_name: "v0.2.0", html_url: "https://github.com/example-labs/patchcrab/releases/tag/v0.2.0" },
  asset: { name: "PatchCrab_0.2.0_windows_x64_portable.zip", size: 12400000, download_url: "", sha256: "0".repeat(64) },
  is_recent: true,
  required_options: [consent("recent", "confirm_recent", { age: 1 })],
  block_code: null,
  blocked_reason: null,
  blocked_reason_i18n: null,
  next_action: null,
  next_action_i18n: null,
  next_command: null,
  next_steps: [],
};

const selfResult = (fields) => ({
  schema_version: "2.0",
  plan_id: "self-sample",
  form: "windows_portable",
  from_version: "0.1.0",
  to_version: "0.2.0",
  outcome: "updated",
  block_code: null,
  required_options: [],
  reason: "x",
  reason_i18n: message("self_updated", { version: "0.2.0" }),
  next_action: null,
  next_action_i18n: null,
  artifact_name: selfPlan.asset.name,
  sha256: null,
  restart_required: true,
  next_command: null,
  next_steps: [],
  ...fields,
});

const SELF_ANSWERS = {
  updated: selfResult({ next_action: "x", next_action_i18n: message("next_self_restart") }),
  ready: selfResult({ form: "windows_installer", outcome: "ready_to_install", reason_i18n: message("self_ready_to_install"), next_action: "x", next_action_i18n: message("next_self_installer_runs") }),
  failed: selfResult({ outcome: "failed", reason_i18n: message("self_app_running"), next_action: "x", next_action_i18n: message("next_self_close_app"), restart_required: false }),
  upToDate: { ...selfPlan, current_version: "0.2.0", latest_version: "0.2.0", is_recent: false, update_available: false, asset: null, required_options: [], block_code: "up_to_date", blocked_reason: "x", blocked_reason_i18n: message("self_up_to_date") },
};

const BACKGROUND = {
  enabled: false,
  interval_hours: 24,
  supported: true,
  unsupported_reason: null,
  unsupported_reason_i18n: null,
  registered: false,
  registration: "absent",
  problem: null,
  problem_i18n: null,
  settings_error: null,
  settings_error_i18n: null,
  app_moved: false,
  last_run_at: null,
  last_outcome: null,
};

export const STAGE2 = {
  inspection,
  installPlan,
  blockedPlan: {
    ...installPlan,
    required_options: [],
    block_code: "folder_not_empty",
    blocked_reason: "x",
    blocked_reason_i18n: message("install_folder_in_use", { path: installPlan.target_dir }),
    next_action: "x",
    next_action_i18n: message("next_choose_empty_folder", { path: `${installPlan.target_dir}-2` }),
  },
  install: INSTALL_ANSWERS,
  unmarked: {
    inspection: {
      ...inspection,
      assets: [
        { ...inspection.assets[0], name: UNMARKED_ZIP },
        { ...inspection.assets[0], name: UNMARKED, size: 19900000, kind: "portable_exe", recommended: false },
      ],
      recommended_asset: UNMARKED_ZIP,
    },
    portable: unmarkedPlan,
    installer: unmarkedInstaller,
    found: installResult({
      block_code: "asset_is_installer",
      reason_i18n: message("install_file_is_installer", { file: UNMARKED }),
      next_action: "x",
      next_action_i18n: message("next_install_as_installer"),
      artifact_name: UNMARKED,
      portable_asset: UNMARKED_ZIP,
    }),
    done: { ...INSTALL_ANSWERS.done, plan_id: unmarkedInstaller.plan_id, artifact_name: UNMARKED, location: "C:\\Program Files\\Canvas Note" },
  },
  selfPlan,
  self: SELF_ANSWERS,
  background: {
    off: BACKGROUND,
    on: { ...BACKGROUND, enabled: true, registered: true, registration: "present", last_run_at: "2026-12-26T01:00:00Z", last_outcome: "nothing_new" },
    missing: { ...BACKGROUND, enabled: true, registered: false },
    moved: { ...BACKGROUND, enabled: true, registered: true, registration: "present", app_moved: true },
    leftover: {
      ...BACKGROUND,
      registered: true,
      registration: "present",
      problem: "x",
      problem_i18n: message("background_register_failed", {
        detail: message("background_step_exit", { command: "schtasks /Delete", code: "1", detail: "ERROR: Access is denied." }),
      }),
    },
    unknown: {
      ...BACKGROUND,
      registration: "unknown",
      problem: "x",
      problem_i18n: message("background_query_failed", {
        detail: message("background_step_exit", { command: "schtasks /Query", code: "1", detail: "ERROR: Access is denied." }),
      }),
    },
    unsupported: { ...BACKGROUND, supported: false, unsupported_reason: "x", unsupported_reason_i18n: message("background_unsupported") },
  },
  inventory: { snapshot: stage2.snapshot, summary: stage2.summary },
};

const updated = { ...stage2, snapshot: { ...stage2.snapshot, apps: UPDATED_APPS }, summary: { ...stage2.summary, ...counted(UPDATED_APPS) } };

// 0.3.0: 버전 고르기, 버전 고정, 찾기

const PIN = { tag: "v1.2.0", version: "1.2.0", pinned_at: "2026-12-20T03:00:00Z", matches: true };
const VULNERABLE = {
  level: "vulnerable",
  severity: "high",
  fixed_by_update: "vulnerable",
  findings: [
    {
      id: "GHSA-xxxx-xxxx-xxxx",
      cve_ids: ["CVE-2026-00000"],
      ghsa_ids: ["GHSA-xxxx-xxxx-xxxx"],
      source: "github_advisory",
      severity: "high",
      applicability: "affected",
      known_exploited: false,
      title: { untrusted: true, warning: "", source: "github_advisory", content: "Path traversal when opening a shared file" },
      vulnerable_range: { untrusted: true, warning: "", source: "github_advisory", content: "< 2.4.0" },
      fixed_versions: ["2.4.0"],
      fix_state: "fixed_by_update",
      url: "https://github.com/advisories/GHSA-xxxx-xxxx-xxxx",
      checked_at: "2026-12-26T03:00:00Z",
    },
  ],
  lookups: [{ source: "github_advisory", status: "found", checked_at: "2026-12-26T03:00:00Z" }],
};
const VERSION_APPS = [
  githubApp("canvas-note", "Canvas Note", "1.2.0", "1.4.0", 20, { pin: { ...PIN, state: "update_available", reason: "1.4 drops the old export format" } }),
  githubApp("clip-shelf", "Clip Shelf", "2.1.0", "2.4.0", 6, { security: VULNERABLE, pin: { ...PIN, tag: "v2.1.0", version: "2.1.0", state: "security_fix" } }),
  githubApp("photo-sorter", "Photo Sorter", "2.1.0", "2.1.0", 9, { status: "up_to_date", status_reason_i18n: message("github_up_to_date"), pin: { ...PIN, tag: "v2.0.0", version: "2.0.0", state: "mismatch", matches: false } }),
  githubApp("sample-reader", "Sample Reader", "3.0.0", "3.0.0", 40, { status: "up_to_date", status_reason_i18n: message("github_up_to_date"), pin: { ...PIN, tag: "v3.0.0", version: "3.0.0", state: "current" } }),
  githubApp("sample-mixer", "Sample Mixer", "1.3.0", "1.4.0", 12),
  githubApp("sample-suite", "Sample Suite", "5.1.0", "5.2.0", 12, { sources: ["registry"] }),
];

const releaseChoice = (tag, published_at, fields = {}) => ({
  tag,
  version: tag.slice(1),
  published_at,
  age_days: 10,
  prerelease: false,
  usable: true,
  has_digest: true,
  html_url: `https://github.com/example-labs/sample-mixer/releases/tag/${tag}`,
  ...fields,
});
const listing = (releases, extra = {}) => ({ schema_version: "2.0", repo: "example-labs/sample-mixer", page: 1, has_more: false, hidden_prereleases: 1, releases, ...extra });
const VERSIONS = [
  releaseChoice("v1.4.0", "2026-12-14T03:00:00Z", { relation: "newer" }),
  releaseChoice("v1.3.0", "2026-11-02T03:00:00Z", { relation: "installed" }),
  releaseChoice("v1.2.0", "2026-09-20T03:00:00Z", { relation: "older" }),
  releaseChoice("v1.1.0", "2026-07-11T03:00:00Z", { relation: "older", usable: false }),
];
const OLDER_ZIP = ZIP.replace("1.4.0", "1.2.0");
const OLDER = { ...RELEASE, tag_name: "v1.2.0", display_version: "1.2.0", age_days: 97, html_url: "https://github.com/example-labs/canvas-note/releases/tag/v1.2.0" };

const catalogItem = (repo_id, repo, category, stars, blurbs, extra = {}) => ({
  repo_id,
  repo,
  name: repo.split("/")[1],
  description: blurbs.en,
  blurbs,
  category,
  kind: "app",
  stars,
  stars_delta_7d: null,
  created_at: "2024-03-01T00:00:00Z",
  latest_tag: "v1.4.0",
  latest_published_at: "2026-12-20T03:00:00Z",
  license: "MIT",
  platforms: ["windows-x64"],
  forms: ["portable"],
  has_digest: true,
  localized_readmes: {},
  homepage: null,
  url: `https://github.com/${repo}`,
  is_new_repo: false,
  fits_this_pc: true,
  installed: null,
  ...extra,
});
const CATALOG = {
  schema_version: "2.0",
  source: "downloaded",
  generated_at: "2026-12-26T01:00:00Z",
  expires_at: "2027-01-25T01:00:00Z",
  is_expired: false,
  feeds: { trending: [2, 1, 3], new_releases: [4, 2, 5, 6], popular: [6, 1, 4, 3, 5] },
  removed_installed: [],
  entries: [
    catalogItem(1, "example-labs/canvas-note", "productivity", 1284, { en: "Offline diagram scratchpad with SVG export", ja: "SVG で書き出せるオフラインの作図メモ", ko: "SVG로 내보낼 수 있는 오프라인 도표 메모" }, {
      stars_delta_7d: 96,
      installed: { app_id: "canvas-note", name: "Canvas Note", version: "1.2.0" },
    }),
    catalogItem(2, "sample-tools/clip-board-history", "utilities", 2310, { en: "Searchable clipboard history", ja: "検索できるクリップボード履歴", ko: "검색할 수 있는 클립보드 기록" }, {
      stars_delta_7d: 1240,
      created_at: "2026-12-10T00:00:00Z",
      is_new_repo: true,
      platforms: ["windows-x64", "windows-arm64", "linux-x64"],
      forms: ["installer", "portable", "appimage", "deb"],
      localized_readmes: { ko: "https://github.com/sample-tools/clip-board-history/blob/main/README.ko.md", ja: "https://github.com/sample-tools/clip-board-history/blob/main/README.ja.md", en: "https://github.com/sample-tools/clip-board-history/blob/main/docs/README.en.md" },
    }),
    catalogItem(3, "sample-organization-with-a-long-name/a-repository-with-a-very-long-descriptive-name-for-desktop-users", "media", 48120, { en: "Cuts, joins, and converts video without re-encoding, with a timeline that shows every keyframe", ja: "再エンコードせずに動画を切り取り、結合、変換。すべてのキーフレームをタイムラインに表示", ko: "다시 인코딩하지 않고 영상을 자르고 잇고 변환하는 도구. 모든 키프레임을 타임라인에 표시" }, { forms: ["installer"], license: null }),
    catalogItem(4, "sample-tools/log-reader", "developer", 9120, { en: "Follows and filters large log files", ja: "大きなログファイルを追跡して絞り込み", ko: "큰 로그 파일을 따라가며 거르는 도구" }),
    catalogItem(5, "sample-tools/net-probe", "network", 760, { en: "Shows open connections by app", ja: "アプリごとの接続を表示", ko: "프로그램별 연결 표시" }, { platforms: ["linux-x64", "linux-arm64"], forms: ["deb"], fits_this_pc: false }),
    catalogItem(6, "sample-tools/key-box", "security", 61200, { en: "Password manager that keeps its data in one local file", ja: "データを 1 つのローカルファイルに保存するパスワード管理アプリ", ko: "PC의 파일 하나에 저장하는 비밀번호 관리 프로그램" }, { forms: ["installer", "portable"] }),
  ],
};

export const VERSIONED = {
  listing: listing(VERSIONS, { has_more: true }),
  more: listing([releaseChoice("v0.9.0", "2025-12-01T03:00:00Z", { relation: "older" })], { page: 2 }),
  withPrereleases: listing([releaseChoice("v1.5.0-beta.1", "2026-12-24T03:00:00Z", { relation: "newer", prerelease: true }), ...VERSIONS]),
  // 새로 설치할 때는 설치된 버전과 비교할 것이 없다.
  installListing: listing(VERSIONS.map(({ relation, ...choice }) => choice)),
  olderInspection: {
    ...inspection,
    release: OLDER,
    requested_tag: "v1.2.0",
    latest_release: RELEASE,
    is_recent: false,
    installed: [],
    assets: inspection.assets.map((file) => ({ ...file, name: file.name.replace("1.4.0", "1.2.0") })),
    recommended_asset: OLDER_ZIP,
    cautions: [caution("known_vulnerability", "caution_known_vulnerability", { version: "1.2.0", ids: "CVE-2026-00000" }), caution("unverified", "caution_unverified")],
  },
  olderPlan: { ...installPlan, version: "1.2.0", release: OLDER, asset: { ...installPlan.asset, name: OLDER_ZIP }, requested_tag: "v1.2.0", latest_release: RELEASE, pin: true, cautions: [caution("known_vulnerability", "caution_known_vulnerability", { version: "1.2.0", ids: "CVE-2026-00000" })], required_options: [consent("unverified", "confirm_unverified")] },
  mismatch: { ...inspection, installed: [], installable: false, cautions: [caution("repo_mismatch", "caution_repo_mismatch")] },
  switchPlan: plan([
    portable("sample-mixer", "Sample Mixer", {
      from_version: "1.3.0",
      to_version: "1.2.0",
      release_age_days: 97,
      selected_asset: asset("sample-mixer-1.2.0-win-x64.zip", 12400000, "asset_portable_archive"),
      verification: { kind: "github_digest", expected_sha256: null, checksum_asset_name: null, checksum_asset_name_i18n: message("checksum_github_digest"), warning: null },
      switch: {
        release: OLDER,
        downgrade: true,
        pin: true,
        cautions: [caution("downgrade", "caution_downgrade", { installed: "1.3.0" }), caution("known_vulnerability", "caution_known_vulnerability", { version: "1.2.0", ids: "CVE-2026-00000" })],
      },
    }),
  ]),
  catalog: CATALOG,
};
/** 저장소를 직접 연결했고, winget은 같은 등록에 다른 제작자의 패키지를 이어 둔 프로그램 */
const RELINKED = githubApp("battery-hub", "Battery Hub", "1.1.5", "1.1.5", 6, {
  status: "up_to_date",
  status_reason_i18n: message("up_to_date"),
  sources: ["registry", "winget"],
  registry_arp_id: "ARP\\User\\X64\\battery-hub",
  other_winget: { package_id: "OtherMaker.BatteryHub", installed_version: "1.1.5", available_version: "2.1.4", source: "winget", local_identifier: null, found_by_id: true },
});
RELINKED.github.evidence = { kind: "user_manual" };
RELINKED.origin.evidence_code = "user_manual";
const versions = { ...base, snapshot: { ...base.snapshot, apps: VERSION_APPS }, summary: { ...base.summary, ...counted(VERSION_APPS) } };

export const SAMPLES = {
  versions: { ...versions, qaCatalog: CATALOG },
  relinked: { ...versions, snapshot: { ...versions.snapshot, apps: [RELINKED, ...VERSION_APPS] }, summary: { ...base.summary, ...counted([RELINKED, ...VERSION_APPS]) } },
  catalogold: {
    ...versions,
    qaCatalog: {
      ...CATALOG,
      generated_at: "2026-11-01T01:00:00Z",
      expires_at: "2026-12-01T01:00:00Z",
      is_expired: true,
      feeds: { ...CATALOG.feeds, trending: [] },
      refresh_error: "x",
      refresh_error_i18n: message("catalog_refresh_failed", { detail: message("http_status", { status: 503 }) }),
      removed_installed: [{ app_id: "photo-sorter", app_name: "Photo Sorter", repo_id: 9, repo: "example-labs/photo-sorter", reason: "archived_or_removed", removed_at: "2026-10-30T00:00:00Z" }],
    },
  },
  stage2,
  // 두 개 가운데 첫 번째를 이어받는 중이라 아직 끝난 것이 없다.
  stage2resume: {
    ...stage2,
    qaPlan: plan([
      item("notes", "Sample Notes", { method: "github_installer", winget_id: null, winget_source: null, selected_asset: asset(NOTES_SETUP, 23400000, "asset_installer") }),
      item("snake3", "Snake3 2025.12-1"),
    ]),
    qaProgress: downloading({ app_id: "notes", app_name: "Sample Notes", item_total: 2, completed: counts, message_i18n: message("progress_download", { file: NOTES_SETUP }) }),
  },
  stage2running: {
    ...stage2,
    qaInstallProgress: downloading({ completed: counts }),
    qaSelfProgress: downloading({
      app_id: "patchcrab",
      app_name: "PatchCrab",
      completed: counts,
      downloaded_bytes: 7 * MB,
      total_bytes: selfPlan.asset.size,
      resumed_from: 4 * MB,
      message_i18n: message("progress_download", { file: selfPlan.asset.name }),
    }),
  },
  stage2installing: { ...stage2, qaInstallProgress: downloading({ stage: "apply", cancellable: false, completed: counts, message_i18n: message("progress_install_place"), resumed_from: null }) },
  stage2current: updated,
  stage2settled: { ...updated, qaSettled: { from_version: "0.1.0", to_version: "0.2.0", updated: true, message: "x", message_i18n: message("self_updated", { version: "0.2.0" }) } },
  stage2unsettled: { ...stage2, qaSettled: { from_version: "0.1.0", to_version: "0.2.0", updated: false, message: "x", message_i18n: message("self_not_updated", { version: "0.2.0" }) } },
  slow: { ...base, qaPlan: mixedTools, qaProgress: slowProgress() },
  // 이미 다른 방식으로 받는 중이라 권할 것이 없음
  slownohint: { ...base, qaPlan: mixedTools, qaProgress: slowProgress({ downloader: "wininet", downloader_hint: null, total_bytes: 45120000, run_total_incomplete: false }) },
  preparing: { ...base, qaPlan: mixedTools, qaProgress: progress({ stage: "prepare", cancellable: false, message_i18n: message("progress_winget_prepare", { package_id: "Example.App03" }) }) },
  feedback: { ...base, qaPlan: plan([item("notes", "Sample Notes")]), qaRun: feedbackResults, qaUninstall: { notes: { ...uninstall.player, app_id: "notes", app_name: "Sample Notes", version: "1.4.0", location: "C:\\Sample\\notes", command: '"C:\\Sample\\notes\\uninstall.exe"', running_processes: [] } } },
  restarters: { ...base, qaPlan: plan(restartItems), qaClose: { desktop: { step: "open", phase: "not_responding", remaining: [HELPER] } } },
  health: {
    ...base,
    snapshot: { ...base.snapshot, apps: [...APPS, ...HEALTH_APPS] },
    summary: { ...base.summary, ...counted([...APPS, ...HEALTH_APPS]) },
    qaUninstall: { broken: { ...uninstall.player, app_id: "broken", app_name: "Sample Broken", command: null, block_code: "no_uninstaller", blocked_reason: "x", blocked_reason_i18n: message("uninstall_uninstaller_missing"), running_processes: [] } },
  },
  onecheck: { ...base, qaPlan: plan([owned("notes", "Sample Notes")]) },
  severalchecks: { ...base, qaPlan: plan([owned("studio", "Sample Studio", { protected: true, driver: true, upgrade_behavior: "uninstall_previous", update_risk: REMOVES_FIRST })]) },
  // 같은 확인이 필요한 프로그램 넷과 경고만 있는 것, 없는 것
  manychecks: {
    ...base,
    qaPlan: plan([
      item("calm", "Sample Calm"),
      item("recent", "Sample Recent", { is_recent: true, release_age_days: 1 }),
      ...["Editor", "Paint", "Music", "Chat"].map((n) => owned(n.toLowerCase(), `Sample ${n}`)),
    ]),
  },
  // 다른 패키지도 바꿔야 해서 실패한 `.deb`. 다시 하면 그 카드에서 확인받는다.
  debretry: {
    ...base,
    qaPlan: plan([
      item("deb", "Sample Deb", {
        management: "github",
        method: "github_deb",
        winget_id: null,
        winget_source: null,
        upgrade_behavior: null,
        selected_asset: asset("sample-deb_1.5.0_amd64.deb", 12000000, "asset_installer"),
        verification: { kind: "github_digest", expected_sha256: null, checksum_asset_name: null, warning: null },
      }),
    ]),
    qaRun: run([result("deb", "Sample Deb", "failed", message("result_system_changes", { packages: "libsample1" }), { method: "github_deb", block_code: "system_changes" })]),
  },
  systemchanges: {
    ...base,
    qaPlan: {
      ...LINUX_PLAN,
      items: [
        ...LINUX_PLAN.items,
        owned("sample-tool", "Sample Tool", {
          management: "github",
          method: "github_portable",
          winget_id: null,
          winget_source: null,
          upgrade_behavior: null,
          selected_asset: asset("sample-tool-1.5.0-win-x64.zip", 23400000, "asset_portable_archive"),
          verification: { kind: "github_digest", expected_sha256: null, checksum_asset_name: null, warning: null },
        }),
      ],
    },
  },
  preview: { ...base, snapshot: { ...base.snapshot, apps: PREVIEW_APPS }, summary: { ...base.summary, ...counted(PREVIEW_APPS) } },
  first: { ...base, snapshot: null, summary: null },
  first_linux: { ...base, platform: "linux", snapshot: null, summary: null },
  limited: {
    ...base,
    snapshot: {
      ...base.snapshot,
      winget_error: "x",
      winget_error_i18n: message("winget_not_installed"),
      apps: base.snapshot.apps.map((app, i) => (i < 2 ? { ...app, check_meta: { ...app.check_meta, stale_due_to_rate_limit: true, rate_limit_reset_at: "2026-12-26T03:40:00Z" } } : app)),
    },
  },
  // winget 조회가 실패해 이전 결과를 유지한 목록. 이전 결과가 없는 하나만 확인 필요이다.
  earlier: {
    ...base,
    snapshot: {
      ...base.snapshot,
      winget_error: "x",
      winget_error_i18n: message("winget_upgrade_list_failed", { detail: message("winget_exit_code_only", { code: "-1978335231 (0x8A150001)" }) }),
      apps: APPS.map((app, i) => {
        const error_i18n = message("winget_upgrade_list_failed", { detail: message("winget_exit_code_only", { code: "-1978335231 (0x8A150001)" }) });
        const failed = { ...app, check_meta: { ...app.check_meta, checked_at: null, error: "x", error_i18n } };
        return i === 1
          ? { ...failed, status: "needs_check", latest_version_raw: null, latest_version_display: null, status_reason_i18n: message("winget_check_failed", { detail: error_i18n }) }
          : { ...failed, earlier_result_at: "2026-12-25T07:49:00Z" };
      }),
    },
    summary: { ...base.summary, ...counted(APPS), outdated: counted(APPS).outdated - 1, needs_check: 1 },
  },
  list: { ...base, running_as_admin: true, qaUninstall: uninstall, qaHistory: history },
  devbuild: { ...base, build_label: "dev · 1a2b3c4" },
  firstdev: { ...base, snapshot: null, summary: null, build_label: "dev · 1a2b3c4" },
  interrupted: {
    ...base,
    qaInterrupted: {
      app_id: "player",
      app_name: "Sample Player",
      message: "",
      message_i18n: message("interrupted_update"),
    },
    qaDiagnostics: {
      files: [
        { name: "system.json", bytes: 1204 },
        { name: "apps.json", bytes: 2310 },
        { name: "plan.json", bytes: 4096 },
        { name: "history.json", bytes: 1893 },
        { name: "log.jsonl", bytes: 48211 },
        { name: "winget/20261226-031500-7f1c-Example.LongPackageName.SamplePlayer.log", bytes: 20480 },
      ],
      total_bytes: 78194,
      redactions: 37,
      apps: ["Sample Player"],
    },
  },
  linux: {
    ...base,
    platform: "linux",
    snapshot: {
      ...base.snapshot,
      warnings: ["x"],
      warnings_i18n: [message("apt_index_old", { date: "2026-12-10" })],
      system_scan_errors: [{ manager: "snap", code: "timeout" }],
      apps: LINUX_APPS,
    },
    summary: { ...base.summary, ...counted(LINUX_APPS), winget_upgrades: 0 },
    qaPlan: LINUX_PLAN,
    qaRun: run([
      result("sample-editor", "Sample Editor", "failed", message("result_apt_locked"), { method: "apt", from_version: "1.4.0-1ubuntu1", to_version: "1.5.0-1ubuntu1", install_state: "kept", verified_version: "1.4.0-1ubuntu1", ...next("next_wait_apt") }),
      result("org.example.Viewer", "Sample Viewer", "succeeded", message("result_version_confirmed"), { method: "flatpak", from_version: "0.40.0", to_version: "0.41.0", verified_version: "0.41.0" }),
      result("sample-portable", "Sample Portable", "failed", message("portable_admin_required"), { method: "github_portable", block_code: "admin_required", ...next("next_open_release_page") }),
    ]),
    qaUninstall: {
      "sample-editor": {
        ...uninstall.player,
        app_id: "sample-editor",
        app_name: "Sample Editor",
        version: "1.4.0-1ubuntu1",
        location: null,
        method: "apt",
        command: "apt-get remove sample-editor",
        also_removed: ["sample-editor-plugins", "sample-suite"],
        requires_admin: true,
        running_processes: [],
      },
    },
  },
  linux_phased: { ...base, platform: "linux", snapshot: { ...base.snapshot, apps: LINUX_APPS }, summary: { ...base.summary, ...counted(LINUX_APPS), winget_upgrades: 0 }, qaPlan: PHASED_PLAN },
  admin: {
    ...base,
    qaPlan: plan(needsAdmin),
    qaRun: run([
      result("driver", "Sample Virtual Display Driver", "failed", message("admin_undeclared"), { block_code: "admin_required", ...next("next_continue_as_admin") }),
      ...results.slice(5),
    ]),
  },
  mixed: { ...base, qaPlan: plan(mixedBlocks) },
  asset: { ...base, qaPlan: plan([pickFile, item("notes", "Sample Notes")]) },
  warnings: {
    ...base,
    qaPlan: { ...plan(mixedWarnings), download: { known_bytes: 1000000, unknown_items: 23, shortages: [{ app_id: "disk", app_name: "Sample disk", drive: "D:", needed_bytes: 90240000, free_bytes: 20000000 }] } },
  },
  // Windows의 확인 창에서 취소한 것과, 설치 창에서 취소했지만 종료 코드 0으로 끝난 것
  cancelled: {
    ...base,
    qaRun: {
      ...run([
        result("editor", "Sample Editor", "user_cancelled", message("result_prompt_cancelled"), { method: "github_installer" }),
        result("paint", "Sample Paint", "needs_verification", message("result_version_not_confirmed"), { method: "github_installer", verified_version: "1.4.0", install_state: "kept", ...next("next_check_version_manually") }),
      ]),
      user_cancelled: 1,
    },
  },
  reboot: {
    ...base,
    qaRun: { ...run([result("notes", "Sample Notes", "reboot_required", message("result_reboot_to_finish"), { verified_version: "1.5.0" }), result("player", "Sample Player", "succeeded", message("result_version_confirmed"), { verified_version: "1.5.0" })]), reboot_required: 1 },
  },
  closable: { ...base, qaPlan: plan(closing.slice(0, 2)), qaRun: run(["editor", "paint"].map((id) => result(id, `Sample ${id === "editor" ? "Editor" : "Paint"}`, "succeeded", message("result_version_confirmed"), { verified_version: "1.5.0" }))) },
  elevated: {
    ...base,
    qaRun: run([
      result("assistant", "Sample Assistant", "succeeded", message("result_version_confirmed"), {
        verified_version: "1.5.0",
        services: [
          {
            name: "SampleVMService",
            display_name: "Sample VM Service",
            restore: "not_started",
            warning: "x",
            warning_i18n: message("service_not_restored", { name: "Sample VM Service", service: "SampleVMService", code: 1053 }),
          },
        ],
      }),
      result("downloader", "Sample Downloader", "succeeded", message("result_version_confirmed"), {
        verified_version: "1.5.0",
        leftover_files: Array.from({ length: 12 }, (_, i) => `plugins/old-codec-${i + 1}.dll`),
      }),
    ]),
    qaPlan: { ...plan([adminItem(), item("assistant", "Sample Assistant", { services: [{ name: "SampleVMService", display_name: "Sample VM Service", process: "sample-svc.exe" }] }),
      item("downloader", "Sample Downloader", { modified_portable: { file: "sample-dl.exe", version: "2026.12.20" } }),
      item("printer", "Sample Printer Finder", { locale_change: { installed: "ko-KR", new: "en-US" } })]), for_admin: true, running_as_admin: true } },
  // 후보가 둘인 프로그램과 하나인 프로그램
  review: {
    ...base,
    snapshot: {
      ...base.snapshot,
      apps: [
        app("viewer", "Sample Viewer", "1.0", null, { status: "untracked", management: "unmanaged", winget: null, candidates: [candidate("sample-org/viewer", 1200), candidate("sample-fork/viewer", 80)] }),
        app("board", "Sample Board", "2.0", null, { status: "untracked", management: "unmanaged", winget: null, candidates: [candidate("sample-org/board", 300)] }),
      ],
    },
  },
  folders: { ...base, config: { ...base.config, portable_dirs: Array.from({ length: 6 }, (_, i) => `D:\\Portable\\Sample Tools ${i + 1}`) } },
  backups: {
    ...base,
    qaBackups: backupList(BACKUPS, { over_limit: true }),
    qaBackupSizes: { subtitles: 2309 * MB, notes: 64.2 * MB },
    qaPlan: plan([portable("subtitles", "Sample Subtitle Editor"), portable("notes", "Sample Notes"), item("player", "Sample Player")]),
  },
  unkept: {
    ...base,
    config: { ...base.config, keep_backups: false },
    qaBackups: backupList(BACKUPS.slice(0, 1), { keep_backups: false }),
    qaBackupSizes: { subtitles: 2309 * MB },
    qaPlan: plan([portable("subtitles", "Sample Subtitle Editor", { can_rollback: false }), item("player", "Sample Player")]),
  },
  // 기록은 남았는데 백업은 모두 지움
  nobackups: { ...base, qaHistory: { ...history, entries: history.entries.map((e) => ({ ...e, can_rollback: false })), backups_by_app: {} } },
  // 설치 파일이 이전 버전을 등록한 릴리스
  ownversion: {
    ...base,
    snapshot: {
      ...base.snapshot,
      apps: [app("flute", "Sample Flute", "1.2", "1.3", { status: "up_to_date", installed_version_display: "1.3", own_version: "1.2", status_reason_i18n: message("github_up_to_date") })],
    },
    qaPlan: plan([item("flute", "Sample Flute")]),
    qaRun: run([result("flute", "Sample Flute", "succeeded", message("result_installed_own_version", { own_version: "1.2" }), { method: "github_installer", from_version: "1.2", to_version: "1.3", verified_version: "1.3" })]),
  },
  // 접힌 묶음과 출처 탭
  groups: {
    ...base,
    config: { ...base.config, show_download_archives: true },
    snapshot: { ...base.snapshot, apps: GROUPED_APPS, download_archives: [ARCHIVE] },
    summary: { ...base.summary, ...counted(GROUPED_APPS) },
  },
  // 대기 기간을 두지 않은 설정
  nowait: {
    ...base,
    snapshot: { ...base.snapshot, min_release_age_days: 0, apps: GROUPED_APPS },
    summary: { ...base.summary, ...counted(GROUPED_APPS) },
  },
  // 관리자 권한 계획을 바로 확인받는 항목 하나. `qaNormalPlan`은 점검이 앱의 답으로 쓴다.
  single: {
    ...base,
    qaNormalPlan: plan([remote({ block_code: "admin_required", blocked_reason: "x", blocked_reason_i18n: message("admin_required_by_package") })]),
    qaPlan: {
      ...plan([remote({ services: [{ name: "SampleRemoteService", display_name: "Sample Remote Service", process: "sample-remote-svc.exe" }] })]),
      plan_id: "plan-admin",
      for_admin: true,
      running_as_admin: true,
      download: { known_bytes: 45120000, unknown_items: 0, shortages: [] },
    },
  },
  removable: { ...base, qaUninstall: { player: { ...uninstall.player, running_processes: [] } } },
  fifty: { ...base, qaPlan: plan(fifty), qaProgress: progress({ waiting_for: "admin_approval" }) },
  checks: {
    ...base,
    qaPlan: {
      ...plan(allChecks),
      download: {
        known_bytes: 45120000,
        unknown_items: 49,
        shortages: [{ app_id: "app-6", app_name: "Sample App 06", drive: "D:", needed_bytes: 90240000, free_bytes: 20000000 }],
      },
    },
    qaProgress: progress({ stage: "download", run_downloaded_bytes: 62000000, run_total_bytes: 345120000, cancellable: true, downloaded_bytes: 12000000, total_bytes: 45120000, message_i18n: message("progress_download", { file: "sample-app-1.5.0-win-x64.zip" }) }),
    qaRun: run(results.slice(5), {
      total: 4,
      not_run: ["Editor", "Paint", "Music"].map((n) => ({ app_id: n.toLowerCase(), app_name: `Sample ${n}`, reason: "network_lost" })),
    }),
  },
  risky: {
    ...base,
    qaPlan: plan(risky),
    qaProgress: progress({ item_index: 50, stage: "wait_finish", waiting_for: "leftover_process", message_i18n: message("progress_wait_leftover") }),
    qaRun: run(results),
  },
  // 설치 파일을 실행했으나 Windows의 확인 창에 답하지 않음
  prompt: {
    ...base,
    qaPlan: plan(risky),
    qaProgress: progress({ stage: "wait_prompt", waiting_for: "windows_prompt", message_i18n: message("progress_wait_prompt") }),
  },
  // 되돌릴 수 있는 무설치 프로그램의 결과
  undoable: {
    ...base,
    qaPlan: plan(risky),
    qaRun: run([
      result("notes", "Sample Notes", "succeeded", message("result_version_confirmed"), { method: "github_portable", verified_version: "1.5.0", backup_id: "bk-1", can_rollback: true }),
      result("editor", "Sample Editor", "succeeded", message("result_version_confirmed"), { verified_version: "1.5.0" }),
    ]),
  },
  // 저장소를 공개한 뒤의 결과 화면
  reportable: { ...base, qaPlan: plan(risky), qaRun: run(results), reports_open: true },
  // 멈춘 뒤 목록을 다시 읽는 단계. 네 개 중 두 개만 실행했다.
  refreshing: {
    ...base,
    qaPlan: plan(risky),
    qaProgress: progress({ item_index: 2, item_total: 4, stage: "refresh", message_i18n: message("progress_refresh") }),
  },
  closing: {
    ...base,
    qaPlan: plan(closing),
    qaClose: {
      music: { step: "closing", phase: "waiting_answer", force: false },
      chat: { step: "open", phase: "no_window", remaining: process("chat") },
      reader: { step: "confirm", phase: "not_responding", remaining: process("reader") },
      board: { step: "refused", block: "game" },
    },
  },
};
