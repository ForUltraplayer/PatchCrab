//! @file risk.rs
//! @brief 화면·CLI 공용 업데이트 영향 구분(작음·보통·큼·모름) 자동 판정 및 사용자 재지정 적용

use crate::message::{Message, MessageCode};
use crate::model::{AppConfig, AppEntry, RiskSource, UpdateRiskInfo, UpdateRiskTier, UpgradeBehavior};
use crate::status;
use crate::version::{self, VersionJump};

/// 화면에 표시할 구분 이름. 분류 정보가 없으면 선택·업데이트 동작은 `OneByOne`과 같고 이름만 다르다.
pub fn tier_label(tier: UpdateRiskTier, unclassified: bool) -> Message {
    match tier {
        UpdateRiskTier::Easy => msg!(RiskEasy),
        UpdateRiskTier::OneByOne if unclassified => msg!(RiskUnknown),
        UpdateRiskTier::OneByOne => msg!(RiskOneByOne),
        UpdateRiskTier::WhenNeeded => msg!(RiskWhenNeeded),
    }
}

/// 인벤토리 목록 전체에 자동 판정 및 사용자 지정 위험 단계를 적용한다.
pub fn apply_risk_to_apps(apps: &mut [AppEntry], config: &AppConfig) {
    for app in apps {
        let user_override = config.risk_overrides.get(&app.canonical_key).copied();
        evaluate_app_risk(app, user_override);
    }
}

/// 단일 프로그램 항목에 위험 단계, 이유, 판정 주체를 계산해 반영한다.
pub fn evaluate_app_risk(app: &mut AppEntry, user_override: Option<UpdateRiskTier>) {
    app.update_risk = compute_app_risk(app, user_override);
}

/// 릴리스 노트를 읽지 않고 이미 수집된 메타데이터와 버전 차이만으로 위험 단계를 반환한다.
pub fn compute_app_risk(app: &AppEntry, user_override: Option<UpdateRiskTier>) -> UpdateRiskInfo {
    let (auto_tier, auto_reason) = match removes_first_reason(app) {
        Some(reason) => (UpdateRiskTier::WhenNeeded, reason),
        None => classify_auto_risk(app),
    };
    let unclassified = auto_reason.code == MessageCode::RiskUnclassified;
    match user_override {
        Some(tier) => {
            let reason = msg!(RiskUserSet, tier = tier_label(auto_tier, unclassified));
            UpdateRiskInfo {
                tier,
                unclassified: false,
                reason: reason.to_string(),
                reason_i18n: Some(reason),
                source: RiskSource::User,
                auto_tier: Some(auto_tier),
                auto_reason: Some(auto_reason.to_string()),
                auto_reason_i18n: Some(auto_reason),
            }
        }
        None => UpdateRiskInfo {
            tier: auto_tier,
            unclassified,
            reason: auto_reason.to_string(),
            reason_i18n: Some(auto_reason),
            source: RiskSource::Auto,
            auto_tier: None,
            auto_reason: None,
            auto_reason_i18n: None,
        },
    }
}

/// 기존 버전을 먼저 지우는 winget 업데이트가 있으면 그 이유. 프로그램의 종류와 상관없이 실패하면 없어질 수 있다.
fn removes_first_reason(app: &AppEntry) -> Option<Message> {
    let winget = app.winget.as_ref().filter(|w| w.available_version.is_some())?;
    match winget.upgrade_behavior? {
        UpgradeBehavior::UninstallPrevious => Some(msg!(RiskRemovesFirst)),
        UpgradeBehavior::MayUninstallPrevious => Some(msg!(RiskMayRemoveFirst)),
        UpgradeBehavior::Install | UpgradeBehavior::Deny | UpgradeBehavior::Unknown => None,
    }
}

/// 자동 위험 판정(규칙 미일치 시 반드시 `OneByOne`과 "분류 정보 없음"을 반환함).
pub fn classify_auto_risk(app: &AppEntry) -> (UpdateRiskTier, Message) {
    // npm · uv 전역 도구는 작업 환경에서 함께 쓰이므로 이름과 관계없이 하나씩 확인한다.
    if app.package.is_some() {
        return (UpdateRiskTier::OneByOne, msg!(RiskDevTool));
    }
    let wg_id = app
        .winget
        .as_ref()
        .map(|w| w.package_id.to_ascii_lowercase())
        .unwrap_or_default();
    let name = app.name.to_lowercase();
    let publisher = app.publisher.as_deref().unwrap_or("").to_lowercase();
    let arp = app
        .registry_arp_id
        .as_deref()
        .unwrap_or("")
        .to_ascii_lowercase();
    let gh_repo = app
        .github
        .as_ref()
        .map(|g| g.full_name.to_ascii_lowercase())
        .unwrap_or_default();
    let gh_orig = app
        .github
        .as_ref()
        .and_then(|g| g.original_full_name.as_deref())
        .unwrap_or("")
        .to_ascii_lowercase();

    let (base_tier, base_reason) =
        classify_by_metadata(app, &wg_id, &name, &publisher, &arp, &gh_repo, &gh_orig);

    if base_tier == UpdateRiskTier::Easy
        && let (Some(inst), Some(latest)) = (
            app.current_version(),
            app.latest_version_raw.as_deref(),
        )
        && let Some(jump) = version::detect_major_version_jump(inst, latest)
    {
        return match jump {
            VersionJump::Major(a, b) => (
                UpdateRiskTier::OneByOne,
                msg!(RiskMajorVersion, from = a, to = b),
            ),
            VersionJump::ZeroMinor(a, b) => (
                UpdateRiskTier::OneByOne,
                msg!(RiskZeroMinorVersion, from = a, to = b),
            ),
        };
    }

    (base_tier, base_reason)
}

/// 다른 프로그램과 작업이 불러 쓰는 실행 환경인지 확인한다. 실행 중인 프로세스가 이 프로그램의 작업이라고 볼 수 없다.
pub(crate) fn is_shared_runtime(app: &AppEntry) -> bool {
    const NAMES: &[&str] = &[
        "jdk", "jre", "java", ".net sdk", "miniforge", "mambaforge", "ruby", "strawberry perl", "php", "git", "msys2",
    ];
    app.package.is_none()
        && (classify_auto_risk(app).1.code == MessageCode::RiskLanguageRuntime
            || matches_any_phrase(&app.name.to_lowercase(), NAMES))
}

/// 게임이나 게임 런처인지 확인한다. 안티치트는 게임 폴더 밖에 설치될 수 있어 폴더만으로는 알 수 없다.
pub(crate) fn is_game_or_launcher(app: &AppEntry) -> bool {
    status::is_game_entry(app)
        || is_structural_game_entry(app)
        || classify_auto_risk(app).1.code == MessageCode::RiskGameLauncher
}

