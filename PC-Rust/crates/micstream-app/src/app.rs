//! Controlador de la UI Slint y puente con el núcleo de audio.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crossbeam_channel::Receiver;
use micstream_core::audio::{self, devices::device_label, list_output_devices, DeviceInfo};
use micstream_core::eq::{
    self, EqConfig, EqControl, EQ_BANDS, EQ_FREQS_HZ, EQ_MAX_GAIN_DB, EQ_MAX_PREAMP_DB,
    EQ_MIN_GAIN_DB, EQ_MIN_PREAMP_DB, PRESETS,
};
use micstream_core::overlay_cfg::{OverlayConfig, MIN_SIZE};
use micstream_core::paths::data_path;
use micstream_core::profiles::{self, Profile};
use micstream_core::protocol::derive_key;
use micstream_core::session::{Session, SessionConfig, SessionStats};
use serde::{Deserialize, Serialize};
use slint::{ComponentHandle, Model, ModelRc, SharedString, TimerMode, VecModel};

use crate::meter_service::{MeterService, MeterSnapshot, TestTap};
use crate::native::{AppEvent, NativeUi, OverlayCommand};
use crate::{MainWindow, StatPair, StatTile};

const BANDS: usize = 16;
const RATE_HINT: u32 = 48_000;

#[derive(Clone, Copy, PartialEq, Eq)]
enum AudioState {
    Off,
    Waiting,
    On,
}

#[derive(Clone)]
struct EqEntry {
    name: String,
    gains: [f32; EQ_BANDS],
    preamp: f32,
    builtin: bool,
}

#[derive(Clone, Serialize, Deserialize, Default)]
struct SessionMemory {
    profile: String,
    ip: String,
    port: u16,
    device: String,
    rate: u32,
    codec: String,
}

#[derive(Clone, Serialize, Deserialize)]
struct UiConfig {
    always_on_top: bool,
    start_minimized: bool,
    close_to_tray: bool,
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            always_on_top: true,
            start_minimized: false,
            close_to_tray: true,
        }
    }
}

#[derive(Clone, Serialize, Deserialize, Default)]
struct EqProfilesFile {
    profiles: Vec<NamedEq>,
}

#[derive(Clone, Serialize, Deserialize)]
struct NamedEq {
    name: String,
    gains_db: [f32; EQ_BANDS],
    preamp_db: f32,
}

const TILE_DEFS: [(&str, &str, &str); 6] = [
    ("Recibidos/s", "recv_rate", ""),
    ("Perdidos", "dropped", ""),
    ("Underruns", "underruns", ""),
    ("Latencia media", "latency_avg", "ms"),
    ("Deriva ppm", "recv_ppm", ""),
    ("Oculto", "concealed_ms", "ms"),
];

const STAT_FIELDS: [(&str, &str); 23] = [
    ("Activo", "active"),
    ("Recibidos/s", "recv_rate"),
    ("Recibidos", "received"),
    ("Errores auth", "auth_errors"),
    ("Perdidos", "dropped"),
    ("Underruns", "underruns"),
    ("Underruns idle", "underruns_idle"),
    ("Oculto ms", "concealed_ms"),
    ("Velocidad ppm", "speed_ppm"),
    ("Deriva ppm", "recv_ppm"),
    ("Colchón", "jitter_fill"),
    ("Buffer", "buffer"),
    ("Anillo", "ring_usage"),
    ("Anillo pico", "ring_peak_depth"),
    ("Anillo lleno", "ring_dropped_full"),
    ("Espera anillo ms", "ring_wait_ms_avg"),
    ("Rcvbuf KB", "net_rcvbuf_kb"),
    ("Drenaje µs/pkt", "net_drain_us"),
    ("Lat. buffer ms", "latency_buffer_ms"),
    ("Cola ms (real)", "latency_cola_ms"),
    ("sent_ms (deriva)", "latency_last"),
    ("Lat. media ms", "latency_avg"),
    ("Lat. max ms", "latency_max"),
];

pub struct App {
    ui: slint::Weak<MainWindow>,
    weak_self: Weak<RefCell<App>>,
    native: NativeUi,
    events_rx: Receiver<AppEvent>,

    tab: usize,
    entrada_open: bool,
    advanced: bool,

    overlay_cfg: OverlayConfig,
    ov_max_w: i32,
    ov_max_h: i32,
    ov_edit: bool,
    eq_cfg: EqConfig,
    eq_path: PathBuf,
    eq_control: Option<Arc<EqControl>>,
    eq_saved: Vec<NamedEq>,
    eq_profiles_path: PathBuf,
    eq_selected: Option<usize>,

    profiles: Vec<Profile>,
    profiles_path: PathBuf,
    selected: Option<usize>,
    devices: Vec<DeviceInfo>,
    device_idx: usize,
    previous_output: Option<(usize, Vec<DeviceInfo>)>,

    ip: String,
    password: String,
    port: String,
    raw: bool,
    session_valid: bool,
    session_problem: String,

    session: Option<Session>,
    stats: Option<SessionStats>,
    meter_service: Option<MeterService>,
    meters: Arc<Mutex<MeterSnapshot>>,
    test_tap: TestTap,
    test_stream: Option<cpal::Stream>,
    testing: bool,

    audio_state: AudioState,
    starting: bool,
    quit: bool,

    session_memory: SessionMemory,
    session_memory_path: PathBuf,
    ui_config: UiConfig,
    ui_config_path: PathBuf,

    last_stats: Instant,
    drag_origin: Option<(i32, i32, i32, i32)>,

    diag: String,
    chooser_kind: i32,
    toast_timer: slint::Timer,
    eq_save_timer: slint::Timer,
    ov_save_timer: slint::Timer,
    tick_timer: slint::Timer,

    levels: Rc<VecModel<f32>>,
    peaks: Rc<VecModel<f32>>,
    peak_values: [f32; BANDS],
    eq_gains: Rc<VecModel<f32>>,
    eq_labels: Rc<VecModel<SharedString>>,
    eq_freqs: Rc<VecModel<SharedString>>,
    profiles_model: Rc<VecModel<SharedString>>,
    devices_model: Rc<VecModel<SharedString>>,
    eq_profiles_model: Rc<VecModel<SharedString>>,
    chooser_items: Rc<VecModel<SharedString>>,
    tiles: Rc<VecModel<StatTile>>,
    pairs: Rc<VecModel<StatPair>>,
}

