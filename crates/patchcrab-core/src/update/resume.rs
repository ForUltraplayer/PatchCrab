//! @file resume.rs
//! @brief 앱을 껐다 켠 뒤에도 이어받도록 받던 파일과 그 정보를 보관하는 곳
//!
//! 받던 내용은 `downloads/partial/<주소의 해시>.part`에, 이어받는 데 필요한 정보는 같은 이름의 `.json`에 둔다.
//! 내용을 디스크에 쓴 뒤에 정보를 쓰고, 정보에 적힌 크기까지만 믿는다. 비정상 종료로 그 뒤에 남은 내용은 버린다.
//! 관리자 권한으로 받을 때는 쓰지 않는다. 이 폴더는 일반 권한의 다른 프로그램도 바꿀 수 있기 때문이다.

use crate::state::{AppPaths, write_json_atomic};
use crate::update::download::move_verified;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

const FORMAT: u32 = 1;
/// 이보다 오래된 파일은 배포 파일이 바뀌었을 가능성이 크고 공간만 차지한다.
const KEEP: Duration = Duration::from_secs(7 * 24 * 60 * 60);
/// 보관하는 전체 크기. 넘으면 오래된 것부터 지운다.
const MAX_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// 받던 파일 하나의 정보
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PartialRecord {
    pub format: u32,
    /// 리다이렉트되기 전의 공개 주소. 서명이 든 주소는 남기지 않는다.
    pub url: String,
    pub file_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub etag: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_modified: Option<String>,
    pub total_bytes: u64,
    pub downloaded_bytes: u64,
    /// 받은 부분의 SHA-256. 보관하는 동안 내용이 바뀌거나 깨졌는지 확인한다.
    pub prefix_sha256: String,
    pub updated_at: String,
}

/// 받던 파일을 두는 폴더
#[derive(Debug, Clone)]
pub struct ResumeStore(PathBuf);

/// 확인을 마치고 이어 쓸 수 있게 연 파일
pub(crate) struct Reopened {
    pub file: File,
    pub hasher: Sha256,
    pub record: PartialRecord,
}

impl ResumeStore {
    pub fn new(paths: &AppPaths) -> Self {
        Self(paths.downloads_staging_dir().join("partial"))
    }

    /// 주소에 서명이나 계정이 들어 있으면 디스크에 남기지 않는다.
    pub(crate) fn accepts(url: &url::Url) -> bool {
        url.query().is_none() && url.username().is_empty() && url.password().is_none()
    }

    fn files(&self, url: &str) -> (PathBuf, PathBuf) {
        let key = hex::encode(&Sha256::digest(url)[..16]);
        (self.0.join(format!("{key}.part")), self.0.join(format!("{key}.json")))
    }

    pub(crate) fn part_path(&self, url: &str) -> io::Result<PathBuf> {
        fs::create_dir_all(&self.0)?;
        Ok(self.files(url).0)
    }

    /// 이어받을 수 있는 정보만 돌려준다. 디스크의 내용은 [`Self::reopen`]에서 확인한다.
    pub fn find(&self, url: &str, expected_sha256: Option<&str>) -> Option<PartialRecord> {
        let (part, meta) = self.files(url);
        let record: PartialRecord = serde_json::from_str(&fs::read_to_string(meta).ok()?).ok()?;
        let same_hash = match (&record.expected_sha256, expected_sha256) {
            (Some(then), Some(now)) => then.eq_ignore_ascii_case(now),
            _ => true,
        };
        (record.format == FORMAT
            && record.url == url
            && same_hash
            && (record.etag.is_some() || record.last_modified.is_some())
            && record.downloaded_bytes > 0
            && record.downloaded_bytes <= record.total_bytes
            && age(&record.updated_at).is_some_and(|age| age < KEEP)
            && fs::symlink_metadata(part).is_ok_and(|m| m.is_file() && m.len() >= record.downloaded_bytes))
        .then_some(record)
    }

