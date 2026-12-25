//! @file main.rs
//! @brief AppKeep 데스크톱 실행 진입점

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    appkeep_desktop_lib::run()
}
