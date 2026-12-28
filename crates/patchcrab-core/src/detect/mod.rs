//! @file mod.rs
//! @brief 설치된 프로그램 탐지 모듈 묶음

#[cfg(not(windows))]
pub mod appimage;
pub mod install_folder;
pub mod install_health;
pub mod merge;
pub mod msi;
pub mod npm;
pub mod pe_version;
pub mod portable;
pub mod portable_entry;
pub mod program;
pub mod received;
pub mod registry;
pub mod scope;
pub(crate) mod superseded;
pub mod system;
pub mod tool_command;
pub mod uv;
pub mod winget;
pub mod winget_link;
pub mod winget_manifest;
pub mod zone;
