//! @file apt.rs
//! @brief 사용자가 직접 설치한 apt 패키지와, 이 PC의 패키지 목록에 있는 새 버전을 읽음

use super::{Installed, SystemRawEntry, Tools, new_package};
use crate::detect::program::desktop_value;
use crate::model::{SystemManager, SystemPackage, ToolScanErrorCode};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

const FIELDS: &str = "${binary:Package}\u{1f}${Package}\u{1f}${Architecture}\u{1f}${Version}\u{1f}${Section}\u{1f}${Priority}\u{1f}${Essential}\u{1f}${db:Status-Abbrev}\u{1f}${Homepage}\u{1f}${Maintainer}\u{1f}${binary:Summary}\u{1f}${Depends}, ${Recommends}\\n";

/// 설치된 패키지 한 줄
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Row {
    /// 다른 CPU용이면 `이름:CPU`
    name: String,
    package: String,
    arch: String,
    version: String,
    section: String,
    priority: String,
    essential: bool,
    held: bool,
    /// 설치나 삭제가 중간에 멈춤
    unfinished: bool,
    homepage: String,
    maintainer: String,
    summary: String,
    needs: String,
}

fn parse_rows(text: &str) -> Vec<Row> {
    let mut rows: Vec<Row> = text
        .lines()
        .filter_map(|line| {
            let [_, package, arch, version, section, priority, essential, status, homepage, maintainer, summary, needs] =
                line.split('\u{1f}').map(str::trim).collect::<Vec<_>>().try_into().ok()?;
            // 두 번째 글자가 실제 상태이다. 설정만 남은 패키지(`rc`)는 설치된 것이 아니다.
            // `i`(설치됨)도 아니면 중간에 멈춘 것이다(H 일부만 설치됨, U 풀기만 함, F 설정 실패, W와 t 뒤처리 대기).
            let state = status.chars().nth(1).filter(|c| !matches!(c, 'n' | 'c'))?;
            Some(Row {
                name: package.to_string(),
                package: package.to_string(),
                arch: arch.to_string(),
                version: version.to_string(),
                section: section.rsplit('/').next().unwrap_or(section).to_string(),
                priority: priority.to_string(),
                essential: essential == "yes",
                held: status.starts_with('h'),
                unfinished: state != 'i',
                homepage: homepage.to_string(),
                maintainer: maintainer.to_string(),
                summary: summary.to_string(),
                needs: needs.to_string(),
            })
        })
        .collect();
    let native = rows.iter().find(|r| r.package == "dpkg").map(|r| r.arch.clone()).unwrap_or_default();
    for row in &mut rows {
        if row.arch != native && row.arch != "all" {
            row.name = format!("{}:{}", row.package, row.arch);
        }
    }
    rows
}

/// 배포판이 설치하고 새 버전으로 바꾸는 커널. `linux-generic` 같은 묶음은 `linux-image`를 가리킨다.
fn is_kernel(row: &Row) -> bool {
    ["linux-image", "linux-headers", "linux-modules"].iter().any(|kernel| row.package.starts_with(kernel))
        || row.section == "kernel" && row.needs.split(',').any(|need| need.trim_start().starts_with("linux-image"))
}

/// 사용자가 고른 프로그램이 아니라 배포판이나 다른 패키지를 이루는 것을 뺀다.
/// `libdevel`과 `oldlibs`에는 사용자가 이름을 적어 설치하는 개발 도구가 있어 빼지 않는다.
fn is_base(row: &Row, from_installer: &HashSet<String>, from_meta: &HashSet<&str>) -> bool {
    row.essential
        || matches!(row.priority.as_str(), "required" | "important" | "standard")
        || matches!(row.section.as_str(), "metapackages" | "libs")
        || is_kernel(row)
        || from_installer.contains(&row.package)
        || from_meta.contains(row.package.as_str())
}

