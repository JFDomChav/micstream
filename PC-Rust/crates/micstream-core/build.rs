use std::env;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let target = env::var("TARGET").unwrap_or_default();
    let (dir, is_windows) = if target.contains("windows") {
        (
            env::var("OPUS_WIN_DIR").unwrap_or_else(|_| "/opt/opus-win/lib".to_string()),
            true,
        )
    } else {
        (
            env::var("OPUS_LINUX_DIR").unwrap_or_else(|_| "/opt/opus-linux/lib".to_string()),
            false,
        )
    };
    println!("cargo:rustc-link-search=native={dir}");
    println!("cargo:rustc-link-lib=static=opus");
    if !is_windows {
        println!("cargo:rustc-link-lib=m");
    }
}