impl App {
    pub fn new(
        ui: slint::Weak<MainWindow>,
        native: NativeUi,
        events_rx: Receiver<AppEvent>,
        overlay_cfg: OverlayConfig,
    ) -> Self {
        let eq_path = data_path(eq::EQ_CONFIG_FILE);
        let mut eq_cfg = EqConfig::load(&eq_path);
        eq_cfg.normalize();

        let profiles_path = data_path("profiles.db");
        let profiles = profiles::list_profiles(&profiles_path).unwrap_or_default();
        let devices = list_output_devices();

        let session_memory_path = data_path("last_session.json");
        let session_memory = load_json::<SessionMemory>(&session_memory_path).unwrap_or_default();
        let ui_config_path = data_path("ui_config.json");
        let ui_config = load_json::<UiConfig>(&ui_config_path).unwrap_or_default();

        let selected = profiles
            .iter()
            .position(|p| p.name == session_memory.profile)
            .or(if profiles.is_empty() { None } else { Some(0) });

        let device_idx = devices
            .iter()
            .position(|d| d.name == session_memory.device)
            .unwrap_or_else(|| choose_start_device(&devices));

        let profile = selected.and_then(|i| profiles.get(i));
        let password = profile.map(|p| p.password.clone()).unwrap_or_default();
        let port = profile.map(|p| p.port.to_string()).unwrap_or_else(|| {
            if session_memory.port == 0 {
                "5004".to_string()
            } else {
                session_memory.port.to_string()
            }
        });
        let ip = micstream_core::ip::get_lan_ip();

        let eq_profiles_path = data_path("eq_profiles.json");
        let eq_saved = load_json::<EqProfilesFile>(&eq_profiles_path)
            .unwrap_or_default()
            .profiles;

        let entries = eq_entries(&eq_saved);
        let eq_selected = entries
            .iter()
            .position(|e| gains_match(e.gains, e.preamp, &eq_cfg));

        let levels = Rc::new(VecModel::from(vec![0.0f32; BANDS]));
        let peaks = Rc::new(VecModel::from(vec![0.0f32; BANDS]));
        let eq_gains = Rc::new(VecModel::from(eq_cfg.gains_db.to_vec()));
        let eq_labels = Rc::new(VecModel::from(
            eq_cfg
                .gains_db
                .iter()
                .map(|g| SharedString::from(fmt_db(*g)))
                .collect::<Vec<_>>(),
        ));
        let eq_freqs = Rc::new(VecModel::from(
            EQ_FREQS_HZ
                .iter()
                .map(|f| SharedString::from(freq_label(*f)))
                .collect::<Vec<_>>(),
        ));
        let profiles_model = Rc::new(VecModel::from(Vec::<SharedString>::new()));
        let devices_model = Rc::new(VecModel::from(Vec::<SharedString>::new()));
        let eq_profiles_model = Rc::new(VecModel::from(Vec::<SharedString>::new()));
        let chooser_items = Rc::new(VecModel::from(Vec::<SharedString>::new()));
        let tiles = Rc::new(VecModel::from(
            (0..6)
                .map(|_| StatTile {
                    label: SharedString::default(),
                    value: SharedString::default(),
                })
                .collect::<Vec<_>>(),
        ));
        let pairs = Rc::new(VecModel::from(
            (0..12)
                .map(|_| StatPair {
                    l1: SharedString::default(),
                    v1: SharedString::default(),
                    l2: SharedString::default(),
                    v2: SharedString::default(),
                })
                .collect::<Vec<_>>(),
        ));

        Self {
            ui,
            weak_self: Weak::new(),
            native,
            events_rx,
            tab: 0,
            entrada_open: false,
            advanced: false,
            overlay_cfg,
            ov_max_w: 1920,
            ov_max_h: 1080,
            ov_edit: false,
            eq_cfg,
            eq_path,
            eq_control: None,
            eq_saved,
            eq_profiles_path,
            eq_selected,
            profiles,
            profiles_path,
            selected,
            devices,
            device_idx,
            previous_output: None,
            ip,
            password,
            port,
            raw: false,
            session_valid: true,
            session_problem: String::new(),
            session: None,
            stats: None,
            meter_service: None,
            meters: Arc::new(Mutex::new(MeterSnapshot::default())),
            test_tap: TestTap::default(),
            test_stream: None,
            testing: false,
            audio_state: AudioState::Off,
            starting: false,
            quit: false,
            session_memory,
            session_memory_path,
            ui_config,
            ui_config_path,
            last_stats: Instant::now(),
            drag_origin: None,
            diag: "Pulsa «Ejecutar» para lanzar las comprobaciones.".into(),
            chooser_kind: 0,
            toast_timer: slint::Timer::default(),
            eq_save_timer: slint::Timer::default(),
            ov_save_timer: slint::Timer::default(),
            tick_timer: slint::Timer::default(),
            levels,
            peaks,
            peak_values: [0.0; BANDS],
            eq_gains,
            eq_labels,
            eq_freqs,
            profiles_model,
            devices_model,
            eq_profiles_model,
            chooser_items,
            tiles,
            pairs,
        }
    }

    pub fn after_start(&mut self) {
        if let Some(ui) = self.ui.upgrade() {
            ui.set_password_text(self.password.clone().into());
            ui.set_port_text(self.port.clone().into());
            ui.set_ip_text(self.ip.clone().into());
            ui.set_profile_save_name(self.current_profile_name().into());
            ui.set_eq_save_name(self.eq_default_name().into());
        }
        self.validate();
        if !self.session_valid {
            self.open_entrada(true);
        }
        self.apply_tab(0);
        self.sync_all();
    }

    pub fn start_minimized(&self) -> bool {
        self.ui_config.start_minimized
    }

    pub fn handle_close_request(&mut self) -> bool {
        if self.ui_config.close_to_tray && self.native.tray_available() {
            if let Some(ui) = self.ui.upgrade() {
                let _ = ui.window().hide();
            }
            true
        } else {
            self.request_quit();
            false
        }
    }

    pub fn shutdown(&mut self) {
        if self.quit {
            return;
        }
        self.quit = true;
        self.stop_test();
        self.stop_session();
        let _ = self.eq_cfg.save(&self.eq_path);
        self.save_eq_profiles();
        self.overlay_cfg.save();
        self.save_session_memory();
        self.save_ui_config();
        self.native.shutdown();
    }

    fn request_quit(&mut self) {
        self.shutdown();
        let _ = slint::quit_event_loop();
    }

    pub fn sync_all(&mut self) {
        self.validate();
        self.sync_profiles();
        self.sync_devices();
        self.sync_eq();
        self.sync_overlay();
        self.sync_settings();
        self.sync_session();
        self.sync_audio();
        self.sync_stats();
    }

    fn sync_profiles(&self) {
        self.profiles_model.set_vec(
            self.profiles
                .iter()
                .map(|p| SharedString::from(p.name.clone()))
                .collect::<Vec<_>>(),
        );
        let Some(ui) = self.ui.upgrade() else { return };
        ui.set_profiles(ModelRc::from(self.profiles_model.clone()));
        ui.set_profile_name(self.current_profile_name().into());
        ui.set_profile_index(self.selected.map(|i| i as i32).unwrap_or(-1));
    }

    fn sync_devices(&self) {
        self.devices_model.set_vec(
            self.devices
                .iter()
                .map(|d| SharedString::from(device_label(d)))
                .collect::<Vec<_>>(),
        );
        let Some(ui) = self.ui.upgrade() else { return };
        ui.set_devices(ModelRc::from(self.devices_model.clone()));
        ui.set_device_index(self.device_idx as i32);
        ui.set_device_name(self.current_device_label().into());
    }

    fn sync_session(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        ui.set_session_valid(self.session_valid);
        ui.set_session_problem(self.session_problem.clone().into());
        ui.set_entrada_open(self.entrada_open);
        ui.set_ip_text(self.ip.clone().into());
    }

    fn sync_audio(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let (state, text) = match self.audio_state {
            AudioState::Off => (0, "Apagado"),
            AudioState::Waiting => (1, "Esperando señal"),
            AudioState::On => (2, "Encendido"),
        };
        let listening = self.audio_state != AudioState::Off;
        self.native.send(OverlayCommand::SetState(state as u8));
        ui.set_audio_state(state);
        ui.set_state_text(text.into());
        ui.set_power_on(listening);
        ui.set_power_label(if listening { "Apagar" } else { "Encender" }.into());
        ui.set_power_enabled(listening || self.session_valid);
        ui.set_format_text(self.format_text().into());
        ui.set_output_text(self.current_output_text().into());
        ui.set_latency_text(
            if self.audio_state == AudioState::On {
                self.stat_value("latency_avg")
            } else {
                "—".into()
            }
            .into(),
        );
    }

    fn sync_stats(&self) {
        for (i, (label, key, unit)) in TILE_DEFS.iter().enumerate() {
            let mut value = self.stat_value(key);
            if !unit.is_empty() && value != "—" {
                value.push(' ');
                value.push_str(unit);
            }
            self.tiles.set_row_data(
                i,
                StatTile {
                    label: (*label).into(),
                    value: value.into(),
                },
            );
        }
        for i in 0..12 {
            let a = STAT_FIELDS.get(i * 2);
            let b = STAT_FIELDS.get(i * 2 + 1);
            self.pairs.set_row_data(
                i,
                StatPair {
                    l1: a.map(|(l, _)| *l).unwrap_or("").into(),
                    v1: a
                        .map(|(_, k)| self.stat_value(k))
                        .unwrap_or_default()
                        .into(),
                    l2: b.map(|(l, _)| *l).unwrap_or("").into(),
                    v2: b
                        .map(|(_, k)| self.stat_value(k))
                        .unwrap_or_default()
                        .into(),
                },
            );
        }
        if let Some(ui) = self.ui.upgrade() {
            ui.set_tiles(ModelRc::from(self.tiles.clone()));
            ui.set_stat_pairs(ModelRc::from(self.pairs.clone()));
        }
    }