/// `ubuntu-desktop`, `kde-standard` 같은 묶음 패키지가 직접 가리키는 패키지
fn meta_members(rows: &[Row]) -> HashSet<&str> {
    rows.iter()
        .filter(|r| r.section == "metapackages")
        .flat_map(|r| r.needs.split([',', '|']))
        .filter_map(|need| need.split_whitespace().next())
        .map(|need| need.split(':').next().unwrap_or(need))
        .collect()
}

/// 배포판을 설치할 때 함께 들어온 패키지. 설치 프로그램이 남긴 기록이 없는 배포판도 있다.
fn installer_packages(tools: &Tools) -> HashSet<String> {
    #[cfg(not(windows))]
    if let Ok(file) = fs::File::open(tools.file("/var/log/installer/initial-status.gz")) {
        let mut text = String::new();
        if std::io::Read::read_to_string(&mut flate2::read::GzDecoder::new(file), &mut text).is_ok() {
            return text.lines().filter_map(|l| l.strip_prefix("Package: ")).map(|n| n.trim().to_string()).collect();
        }
    }
    let _ = tools;
    HashSet::new()
}

/// `apt-cache policy`의 패키지 하나
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Policy {
    candidate: String,
    origin: Option<String>,
    /// 설치된 것 말고는 어느 저장소에도 없음
    local: bool,
}

fn parse_policy(text: &str) -> HashMap<String, Policy> {
    let mut found = HashMap::new();
    let mut name = "";
    let mut version = "";
    for line in text.lines() {
        if !line.starts_with(' ') {
            name = line.trim_end_matches(':');
            found.insert(name.to_string(), Policy { local: true, ..Policy::default() });
            continue;
        }
        let Some(policy) = found.get_mut(name) else { continue };
        if let Some(candidate) = line.strip_prefix("  Candidate: ") {
            policy.candidate = candidate.trim().to_string();
        } else if let Some(source) = line.strip_prefix("        ") {
            // `        500 http://주소 묶음/구역 CPU Packages`
            let mut words = source.split_whitespace().skip(1);
            let (Some(address), suite) = (words.next(), words.next()) else { continue };
            if address.ends_with("/dpkg/status") {
                continue;
            }
            policy.local = false;
            if policy.origin.is_none() && version == policy.candidate {
                let host = url::Url::parse(address).ok().and_then(|u| u.host_str().map(str::to_string));
                policy.origin = host.map(|host| [&host, suite.unwrap_or_default()].join(" ").trim().to_string());
            }
        } else if let Some(row) = line.strip_prefix(" *** ").or_else(|| line.strip_prefix("     ")) {
            version = row.split_whitespace().next().unwrap_or_default();
        }
    }
    found
}

/// 배포판이 새 버전을 나누어 배포하는 중이라 이 PC에서 미뤄진 패키지
fn parse_deferred(text: &str) -> HashSet<String> {
    text.lines()
        .skip_while(|l| !l.contains("deferred due to phasing"))
        .skip(1)
        .take_while(|l| l.starts_with("  "))
        .flat_map(str::split_whitespace)
        .map(str::to_string)
        .collect()
}

/// 패키지 목록을 마지막으로 새로 받은 시각. 바뀐 것이 없으면 받은 뒤에도 `lists` 폴더의 시각은 그대로이다.
pub fn index_time(tools: &Tools) -> Option<DateTime<Utc>> {
    let has_lists = fs::read_dir(tools.file("/var/lib/apt/lists"))
        .is_ok_and(|dir| dir.flatten().any(|e| e.file_name().to_string_lossy().ends_with("_Packages")));
    ["/var/lib/apt/lists", "/var/lib/apt/lists/partial", "/var/lib/apt/periodic/update-success-stamp"]
        .iter()
        .filter(|_| has_lists)
        .filter_map(|path| fs::metadata(tools.file(path)).ok()?.modified().ok())
        .max()
        .map(DateTime::from)
}

