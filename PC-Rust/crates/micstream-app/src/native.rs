//! UI nativa Win32: overlay layered click-through y bandeja del sistema.
//!
//! Corre en un hilo propio con su propio bucle de mensajes, independiente de
//! eframe. La comunicación es por canales: comandos de la UI principal al
//! overlay y eventos del overlay/bandeja a la UI principal.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;

use crossbeam_channel::Sender;
use micstream_core::overlay_cfg::OverlayConfig;

#[derive(Debug, Clone)]
pub enum AppEvent {
    ShowWindow,
    Quit,
    BringOverlayFront,
    CustomMode(bool),
    OverlayMoved(i32, i32),
    GearClicked,
}

#[derive(Debug)]
pub enum OverlayCommand {
    SetFrame(Vec<f32>, usize, usize),
    SetConfig(OverlayConfig),
    SetMode(bool),
    BringToFront,
    Shutdown,
}

pub struct NativeUi {
    #[cfg(windows)]
    tx: Sender<OverlayCommand>,
    #[cfg(windows)]
    stop: Arc<AtomicBool>,
    #[cfg(windows)]
    tray_ok: Arc<AtomicBool>,
    #[cfg(windows)]
    handle: Option<JoinHandle<()>>,
    #[cfg(not(windows))]
    _priv: (),
}

impl NativeUi {
    #[cfg(windows)]
    pub fn start(
        config: OverlayConfig,
        events: Sender<AppEvent>,
        egui_ctx: eframe::egui::Context,
    ) -> Self {
        let (tx, rx) = crossbeam_channel::unbounded();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = Arc::clone(&stop);
        let tray_ok = Arc::new(AtomicBool::new(false));
        let tray_ok_thread = Arc::clone(&tray_ok);
        let handle = std::thread::Builder::new()
            .name("MicNativeUi".into())
            .spawn(move || {
                if let Err(e) =
                    win32::run(config, rx, events, egui_ctx, stop_thread, tray_ok_thread)
                {
                    tracing::error!("UI nativa: {e}");
                }
            })
            .ok();
        Self {
            tx,
            stop,
            tray_ok,
            handle,
        }
    }

    #[cfg(not(windows))]
    pub fn start(
        _config: OverlayConfig,
        _events: Sender<AppEvent>,
        _egui_ctx: eframe::egui::Context,
    ) -> Self {
        Self { _priv: () }
    }

    #[cfg(windows)]
    pub fn send(&self, command: OverlayCommand) {
        let _ = self.tx.send(command);
    }

    #[cfg(not(windows))]
    pub fn send(&self, _command: OverlayCommand) {}

    #[cfg(windows)]
    pub fn command_sender(&self) -> Sender<OverlayCommand> {
        self.tx.clone()
    }

    #[cfg(not(windows))]
    pub fn command_sender(&self) -> Sender<OverlayCommand> {
        let (tx, _rx) = crossbeam_channel::unbounded();
        tx
    }

    #[cfg(windows)]
    pub fn tray_available(&self) -> bool {
        self.tray_ok.load(Ordering::Relaxed)
    }

    #[cfg(not(windows))]
    pub fn tray_available(&self) -> bool {
        false
    }

    #[cfg(windows)]
    pub fn shutdown(&mut self) {
        let _ = self.tx.send(OverlayCommand::Shutdown);
        self.stop.store(true, Ordering::Release);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }

    #[cfg(not(windows))]
    pub fn shutdown(&mut self) {}
}

