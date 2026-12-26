//! @file build.rs
//! @brief Windows에서 CLI 주 스레드의 스택 크기를 정함

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    // Windows의 기본값은 1MB라 업데이트를 실행하고 목록을 다시 읽기에 모자란다. Linux의 기본값과 같게 한다.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=/STACK:8388608");
    }
}