pub async fn scan(tools: &Tools) -> Result<Vec<SystemRawEntry>, ToolScanErrorCode> {
    if !["dpkg-query", "apt-cache", "apt-mark", "apt-get"].iter().all(|tool| tools.has(tool)) {
        return Ok(Vec::new());
    }
    let (rows, manual) = tokio::join!(tools.read("dpkg-query", &["-W", "-f", FIELDS]), tools.read("apt-mark", &["showmanual"]));
    let (rows, manual) = (parse_rows(&rows?), manual?);
    if rows.is_empty() {
        return Err(ToolScanErrorCode::InvalidOutput);
    }
    let manual: HashSet<&str> = manual.lines().map(str::trim).collect();
    let (from_installer, from_meta) = (installer_packages(tools), meta_members(&rows));
    // 삭제하다 멈춘 패키지는 apt가 직접 설치한 것으로 알려 주지 않는다.
    let is_chosen = |r: &&Row| (manual.contains(r.name.as_str()) || r.unfinished) && !is_base(r, &from_installer, &from_meta);
    let chosen: Vec<&Row> = rows.iter().filter(is_chosen).collect();
    if chosen.is_empty() {
        return Ok(Vec::new());
    }
    let args: Vec<&str> = std::iter::once("policy").chain(chosen.iter().map(|r| r.name.as_str())).collect();
    let policies = parse_policy(&tools.read("apt-cache", &args).await?);
    let is_newer = |r: &Row| {
        policies.get(&r.name).is_some_and(|p| compare_versions(&r.version, &p.candidate) == Ordering::Less)
    };
    // 미뤄진 패키지는 모두 업데이트하는 모의 실행에서만 알 수 있다. 읽지 못하면 미뤄지지 않은 것으로 본다.
    let deferred = if chosen.iter().any(|r| is_newer(r)) {
        let text = tools.read("apt-get", &["-s", "-o", "Debug::NoLocking=1", "upgrade"]).await.unwrap_or_default();
        parse_deferred(&text)
    } else {
        HashSet::new()
    };
    let index_time = index_time(tools).map(|t| t.to_rfc3339());
    Ok(chosen
        .into_iter()
        .map(|row| {
            let policy = policies.get(&row.name).cloned().unwrap_or_default();
            let files = package_files(tools, row);
            let (title, executable_path, icon) = program_of(tools, row, &files);
            SystemRawEntry {
                info: SystemPackage {
                    arch: Some(row.arch.clone()),
                    available_version: is_newer(row).then(|| policy.candidate.clone()),
                    origin: policy.origin,
                    held: row.held,
                    unfinished: row.unfinished,
                    phased: deferred.contains(&row.name),
                    local: policy.local,
                    index_time: index_time.clone(),
                    ..new_package(SystemManager::Apt, &row.name)
                },
                version: Some(row.version.clone()),
                title,
                publisher: Some(row.maintainer.split('<').next().unwrap_or_default().trim().to_string()).filter(|p| !p.is_empty()),
                description: Some(row.summary.clone()).filter(|s| !s.is_empty()),
                homepage: Some(row.homepage.clone()).filter(|h| !h.is_empty()),
                install_location: None,
                executable_path,
                icon,
            }
        })
        .collect())
}

/// 설치된 모든 패키지의 버전
pub async fn installed_versions(tools: &Tools) -> Result<Vec<Installed>, ToolScanErrorCode> {
    Ok(parse_rows(&tools.read("dpkg-query", &["-W", "-f", FIELDS]).await?)
        .into_iter()
        .map(|r| Installed { name: r.name, branch: None, user_install: false, version: Some(r.version), revision: None, unfinished: r.unfinished })
        .collect())
}