    fn sync_settings(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        ui.set_pinned(self.ui_config.always_on_top);
        ui.set_start_minimized(self.ui_config.start_minimized);
        ui.set_close_to_tray(self.ui_config.close_to_tray);
        ui.set_advanced(self.advanced);
        ui.set_raw(self.raw);
        ui.set_diag_report(self.diag.clone().into());
    }

    fn sync_overlay(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let opacity = self.overlay_cfg.opacity.clamp(0.2, 1.0);
        let max_w = self.ov_max_w.max(MIN_SIZE);
        let max_h = self.ov_max_h.max(MIN_SIZE);
        let width = self.overlay_cfg.width.clamp(MIN_SIZE, max_w);
        let height = self.overlay_cfg.height.clamp(MIN_SIZE, max_h);
        let vertical = self.overlay_cfg.orientation == "vertical";
        ui.set_ov_opacity(opacity);
        ui.set_ov_opacity_text(format!("{:.0} %", opacity * 100.0).into());
        ui.set_ov_width(width as f32);
        ui.set_ov_height(height as f32);
        ui.set_ov_width_text(format!("{width} px").into());
        ui.set_ov_height_text(format!("{height} px").into());
        ui.set_ov_size_text(format!("{width} × {height}").into());
        ui.set_ov_width_slider(
            ((width - MIN_SIZE) as f32 / (max_w - MIN_SIZE).max(1) as f32).clamp(0.0, 1.0),
        );
        ui.set_ov_height_slider(
            ((height - MIN_SIZE) as f32 / (max_h - MIN_SIZE).max(1) as f32).clamp(0.0, 1.0),
        );
        ui.set_ov_vertical(vertical);
        ui.set_ov_enabled(self.overlay_cfg.enabled);
        ui.set_ov_edit(self.ov_edit);
    }

    fn sync_eq(&self) {
        let entries = eq_entries(&self.eq_saved);
        self.eq_profiles_model.set_vec(
            entries
                .iter()
                .map(|e| SharedString::from(e.name.clone()))
                .collect::<Vec<_>>(),
        );
        for i in 0..EQ_BANDS {
            self.eq_gains.set_row_data(i, self.eq_cfg.gains_db[i]);
            self.eq_labels
                .set_row_data(i, SharedString::from(fmt_db(self.eq_cfg.gains_db[i])));
        }
        let Some(ui) = self.ui.upgrade() else { return };
        ui.set_eq_profiles(ModelRc::from(self.eq_profiles_model.clone()));
        ui.set_eq_gains(ModelRc::from(self.eq_gains.clone()));
        ui.set_eq_labels(ModelRc::from(self.eq_labels.clone()));
        ui.set_eq_freqs(ModelRc::from(self.eq_freqs.clone()));
        ui.set_eq_enabled(self.eq_cfg.enabled);
        ui.set_eq_profile_name(self.current_eq_name(&entries).into());
        ui.set_eq_profile_index(self.eq_selected.map(|i| i as i32).unwrap_or(-1));
        ui.set_eq_delete_enabled(
            self.eq_selected
                .and_then(|i| entries.get(i))
                .map(|e| !e.builtin)
                .unwrap_or(false),
        );
        ui.set_preamp(((self.eq_cfg.preamp_db + 24.0) / 36.0).clamp(0.0, 1.0));
        ui.set_preamp_label(fmt_db(self.eq_cfg.preamp_db).into());
        let (curve, area) = self.build_eq_curve();
        ui.set_eq_curve(curve.into());
        ui.set_eq_area(area.into());
        ui.set_testing(self.testing);
    }

    fn validate(&mut self) {
        let problem = if self.profiles.is_empty() {
            Some("No hay perfiles guardados. Crea uno para empezar.")
        } else if self.selected.is_none() {
            Some("Elige un perfil para continuar.")
        } else if self.password.trim().is_empty() {
            Some("Falta la contraseña del perfil.")
        } else if self.port.trim().parse::<u16>().is_err() {
            Some("El puerto no es válido.")
        } else if self.devices.is_empty() {
            Some("No hay dispositivo de salida.")
        } else {
            None
        };
        self.session_valid = problem.is_none();
        self.session_problem = problem.unwrap_or("").to_string();
    }

    fn current_profile_name(&self) -> String {
        self.selected
            .and_then(|i| self.profiles.get(i))
            .map(|p| p.name.clone())
            .unwrap_or_else(|| "Sin perfil".into())
    }

    fn current_device_label(&self) -> String {
        self.devices
            .get(self.device_idx)
            .map(device_label)
            .unwrap_or_else(|| "Sin salida".into())
    }

    fn current_output_text(&self) -> String {
        let device = if self.audio_state == AudioState::Off {
            self.current_device_label()
        } else {
            self.session
                .as_ref()
                .map(|s| s.device().to_string())
                .unwrap_or_else(|| self.current_device_label())
        };
        device
    }

    fn current_rate(&self) -> u32 {
        self.session
            .as_ref()
            .map(|s| s.output_rate())
            .or(if self.session_memory.rate > 0 {
                Some(self.session_memory.rate)
            } else {
                None
            })
            .or_else(|| {
                self.devices
                    .get(self.device_idx)
                    .map(|d| d.default_rate)
                    .filter(|r| *r > 0)
            })
            .unwrap_or(RATE_HINT)
    }

    fn format_text(&self) -> String {
        let rate = self.current_rate();
        let khz = if rate.is_multiple_of(1000) {
            (rate / 1000).to_string()
        } else {
            format!("{:.1}", rate as f32 / 1000.0)
        };
        let codec = if self.audio_state == AudioState::Off && !self.session_memory.codec.is_empty()
        {
            self.session_memory.codec.clone()
        } else {
            "Opus".into()
        };
        format!("{khz} kHz · {codec}")
    }

    fn current_eq_name(&self, entries: &[EqEntry]) -> String {
        self.eq_selected
            .and_then(|i| entries.get(i))
            .map(|e| e.name.clone())
            .unwrap_or_else(|| "Personalizado".into())
    }

    fn eq_default_name(&self) -> String {
        let entries = eq_entries(&self.eq_saved);
        self.eq_selected
            .and_then(|i| entries.get(i))
            .filter(|e| !e.builtin)
            .map(|e| e.name.clone())
            .unwrap_or_else(|| "Mi perfil".into())
    }

    fn stat_value(&self, key: &str) -> String {
        let Some(stats) = &self.stats else {
            return "—".into();
        };
        let c = &stats.counters;
        match key {
            "active" => if c.active { "Sí" } else { "No" }.into(),
            "recv_rate" => format!("{:.0}", c.recv_rate),
            "received" => c.received.to_string(),
            "auth_errors" => c.auth_errors.to_string(),
            "dropped" => c.dropped.to_string(),
            "underruns" => c.underruns.to_string(),
            "underruns_idle" => c.underruns_idle.to_string(),
            "concealed_ms" => c.concealed_ms.to_string(),
            "speed_ppm" => format!("{:+}", c.speed_ppm),
            "recv_ppm" => format!("{:+}", c.recv_ppm),
            "jitter_fill" => c.jitter_fill.to_string(),
            "buffer" => c.buffer.to_string(),
            "ring_usage" => format!("{}/{}", stats.ring.depth, stats.ring.slots),
            "ring_peak_depth" => stats.ring.peak_depth.to_string(),
            "ring_dropped_full" => stats.ring.dropped_full.to_string(),
            "ring_wait_ms_avg" => format!("{:.2}", stats.ring.wait_ms_avg),
            "net_rcvbuf_kb" => format!("{:.1}", stats.net.rcvbuf as f64 / 1024.0),
            "net_drain_us" => format!("{:.2}", stats.net.drain_us),
            "latency_buffer_ms" => c.latency_buffer_ms.to_string(),
            "latency_cola_ms" => c.latency_cola_ms.to_string(),
            "latency_last" => c.latency_last.to_string(),
            "latency_avg" => c.latency_avg.to_string(),
            "latency_max" => c.latency_max.to_string(),
            _ => "—".into(),
        }
    }