    /// 기록한 크기까지의 내용이 그대로인지 확인하고, 그 뒤는 잘라 낸다.
    pub(crate) fn reopen(&self, url: &str, expected_sha256: Option<&str>) -> Option<Reopened> {
        let record = self.find(url, expected_sha256)?;
        let mut file = File::options().read(true).write(true).open(self.files(url).0).ok()?;
        file.set_len(record.downloaded_bytes).ok()?;
        let mut hasher = Sha256::new();
        let mut buffer = vec![0u8; 256 * 1024];
        loop {
            match file.read(&mut buffer).ok()? {
                0 => break,
                n => hasher.update(&buffer[..n]),
            }
        }
        if hex::encode(hasher.clone().finalize()) != record.prefix_sha256 {
            return None;
        }
        file.seek(SeekFrom::Start(record.downloaded_bytes)).ok()?;
        Some(Reopened { file, hasher, record })
    }

    pub(crate) fn save(&self, record: &PartialRecord) -> io::Result<()> {
        write_json_atomic(&self.files(&record.url).1, record).map_err(io::Error::other)
    }

    pub fn remove(&self, url: &str) {
        let (part, meta) = self.files(url);
        let _ = fs::remove_file(meta);
        let _ = fs::remove_file(part);
        // 비어 있을 때만 지워진다.
        let _ = fs::remove_dir(&self.0);
    }

    /// 다 받은 파일을 실행하지 않게 되었을 때 보관한다. 승인한 뒤 다시 실행하면 새로 받지 않는다.
    pub fn keep_finished(&self, url: &str, file: &Path, sha256: &str) {
        let Ok(parsed) = url::Url::parse(url) else { return };
        let Ok(bytes) = fs::metadata(file).map(|m| m.len()) else { return };
        if !Self::accepts(&parsed) {
            return;
        }
        let record = PartialRecord {
            format: FORMAT,
            url: url.to_string(),
            file_name: file.file_name().unwrap_or_default().to_string_lossy().into_owned(),
            expected_sha256: Some(sha256.to_ascii_lowercase()),
            etag: Some("\"finished\"".into()),
            last_modified: None,
            total_bytes: bytes,
            downloaded_bytes: bytes,
            prefix_sha256: sha256.to_ascii_lowercase(),
            updated_at: Utc::now().to_rfc3339(),
        };
        // 받은 곳이 이미 보관하는 파일이면 정보만 쓴다.
        let place = |part: PathBuf| if part == file { Ok(()) } else { move_verified(file, &part, sha256) };
        let moved = self.part_path(url).and_then(place).and_then(|()| self.save(&record));
        if moved.is_err() {
            self.remove(url);
        }
    }

    fn entries(&self) -> Vec<(PathBuf, u64, SystemTime)> {
        fs::read_dir(&self.0)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let meta = e.metadata().ok().filter(fs::Metadata::is_file)?;
                Some((e.path(), meta.len(), meta.modified().ok()?))
            })
            .collect()
    }

    pub(crate) fn has_stale(&self) -> bool {
        !self.stale(MAX_BYTES).is_empty()
    }

    /// 오래된 것, 짝이 없는 것, 전체 크기를 넘긴 것. 짝이 없는 파일은 지금 만들고 있을 수 있어 하루가 지난 것만 고른다.
    fn stale(&self, max_bytes: u64) -> Vec<PathBuf> {
        let mut entries = self.entries();
        entries.sort_by_key(|(_, _, at)| std::cmp::Reverse(*at));
        let mut kept = 0;
        entries
            .into_iter()
            .filter(|(path, bytes, at)| {
                let age = at.elapsed().unwrap_or_default();
                let pair = path.with_extension(if path.extension().is_some_and(|e| e == "part") { "json" } else { "part" });
                let lonely = !pair.is_file() && age > Duration::from_secs(24 * 60 * 60);
                kept += bytes;
                age > KEEP || lonely || kept > max_bytes
            })
            .map(|(path, ..)| path)
            .collect()
    }

    pub(crate) fn clean(&self) {
        self.clean_over(MAX_BYTES);
    }

    fn clean_over(&self, max_bytes: u64) {
        self.stale(max_bytes).iter().for_each(|path| {
            let _ = fs::remove_file(path);
            // 하나만 남으면 이어받을 수 없다.
            let _ = fs::remove_file(path.with_extension("json"));
        });
    }
}

