//! @file state.rs
//! @brief 설정·캐시·인벤토리 경로 결정 및 원자적 JSON 저장소

use crate::github::{
    CachedOwnerProbe, CachedReleaseHistory, CachedRepoEntry, CachedSearchEntry,
    REPO_CACHE_FORMAT_VERSION,
};
use crate::model::{AppConfig, InventorySnapshot, SCHEMA_VERSION};
use crate::Result;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct AppPaths {
    pub config_dir: PathBuf,
    pub cache_dir: PathBuf,
}

impl AppPaths {
    /// `APPKEEP_DATA_DIR`이 있으면 테스트·격리 실행용으로 그 폴더 하나에 모두 저장한다.
    pub fn resolve() -> Self {
        if let Ok(override_dir) = std::env::var("APPKEEP_DATA_DIR")
            && !override_dir.trim().is_empty()
        {
            let root = PathBuf::from(override_dir.trim());
            return Self {
                config_dir: root.clone(),
                cache_dir: root,
            };
        }
        let config_dir = std::env::var("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("."))
            .join("AppKeep");
        let cache_dir = std::env::var("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("."))
            .join("AppKeep");
        Self {
            config_dir,
            cache_dir,
        }
    }

    pub fn from_root(root: PathBuf) -> Self {
        Self {
            config_dir: root.clone(),
            cache_dir: root,
        }
    }

    pub fn config_path(&self) -> PathBuf {
        self.config_dir.join("config.json")
    }

    pub fn inventory_path(&self) -> PathBuf {
        self.cache_dir.join("inventory.json")
    }

    pub fn cache_path(&self) -> PathBuf {
        self.cache_dir.join("cache.json")
    }

    pub fn icons_dir(&self) -> PathBuf {
        self.cache_dir.join("icons")
    }

    pub fn plans_dir(&self) -> PathBuf {
        self.cache_dir.join("plans")
    }

    pub fn backups_dir(&self) -> PathBuf {
        self.cache_dir.join("backups")
    }

    pub fn downloads_staging_dir(&self) -> PathBuf {
        self.cache_dir.join("downloads")
    }

    pub fn history_path(&self) -> PathBuf {
        self.cache_dir.join("history.json")
    }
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

pub struct InventoryStore(PathBuf);

impl InventoryStore {
    pub fn new(path: PathBuf) -> Self {
        Self(path)
    }

    pub fn load(&self) -> Result<Option<InventorySnapshot>> {
        if !self.0.exists() {
            return Ok(None);
        }
        let text = fs::read_to_string(&self.0)?;
        Ok(Some(serde_json::from_str(&text)?))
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

fn write_json_atomic<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    let data = serde_json::to_vec_pretty(value)?;
    fs::write(&tmp, data)?;
    if path.exists() {
        let _ = fs::remove_file(path);
    }
    fs::rename(&tmp, path)?;
    Ok(())
}