/// 지우면 배포판이 동작하지 않을 수 있는 패키지
pub fn essential_packages(tools: &Tools) -> Option<HashSet<String>> {
    let mut cmd = std::process::Command::new(tools.path("dpkg-query"));
    cmd.args(["-W", "-f", FIELDS]).env("LC_ALL", "C.UTF-8");
    crate::update::sys::outside_app_image(&mut cmd);
    let output = cmd.output().ok().filter(|o| o.status.success())?;
    let rows = parse_rows(&String::from_utf8_lossy(&output.stdout));
    Some(rows.into_iter().filter(|r| r.essential || matches!(r.priority.as_str(), "required" | "important")).map(|r| r.name).collect())
}

fn package_files(tools: &Tools, row: &Row) -> Vec<PathBuf> {
    let info = tools.file("/var/lib/dpkg/info");
    [format!("{}.list", row.package), format!("{}:{}.list", row.package, row.arch)]
        .iter()
        .find_map(|name| fs::read_to_string(info.join(name)).ok())
        .map(|text| text.lines().map(PathBuf::from).collect())
        .unwrap_or_default()
}

/// 화면에 보일 이름, 실행 파일, 아이콘. 패키지 하나에 프로그램이 여럿이면 어느 것인지 정하지 않는다.
fn program_of(tools: &Tools, row: &Row, files: &[PathBuf]) -> (Option<String>, Option<String>, Option<String>) {
    let desktops: Vec<String> = files
        .iter()
        .filter(|p| p.starts_with("/usr/share/applications") && p.extension().is_some_and(|e| e == "desktop"))
        .filter_map(|p| fs::read_to_string(tools.file(&p.to_string_lossy())).ok())
        .filter(|text| desktop_value(text, "NoDisplay").as_deref() != Some("true"))
        .collect();
    let desktop = match desktops.as_slice() {
        [one] => Some(one),
        _ => None,
    };
    let bins: Vec<&PathBuf> = files
        .iter()
        .filter(|p| ["/usr/bin", "/bin", "/usr/games", "/usr/sbin", "/sbin"].iter().any(|dir| p.parent() == Some(Path::new(dir))))
        .collect();
    let same_name = bins.iter().find(|p| p.file_name().is_some_and(|n| *n == *row.package)).copied();
    let from_desktop = || {
        let exec = desktop_value(desktop?, "Exec")?;
        let first = exec.split_whitespace().next()?.trim_matches('"').to_string();
        first.starts_with('/').then(|| PathBuf::from(first))
    };
    let only = || match bins.as_slice() {
        [one] => Some((*one).clone()),
        _ => None,
    };
    let exe = same_name.cloned().or_else(from_desktop).or_else(only);
    let value = |key| desktop.and_then(|text| desktop_value(text, key));
    (value("Name"), exe.map(|p| p.to_string_lossy().into_owned()), value("Icon"))
}

/// 모의 실행에서 바뀌는 것으로 나온 패키지
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Simulated {
    pub name: String,
    pub from: Option<String>,
    /// 지워지면 없다.
    pub to: Option<String>,
}

/// `Inst 이름 [이전 버전] (새 버전 …)`과 `Remv 이름 [버전]`만 읽는다.
pub fn parse_simulation(text: &str) -> Vec<Simulated> {
    text.lines()
        .filter_map(|line| {
            let (kind, rest) = line.split_once(' ')?;
            let name = rest.split_whitespace().next()?.to_string();
            let old = |text: &str| Some(text.split_once('[')?.1.split(']').next()?.to_string());
            match kind {
                "Inst" => {
                    let (before, new) = rest.split_once('(')?;
                    Some(Simulated { name, from: old(before), to: new.split([' ', ')']).next().map(str::to_string) })
                }
                "Remv" | "Purg" => Some(Simulated { name, from: old(rest), to: None }),
                _ => None,
            }
        })
        .collect()
}