fn age(at: &str) -> Option<Duration> {
    let at = DateTime::parse_from_rfc3339(at).ok()?.with_timezone(&Utc);
    Some((Utc::now() - at).to_std().unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(url: &str, body: &[u8], total: u64) -> PartialRecord {
        PartialRecord {
            format: FORMAT,
            url: url.into(),
            file_name: "file.exe".into(),
            expected_sha256: None,
            etag: Some("\"v1\"".into()),
            last_modified: None,
            total_bytes: total,
            downloaded_bytes: body.len() as u64,
            prefix_sha256: hex::encode(Sha256::digest(body)),
            updated_at: Utc::now().to_rfc3339(),
        }
    }

    fn put(store: &ResumeStore, url: &str, on_disk: &[u8], record: &PartialRecord) {
        fs::write(store.part_path(url).unwrap(), on_disk).unwrap();
        store.save(record).unwrap();
    }

    #[test]
    fn trusts_only_what_was_recorded_and_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let store = ResumeStore::new(&AppPaths::from_root(dir.path().into()));
        let url = "https://github.com/owner/repo/releases/download/v1/file.exe";
        // 비정상 종료로 기록보다 더 쓴 내용은 잘라 낸다.
        put(&store, url, b"hello-garbage", &record(url, b"hello", 100));
        let reopened = store.reopen(url, None).unwrap();
        assert_eq!((reopened.record.downloaded_bytes, reopened.file.metadata().unwrap().len()), (5, 5));
        drop(reopened);

        // 보관하는 동안 내용이 바뀐 파일
        fs::write(store.part_path(url).unwrap(), b"jello").unwrap();
        assert!(store.reopen(url, None).is_none());

        put(&store, url, b"hello", &PartialRecord { expected_sha256: Some("aa".into()), ..record(url, b"hello", 100) });
        assert!(store.find(url, Some("AA")).is_some() && store.find(url, Some("bb")).is_none());
        for broken in [
            PartialRecord { etag: None, ..record(url, b"hello", 100) },
            PartialRecord { total_bytes: 3, ..record(url, b"hello", 100) },
            PartialRecord { updated_at: "2020-01-01T00:00:00Z".into(), ..record(url, b"hello", 100) },
            PartialRecord { format: 99, ..record(url, b"hello", 100) },
        ] {
            put(&store, url, b"hello", &broken);
            assert!(store.find(url, None).is_none(), "{broken:?}");
        }
        assert!(!ResumeStore::accepts(&url::Url::parse("https://example.com/a?sig=1").unwrap()));
    }

    #[test]
    fn cleans_old_and_oversized_files_only() {
        let dir = tempfile::tempdir().unwrap();
        let store = ResumeStore::new(&AppPaths::from_root(dir.path().into()));
        let put_aged = |name: &str, hours: u64| {
            let url = format!("https://example.com/{name}");
            put(&store, &url, &[1; 1000], &record(&url, &[1; 1000], 5000));
            let (part, meta) = store.files(&url);
            let at = SystemTime::now() - Duration::from_secs(hours * 3600);
            [&part, &meta].iter().for_each(|p| File::options().write(true).open(p).unwrap().set_modified(at).unwrap());
            part
        };
        let (old, older, new) = (put_aged("old", 8 * 24), put_aged("older", 30), put_aged("new", 1));
        store.clean();
        assert!(!old.exists() && !old.with_extension("json").exists());
        assert!(older.exists() && new.exists());
        store.clean_over(2000);
        assert!(!older.exists() && !older.with_extension("json").exists() && new.exists());
        assert!(!store.has_stale());

        // 막 만든 파일은 아직 정보가 없을 수 있다.
        let lonely = store.part_path("https://example.com/lonely").unwrap();
        fs::write(&lonely, b"x").unwrap();
        store.clean();
        assert!(lonely.exists());
    }
}
