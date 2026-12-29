//! @file state.rs
//! @brief 설정·캐시·인벤토리 경로 결정 및 원자적 JSON 저장소

use crate::github::{
    CachedOwnerProbe, CachedReleaseDigest, CachedReleaseHistory, CachedRepoEntry, CachedSearchEntry,
    REPO_CACHE_FORMAT_VERSION,
};
use crate::model::{AppConfig, InventorySnapshot, SCHEMA_VERSION};
use crate::product::DATA_FOLDER;
use crate::{Result, paths};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct AppPaths {
    pub config_dir: PathBuf,
    /// 지워도 다시 만들 수 있는 파일. Windows에서는 `data_dir`과 같은 폴더이다.
    pub cache_dir: PathBuf,
    /// 백업, 기록, 목록처럼 지우면 되돌릴 수 없는 파일
    pub data_dir: PathBuf,
}

impl AppPaths {
    /// `PATCHCRAB_DATA_DIR`이 있으면 테스트·격리 실행용으로 그 폴더 하나에 모두 저장한다.
    pub fn resolve() -> Self {
        if let Ok(override_dir) = std::env::var("PATCHCRAB_DATA_DIR")
            && !override_dir.trim().is_empty()
        {
            let root = PathBuf::from(override_dir.trim());
            return Self {
                config_dir: root.clone(),
                cache_dir: root.clone(),
                data_dir: root,
            };
        }
        #[cfg(windows)]
        let folder = |name: &str| {
            std::env::var(name).map(PathBuf::from).unwrap_or_else(|_| PathBuf::from(".")).join(DATA_FOLDER)
        };
        #[cfg(windows)]
        let (config_dir, cache_dir, data_dir) = (folder("APPDATA"), folder("LOCALAPPDATA"), folder("LOCALAPPDATA"));
        #[cfg(not(windows))]
        let folder = |name: &str, default: &str| xdg_dir(name, default).unwrap_or_else(|| PathBuf::from(".")).join(DATA_FOLDER);
        #[cfg(not(windows))]
        let (config_dir, cache_dir, data_dir) = (
            folder("XDG_CONFIG_HOME", ".config"),
            folder("XDG_CACHE_HOME", ".cache"),
            folder("XDG_DATA_HOME", ".local/share"),
        );
        Self { config_dir, cache_dir, data_dir }
    }

    pub fn from_root(root: PathBuf) -> Self {
        Self {
            config_dir: root.clone(),
            cache_dir: root.clone(),
            data_dir: root,
        }
    }

    pub fn config_path(&self) -> PathBuf {
        self.config_dir.join("config.json")
    }

    pub fn inventory_path(&self) -> PathBuf {
        self.data_dir.join("inventory.json")
    }

    pub fn cache_path(&self) -> PathBuf {
        self.cache_dir.join("cache.json")
    }

    pub fn icons_dir(&self) -> PathBuf {
        self.cache_dir.join("icons")
    }

    pub fn catalog_path(&self) -> PathBuf {
        self.cache_dir.join("catalog.json")
    }

    pub fn plans_dir(&self) -> PathBuf {
        self.cache_dir.join("plans")
    }

    pub fn backups_dir(&self) -> PathBuf {
        self.data_dir.join("backups")
    }

    pub fn downloads_staging_dir(&self) -> PathBuf {
        self.cache_dir.join("downloads")
    }

    pub fn run_lock_path(&self) -> PathBuf {
        self.data_dir.join("run.lock")
    }

    /// 자체 업데이트를 설치 파일에 넘긴 뒤 다음에 시작할 때 결과를 확인하는 기록
    pub fn self_update_path(&self) -> PathBuf {
        self.run_lock_path().with_file_name("self-update.json")
    }

    /// 주기적 확인의 마지막 실행과 이미 알린 버전
    pub fn background_path(&self) -> PathBuf {
        self.run_lock_path().with_file_name("background.json")
    }

    pub fn history_path(&self) -> PathBuf {
        self.data_dir.join("history.json")
    }

    pub fn portable_versions_path(&self) -> PathBuf {
        self.data_dir.join("portable-versions.json")
    }

    pub fn installed_releases_path(&self) -> PathBuf {
        self.data_dir.join("installed-releases.json")
    }

    pub fn placed_files_dir(&self) -> PathBuf {
        self.data_dir.join("placed-files")
    }