/// 데비안 정책의 버전 비교. 숫자가 아닌 부분은 `~`가 가장 앞이고 글자가 다른 기호보다 앞이다.
pub fn compare_versions(a: &str, b: &str) -> Ordering {
    let split = |v: &str| {
        let (epoch, rest) = v.split_once(':').map_or((0, v), |(e, r)| (e.parse::<u64>().unwrap_or(0), r));
        let (upstream, revision) = rest.rsplit_once('-').unwrap_or((rest, ""));
        (epoch, upstream.to_string(), revision.to_string())
    };
    let ((epoch_a, up_a, rev_a), (epoch_b, up_b, rev_b)) = (split(a), split(b));
    epoch_a.cmp(&epoch_b).then_with(|| compare_part(&up_a, &up_b)).then_with(|| compare_part(&rev_a, &rev_b))
}

fn compare_part(a: &str, b: &str) -> Ordering {
    let order = |c: Option<&u8>| match c {
        Some(b'~') => -1,
        None => 0,
        Some(c) if c.is_ascii_digit() => 0,
        Some(c) if c.is_ascii_alphabetic() => i32::from(*c),
        Some(c) => i32::from(*c) + 256,
    };
    let (mut a, mut b) = (a.as_bytes(), b.as_bytes());
    while !a.is_empty() || !b.is_empty() {
        while a.first().is_some_and(|c| !c.is_ascii_digit()) || b.first().is_some_and(|c| !c.is_ascii_digit()) {
            let different = order(a.first()).cmp(&order(b.first()));
            if different != Ordering::Equal {
                return different;
            }
            (a, b) = (a.get(1..).unwrap_or_default(), b.get(1..).unwrap_or_default());
        }
        let number = |s: &[u8]| s.iter().take_while(|c| c.is_ascii_digit()).count();
        let ((num_a, rest_a), (num_b, rest_b)) = (a.split_at(number(a)), b.split_at(number(b)));
        let trim = |s: &[u8]| s.iter().skip_while(|c| **c == b'0').copied().collect::<Vec<u8>>();
        let (num_a, num_b) = (trim(num_a), trim(num_b));
        let different = num_a.len().cmp(&num_b.len()).then_with(|| num_a.cmp(&num_b));
        if different != Ordering::Equal {
            return different;
        }
        (a, b) = (rest_a, rest_b);
    }
    Ordering::Equal
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_follow_debian_order() {
        for (older, newer) in [
            ("1.0", "1.0.1"),
            ("1.0~rc1", "1.0"),
            ("1.0-1", "1.0-1ubuntu1"),
            ("1.0-1ubuntu1", "1.0-1ubuntu1.1"),
            ("1:0.9", "2:0.1"),
            ("9.9", "1:0.1"),
            ("1.9", "1.10"),
            ("1.0+a", "1.0+b"),
            ("4.0.1really4.0.1-0ubuntu0.24.04.7", "4.0.1really4.0.1-0ubuntu0.24.04.9"),
            ("1.0a", "1.0+"),
        ] {
            assert_eq!(compare_versions(older, newer), Ordering::Less, "{older} < {newer}");
            assert_eq!(compare_versions(newer, older), Ordering::Greater, "{newer} > {older}");
        }
        assert_eq!(compare_versions("1.01-0", "1.1"), Ordering::Equal);
    }

    #[test]
    fn policy_reads_candidate_source_and_local_packages() {
        let text = "tmux:
  Installed: 3.4-1ubuntu0.1
  Candidate: 3.4-1ubuntu0.3
  Version table:
     3.4-1ubuntu0.3 500 (phased 10%)
        500 http://archive.ubuntu.com/ubuntu noble-updates/main amd64 Packages
 *** 3.4-1ubuntu0.1 100
        100 /var/lib/dpkg/status
     3.4-1build1 500
        500 http://archive.ubuntu.com/ubuntu noble/main amd64 Packages
sample:
  Installed: 1.0
  Candidate: 1.0
  Version table:
 *** 1.0 100
        100 /var/lib/dpkg/status
private:i386:
  Installed: 1.0
  Candidate: 2.0
  Version table:
     2.0 500
        500 https://user:secret@deb.example.test stable/main i386 Packages
";
        let policy = parse_policy(text);
        let tmux = &policy["tmux"];
        assert_eq!((tmux.candidate.as_str(), tmux.local), ("3.4-1ubuntu0.3", false));
        assert_eq!(tmux.origin.as_deref(), Some("archive.ubuntu.com noble-updates/main"));
        assert!(policy["sample"].local);
        assert_eq!(policy["private:i386"].origin.as_deref(), Some("deb.example.test stable/main"));
    }

    #[test]
    fn deferred_packages_end_at_the_next_heading() {
        let text = "Calculating upgrade...\nThe following upgrades have been deferred due to phasing:\n  alpha beta\n  gamma\nThe following packages will be upgraded:\n  delta\n";
        assert_eq!(parse_deferred(text), HashSet::from(["alpha", "beta", "gamma"].map(String::from)));
        assert!(parse_deferred("The following packages will be upgraded:\n  delta\n").is_empty());
    }

    #[test]
    fn simulation_lists_upgrades_new_packages_and_removals() {
        let text = "NOTE: This is only a simulation!\nRemv akold [1.0]\nInst akbreaks [1.0] (2.0 localhost [all])\nInst extra (1:3.0-1 Ubuntu:24.04/noble [amd64]) []\nConf akbreaks (2.0 localhost [all])\n";
        let item = |name: &str, from: Option<&str>, to: Option<&str>| Simulated {
            name: name.into(),
            from: from.map(Into::into),
            to: to.map(Into::into),
        };
        assert_eq!(
            parse_simulation(text),
            [item("akold", Some("1.0"), None), item("akbreaks", Some("1.0"), Some("2.0")), item("extra", None, Some("1:3.0-1"))]
        );
    }

    #[test]
    fn rows_skip_removed_packages_and_name_other_architectures() {
        let row = |package: &str, arch: &str, status: &str, section: &str, needs: &str| {
            let priority = if package == "file" { "standard" } else { "optional" };
            [package, package, arch, "1.0", section, priority, "no", status, "", "A <a@example.test>", "s", needs].join("\u{1f}")
        };
        let text = [
            row("dpkg", "amd64", "ii ", "admin", ""),
            row("wine", "i386", "ii ", "otherosfs", ""),
            row("gone", "amd64", "rc ", "utils", ""),
            row("held", "all", "hi ", "universe/utils", ""),
            row("ubuntu-desktop", "amd64", "ii ", "metapackages", "gedit (>= 1), vim | emacs:any, "),
            row("kde-standard", "all", "ii ", "universe/metapackages", "kate"),
            row("ubuntu-dev-tools", "all", "ii ", "universe/devel", "python3"),
            row("linux-generic", "amd64", "ii ", "kernel", "linux-image-generic (= 6.8), linux-headers-generic (= 6.8)"),
            row("linux-headers-generic", "amd64", "ii ", "devel", ""),
            row("squashfs-tools", "amd64", "ii ", "kernel", "libc6"),
            row("file", "amd64", "ii ", "utils", ""),
            row("broken", "amd64", "iF ", "utils", ""),
            row("leaving", "amd64", "rH ", "utils", ""),
        ]
        .join("\n");
        let rows = parse_rows(&text);
        assert!(!rows.iter().any(|r| r.name == "gone") && rows[1].name == "wine:i386");
        assert!(rows[2].held && rows[2].section == "utils");
        let meta = meta_members(&rows);
        assert!(["gedit", "vim", "emacs", "kate"].iter().all(|n| meta.contains(n)));
        let shown: Vec<&str> =
            rows.iter().filter(|r| !is_base(r, &HashSet::new(), &meta)).map(|r| r.name.as_str()).collect();
        assert_eq!(shown, ["dpkg", "wine:i386", "held", "ubuntu-dev-tools", "squashfs-tools", "broken", "leaving"]);
        assert_eq!(rows.iter().filter(|r| r.unfinished).map(|r| r.name.as_str()).collect::<Vec<_>>(), ["broken", "leaving"]);
    }
}
