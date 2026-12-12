#![cfg_attr(windows, windows_subsystem = "windows")]

mod app;
mod meter_service;
mod native;
mod probe;
mod selfcheck;
mod ui;

slint::include_modules!();

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use slint::ComponentHandle;

fn main() -> Result<(), Box<dyn std::error::Error>> {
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

    let ui = MainWindow::new()?;
    let (events_tx, events_rx) = crossbeam_channel::unbounded();
    let overlay_cfg = micstream_core::overlay_cfg::OverlayConfig::default_path();

    let weak = ui.as_weak();
    let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
        let weak = weak.clone();
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(ui) = weak.upgrade() {
                ui.invoke_process_events();
            }
        });
    });

    let native = native::NativeUi::start(overlay_cfg.clone(), events_tx, wake);
    let app = Rc::new(RefCell::new(app::App::new(
        ui.as_weak(),
        native,
        events_rx,
        overlay_cfg,
    )));
    app::wire(&ui, &app);
    app.borrow_mut().after_start();

    {
        let weak = ui.as_weak();
        let app = Rc::downgrade(&app);
        ui.window().on_close_requested(move || {
            if let Some(app) = app.upgrade() {
                if app.borrow_mut().handle_close_request() {
                    if let Some(ui) = weak.upgrade() {
                        let _ = ui.window().hide();
                    }
                    slint::CloseRequestResponse::HideWindow
                } else {
                    slint::CloseRequestResponse::KeepWindowShown
                }
            } else {
                slint::CloseRequestResponse::KeepWindowShown
            }
        });
    }

    let minimized = app.borrow().start_minimized();
    if !minimized {
        ui.window().show()?;
    }

    let result = slint::run_event_loop_until_quit();
    app.borrow_mut().shutdown();
    result?;
    Ok(())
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
