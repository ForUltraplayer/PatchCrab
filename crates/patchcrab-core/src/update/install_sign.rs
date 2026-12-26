//! @file install_sign.rs
//! @brief 설치 파일을 실행한 뒤 프로그램이 실제로 설치되었는지 보여 주는 표시
//!
//! 설치를 취소해도 종료 코드 0으로 끝나는 설치 파일이 있고, 다른 설치 파일을 대신 실행하는 파일은 그 결과를 돌려주지 않기도 한다.
//! 그래서 실행하기 전과 뒤에 같은 것을 읽어 비교한다. 이 PC의 시각과는 비교하지 않는다.
//!
//! 제거 목록에 등록한 키의 쓰기 시각과 실행 파일을 함께 본다. Inno Setup은 키를 지우고 다시 만들고 Windows Installer도 등록을 새로 쓰지만,
//! NSIS와 Squirrel은 같은 키에 값만 다시 쓴다. Windows는 이미 있는 값과 똑같은 값을 쓰면 쓰기 시각을 바꾸지 않으므로,
//! 이때는 바뀐 실행 파일로 안다. 설치 날짜(`InstallDate`)와 등록 버전이 바뀌면 키의 쓰기 시각도 바뀌므로 따로 보지 않는다.

use crate::detect::registry::RegistryRawEntry;
use crate::model::AppEntry;
use crate::update::install_state::{self, Registered};
use crate::update::runner::UpdateRuntime;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::time::SystemTime;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallSign {
    /// 제거 목록의 등록을 다시 썼거나 새로 만들었음
    RegistryWritten,
    /// 실행 파일이 바뀜
    FileChanged,
    NotFound,
}

/// 설치하면 바뀌는 것들의 지금 값
pub(crate) struct Traces {
    /// 등록 이름과 마지막으로 쓴 시각
    entry: Option<(String, Option<DateTime<Utc>>)>,
    /// 실행 파일의 크기와 수정 시각
    file: Option<(u64, SystemTime)>,
}

impl Traces {
    /// `known`은 업데이트하기 전 목록에 있던 등록 이름이다. `entries`가 없으면 원래 등록만 읽는다.
    pub fn read(app: &AppEntry, known: &HashSet<String>, entries: Option<&[RegistryRawEntry]>, runtime: &UpdateRuntime) -> Self {
        let id = match entries {
            None => app.registry_arp_id.clone(),
            Some(entries) => match install_state::find_registered(app, known, entries) {
                Registered::Same(e) | Registered::Replaced(e) => Some(e.arp_id.clone()),
                Registered::Ambiguous | Registered::Missing => None,
            },
        };
        let file = app.executable_path.as_deref().and_then(|exe| std::fs::metadata(exe).ok());
        Self {
            entry: id.map(|id| (id.clone(), runtime.written_at(&id))),
            file: file.filter(|m| m.is_file()).and_then(|m| Some((m.len(), m.modified().ok()?))),
        }
    }

    /// `before` 뒤에 설치된 흔적. 읽지 못한 값은 바뀐 것으로 보지 않는다.
    pub fn since(&self, before: &Self) -> InstallSign {
        let written = self.entry.as_ref().is_some_and(|(id, at)| match &before.entry {
            Some((old_id, old_at)) if old_id.eq_ignore_ascii_case(id) => at.is_some() && old_at.is_some() && at != old_at,
            _ => true,
        });
        match written {
            true => InstallSign::RegistryWritten,
            false if self.file.is_some() && self.file != before.file => InstallSign::FileChanged,
            false => InstallSign::NotFound,
        }
    }
}