    pub fn security_cache_path(&self) -> PathBuf {
        self.cache_dir.join("security-cache.json")
    }

    pub fn origin_records_path(&self) -> PathBuf {
        self.data_dir.join("origin-records.json")
    }
}

/// XDG 기준 폴더. 환경 변수가 없거나 상대 경로이면 규격대로 홈 폴더의 기본 위치를 쓴다.
#[cfg(not(windows))]
pub(crate) fn xdg_dir(name: &str, default: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| Some(PathBuf::from(std::env::var_os("HOME").filter(|h| !h.is_empty())?).join(default)))
}

/// 실행 파일 경로 비교·저장용 정규화 키를 만든다.
pub fn normalize_exe_path_key(raw: &str) -> String {
    paths::key(raw)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppliedPortableVersion {
    pub canonical_key: String,
    pub executable_path: String,
    pub version: String,
    pub exe_sha256: String,
    pub applied_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PortableVersionsFile {
    schema_version: String,
    #[serde(default)]
    entries: HashMap<String, AppliedPortableVersion>,
}

impl Default for PortableVersionsFile {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION.to_string(),
            entries: HashMap::new(),
        }
    }
}

pub struct PortableVersionStore(PathBuf);

impl PortableVersionStore {
    pub fn new(path: PathBuf) -> Self {
        Self(path)
    }

    pub fn load(&self) -> Result<HashMap<String, AppliedPortableVersion>> {
        if !self.0.exists() {
            return Ok(HashMap::new());
        }
        let text = fs::read_to_string(&self.0)?;
        let parsed: PortableVersionsFile = serde_json::from_str(&text).unwrap_or_default();
        Ok(parsed.entries)
    }

    pub fn get(&self, exe_path: &str) -> Option<AppliedPortableVersion> {
        let key = normalize_exe_path_key(exe_path);
        self.load().ok()?.remove(&key)
    }

    pub fn upsert(&self, entry: AppliedPortableVersion) -> Result<Option<AppliedPortableVersion>> {
        let mut entries = self.load()?;
        let key = normalize_exe_path_key(&entry.executable_path);
        let prev = entries.insert(key, entry);
        let file = PortableVersionsFile {
            schema_version: SCHEMA_VERSION.to_string(),
            entries,
        };
        write_json_atomic(&self.0, &file)?;
        Ok(prev)
    }

    pub fn restore_or_remove(
        &self,
        exe_path: &str,
        previous: Option<AppliedPortableVersion>,
    ) -> Result<()> {
        if !self.0.exists() && previous.is_none() {
            return Ok(());
        }
        let mut entries = self.load()?;
        let key = normalize_exe_path_key(exe_path);
        match previous {
            Some(prev) => {
                entries.insert(key, prev);
            }
            None => {
                entries.remove(&key);
            }
        }
        let file = PortableVersionsFile {
            schema_version: SCHEMA_VERSION.to_string(),
            entries,
        };
        write_json_atomic(&self.0, &file)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CachedWingetDescription {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub fetched_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiCache {
    pub schema_version: String,
    #[serde(default)]
    pub format_version: u32,
    pub repos: HashMap<String, CachedRepoEntry>,
    pub owner_probes: HashMap<String, CachedOwnerProbe>,
    #[serde(default)]
    pub search_queries: HashMap<String, CachedSearchEntry>,
    #[serde(default)]
    pub release_histories: HashMap<String, CachedReleaseHistory>,
    #[serde(default)]
    pub winget_descriptions: HashMap<String, CachedWingetDescription>,
    /// `owner/repo#sha256` → 해시가 같은 릴리스
    #[serde(default)]
    pub release_digests: HashMap<String, CachedReleaseDigest>,
}

impl ApiCache {
    /// 저장해 둔 저장소의 정보를 버려 다음에 GitHub에서 다시 읽게 한다. 이름을 바꾼 저장소는 지금 이름으로도 찾는다.
    pub(crate) fn forget_repo(&mut self, full_name: &str) {
        self.repos.retain(|key, entry| {
            let asked = key.split('#').next().unwrap_or_default();
            !asked.eq_ignore_ascii_case(full_name) && !entry.full_name.eq_ignore_ascii_case(full_name)
        });
    }
}

impl Default for ApiCache {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION.to_string(),
            format_version: REPO_CACHE_FORMAT_VERSION,
            repos: HashMap::new(),
            owner_probes: HashMap::new(),
            search_queries: HashMap::new(),
            release_histories: HashMap::new(),
            winget_descriptions: HashMap::new(),
            release_digests: HashMap::new(),
        }
    }
}

pub struct ConfigStore(PathBuf);

impl ConfigStore {
    pub fn new(path: PathBuf) -> Self {
        Self(path)
    }