    // ───────── acciones de la ventana ─────────

    fn set_tab(&mut self, tab: usize) {
        if self.tab == 1 && tab != 1 {
            self.stop_test();
        }
        self.tab = tab.min(4);
        self.apply_tab(self.tab);
        self.sync_all();
    }

    fn apply_tab(&mut self, tab: usize) {
        self.tab = tab.min(4);
        if let Some(ui) = self.ui.upgrade() {
            ui.set_tab(self.tab as i32);
            ui.set_entrada_open(self.entrada_open);
            ui.set_advanced(self.advanced);
            let height = match self.tab {
                0 => {
                    if self.entrada_open {
                        720.0
                    } else {
                        440.0
                    }
                }
                1 => 690.0,
                2 => 630.0,
                3 => {
                    if self.advanced {
                        660.0
                    } else {
                        400.0
                    }
                }
                4 => 620.0,
                _ => 440.0,
            };
            ui.window().set_size(slint::LogicalSize::new(500.0, height));
        }
    }

    fn open_entrada(&mut self, open: bool) {
        self.entrada_open = open;
        self.apply_tab(self.tab);
        if let Some(ui) = self.ui.upgrade() {
            ui.set_entrada_open(open);
        }
    }

    fn toggle_entrada(&mut self) {
        self.open_entrada(!self.entrada_open);
    }

    fn toggle_pin(&mut self) {
        self.ui_config.always_on_top = !self.ui_config.always_on_top;
        self.save_ui_config();
        self.sync_settings();
    }

    fn minimize(&mut self) {
        if let Some(ui) = self.ui.upgrade() {
            ui.window().set_minimized(true);
        }
    }

    fn close(&mut self) {
        let _ = self.handle_close_request();
    }

    fn show_window(&mut self) {
        if let Some(ui) = self.ui.upgrade() {
            ui.window().set_minimized(false);
            let _ = ui.window().show();
            self.focus_window(&ui);
        }
    }

    fn handle_events(&mut self) {
        while let Ok(event) = self.events_rx.try_recv() {
            match event {
                AppEvent::ShowWindow => self.show_window(),
                AppEvent::Quit => {
                    self.request_quit();
                    return;
                }
                AppEvent::BringOverlayFront => {
                    self.native.send(OverlayCommand::BringToFront);
                }
                AppEvent::CustomMode(custom) => {
                    self.ov_edit = custom;
                    self.native.send(OverlayCommand::SetMode(custom));
                    self.sync_overlay();
                }
                AppEvent::OverlayMoved(x, y) => {
                    self.overlay_cfg.set_position(x, y);
                }
                AppEvent::OverlayLimits(w, h) => {
                    self.ov_max_w = w.max(MIN_SIZE);
                    self.ov_max_h = h.max(MIN_SIZE);
                    let width = self.overlay_cfg.width.clamp(MIN_SIZE, self.ov_max_w);
                    let height = self.overlay_cfg.height.clamp(MIN_SIZE, self.ov_max_h);
                    if (width, height) != (self.overlay_cfg.width, self.overlay_cfg.height) {
                        self.overlay_cfg.width = width;
                        self.overlay_cfg.height = height;
                        self.native
                            .send(OverlayCommand::SetConfig(self.overlay_cfg.clone()));
                        self.schedule_overlay_save();
                    }
                    self.sync_overlay();
                }
            }
        }
    }

    // ───────── sesión ─────────

    fn toggle_power(&mut self) {
        if self.session.is_some() {
            self.stop_session();
        } else {
            self.start_session();
        }
    }

    fn start_session(&mut self) {
        if self.starting || self.session.is_some() {
            return;
        }
        self.validate();
        if !self.session_valid {
            self.open_entrada(true);
            self.sync_all();
            return;
        }
        let Ok(port) = self.port.trim().parse::<u16>() else {
            self.show_toast("Puerto inválido.");
            return;
        };
        let Some(device) = self.devices.get(self.device_idx) else {
            self.show_toast("Selecciona un dispositivo de salida.");
            return;
        };
        self.starting = true;
        let eq_control = Arc::new(EqControl::new(&self.eq_cfg));
        let cfg = SessionConfig {
            key: derive_key(&self.password),
            port,
            device: Some(device.name.clone()),
            block_ms: 5,
            initial_fill: 3,
            max_fill: 5,
            raw: self.raw,
            eq: Some(Arc::clone(&eq_control)),
            ..SessionConfig::default()
        };
        match Session::start(cfg) {
            Ok(mut session) => {
                let rate = session.output_rate();
                self.eq_control = Some(eq_control);
                self.meters = Arc::new(Mutex::new(MeterSnapshot::default()));
                if let Some(meter_rx) = session.take_meter_consumer() {
                    let vb_rx = session.take_vb_consumer();
                    self.meter_service = Some(MeterService::start(
                        rate,
                        meter_rx,
                        vb_rx,
                        self.native.command_sender(),
                        Arc::clone(&self.meters),
                        Some(self.test_tap.clone()),
                    ));
                }
                self.session = Some(session);
                self.stats = None;
                self.audio_state = AudioState::Waiting;
                self.last_stats = Instant::now();
                self.session_memory = SessionMemory {
                    profile: self.current_profile_name(),
                    ip: self.ip.clone(),
                    port,
                    device: self.current_device_label(),
                    rate,
                    codec: "Opus".into(),
                };
                self.save_session_memory();
                self.start_tick();
                self.sync_all();
            }
            Err(e) => {
                self.show_toast(format!("No se pudo iniciar: {e}"));
                self.audio_state = AudioState::Off;
                self.sync_audio();
            }
        }
        self.starting = false;
    }

    fn stop_session(&mut self) {
        self.stop_test();
        if let Some(mut service) = self.meter_service.take() {
            service.stop();
        }
        if let Some(mut session) = self.session.take() {
            session.stop();
        }
        self.eq_control = None;
        self.meters = Arc::new(Mutex::new(MeterSnapshot::default()));
        self.stats = None;
        self.audio_state = AudioState::Off;
        self.peak_values = [0.0; BANDS];
        for i in 0..BANDS {
            self.levels.set_row_data(i, 0.0);
            self.peaks.set_row_data(i, 0.0);
        }
        self.tick_timer.stop();
        self.sync_all();
    }

    fn start_tick(&mut self) {
        let weak = self.weak_self.clone();
        self.tick_timer
            .start(TimerMode::Repeated, Duration::from_millis(50), move || {
                if let Some(app) = weak.upgrade() {
                    app.borrow_mut().tick();
                }
            });
    }

    fn tick(&mut self) {
        if self.session.is_none() {
            self.tick_timer.stop();
            return;
        }
        if let Ok(snap) = self.meters.lock() {
            for i in 0..BANDS {
                let v = snap.recv.get(i).copied().unwrap_or(0.0).clamp(0.0, 1.0);
                let peak = self.peak_values[i].max(v);
                self.peak_values[i] = (peak - 0.012).max(v);
                self.levels.set_row_data(i, v);
                self.peaks.set_row_data(i, self.peak_values[i]);
            }
        }
        if self.last_stats.elapsed() >= Duration::from_millis(500) {
            self.last_stats = Instant::now();
            if let Some(session) = &self.session {
                self.stats = Some(session.stats());
            }
            let receiving = self
                .stats
                .as_ref()
                .map(|s| s.counters.recv_rate > 0.5 && s.counters.active)
                .unwrap_or(false);
            let new_state = if receiving {
                AudioState::On
            } else {
                AudioState::Waiting
            };
            if new_state != self.audio_state {
                self.audio_state = new_state;
            }
            self.sync_audio();
            self.sync_stats();
        }
    }