#[cfg(windows)]
mod win32 {
    use super::{AppEvent, OverlayCommand};
    use crossbeam_channel::Receiver;
    use micstream_core::overlay_cfg::{clamp_opacity, OverlayConfig};
    use std::ffi::c_void;
    use std::mem::{size_of, zeroed};
    use std::ptr::{null, null_mut};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    use windows_sys::Win32::Foundation::{
        GetLastError, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
    };
    use windows_sys::Win32::Graphics::Gdi::{
        BeginPaint, CreateBitmap, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject,
        EndPaint, InvalidateRect, SelectObject, StretchDIBits, BITMAPINFO, BITMAPINFOHEADER,
        DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ, PAINTSTRUCT, SRCCOPY,
    };
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        ReleaseCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
    };
    use windows_sys::Win32::UI::Shell::{
        Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CreateIconIndirect, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
        DestroyMenu, DestroyWindow, DispatchMessageW, EnumWindows, GetCursorPos, GetMessageW,
        GetSystemMetrics, GetWindowLongPtrW, GetWindowRect, GetWindowTextW,
        GetWindowThreadProcessId, KillTimer, LoadCursorW, PostMessageW, PostQuitMessage,
        RegisterClassW, SendMessageW, SetForegroundWindow, SetLayeredWindowAttributes, SetTimer,
        SetWindowLongPtrW, SetWindowPos, ShowWindow, TrackPopupMenu, TranslateMessage,
        CREATESTRUCTW, HICON, HTCAPTION, HWND_MESSAGE, HWND_TOPMOST, ICONINFO, IDC_ARROW,
        LWA_ALPHA, MF_CHECKED, MF_SEPARATOR, MF_STRING, MSG, SM_CXVIRTUALSCREEN,
        SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SWP_FRAMECHANGED, SWP_NOACTIVATE,
        SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SW_SHOW, SW_SHOWNOACTIVATE,
        TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_APP, WM_CLOSE, WM_COMMAND, WM_CONTEXTMENU,
        WM_DESTROY, WM_ERASEBKGND, WM_EXITSIZEMOVE, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
        WM_NCCREATE, WM_NULL, WM_PAINT, WM_RBUTTONUP, WM_TIMER, WNDCLASSW, WS_EX_LAYERED,
        WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
    };

    const TIMER_ID: usize = 1;
    const TRAY_ID: u32 = 1;
    const TRAY_MSG: u32 = WM_APP + 1;
    const CMD_SHOW: usize = 100;
    const CMD_BRING: usize = 101;
    const CMD_CUSTOM: usize = 102;
    const CMD_QUIT: usize = 103;
    const WM_MOUSELEAVE: u32 = 0x02A3;
    const WM_NCLBUTTONDOWN: u32 = 0x00A1;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    struct State {
        overlay: HWND,
        tray: HWND,
        main_hwnd: HWND,
        config: OverlayConfig,
        custom: bool,
        rx: Receiver<OverlayCommand>,
        events: crossbeam_channel::Sender<AppEvent>,
        ctx: eframe::egui::Context,
        frame: Vec<f32>,
        history: usize,
        bands: usize,
        dirty: bool,
        gear_hover: bool,
        mem_dc: HDC,
        bitmap: HBITMAP,
        old_bitmap: HGDIOBJ,
        buf_w: i32,
        buf_h: i32,
        bits: *mut u32,
        bmi: BITMAPINFO,
        icon: HICON,
        tray_valid: bool,
        quitting: bool,
    }

    // El estado vive en el hilo nativo; los punteros Win32 no son Send pero no
    // se comparten.
    unsafe impl Send for State {}

    unsafe fn state_ptr(hwnd: HWND) -> *mut State {
        GetWindowLongPtrW(hwnd, -21) as *mut State
    }

    unsafe fn state<'a>(hwnd: HWND) -> Option<&'a mut State> {
        let ptr = state_ptr(hwnd);
        if ptr.is_null() {
            None
        } else {
            Some(&mut *ptr)
        }
    }

    fn overlay_style(custom: bool) -> u32 {
        let base = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED;
        if custom {
            base
        } else {
            base | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE
        }
    }

    unsafe fn apply_mode(state: &mut State) {
        if state.overlay.is_null() {
            return;
        }
        let style = overlay_style(state.custom);
        SetWindowLongPtrW(state.overlay, -20, style as isize);
        SetWindowPos(
            state.overlay,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED | SWP_NOACTIVATE,
        );
    }

    unsafe fn apply_config(state: &mut State) {
        if state.overlay.is_null() {
            return;
        }
        let (w, h) = state.config.logical_size();
        let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN).max(w);
        let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN).max(h);
        let x = state.config.x.clamp(vx, vx + vw - w);
        let y = state.config.y.clamp(vy, vy + vh - h);
        state.config.x = x;
        state.config.y = y;
        let alpha = (clamp_opacity(state.config.opacity) * 255.0).round() as u8;
        SetLayeredWindowAttributes(state.overlay, 0, alpha, LWA_ALPHA);
        SetWindowPos(
            state.overlay,
            HWND_TOPMOST,
            x,
            y,
            w,
            h,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        state.dirty = true;
    }

    unsafe fn ensure_buffer(state: &mut State) {
        let (w, h) = state.config.logical_size();
        if w == state.buf_w && h == state.buf_h && !state.bitmap.is_null() {
            return;
        }
        if !state.bitmap.is_null() {
            SelectObject(state.mem_dc, state.old_bitmap);
            DeleteObject(state.bitmap);
            state.bitmap = null_mut();
        }
        if state.mem_dc.is_null() {
            state.mem_dc = CreateCompatibleDC(null_mut());
        }
        state.bmi = zeroed();
        state.bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        state.bmi.bmiHeader.biWidth = w;
        state.bmi.bmiHeader.biHeight = -h;
        state.bmi.bmiHeader.biPlanes = 1;
        state.bmi.bmiHeader.biBitCount = 32;
        state.bmi.bmiHeader.biCompression = 0;
        let mut bits: *mut c_void = null_mut();
        state.bitmap = CreateDIBSection(
            state.mem_dc,
            &state.bmi,
            DIB_RGB_COLORS,
            &mut bits,
            null_mut(),
            0,
        );
        state.bits = bits as *mut u32;
        if !state.bitmap.is_null() {
            state.old_bitmap = SelectObject(state.mem_dc, state.bitmap);
        }
        state.buf_w = w;
        state.buf_h = h;
    }

    unsafe fn render(state: &mut State, hdc: HDC) {
        ensure_buffer(state);
        if state.bits.is_null() || state.bitmap.is_null() {
            return;
        }
        let w = state.buf_w.max(1) as usize;
        let h = state.buf_h.max(1) as usize;
        let bands = state.bands.max(1);
        let history = state.history.max(1);
        let bg = (0x0du8, 0x1bu8, 0x18u8);
        let fg = (0x22u8, 0xc9u8, 0x87u8);
        for y in 0..h {
            let band = ((h - 1 - y) * bands / h).min(bands - 1);
            for x in 0..w {
                let col = (x * history / w).min(history - 1);
                let idx = col * bands + band;
                let v = state.frame.get(idx).copied().unwrap_or(0.0).clamp(0.0, 1.0);
                let r = (bg.0 as f32 + (fg.0 as f32 - bg.0 as f32) * v) as u32;
                let g = (bg.1 as f32 + (fg.1 as f32 - bg.1 as f32) * v) as u32;
                let b = (bg.2 as f32 + (fg.2 as f32 - bg.2 as f32) * v) as u32;
                *state.bits.add(y * w + x) = b | (g << 8) | (r << 16) | (0xFF << 24);
            }
        }
        if state.custom && state.gear_hover {
            let cx = w.saturating_sub(14) as i32;
            let cy = 14i32;
            for dy in -9..=9 {
                for dx in -9..=9 {
                    let dist = ((dx * dx + dy * dy) as f32).sqrt();
                    if (6.0..=8.5).contains(&dist) || dist <= 2.5 {
                        let px = cx + dx;
                        let py = cy + dy;
                        if px >= 0 && py >= 0 && (px as usize) < w && (py as usize) < h {
                            *state.bits.add(py as usize * w + px as usize) =
                                0xd6 | (0xd8 << 8) | (0xcf << 16) | (0xFF << 24);
                        }
                    }
                }
            }
        }
        StretchDIBits(
            hdc,
            0,
            0,
            w as i32,
            h as i32,
            0,
            0,
            w as i32,
            h as i32,
            state.bits as *const c_void,
            &state.bmi,
            DIB_RGB_COLORS,
            SRCCOPY,
        );
    }

    unsafe fn paint(state: &mut State) {
        if state.overlay.is_null() {
            return;
        }
        let mut ps: PAINTSTRUCT = zeroed();
        let hdc = BeginPaint(state.overlay, &mut ps);
        render(state, hdc);
        EndPaint(state.overlay, &ps);
    }

    unsafe fn show_menu(state: &mut State) {
        if state.tray.is_null() || !state.tray_valid {
            return;
        }
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return;
        }
        let show = wide("Abrir ventana");
        let bring = wide("Traer overlay arriba");
        let custom = wide("Modo personalización");
        let quit = wide("Salir");
        AppendMenuW(menu, MF_STRING, CMD_SHOW, show.as_ptr());
        AppendMenuW(menu, MF_STRING, CMD_BRING, bring.as_ptr());
        AppendMenuW(
            menu,
            MF_STRING | if state.custom { MF_CHECKED } else { 0 },
            CMD_CUSTOM,
            custom.as_ptr(),
        );
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        AppendMenuW(menu, MF_STRING, CMD_QUIT, quit.as_ptr());
        let mut pt = POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        SetForegroundWindow(state.tray);
        let cmd = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY,
            pt.x,
            pt.y,
            0,
            state.tray,
            null(),
        );
        DestroyMenu(menu);
        PostMessageW(state.tray, WM_NULL, 0, 0);
        if cmd != 0 {
            handle_command(state, cmd as usize);
        }
        let _ = state.ctx;
    }

    unsafe fn show_main(state: &mut State) {
        if state.main_hwnd.is_null() {
            state.main_hwnd = find_main_window();
        }
        if !state.main_hwnd.is_null() {
            ShowWindow(state.main_hwnd, SW_SHOW);
            SetForegroundWindow(state.main_hwnd);
        }
        state
            .ctx
            .send_viewport_cmd(eframe::egui::ViewportCommand::Visible(true));
        state
            .ctx
            .send_viewport_cmd(eframe::egui::ViewportCommand::Focus);
        state.ctx.request_repaint();
    }

    unsafe extern "system" fn enum_main_windows(hwnd: HWND, lparam: LPARAM) -> i32 {
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid != std::process::id() {
            return 1;
        }
        let mut buf = [0u16; 256];
        let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        if n > 0 {
            let title = String::from_utf16_lossy(&buf[..n as usize]);
            if title.contains("MicStream") && !title.contains("Overlay") {
                *(lparam as *mut HWND) = hwnd;
                return 0;
            }
        }
        1
    }

    unsafe fn find_main_window() -> HWND {
        let mut found: HWND = null_mut();
        EnumWindows(Some(enum_main_windows), &mut found as *mut HWND as LPARAM);
        found
    }

    unsafe fn handle_command(state: &mut State, cmd: usize) {
        match cmd {
            CMD_SHOW => {
                show_main(state);
                let _ = state.events.send(AppEvent::ShowWindow);
            }
            CMD_BRING => {
                apply_config(state);
                SetWindowPos(
                    state.overlay,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
                let _ = state.events.send(AppEvent::BringOverlayFront);
                state.ctx.request_repaint();
            }
            CMD_CUSTOM => {
                state.custom = !state.custom;
                apply_mode(state);
                let _ = state.events.send(AppEvent::CustomMode(state.custom));
                state.ctx.request_repaint();
            }
            CMD_QUIT => {
                let _ = state.events.send(AppEvent::Quit);
                state.ctx.request_repaint();
            }
            _ => {}
        }
    }

    unsafe extern "system" fn overlay_wndproc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match msg {
            WM_TIMER => {
                if let Some(state) = state(hwnd) {
                    let mut shutdown = false;
                    while let Ok(command) = state.rx.try_recv() {
                        match command {
                            OverlayCommand::SetFrame(frame, history, bands) => {
                                state.frame = frame;
                                state.history = history.max(1);
                                state.bands = bands.max(1);
                                state.dirty = true;
                            }
                            OverlayCommand::SetConfig(config) => {
                                state.config = config;
                                apply_config(state);
                                apply_mode(state);
                            }
                            OverlayCommand::SetMode(custom) => {
                                state.custom = custom;
                                apply_mode(state);
                                state.dirty = true;
                            }
                            OverlayCommand::BringToFront => {
                                apply_config(state);
                                SetWindowPos(
                                    state.overlay,
                                    HWND_TOPMOST,
                                    0,
                                    0,
                                    0,
                                    0,
                                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                                );
                            }
                            OverlayCommand::Shutdown => shutdown = true,
                        }
                    }
                    if state.dirty {
                        state.dirty = false;
                        InvalidateRect(state.overlay, null(), 0);
                    }
                    if shutdown {
                        state.quitting = true;
                        if !state.tray.is_null() {
                            DestroyWindow(state.tray);
                        }
                        if !state.overlay.is_null() {
                            DestroyWindow(state.overlay);
                        }
                        PostQuitMessage(0);
                    }
                }
                0
            }
            WM_PAINT => {
                if let Some(state) = state(hwnd) {
                    paint(state);
                }
                0
            }
            WM_ERASEBKGND => 1,
            WM_LBUTTONDOWN => {
                if let Some(state) = state(hwnd) {
                    if state.custom {
                        let x = (lparam & 0xFFFF) as i32;
                        let y = ((lparam >> 16) & 0xFFFF) as i32;
                        let (w, _h) = state.config.logical_size();
                        let gear = x >= w - 28 && y <= 28;
                        if gear {
                            state.gear_hover = true;
                            InvalidateRect(state.overlay, null(), 0);
                        } else {
                            ReleaseCapture();
                            SendMessageW(state.overlay, WM_NCLBUTTONDOWN, HTCAPTION as WPARAM, 0);
                        }
                    }
                }
                0
            }
            WM_LBUTTONUP => {
                if let Some(state) = state(hwnd) {
                    if state.custom {
                        let x = (lparam & 0xFFFF) as i32;
                        let y = ((lparam >> 16) & 0xFFFF) as i32;
                        let (w, _h) = state.config.logical_size();
                        if x >= w - 28 && y <= 28 {
                            let _ = state.events.send(AppEvent::GearClicked);
                            state.ctx.request_repaint();
                        }
                    }
                }
                0
            }
            WM_MOUSEMOVE => {
                if let Some(state) = state(hwnd) {
                    if state.custom {
                        let x = (lparam & 0xFFFF) as i32;
                        let y = ((lparam >> 16) & 0xFFFF) as i32;
                        let (w, _h) = state.config.logical_size();
                        let hover = x >= w - 28 && y <= 28;
                        if hover != state.gear_hover {
                            state.gear_hover = hover;
                            InvalidateRect(state.overlay, null(), 0);
                        }
                        let mut tme: TRACKMOUSEEVENT = zeroed();
                        tme.cbSize = size_of::<TRACKMOUSEEVENT>() as u32;
                        tme.dwFlags = TME_LEAVE;
                        tme.hwndTrack = hwnd;
                        TrackMouseEvent(&mut tme);
                    }
                }
                0
            }
            WM_MOUSELEAVE => {
                if let Some(state) = state(hwnd) {
                    if state.gear_hover {
                        state.gear_hover = false;
                        InvalidateRect(state.overlay, null(), 0);
                    }
                }
                0
            }
            WM_EXITSIZEMOVE => {
                if let Some(state) = state(hwnd) {
                    let mut rect: RECT = zeroed();
                    GetWindowRect(state.overlay, &mut rect);
                    state.config.x = rect.left;
                    state.config.y = rect.top;
                    let _ = state
                        .events
                        .send(AppEvent::OverlayMoved(rect.left, rect.top));
                    state.ctx.request_repaint();
                }
                0
            }
            WM_CLOSE => {
                DestroyWindow(hwnd);
                0
            }
            WM_DESTROY => 0,
            WM_NCCREATE => {
                let cs = lparam as *const CREATESTRUCTW;
                if !cs.is_null() {
                    let state = (*cs).lpCreateParams as *mut State;
                    SetWindowLongPtrW(hwnd, -21, state as isize);
                }
                1
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    unsafe extern "system" fn tray_wndproc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match msg {
            TRAY_MSG => {
                let mouse = lparam as u32;
                if let Some(state) = state(hwnd) {
                    match mouse {
                        WM_LBUTTONUP => {
                            show_main(state);
                            let _ = state.events.send(AppEvent::ShowWindow);
                        }
                        WM_RBUTTONUP | WM_CONTEXTMENU => show_menu(state),
                        _ => {}
                    }
                }
                0
            }
            WM_COMMAND => {
                if let Some(state) = state(hwnd) {
                    handle_command(state, wparam & 0xFFFF);
                }
                0
            }
            WM_CLOSE => {
                DestroyWindow(hwnd);
                0
            }
            WM_DESTROY => 0,
            WM_NCCREATE => {
                let cs = lparam as *const CREATESTRUCTW;
                if !cs.is_null() {
                    let state = (*cs).lpCreateParams as *mut State;
                    SetWindowLongPtrW(hwnd, -21, state as isize);
                }
                1
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    unsafe fn make_icon() -> HICON {
        let size = 32i32;
        let mut bmi: BITMAPINFO = zeroed();
        bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = size;
        bmi.bmiHeader.biHeight = -size;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        let mut bits: *mut c_void = null_mut();
        let color = CreateDIBSection(null_mut(), &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if color.is_null() || bits.is_null() {
            return null_mut();
        }
        let pixels = std::slice::from_raw_parts_mut(bits as *mut u32, (size * size) as usize);
        for y in 0..size {
            let row = &mut pixels[(y * size) as usize..((y + 1) * size) as usize];
            for x in 0..size {
                let fx = x as f32;
                let fy = y as f32;
                let body = (11.0..=21.0).contains(&fx) && (4.0..=18.0).contains(&fy);
                let stem = (15.0..=17.0).contains(&fx) && (17.0..=25.0).contains(&fy);
                let dx = fx - 16.0;
                let dy = fy - 18.0;
                let dist = (dx * dx + dy * dy).sqrt();
                let arc = dy > 0.0 && (dist - 9.0).abs() <= 1.5;
                if body || stem || arc {
                    row[x as usize] = 0x66 | (0x7C << 8) | (0x0E << 16) | (0xFF << 24);
                }
            }
        }
        let mask = CreateBitmap(size, size, 1, 1, null());
        let info = ICONINFO {
            fIcon: 1,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask,
            hbmColor: color,
        };
        let icon = CreateIconIndirect(&info);
        DeleteObject(color);
        DeleteObject(mask);
        icon
    }

    unsafe fn add_tray(state: &mut State) {
        let mut nid: NOTIFYICONDATAW = zeroed();
        nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = state.tray;
        nid.uID = TRAY_ID;
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.uCallbackMessage = TRAY_MSG;
        nid.hIcon = state.icon;
        let tip = wide("MicStream - Receptor UDP");
        let n = tip.len().min(nid.szTip.len());
        nid.szTip[..n].copy_from_slice(&tip[..n]);
        state.tray_valid = Shell_NotifyIconW(NIM_ADD, &nid) != 0;
        if !state.tray_valid {
            tracing::warn!("No se pudo crear el icono de bandeja ({})", GetLastError());
        }
    }

    pub fn run(
        config: OverlayConfig,
        rx: Receiver<OverlayCommand>,
        events: crossbeam_channel::Sender<AppEvent>,
        ctx: eframe::egui::Context,
        stop: Arc<AtomicBool>,
        tray_ok: Arc<AtomicBool>,
    ) -> Result<(), String> {
        unsafe {
            let hinstance = GetModuleHandleW(null());
            let overlay_class = wide("MicStreamOverlayRust");
            let tray_class = wide("MicStreamTrayRust");
            let overlay_wc = WNDCLASSW {
                style: 0,
                lpfnWndProc: Some(overlay_wndproc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: hinstance,
                hIcon: null_mut(),
                hCursor: LoadCursorW(null_mut(), IDC_ARROW),
                hbrBackground: null_mut(),
                lpszMenuName: null(),
                lpszClassName: overlay_class.as_ptr(),
            };
            let tray_wc = WNDCLASSW {
                style: 0,
                lpfnWndProc: Some(tray_wndproc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: hinstance,
                hIcon: null_mut(),
                hCursor: LoadCursorW(null_mut(), IDC_ARROW),
                hbrBackground: null_mut(),
                lpszMenuName: null(),
                lpszClassName: tray_class.as_ptr(),
            };
            RegisterClassW(&overlay_wc);
            RegisterClassW(&tray_wc);

            let icon = make_icon();
            let mut state = Box::new(State {
                overlay: null_mut(),
                tray: null_mut(),
                main_hwnd: null_mut(),
                config,
                custom: false,
                rx,
                events,
                ctx,
                frame: vec![0.0; 16],
                history: 1,
                bands: 16,
                dirty: true,
                gear_hover: false,
                mem_dc: null_mut(),
                bitmap: null_mut(),
                old_bitmap: null_mut(),
                buf_w: 0,
                buf_h: 0,
                bits: null_mut(),
                bmi: zeroed(),
                icon,
                tray_valid: false,
                quitting: false,
            });
            let state_ptr = &mut *state as *mut State;
            let (w, h) = state.config.logical_size();

            let overlay = CreateWindowExW(
                overlay_style(false),
                overlay_class.as_ptr(),
                wide("MicStream Overlay").as_ptr(),
                WS_POPUP,
                state.config.x,
                state.config.y,
                w,
                h,
                null_mut(),
                null_mut(),
                hinstance,
                state_ptr as *mut c_void,
            );
            if overlay.is_null() {
                return Err(format!(
                    "CreateWindowExW overlay falló ({})",
                    GetLastError()
                ));
            }
            state.overlay = overlay;

            let tray = CreateWindowExW(
                0,
                tray_class.as_ptr(),
                wide("MicStream Tray").as_ptr(),
                0,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                null_mut(),
                hinstance,
                state_ptr as *mut c_void,
            );
            state.tray = tray;

            apply_config(&mut state);
            apply_mode(&mut state);
            ShowWindow(overlay, SW_SHOWNOACTIVATE);
            SetTimer(overlay, TIMER_ID, 33, None);
            if !tray.is_null() {
                add_tray(&mut state);
                tray_ok.store(state.tray_valid, Ordering::Relaxed);
            }

            let mut msg: MSG = zeroed();
            while !stop.load(Ordering::Acquire) {
                let ret = GetMessageW(&mut msg, null_mut(), 0, 0);
                if ret <= 0 {
                    break;
                }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }

            if state.tray_valid {
                let mut nid: NOTIFYICONDATAW = zeroed();
                nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
                nid.hWnd = state.tray;
                nid.uID = TRAY_ID;
                Shell_NotifyIconW(NIM_DELETE, &nid);
                state.tray_valid = false;
            }
            if !state.tray.is_null() {
                DestroyWindow(state.tray);
            }
            if !state.overlay.is_null() {
                KillTimer(state.overlay, TIMER_ID);
                DestroyWindow(state.overlay);
            }
            if !state.bitmap.is_null() {
                DeleteObject(state.bitmap);
            }
            if !state.mem_dc.is_null() {
                DeleteDC(state.mem_dc);
            }
            if !state.icon.is_null() {
                windows_sys::Win32::UI::WindowsAndMessaging::DestroyIcon(state.icon);
            }
        }
        Ok(())
    }
}
