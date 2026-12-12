//! UI nativa Win32: overlay layered click-through y bandeja del sistema.
//!
//! Corre en un hilo propio con su propio bucle de mensajes, independiente de
//! la UI principal. La comunicación es por canales: comandos de la UI al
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
    OverlayLimits(i32, i32),
}

#[derive(Debug)]
pub enum OverlayCommand {
    SetFrame(Vec<f32>, usize, usize),
    SetConfig(OverlayConfig),
    SetState(u8),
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
        wake: Arc<dyn Fn() + Send + Sync>,
    ) -> Self {
        let (tx, rx) = crossbeam_channel::unbounded();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = Arc::clone(&stop);
        let tray_ok = Arc::new(AtomicBool::new(false));
        let tray_ok_thread = Arc::clone(&tray_ok);
        let handle = std::thread::Builder::new()
            .name("MicNativeUi".into())
            .spawn(move || {
                if let Err(e) = win32::run(config, rx, events, wake, stop_thread, tray_ok_thread) {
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
        _wake: Arc<dyn Fn() + Send + Sync>,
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
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
    use windows_sys::Win32::UI::Shell::{
        Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CreateIconIndirect, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
        DestroyMenu, DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW, GetSystemMetrics,
        GetWindowLongPtrW, GetWindowRect, KillTimer, LoadCursorW, LoadImageW, PostMessageW,
        PostQuitMessage, RegisterClassW, SetForegroundWindow, SetLayeredWindowAttributes, SetTimer,
        SetWindowLongPtrW, SetWindowPos, ShowWindow, TrackPopupMenu, TranslateMessage,
        CREATESTRUCTW, HICON, HWND_MESSAGE, HWND_TOPMOST, ICONINFO, IDC_ARROW, IMAGE_ICON,
        LR_DEFAULTCOLOR, LWA_ALPHA, LWA_COLORKEY, MF_CHECKED, MF_SEPARATOR, MF_STRING, MSG,
        SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
        SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW,
        SW_HIDE, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_APP, WM_CAPTURECHANGED, WM_CLOSE,
        WM_COMMAND, WM_CONTEXTMENU, WM_DESTROY, WM_ERASEBKGND, WM_LBUTTONDOWN, WM_LBUTTONUP,
        WM_MOUSEMOVE, WM_NCCREATE, WM_NULL, WM_PAINT, WM_RBUTTONUP, WM_TIMER, WNDCLASSW,
        WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
        WS_POPUP,
    };

    const TIMER_ID: usize = 1;
    const TRAY_ID: u32 = 1;
    const TRAY_MSG: u32 = WM_APP + 1;
    const CMD_SHOW: usize = 100;
    const CMD_BRING: usize = 101;
    const CMD_CUSTOM: usize = 102;
    const CMD_QUIT: usize = 103;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    struct State {
        overlay: HWND,
        tray: HWND,
        config: OverlayConfig,
        custom: bool,
        rx: Receiver<OverlayCommand>,
        events: crossbeam_channel::Sender<AppEvent>,
        wake: Arc<dyn Fn() + Send + Sync>,
        frame: Vec<f32>,
        history: usize,
        bands: usize,
        levels: Vec<f32>,
        targets: Vec<f32>,
        drag_origin: Option<(i32, i32, i32, i32, i32, i32)>,
        app_state: u8,
        dirty: bool,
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
        if !state.config.enabled {
            SetLayeredWindowAttributes(
                state.overlay,
                0x00FF00FF,
                (clamp_opacity(state.config.opacity) * 255.0).round() as u8,
                LWA_ALPHA | LWA_COLORKEY,
            );
            ShowWindow(state.overlay, SW_HIDE);
            return;
        }
        let (cw, ch) = state.config.logical_size();
        let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let screen_w = GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1);
        let screen_h = GetSystemMetrics(SM_CYVIRTUALSCREEN).max(1);
        let w = cw.min(screen_w);
        let h = ch.min(screen_h);
        state.config.width = w;
        state.config.height = h;
        let vw = screen_w.max(w);
        let vh = screen_h.max(h);
        let x = state.config.x.clamp(vx, vx + vw - w);
        let y = state.config.y.clamp(vy, vy + vh - h);
        state.config.x = x;
        state.config.y = y;
        let alpha = (clamp_opacity(state.config.opacity) * 255.0).round() as u8;
        // Las esquinas fuera de la tarjeta redondeada se pintan con este color
        // clave y quedan transparentes, para que el overlay no sea un rectángulo
        // blanco opaco sobre el escritorio.
        SetLayeredWindowAttributes(state.overlay, 0x00FF00FF, alpha, LWA_ALPHA | LWA_COLORKEY);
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

    fn card_inside(x: i32, y: i32, w: i32, h: i32, r: i32) -> bool {
        if x < 0 || y < 0 || x >= w || y >= h {
            return false;
        }
        let r = r.min(w / 2).min(h / 2).max(0);
        let cx = if x < r {
            r
        } else if x >= w - r {
            w - 1 - r
        } else {
            x
        };
        let cy = if y < r {
            r
        } else if y >= h - r {
            h - 1 - r
        } else {
            y
        };
        let dx = x - cx;
        let dy = y - cy;
        dx * dx + dy * dy <= r * r
    }

    /// Barra con las esquinas recortadas 1 px (radio 1), como en la preview.
    fn bar_pixel(x: i32, y: i32, w: i32, h: i32) -> bool {
        if w > 2 && h > 2 {
            !((x == 0 || x == w - 1) && (y == 0 || y == h - 1))
        } else {
            true
        }
    }

    /// Suaviza las barras hacia su nivel objetivo (una interpolación por tick).
    fn advance_levels(state: &mut State) -> bool {
        let n = state.levels.len().min(state.targets.len());
        let mut moving = false;
        for i in 0..n {
            let target = state.targets[i].clamp(0.0, 1.0);
            let current = state.levels[i];
            let next = current + (target - current) * 0.30;
            if (target - next).abs() < 0.004 {
                state.levels[i] = target;
            } else {
                state.levels[i] = next;
                moving = true;
            }
        }
        moving
    }

    unsafe fn render(state: &mut State, hdc: HDC) {
        ensure_buffer(state);
        if state.bits.is_null() || state.bitmap.is_null() {
            return;
        }
        let w = state.buf_w.max(1) as usize;
        let h = state.buf_h.max(1) as usize;
        let bands = state.bands.max(1);

        // Fondo: tarjeta crema redondeada, esquinas con color clave (transparente)
        // y borde de 1 px. El overlay ya no es un rectángulo blanco opaco.
        const KEY: u32 = 0xFFFF00FF;
        const CARD: u32 = 0xFFF9F6EB;
        const BORDER: u32 = 0xFFB9C5D3;
        const LEAF: u32 = 0xFF547326;

        let wi = w as i32;
        let hi = h as i32;
        let radius = 10i32;
        for y in 0..h {
            for x in 0..w {
                let xi = x as i32;
                let yi = y as i32;
                let color = if card_inside(xi, yi, wi, hi, radius) {
                    let edge = !card_inside(xi - 1, yi, wi, hi, radius)
                        || !card_inside(xi + 1, yi, wi, hi, radius)
                        || !card_inside(xi, yi - 1, wi, hi, radius)
                        || !card_inside(xi, yi + 1, wi, hi, radius);
                    if edge {
                        BORDER
                    } else {
                        CARD
                    }
                } else {
                    KEY
                };
                *state.bits.add(y * w + x) = color;
            }
        }

        let pad = 6usize;
        let header_h = 16usize;
        let gap = 1usize;
        let bar_top = (pad + header_h).min(h);
        let bar_bottom = h.saturating_sub(pad);
        let area_w = w.saturating_sub(pad * 2);
        let area_h = bar_bottom.saturating_sub(bar_top);

        if state.config.orientation == "vertical" {
            let row_h = area_h.saturating_sub((bands - 1) * gap) / bands;
            let bar_h = (row_h * 64 / 100).max(1).min(row_h);
            for band in 0..bands {
                let v = state
                    .levels
                    .get(band)
                    .copied()
                    .unwrap_or(0.0)
                    .clamp(0.0, 1.0);
                let bw = ((area_w as f32 * v).round() as usize).min(area_w);
                if bw == 0 || bar_h == 0 {
                    continue;
                }
                let x0 = pad + (area_w - bw) / 2;
                let y0 = bar_top + band * (row_h + gap) + (row_h - bar_h) / 2;
                for ly in 0..bar_h {
                    for lx in 0..bw {
                        if bar_pixel(lx as i32, ly as i32, bw as i32, bar_h as i32) {
                            *state.bits.add((y0 + ly) * w + x0 + lx) = LEAF;
                        }
                    }
                }
            }
        } else {
            let bar_w = area_w.saturating_sub((bands - 1) * gap) / bands;
            let draw_w = (bar_w * 64 / 100).max(1).min(bar_w);
            for band in 0..bands {
                let v = state
                    .levels
                    .get(band)
                    .copied()
                    .unwrap_or(0.0)
                    .clamp(0.0, 1.0);
                let bh = ((area_h as f32 * v).round() as usize).min(area_h);
                if bh == 0 || draw_w == 0 {
                    continue;
                }
                let x0 = pad + band * (bar_w + gap) + (bar_w - draw_w) / 2;
                let y0 = bar_bottom - bh;
                for ly in 0..bh {
                    for lx in 0..draw_w {
                        if bar_pixel(lx as i32, ly as i32, draw_w as i32, bh as i32) {
                            *state.bits.add((y0 + ly) * w + x0 + lx) = LEAF;
                        }
                    }
                }
            }
        }

        // Cabecera compacta: punto de estado + icono de micrófono (sin texto).
        const SKY: u32 = 0xFF5EADF2;
        const GRAY: u32 = 0xFF95A7BB;
        const INK2: u32 = 0xFF4F6B8A;
        let state_color = match state.app_state {
            2 => LEAF,
            1 => SKY,
            _ => GRAY,
        };

        let dot_cx = (pad + 3) as i32;
        let dot_cy = (pad + 8) as i32;
        for dy in -2..=2 {
            for dx in -2..=2 {
                if dx * dx + dy * dy <= 5 {
                    let px = dot_cx + dx;
                    let py = dot_cy + dy;
                    if px >= 0 && py >= 0 && (px as usize) < w && (py as usize) < h {
                        *state.bits.add(py as usize * w + px as usize) = state_color;
                    }
                }
            }
        }

        let mx = (pad + 8) as i32;
        let my = 9i32;
        let bits = state.bits;
        let put = |x: i32, y: i32| {
            if x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < h {
                *bits.add(y as usize * w + x as usize) = INK2;
            }
        };
        // Cápsula
        for yy in 0..6 {
            for xx in 0..3 {
                if (yy == 0 || yy == 5) && (xx == 0 || xx == 2) {
                    continue;
                }
                put(mx + 3 + xx, my + yy);
            }
        }
        // Arco en U
        for yy in 5..9 {
            put(mx + 1, my + yy);
            put(mx + 7, my + yy);
        }
        for xx in 2..7 {
            put(mx + xx, my + 8);
        }
        // Pie
        put(mx + 4, my + 9);
        put(mx + 4, my + 10);
        for xx in 2..7 {
            put(mx + xx, my + 11);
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
        let custom = wide("Editar posición");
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
    }

    unsafe fn show_main(state: &mut State) {
        let _ = state.events.send(AppEvent::ShowWindow);
        (state.wake)();
    }

    unsafe fn handle_command(state: &mut State, cmd: usize) {
        match cmd {
            CMD_SHOW => {
                show_main(state);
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
                (state.wake)();
            }
            CMD_CUSTOM => {
                state.custom = !state.custom;
                apply_mode(state);
                let _ = state.events.send(AppEvent::CustomMode(state.custom));
                (state.wake)();
            }
            CMD_QUIT => {
                let _ = state.events.send(AppEvent::Quit);
                (state.wake)();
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
                                let b = state.bands;
                                let base = state.history.saturating_sub(1) * b;
                                if state.targets.len() != b {
                                    state.targets.resize(b, 0.0);
                                    state.levels.resize(b, 0.0);
                                }
                                for i in 0..b {
                                    state.targets[i] = state
                                        .frame
                                        .get(base + i)
                                        .copied()
                                        .unwrap_or(0.0)
                                        .clamp(0.0, 1.0);
                                }
                                state.dirty = true;
                            }
                            OverlayCommand::SetConfig(config) => {
                                state.config = config;
                                apply_config(state);
                                apply_mode(state);
                            }
                            OverlayCommand::SetState(app_state) => {
                                if state.app_state != app_state {
                                    state.app_state = app_state.min(2);
                                    state.dirty = true;
                                }
                            }
                            OverlayCommand::SetMode(custom) => {
                                if !custom {
                                    ReleaseCapture();
                                    state.drag_origin = None;
                                }
                                state.custom = custom;
                                apply_mode(state);
                                state.dirty = true;
                            }
                            OverlayCommand::BringToFront => {
                                apply_config(state);
                                if state.config.enabled {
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
                            }
                            OverlayCommand::Shutdown => shutdown = true,
                        }
                    }
                    if state.config.enabled && advance_levels(state) {
                        state.dirty = true;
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
                        let mut pt: POINT = zeroed();
                        let mut rect: RECT = zeroed();
                        if GetCursorPos(&mut pt) != 0
                            && GetWindowRect(state.overlay, &mut rect) != 0
                        {
                            state.drag_origin = Some((
                                pt.x,
                                pt.y,
                                rect.left,
                                rect.top,
                                rect.right - rect.left,
                                rect.bottom - rect.top,
                            ));
                            SetCapture(state.overlay);
                        }
                    }
                }
                0
            }
            WM_LBUTTONUP => {
                if let Some(state) = state(hwnd) {
                    if state.drag_origin.take().is_some() {
                        ReleaseCapture();
                        let mut rect: RECT = zeroed();
                        if GetWindowRect(state.overlay, &mut rect) != 0 {
                            state.config.x = rect.left;
                            state.config.y = rect.top;
                            let _ = state
                                .events
                                .send(AppEvent::OverlayMoved(rect.left, rect.top));
                            (state.wake)();
                        }
                    }
                }
                0
            }
            WM_MOUSEMOVE => {
                if let Some(state) = state(hwnd) {
                    if let Some((sx, sy, wx, wy, ww, wh)) = state.drag_origin {
                        let mut pt: POINT = zeroed();
                        if GetCursorPos(&mut pt) != 0 {
                            let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
                            let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
                            let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN);
                            let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN);
                            let nx = (wx + (pt.x - sx)).clamp(vx, vx + (vw - ww).max(0));
                            let ny = (wy + (pt.y - sy)).clamp(vy, vy + (vh - wh).max(0));
                            SetWindowPos(
                                state.overlay,
                                HWND_TOPMOST,
                                nx,
                                ny,
                                0,
                                0,
                                SWP_NOSIZE | SWP_NOACTIVATE,
                            );
                        }
                    }
                }
                0
            }
            WM_CAPTURECHANGED => {
                if let Some(state) = state(hwnd) {
                    state.drag_origin = None;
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
        // Icono embebido en el .exe por build.rs (ID 1). Así la bandeja usa el
        // mismo logo que el Explorador y la barra de tareas, con todos sus
        // tamaños y transparencias. Si el recurso no existe (p. ej. un build de
        // desarrollo sin winres), se dibuja el icono compacto de respaldo.
        let module = GetModuleHandleW(null());
        if !module.is_null() {
            // MAKEINTRESOURCE(1): el ID del icono que embebe build.rs.
            let name = std::ptr::without_provenance::<u16>(1);
            let icon = LoadImageW(module, name, IMAGE_ICON, 32, 32, LR_DEFAULTCOLOR);
            if !icon.is_null() {
                return icon;
            }
        }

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
                    row[x as usize] = 0xFF6380A6;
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
        let tip = wide("MicStream");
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
        wake: Arc<dyn Fn() + Send + Sync>,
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
                config,
                custom: false,
                rx,
                events,
                wake,
                frame: vec![0.0; 16],
                history: 1,
                bands: 16,
                levels: vec![0.0; 16],
                targets: vec![0.0; 16],
                drag_origin: None,
                app_state: 0,
                dirty: true,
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
            let screen_w = GetSystemMetrics(SM_CXVIRTUALSCREEN);
            let screen_h = GetSystemMetrics(SM_CYVIRTUALSCREEN);
            let _ = state
                .events
                .send(AppEvent::OverlayLimits(screen_w, screen_h));
            (state.wake)();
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