    // ───────── perfiles ─────────

    fn select_profile(&mut self, index: usize) {
        let Some(profile) = self.profiles.get(index).cloned() else {
            return;
        };
        self.selected = Some(index);
        self.password = profile.password;
        self.port = profile.port.to_string();
        // La IP del perfil es informativa y puede estar obsoleta: mostramos
        // siempre la IP local actual del equipo.
        self.ip = micstream_core::ip::get_lan_ip();
        if let Some(pos) = self.devices.iter().position(|d| d.name == profile.device) {
            self.device_idx = pos;
        } else if !profile.device.is_empty() {
            if let Some(pos) = self
                .devices
                .iter()
                .position(|d| profile.device.contains(&d.name))
            {
                self.device_idx = pos;
            }
        }
        if let Some(ui) = self.ui.upgrade() {
            ui.set_password_text(self.password.clone().into());
            ui.set_port_text(self.port.clone().into());
            ui.set_ip_text(self.ip.clone().into());
        }
        self.validate();
        self.sync_all();
    }

    fn save_profile(&mut self, name: &str) {
        let name = name.trim();
        if name.is_empty() {
            self.show_toast("El perfil necesita un nombre.");
            return;
        }
        let port = self.port.trim().parse::<u16>().unwrap_or(5004);
        if let Err(e) = profiles::save_profile(
            &self.profiles_path,
            name,
            &self.ip,
            port,
            &self.password,
            &self.current_device_label(),
        ) {
            self.show_toast(format!("No se pudo guardar el perfil: {e}"));
            return;
        }
        self.reload_profiles();
        self.selected = self.profiles.iter().position(|p| p.name == name);
        self.validate();
        self.sync_all();
        self.show_toast(format!("Perfil «{name}» guardado"));
    }

    fn delete_profile(&mut self) {
        let Some(profile) = self.selected.and_then(|i| self.profiles.get(i)).cloned() else {
            return;
        };
        if profiles::delete_profile(&self.profiles_path, &profile.name).is_err() {
            self.show_toast("No se pudo eliminar el perfil.");
            return;
        }
        self.reload_profiles();
        if self.selected.is_some_and(|i| i >= self.profiles.len()) {
            self.selected = if self.profiles.is_empty() {
                None
            } else {
                Some(0)
            };
        }
        let ok = {
            self.validate();
            self.session_valid
        };
        if !ok {
            self.open_entrada(true);
        }
        self.sync_all();
        self.show_toast(format!("Perfil «{}» eliminado", profile.name));
    }

    fn reload_profiles(&mut self) {
        self.profiles = profiles::list_profiles(&self.profiles_path).unwrap_or_default();
        if self.selected.is_none() && !self.profiles.is_empty() {
            self.selected = Some(0);
        }
    }

    fn refresh_devices(&mut self) {
        let current = self.devices.get(self.device_idx).map(|d| d.name.clone());
        self.devices = list_output_devices();
        self.device_idx = current
            .and_then(|name| self.devices.iter().position(|d| d.name == name))
            .unwrap_or_else(|| choose_start_device(&self.devices));
        self.sync_devices();
        self.sync_session();
        self.sync_audio();
    }

    fn session_edited(&mut self) {
        let Some(ui) = self.ui.upgrade() else { return };
        self.password = ui.get_password_text().to_string();
        self.port = ui.get_port_text().to_string();
        self.validate();
        self.sync_session();
        self.sync_audio();
    }

    fn copy_ip(&mut self) {
        #[cfg(windows)]
        {
            if let Ok(mut cb) = arboard::Clipboard::new() {
                if cb.set_text(self.ip.clone()).is_ok() {
                    self.show_toast("IP copiada");
                    return;
                }
            }
            self.show_toast("No se pudo copiar la IP");
        }
        #[cfg(not(windows))]
        self.show_toast(format!("IP: {}", self.ip));
    }

    fn toggle_password(&mut self) {
        if let Some(ui) = self.ui.upgrade() {
            ui.set_show_password(!ui.get_show_password());
        }
    }

    // ───────── selector modal ─────────

    fn show_chooser(&mut self, kind: i32) {
        self.chooser_kind = kind;
        let (title, items, selected) = match kind {
            0 => (
                "Perfil",
                self.profiles
                    .iter()
                    .map(|p| SharedString::from(p.name.clone()))
                    .collect::<Vec<_>>(),
                self.selected.map(|i| i as i32).unwrap_or(-1),
            ),
            1 => (
                "Salida",
                self.devices
                    .iter()
                    .map(|d| SharedString::from(device_label(d)))
                    .collect::<Vec<_>>(),
                self.device_idx as i32,
            ),
            _ => (
                "Perfil de EQ",
                eq_entries(&self.eq_saved)
                    .iter()
                    .map(|e| SharedString::from(e.name.clone()))
                    .collect::<Vec<_>>(),
                self.eq_selected.map(|i| i as i32).unwrap_or(-1),
            ),
        };
        self.chooser_items.set_vec(items);
        if let Some(ui) = self.ui.upgrade() {
            ui.set_chooser_items(ModelRc::from(self.chooser_items.clone()));
            ui.set_chooser_title(title.into());
            ui.set_chooser_selected(selected);
            ui.set_chooser_open(true);
        }
    }

    fn chooser_picked(&mut self, index: i32) {
        if index < 0 {
            return;
        }
        match self.chooser_kind {
            0 => self.select_profile(index as usize),
            1 => {
                self.device_idx = (index as usize).min(self.devices.len().saturating_sub(1));
                self.sync_devices();
                self.sync_session();
                self.sync_audio();
            }
            _ => self.apply_eq_entry(index as usize),
        }
        if let Some(ui) = self.ui.upgrade() {
            ui.set_chooser_open(false);
        }
    }

    fn close_chooser(&mut self) {
        if let Some(ui) = self.ui.upgrade() {
            ui.set_chooser_open(false);
        }
    }

    fn open_profile_save(&mut self) {
        let name = if self.current_profile_name() == "Sin perfil" {
            "Mi perfil".to_string()
        } else {
            self.current_profile_name()
        };
        if let Some(ui) = self.ui.upgrade() {
            ui.set_profile_save_name(name.into());
            ui.set_profile_save_open(true);
        }
    }

    fn close_profile_save(&mut self) {
        if let Some(ui) = self.ui.upgrade() {
            ui.set_profile_save_open(false);
        }
    }

    fn open_eq_save(&mut self) {
        if let Some(ui) = self.ui.upgrade() {
            ui.set_eq_save_name(self.eq_default_name().into());
            ui.set_eq_save_open(true);
        }
    }

    fn close_eq_save(&mut self) {
        if let Some(ui) = self.ui.upgrade() {
            ui.set_eq_save_open(false);
        }
    }

    // ───────── ecualizador ─────────

    fn apply_eq_control(&self) {
        if let Some(control) = &self.eq_control {
            control.apply(&self.eq_cfg);
        }
    }

    fn schedule_eq_save(&mut self) {
        let weak = self.weak_self.clone();
        self.eq_save_timer.start(
            TimerMode::SingleShot,
            Duration::from_millis(350),
            move || {
                if let Some(app) = weak.upgrade() {
                    let app = app.borrow();
                    let _ = app.eq_cfg.save(&app.eq_path);
                }
            },
        );
    }

    fn set_eq_enabled(&mut self, enabled: bool) {
        self.eq_cfg.enabled = enabled;
        self.apply_eq_control();
        self.schedule_eq_save();
        self.sync_eq();
    }