    pub fn load(&self) -> Result<AppConfig> {
        if !self.0.exists() {
            return Ok(AppConfig::default());
        }
        let text = fs::read_to_string(&self.0)?;
        Ok(serde_json::from_str(&text)?)
    }

    pub fn save(&self, config: &AppConfig) -> Result<()> {
        write_json_atomic(&self.0, config)
    }
}

/// 고치려고 읽은 설정. 저장하거나 버릴 때까지 다른 창 · 명령 · 정기 확인이 설정을 고치지 못한다.
/// 읽은 뒤 다른 곳에서 저장한 내용을 이전 사본으로 덮어쓰지 않도록, 설정을 고치는 곳은 모두 [`crate::edit_config`]로 연다.
/// 한 프로세스에서 두 번 열면 서로 기다리므로, 쥔 채로 설정을 고치는 다른 함수를 부르거나 네트워크를 기다리지 않는다.
#[derive(Debug)]
pub struct ConfigEdit {
    config: AppConfig,
    path: PathBuf,
    _lock: Option<fs::File>,
}

impl ConfigEdit {
    /// `dry_run`이면 저장하지 않을 것이므로 잠그지 않고 읽기만 한다.
    pub(crate) fn open(paths: &AppPaths, dry_run: bool) -> Result<Self> {
        let path = paths.config_path();
        let lock = (!dry_run).then(|| Self::lock(&path.with_extension("lock"))).transpose()?;
        Ok(Self { config: ConfigStore::new(path.clone()).load()?, path, _lock: lock })
    }

    fn lock(path: &Path) -> Result<fs::File> {
        const WAIT: std::time::Duration = std::time::Duration::from_secs(10);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let file = fs::File::options().create(true).truncate(false).write(true).open(path)?;
        let started = std::time::Instant::now();
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(file),
                Err(fs::TryLockError::WouldBlock) if started.elapsed() < WAIT => std::thread::sleep(std::time::Duration::from_millis(10)),
                Err(fs::TryLockError::WouldBlock) => return Err(crate::PatchCrabError::Busy(msg!(AnotherRunActive))),
                Err(fs::TryLockError::Error(e)) => return Err(e.into()),
            }
        }
    }

    pub(crate) fn write(&self) -> Result<()> {
        debug_assert!(self._lock.is_some(), "미리 보기로 연 설정은 저장하지 않는다.");
        ConfigStore(self.path.clone()).save(&self.config)
    }

    pub fn save(self) -> Result<()> {
        self.write()
    }
}

impl std::ops::Deref for ConfigEdit {
    type Target = AppConfig;
    fn deref(&self) -> &AppConfig {
        &self.config
    }
}

impl std::ops::DerefMut for ConfigEdit {
    fn deref_mut(&mut self) -> &mut AppConfig {
        &mut self.config
    }
}

pub struct InventoryStore(PathBuf);

impl InventoryStore {
    pub fn new(path: PathBuf) -> Self {
        Self(path)
    }

    pub fn load(&self) -> Result<Option<InventorySnapshot>> {
        if !self.0.exists() {
            return Ok(None);
        }
        Ok(Some(Self::parse(&fs::read(&self.0)?)?))
    }

    /// 이전 버전이 저장한 목록에는 직접 연결한 저장소가 있어도 다른 제작자의 winget 새 버전이 남아 있다. 계획과 실행도 저장된 목록을 쓰므로 읽을 때 고친다.
    pub(crate) fn parse(bytes: &[u8]) -> Result<InventorySnapshot> {
        let mut snapshot: InventorySnapshot = serde_json::from_slice(bytes)?;
        let now = chrono::Utc::now();
        for app in snapshot.apps.iter_mut().filter(|a| a.winget.is_some()) {
            app.choose_winget();
            if app.winget.is_none() {
                crate::status::evaluate_app(app, snapshot.min_release_age_days, now);
            }
        }
        Ok(snapshot)
    }

