//! @file installed_release.rs
//! @brief 설치 파일이 이전 버전을 등록하는 프로그램에 실제로 설치한 릴리스를 기억함
//!
//! 제작자가 설치 파일의 버전을 올리지 않으면 새 릴리스를 설치해도 등록된 버전이 그대로라 업데이트가 끝나지 않는다.
//! 업데이트 기록, 릴리스 파일의 해시, 실제로 설치된 흔적으로 확인된 설치만 저장하고, 확인한 값이 하나라도 달라지면 버린다.

use crate::Result;
use crate::message::MessageCode;
use crate::model::{AppEntry, ReleaseInfo, SCHEMA_VERSION};
use crate::state::write_json_atomic;
use crate::update::asset::parse_sha256_digest;
use crate::update::backup::{HistoryOutcome, HistoryRecord};
use crate::update::install_sign::InstallSign;
use crate::update::install_state::InstallState;
use chrono::{DateTime, NaiveDate, SecondsFormat, TimeDelta, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

/// 설치한 릴리스와 그때 확인한 값
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledRelease {
    pub repo: String,
    pub tag: String,
    /// 릴리스의 버전
    pub version: String,
    pub file_name: String,
    pub sha256: String,
    /// 설치한 뒤 등록된 버전
    pub registered_version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installed_at: Option<String>,
    /// 실제로 설치된 것을 확인한 근거. 없으면 종료 코드만 보고 저장하던 때의 값이라 업데이트 기록으로 다시 판단한다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub install_sign: Option<InstallSign>,
}

/// 저장한 릴리스를 지금도 믿을 수 있는지
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Validity {
    Valid,
    /// 저장소나 해시를 이번에 읽지 못함. 인정하지 않지만 버리지도 않는다.
    Unconfirmed,
    Changed,
}

impl InstalledRelease {
    fn validity(&self, app: &AppEntry) -> Validity {
        let Some(installed) = &app.installed_version_raw else { return Validity::Unconfirmed };
        if self.install_sign.is_none() || *installed != self.registered_version || app.installed_at != self.installed_at {
            return Validity::Changed;
        }
        let Some(link) = &app.github else { return Validity::Unconfirmed };
        if !link.is_repo(&self.repo) {
            return Validity::Changed;
        }
        match &app.release {
            None => Validity::Unconfirmed,
            Some(release) if release.tag_name != self.tag => Validity::Valid,
            Some(release) => match release_file_sha256(release, &self.file_name) {
                None => Validity::Unconfirmed,
                Some(sha256) if sha256.eq_ignore_ascii_case(&self.sha256) => Validity::Valid,
                Some(_) => Validity::Changed,
            },
        }
    }

    pub(crate) fn is_valid(&self, app: &AppEntry) -> bool {
        self.validity(app) == Validity::Valid
    }
}

/// GitHub이 알려 준 릴리스 파일의 SHA-256
pub(crate) fn release_file_sha256(release: &ReleaseInfo, file_name: &str) -> Option<String> {
    parse_sha256_digest(release.assets.iter().find(|a| a.name == file_name)?.digest.as_deref())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Entry {
    /// 이 시각보다 뒤의 업데이트 기록만 새로 반영한다. 버린 릴리스가 같은 기록에서 되살아나지 않는다.
    at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    release: Option<InstalledRelease>,
}

#[derive(Debug, Serialize, Deserialize)]
struct StoreFile {
    schema_version: String,
    #[serde(default)]
    entries: BTreeMap<String, Entry>,
}

pub struct InstalledReleaseStore(PathBuf);

impl InstalledReleaseStore {
    pub fn new(path: PathBuf) -> Self {
        Self(path)
    }

    /// 읽지 못하면 비어 있는 것으로 본다. 업데이트 기록으로 다시 만들 수 있다.
    fn load(&self) -> BTreeMap<String, Entry> {
        fs::read_to_string(&self.0)
            .ok()
            .and_then(|text| serde_json::from_str::<StoreFile>(&text).ok())
            .map(|file| file.entries)
            .unwrap_or_default()
    }

    fn save(&self, entries: BTreeMap<String, Entry>) -> Result<()> {
        write_json_atomic(&self.0, &StoreFile { schema_version: SCHEMA_VERSION.to_string(), entries })
    }

    /// 등록 키가 바뀐 프로그램의 기록을 새 키로 옮긴다.
    pub(crate) fn move_keys(&self, moves: &[(String, String)]) -> Result<()> {
        let mut entries = self.load();
        let moved: Vec<_> = moves.iter().filter_map(|(old, new)| Some((new.clone(), entries.remove(old)?))).collect();
        if moved.is_empty() {
            return Ok(());
        }
        entries.extend(moved);
        self.save(entries)
    }

    /// 설치 상태를 다시 읽은 목록에 반영한다. 설치 날짜는 설치한 뒤에 바뀌므로 업데이트를 실행할 때가 아니라 여기에서 저장한다.
    /// `written_at`은 등록을 마지막으로 쓴 시각을 읽는다. `zone`은 등록된 설치 날짜를 적은 시간대로, 실제 실행에서는 `Local`이다.
    pub(crate) fn apply(
        &self,
        apps: &mut [AppEntry],
        history: &[HistoryRecord],
        now: DateTime<Utc>,
        written_at: impl Fn(&str) -> Option<DateTime<Utc>>,
        zone: &impl TimeZone,
    ) {
        let before = self.load();
        let mut entries = before.clone();
        for app in apps.iter_mut() {
            let unproven = |e: &Entry| e.release.as_ref().is_some_and(|r| r.install_sign.is_none());
            let mut entry = entries.remove(&app.canonical_key).filter(|e| !unproven(e));
            if let Some((at, release)) = confirmed_by_history(app, history, entry.as_ref().map(|e| e.at.as_str()), &written_at, zone) {
                entry = Some(Entry { at, release: Some(release) });
            }
            if let Some(kept) = &mut entry
                && kept.release.as_ref().is_some_and(|r| r.validity(app) == Validity::Changed || removed_since(app, history, &kept.at))
            {
                // 시계를 뒤로 돌려도 이미 본 기록에서 되살아나지 않게 한다.
                let at = DateTime::parse_from_rfc3339(&kept.at).map_or(now, |at| now.max(at.to_utc()));
                *kept = Entry { at: at.to_rfc3339_opts(SecondsFormat::Nanos, false), release: None };
            }
            app.installed_release = entry.as_ref().and_then(|e| e.release.clone());
            entries.extend(entry.map(|e| (app.canonical_key.clone(), e)));
        }
        if entries != before {
            // 저장하지 못하면 다음 확인 때 업데이트 기록으로 다시 판단한다.
            let _ = self.save(entries);
        }
    }
}

fn is_after(record: &HistoryRecord, at: &str) -> bool {
    let time = |text: &str| DateTime::parse_from_rfc3339(text).ok();
    matches!((time(&record.timestamp), time(at)), (Some(record), Some(at)) if record > at)
}

fn removed_since(app: &AppEntry, history: &[HistoryRecord], at: &str) -> bool {
    let removed = |r: &HistoryRecord| r.outcome == HistoryOutcome::Uninstalled || r.install_state == Some(InstallState::Removed);
    history.iter().any(|r| r.app_id == app.id && removed(r) && is_after(r, at))
}

/// 이 프로그램을 마지막으로 바꾼 업데이트가 지금 최신 릴리스를 설치한 것이면 그 릴리스를 돌려준다.
fn confirmed_by_history(
    app: &AppEntry,
    history: &[HistoryRecord],
    after: Option<&str>,
    written_at: impl Fn(&str) -> Option<DateTime<Utc>>,
    zone: &impl TimeZone,
) -> Option<(String, InstalledRelease)> {
    // 취소했거나 실패해 설치 상태가 그대로인 기록은 앞선 설치를 바꾸지 않는다.
    let left_as_it_was = |r: &&HistoryRecord| {
        matches!(r.outcome, HistoryOutcome::Failed | HistoryOutcome::UserCancelled)
            && matches!(r.install_state, None | Some(InstallState::Kept))
    };
    let record = history.iter().filter(|r| r.app_id == app.id).find(|r| !left_as_it_was(r))?;
    let code = record.message_i18n.as_ref()?.code;
    let (release, installed, link) = (app.release.as_ref()?, app.installed_version_raw.as_ref()?, app.github.as_ref()?);
    let (file_name, sha256) = (record.artifact_name.as_ref()?, record.sha256.as_ref()?);
    let confirmed = record.method == "githubinstaller"
        && matches!(record.outcome, HistoryOutcome::Succeeded | HistoryOutcome::NeedsVerification)
        && matches!(code, MessageCode::ResultInstalledOwnVersion | MessageCode::ResultInstallerSaysOldVersion)
        && record.exit_code == Some(0)
        && record.version_after.as_ref() == Some(installed)
        && record.target_version.as_deref() == Some(release.version_raw())
        && release_file_sha256(release, file_name).is_some_and(|published| published.eq_ignore_ascii_case(sha256))
        && installed_by(app.installed_at.as_deref(), &record.timestamp, zone)
        && after.is_none_or(|at| is_after(record, at));
    if !confirmed {
        return None;
    }
    let sign = match record.install_sign {
        Some(sign) => sign,
        // 설치된 흔적을 확인하지 않던 버전의 기록은, 그때 등록을 썼다는 것을 지금도 확인할 수 있을 때만 인정한다.
        None if written_just_before(record, written_at(app.registry_arp_id.as_deref()?)?) => InstallSign::RegistryWritten,
        None => InstallSign::NotFound,
    };
    (sign != InstallSign::NotFound).then(|| {
        let release = InstalledRelease {
            repo: link.stable_name().to_string(),
            tag: release.tag_name.clone(),
            version: release.version_raw().to_string(),
            file_name: file_name.clone(),
            sha256: sha256.to_ascii_lowercase(),
            registered_version: installed.clone(),
            installed_at: app.installed_at.clone(),
            install_sign: Some(sign),
        };
        (record.timestamp.clone(), release)
    })
}

/// 설치 파일은 끝나기 직전에 등록을 쓰고, 업데이트 기록은 설치 창을 닫은 뒤에 남긴다. 완료 창을 바로 닫지 않은 시간까지 10분을 둔다.
fn written_just_before(record: &HistoryRecord, written: DateTime<Utc>) -> bool {
    DateTime::parse_from_rfc3339(&record.timestamp)
        .is_ok_and(|recorded| (TimeDelta::zero()..=TimeDelta::minutes(10)).contains(&(recorded.to_utc() - written)))
}

/// 등록된 설치 날짜가 기록한 날보다 늦으면 그 뒤에 다른 방법으로 설치한 것이다. 설치 날짜는 이 PC의 시간대로 적혀 있다.
fn installed_by(installed_at: Option<&str>, recorded_at: &str, zone: &impl TimeZone) -> bool {
    let Some(installed) = installed_at else { return true };
    let recorded = DateTime::parse_from_rfc3339(recorded_at).map(|t| t.with_timezone(zone).date_naive());
    matches!((NaiveDate::parse_from_str(installed, "%Y-%m-%d"), recorded), (Ok(installed), Ok(recorded)) if installed <= recorded)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{AppStatus, ReleaseAsset};
    use crate::status::{evaluate_app, tests::base_app};
    use chrono::FixedOffset;
    use serde_json::{Value, json};

    const FILE: &str = "flect-setup.exe";

    fn release(tag: &str, hash: &str) -> ReleaseInfo {
        ReleaseInfo {
            id: None,
            tag_name: tag.into(),
            display_version: String::new(),
            name: None,
            published_at: Some("2026-11-01T00:00:00Z".into()),
            age_days: None,
            prerelease: false,
            html_url: String::new(),
            release_notes: None,
            assets: vec![ReleaseAsset {
                id: None,
                name: FILE.into(),
                size: 1,
                download_url: String::new(),
                digest: Some(format!("sha256:{}", hash.repeat(64))),
                content_type: None,
            }],
            file_version: None,
        }
    }

    fn record(at: &str, edit: impl Fn(&mut Value)) -> HistoryRecord {
        let mut value = json!({
            "history_id": "h", "app_id": "demo-12345678", "app_name": "Demo", "timestamp": at, "method": "githubinstaller",
            "from_version": "1.2", "to_version": "1.2", "artifact_name": FILE, "sha256": "d".repeat(64),
            "outcome": "needs_verification", "message": "", "next_action": null, "backup_id": null, "can_rollback": false,
            "message_i18n": { "code": "result_installer_says_old_version", "params": { "file_version": "1.2", "target": "1.3" } },
            "install_state": "kept", "exit_code": 0, "version_after": "1.2", "target_version": "v1.3", "install_sign": "file_changed"
        });
        edit(&mut value);
        serde_json::from_value(value).unwrap()
    }

    /// 앱을 다시 읽고 판정하는 과정을 되풀이한다.
    struct Pc {
        dir: tempfile::TempDir,
        app: AppEntry,
        history: Vec<HistoryRecord>,
        /// 등록을 마지막으로 쓴 시각
        written_at: Option<&'static str>,
        /// 설치 날짜를 적은 시간대. 시험을 실행하는 PC의 시간대에 기대지 않는다.
        zone: FixedOffset,
    }

    impl Pc {
        fn new(history: Vec<HistoryRecord>) -> Self {
            let mut app = base_app(Some("1.2"));
            app.release = Some(release("v1.3", "d"));
            app.installed_at = Some("2026-12-20".into());
            app.registry_arp_id = Some(r"ARP\User\X64\Demo".into());
            Self { dir: tempfile::tempdir().unwrap(), app, history, written_at: None, zone: hours(0) }
        }

        /// (상태, 표시하는 설치 버전, 프로그램에 적힌 버전)
        fn check(&mut self) -> (AppStatus, String, Option<String>) {
            let store = InstalledReleaseStore::new(self.dir.path().join("installed-releases.json"));
            let now = "2026-12-27T00:00:00Z".parse().unwrap();
            store.apply(std::slice::from_mut(&mut self.app), &self.history, now, |_| self.written_at?.parse().ok(), &self.zone);
            self.judge()
        }

        fn judge(&mut self) -> (AppStatus, String, Option<String>) {
            evaluate_app(&mut self.app, 3, "2026-12-27T00:00:00Z".parse().unwrap());
            (self.app.status, self.app.installed_version_display.clone().unwrap(), self.app.own_version.clone())
        }
    }

    fn hours(east: i32) -> FixedOffset {
        FixedOffset::east_opt(east * 3600).unwrap()
    }

    fn current() -> (AppStatus, String, Option<String>) {
        (AppStatus::UpToDate, "1.3".into(), Some("1.2".into()))
    }

    fn behind() -> (AppStatus, String, Option<String>) {
        (AppStatus::Outdated, "1.2".into(), None)
    }

    #[test]
    fn a_confirmed_install_counts_as_the_release_even_from_an_old_record() {
        // 설치된 흔적을 확인하지 않던 버전의 기록이고, 등록은 그 직전에 썼다.
        let old = record("2026-12-20T03:00:00Z", |r| r["install_sign"] = Value::Null);
        let new = record("2026-12-20T03:00:00Z", |r| {
            r["outcome"] = json!("succeeded");
            r["message_i18n"] = json!({ "code": "result_installed_own_version", "params": { "own_version": "1.2" } });
            r["install_state"] = Value::Null;
        });
        for record in [old, new] {
            let mut pc = Pc::new(vec![record]);
            pc.written_at = Some("2026-12-20T02:58:00Z");
            assert_eq!(pc.judge(), behind());
            assert_eq!(pc.check(), current());
            // 기록이 없어져도, 여러 번 판정해도 같다.
            pc.history.clear();
            assert_eq!((pc.check(), pc.judge()), (current(), current()));
            // 등록된 버전은 그대로 둔다.
            assert_eq!(pc.app.installed_version_raw.as_deref(), Some("1.2"));
        }
        // 이전 안내대로 이 버전을 건너뛰었어도 최신으로 표시한다.
        let mut pc = Pc::new(vec![record("2026-12-20T03:00:00Z", |_| {})]);
        pc.app.skipped_version = Some("1.3".into());
        assert_eq!(pc.check(), current());
    }

    #[test]
    fn a_new_release_is_offered_and_replaces_the_remembered_one() {
        let mut pc = Pc::new(vec![record("2026-12-20T03:00:00Z", |_| {})]);
        assert_eq!(pc.check(), current());
        pc.app.release = Some(release("v1.4", "e"));
        assert_eq!(pc.check(), (AppStatus::Outdated, "1.3".into(), Some("1.2".into())));
        // 1.4의 설치 파일에도 1.2가 적혀 있고, 설치하면서 설치 날짜가 바뀌었다.
        pc.app.installed_at = Some("2026-12-26".into());
        pc.history.insert(0, record("2026-12-26T03:00:00Z", |r| {
            r["target_version"] = json!("v1.4");
            r["sha256"] = json!("e".repeat(64));
        }));
        assert_eq!(pc.check(), (AppStatus::UpToDate, "1.4".into(), Some("1.2".into())));
    }

    #[test]
    fn installing_the_same_file_again_keeps_it_current() {
        let mut pc = Pc::new(vec![record("2026-12-20T03:00:00Z", |_| {})]);
        assert_eq!(pc.check(), current());
        pc.app.installed_at = Some("2026-12-26".into());
        pc.history.insert(0, record("2026-12-26T03:00:00Z", |_| {}));
        assert_eq!(pc.check(), current());
        // 앱 밖에서 다시 설치하면 무엇을 설치했는지 알 수 없다.
        pc.app.installed_at = Some("2026-12-27".into());
        assert_eq!(pc.check(), behind());
        assert_eq!(pc.check(), behind());
    }

    #[test]
    fn a_change_made_elsewhere_drops_it_for_good() {
        let changes: [fn(&mut AppEntry); 4] = [
            |app| app.installed_version_raw = Some("1.1".into()),
            |app| app.installed_at = Some("2026-12-25".into()),
            |app| app.github.as_mut().unwrap().full_name = "other/demo".into(),
            // 같은 태그의 파일을 바꿔 올림
            |app| app.release = Some(release("v1.3", "f")),
        ];
        for change in changes {
            let mut pc = Pc::new(vec![record("2026-12-20T03:00:00Z", |_| {})]);
            assert_eq!(pc.check(), current());
            let before = pc.app.clone();
            change(&mut pc.app);
            // 설정만 바꾸고 다시 읽기 전에도 최신으로 표시하지 않는다.
            assert_eq!(pc.judge().0, AppStatus::Outdated);
            assert_eq!(pc.check().0, AppStatus::Outdated);
            // 값이 되돌아와도 같은 기록에서 되살아나지 않는다.
            pc.app = before;
            assert_eq!(pc.check(), behind());
        }
        let mut pc = Pc::new(vec![record("2026-12-20T03:00:00Z", |_| {})]);
        assert_eq!(pc.check(), current());
        pc.history.insert(0, record("2026-12-20T05:00:00Z", |r| r["outcome"] = json!("uninstalled")));
        assert_eq!(pc.check(), behind());
    }

    #[test]
    fn it_is_not_trusted_but_kept_while_the_release_cannot_be_read() {
        let mut pc = Pc::new(vec![record("2026-12-20T03:00:00Z", |_| {})]);
        assert_eq!(pc.check(), current());
        let read = pc.app.release.take();
        assert_eq!(pc.check().0, AppStatus::NeedsCheck);
        pc.app.release = read.clone();
        pc.app.release.as_mut().unwrap().assets[0].digest = None;
        assert_eq!(pc.check(), behind());
        pc.app.release = read;
        assert_eq!(pc.check(), current());
    }

    #[test]
    fn unconfirmed_records_change_nothing() {
        let edits: [fn(&mut Value); 11] = [
            // 종료 코드가 0이지만 설치된 흔적이 없음
            |r| r["install_sign"] = json!("not_found"),
            |r| r["install_sign"] = Value::Null,
            |r| r["exit_code"] = json!(1),
            |r| r["exit_code"] = Value::Null,
            |r| r["method"] = json!("winget"),
            |r| r["version_after"] = json!("1.1"),
            |r| r["target_version"] = json!("v1.2.5"),
            |r| r["sha256"] = json!("e".repeat(64)),
            |r| r["artifact_name"] = json!("flect-portable.zip"),
            // 버전이 다르다는 것만 확인된 결과
            |r| r["message_i18n"] = json!({ "code": "result_version_not_confirmed", "params": {} }),
            // 그 뒤에 다른 방법으로 다시 설치함
            |r| r["timestamp"] = json!("2026-12-18T03:00:00Z"),
        ];
        for (i, edit) in edits.into_iter().enumerate() {
            assert_eq!(Pc::new(vec![record("2026-12-20T03:00:00Z", edit)]).check(), behind(), "{i}");
        }
        // 확인된 설치 뒤에 취소했거나 실패해 그대로인 기록은 무시하고, 상태가 바뀐 기록은 무시하지 않는다.
        for (outcome, state, expected) in [
            ("user_cancelled", Value::Null, current()),
            ("failed", json!("kept"), current()),
            ("failed", json!("changed"), behind()),
            ("needs_verification", json!("unknown"), behind()),
        ] {
            let later = record("2026-12-20T04:00:00Z", |r| {
                r["outcome"] = json!(outcome);
                r["install_state"] = state.clone();
                r["exit_code"] = json!(1);
                r["message_i18n"] = Value::Null;
            });
            assert_eq!(Pc::new(vec![later, record("2026-12-20T03:00:00Z", |_| {})]).check(), expected, "{outcome} {state}");
        }
    }

    /// 종료 코드만 보고 저장하던 버전이 남긴 값은 설치된 흔적을 지금도 확인할 수 있을 때만 이어 쓴다.
    #[test]
    fn what_was_stored_without_a_sign_is_judged_again() {
        for (written_at, expected) in [
            (Some("2026-12-20T02:55:00Z"), current()),
            // 기록보다 한참 전이나 뒤에 썼으면 그 실행이 쓴 것이 아니다.
            (Some("2026-12-20T02:00:00Z"), behind()),
            (Some("2026-12-20T03:00:01Z"), behind()),
            (None, behind()),
        ] {
            let mut pc = Pc::new(vec![record("2026-12-20T03:00:00Z", |r| r["install_sign"] = Value::Null)]);
            pc.written_at = Some("2026-12-20T03:00:00Z");
            assert_eq!(pc.check(), current());
            let path = pc.dir.path().join("installed-releases.json");
            let mut stored: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
            stored["entries"].as_object_mut().unwrap().values_mut().for_each(|e| {
                e["release"].as_object_mut().unwrap().remove("install_sign");
            });
            fs::write(&path, stored.to_string()).unwrap();
            // 목록을 다시 읽기 전에도 최신으로 표시하지 않는다.
            pc.app.installed_release.as_mut().unwrap().install_sign = None;
            assert_eq!(pc.judge(), behind());
            pc.written_at = written_at;
            assert_eq!((pc.check(), pc.check()), (expected.clone(), expected), "{written_at:?}");
        }
    }

    #[test]
    fn a_dropped_release_stays_dropped_when_the_clock_goes_back() {
        // 시계가 하루 빠를 때 설치하고 확인한 뒤, 시계를 맞췄다.
        let mut pc = Pc::new(vec![record("2026-12-28T00:00:00Z", |_| {})]);
        assert_eq!(pc.check(), current());
        let before = pc.app.clone();
        pc.app.installed_version_raw = Some("1.1".into());
        assert_eq!(pc.check().0, AppStatus::Outdated);
        pc.app = before;
        assert_eq!(pc.check(), behind());
    }

    #[test]
    fn a_failed_update_that_removed_the_app_drops_it() {
        let mut pc = Pc::new(vec![record("2026-12-20T03:00:00Z", |_| {})]);
        assert_eq!(pc.check(), current());
        // 업데이트하다 프로그램이 없어진 뒤, 같은 날 1.2를 직접 다시 설치했다.
        pc.history.insert(0, record("2026-12-20T05:00:00Z", |r| {
            r["outcome"] = json!("failed");
            r["install_state"] = json!("removed");
            r["exit_code"] = json!(1);
        }));
        assert_eq!(pc.check(), behind());
    }

    #[test]
    fn install_dates_are_compared_in_the_pcs_time_zone() {
        let zone = hours(9);
        // UTC로는 전날인 시각(이 시간대의 0시 30분)에 설치한 기록
        assert!(installed_by(Some("2026-12-20"), "2026-12-19T15:30:00Z", &zone));
        assert!(!installed_by(Some("2026-12-20"), "2026-12-19T14:30:00Z", &zone));
        assert!(installed_by(None, "2026-12-20T03:00:00Z", &zone));
    }

    /// 같은 기록도 PC의 시간대에 따라 날짜가 다르다. GitHub의 Windows ARM64 실행기처럼 UTC보다 늦은 곳을 함께 확인한다.
    #[test]
    fn a_record_counts_on_the_date_it_has_in_the_pcs_time_zone() {
        for (east, at, installed_at, expected) in [
            (-8, "2026-12-20T03:00:00Z", "2026-12-20", behind()),
            (-8, "2026-12-20T03:00:00Z", "2026-12-19", current()),
            (0, "2026-12-20T03:00:00Z", "2026-12-20", current()),
            (9, "2026-12-20T03:00:00Z", "2026-12-20", current()),
            (0, "2026-12-20T11:00:00Z", "2026-12-21", behind()),
            (14, "2026-12-20T11:00:00Z", "2026-12-21", current()),
        ] {
            let mut pc = Pc::new(vec![record(at, |_| {})]);
            pc.zone = hours(east);
            pc.app.installed_at = Some(installed_at.into());
            assert_eq!(pc.check(), expected, "UTC{east:+} {at} {installed_at}");
        }
    }

    #[test]
    fn follows_the_app_when_its_key_changes() {
        let mut pc = Pc::new(vec![record("2026-12-20T03:00:00Z", |_| {})]);
        assert_eq!(pc.check(), current());
        let moves = vec![(pc.app.canonical_key.clone(), "reg:renamed".to_string())];
        InstalledReleaseStore::new(pc.dir.path().join("installed-releases.json")).move_keys(&moves).unwrap();
        pc.app.canonical_key = "reg:renamed".into();
        pc.history.clear();
        assert_eq!(pc.check(), current());
    }
}
