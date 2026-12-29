//! @file stored_backups.rs
//! @brief 보관한 백업의 목록 · 용량 · 삭제 · 한도 미리 보기와, 보관하지 않는 설정에서 만든 백업의 정리

use crate::message::Message;
use crate::model::{AppConfig, AppEntry, SCHEMA_VERSION};
use crate::state::{AppPaths, InventoryStore};
use crate::update::RunLock;
use crate::update::backup::{self, BackupRecord, HistoryRecord, REMOVING};
use crate::update::runner::{UpdateMethod, choose_update_method};
use crate::version::{self, VersionCompare};
use crate::{Result, load_config, paths};
use chrono::{DateTime, Utc};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

/// 화면과 CLI에 보여 주는 백업 하나
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StoredBackup {
    pub backup_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app_id: Option<String>,
    pub app_name: String,
    /// 되돌리면 돌아갈 버전
    pub version: Option<String>,
    pub created_at: Option<String>,
    pub size_bytes: u64,
    /// 아직 되돌리는 데 쓰지 않은 백업
    pub restorable: bool,
    /// 복사하거나 지우다가 멈춰 남은 파일. 되돌리는 데 쓸 수 없다.
    pub leftover: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BackupList {
    pub schema_version: &'static str,
    pub total_bytes: u64,
    pub keep_backups: bool,
    pub max_count: usize,
    pub max_mb: u64,
    /// 프로그램마다 최신 백업은 남기므로, 정리해도 한도를 넘음
    pub over_limit: bool,
    /// 큰 것부터
    pub backups: Vec<StoredBackup>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FailedRemoval {
    pub backup_id: String,
    pub app_name: String,
    pub message: String,
    pub message_i18n: Message,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct RemovedBackups {
    pub removed: Vec<StoredBackup>,
    pub failed: Vec<FailedRemoval>,
}

struct Found {
    dir: PathBuf,
    record: Option<BackupRecord>,
    shown: StoredBackup,
}

/// 다른 곳을 가리키는 폴더(링크, 정션)는 백업으로 보지 않는다.
fn folders_in(dir: &Path) -> Vec<PathBuf> {
    let entries = fs::read_dir(dir).into_iter().flatten().flatten();
    entries.map(|e| e.path()).filter(|p| fs::symlink_metadata(p).is_ok_and(|m| m.is_dir())).collect()
}

fn folder_name(dir: &Path) -> String {
    dir.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// 기록이 없는 폴더는 만든 시각을 쓴다. 파일 시스템이 알려 주지 않으면 마지막으로 바뀐 시각이다.
fn folder_date(dir: &Path) -> Option<String> {
    let meta = fs::metadata(dir).ok()?;
    let made = meta.created().or_else(|_| meta.modified()).ok()?;
    Some(DateTime::<Utc>::from(made).to_rfc3339())
}

fn installed_apps(paths: &AppPaths) -> Vec<AppEntry> {
    InventoryStore::new(paths.inventory_path()).load().ok().flatten().map(|s| s.apps).unwrap_or_default()
}

/// 화면과 CLI에 보여 줄 백업. npm · uv · flatpak · snap은 버전만 적어 두고 파일을 복사하지 않으므로 넣지 않는다.
fn find_all(paths: &AppPaths) -> Vec<Found> {
    let copied = |r: &BackupRecord| r.reinstall.is_none() && r.system_revert.is_none();
    let found = read_all(&paths.backups_dir(), &installed_apps(paths));
    found.into_iter().filter(|f| f.record.as_ref().is_none_or(copied)).collect()
}

fn read_all(root: &Path, apps: &[AppEntry]) -> Vec<Found> {
    folders_in(root)
        .into_iter()
        .flat_map(|app_dir| {
            let owner = folder_name(&app_dir);
            let internal = owner.starts_with('_');
            let app = apps.iter().find(|a| backup::sanitize_path_segment(&a.id) == owner);
            folders_in(&app_dir)
                .into_iter()
                .map(|dir| {
                    let record = backup::read_backup_meta(&dir).filter(|_| !internal);
                    let shown = match &record {
                        Some(r) => StoredBackup {
                            backup_id: r.backup_id.clone(),
                            app_id: Some(r.app_id.clone()),
                            app_name: r.app_name.clone(),
                            version: r.from_version.as_deref().map(version::display_version),
                            created_at: Some(r.created_at.clone()),
                            size_bytes: r.size_bytes,
                            restorable: r.is_active(),
                            leftover: !r.is_complete(),
                        },
                        None => StoredBackup {
                            backup_id: folder_name(&dir),
                            app_id: app.map(|a| a.id.clone()),
                            app_name: app.map_or_else(|| folder_name(&dir), |a| a.name.clone()),
                            version: None,
                            created_at: folder_date(&dir),
                            size_bytes: backup::folder_size(&dir).unwrap_or(0),
                            restorable: false,
                            leftover: true,
                        },
                    };
                    Found { dir, record, shown }
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

fn largest_first(mut backups: Vec<StoredBackup>) -> Vec<StoredBackup> {
    backups.sort_by(|a, b| b.size_bytes.cmp(&a.size_bytes).then_with(|| b.created_at.cmp(&a.created_at)));
    backups
}

pub fn list_stored(paths: &AppPaths, config: &AppConfig) -> BackupList {
    let backups = largest_first(find_all(paths).into_iter().map(|f| f.shown).collect());
    let plan = backup::plan_prune(&paths.backups_dir(), config.backup_max_count, config.backup_max_mb).unwrap_or_default();
    BackupList {
        schema_version: SCHEMA_VERSION,
        total_bytes: backups.iter().map(|b| b.size_bytes).sum(),
        keep_backups: config.keep_backups,
        max_count: config.backup_max_count,
        max_mb: config.backup_max_mb,
        over_limit: plan.remaining_bytes > config.backup_max_mb.saturating_mul(1024 * 1024),
        backups,
    }
}

/// 한도를 바꾸면 지워질 백업. 실제로 지우지는 않는다.
pub fn preview_limits(paths: &AppPaths, max_count: usize, max_mb: u64) -> Vec<StoredBackup> {
    let plan = backup::plan_prune(&paths.backups_dir(), max_count, max_mb).unwrap_or_default();
    let dirs: HashSet<_> = plan.remove.into_iter().map(|(dir, _)| dir).collect();
    largest_first(find_all(paths).into_iter().filter(|f| dirs.contains(&f.dir)).map(|f| f.shown).collect())
}

/// 이 백업들을 지우면 더는 되돌릴 수 없는 프로그램의 이름
pub fn left_without_backup(list: &[StoredBackup], ids: &[String]) -> Vec<String> {
    let mut apps: BTreeMap<&str, (&str, bool)> = BTreeMap::new();
    for b in list.iter().filter(|b| b.restorable) {
        let Some(app_id) = &b.app_id else { continue };
        let all_removed = &mut apps.entry(app_id).or_insert((&b.app_name, true)).1;
        *all_removed &= ids.contains(&b.backup_id);
    }
    apps.into_values().filter(|(_, all_removed)| *all_removed).map(|(name, _)| name.to_string()).collect()
}

/// 목록에 있는 백업만 지운다. 목록을 읽은 뒤에 이미 지워진 백업은 지운 것으로 보고 넘어간다.
/// 업데이트나 되돌리기가 백업을 쓰는 중에 지우지 않도록 실행 잠금을 쥔 채로만 부를 수 있다.
pub fn remove_stored(_lock: &RunLock, paths: &AppPaths, ids: &[String]) -> RemovedBackups {
    remove_found(&paths.backups_dir(), find_all(paths), |f| ids.contains(&f.shown.backup_id))
}

/// 한도를 넘는 오래된 백업을 지운다. 지운 백업의 수를 돌려준다.
pub fn prune(backups_dir: &Path, max_count_per_app: usize, max_total_mb: u64) -> Result<usize> {
    let dirs: HashSet<_> = backup::plan_prune(backups_dir, max_count_per_app, max_total_mb)?.remove.into_iter().map(|(dir, _)| dir).collect();
    if dirs.is_empty() {
        return Ok(0);
    }
    Ok(remove_found(backups_dir, read_all(backups_dir, &[]), |f| dirs.contains(&f.dir)).removed.len())
}

/// 최신 백업부터 지운다. 바꾼 파일의 목록은 그때 남아 있는 바로 이전 백업이 받는다.
/// 하나를 지우지 못하면 같은 프로그램의 더 오래된 백업도 남긴다. 어디에서 멈춰도 남은 백업으로 모두 되돌릴 수 있다.
fn remove_found(root: &Path, mut found: Vec<Found>, remove: impl Fn(&Found) -> bool) -> RemovedBackups {
    found.sort_by(|a, b| b.shown.created_at.cmp(&a.shown.created_at));
    let mut out = RemovedBackups::default();
    let mut stopped: HashMap<String, Message> = HashMap::new();
    while let Some(index) = found.iter().position(&remove) {
        let target = found.remove(index);
        let chain = target.record.as_ref().filter(|r| r.is_active()).map(|r| r.app_id.clone());
        let done = match chain.as_ref().and_then(|app_id| stopped.get(app_id)) {
            Some(reason) => Err(reason.clone()),
            None => remove_one(root, &target.dir, target.record.as_ref(), &mut found).map_err(|e| e.message()),
        };
        match done {
            Ok(()) => out.removed.push(target.shown),
            Err(message_i18n) => {
                stopped.extend(chain.map(|app_id| (app_id, message_i18n.clone())));
                out.failed.push(FailedRemoval {
                    backup_id: target.shown.backup_id,
                    app_name: target.shown.app_name,
                    message: message_i18n.to_string(),
                    message_i18n,
                });
            }
        }
    }
    out
}

/// 옮긴 뒤 목록을 넘기고 지운다. 옮기지 못하면 다른 백업의 기록도 바꾸지 않고, 옮긴 뒤에 꺼지면 [`sweep`]이 이어서 끝낸다.
fn remove_one(root: &Path, dir: &Path, record: Option<&BackupRecord>, kept: &mut [Found]) -> Result<()> {
    let moved = backup::move_out(root, dir)?;
    if let Some(record) = record
        && let Err(e) = hand_over(record, kept)
    {
        let home = root.join(backup::sanitize_path_segment(&record.app_id));
        fs::create_dir_all(&home)?;
        fs::rename(&moved, home.join(folder_name(&moved)))?;
        return Err(e);
    }
    if dir != moved {
        // 다른 백업이 남아 있으면 지워지지 않는다.
        let _ = dir.parent().map(fs::remove_dir);
    }
    backup::delete_moved(root, &moved)
}

/// 최신 백업만 지우고 이전 백업을 남기면, 그 사이에 바뀐 파일이 되돌린 뒤에도 새 버전으로 남아 섞인다.
/// 백업에는 폴더 전체가 들어 있으므로, 바꾼 파일의 목록만 바로 이전 백업에 합치면 그 백업 하나로 되돌릴 수 있다.
fn hand_over(newer: &BackupRecord, kept: &mut [Found]) -> Result<()> {
    if !newer.is_active() {
        return Ok(());
    }
    let older = kept.iter_mut().filter_map(|f| f.record.as_mut()).filter(|r| {
        r.app_id == newer.app_id
            && r.is_active()
            && r.created_at < newer.created_at
            && r.is_single_file == newer.is_single_file
            && paths::key(&r.target_path) == paths::key(&newer.target_path)
    });
    let Some(older) = older.max_by(|a, b| a.created_at.cmp(&b.created_at)) else { return Ok(()) };
    let known: HashSet<String> = older.overwritten_files.iter().chain(&older.added_files).map(|f| file_key(f)).collect();
    let payload = PathBuf::from(&older.payload_dir);
    let changed = |files: &[String]| files.iter().filter(|f| !known.contains(&file_key(f))).cloned().partition::<Vec<_>, _>(|f| payload.join(f).symlink_metadata().is_ok());
    let (overwritten, _) = changed(&newer.overwritten_files);
    // 이전 백업에 있는데 새로 추가된 파일은 그 사이에 사용자가 지웠던 파일이다.
    let (restored, added) = changed(&newer.added_files);
    if overwritten.is_empty() && restored.is_empty() && added.is_empty() {
        return Ok(());
    }
    older.overwritten_files.extend(overwritten.into_iter().chain(restored));
    older.added_files.extend(added);
    backup::save_backup_meta(older)
}

fn file_key(relative: &str) -> String {
    if cfg!(windows) { relative.to_lowercase() } else { relative.to_string() }
}

/// 업데이트를 확인한 뒤 그 실행이 만든 백업을 지운다. 지우지 못하면 다음 실행 때 [`sweep`]이 다시 지운다.
pub(crate) fn discard(paths: &AppPaths, record: &BackupRecord) {
    remove_found(&paths.backups_dir(), find_all(paths), |f| f.shown.backup_id == record.backup_id);
}

/// 앞선 실행에서 지우지 못한 백업을 지운다. 새 버전이 설치된 것을 확인하지 못한 백업과 사용자가 보관한 백업은 두고,
/// 아직 백업을 쓰는 실행이 없을 때만 부른다.
pub(crate) fn sweep(_lock: &RunLock, paths: &AppPaths) {
    let root = paths.backups_dir();
    let mut found = find_all(paths);
    for dir in folders_in(&root.join(REMOVING)) {
        // 기록이 남아 있으면 바꾼 파일의 목록을 넘기기 전에 꺼진 것이다.
        let _ = remove_one(&root, &dir, backup::read_backup_meta(&dir).as_ref(), &mut found);
    }
    if found.iter().all(|f| f.record.as_ref().is_none_or(|r| r.delete_after.is_none())) {
        return;
    }
    let apps = installed_apps(paths);
    remove_found(&root, found, |f| {
        let Some((record, target)) = f.record.as_ref().and_then(|r| Some((r, r.delete_after.as_ref()?))) else { return false };
        let installed = apps.iter().find(|a| a.id == record.app_id).and_then(|a| a.installed_version_raw.as_deref());
        // 이전 버전으로 바꾸면 바꾸기 전의 버전도 목표보다 높다. 목록의 버전이 그대로이면 바뀐 것을 아직 확인하지 못한 것이다.
        let is_unconfirmed = |v: &str| {
            record.from_version.as_deref().is_some_and(|from| {
                !matches!(version::compare_versions(from, target), VersionCompare::Equal | VersionCompare::Older)
                    && (from == v || version::compare_versions(from, v) == VersionCompare::Equal)
            })
        };
        installed.is_some_and(|v| matches!(version::compare_versions(v, target), VersionCompare::Equal | VersionCompare::Newer) && !is_unconfirmed(v))
    });
}

/// 업데이트하면 만들 백업의 크기. 파일을 바꾸는 무설치 프로그램만 해당한다.
pub fn estimate_backup_bytes(app: &AppEntry) -> Option<u64> {
    if !matches!(choose_update_method(app), Ok(UpdateMethod::GithubPortable)) {
        return None;
    }
    let target = Path::new(app.install_location.as_deref().or(app.executable_path.as_deref())?);
    let meta = fs::metadata(target).ok()?;
    if meta.is_file() { Some(meta.len()) } else { backup::folder_size(target).ok() }
}

/// 되돌릴 수 있는 백업. 백업을 보관하지 않으면 되돌리기도 제공하지 않는다.
pub fn restorable_by_app(paths: &AppPaths) -> HashMap<String, Vec<BackupRecord>> {
    let keeps = load_config(paths).unwrap_or_default().keep_backups;
    installed_apps(paths)
        .into_iter()
        .filter(|_| keeps)
        .filter_map(|a| {
            let backups = backup::list_active_backups_for_app(&paths.backups_dir(), &a.id);
            (!backups.is_empty()).then_some((a.id, backups))
        })
        .collect()
}

/// 백업이 지워졌거나 이미 쓴 기록은 되돌릴 수 없는 것으로 바꾼다.
pub fn drop_missing_rollbacks(paths: &AppPaths, entries: &mut [HistoryRecord]) {
    let keeps = load_config(paths).unwrap_or_default().keep_backups;
    let mut active: HashMap<String, HashSet<String>> = HashMap::new();
    for entry in entries.iter_mut().filter(|e| e.can_rollback) {
        let ids = active.entry(entry.app_id.clone()).or_insert_with(|| {
            backup::list_active_backups_for_app(&paths.backups_dir(), &entry.app_id).into_iter().map(|b| b.backup_id).collect()
        });
        entry.can_rollback = keeps && entry.backup_id.as_ref().is_some_and(|id| ids.contains(id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{InventorySnapshot, SourceKind};
    use crate::state::write_json_atomic;
    use crate::status::tests::base_app;
    use crate::PatchCrabError;
    use crate::update::backup::tests::finishes_within;
    use crate::update::rollback_app;

    struct Pc {
        dir: tempfile::TempDir,
        paths: AppPaths,
    }

    impl Pc {
        /// 무설치 프로그램 하나가 `app` 폴더에 있는 PC
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let paths = AppPaths::from_root(dir.path().join("data"));
            let pc = Self { dir, paths };
            fs::create_dir_all(pc.folder()).unwrap();
            let mut app = base_app(Some("1.0"));
            app.sources = vec![SourceKind::Portable];
            app.install_location = Some(pc.folder().to_string_lossy().into_owned());
            pc.save_app(app);
            pc
        }

        fn folder(&self) -> PathBuf {
            self.dir.path().join("app")
        }

        fn save_app(&self, app: AppEntry) {
            InventoryStore::new(self.paths.inventory_path())
                .save(&InventorySnapshot { apps: vec![app], ..serde_json::from_value(serde_json::json!({
                    "schema_version": SCHEMA_VERSION, "scanned_at": "2026-12-27T00:00:00Z", "checked_at": null, "winget_error": null,
                    "min_release_age_days": 3, "apps": [], "warnings": []
                })).unwrap() })
                .unwrap();
        }

        fn write(&self, files: &[(&str, &str)]) {
            for (name, text) in files {
                let path = self.folder().join(name);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, text).unwrap();
            }
        }

        /// 백업한 뒤 받은 파일로 바꾼다. 백업 이름에는 시각이 들어가므로 겹치지 않게 조금 기다린다.
        fn update(&self, from: &str, files: &[(&str, &str)]) -> String {
            let stage = tempfile::tempdir().unwrap();
            for (name, text) in files {
                fs::write(stage.path().join(name), text).unwrap();
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
            let mut record =
                backup::create_portable_backup("demo-12345678", "Demo", Some(from), &self.folder(), &self.paths.backups_dir()).unwrap();
            backup::apply_portable_overlay(stage.path(), &self.folder(), &mut record, None).unwrap();
            record.backup_id
        }

        fn files(&self) -> BTreeMap<String, String> {
            let entries = fs::read_dir(self.folder()).unwrap().map(|e| e.unwrap().path());
            entries.map(|p| (folder_name(&p), fs::read_to_string(&p).unwrap())).collect()
        }

        fn list(&self) -> BackupList {
            list_stored(&self.paths, &load_config(&self.paths).unwrap())
        }

        fn remove(&self, ids: &[&str]) -> RemovedBackups {
            let ids: Vec<String> = ids.iter().map(|id| id.to_string()).collect();
            remove_stored(&RunLock::hold(&self.paths).unwrap(), &self.paths, &ids)
        }

        /// 시험용 크기를 적는다.
        fn resize(&self, id: &str, megabytes: u64) {
            let mut record = backup::list_backups_for_app(&self.paths.backups_dir(), "demo-12345678").into_iter().find(|b| b.backup_id == id).unwrap();
            record.size_bytes = megabytes * 1024 * 1024;
            backup::save_backup_meta(&record).unwrap();
        }
    }

    fn texts(files: &[(&str, &str)]) -> BTreeMap<String, String> {
        files.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }

    #[test]
    fn an_older_backup_restores_everything_after_the_newest_is_deleted() {
        let pc = Pc::new();
        let first = [("app.dll", "1"), ("same.dll", "1"), ("late.dll", "1"), ("gone.dll", "1")];
        pc.write(&first);
        let a = pc.update("1.0", &[("app.dll", "2"), ("same.dll", "2"), ("two.dll", "2")]);
        let b = pc.update("2.0", &[("app.dll", "3"), ("late.dll", "3"), ("two.dll", "3"), ("three.dll", "3")]);
        fs::remove_file(pc.folder().join("gone.dll")).unwrap();
        let c = pc.update("3.0", &[("gone.dll", "4"), ("four.dll", "4")]);
        pc.write(&[("mine.txt", "user")]);

        // 가운데와 최신을 지우고 가장 오래된 백업만 남긴다.
        let done = pc.remove(&[&c, &b]);
        assert_eq!((done.removed.len(), done.failed.len()), (2, 0));
        assert_eq!(pc.list().backups.iter().map(|b| &b.backup_id).collect::<Vec<_>>(), [&a]);
        rollback_app(&pc.paths, "demo-12345678", None).unwrap();
        assert_eq!(pc.files(), texts(&[&first[..], &[("mine.txt", "user")]].concat()));
    }

    #[test]
    fn deleting_an_older_backup_leaves_the_newest_as_it_was() {
        let pc = Pc::new();
        pc.write(&[("app.dll", "1")]);
        let a = pc.update("1.0", &[("app.dll", "2"), ("two.dll", "2")]);
        pc.update("2.0", &[("app.dll", "3")]);
        pc.remove(&[&a]);
        rollback_app(&pc.paths, "demo-12345678", None).unwrap();
        assert_eq!(pc.files(), texts(&[("app.dll", "2"), ("two.dll", "2")]));
        // 되돌리는 데 쓴 백업은 목록에 남지만 다시 쓸 수 없다.
        let list = pc.list();
        assert_eq!((list.backups.len(), list.backups[0].restorable), (1, false));
        assert_eq!(left_without_backup(&list.backups, &[list.backups[0].backup_id.clone()]), Vec::<String>::new());
    }

    #[test]
    fn lists_the_largest_first_and_names_apps_left_without_a_backup() {
        let pc = Pc::new();
        pc.write(&[("app.dll", "1")]);
        let a = pc.update("v1.0", &[("app.dll", "2")]);
        let b = pc.update("2.0", &[("app.dll", "3")]);
        pc.resize(&a, 300);
        pc.resize(&b, 20);
        // 복사하다가 멈춘 폴더도 용량에 넣는다.
        let half = pc.paths.backups_dir().join("demo-12345678").join("bk-half").join("payload");
        fs::create_dir_all(&half).unwrap();
        fs::write(half.join("x"), vec![0; 1000]).unwrap();
        // npm 도구처럼 파일을 복사하지 않은 기록은 넣지 않는다.
        let tool = pc.paths.backups_dir().join("tool").join("bk-tool");
        let mut record = backup::list_backups_for_app(&pc.paths.backups_dir(), "demo-12345678").remove(0);
        record.reinstall = Some(serde_json::from_value(serde_json::json!({ "manager": "npm", "name": "x", "version": "1", "updated_to": "2" })).unwrap());
        write_json_atomic(&tool.join("meta.json"), &record).unwrap();

        let list = pc.list();
        let shown: Vec<_> = list.backups.iter().map(|b| (b.backup_id.as_str(), b.app_name.as_str(), b.version.as_deref(), b.leftover)).collect();
        assert_eq!(shown, [(a.as_str(), "Demo", Some("1.0"), false), (b.as_str(), "Demo", Some("2.0"), false), ("bk-half", "Demo", None, true)]);
        assert_eq!(list.total_bytes, 320 * 1024 * 1024 + 1000);
        assert_eq!(left_without_backup(&list.backups, std::slice::from_ref(&b)), Vec::<String>::new());
        assert_eq!(left_without_backup(&list.backups, &[a, b]), ["Demo"]);
        pc.remove(&["bk-half"]);
        assert_eq!(pc.list().backups.len(), 2);
    }

    #[test]
    fn the_preview_names_exactly_what_a_lower_limit_deletes() {
        let pc = Pc::new();
        pc.write(&[("app.dll", "1")]);
        let ids: Vec<_> = (1..=4).map(|n| pc.update(&format!("{n}.0"), &[("app.dll", &n.to_string())])).collect();
        ids.iter().for_each(|id| pc.resize(id, 100));
        let names = |list: Vec<StoredBackup>| list.into_iter().map(|b| b.backup_id).collect::<HashSet<_>>();
        assert_eq!(names(preview_limits(&pc.paths, 20, 1024)), HashSet::new());
        for (count, megabytes, expected) in [(2, 1024, &ids[..2]), (20, 250, &ids[..2]), (20, 64, &ids[..3])] {
            let preview = names(preview_limits(&pc.paths, count, megabytes));
            assert_eq!(preview, expected.iter().cloned().collect(), "{count} {megabytes}");
        }
        let left = |pc: &Pc| names(pc.list().backups);
        let preview = names(preview_limits(&pc.paths, 20, 64));
        let before = left(&pc);
        prune(&pc.paths.backups_dir(), 20, 64).unwrap();
        assert_eq!(before.difference(&left(&pc)).cloned().collect::<HashSet<_>>(), preview);
        // 최신 백업 하나가 한도보다 크다.
        let config = AppConfig { backup_max_mb: 64, ..Default::default() };
        assert!(list_stored(&pc.paths, &config).over_limit);
        assert!(!pc.list().over_limit);
    }

    #[test]
    fn unknown_ids_and_paths_delete_nothing() {
        let pc = Pc::new();
        pc.write(&[("app.dll", "1")]);
        pc.update("1.0", &[("app.dll", "2")]);
        for id in ["bk-none", "..", "../../app", ".", "demo-12345678", ""] {
            assert_eq!(pc.remove(&[id]), RemovedBackups::default(), "{id}");
        }
        assert_eq!((pc.list().backups.len(), pc.files().len()), (1, 1));
    }

    #[cfg(windows)]
    fn link_folder(link: &Path, target: &Path) {
        // 정션은 관리자 권한 없이 만들 수 있다.
        let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(link).arg(target).output().unwrap();
        assert!(made.status.success());
    }

    #[cfg(not(windows))]
    fn link_folder(link: &Path, target: &Path) {
        std::os::unix::fs::symlink(target, link).unwrap();
    }

    #[test]
    fn links_are_never_followed_when_deleting() {
        let pc = Pc::new();
        pc.write(&[("app.dll", "1")]);
        let a = pc.update("1.0", &[("app.dll", "2")]);
        let outside = pc.dir.path().join("outside");
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("keep.txt"), "keep").unwrap();
        let app_dir = pc.paths.backups_dir().join("demo-12345678");
        let root = fs::canonicalize(pc.paths.backups_dir()).unwrap();

        // 백업 자리에 있는 링크는 밖을 가리키든 다른 백업을 가리키든 목록에 없고 지울 수도 없다.
        for (name, target) in [("bk-outside", outside.clone()), ("bk-other", app_dir.join(&a))] {
            link_folder(&app_dir.join(name), &target);
            assert_eq!(pc.remove(&[name]), RemovedBackups::default());
            assert!(backup::remove_dir_inside_root(&app_dir.join(name), &root).is_err());
        }
        link_folder(&pc.paths.backups_dir().join("linked-app"), &app_dir);
        assert_eq!(pc.list().backups.len(), 1);
        prune(&pc.paths.backups_dir(), 1, 64).unwrap();
        assert_eq!(pc.list().backups.len(), 1);

        // 백업 안에 있는 링크는 링크만 지운다.
        link_folder(&app_dir.join(&a).join("payload").join("linked"), &outside);
        assert_eq!(pc.remove(&[&a]).removed.len(), 1);
        assert_eq!(fs::read_to_string(outside.join("keep.txt")).unwrap(), "keep");
        assert_eq!(pc.list().backups, []);
    }

    #[cfg(windows)]
    #[test]
    fn a_backup_in_use_is_kept_whole() {
        let pc = Pc::new();
        pc.write(&[("app.dll", "1"), ("b.dll", "1")]);
        let a = pc.update("1.0", &[("app.dll", "2")]);
        let opened = fs::File::open(pc.paths.backups_dir().join("demo-12345678").join(&a).join("payload").join("b.dll")).unwrap();
        let done = pc.remove(&[&a]);
        assert_eq!((done.removed.len(), done.failed.len()), (0, 1));
        drop(opened);
        rollback_app(&pc.paths, "demo-12345678", Some(&a)).unwrap();
        assert_eq!(pc.files(), texts(&[("app.dll", "1"), ("b.dll", "1")]));
    }

    #[test]
    fn temporary_backups_are_deleted_once_the_new_version_is_confirmed() {
        let pc = Pc::new();
        pc.write(&[("app.dll", "1")]);
        let kept = pc.update("0.9", &[("app.dll", "1")]);
        let temporary = pc.update("1.0", &[("app.dll", "2")]);
        let mut record = backup::list_backups_for_app(&pc.paths.backups_dir(), "demo-12345678").remove(0);
        assert_eq!(record.backup_id, temporary);
        record.delete_after = Some("v2.0".into());
        backup::save_backup_meta(&record).unwrap();
        let sweep_now = || {
            sweep(&RunLock::hold(&pc.paths).unwrap(), &pc.paths);
            pc.list().backups.into_iter().map(|b| b.backup_id).collect::<HashSet<_>>()
        };
        // 목록의 버전이 아직 1.0이다.
        assert_eq!(sweep_now(), HashSet::from([kept.clone(), temporary]));
        pc.save_app(base_app(Some("2.0")));
        assert_eq!(sweep_now(), HashSet::from([kept]));
    }

    /// 옮길 자리에 파일이 있으면 그 백업은 지우지 못한다.
    fn block(pc: &Pc, id: &str) -> PathBuf {
        let path = pc.paths.backups_dir().join(REMOVING).join(id);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "").unwrap();
        path
    }

    /// 1.0 → 2.0 → 3.0 → 4.0으로 업데이트한 PC와 그때의 백업 셋
    fn updated_three_times() -> (Pc, [String; 3]) {
        let pc = Pc::new();
        pc.write(&[("app.dll", "1"), ("old.dll", "1")]);
        let a = pc.update("1.0", &[("app.dll", "2"), ("two.dll", "2")]);
        let b = pc.update("2.0", &[("app.dll", "3")]);
        let c = pc.update("3.0", &[("old.dll", "4"), ("four.dll", "4")]);
        (pc, [a, b, c])
    }

    fn records(pc: &Pc) -> Vec<BackupRecord> {
        backup::list_backups_for_app(&pc.paths.backups_dir(), "demo-12345678")
    }

    #[test]
    fn a_backup_that_cannot_be_deleted_can_still_restore_everything() {
        let (pc, [a, b, c]) = updated_three_times();
        let before = records(&pc);
        // 최신 백업을 지우지 못하면 아무 백업의 목록도 바뀌지 않는다.
        let blocked = block(&pc, &c);
        let done = pc.remove(&[&b, &c]);
        assert_eq!((done.removed.len(), done.failed.len()), (0, 2));
        assert_eq!(records(&pc), before);
        fs::remove_file(blocked).unwrap();

        // 최신 백업만 지웠으면 그 목록은 남은 백업 가운데 가장 최신이 받는다.
        block(&pc, &b);
        let done = pc.remove(&[&a, &b, &c]);
        assert_eq!(done.removed.iter().map(|r| &r.backup_id).collect::<Vec<_>>(), [&c]);
        assert_eq!(done.failed.iter().map(|r| &r.backup_id).collect::<Vec<_>>(), [&b, &a]);
        rollback_app(&pc.paths, "demo-12345678", None).unwrap();
        assert_eq!(pc.files(), texts(&[("app.dll", "2"), ("old.dll", "1"), ("two.dll", "2")]));
        rollback_app(&pc.paths, "demo-12345678", None).unwrap();
        assert_eq!(pc.files(), texts(&[("app.dll", "1"), ("old.dll", "1")]));
    }

    #[test]
    fn a_backup_without_a_file_list_is_only_a_leftover() {
        let pc = Pc::new();
        pc.write(&[("app.dll", "1")]);
        let good = pc.update("1.0", &[("app.dll", "2")]);
        std::thread::sleep(std::time::Duration::from_millis(5));
        // 파일을 복사한 직후에 꺼졌다.
        let cut = backup::create_portable_backup("demo-12345678", "Demo", Some("2.0"), &pc.folder(), &pc.paths.backups_dir()).unwrap().backup_id;
        let shown: HashMap<_, _> = pc.list().backups.into_iter().map(|b| (b.backup_id, (b.restorable, b.leftover))).collect();
        assert_eq!(shown, HashMap::from([(good.clone(), (true, false)), (cut.clone(), (false, true))]));
        assert_eq!(restorable_by_app(&pc.paths)["demo-12345678"].iter().map(|b| &b.backup_id).collect::<Vec<_>>(), [&good]);
        assert_eq!(preview_limits(&pc.paths, 1, 64), []);
        prune(&pc.paths.backups_dir(), 1, 64).unwrap();
        assert!(matches!(rollback_app(&pc.paths, "demo-12345678", Some(&cut)), Err(PatchCrabError::InvalidInput(m)) if m.code == crate::message::MessageCode::BackupListMissing));
        assert_eq!(pc.files(), texts(&[("app.dll", "2")]));
        rollback_app(&pc.paths, "demo-12345678", Some(&good)).unwrap();
        assert_eq!(pc.files(), texts(&[("app.dll", "1")]));
    }

    #[test]
    fn a_temporary_backup_never_pushes_out_a_kept_one() {
        let pc = Pc::new();
        pc.write(&[("app.dll", "1")]);
        let kept = pc.update("1.0", &[("app.dll", "2")]);
        pc.resize(&kept, 40);
        let temporary = pc.update("2.0", &[("app.dll", "3")]);
        let mut record = records(&pc).remove(0);
        (record.delete_after, record.size_bytes) = (Some("3.0".into()), 1024 * 1024 * 1024);
        backup::save_backup_meta(&record).unwrap();
        assert_eq!(preview_limits(&pc.paths, 1, 64), []);
        prune(&pc.paths.backups_dir(), 1, 64).unwrap();
        assert!(!list_stored(&pc.paths, &AppConfig { backup_max_count: 1, backup_max_mb: 64, ..Default::default() }).over_limit);
        assert_eq!(pc.list().backups.iter().map(|b| &b.backup_id).collect::<Vec<_>>(), [&temporary, &kept]);
        pc.save_app(base_app(Some("3.0")));
        sweep(&RunLock::hold(&pc.paths).unwrap(), &pc.paths);
        assert_eq!(pc.list().backups.iter().map(|b| &b.backup_id).collect::<Vec<_>>(), [&kept]);
    }

    /// 이전 버전으로 바꾼 백업은 목록의 버전이 바뀐 것을 확인하기 전에는 원래 파일의 하나뿐인 사본일 수 있다.
    #[test]
    fn a_downgrade_backup_waits_until_the_version_really_changed() {
        for (installed, gone) in [(None, false), (Some("3.0"), false), (Some("v3.0.0"), false), (Some("1.9"), false), (Some("2.0"), true), (Some("3.1"), true)] {
            let pc = Pc::new();
            pc.write(&[("app.dll", "3")]);
            let made = pc.update("3.0", &[("app.dll", "2")]);
            let mut record = records(&pc).remove(0);
            record.delete_after = Some("v2.0".into());
            backup::save_backup_meta(&record).unwrap();
            pc.save_app(base_app(installed));
            sweep(&RunLock::hold(&pc.paths).unwrap(), &pc.paths);
            let left: Vec<_> = pc.list().backups.into_iter().map(|b| b.backup_id).collect();
            assert_eq!(left, if gone { vec![] } else { vec![made] }, "{installed:?}");
        }
    }

    #[test]
    fn a_backup_that_is_already_gone_counts_as_deleted() {
        let (pc, [a, b, c]) = updated_three_times();
        let mut record = records(&pc).remove(0);
        record.delete_after = Some("4.0".into());
        backup::save_backup_meta(&record).unwrap();
        pc.save_app(base_app(Some("4.0")));
        sweep(&RunLock::hold(&pc.paths).unwrap(), &pc.paths);
        // 화면에는 지우기 전의 목록이 남아 있었다.
        let done = pc.remove(&[&c, &b]);
        assert_eq!(done.failed, []);
        assert_eq!(pc.list().backups.iter().map(|b| &b.backup_id).collect::<Vec<_>>(), [&a]);
    }

    #[test]
    fn a_limit_never_leaves_a_half_deleted_backup() {
        let (pc, [a, b, _]) = updated_three_times();
        block(&pc, &b);
        let _ = prune(&pc.paths.backups_dir(), 1, 1024);
        // 지우지 못한 백업은 파일이 모두 있고, 그보다 오래된 백업도 지우지 않는다.
        let left: Vec<_> = records(&pc).into_iter().map(|r| r.backup_id).collect();
        assert!(left.contains(&b) && left.contains(&a), "{left:?}");
    }

    /// 백업을 보관한 1.0 → 2.0 뒤에 2.0 → 3.0을 업데이트하다가 어느 단계에서 꺼져도, 남은 백업으로 1.0까지 되돌린다.
    #[test]
    fn an_update_cut_off_at_any_step_can_still_be_undone() {
        for keep in [true, false] {
            let mut steps = 0;
            loop {
                let pc = Pc::new();
                pc.write(&[("app.dll", "1"), ("b.dll", "1")]);
                pc.update("1.0", &[("app.dll", "2"), ("two.dll", "2")]);
                let stage = tempfile::tempdir().unwrap();
                ["app.dll", "b.dll", "three.dll"].iter().for_each(|name| fs::write(stage.path().join(name), "3").unwrap());
                std::thread::sleep(std::time::Duration::from_millis(5));
                let finished = finishes_within(steps, || {
                    // 업데이트를 실행할 때와 같은 순서이다.
                    let root = pc.paths.backups_dir();
                    let mut made = backup::create_portable_backup("demo-12345678", "Demo", Some("2.0"), &pc.folder(), &root).unwrap();
                    backup::apply_portable_overlay(stage.path(), &pc.folder(), &mut made, None).unwrap();
                    if !keep {
                        made.delete_after = Some("3.0".into());
                        backup::save_backup_meta(&made).unwrap();
                        discard(&pc.paths, &made);
                    }
                });
                // 실행 파일만 먼저 바뀌어 목록에는 새 버전으로 읽힌다.
                pc.save_app(AppEntry { sources: vec![SourceKind::Portable], install_location: Some(pc.folder().to_string_lossy().into_owned()), ..base_app(Some("3.0")) });
                sweep(&RunLock::hold(&pc.paths).unwrap(), &pc.paths);
                while !restorable_by_app(&pc.paths).is_empty() {
                    rollback_app(&pc.paths, "demo-12345678", None).unwrap();
                }
                assert_eq!(pc.files(), texts(&[("app.dll", "1"), ("b.dll", "1")]), "keep {keep}, {steps}");
                if finished {
                    break;
                }
                steps += 1;
            }
            assert!(steps >= if keep { 7 } else { 14 }, "keep {keep}, {steps}");
        }
    }

    #[test]
    fn a_deletion_cut_off_at_any_step_can_still_be_undone() {
        for chosen in [&[2][..], &[1, 2], &[1]] {
            let mut steps = 0;
            loop {
                let (pc, ids) = updated_three_times();
                let chosen: Vec<_> = chosen.iter().map(|i| ids[*i].as_str()).collect();
                let finished = finishes_within(steps, || assert_eq!(pc.remove(&chosen).failed, []));
                sweep(&RunLock::hold(&pc.paths).unwrap(), &pc.paths);
                assert!(!pc.list().backups.iter().any(|b| b.leftover), "{chosen:?}, {steps}");
                while !restorable_by_app(&pc.paths).is_empty() {
                    rollback_app(&pc.paths, "demo-12345678", None).unwrap();
                }
                assert_eq!(pc.files(), texts(&[("app.dll", "1"), ("old.dll", "1")]), "{chosen:?}, {steps}");
                if finished {
                    break;
                }
                steps += 1;
            }
            assert!(steps >= 3, "{chosen:?}, {steps}");
        }
    }

    #[test]
    fn missing_folders_and_records_are_not_errors() {
        let pc = Pc::new();
        let mut entries = vec![serde_json::from_value::<HistoryRecord>(serde_json::json!({
            "history_id": "h", "app_id": "demo-12345678", "app_name": "Demo", "timestamp": "2026-12-26T00:00:00Z", "method": "githubportable",
            "from_version": "1.0", "to_version": "2.0", "artifact_name": null, "sha256": null, "outcome": "succeeded", "message": "",
            "next_action": null, "backup_id": "bk-gone", "can_rollback": true
        })).unwrap()];
        for made in [false, true] {
            if made {
                fs::create_dir_all(pc.paths.backups_dir().join("demo-12345678")).unwrap();
            }
            assert_eq!((pc.list().total_bytes, pc.list().backups.len(), pc.list().over_limit), (0, 0, false));
            assert_eq!(preview_limits(&pc.paths, 1, 64), []);
            assert!(restorable_by_app(&pc.paths).is_empty());
            for id in [None, Some("bk-gone")] {
                assert!(matches!(rollback_app(&pc.paths, "demo-12345678", id), Err(PatchCrabError::NotFound(_))));
            }
        }
        drop_missing_rollbacks(&pc.paths, &mut entries);
        assert!(!entries[0].can_rollback);

        // 있는 백업의 기록은 그대로 두고, 보관하지 않도록 바꾸면 되돌리기를 제공하지 않는다.
        pc.write(&[("app.dll", "1")]);
        entries[0].backup_id = Some(pc.update("1.0", &[("app.dll", "2")]));
        entries[0].can_rollback = true;
        drop_missing_rollbacks(&pc.paths, &mut entries);
        assert!(entries[0].can_rollback && restorable_by_app(&pc.paths).len() == 1);
        crate::state::ConfigStore::new(pc.paths.config_path()).save(&AppConfig { keep_backups: false, ..Default::default() }).unwrap();
        drop_missing_rollbacks(&pc.paths, &mut entries);
        assert!(!entries[0].can_rollback && restorable_by_app(&pc.paths).is_empty());
    }
}