    pub fn save(&self, snapshot: &InventorySnapshot) -> Result<()> {
        write_json_atomic(&self.0, snapshot)
    }
}

pub struct CacheStore(PathBuf);

impl CacheStore {
    pub fn new(path: PathBuf) -> Self {
        Self(path)
    }

    pub fn load(&self) -> Result<ApiCache> {
        if !self.0.exists() {
            return Ok(ApiCache::default());
        }
        let text = fs::read_to_string(&self.0)?;
        Ok(serde_json::from_str(&text).unwrap_or_default())
    }

    pub fn save(&self, cache: &ApiCache) -> Result<()> {
        write_json_atomic(&self.0, cache)
    }
}

pub(crate) fn write_json_atomic<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    // 두 프로세스가 같은 파일을 함께 저장해도 서로의 임시 파일을 덮어쓰지 않게 이름을 다르게 한다.
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let next = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = path.with_extension(format!("json.{}-{next}.tmp", std::process::id()));
    let data = serde_json::to_vec_pretty(value)?;
    // Windows에서도 기존 파일을 바꾼다. 먼저 지우면 바꾸지 못했을 때 이전 내용까지 사라진다.
    fs::write(&tmp, data).and_then(|()| fs::rename(&tmp, path)).inspect_err(|_| drop(fs::remove_file(&tmp)))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 바꾸기에 실패해도 이전 설정이 남아야 한다. 백신이 새 파일을 읽는 중이거나 다른 프로그램이 설정 파일을 잡고 있을 때이다.
    #[cfg(windows)]
    #[test]
    fn a_failed_save_keeps_the_previous_file() {
        use std::os::windows::fs::OpenOptionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("config.json");
        let read = || serde_json::from_slice::<String>(&fs::read(&path).unwrap()).unwrap();
        write_json_atomic(&path, &"처음").unwrap();
        write_json_atomic(&path, &"이전").unwrap();
        assert_eq!(read(), "이전");

        let target = fs::OpenOptions::new().read(true).share_mode(0).open(&path).unwrap();
        assert!(write_json_atomic(&path, &"새 값").is_err());
        drop(target);
        assert_eq!(read(), "이전");

        assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 1, "저장하지 못한 임시 파일은 남기지 않는다.");

        write_json_atomic(&path, &"새 값").unwrap();
        assert_eq!(read(), "새 값");
    }

    #[test]
    fn portable_version_store_normalizes_paths_and_restores_previous() {
        use crate::paths::sample;
        let tmp = tempfile::tempdir().unwrap();
        let store = PortableVersionStore::new(tmp.path().join("portable-versions.json"));
        let exe_win = &sample(r"C:\Tools\Mirror\mirror.exe");
        // Windows에서만 대소문자와 구분자가 달라도 같은 파일이다.
        let exe_alt = &if cfg!(windows) { r"c:/tools/mirror/MIRROR.EXE".to_string() } else { format!("{exe_win}/") };
        assert_eq!(normalize_exe_path_key(exe_win) == normalize_exe_path_key(&exe_win.to_uppercase()), cfg!(windows));

        assert!(store.get(exe_win).is_none());
        store.restore_or_remove(exe_win, None).unwrap();
        assert!(!tmp.path().join("portable-versions.json").exists());

        let v52 = AppliedPortableVersion {
            canonical_key: format!("portable:{}", normalize_exe_path_key(exe_win)),
            executable_path: exe_win.into(),
            version: "v5.2".into(),
            exe_sha256: "aaaa".into(),
            applied_at: "2026-12-25T00:00:00Z".into(),
        };
        assert!(store.upsert(v52.clone()).unwrap().is_none());
        assert_eq!(store.get(exe_alt), Some(v52.clone()));

        let v53 = AppliedPortableVersion {
            version: "v5.3".into(),
            exe_sha256: "bbbb".into(),
            ..v52.clone()
        };
        let prev = store.upsert(v53.clone()).unwrap();
        assert_eq!(prev, Some(v52.clone()));
        assert_eq!(store.get(exe_win), Some(v53));

        store.restore_or_remove(exe_alt, prev).unwrap();
        assert_eq!(store.get(exe_win), Some(v52));

        store.restore_or_remove(exe_alt, None).unwrap();
        assert!(store.get(exe_win).is_none());
    }
}
