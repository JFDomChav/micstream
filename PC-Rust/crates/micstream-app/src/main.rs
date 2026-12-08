#![cfg_attr(windows, windows_subsystem = "windows")]

mod app;
mod icon;
mod meter_service;
mod native;
mod probe;
mod selfcheck;
mod ui;

use eframe::egui;

fn main() -> eframe::Result<()> {
    init_logging();
    install_panic_hook();

    let args: Vec<String> = std::env::args().collect();
    let selfcheck = args.iter().any(|a| a == "--selfcheck");
    let selfcheck_quiet = args.iter().any(|a| a == "--selfcheck-quiet");
    if selfcheck || selfcheck_quiet {
        let report = selfcheck::run();
        println!("{report}");
        #[cfg(windows)]
        if !selfcheck_quiet {
            unsafe {
                use windows_sys::Win32::UI::WindowsAndMessaging::{
                    MessageBoxW, MB_ICONINFORMATION, MB_OK,
                };
                let text = wide(&report);
                let title = wide("MicStream - autodiagnóstico");
                MessageBoxW(
                    std::ptr::null_mut(),
                    text.as_ptr(),
                    title.as_ptr(),
                    MB_OK | MB_ICONINFORMATION,
                );
            }
        }
        return Ok(());
    }

    let icon = icon::mic_rgba(64);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("MicStream - Receptor UDP")
            .with_inner_size([472.0, 700.0])
            .with_min_inner_size([420.0, 540.0])
            .with_icon(egui::IconData {
                rgba: icon,
                width: 64,
                height: 64,
            }),
        ..Default::default()
    };

    eframe::run_native(
        "MicStream - Receptor UDP",
        options,
        Box::new(|cc| Ok(Box::new(app::MicStreamApp::new(cc)))),
    )
}

fn init_logging() {
    use tracing_subscriber::fmt::writer::MakeWriterExt;
    let dir = micstream_core::paths::data_dir();
    let file = tracing_appender::rolling::never(dir, "micstream.log");
    let (writer, guard) = tracing_appender::non_blocking(file);
    let writer = writer.and(std::io::stderr);
    let _ = tracing_subscriber::fmt()
        .with_writer(writer)
        .with_ansi(false)
        .try_init();
    // El guard vive hasta el final del proceso; se filtra para no cerrar el log
    // antes de tiempo.
    std::mem::forget(guard);
}

fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        let text = format!("MicStream panic: {info}");
        let path = micstream_core::paths::error_log_path();
        let _ = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .and_then(|mut f| {
                use std::io::Write;
                writeln!(f, "{text}")
            });
        #[cfg(windows)]
        unsafe {
            use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};
            let body = wide(&format!(
                "{text}\n\nEl detalle se guardó en micstream_error.log."
            ));
            let title = wide("MicStream - error");
            MessageBoxW(
                std::ptr::null_mut(),
                body.as_ptr(),
                title.as_ptr(),
                MB_OK | MB_ICONERROR,
            );
        }
    }));
}

#[cfg(windows)]
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}