fn has_phrase(text: &str, phrase: &str) -> bool {
    if phrase.is_empty() {
        return false;
    }
    text.match_indices(phrase).any(|(idx, _)| {
        let before_ok = text[..idx]
            .chars()
            .next_back()
            .is_none_or(|c| !c.is_alphanumeric());
        let after_ok = text[idx + phrase.len()..]
            .chars()
            .next()
            .is_none_or(|c| !c.is_alphanumeric());
        before_ok && after_ok
    })
}

fn matches_any_phrase(text: &str, phrases: &[&str]) -> bool {
    phrases.iter().any(|p| has_phrase(text, p))
}

fn matches_id_prefix(wg_id: &str, prefixes: &[&str]) -> bool {
    !wg_id.is_empty() && prefixes.iter().any(|p| wg_id == *p || wg_id.starts_with(&format!("{p}.")))
}

fn exact_name_matches(norm_name: &str, allowlist: &[&str]) -> bool {
    !norm_name.is_empty() && allowlist.iter().any(|entry| norm_name == *entry)
}

fn is_version_tail(token: &str) -> bool {
    let body = if let Some(rest) = token.strip_prefix('v') {
        rest
    } else {
        token
    };
    let mut chars = body.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !first.is_ascii_digit() {
        return false;
    }
    let has_dot = body.contains('.');
    let is_v_prefixed = token.starts_with('v');
    (has_dot || is_v_prefixed)
        && body
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '+'))
}

fn is_meta_paren_group(inner: &str) -> bool {
    const META_TOKENS: &[&str] = &[
        "64-bit", "32-bit", "64bit", "32bit", "64비트", "32비트", "x64", "x86", "amd64", "arm64",
        "win64", "win32", "user", "machine", "system",
    ];
    let mut any = false;
    for tok in inner.split_whitespace() {
        any = true;
        if !META_TOKENS.contains(&tok) {
            return false;
        }
    }
    any
}

fn strip_one_trailing_tag(s: &str) -> Option<&str> {
    if let Some(without_close) = s.strip_suffix(')')
        && let Some(open_idx) = without_close.rfind('(')
        && let Some(prev) = without_close[..open_idx].chars().next_back()
        && (prev.is_whitespace() || prev == '-')
        && is_meta_paren_group(without_close[open_idx + 1..].trim())
    {
        return Some(without_close[..open_idx].trim_end_matches([' ', '-']).trim_end());
    }

    const TRAILING_TAGS: &[&str] = &[
        "-win-x64", " win-x64", "-win-x86", " win-x86", "-64-bit", " 64-bit", "-32-bit", " 32-bit",
        "-64비트", " 64비트", "-32비트", " 32비트", "-win64", " win64", "-win32", " win32",
        "-amd64", " amd64", "-arm64", " arm64", "-x64", " x64", "-x86", " x86", " desktop",
    ];
    for tag in TRAILING_TAGS {
        if let Some(prefix) = s.strip_suffix(tag) {
            let trimmed = prefix.trim_end();
            if !trimmed.is_empty() {
                return Some(trimmed);
            }
        }
    }

    for marker in [" version ", " ver ", " 버전 "] {
        if let Some(idx) = s.rfind(marker) {
            let tail = s[idx + marker.len()..].trim();
            if !tail.is_empty()
                && !tail.contains(' ')
                && (tail.starts_with(|c: char| c.is_ascii_digit())
                    || tail
                        .strip_prefix('v')
                        .is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit())))
            {
                let trimmed = s[..idx].trim_end();
                if !trimmed.is_empty() {
                    return Some(trimmed);
                }
            }
        }
    }

    if let Some(idx) = s.rfind([' ', '-']) {
        let tail = &s[idx + 1..];
        let trimmed = s[..idx].trim_end();
        if !trimmed.is_empty() && is_version_tail(tail) {
            return Some(trimmed);
        }
    }

    None
}

/// `easy` 전체 이름 비교용 정규화: 버전·비트/아키텍처·`Desktop`·`version` 꼬리표만 제거하고 변형 접미사는 보존한다.
fn normalize_easy_title(raw: &str) -> String {
    let mut current = raw
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    while let Some(next) = strip_one_trailing_tag(&current) {
        let next_owned = next.trim().to_string();
        if next_owned.is_empty() || next_owned == current {
            break;
        }
        current = next_owned;
    }
    current
}

fn is_structural_game_entry(app: &AppEntry) -> bool {
    const STRUCTURAL_ARP_MARKERS: &[&str] = &[
        "steam app ",
        "riot game ",
        "uplay install ",
        "ubisoft connect install ",
        "krinstall ",
    ];
    const STRUCTURAL_PATH_MARKERS: &[&str] = &[
        r"\steamapps\common\",
        r"\steamlibrary\",
        r"\epic games\",
        r"\riot games\",
        r"\gog galaxy\games\",
        r"\ubisoft game launcher\games\",
        r"\ea games\",
        r"\origin games\",
        r"\xboxgames\",
        r"\games\",
        r"\nexon\ngm\",
    ];
    const STRUCTURAL_PUBLISHER_MARKERS: &[&str] = &[
        "blizzard entertainment",
        "riot games",
        "nexon",
        "neople",
        "square enix",
        "capcom",
        "bandai namco",
        "electronic arts",
        "ubisoft",
        "epic games",
        "valve",
        "cd projekt red",
        "hypergryph",
        "kuro technology",
        "happyelements",
        "mihoyo",
        "cognosphere",
        "shift up",
        "treyarch",
        "activision",
    ];
    if let Some(arp) = app.registry_arp_id.as_deref() {
        let lower = arp.to_ascii_lowercase();
        if STRUCTURAL_ARP_MARKERS.iter().any(|m| lower.contains(m)) {
            return true;
        }
    }
    if let Some(loc) = app.install_location.as_deref() {
        let norm = loc.replace('/', "\\").to_ascii_lowercase();
        let with_slash = if norm.ends_with('\\') {
            norm
        } else {
            format!("{norm}\\")
        };
        if STRUCTURAL_PATH_MARKERS.iter().any(|m| with_slash.contains(m)) {
            return true;
        }
    }
    if let Some(pub_name) = app.publisher.as_deref() {
        let lower = pub_name.to_ascii_lowercase();
        if STRUCTURAL_PUBLISHER_MARKERS.iter().any(|m| lower.contains(m)) {
            return true;
        }
    }
    false
}

