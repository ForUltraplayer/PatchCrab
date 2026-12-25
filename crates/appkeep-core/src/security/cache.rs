//! @file cache.rs
//! @brief 보안 자료 · npm · PyPI 조회 결과의 원시 값 캐시(`security-cache.json`)

use crate::Result;
use crate::model::{LookupError, SCHEMA_VERSION, Severity};
use crate::state::write_json_atomic;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

/// 보안 자료 보관 시간. 지나면 다시 조회하고, 실패하면 이전 자료와 시각을 함께 표시한다.
pub const SECURITY_TTL_SECS: i64 = 24 * 3600;

/// 한 번의 조회 결과. 실패해도 이전 `data`와 `fetched_at`은 지우지 않는다.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Cached<T> {
    #[serde(default = "Option::default")]
    pub data: Option<T>,
    #[serde(default)]
    pub fetched_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub etag: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<LookupError>,
}

impl<T> Default for Cached<T> {
    fn default() -> Self {
        Self {
            data: None,
            fetched_at: None,
            etag: None,
            error: None,
        }
    }
}

impl<T> Cached<T> {
    pub fn success(data: T, etag: Option<String>, now: DateTime<Utc>) -> Self {
        Self {
            data: Some(data),
            fetched_at: Some(now.to_rfc3339()),
            etag,
            error: None,
        }
    }

    pub fn is_fresh(&self, now: DateTime<Utc>, ttl_secs: i64) -> bool {
        self.data.is_some()
            && self
                .fetched_at
                .as_deref()
                .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                .is_some_and(|dt| {
                    (0..ttl_secs).contains(&(now - dt.with_timezone(&Utc)).num_seconds())
                })
    }

    /// 조회 결과를 반영한다. 실패하면 원인만 남긴다.
    pub fn record(&mut self, result: std::result::Result<(T, Option<String>), LookupError>, now: DateTime<Utc>) {
        match result {
            Ok((data, etag)) => *self = Self::success(data, etag, now),
            Err(error) => self.error = Some(error),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KevEntry {
    pub cve_id: String,
    pub vendor: String,
    pub product: String,
    /// `notes`에 적힌 같은 취약점의 GHSA 번호. npm 자료에는 CVE 번호가 없어 이 번호로만 대조한다.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ghsa_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NpmAdvisory {
    pub ghsa_id: Option<String>,
    pub advisory_id: String,
    pub title: String,
    pub severity: Severity,
    pub vulnerable_versions: String,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PypiVulnerability {
    pub id: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub fixed_in: Vec<String>,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GithubAdvisory {
    pub ghsa_id: String,
    #[serde(default)]
    pub cve_id: Option<String>,
    pub severity: Severity,
    pub summary: String,
    pub url: String,
    #[serde(default)]
    pub packages: Vec<GithubAdvisoryPackage>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GithubAdvisoryPackage {
    pub ecosystem: String,
    pub name: String,
    pub range: String,
    pub patched: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NvdRecord {
    pub severity: Severity,
    pub description: String,
    #[serde(default)]
    pub configurations: Vec<NvdConfiguration>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NvdConfiguration {
    #[serde(default)]
    pub negate: bool,
    pub nodes: Vec<NvdNode>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NvdNode {
    #[serde(default)]
    pub negate: bool,
    #[serde(rename = "cpeMatch", default)]
    pub cpe_match: Vec<CpeMatch>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CpeMatch {
    pub vulnerable: bool,
    pub criteria: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version_start_including: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version_start_excluding: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version_end_including: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version_end_excluding: Option<String>,
}

/// npm 저장소 · PyPI의 최신 버전 조회 결과.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackageLatest {
    pub latest_version: String,
    #[serde(default)]
    pub published_at: Option<String>,
    /// 설치한 버전이 공개 저장소에 있는지 여부
    pub installed_found: bool,
    /// 최신 버전에 해당하는 취약점 번호(PyPI만 제공)
    #[serde(default)]
    pub latest_vulnerability_ids: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SecurityCache {
    pub schema_version: String,
    pub kev: Cached<Vec<KevEntry>>,
    /// 키: [`package_key`]
    pub npm: BTreeMap<String, Cached<Vec<NpmAdvisory>>>,
    /// 키: [`package_key`]
    pub pypi: BTreeMap<String, Cached<Vec<PypiVulnerability>>>,
    /// 키: 소문자 `owner/repo`
    pub github: BTreeMap<String, Cached<Vec<GithubAdvisory>>>,
    /// 키: CVE 번호
    pub nvd: BTreeMap<String, Cached<NvdRecord>>,
    /// 키: `npm:` 또는 `uv:` + [`package_key`]
    pub packages: BTreeMap<String, Cached<PackageLatest>>,
    /// 최근 NVD 호출 시각(30초 5회 제한을 실행 사이에도 지키기 위함)
    pub nvd_requests: Vec<String>,
}

pub fn package_key(name: &str, version: &str) -> String {
    format!("{name}@{version}")
}

pub struct SecurityCacheStore(PathBuf);

impl SecurityCacheStore {
    pub fn new(path: PathBuf) -> Self {
        Self(path)
    }

    /// 파일이 없거나 형식이 다르면 빈 캐시로 시작한다. 다시 조회하면 복구되는 자료만 담고 있다.
    pub fn load(&self) -> SecurityCache {
        fs::read_to_string(&self.0)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, cache: &mut SecurityCache) -> Result<()> {
        cache.schema_version = SCHEMA_VERSION.to_string();
        write_json_atomic(&self.0, cache)
    }
}
