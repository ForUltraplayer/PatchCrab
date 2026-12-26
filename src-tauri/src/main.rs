//! @file main.rs
//! @brief PatchCrab 데스크톱 실행 진입점

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    patchcrab_desktop_lib::run()
}