fn classify_by_metadata(
    app: &AppEntry,
    wg_id: &str,
    name: &str,
    publisher: &str,
    arp: &str,
    gh_repo: &str,
    gh_orig: &str,
) -> (UpdateRiskTier, Message) {
    let norm_name = normalize_easy_title(name);

    // 1. 명시적 영향 큼(when_needed) — 포괄적 시스템 구성 요소 판정은 4단계에서 수행
    let is_nvidia = has_phrase(publisher, "nvidia")
        || wg_id.starts_with("nvidia.")
        || has_phrase(name, "nvidia");
    let is_amd = has_phrase(publisher, "amd")
        || has_phrase(publisher, "advanced micro devices")
        || wg_id.starts_with("amd.");
    let is_intel = has_phrase(publisher, "intel") || wg_id.starts_with("intel.");

    if (is_nvidia && matches_any_phrase(name, &["driver", "드라이버", "physx"]))
        || (is_nvidia && (arp.contains("display.driver") || arp.contains("display.physx")))
        || matches_id_prefix(wg_id, &["nvidia.physx"])
        || (is_amd && matches_any_phrase(name, &["driver", "드라이버", "adrenalin"]))
        || (is_intel && has_phrase(name, "graphics driver"))
    {
        let label = if has_phrase(name, "physx") || wg_id == "nvidia.physx" {
            msg!(RiskGraphicsSoftware)
        } else {
            msg!(RiskGraphicsDriver)
        };
        return (UpdateRiskTier::WhenNeeded, label);
    }

    if matches_id_prefix(wg_id, &["wagnardsoft.displaydriveruninstaller"])
        || has_phrase(name, "display driver uninstaller")
    {
        return (UpdateRiskTier::WhenNeeded, msg!(RiskDriverTool));
    }

    if status::is_driver_entry(app)
        || matches_id_prefix(
            wg_id,
            &[
                "parsec.parsecvud",
                "parsec.parsecvdd",
                "namazso.pawnio",
                "nmap.npcap",
                "wintun",
                "nefarius.vigembus",
                "nefarius.hidhide",
            ],
        )
        || matches_any_phrase(
            name,
            &[
                "virtual display",
                "virtual usb",
                "pawnio",
                "winring0",
                "npcap",
                "wintun",
                "usbdk",
                "vigem",
                "hidhide",
            ],
        )
        || ["parsecvud", "parsecvdd", "pawnio"]
            .iter()
            .any(|m| arp.contains(m))
    {
        return (UpdateRiskTier::WhenNeeded, msg!(RiskDeviceDriver));
    }

    if matches_id_prefix(
        wg_id,
        &[
            "realix.hwinfo",
            "whirlwindfx.signalrgb",
            "corsair.icue",
            "logitech.ghub",
            "logitech.optionsplus",
            "creativetechnology.creativeapp",
            "flydigi.flydigipcspace",
            "guru3d.rtss",
            "guru3d.afterburner",
            "openrgb.openrgb",
            "rem0o.fancontrol",
        ],
    ) || matches_any_phrase(
        name,
        &[
            "hwinfo",
            "signalrgb",
            "icue",
            "lghub",
            "razer synapse",
            "armoury crate",
            "creative app",
            "sound blaster",
            "flydigi",
            "flydigipcspace",
            "logi options",
            "afterburner",
            "rivatuner",
            "openrgb",
            "fancontrol",
            "firmware",
            "bios",
            "uefi",
        ],
    ) {
        return (UpdateRiskTier::WhenNeeded, msg!(RiskHardwareControl));
    }

    let is_docker = wg_id.starts_with("docker.")
        || exact_name_matches(
            &norm_name,
            &["docker", "docker desktop", "docker engine", "docker cli"],
        )
        || has_phrase(publisher, "docker");

    if is_docker
        || matches_id_prefix(
            wg_id,
            &[
                "microsoft.wsl",
                "oracle.virtualbox",
                "vmware.workstationpro",
                "vmware.workstationplayer",
                "softwarefreedomconservancy.qemu",
                "sandboxie.plus",
                "google.playgames",
                "bluestack.bluestacks",
            ],
        )
        || matches_any_phrase(
            name,
            &[
                "windows subsystem for linux",
                "linux용 windows 하위 시스템",
                "virtualbox",
                "vmware",
                "qemu",
                "hyper-v",
                "sandboxie",
                "google play games",
                "bluestacks",
                "ldplayer",
            ],
        )
    {
        return (UpdateRiskTier::WhenNeeded, msg!(RiskVirtualization));
    }

    if matches_id_prefix(
        wg_id,
        &[
            "tailscale.tailscale",
            "wireguard.wireguard",
            "openvpn.openvpn",
            "zerotier.zerotierone",
            "cloudflare.warp",
            "nordsecurity.nordvpn",
            "proton.protonvpn",
            "mullvad.mullvadvpn",
        ],
    ) || matches_any_phrase(
        name,
        &[
            "tailscale",
            "wireguard",
            "openvpn",
            "zerotier",
            "cloudflare warp",
            "nordvpn",
            "proton vpn",
            "protonvpn",
            "mullvad",
        ],
    ) {
        return (UpdateRiskTier::WhenNeeded, msg!(RiskVpn));
    }

    let is_clash = matches_id_prefix(
        wg_id,
        &[
            "clashvergerev.clash-verge-rev",
            "fndroid.clashforwindows",
            "zzzgydi.clash-verge",
            "libnyanpasu.clash-nyanpasu",
            "metacubex.mihomo",
        ],
    ) || exact_name_matches(
        &norm_name,
        &[
            "clash",
            "clash verge",
            "clash verge rev",
            "clash for windows",
            "clash nyanpasu",
            "clash meta",
            "mihomo",
        ],
    ) || has_phrase(publisher, "clash verge")
        || has_phrase(publisher, "fndroid")
        || has_phrase(publisher, "metacubex");

    if is_clash
        || matches_id_prefix(
            wg_id,
            &[
                "adguard.adguard",
                "glasswire.glasswire",
                "henry++.simplewall",
                "wiresharkfoundation.wireshark",
                "progress.telerik.fiddler",
            ],
        )
        || matches_any_phrase(
            name,
            &[
                "adguard",
                "glasswire",
                "simplewall",
                "wireshark",
                "fiddler",
                "v2ray",
                "sing-box",
                "goodbyedpi",
                "dpigate",
                "zapret",
                "vanguard",
                "defender",
                "kaspersky",
                "malwarebytes",
                "bitdefender",
                "eset",
                "avast",
                "avg",
                "norton",
            ],
        )
        || name.contains("anticheat")
        || name.contains("anti-cheat")
    {
        return (UpdateRiskTier::WhenNeeded, msg!(RiskSecurityFilter));
    }

    let is_moonlight_or_sunshine = exact_name_matches(
        &norm_name,
        &["moonlight", "moonlight game streaming", "sunshine"],
    ) || has_phrase(publisher, "lizardbyte");

    let is_tailremote = gh_repo == "lewisorton/tailremote"
        || gh_orig == "lewisorton/tailremote"
        || matches_id_prefix(wg_id, &["lewisorton.tailremote"])
        || has_phrase(name, "tailremote");

    if is_moonlight_or_sunshine
        || is_tailremote
        || matches_id_prefix(
            wg_id,
            &[
                "parsec.parsec",
                "anydesksoftwaregmbh.anydesk",
                "teamviewer.teamviewer",
                "rustdesk.rustdesk",
                "moonlightgame.moonlight",
                "lizardbyte.sunshine",
                "realvnc.vncviewer",
                "glavsoft.tightvnc",
                "google.chromeremotedesktop",
                "microsoft.openssh",
            ],
        )
        || matches_any_phrase(
            name,
            &[
                "anydesk",
                "teamviewer",
                "rustdesk",
                "realvnc",
                "tightvnc",
                "chrome remote desktop",
                "chrome 원격 데스크톱",
                "openssh",
                "parsec",
            ],
        )
    {
        return (UpdateRiskTier::WhenNeeded, msg!(RiskRemoteAccess));
    }

    if matches_id_prefix(wg_id, &["apple.bonjour"]) || has_phrase(name, "bonjour") {
        return (UpdateRiskTier::WhenNeeded, msg!(RiskNetworkService));
    }

    if matches_id_prefix(
        wg_id,
        &[
            "microsoft.windowsinstallationassistant",
            "microsoft.gameinput",
            "microsoft.directx",
            "microsoft.appinstaller",
        ],
    ) || matches_any_phrase(
        name,
        &[
            "windows 11 설치 도우미",
            "windows installation assistant",
            "microsoft gameinput",
            "앱 설치 관리자",
        ],
    ) || (has_phrase(name, "directx") && !has_phrase(name, "sdk"))
    {
        return (UpdateRiskTier::WhenNeeded, msg!(RiskSystemComponent));
    }

    // 2. 명시적 영향 보통(one_by_one) — 시스템 구성 요소 포괄 판정보다 먼저 실행
    if matches_id_prefix(
        wg_id,
        &[
            "microsoft.vcredist",
            "microsoft.vclibs",
            "microsoft.windowsappruntime",
            "microsoft.ui.xaml",
            "microsoft.dotnet.desktopruntime",
            "microsoft.dotnet.runtime",
            "microsoft.dotnet.native.runtime",
            "microsoft.dotnet.sdk",
        ],
    ) || matches_any_phrase(
        name,
        &[
            "vcredist",
            "vclibs",
            "windowsappruntime",
            "microsoft.ui.xaml",
            "visual c++",
            ".net native runtime",
            "windows desktop runtime",
            ".net desktop runtime",
        ],
    ) {
        return (UpdateRiskTier::OneByOne, msg!(RiskSystemRuntime));
    }

    let is_cursor = matches_id_prefix(wg_id, &["anysphere.cursor"])
        || exact_name_matches(&norm_name, &["cursor", "cursor ide", "cursor editor"])
        || has_phrase(publisher, "anysphere");

    if is_cursor
        || matches_id_prefix(
            wg_id,
            &[
                "git.git",
                "github.cli",
                "kitware.cmake",
                "microsoft.visualstudio",
                "microsoft.visualstudioinstaller",
                "microsoft.visualstudiocode",
                "microsoft.windowssdk",
                "microsoft.powershell",
                "microsoft.windowsterminal",
                "microsoft.windbg",
                "nvidia.nsight",
                "codeium.windsurf",
                "jetbrains",
                "google.androidstudio",
                "llvm.llvm",
                "msys2.msys2",
                "neovim.neovim",
                "vim.vim",
                "gnu.emacs",
                "sublimehq.sublimetext",
                "postman.postman",
                "dbeaver.dbeaver",
                "ast-grep.ast-grep",
                "zizmor.zizmor",
                "anomaly.opencode",
                "t3tools.t3code",
            ],
        )
        || matches_any_phrase(
            name,
            &[
                "github cli",
                "cmake",
                "visual studio",
                "visual studio installer",
                "build tools",
                "windows software development kit",
                "windows sdk",
                "powershell",
                "windows terminal",
                "windows 터미널",
                "windbg",
                "nsight",
                "windsurf",
                "jetbrains",
                "android studio",
                "llvm",
                "mingw",
                "msys2",
                "neovim",
                "emacs",
                "sublime text",
                "postman",
                "dbeaver",
                "ast-grep",
                "zizmor",
                "opencode",
                "git",
                "vim",
            ],
        )
    {
        return (UpdateRiskTier::OneByOne, msg!(RiskDevTool));
    }

    if status::is_runtime_entry(app)
        || matches_id_prefix(
            wg_id,
            &[
                "nvidia.cuda",
                "openjs.nodejs",
                "python.python",
                "anaconda.anaconda3",
                "anaconda.miniconda3",
                "golang.go",
                "rustlang.rustup",
                "denoland.deno",
                "oven-sh.bun",
                "eclipseadoptium.temurin",
                "azul.zulu",
            ],
        )
        || matches_any_phrase(
            name,
            &[
                "node.js",
                "python",
                "anaconda",
                "anaconda3",
                "miniconda",
                "miniconda3",
                "go programming language",
                "rustup",
                "openjdk",
                "temurin",
                "zulu",
                "deno",
                "bun",
            ],
        )
    {
        return (UpdateRiskTier::OneByOne, msg!(RiskLanguageRuntime));
    }

    if matches_id_prefix(wg_id, &["gyan.ffmpeg", "yt-dlp.ffmpeg"]) || has_phrase(name, "ffmpeg") {
        return (UpdateRiskTier::OneByOne, msg!(RiskMediaCli));
    }

    if matches_id_prefix(wg_id, &["univrsal.input-overlay"]) || has_phrase(name, "input-overlay") {
        return (UpdateRiskTier::OneByOne, msg!(RiskBroadcastPlugin));
    }

    if matches_id_prefix(
        wg_id,
        &[
            "obsproject.obsstudio",
            "streamlabs.streamlabs",
            "audacity.audacity",
            "blenderfoundation.blender",
            "blackmagicdesign.davinciresolve",
            "gimp.gimp",
            "kde.krita",
            "inkscape.inkscape",
            "kde.kdenlive",
            "meltytech.shotcut",
            "image-line.flstudio",
            "cockos.reaper",
            "izotope.productportal",
            "vb-audio.voicemeeter",
            "nvidia.frameview",
            "cxworld.capframex",
            "intel.presentmon",
        ],
    ) || matches_any_phrase(
        name,
        &[
            "obs studio",
            "streamlabs",
            "audacity",
            "blender",
            "davinci resolve",
            "gimp",
            "krita",
            "inkscape",
            "kdenlive",
            "shotcut",
            "fl studio",
            "voicemeeter",
            "frameview",
            "capframex",
            "presentmon",
            "reaper",
        ],
    ) || has_phrase(publisher, "izotope")
    {
        return (UpdateRiskTier::OneByOne, msg!(RiskBroadcastTool));
    }

    if matches_id_prefix(
        wg_id,
        &[
            "proton.protonpass",
            "agilebits.1password",
            "bitwarden.bitwarden",
            "dominikreichl.keepass",
            "keepassxcteam.keepassxc",
        ],
    ) || matches_any_phrase(
        name,
        &["proton pass", "1password", "bitwarden", "keepass", "keepassxc"],
    ) {
        return (UpdateRiskTier::OneByOne, msg!(RiskPasswordManager));
    }

    if matches_id_prefix(
        wg_id,
        &[
            "google.googledrive",
            "microsoft.onedrive",
            "dropbox.dropbox",
            "syncthing.syncthing",
            "nextcloud.nextclouddesktop",
        ],
    ) || matches_any_phrase(
        name,
        &["google drive", "onedrive", "dropbox", "syncthing", "nextcloud"],
    ) {
        return (UpdateRiskTier::OneByOne, msg!(RiskCloudSync));
    }

    if matches_id_prefix(
        wg_id,
        &[
            "obsidian.obsidian",
            "notion.notion",
            "logseq.logseq",
            "joplin.joplin",
            "anki.anki",
            "calibre.calibre",
            "mozilla.thunderbird",
            "microsoft.office",
            "microsoft.microsoft365",
        ],
    ) || matches_any_phrase(
        name,
        &[
            "obsidian",
            "notion",
            "logseq",
            "joplin",
            "calibre",
            "thunderbird",
            "microsoft office",
            "microsoft 365",
            "anki",
        ],
    ) {
        return (UpdateRiskTier::OneByOne, msg!(RiskDataManager));
    }

    // 3. 영향 작음(easy) — winget 패키지 ID 일치 또는 꼬리표를 제거한 전체 이름 일치만 허용
    if matches_id_prefix(
        wg_id,
        &[
            "google.chrome",
            "mozilla.firefox",
            "brave.brave",
            "vivalditechnologies.vivaldi",
            "opera.opera",
            "microsoft.edge",
            "zen-team.zen-browser",
            "waterfox.waterfox",
            "librewolf.librewolf",
        ],
    ) || exact_name_matches(
        &norm_name,
        &[
            "google chrome",
            "mozilla firefox",
            "firefox",
            "brave browser",
            "vivaldi",
            "opera",
            "microsoft edge",
            "zen browser",
            "waterfox",
            "librewolf",
        ],
    ) || (norm_name == "brave" && has_phrase(publisher, "brave"))
    {
        return (UpdateRiskTier::Easy, msg!(RiskBrowser));
    }

    if matches_id_prefix(
        wg_id,
        &[
            "telegram.telegramdesktop",
            "discord.discord",
            "slacktechnologies.slack",
            "kakao.kakaotalk",
            "line.line",
            "whatsapp.whatsapp",
            "openwhispersystems.signal",
            "zoom.zoom",
            "openai.chatgpt",
            "anthropic.claude",
        ],
    ) || exact_name_matches(
        &norm_name,
        &[
            "telegram",
            "discord",
            "slack",
            "kakaotalk",
            "카카오톡",
            "line",
            "whatsapp",
            "signal",
            "zoom",
            "zoom workplace",
            "chatgpt",
            "claude",
        ],
    ) {
        return (UpdateRiskTier::Easy, msg!(RiskMessenger));
    }

    if matches_id_prefix(
        wg_id,
        &[
            "videolan.vlc",
            "xpdm1zw6815mqm",
            "daum.potplayer",
            "mpv.mpv",
            "clsid2.mpc-hc",
            "mpc-be.mpc-be",
            "peterpawlowski.foobar2000",
            "spotify.spotify",
            "musicbee.musicbee",
            "bandisoft.honeyview",
            "irfanskiljan.irfanview",
            "xnsoft.xnviewmp",
            "nomacs.nomacs",
            "duongdieuphap.imageglass",
            "notepad++.notepad++",
            "sumatrapdf.sumatrapdf",
            "kde.okular",
        ],
    ) || exact_name_matches(
        &norm_name,
        &[
            "vlc media player",
            "vlc",
            "potplayer",
            "팟플레이어",
            "daum potplayer",
            "mpv",
            "mpc-hc",
            "mpc-be",
            "foobar2000",
            "spotify",
            "musicbee",
            "honeyview",
            "꿀뷰",
            "irfanview",
            "xnview",
            "xnview mp",
            "xnviewmp",
            "nomacs",
            "imageglass",
            "notepad++",
            "sumatrapdf",
            "okular",
        ],
    ) {
        return (UpdateRiskTier::Easy, msg!(RiskMedia));
    }

    if matches_id_prefix(
        wg_id,
        &[
            "7zip.7zip",
            "bandisoft.bandizip",
            "rarlab.winrar",
            "giorgiotani.peazip",
            "m2team.nanazip",
            "antibodysoftware.wiztree",
            "voidtools.everything",
            "crystaldewworld.crystaldiskinfo",
            "crystaldewworld.crystaldiskmark",
            "sharex.sharex",
            "greenshot.greenshot",
            "flameshot.flameshot",
            "ditto.ditto",
            "fastfetch-cli.fastfetch",
            "yt-dlp.yt-dlp",
            "hpjansson.chafa",
            "google.quickshare",
            "softwareok.desktopok",
            "qbittorrent.qbittorrent",
            "transmission.transmission",
            "handbrake.handbrake",
            "moritzbunkus.mkvtoolnix",
            "mediaarea.mediainfo",
            "akeo.rufus",
            "ventoy.ventoy",
            "localsend.localsend",
            "randyrants.sharpkeys",
            "henry++.memreduct",
        ],
    ) || exact_name_matches(
        &norm_name,
        &[
            "7-zip",
            "bandizip",
            "반디집",
            "winrar",
            "peazip",
            "nanazip",
            "wiztree",
            "everything",
            "crystaldiskinfo",
            "crystaldiskmark",
            "sharex",
            "greenshot",
            "flameshot",
            "ditto",
            "fastfetch",
            "yt-dlp",
            "chafa",
            "quick share",
            "desktopok",
            "qbittorrent",
            "transmission",
            "handbrake",
            "mkvtoolnix",
            "mediainfo",
            "rufus",
            "ventoy",
            "localsend",
            "sharpkeys",
            "mem reduct",
        ],
    ) {
        return (UpdateRiskTier::Easy, msg!(RiskUtility));
    }

    if is_structural_game_entry(app)
        || matches_id_prefix(
            wg_id,
            &[
                "valve.steam",
                "ubisoft.connect",
                "blizzard.battlenet",
                "epicgames.epicgameslauncher",
                "electronicarts.eadesktop",
                "xpfc0vb7mlfwlc",
                "gog.galaxy",
                "playnite.playnite",
                "goatcorp.xivlauncher",
                "nexon.nexonplug",
                "shiftup.nikke",
            ],
        )
        || exact_name_matches(
            &norm_name,
            &[
                "steam",
                "ubisoft connect",
                "battle.net",
                "epic games launcher",
                "ea app",
                "ea desktop",
                "gog galaxy",
                "playnite",
                "xivlauncher",
                "넥슨플러그",
                "redlauncher",
                "nexon game manager",
            ],
        )
    {
        return (UpdateRiskTier::Easy, msg!(RiskGameLauncher));
    }

    // 4. 잔여 Windows 구성 요소 (런타임·개발 도구·Office·Edge 분류 뒤)
    if status::is_windows_component_entry(app) {
        return (UpdateRiskTier::WhenNeeded, msg!(RiskSystemComponent));
    }

    // 5. 분류 정보 없음: 안전 보장이 불가능하므로 영향 보통(one_by_one) 기본값 유지
    (UpdateRiskTier::OneByOne, msg!(RiskUnclassified))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{
        AppStatus, CheckMeta, InstallerKind, ManagementChannel, SourceKind, WingetInfo,
    };

    #[test]
    fn updates_that_remove_first_are_high_impact_unless_the_user_decided() {
        let mut app = sample_app("Sample Viewer", None, Some("Acme.Viewer"), Some("1.0"), Some("1.1"));
        let (tier, reason) = classify_auto_risk(&app);
        assert_ne!(tier, UpdateRiskTier::WhenNeeded);
        let mut judge = |behavior, available: Option<&str>, user| {
            let winget = app.winget.as_mut().unwrap();
            (winget.upgrade_behavior, winget.available_version) = (behavior, available.map(Into::into));
            compute_app_risk(&app, user)
        };
        use crate::model::UpgradeBehavior::{Deny, Install, MayUninstallPrevious, UninstallPrevious, Unknown};
        for (behavior, code) in [
            (UninstallPrevious, MessageCode::RiskRemovesFirst),
            (MayUninstallPrevious, MessageCode::RiskMayRemoveFirst),
        ] {
            let risk = judge(Some(behavior), Some("1.1"), None);
            assert_eq!((risk.tier, risk.unclassified), (UpdateRiskTier::WhenNeeded, false));
            assert_eq!(risk.reason_i18n.unwrap().code, code);
        }
        for behavior in [Some(Install), Some(Deny), Some(Unknown), None] {
            assert_eq!(judge(behavior, Some("1.1"), None).reason_i18n.as_ref(), Some(&reason));
        }
        // winget에 새 버전이 없으면 winget으로 업데이트하지 않는다.
        assert_eq!(judge(Some(UninstallPrevious), None, None).tier, tier);
        // 직접 정한 값은 그대로 두고 자동 판정만 함께 알린다.
        let user = judge(Some(UninstallPrevious), Some("1.1"), Some(UpdateRiskTier::Easy));
        assert_eq!((user.tier, user.auto_tier), (UpdateRiskTier::Easy, Some(UpdateRiskTier::WhenNeeded)));
    }

    fn auto_risk_text(app: &AppEntry) -> (UpdateRiskTier, String) {
        let (tier, reason) = classify_auto_risk(app);
        (tier, reason.to_string())
    }

    fn sample_app(
        name: &str,
        publisher: Option<&str>,
        wg_id: Option<&str>,
        installed: Option<&str>,
        latest: Option<&str>,
    ) -> AppEntry {
        AppEntry {
            pin: None,
            id: "sample-12345678".into(),
            canonical_key: format!("winget:{}", wg_id.unwrap_or(name).to_ascii_lowercase()),
            name: name.into(),
            publisher: publisher.map(str::to_string),
            installed_version_raw: installed.map(str::to_string),
            installed_version_display: installed.map(str::to_string),
            latest_version_raw: latest.map(str::to_string),
            latest_version_display: latest.map(str::to_string),
            status: AppStatus::Outdated,
            status_reason: String::new(),
            status_reason_i18n: None,
            management: if wg_id.is_some() {
                ManagementChannel::Winget
            } else {
                ManagementChannel::Unmanaged
            },
            sources: vec![SourceKind::Winget],
            install_location: None,
            executable_path: None,
            display_icon: None,
            registry_arp_id: None,
            installer_kind: InstallerKind::Unknown,
            owner_url_hint: None,
            winget: wg_id.map(|id| WingetInfo {
                package_id: id.into(),
                installed_version: installed.map(str::to_string),
                available_version: latest.map(str::to_string),
                source: Some("winget".into()),
                local_identifier: None,
                installed_scope: None,
                installer_category: None,
                confirmed_match: None,
                ..Default::default()
            }),
            github: None,
            release: None,
            candidates: vec![],
            ignored: false,
            skipped_version: None,
            suggest_checked_at: None,
            earlier_result_at: None,
            suggest_eligible: false,
            disambiguator: None,
            disambiguator_i18n: None,
            protected: false,
            modified_warning: None,
            modified_warning_i18n: None,
            update_risk: UpdateRiskInfo::default(),
            installed_at: None,
            first_seen_at: None,
            signature: None,
            origin: crate::model::OriginSummary::default(),
            origin_site: None,
            origin_candidates: vec![],
            note: None,
            descriptions: vec![],
            origin_hidden: false,
            unknown_origin_exclusion: None,
            manual_registered: false,
            package: None,
            security: Default::default(),
            status_code: None,
            version_evidence: None,
            downloads_file: None,
            received_file: None,
            received_copies: Vec::new(),
            system_package: None,
            itself: false,
            no_update_file: false,
            executable_version: None,
            installed_release: None,
            own_version: None,
            install_scope: Default::default(),
            install_health: None,
            superseded_by: None,
            winget_unlinked: false,
            unlinked_winget_id: None,
            other_winget: None,
            found_location: None,
            setup: None,
            check_meta: CheckMeta::default(),
        }
    }

    #[test]
    fn classifies_tailremote_and_dpigate_as_when_needed_without_partial_matches() {
        let mut tailremote = sample_app("TailRemote", Some("Example"), None, Some("1.0.0"), Some("1.1.0"));
        assert_eq!(auto_risk_text(&tailremote), (UpdateRiskTier::WhenNeeded, "원격 접속 서비스".to_string()));

        tailremote.name = "Custom Remote Utility".into();
        tailremote.github = Some(crate::model::RepoLink {
            repo_id: None,
            repo_replaced: false,
            owner: "LewisOrton".into(),
            repo: "tailremote".into(),
            full_name: "LewisOrton/tailremote".into(),
            html_url: "https://github.com/LewisOrton/tailremote".into(),
            original_full_name: None,
            owner_changed: false,
            repo_renamed: false,
            archived: None,
            evidence: crate::model::LinkEvidence::UserManual,
            package: None,
            packages: Vec::new(),
        });
        assert_eq!(auto_risk_text(&tailremote), (UpdateRiskTier::WhenNeeded, "원격 접속 서비스".to_string()));

        let dpigate = sample_app("DPIGate", Some("Example"), None, Some("1.0.0"), Some("1.1.0"));
        assert_eq!(auto_risk_text(&dpigate), (UpdateRiskTier::WhenNeeded, "보안·네트워크 필터".to_string()));

        for unrelated in ["High DPI Tool", "Gateway Manager", "Tail Viewer", "Remote Helper"] {
            let app = sample_app(unrelated, Some("Example"), None, Some("1.0.0"), Some("1.1.0"));
            assert_eq!(
                auto_risk_text(&app),
                (UpdateRiskTier::OneByOne, "분류 정보 없음".to_string()),
                "unexpected match for {unrelated}"
            );
        }
    }

    #[test]
    fn classifies_three_tiers_and_unknown_fallback_without_safety_guarantee() {
        let driver = sample_app(
            "Sample Graphics Driver",
            Some("NVIDIA Corporation"),
            None,
            Some("560.1"),
            Some("561.0"),
        );
        let (t, r) = classify_auto_risk(&driver);
        assert_eq!(t, UpdateRiskTier::WhenNeeded);
        assert_eq!(r.to_string(), "그래픽 드라이버");

        let vpn = sample_app(
            "Sample VPN",
            Some("Example Net"),
            Some("Tailscale.Tailscale"),
            Some("1.10.0"),
            Some("1.12.0"),
        );
        let (t, r) = classify_auto_risk(&vpn);
        assert_eq!(t, UpdateRiskTier::WhenNeeded);
        assert_eq!(r.to_string(), "네트워크·VPN 서비스");

        let dev = sample_app(
            "Sample Code",
            Some("Microsoft Corporation"),
            Some("Microsoft.VisualStudioCode"),
            Some("1.100.0"),
            Some("1.101.0"),
        );
        let (t, r) = classify_auto_risk(&dev);
        assert_eq!(t, UpdateRiskTier::OneByOne);
        assert_eq!(r.to_string(), "개발 도구");

        let player = sample_app(
            "Sample Player",
            Some("VideoLAN"),
            Some("VideoLAN.VLC"),
            Some("3.0.20"),
            Some("3.0.21"),
        );
        let (t, r) = classify_auto_risk(&player);
        assert_eq!(t, UpdateRiskTier::Easy);
        assert_eq!(r.to_string(), "미디어·뷰어·편집 앱");

        let unknown = sample_app(
            "Mystery Internal App",
            Some("Unknown Studio"),
            None,
            Some("1.0.0"),
            Some("1.1.0"),
        );
        let (t, r) = classify_auto_risk(&unknown);
        assert_eq!(t, UpdateRiskTier::OneByOne);
        assert_eq!(r.to_string(), "분류 정보 없음");

        for app in [driver, vpn, dev, player, unknown] {
            let info = compute_app_risk(&app, None);
            assert!(!info.reason.contains("안전"), "reason={}", info.reason);
        }
    }

    #[test]
    fn promotes_easy_on_major_or_zero_minor_jump_but_not_calver() {
        let major_app = sample_app(
            "Sample Utility",
            Some("Example"),
            Some("ShareX.ShareX"),
            Some("2.1.0"),
            Some("3.0.0"),
        );
        let (t, r) = classify_auto_risk(&major_app);
        assert_eq!(t, UpdateRiskTier::OneByOne);
        assert_eq!(r.to_string(), "주 버전 변경: 2 → 3");

        let zero_minor = sample_app(
            "Sample Utility",
            Some("Example"),
            Some("ShareX.ShareX"),
            Some("0.15.6"),
            Some("0.18.2"),
        );
        let (t, r) = classify_auto_risk(&zero_minor);
        assert_eq!(t, UpdateRiskTier::OneByOne);
        assert_eq!(r.to_string(), "0.x 부 버전 변경: 0.15 → 0.18");

        let zero_patch = sample_app(
            "Sample Utility",
            Some("Example"),
            Some("ShareX.ShareX"),
            Some("0.2.9"),
            Some("0.2.14"),
        );
        assert_eq!(classify_auto_risk(&zero_patch).0, UpdateRiskTier::Easy);

        let calver = sample_app(
            "Sample Downloader",
            Some("Example"),
            Some("yt-dlp.yt-dlp"),
            Some("2026.08.19"),
            Some("2026.12.12"),
        );
        assert_eq!(classify_auto_risk(&calver).0, UpdateRiskTier::Easy);

        let calver_yy = sample_app(
            "Sample Chat",
            Some("Example"),
            Some("OpenAI.ChatGPT"),
            Some("26.1215.5372.0"),
            Some("26.1218.6710.0"),
        );
        assert_eq!(classify_auto_risk(&calver_yy).0, UpdateRiskTier::Easy);
    }

    #[test]
    fn ignores_release_notes_and_applies_user_override_with_auto_preservation() {
        let mut app = sample_app(
            "Sample Utility",
            Some("Example"),
            Some("Ditto.Ditto"),
            Some("3.24.0"),
            Some("3.25.0"),
        );
        app.release = Some(crate::model::ReleaseInfo {
            id: None,
            tag_name: "3.25.0".into(),
            display_version: "3.25.0".into(),
            name: None,
            published_at: None,
            age_days: None,
            prerelease: false,
            html_url: "https://github.com/example/ditto/releases/tag/3.25.0".into(),
            release_notes: Some(crate::model::UntrustedText::github_release_notes(
                "kernel driver firmware bios breaking major change".into(),
            )),
            assets: vec![],
            file_version: None,
        });
        evaluate_app_risk(&mut app, None);
        assert_eq!(app.update_risk.tier, UpdateRiskTier::Easy);
        assert_eq!(app.update_risk.source, RiskSource::Auto);

        evaluate_app_risk(&mut app, Some(UpdateRiskTier::WhenNeeded));
        assert_eq!(app.update_risk.tier, UpdateRiskTier::WhenNeeded);
        assert_eq!(app.update_risk.source, RiskSource::User);
        assert_eq!(app.update_risk.auto_tier, Some(UpdateRiskTier::Easy));
        assert_eq!(
            app.update_risk.auto_reason.as_deref(),
            Some("단독 유틸리티 앱")
        );
        assert!(app.update_risk.reason.contains("직접 지정"));
        assert!(!app.update_risk.reason.contains("안전"));

        evaluate_app_risk(&mut app, None);
        assert_eq!(app.update_risk.tier, UpdateRiskTier::Easy);
        assert_eq!(app.update_risk.source, RiskSource::Auto);
        assert!(app.update_risk.auto_tier.is_none());
    }

    #[test]
    fn rejects_partial_name_and_modified_variants_from_easy() {
        let should_be_unknown = [
            "Discord Bot Studio",
            "Telegram Exporter",
            "Claude Code",
            "Signal Generator",
            "Zoom Lens Tool",
            "Slackware Helper",
            "Line Drawing Tool",
            "Everything Toolbar",
            "Spotify Hacker",
            "SamplePlayer-ex",
            "CustomPotPlayer-0.4.11-win-x64",
            "PotPlayer-ex",
            "My Discord",
            "Discord Plus",
            "Playnite Extension",
            "Battle.net Helper",
            "Steam Cleaner",
        ];
        for name in should_be_unknown {
            let app = sample_app(name, Some("Example"), None, Some("1.0.0"), Some("1.1.0"));
            let (tier, reason) = classify_auto_risk(&app);
            assert_eq!(
                (tier, reason.to_string().as_str()),
                (UpdateRiskTier::OneByOne, "분류 정보 없음"),
                "unexpected classification for {name}: {tier:?} ({reason})"
            );
        }

        let valid_easy = [
            "Notepad++ (64-bit x64)",
            "CrystalDiskInfo 9.9.3",
            "WizTree v4.33",
            "Telegram Desktop",
            "7-Zip 24.09 (x64)",
            "팟플레이어-64비트",
            "Discord",
            "Spotify",
            "Playnite",
            "DesktopOK",
            "foobar2000",
        ];
        for name in valid_easy {
            let app = sample_app(name, Some("Example"), None, Some("1.0.0"), Some("1.0.1"));
            let (tier, reason) = classify_auto_risk(&app);
            assert_eq!(
                tier,
                UpdateRiskTier::Easy,
                "expected easy for {name}, got {tier:?} ({reason})"
            );
        }
    }

    #[test]
    fn rejects_false_positive_reasons_in_when_needed_and_one_by_one() {
        let should_be_unknown = [
            "Preset Manager",
            "Color Reset Tool",
            "Clash of Heroes",
            "Biosphere",
            "Docker Font Viewer",
            "Custom Cursor Pack",
            "Moonlight Sonata",
            "Sunshine Weather",
            "Sublime Music",
        ];
        for name in should_be_unknown {
            let app = sample_app(name, Some("Example"), None, Some("1.0.0"), Some("1.1.0"));
            let (tier, reason) = classify_auto_risk(&app);
            assert_eq!(
                (tier, reason.to_string().as_str()),
                (UpdateRiskTier::OneByOne, "분류 정보 없음"),
                "unexpected classification for {name}: {tier:?} ({reason})"
            );
        }

        let expected = [
            (
                sample_app("ESET Security", Some("ESET"), None, Some("1.0.0"), Some("1.1.0")),
                UpdateRiskTier::WhenNeeded,
                "보안·네트워크 필터",
            ),
            (
                sample_app(
                    "Clash Verge Rev",
                    Some("Clash Verge"),
                    None,
                    Some("2.0.0"),
                    Some("2.1.0"),
                ),
                UpdateRiskTier::WhenNeeded,
                "보안·네트워크 필터",
            ),
            (
                sample_app(
                    "Docker Desktop",
                    Some("Docker Inc."),
                    Some("Docker.DockerDesktop"),
                    Some("4.30.0"),
                    Some("4.31.0"),
                ),
                UpdateRiskTier::WhenNeeded,
                "가상화·하위 시스템",
            ),
            (
                sample_app(
                    "Cursor",
                    Some("Anysphere"),
                    Some("Anysphere.Cursor"),
                    Some("0.45.0"),
                    Some("0.46.0"),
                ),
                UpdateRiskTier::OneByOne,
                "개발 도구",
            ),
            (
                sample_app(
                    "UEFI BIOS Utility",
                    Some("Example"),
                    None,
                    Some("1.0.0"),
                    Some("1.1.0"),
                ),
                UpdateRiskTier::WhenNeeded,
                "하드웨어·장치 제어",
            ),
            (
                sample_app(
                    "Moonlight Game Streaming",
                    Some("Example"),
                    None,
                    Some("6.0.0"),
                    Some("6.1.0"),
                ),
                UpdateRiskTier::WhenNeeded,
                "원격 접속 서비스",
            ),
        ];
        for (app, exp_tier, exp_reason) in expected {
            let (tier, reason) = classify_auto_risk(&app);
            assert_eq!(
                (tier, reason.to_string().as_str()),
                (exp_tier, exp_reason),
                "unexpected classification for {}",
                app.name
            );
        }
    }

    #[test]
    fn classifies_microsoft_runtimes_office_and_sdks_as_one_by_one() {
        let cases = [
            (
                sample_app(
                    "Microsoft Windows Desktop Runtime - 8.0.34 (x64)",
                    Some("Microsoft Corporation"),
                    Some("Microsoft.DotNet.DesktopRuntime.8"),
                    Some("8.0.34"),
                    Some("8.0.35"),
                ),
                UpdateRiskTier::OneByOne,
                "시스템 런타임 패키지",
            ),
            (
                sample_app(
                    "Microsoft Windows Desktop Runtime - 6.0.36 (x86)",
                    Some("Microsoft Corporation"),
                    None,
                    Some("6.0.36"),
                    Some("6.0.37"),
                ),
                UpdateRiskTier::OneByOne,
                "시스템 런타임 패키지",
            ),
            (
                sample_app(
                    "Microsoft Office Home 및 Student 2021 - ko-kr",
                    Some("Microsoft Corporation"),
                    None,
                    Some("16.0.20326.20498"),
                    None,
                ),
                UpdateRiskTier::OneByOne,
                "데이터·설정 관리 앱",
            ),
            (
                sample_app(
                    "Windows Software Development Kit - Windows 10.0.26100.9457",
                    Some("Microsoft Corporation"),
                    None,
                    Some("10.1.26100.9457"),
                    None,
                ),
                UpdateRiskTier::OneByOne,
                "개발 도구",
            ),
            (
                sample_app(
                    "Windows SDK AddOn",
                    Some("Microsoft Corporation"),
                    None,
                    Some("10.1.0.0"),
                    None,
                ),
                UpdateRiskTier::OneByOne,
                "개발 도구",
            ),
            (
                sample_app(
                    "Microsoft Visual Studio Installer",
                    Some("Microsoft Corporation"),
                    None,
                    Some("4.12.34.54489"),
                    None,
                ),
                UpdateRiskTier::OneByOne,
                "개발 도구",
            ),
            (
                sample_app(
                    "Microsoft Update Health Tools",
                    Some("Microsoft Corporation"),
                    None,
                    Some("5.72.0.0"),
                    None,
                ),
                UpdateRiskTier::WhenNeeded,
                "시스템 구성 요소",
            ),
            (
                sample_app(
                    "Microsoft GameInput",
                    Some("Microsoft Corporation"),
                    Some("Microsoft.GameInput"),
                    Some("4.0.306.0"),
                    Some("4.1.327"),
                ),
                UpdateRiskTier::WhenNeeded,
                "시스템 구성 요소",
            ),
            (
                sample_app(
                    "Windows 11 설치 도우미",
                    Some("Microsoft Corporation"),
                    Some("Microsoft.WindowsInstallationAssistant"),
                    Some("1.4.19041.6448"),
                    Some("1.4.19041.7779"),
                ),
                UpdateRiskTier::WhenNeeded,
                "시스템 구성 요소",
            ),
            (
                sample_app(
                    "Xbox Service",
                    Some("Microsoft Corporation"),
                    None,
                    Some("4.0.305.0"),
                    None,
                ),
                UpdateRiskTier::WhenNeeded,
                "시스템 구성 요소",
            ),
        ];
        for (app, exp_tier, exp_reason) in cases {
            let (tier, reason) = classify_auto_risk(&app);
            assert_eq!(
                (tier, reason.to_string().as_str()),
                (exp_tier, exp_reason),
                "unexpected classification for {}",
                app.name
            );
        }
    }
}