    fn apply_eq_entry(&mut self, index: usize) {
        let entries = eq_entries(&self.eq_saved);
        let Some(entry) = entries.get(index).cloned() else {
            return;
        };
        self.eq_cfg.gains_db = entry.gains;
        self.eq_cfg.preamp_db = entry.preamp;
        self.eq_cfg.enabled = true;
        self.eq_cfg.normalize();
        self.eq_selected = Some(index);
        self.apply_eq_control();
        self.schedule_eq_save();
        self.sync_eq();
        self.sync_audio();
    }

    fn eq_band_drag(&mut self, band: i32, y: f32) {
        let idx = band as usize;
        if idx >= EQ_BANDS {
            return;
        }
        let value = (0.5 - y / 92.0) * 24.0;
        let value = ((value * 2.0).round() / 2.0).clamp(EQ_MIN_GAIN_DB, EQ_MAX_GAIN_DB);
        self.eq_cfg.gains_db[idx] = value;
        self.eq_cfg.normalize();
        self.eq_selected = None;
        self.apply_eq_control();
        self.schedule_eq_save();
        self.sync_eq();
    }

    fn preamp_drag(&mut self, x: f32, width: f32) {
        let t = ((x - 8.0) / (width - 16.0).max(1.0)).clamp(0.0, 1.0);
        let value = -24.0 + t * 36.0;
        self.eq_cfg.preamp_db =
            ((value * 2.0).round() / 2.0).clamp(EQ_MIN_PREAMP_DB, EQ_MAX_PREAMP_DB);
        self.eq_selected = None;
        self.apply_eq_control();
        self.schedule_eq_save();
        self.sync_eq();
    }

    fn eq_flat(&mut self) {
        if let Some(index) = eq_entries(&self.eq_saved)
            .iter()
            .position(|e| e.builtin && e.name == "Plano")
        {
            self.apply_eq_entry(index);
        }
    }

    fn save_eq_profile(&mut self, name: &str) {
        let name = name.trim();
        if name.is_empty() {
            self.show_toast("El perfil necesita un nombre.");
            return;
        }
        let entries = eq_entries(&self.eq_saved);
        if entries
            .iter()
            .any(|e| e.builtin && e.name.eq_ignore_ascii_case(name))
        {
            self.show_toast("Ese nombre ya está en los perfiles de fábrica.");
            return;
        }
        let data = NamedEq {
            name: name.to_string(),
            gains_db: self.eq_cfg.gains_db,
            preamp_db: self.eq_cfg.preamp_db,
        };
        if let Some(pos) = self.eq_saved.iter().position(|p| p.name == name) {
            self.eq_saved[pos] = data;
        } else {
            self.eq_saved.push(data);
        }
        self.save_eq_profiles();
        let entries = eq_entries(&self.eq_saved);
        self.eq_selected = entries.iter().position(|e| !e.builtin && e.name == name);
        self.close_eq_save();
        self.sync_eq();
        self.show_toast(format!("Perfil «{name}» guardado"));
    }

    fn delete_eq_profile(&mut self) {
        let entries = eq_entries(&self.eq_saved);
        let Some(entry) = self.eq_selected.and_then(|i| entries.get(i)).cloned() else {
            return;
        };
        if entry.builtin {
            return;
        }
        self.eq_saved.retain(|p| p.name != entry.name);
        self.eq_selected = None;
        self.save_eq_profiles();
        self.sync_eq();
        self.show_toast(format!("Perfil «{}» eliminado", entry.name));
    }

    fn save_eq_profiles(&self) {
        let file = EqProfilesFile {
            profiles: self.eq_saved.clone(),
        };
        save_json(&self.eq_profiles_path, &file);
    }

    fn build_eq_curve(&self) -> (String, String) {
        let rate = self.current_rate() as f32;
        const W: f32 = 400.0;
        const H: f32 = 132.0;
        const N: usize = 180;
        let mut d = String::with_capacity(2400);
        for i in 0..N {
            let t = i as f32 / (N - 1) as f32;
            let freq = 20.0 * 1000f32.powf(t);
            let db = self.eq_cfg.response_db(rate, freq).clamp(-13.0, 13.0);
            let x = t * W;
            let y = H / 2.0 - (db / 12.0) * (H * 0.40);
            if i == 0 {
                d.push_str(&format!("M {x:.1} {y:.1} "));
            } else {
                d.push_str(&format!("L {x:.1} {y:.1} "));
            }
        }
        let area = format!("{d}L {W} {H} L 0 {H} Z");
        (d, area)
    }

    // ───────── prueba de audio ─────────

    fn toggle_test(&mut self) {
        if self.testing {
            self.stop_test();
            return;
        }
        let Some(session) = self.session.as_ref() else {
            self.show_toast("Enciende la recepción para probar.");
            return;
        };
        let rate = session.output_rate();
        let plan = match audio::select_output(None, Some(rate), 5) {
            Ok(plan) => plan,
            Err(_) => {
                self.show_toast("No se pudo abrir la salida de prueba.");
                return;
            }
        };
        if plan.rate != rate {
            self.show_toast("La salida de prueba no soporta la frecuencia de la sesión.");
            return;
        }
        // El pipeline produce un flujo mono y `build_output` lo replica a todos
        // los canales del dispositivo, así que la prueba también es mono.
        let (tx, mut rx) = rtrb::RingBuffer::<i16>::new(rate as usize * 2);
        if let Ok(mut guard) = self.test_tap.tx.lock() {
            *guard = Some(tx);
        }
        self.test_tap.active.store(true, Ordering::Relaxed);
        let stream = audio::build_output(plan, move |out: &mut [i16]| {
            for slot in out.iter_mut() {
                *slot = rx.pop().unwrap_or(0);
            }
        });
        match stream {
            Ok(stream) => {
                self.test_stream = Some(stream);
                self.testing = true;
                self.sync_eq();
            }
            Err(_) => {
                self.test_tap.active.store(false, Ordering::Relaxed);
                if let Ok(mut guard) = self.test_tap.tx.lock() {
                    *guard = None;
                }
                self.show_toast("No se pudo abrir la salida de prueba.");
            }
        }
    }

    fn stop_test(&mut self) {
        if !self.testing && self.test_stream.is_none() {
            return;
        }
        self.test_tap.active.store(false, Ordering::Relaxed);
        if let Ok(mut guard) = self.test_tap.tx.lock() {
            *guard = None;
        }
        self.test_stream.take();
        self.testing = false;
        self.sync_eq();
    }

    // ───────── overlay y ajustes ─────────

    fn set_overlay_opacity(&mut self, t: f32) {
        let value = 0.2 + t.clamp(0.0, 1.0) * 0.8;
        self.overlay_cfg.opacity = value.clamp(0.2, 1.0);
        self.native
            .send(OverlayCommand::SetConfig(self.overlay_cfg.clone()));
        self.sync_overlay();
        self.schedule_overlay_save();
    }

    fn set_overlay_width(&mut self, t: f32) {
        let max = self.ov_max_w.max(MIN_SIZE);
        let value = MIN_SIZE as f32 + t.clamp(0.0, 1.0) * (max - MIN_SIZE) as f32;
        self.overlay_cfg.width = (value.round() as i32).clamp(MIN_SIZE, max);
        self.native
            .send(OverlayCommand::SetConfig(self.overlay_cfg.clone()));
        self.sync_overlay();
        self.schedule_overlay_save();
    }

    fn set_overlay_height(&mut self, t: f32) {
        let max = self.ov_max_h.max(MIN_SIZE);
        let value = MIN_SIZE as f32 + t.clamp(0.0, 1.0) * (max - MIN_SIZE) as f32;
        self.overlay_cfg.height = (value.round() as i32).clamp(MIN_SIZE, max);
        self.native
            .send(OverlayCommand::SetConfig(self.overlay_cfg.clone()));
        self.sync_overlay();
        self.schedule_overlay_save();
    }

