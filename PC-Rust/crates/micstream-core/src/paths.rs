//! Rutas de datos y recursos en modo portable.

use std::fs;
use std::io::Write;
use std::path::PathBuf;

pub fn resource_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
}

fn writable(dir: &std::path::Path) -> bool {
    let probe = dir.join(".micstream_write_test");
    match fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(&probe)
    {
        Ok(mut fh) => {
            let _ = fh.write_all(b"ok");
            drop(fh);
            let _ = fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

/// Carpeta escribible para datos de usuario: junto al `.exe` si se puede; si
/// no, `%APPDATA%\MicStream` (o el directorio temporal como último recurso).
pub fn data_dir() -> PathBuf {
    let exe_dir = resource_dir();
    let dir = if writable(&exe_dir) {
        exe_dir
    } else {
        std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join("MicStream")
    };
    let _ = fs::create_dir_all(&dir);
    dir
}

pub fn data_path(name: &str) -> PathBuf {
    data_dir().join(name)
}

pub fn error_log_path() -> PathBuf {
    data_path("micstream_error.log")
}

pub fn selfcheck_path() -> PathBuf {
    data_path("micstream_selfcheck.txt")
}
