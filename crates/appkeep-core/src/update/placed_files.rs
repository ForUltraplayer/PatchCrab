//! @file placed_files.rs
//! @brief 무설치 프로그램을 바꿀 때 넣은 파일의 목록과 해시를 저장하고, 새 버전에서 없어진 파일을 찾음(지우지 않음)

use crate::Result;
use crate::state::write_json_atomic;
use crate::update::backup::{self, BackupRecord};
use crate::update::verify;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

/// 폴더 하나에 넣은 파일. 이름은 폴더를 기준으로 한 경로이고 구분자는 `/`이다.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlacedFiles {
    pub target_path: String,
    pub files: BTreeMap<String, String>,
}

/// 백업 폴더에 함께 두는, 바꾸기 전의 목록
const PREVIOUS: &str = "placed-files.json";

pub struct PlacedFilesStore(PathBuf);

impl PlacedFilesStore {
    pub fn new(folder: PathBuf) -> Self {
        Self(folder)
    }

    fn path(&self, target: &str) -> PathBuf {
        self.0.join(format!("{}.json", hex::encode(Sha256::digest(crate::paths::key(target)))))
    }

    /// 방금 바꾼 폴더의 새 목록을 저장하고, 이전 버전이 넣었지만 새 버전에 없는 파일을 돌려준다.
    /// 해시가 달라진 파일은 사용자나 프로그램이 바꾼 것이므로 뺀다.
    pub fn replace(&self, stage: &Path, record: &BackupRecord) -> Result<Vec<String>> {
        let target = Path::new(&record.target_path);
        let (mut staged, mut skipped) = (Vec::new(), Vec::new());
        backup::collect_relative_files_strict(stage, stage, &mut staged, &mut skipped)?;
        let staged: Vec<String> = staged.iter().map(|file| backup::entry_name(file)).collect();
        let kept: HashSet<&String> = record.preserved_config_files.iter().map(|file| &file.relative_path).collect();
        let files = staged
            .iter()
            .filter(|name| !kept.contains(name))
            .filter_map(|name| Some((name.clone(), hash(&target.join(name))?)))
            .collect();

        let path = self.path(&record.target_path);
        let previous = read(&path);
        let in_new: HashSet<String> = staged.iter().map(|name| crate::paths::key(name)).collect();
        let left = previous
            .iter()
            .flat_map(|list| &list.files)
            .filter(|(name, _)| !in_new.contains(&crate::paths::key(name)))
            .filter(|(name, sha256)| hash(&target.join(name)).as_ref() == Some(sha256))
            .map(|(name, _)| name.clone())
            .collect();
        if let Some(previous) = &previous {
            write_json_atomic(&Path::new(&record.backup_dir).join(PREVIOUS), previous)?;
        }
        write_json_atomic(&path, &PlacedFiles { target_path: record.target_path.clone(), files })?;
        Ok(left)
    }

    /// 이전 버전으로 되돌린 뒤 목록도 되돌린다. 그때 목록이 없었으면 지운다.
    pub fn restore(&self, record: &BackupRecord) -> Result<()> {
        let path = self.path(&record.target_path);
        match read(&Path::new(&record.backup_dir).join(PREVIOUS)) {
            Some(previous) => write_json_atomic(&path, &previous),
            None if path.exists() => Ok(fs::remove_file(path)?),
            None => Ok(()),
        }
    }
}

fn hash(file: &Path) -> Option<String> {
    let is_file = fs::symlink_metadata(file).is_ok_and(|meta| meta.is_file());
    is_file.then(|| verify::compute_file_sha256(file).ok()).flatten()
}

fn read(path: &Path) -> Option<PlacedFiles> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}