    fn set_overlay_orientation(&mut self, vertical: bool) {
        let orientation = if vertical { "vertical" } else { "horizontal" };
        if self.overlay_cfg.orientation == orientation {
            return;
        }
        std::mem::swap(&mut self.overlay_cfg.width, &mut self.overlay_cfg.height);
        self.overlay_cfg.width = self
            .overlay_cfg
            .width
            .clamp(MIN_SIZE, self.ov_max_w.max(MIN_SIZE));
        self.overlay_cfg.height = self
            .overlay_cfg
            .height
            .clamp(MIN_SIZE, self.ov_max_h.max(MIN_SIZE));
        self.overlay_cfg.orientation = orientation.into();
        self.native
            .send(OverlayCommand::SetConfig(self.overlay_cfg.clone()));
        self.sync_overlay();
        self.schedule_overlay_save();
    }

    fn set_overlay_edit(&mut self, edit: bool) {
        self.ov_edit = edit;
        self.native.send(OverlayCommand::SetMode(edit));
        self.sync_overlay();
    }

    fn set_overlay_enabled(&mut self, enabled: bool) {
        self.overlay_cfg.enabled = enabled;
        self.native
            .send(OverlayCommand::SetConfig(self.overlay_cfg.clone()));
        self.sync_overlay();
        self.schedule_overlay_save();
    }

    /// Persiste la configuración del overlay fuera del arrastre del control
    /// (evita escribir el JSON en cada movimiento del ratón).
    fn schedule_overlay_save(&mut self) {
        let weak = self.weak_self.clone();
        self.ov_save_timer.start(
            TimerMode::SingleShot,
            Duration::from_millis(350),
            move || {
                if let Some(app) = weak.upgrade() {
                    app.borrow().overlay_cfg.save();
                }
            },
        );
    }

    fn set_always_on_top(&mut self, value: bool) {
        self.ui_config.always_on_top = value;
        self.save_ui_config();
        self.sync_settings();
    }

    fn set_start_minimized(&mut self, value: bool) {
        self.ui_config.start_minimized = value;
        self.save_ui_config();
        self.sync_settings();
    }

    fn set_close_to_tray(&mut self, value: bool) {
        self.ui_config.close_to_tray = value;
        self.save_ui_config();
        self.sync_settings();
    }

    fn set_advanced(&mut self, value: bool) {
        self.advanced = value;
        self.apply_tab(self.tab);
        self.sync_settings();
    }

    fn set_raw(&mut self, raw: bool) {
        if self.session.is_some() {
            self.show_toast("Detén la recepción para cambiar entre VB-Cable y altavoces.");
            self.sync_settings();
            return;
        }
        if raw {
            let devices = list_output_devices();
            let Some(pos) = devices
                .iter()
                .position(|d| !micstream_core::audio::devices::is_vb_cable_name(&d.name))
            else {
                self.show_toast("No se encontró un dispositivo de salida físico.");
                return;
            };
            self.previous_output = Some((self.device_idx, self.devices.clone()));
            self.devices = devices;
            self.device_idx = pos;
            self.raw = true;
        } else {
            self.raw = false;
            self.refresh_devices();
            if let Some((idx, devices)) = self.previous_output.take() {
                if idx < devices.len() {
                    self.devices = devices;
                    self.device_idx = idx;
                }
            }
        }
        self.sync_devices();
        self.sync_settings();
        self.sync_session();
    }

    fn run_diag(&mut self) {
        self.diag = crate::selfcheck::run();
        self.sync_settings();
    }

    // ───────── persistencia y utilidades ─────────

    fn save_session_memory(&self) {
        save_json(&self.session_memory_path, &self.session_memory);
    }

    fn save_ui_config(&self) {
        save_json(&self.ui_config_path, &self.ui_config);
    }

    fn show_toast(&mut self, message: impl Into<String>) {
        let Some(ui) = self.ui.upgrade() else { return };
        ui.set_toast_text(SharedString::from(message.into()));
        ui.set_toast_visible(true);
        let weak = self.weak_self.clone();
        self.toast_timer.start(
            TimerMode::SingleShot,
            Duration::from_millis(1900),
            move || {
                if let Some(app) = weak.upgrade() {
                    if let Some(ui) = app.borrow().ui.upgrade() {
                        ui.set_toast_visible(false);
                    }
                }
            },
        );
    }

    #[cfg(windows)]
    fn drag_window_start(&mut self) {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        use windows_sys::Win32::Foundation::{POINT, RECT};
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::SetCapture;
        use windows_sys::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetWindowRect};
        let Some(ui) = self.ui.upgrade() else { return };
        let slint_handle = ui.window().window_handle();
        let Ok(handle) = slint_handle.window_handle() else {
            return;
        };
        if let RawWindowHandle::Win32(w) = handle.as_raw() {
            let hwnd = w.hwnd.get() as *mut core::ffi::c_void;
            unsafe {
                let mut pt = POINT { x: 0, y: 0 };
                let mut rect = RECT {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                };
                if GetCursorPos(&mut pt) == 0 || GetWindowRect(hwnd, &mut rect) == 0 {
                    return;
                }
                SetCapture(hwnd);
                self.drag_origin = Some((pt.x, pt.y, rect.left, rect.top));
            }
        }
    }

    #[cfg(windows)]
    fn drag_window_move(&mut self) {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        use windows_sys::Win32::Foundation::POINT;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetCursorPos, SetWindowPos, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
        };
        let Some((sx, sy, wx, wy)) = self.drag_origin else {
            return;
        };
        let Some(ui) = self.ui.upgrade() else { return };
        let slint_handle = ui.window().window_handle();
        let Ok(handle) = slint_handle.window_handle() else {
            return;
        };
        if let RawWindowHandle::Win32(w) = handle.as_raw() {
            let hwnd = w.hwnd.get() as *mut core::ffi::c_void;
            unsafe {
                let mut pt = POINT { x: 0, y: 0 };
                if GetCursorPos(&mut pt) == 0 {
                    return;
                }
                SetWindowPos(
                    hwnd,
                    std::ptr::null_mut(),
                    wx + (pt.x - sx),
                    wy + (pt.y - sy),
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
        }
    }

    #[cfg(windows)]
    fn drag_window_end(&mut self) {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture;
        self.drag_origin = None;
        unsafe { ReleaseCapture() };
    }

    #[cfg(not(windows))]
    fn drag_window_start(&mut self) {}

    #[cfg(not(windows))]
    fn drag_window_move(&mut self) {}

    #[cfg(not(windows))]
    fn drag_window_end(&mut self) {}

    #[cfg(windows)]
    fn focus_window(&self, ui: &MainWindow) {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        use windows_sys::Win32::UI::WindowsAndMessaging::SetForegroundWindow;
        let slint_handle = ui.window().window_handle();
        if let Ok(handle) = slint_handle.window_handle() {
            if let RawWindowHandle::Win32(w) = handle.as_raw() {
                let hwnd = w.hwnd.get() as *mut core::ffi::c_void;
                unsafe {
                    SetForegroundWindow(hwnd);
                }
            }
        }
    }

    #[cfg(not(windows))]
    fn focus_window(&self, _ui: &MainWindow) {}
}

// ───────── wiring de callbacks ─────────

