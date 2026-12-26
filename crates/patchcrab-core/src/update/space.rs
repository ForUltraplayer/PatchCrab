//! @file space.rs
//! @brief 받을 파일의 크기 합계와 드라이브별 필요 공간

use crate::update::asset::AssetKind;
use crate::update::host;
use crate::update::runner::{UpdateMethod, UpdatePlanItem};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// 실행하기 전에 알 수 있는 다운로드 크기. winget · npm · uv가 스스로 받는 크기는 알 수 없다.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DownloadEstimate {
    /// 크기를 아는 항목의 합
    pub known_bytes: u64,
    pub unknown_items: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shortages: Vec<DiskShortage>,
}

/// 앞의 항목까지 설치하고 나면 이 항목을 받거나 설치할 공간이 모자람
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiskShortage {
    pub app_id: String,
    pub app_name: String,
    pub drive: String,
    pub needed_bytes: u64,
    pub free_bytes: u64,
}

pub(crate) type FreeDisk<'a> = &'a dyn Fn(&Path) -> Option<u64>;

/// 받는 폴더와 설치 드라이브에 필요한 크기. 설치한 뒤의 크기는 알 수 없어 받은 파일만큼은 필요한 것으로 본다.
fn needs(item: &UpdatePlanItem, staging: &Path) -> Option<[(PathBuf, u64, u64); 2]> {
    let size = item.selected_asset.as_ref()?.size;
    let root = |path: &Path| host::volume_root(path).unwrap_or_default();
    let installed = item.install_location.as_deref().map(Path::new);
    // 무설치와 설치 파일이 든 ZIP은 받은 파일과 푼 파일이 잠시 함께 있다. 받은 파일은 항목이 끝날 때마다 지운다.
    let unpacked = item.method == UpdateMethod::GithubPortable
        || item.selected_asset.as_ref().is_some_and(|a| a.kind == AssetKind::InstallerZip);
    let copies = if unpacked { 2 } else { 1 };
    Some([
        (root(staging), size * copies, 0),
        (installed.map_or_else(|| root(staging), root), size, size),
    ])
}

/// 항목을 차례로 실행한다고 보고 처음으로 모자라는 항목을 드라이브마다 찾는다.
pub(crate) fn estimate(items: &[UpdatePlanItem], staging: &Path, free: FreeDisk<'_>) -> DownloadEstimate {
    let mut kept: Vec<(PathBuf, u64)> = Vec::new();
    let mut shortages: Vec<DiskShortage> = Vec::new();
    for item in items {
        shortages.extend(shortage(item, staging, &kept, free));
        for (drive, _, stays) in needs(item, staging).into_iter().flatten() {
            match kept.iter_mut().find(|(known, _)| *known == drive) {
                Some((_, bytes)) => *bytes += stays,
                None => kept.push((drive, stays)),
            }
        }
    }
    let sizes = || items.iter().filter_map(|i| i.selected_asset.as_ref()).map(|a| a.size);
    DownloadEstimate { known_bytes: sizes().sum(), unknown_items: items.len() - sizes().count(), shortages }
}

/// 이 항목에 필요한 공간이 모자라면 그 드라이브를 돌려준다. 여유 공간을 읽지 못하면 막지 않는다.
pub(crate) fn shortage(
    item: &UpdatePlanItem,
    staging: &Path,
    kept: &[(PathBuf, u64)],
    free: FreeDisk<'_>,
) -> Option<DiskShortage> {
    let needs = needs(item, staging)?;
    needs.iter().find_map(|(drive, ..)| {
        let own: u64 = needs.iter().filter(|(d, ..)| d == drive).map(|(_, bytes, _)| bytes).sum();
        let before = kept.iter().find(|(d, _)| d == drive).map_or(0, |(_, bytes)| *bytes);
        let free_bytes = free(if drive.as_os_str().is_empty() { staging } else { drive })?;
        (own + before > free_bytes).then(|| DiskShortage {
            app_id: item.app_id.clone(),
            app_name: item.app_name.clone(),
            drive: drive.to_string_lossy().trim_end_matches('\\').to_string(),
            needed_bytes: own + before,
            free_bytes,
        })
    })
}
