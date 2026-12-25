//! @file kev_map.rs
//! @brief CISA KEV의 제조사 · 제품명과 winget ID, NVD CPE를 정확히 잇는 표
//!
//! 이름이 비슷한 항목은 넣지 않는다. 2026-12-25에 아래 세 가지를 모두 확인한 제품만 있다.
//! - KEV JSON의 `vendorProject` · `product` 원문
//! - `winget show --id <ID> --exact`의 제품과 게시자
//! - 그 KEV 항목의 NVD 응답(`cpeMatch.criteria`)에 적힌 제조사 · 제품과 버전 형식
//!
//! KEV 행은 조회할 CVE 번호를 고르는 데만 쓰고, 해당 여부는 NVD의 같은 CPE 버전 범위로만 정한다.
//! 따라서 여러 제품을 묶은 KEV 행이라도 NVD에 이 표의 CPE가 없으면 표시하지 않는다.
//!
//! 확인했으나 넣지 않은 제품
//! - Microsoft Edge: NVD가 Chromium 취약점 대부분에 Edge 범위를 적지 않아 누락이 크다.
//! - ImageMagick: NVD는 `6.9.3-9`, winget은 `7.1.2.38`로 버전 형식이 다르다.
//! - Docker Desktop · VirtualBox: KEV 항목의 CPE가 현재 제품의 CPE와 다르다.
//! - Adobe Acrobat · VMware Workstation: 판본이 나뉘거나 winget 패키지가 없다.

/// NVD CPE의 `sw_edition` 자리에서 이 패키지에 해당하는 값.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditionRule {
    /// 판본 구분이 없거나 일반 판본(`*`, `-`)
    Standard,
    /// 장기 지원 판본(`esr`)과 구분 없는 항목(`*`)
    Esr,
}

#[derive(Debug)]
pub struct KevProduct {
    pub winget_ids: &'static [&'static str],
    /// KEV의 (`vendorProject`, `product`)
    pub kev_names: &'static [(&'static str, &'static str)],
    /// 이스케이프를 푼 CPE 제조사 · 제품
    pub cpe: (&'static str, &'static str),
    pub edition: EditionRule,
}

const CHROME: &[(&str, &str)] = &[
    ("Google", "Chrome"),
    ("Google", "Chrome Blink"),
    ("Google", "Chrome FreeType"),
    ("Google", "Chrome Media"),
    ("Google", "Chrome WebAudio"),
    ("Google", "Chromium"),
    ("Google", "Chromium Animation"),
    ("Google", "Chromium Blink"),
    ("Google", "Chromium GPU"),
    ("Google", "Chromium Indexed DB API"),
    ("Google", "Chromium Intents"),
    ("Google", "Chromium Mojo"),
    ("Google", "Chromium Network Service"),
    ("Google", "Chromium PopupBlocker"),
    ("Google", "Chromium Portals"),
    ("Google", "Chromium Skia"),
    ("Google", "Chromium V8"),
    ("Google", "Chromium WebGL"),
    ("Google", "Chromium WebP"),
    ("Google", "Chromium WebRTC"),
    ("Google", "Chromium libvpx"),
];

const MOZILLA: &[(&str, &str)] = &[
    ("Mozilla", "Firefox"),
    ("Mozilla", "Firefox and Thunderbird"),
    ("Mozilla", "Firefox, Firefox ESR, and Thunderbird"),
];

pub const KEV_PRODUCTS: &[KevProduct] = &[
    KevProduct {
        winget_ids: &["RARLab.WinRAR"],
        kev_names: &[("RARLAB", "WinRAR")],
        cpe: ("rarlab", "winrar"),
        edition: EditionRule::Standard,
    },
    KevProduct {
        winget_ids: &["7zip.7zip"],
        kev_names: &[("7-Zip", "7-Zip")],
        cpe: ("7-zip", "7-zip"),
        edition: EditionRule::Standard,
    },
    KevProduct {
        winget_ids: &["Notepad++.Notepad++"],
        kev_names: &[("Notepad++", "Notepad++")],
        cpe: ("notepad-plus-plus", "notepad++"),
        edition: EditionRule::Standard,
    },
    KevProduct {
        winget_ids: &["Git.Git"],
        kev_names: &[("Git", "Git")],
        cpe: ("git-scm", "git"),
        edition: EditionRule::Standard,
    },
    KevProduct {
        winget_ids: &["Kingsoft.WPSOffice"],
        kev_names: &[("Kingsoft", "WPS Office")],
        cpe: ("kingsoft", "wps_office"),
        edition: EditionRule::Standard,
    },
    KevProduct {
        winget_ids: &["TeamViewer.TeamViewer"],
        kev_names: &[("TeamViewer", "Desktop")],
        cpe: ("teamviewer", "teamviewer"),
        edition: EditionRule::Standard,
    },
    KevProduct {
        winget_ids: &["Google.Chrome", "Google.Chrome.EXE"],
        kev_names: CHROME,
        cpe: ("google", "chrome"),
        edition: EditionRule::Standard,
    },
    KevProduct {
        winget_ids: &["Mozilla.Firefox"],
        kev_names: MOZILLA,
        cpe: ("mozilla", "firefox"),
        edition: EditionRule::Standard,
    },
    KevProduct {
        winget_ids: &["Mozilla.Firefox.ESR"],
        kev_names: MOZILLA,
        cpe: ("mozilla", "firefox"),
        edition: EditionRule::Esr,
    },
    KevProduct {
        winget_ids: &["Mozilla.Thunderbird"],
        kev_names: MOZILLA,
        cpe: ("mozilla", "thunderbird"),
        edition: EditionRule::Standard,
    },
];

/// winget ID가 표와 완전히 같을 때만 제품을 돌려준다(대소문자만 무시).
pub fn product_for_winget_id(id: &str) -> Option<&'static KevProduct> {
    KEV_PRODUCTS
        .iter()
        .find(|p| p.winget_ids.iter().any(|w| w.eq_ignore_ascii_case(id)))
}