pub fn wire(ui: &MainWindow, app: &Rc<RefCell<App>>) {
    {
        let a = app.borrow();
        ui.set_levels(ModelRc::from(a.levels.clone()));
        ui.set_peaks(ModelRc::from(a.peaks.clone()));
        ui.set_eq_gains(ModelRc::from(a.eq_gains.clone()));
        ui.set_eq_labels(ModelRc::from(a.eq_labels.clone()));
        ui.set_eq_freqs(ModelRc::from(a.eq_freqs.clone()));
        ui.set_profiles(ModelRc::from(a.profiles_model.clone()));
        ui.set_devices(ModelRc::from(a.devices_model.clone()));
        ui.set_eq_profiles(ModelRc::from(a.eq_profiles_model.clone()));
        ui.set_chooser_items(ModelRc::from(a.chooser_items.clone()));
        ui.set_tiles(ModelRc::from(a.tiles.clone()));
        ui.set_stat_pairs(ModelRc::from(a.pairs.clone()));
    }
    app.borrow_mut().weak_self = Rc::downgrade(app);

    {
        let weak = Rc::downgrade(app);
        ui.on_nav(move |tab| {
            if let Some(a) = weak.upgrade() {
                a.borrow_mut().set_tab(tab.max(0) as usize);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_power(move || {
            if let Some(a) = weak.upgrade() {
                a.borrow_mut().toggle_power();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_toggle_entrada(move || {
            if let Some(a) = weak.upgrade() {
                a.borrow_mut().toggle_entrada();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_copy_ip(move || {
            if let Some(a) = weak.upgrade() {
                a.borrow_mut().copy_ip();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_toggle_password(move || {
            if let Some(a) = weak.upgrade() {
                a.borrow_mut().toggle_password();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_profile_save(move || {
            if let Some(a) = weak.upgrade() {
                a.borrow_mut().open_profile_save();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_profile_delete(move || {
            if let Some(a) = weak.upgrade() {
                a.borrow_mut().delete_profile();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_profile_save_confirm(move |name| {
            if let Some(a) = weak.upgrade() {
                a.borrow_mut().save_profile(&name);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_profile_save_cancel(move || {
            if let Some(a) = weak.upgrade() {
                a.borrow_mut().close_profile_save();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_show_chooser(move |kind| {
            if let Some(a) = weak.upgrade() {
                a.borrow_mut().show_chooser(kind);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_chooser_picked(move |index| {
            if let Some(a) = weak.upgrade() {
                a.borrow_mut().chooser_picked(index);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_chooser_close(move || {
            if let Some(a) = weak.upgrade() {
                a.borrow_mut().close_chooser();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_device_refresh(move || {
            if let Some(a) = weak.upgrade() {
                a.borrow_mut().refresh_devices();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_session_edited(move || {
            if let Some(a) = weak.upgrade() {
                a.borrow_mut().session_edited();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_eq_toggle(move |enabled| {
            if let Some(a) = weak.upgrade() {
                a.borrow_mut().set_eq_enabled(enabled);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_eq_band_drag(move |band, y| {
            if let Some(a) = weak.upgrade() {
                a.borrow_mut().eq_band_drag(band, y);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_preamp_drag(move |x, width| {
            if let Some(a) = weak.upgrade() {
                a.borrow_mut().preamp_drag(x, width);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_eq_test(move || {
            if let Some(a) = weak.upgrade() {
                a.borrow_mut().toggle_test();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_eq_flat(move || {
            if let Some(a) = weak.upgrade() {
                a.borrow_mut().eq_flat();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_eq_save(move || {
            if let Some(a) = weak.upgrade() {
                a.borrow_mut().open_eq_save();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_eq_delete(move || {
            if let Some(a) = weak.upgrade() {
                a.borrow_mut().delete_eq_profile();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_eq_save_confirm(move |name| {
            if let Some(a) = weak.upgrade() {
                a.borrow_mut().save_eq_profile(&name);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_eq_save_cancel(move || {
            if let Some(a) = weak.upgrade() {
                a.borrow_mut().close_eq_save();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_ov_opacity_drag(move |x, width| {
            if let Some(a) = weak.upgrade() {
                let t = ((x - 8.0) / (width - 16.0).max(1.0)).clamp(0.0, 1.0);
                a.borrow_mut().set_overlay_opacity(t);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_ov_width_drag(move |x, width| {
            if let Some(a) = weak.upgrade() {
                let t = ((x - 8.0) / (width - 16.0).max(1.0)).clamp(0.0, 1.0);
                a.borrow_mut().set_overlay_width(t);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_ov_height_drag(move |x, width| {
            if let Some(a) = weak.upgrade() {
                let t = ((x - 8.0) / (width - 16.0).max(1.0)).clamp(0.0, 1.0);
                a.borrow_mut().set_overlay_height(t);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_ov_orient(move |vertical| {
            if let Some(a) = weak.upgrade() {
                a.borrow_mut().set_overlay_orientation(vertical);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_ov_toggle(move |enabled| {
            if let Some(a) = weak.upgrade() {
                a.borrow_mut().set_overlay_enabled(enabled);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_ov_edit_toggle(move |edit| {
            if let Some(a) = weak.upgrade() {
                a.borrow_mut().set_overlay_edit(edit);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_set_always_on_top(move |value| {
            if let Some(a) = weak.upgrade() {
                a.borrow_mut().set_always_on_top(value);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_set_start_minimized(move |value| {
            if let Some(a) = weak.upgrade() {
                a.borrow_mut().set_start_minimized(value);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_set_close_to_tray(move |value| {
            if let Some(a) = weak.upgrade() {
                a.borrow_mut().set_close_to_tray(value);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_set_advanced(move |value| {
            if let Some(a) = weak.upgrade() {
                a.borrow_mut().set_advanced(value);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_set_raw(move |value| {
            if let Some(a) = weak.upgrade() {
                a.borrow_mut().set_raw(value);
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_run_diag(move || {
            if let Some(a) = weak.upgrade() {
                a.borrow_mut().run_diag();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_minimize(move || {
            if let Some(a) = weak.upgrade() {
                a.borrow_mut().minimize();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_close(move || {
            if let Some(a) = weak.upgrade() {
                a.borrow_mut().close();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_toggle_pin(move || {
            if let Some(a) = weak.upgrade() {
                a.borrow_mut().toggle_pin();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_drag_window_start(move || {
            if let Some(a) = weak.upgrade() {
                a.borrow_mut().drag_window_start();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_drag_window_move(move || {
            if let Some(a) = weak.upgrade() {
                a.borrow_mut().drag_window_move();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_drag_window_end(move || {
            if let Some(a) = weak.upgrade() {
                a.borrow_mut().drag_window_end();
            }
        });
    }
    {
        let weak = Rc::downgrade(app);
        ui.on_process_events(move || {
            if let Some(a) = weak.upgrade() {
                a.borrow_mut().handle_events();
            }
        });
    }
}

// ───────── helpers ─────────

fn eq_entries(saved: &[NamedEq]) -> Vec<EqEntry> {
    let mut entries: Vec<EqEntry> = PRESETS
        .iter()
        .map(|p| EqEntry {
            name: p.label.to_string(),
            gains: p.gains_db,
            preamp: p.preamp_db,
            builtin: true,
        })
        .collect();
    entries.extend(saved.iter().map(|p| EqEntry {
        name: p.name.clone(),
        gains: p.gains_db,
        preamp: p.preamp_db,
        builtin: false,
    }));
    entries
}

fn gains_match(gains: [f32; EQ_BANDS], preamp: f32, cfg: &EqConfig) -> bool {
    (preamp - cfg.preamp_db).abs() < 0.05
        && gains
            .iter()
            .zip(cfg.gains_db.iter())
            .all(|(a, b)| (a - b).abs() < 0.05)
}

fn fmt_db(value: f32) -> String {
    if value.abs() < 0.05 {
        "0.0".into()
    } else {
        format!("{value:+.1}")
    }
}

fn freq_label(hz: f32) -> String {
    if hz >= 1000.0 {
        format!("{:.0}k", hz / 1000.0)
    } else {
        format!("{hz:.0}")
    }
}

fn choose_start_device(devices: &[DeviceInfo]) -> usize {
    devices
        .iter()
        .position(|d| micstream_core::audio::devices::is_vb_cable_name(&d.name))
        .or_else(|| {
            devices
                .iter()
                .position(|d| !micstream_core::audio::devices::is_vb_cable_name(&d.name))
        })
        .unwrap_or(0)
}

fn load_json<T: for<'de> Deserialize<'de>>(path: &std::path::Path) -> Option<T> {
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

fn save_json<T: Serialize>(path: &std::path::Path, value: &T) {
    let Ok(text) = serde_json::to_string_pretty(value) else {
        return;
    };
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, text).is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
}
