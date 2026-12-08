use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender};
use eframe::egui;
use micstream_core::audio::{list_output_devices, DeviceInfo};
use micstream_core::eq::{
    EqConfig, EqControl, EQ_BANDS, EQ_FREQS_HZ, EQ_MAX_GAIN_DB, EQ_MAX_PREAMP_DB, EQ_MIN_GAIN_DB,
    EQ_MIN_PREAMP_DB, PRESETS,
};
use micstream_core::overlay_cfg::{OverlayConfig, MAX_WIDTH, MIN_WIDTH};
use micstream_core::paths::data_path;
use micstream_core::profiles::{self, Profile};
use micstream_core::protocol::derive_key;
use micstream_core::session::{Session, SessionConfig, SessionStats};

use crate::meter_service::{MeterService, MeterSnapshot};
use crate::native::{AppEvent, NativeUi, OverlayCommand};
use crate::ui::draw_bars;

const BG: egui::Color32 = egui::Color32::from_rgb(0xF4, 0xF6, 0xF8);
const CARD: egui::Color32 = egui::Color32::from_rgb(0xFF, 0xFF, 0xFF);
const ACCENT: egui::Color32 = egui::Color32::from_rgb(0x0E, 0x7C, 0x66);
const ACCENT_DARK: egui::Color32 = egui::Color32::from_rgb(0x0A, 0x63, 0x51);
const TEXT: egui::Color32 = egui::Color32::from_rgb(0x1F, 0x29, 0x33);
const MUTED: egui::Color32 = egui::Color32::from_rgb(0x6B, 0x72, 0x80);
const BORDER: egui::Color32 = egui::Color32::from_rgb(0xE2, 0xE8, 0xF0);
const WARN: egui::Color32 = egui::Color32::from_rgb(0xB8, 0x86, 0x0B);
const DEFAULT_RATE_HINT: u32 = 48_000;

pub struct MicStreamApp {
    session: Option<Session>,
    stats: Option<SessionStats>,
    events_rx: Receiver<AppEvent>,
    _events_tx: Sender<AppEvent>,
    native: NativeUi,
    overlay_cfg: OverlayConfig,
    eq_cfg: EqConfig,
    eq_path: PathBuf,
    eq_control: Option<Arc<EqControl>>,
    show_eq: bool,
    eq_preset: Option<usize>,
    eq_dirty: Option<Instant>,
    meters: Arc<Mutex<MeterSnapshot>>,
    meter_service: Option<MeterService>,
    custom_mode: bool,
    show_overlay_settings: bool,

    ip: String,
    password: String,
    port: String,
    devices: Vec<DeviceInfo>,
    device_idx: usize,
    prev_device_idx: Option<usize>,
    prev_device_name: Option<String>,
    raw: bool,

    profiles: Vec<Profile>,
    selected_profile: usize,
    profiles_path: PathBuf,
    save_dialog: Option<String>,
    delete_confirm: bool,

    last_stats: Instant,

    status: String,
    status_error: bool,
    error: Option<String>,
    selfcheck: Option<String>,
    starting: bool,
    quit: bool,
}

impl MicStreamApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        configure_style(&cc.egui_ctx);
        let overlay_cfg = OverlayConfig::default_path();
        let eq_path = EqConfig::default_path();
        let eq_cfg = EqConfig::load(&eq_path);
        let (events_tx, events_rx) = crossbeam_channel::unbounded();
        let native = NativeUi::start(overlay_cfg.clone(), events_tx.clone(), cc.egui_ctx.clone());
        let devices = list_output_devices();
        let device_idx = choose_start_device(&devices);
        let profiles_path = data_path("profiles.db");
        let profiles = profiles::list_profiles(&profiles_path).unwrap_or_default();
        Self {
            session: None,
            stats: None,
            events_rx,
            _events_tx: events_tx,
            native,
            overlay_cfg,
            eq_cfg,
            eq_path,
            eq_control: None,
            show_eq: false,
            eq_preset: None,
            eq_dirty: None,
            meters: Arc::new(Mutex::new(MeterSnapshot::default())),
            meter_service: None,
            custom_mode: false,
            show_overlay_settings: false,
            ip: micstream_core::ip::get_lan_ip(),
            password: String::new(),
            port: "5004".into(),
            devices,
            device_idx,
            prev_device_idx: None,
            prev_device_name: None,
            raw: false,
            profiles,
            selected_profile: 0,
            profiles_path,
            save_dialog: None,
            delete_confirm: false,
            last_stats: Instant::now(),
            status: "Detenido".into(),
            status_error: false,
            error: None,
            selfcheck: None,
            starting: false,
            quit: false,
        }
    }

    fn selected_device_label(&self) -> String {
        self.devices
            .get(self.device_idx)
            .map(micstream_core::audio::devices::device_label)
            .unwrap_or_default()
    }

    fn refresh_devices(&mut self) {
        let current = self.devices.get(self.device_idx).map(|d| d.name.clone());
        self.devices = list_output_devices();
        self.device_idx = current
            .and_then(|name| self.devices.iter().position(|d| d.name == name))
            .unwrap_or_else(|| choose_start_device(&self.devices));
    }

    fn set_raw(&mut self, raw: bool) {
        if self.session.is_some() {
            self.error = Some("Detén la recepción para cambiar entre VB-Cable y altavoces.".into());
            return;
        }
        if raw {
            self.prev_device_idx = Some(self.device_idx);
            self.prev_device_name = Some(self.selected_device_label());
            let devices = list_output_devices();
            let Some(pos) = devices
                .iter()
                .position(|d| !micstream_core::audio::devices::is_vb_cable_name(&d.name))
            else {
                self.error = Some("No se encontró un dispositivo de salida físico.".into());
                return;
            };
            self.devices = devices;
            self.device_idx = pos;
            self.raw = true;
        } else {
            self.raw = false;
            self.refresh_devices();
            if let Some(name) = self.prev_device_name.take() {
                if let Some(pos) = self
                    .devices
                    .iter()
                    .position(|d| d.name == name || name.contains(&d.name))
                {
                    self.device_idx = pos;
                }
            } else if let Some(idx) = self.prev_device_idx {
                if idx < self.devices.len() {
                    self.device_idx = idx;
                }
            }
        }
    }

    fn start_session(&mut self) {
        if self.starting {
            return;
        }
        if self.password.is_empty() {
            self.error = Some("Ingresa una contraseña.".into());
            return;
        }
        let Ok(port) = self.port.trim().parse::<u16>() else {
            self.error = Some("Puerto inválido.".into());
            return;
        };
        let Some(device) = self.devices.get(self.device_idx) else {
            self.error = Some("Selecciona un dispositivo de salida.".into());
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
                    let shared = Arc::clone(&self.meters);
                    self.meter_service = Some(MeterService::start(
                        rate,
                        meter_rx,
                        vb_rx,
                        self.native.command_sender(),
                        shared,
                    ));
                }
                self.status = if self.raw {
                    format!("Escuchando en UDP :{port} → altavoces (sin procesar)")
                } else {
                    format!("Escuchando en UDP :{port} → VB-Cable")
                };
                self.status_error = false;
                self.session = Some(session);
            }
            Err(e) => {
                self.status = "Error al iniciar".into();
                self.status_error = true;
                self.error = Some(format!("{e}"));
            }
        }
        self.starting = false;
    }

    fn stop_session(&mut self) {
        if let Some(mut service) = self.meter_service.take() {
            service.stop();
        }
        if let Some(mut session) = self.session.take() {
            session.stop();
        }
        self.eq_control = None;
        self.meters = Arc::new(Mutex::new(MeterSnapshot::default()));
        self.status = "Detenido".into();
        self.status_error = false;
        self.stats = None;
    }

    fn request_quit(&mut self, ctx: &egui::Context) {
        if self.quit {
            return;
        }
        self.quit = true;
        let _ = self.eq_cfg.save(&self.eq_path);
        self.stop_session();
        self.native.shutdown();
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    fn apply_overlay_config(&self) {
        self.native
            .send(OverlayCommand::SetConfig(self.overlay_cfg.clone()));
    }

    /// Publica la config del EQ en la sesión activa (si la hay) y marca el
    /// guardado con debounce.
    fn apply_eq(&mut self) {
        if let Some(control) = &self.eq_control {
            control.apply(&self.eq_cfg);
        }
        self.eq_dirty = Some(Instant::now());
    }

    fn toggle_custom_mode(&mut self) {
        self.custom_mode = !self.custom_mode;
        self.native.send(OverlayCommand::SetMode(self.custom_mode));
    }

    fn handle_events(&mut self, ctx: &egui::Context) {
        while let Ok(event) = self.events_rx.try_recv() {
            match event {
                AppEvent::ShowWindow => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
                AppEvent::Quit => self.request_quit(ctx),
                AppEvent::BringOverlayFront => {
                    self.native.send(OverlayCommand::BringToFront);
                }
                AppEvent::CustomMode(custom) => {
                    self.custom_mode = custom;
                }
                AppEvent::OverlayMoved(x, y) => {
                    self.overlay_cfg.x = x;
                    self.overlay_cfg.y = y;
                    self.overlay_cfg.save();
                }
                AppEvent::GearClicked => {
                    self.show_overlay_settings = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
            }
        }
    }

    fn load_profile(&mut self, index: usize) {
        let Some(profile) = self.profiles.get(index).cloned() else {
            return;
        };
        self.password = profile.password;
        self.port = profile.port.to_string();
        if !profile.ip.is_empty() {
            self.ip = profile.ip;
        }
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
        self.selected_profile = index;
    }

    fn persist_profile(&mut self, name: &str) {
        let port = self.port.trim().parse::<u16>().unwrap_or(5004);
        let device = self.selected_device_label();
        if let Err(e) = profiles::save_profile(
            &self.profiles_path,
            name,
            &self.ip,
            port,
            &self.password,
            &device,
        ) {
            self.error = Some(format!("No se pudo guardar el perfil: {e}"));
            return;
        }
        self.reload_profiles(Some(name));
    }

    fn reload_profiles(&mut self, select: Option<&str>) {
        self.profiles = profiles::list_profiles(&self.profiles_path).unwrap_or_default();
        if let Some(name) = select {
            if let Some(pos) = self.profiles.iter().position(|p| p.name == name) {
                self.selected_profile = pos;
                return;
            }
        }
        if self.selected_profile >= self.profiles.len() {
            self.selected_profile = 0;
        }
    }

    fn delete_selected_profile(&mut self) {
        let Some(profile) = self.profiles.get(self.selected_profile).cloned() else {
            return;
        };
        if let Err(e) = profiles::delete_profile(&self.profiles_path, &profile.name) {
            self.error = Some(format!("No se pudo eliminar el perfil: {e}"));
            return;
        }
        self.reload_profiles(None);
    }

    fn stat(&self, key: &str) -> String {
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

    fn draw_main(&mut self, ui: &mut egui::Ui) {
        let (meter_display, vb_display, delay) = {
            let meters = self.meters.lock().unwrap();
            (meters.recv.clone(), meters.vb.clone(), meters.delay)
        };
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("MicStream")
                    .size(22.0)
                    .strong()
                    .color(TEXT),
            );
            ui.label(egui::RichText::new("Receptor UDP · micrófono del celular → PC").color(MUTED));
        });
        ui.add_space(4.0);

        section(ui, "CONEXIÓN");
        egui::Grid::new("conexion")
            .num_columns(4)
            .spacing([8.0, 4.0])
            .show(ui, |ui| {
                ui.label("Perfil");
                let selected_text = self
                    .profiles
                    .get(self.selected_profile)
                    .map(|p| p.name.clone())
                    .unwrap_or_else(|| "—".into());
                let mut pick = None;
                egui::ComboBox::from_id_salt("profiles")
                    .selected_text(selected_text)
                    .width(180.0)
                    .show_ui(ui, |ui| {
                        for (i, profile) in self.profiles.iter().enumerate() {
                            if ui
                                .selectable_label(self.selected_profile == i, &profile.name)
                                .clicked()
                            {
                                pick = Some(i);
                            }
                        }
                    });
                if ui.button("Guardar").clicked() {
                    self.save_dialog = Some(String::new());
                }
                if ui.button("Eliminar").clicked() && !self.profiles.is_empty() {
                    self.delete_confirm = true;
                }
                ui.end_row();
                if let Some(i) = pick {
                    self.load_profile(i);
                }

                ui.label("IP de este PC");
                ui.label(egui::RichText::new(&self.ip).color(ACCENT).strong());
                ui.end_row();

                ui.label("Contraseña");
                ui.add(
                    egui::TextEdit::singleline(&mut self.password)
                        .password(true)
                        .desired_width(f32::INFINITY),
                );
                ui.end_row();

                ui.label("Puerto UDP");
                ui.add(egui::TextEdit::singleline(&mut self.port).desired_width(90.0));
                ui.end_row();

                ui.label("Salida");
                let mut device_pick = None;
                egui::ComboBox::from_id_salt("device")
                    .selected_text(self.selected_device_label())
                    .width(260.0)
                    .show_ui(ui, |ui| {
                        for (i, device) in self.devices.iter().enumerate() {
                            let label = micstream_core::audio::devices::device_label(device);
                            if ui.selectable_label(self.device_idx == i, label).clicked() {
                                device_pick = Some(i);
                            }
                        }
                    });
                if ui.button("Refrescar").clicked() {
                    self.refresh_devices();
                }
                ui.end_row();
                if let Some(i) = device_pick {
                    self.device_idx = i;
                }

                ui.label("");
                let mut raw = self.raw;
                if ui
                    .checkbox(
                        &mut raw,
                        "Altavoces (sin procesar: ni PLC ni corrección de deriva)",
                    )
                    .changed()
                {
                    self.set_raw(raw);
                }
                ui.end_row();
            });

        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let running = self.session.is_some();
            let text = if running { "Detener" } else { "Iniciar" };
            let button = egui::Button::new(egui::RichText::new(text).color(egui::Color32::WHITE))
                .fill(if running { ACCENT_DARK } else { ACCENT })
                .min_size(egui::vec2(100.0, 28.0));
            if ui.add(button).clicked() {
                if running {
                    self.stop_session();
                } else {
                    self.start_session();
                }
            }
            if ui
                .button(format!(
                    "Modo personalización: {}",
                    if self.custom_mode { "ON" } else { "OFF" }
                ))
                .clicked()
            {
                self.toggle_custom_mode();
            }
            if ui.button("Ajustes overlay").clicked() {
                self.show_overlay_settings = true;
            }
            if ui.button("Ecualizador").clicked() {
                self.show_eq = true;
            }
            if ui.button("Autodiagnóstico").clicked() {
                self.selfcheck = Some(crate::selfcheck::run());
            }
            if ui.button("Salir").clicked() {
                self.request_quit(ui.ctx());
            }
            let color = if self.status_error { WARN } else { MUTED };
            ui.label(egui::RichText::new(&self.status).color(color));
        });

        ui.add_space(6.0);
        ui.separator();
        section(ui, "MEDIDORES");
        ui.label(egui::RichText::new("VB-Cable (lo que escuchan las apps)").color(MUTED));
        draw_bars(ui, &vb_display, 56.0);
        let delay_text = if self.raw {
            "Modo altavoces: sin VB-Cable (audio tal cual llega)".to_string()
        } else if self.session.is_none() {
            "Desfase VB-Cable: —".to_string()
        } else {
            match delay {
                None => "Desfase VB-Cable: midiendo… (espera audio)".to_string(),
                Some((ms, conf)) => {
                    format!("Desfase VB-Cable vs recibido: {ms:.0} ms (confianza {conf:.2})")
                }
            }
        };
        ui.label(egui::RichText::new(delay_text).color(WARN));

        ui.label(egui::RichText::new("Recibido (UDP)").color(MUTED));
        draw_bars(ui, &meter_display, 56.0);

        ui.add_space(6.0);
        ui.separator();
        section(ui, "ESTADÍSTICAS");
        const FIELDS: &[(&str, &str)] = &[
            ("active", "Activo"),
            ("recv_rate", "Recibidos/s"),
            ("received", "Recibidos"),
            ("auth_errors", "Errores auth"),
            ("dropped", "Perdidos"),
            ("underruns", "Underruns"),
            ("underruns_idle", "Underruns idle"),
            ("concealed_ms", "Oculto ms"),
            ("speed_ppm", "Velocidad ppm"),
            ("recv_ppm", "Deriva ppm"),
            ("jitter_fill", "Colchón"),
            ("buffer", "Buffer"),
            ("ring_usage", "Anillo"),
            ("ring_peak_depth", "Anillo pico"),
            ("ring_dropped_full", "Anillo lleno"),
            ("ring_wait_ms_avg", "Espera anillo ms"),
            ("net_rcvbuf_kb", "Rcvbuf KB"),
            ("net_drain_us", "Drenaje µs/pkt"),
            ("latency_buffer_ms", "Lat. buffer ms"),
            ("latency_cola_ms", "Cola ms (real)"),
            ("latency_last", "sent_ms (deriva)"),
            ("latency_avg", "Lat. media ms"),
            ("latency_max", "Lat. max ms"),
        ];
        egui::Grid::new("stats")
            .num_columns(6)
            .spacing([8.0, 2.0])
            .show(ui, |ui| {
                for (i, (key, label)) in FIELDS.iter().enumerate() {
                    ui.label(egui::RichText::new(format!("{label}:")).color(MUTED));
                    ui.label(self.stat(key));
                    if i % 3 == 2 {
                        ui.end_row();
                    }
                }
            });

        ui.add_space(8.0);
        ui.label(
            egui::RichText::new("Los perfiles guardan la contraseña en texto plano (profiles.db).")
                .color(MUTED),
        );
        ui.add_space(4.0);

        if let Some(err) = self.error.clone() {
            let mut open = true;
            egui::Window::new("Error")
                .collapsible(false)
                .resizable(false)
                .open(&mut open)
                .show(ui.ctx(), |ui| {
                    ui.label(err);
                    if ui.button("Cerrar").clicked() {
                        self.error = None;
                    }
                });
            if !open {
                self.error = None;
            }
        }
    }

    fn draw_eq_window(&mut self, ctx: &egui::Context) {
        let mut open = true;
        let mut cfg = self.eq_cfg.clone();
        let mut preset_idx = self.eq_preset;
        let mut changed = false;
        let raw = self.raw;
        let has_control = self.eq_control.is_some();
        let rate = self
            .session
            .as_ref()
            .map(|s| s.output_rate())
            .unwrap_or(DEFAULT_RATE_HINT);

        egui::Window::new("Ecualizador")
            .collapsible(false)
            .resizable(false)
            .default_width(520.0)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    changed |= ui.checkbox(&mut cfg.enabled, "Activo").changed();
                    if ui.button("Plano").clicked() {
                        cfg.gains_db = [0.0; EQ_BANDS];
                        cfg.preamp_db = 0.0;
                        preset_idx = Some(0);
                        changed = true;
                    }
                    let selected = preset_idx
                        .and_then(|i| PRESETS.get(i))
                        .map(|p| p.label)
                        .unwrap_or("Personalizado");
                    egui::ComboBox::from_id_salt("eq_preset")
                        .selected_text(selected)
                        .show_ui(ui, |ui| {
                            for (i, preset) in PRESETS.iter().enumerate() {
                                if ui
                                    .selectable_label(preset_idx == Some(i), preset.label)
                                    .clicked()
                                {
                                    cfg.gains_db = preset.gains_db;
                                    cfg.preamp_db = preset.preamp_db;
                                    cfg.enabled = true;
                                    preset_idx = Some(i);
                                    changed = true;
                                }
                            }
                        });
                    if ui.button("Auto headroom").clicked() {
                        cfg.preamp_db = cfg.auto_headroom_db(rate as f32);
                        changed = true;
                    }
                });

                ui.add_space(4.0);
                let mut preamp = cfg.preamp_db;
                if ui
                    .add(
                        egui::Slider::new(&mut preamp, EQ_MIN_PREAMP_DB..=EQ_MAX_PREAMP_DB)
                            .text("Preamp (dB)"),
                    )
                    .changed()
                {
                    cfg.preamp_db = preamp;
                    changed = true;
                }

                if raw {
                    ui.label(
                        egui::RichText::new(
                            "Modo Altavoces (raw): el EQ está desactivado hasta salir de raw.",
                        )
                        .color(WARN),
                    );
                }

                ui.add_space(6.0);
                ui.spacing_mut().slider_width = 128.0;
                ui.horizontal(|ui| {
                    for (&freq, gain_slot) in EQ_FREQS_HZ.iter().zip(cfg.gains_db.iter_mut()) {
                        ui.vertical(|ui| {
                            ui.label(
                                egui::RichText::new(format!("{:+.0}", *gain_slot))
                                    .size(10.0)
                                    .color(MUTED),
                            );
                            let mut gain = *gain_slot;
                            if ui
                                .add(
                                    egui::Slider::new(&mut gain, EQ_MIN_GAIN_DB..=EQ_MAX_GAIN_DB)
                                        .vertical()
                                        .show_value(false),
                                )
                                .changed()
                            {
                                *gain_slot = gain;
                                preset_idx = None;
                                changed = true;
                            }
                            ui.label(
                                egui::RichText::new(freq_label(freq))
                                    .size(10.0)
                                    .color(MUTED),
                            );
                        });
                    }
                });

                ui.add_space(6.0);
                draw_eq_curve(ui, &cfg, rate);

                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if ui.button("Restablecer").clicked() {
                        cfg.gains_db = [0.0; EQ_BANDS];
                        cfg.preamp_db = 0.0;
                        preset_idx = Some(0);
                        changed = true;
                    }
                    if !has_control {
                        ui.label(
                            egui::RichText::new("Los cambios se aplicarán al iniciar.")
                                .size(10.0)
                                .color(MUTED),
                        );
                    }
                });
            });

        if changed {
            self.eq_cfg = cfg;
            self.eq_preset = preset_idx;
            self.apply_eq();
        }
        if !open {
            let _ = self.eq_cfg.save(&self.eq_path);
            self.eq_dirty = None;
        }
        self.show_eq = open;
    }

    fn draw_modals(&mut self, ctx: &egui::Context) {
        if let Some(mut name) = self.save_dialog.take() {
            let mut save = false;
            let mut cancel = false;
            egui::Window::new("Guardar perfil")
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    ui.label("Nombre del perfil:");
                    ui.text_edit_singleline(&mut name);
                    ui.horizontal(|ui| {
                        if ui.button("Guardar").clicked() {
                            save = true;
                        }
                        if ui.button("Cancelar").clicked() {
                            cancel = true;
                        }
                    });
                });
            if save && !name.trim().is_empty() {
                self.persist_profile(name.trim());
            } else if !cancel {
                self.save_dialog = Some(name);
            }
        }

        if self.delete_confirm {
            let name = self
                .profiles
                .get(self.selected_profile)
                .map(|p| p.name.clone())
                .unwrap_or_default();
            let mut keep = true;
            egui::Window::new("Eliminar perfil")
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    ui.label(format!("¿Eliminar el perfil '{name}'?"));
                    ui.horizontal(|ui| {
                        if ui.button("Eliminar").clicked() {
                            self.delete_selected_profile();
                            keep = false;
                        }
                        if ui.button("Cancelar").clicked() {
                            keep = false;
                        }
                    });
                });
            if !keep {
                self.delete_confirm = false;
            }
        }

        if self.show_eq {
            self.draw_eq_window(ctx);
        }

        if self.show_overlay_settings {
            let mut open = true;
            let mut close = false;
            let mut changed = false;
            egui::Window::new("Ajustes overlay")
                .collapsible(false)
                .resizable(false)
                .open(&mut open)
                .show(ctx, |ui| {
                    let mut opacity = self.overlay_cfg.opacity * 100.0;
                    ui.label(format!("Opacidad: {:.0}%", opacity));
                    if ui
                        .add(egui::Slider::new(&mut opacity, 20.0..=100.0).show_value(false))
                        .changed()
                    {
                        self.overlay_cfg.set_opacity(opacity / 100.0);
                        changed = true;
                    }
                    let mut width = self.overlay_cfg.width;
                    ui.label(format!("Ancho: {} px (mín. {MIN_WIDTH})", width));
                    if ui
                        .add(egui::Slider::new(&mut width, MIN_WIDTH..=MAX_WIDTH).show_value(false))
                        .changed()
                    {
                        self.overlay_cfg.set_width(width);
                        changed = true;
                    }
                    ui.label("Orientación:");
                    let mut vertical = self.overlay_cfg.orientation == "vertical";
                    if ui.radio_value(&mut vertical, false, "Horizontal").changed() {
                        self.overlay_cfg.set_orientation("horizontal");
                        changed = true;
                    }
                    if ui.radio_value(&mut vertical, true, "Vertical").changed() {
                        self.overlay_cfg.set_orientation("vertical");
                        changed = true;
                    }
                    if ui.button("Listo").clicked() {
                        close = true;
                    }
                });
            if close {
                open = false;
            }
            if changed {
                self.apply_overlay_config();
            }
            self.show_overlay_settings = open;
        }

        if let Some(report) = self.selfcheck.clone() {
            let mut open = true;
            let mut close = false;
            egui::Window::new("Autodiagnóstico")
                .collapsible(false)
                .resizable(true)
                .open(&mut open)
                .show(ctx, |ui| {
                    egui::ScrollArea::vertical()
                        .max_height(420.0)
                        .show(ui, |ui| {
                            ui.monospace(report);
                        });
                    if ui.button("Cerrar").clicked() {
                        close = true;
                    }
                });
            if close {
                open = false;
            }
            if !open {
                self.selfcheck = None;
            }
        }
    }
}

impl eframe::App for MicStreamApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.handle_events(ctx);

        if let Some(changed_at) = self.eq_dirty {
            if changed_at.elapsed() >= Duration::from_millis(300) {
                self.eq_dirty = None;
                if let Err(e) = self.eq_cfg.save(&self.eq_path) {
                    self.error = Some(format!("No se pudo guardar el ecualizador: {e}"));
                }
            }
        }

        if self.session.is_some() && self.last_stats.elapsed() >= Duration::from_millis(500) {
            self.last_stats = Instant::now();
            if let Some(session) = self.session.as_ref() {
                self.stats = Some(session.stats());
            }
        }

        if ctx.input(|i| i.viewport().close_requested()) && !self.quit {
            if self.eq_dirty.take().is_some() {
                let _ = self.eq_cfg.save(&self.eq_path);
            }
            if self.native.tray_available() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            } else {
                self.request_quit(ctx);
            }
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        egui::CentralPanel::default()
            .frame(
                egui::Frame::NONE
                    .fill(BG)
                    .inner_margin(egui::Margin::same(14)),
            )
            .show_inside(ui, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| self.draw_main(ui));
            });

        self.draw_modals(ui.ctx());

        // Solo se repinta mientras la ventana está visible. Al ocultarse a la
        // bandeja, los eventos de la UI nativa piden repintado bajo demanda.
        ui.ctx().request_repaint_after(Duration::from_millis(50));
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

fn section(ui: &mut egui::Ui, text: &str) {
    ui.label(egui::RichText::new(text).color(ACCENT).strong().size(11.0));
    ui.add_space(2.0);
}

fn freq_label(hz: f32) -> String {
    if hz >= 1_000.0 {
        format!("{:.0}k", hz / 1_000.0)
    } else {
        format!("{hz:.0}")
    }
}

fn draw_eq_curve(ui: &mut egui::Ui, cfg: &EqConfig, rate: u32) {
    let width = ui.available_width().max(360.0);
    let (response, painter) = ui.allocate_painter(egui::vec2(width, 122.0), egui::Sense::hover());
    let rect = response.rect;
    painter.rect_filled(
        rect,
        egui::CornerRadius::same(4),
        egui::Color32::from_rgb(0xFA, 0xFB, 0xFC),
    );

    let center_y = rect.center().y;
    let half = rect.height() * 0.42;
    let to_y = |db: f32| center_y - (db / EQ_MAX_GAIN_DB).clamp(-1.0, 1.0) * half;

    for db in [-12.0f32, -6.0, 0.0, 6.0, 12.0] {
        let y = to_y(db);
        let color = if db == 0.0 {
            BORDER
        } else {
            egui::Color32::from_rgb(0xEC, 0xF1, 0xF6)
        };
        painter.line_segment(
            [egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)],
            egui::Stroke::new(1.0, color),
        );
    }

    const POINTS: usize = 180;
    let mut points = Vec::with_capacity(POINTS);
    for i in 0..POINTS {
        let t = i as f32 / (POINTS - 1) as f32;
        let freq = 20.0 * (20_000.0f32 / 20.0).powf(t);
        let db = cfg.response_db(rate as f32, freq);
        let x = rect.left() + t * rect.width();
        points.push(egui::pos2(x, to_y(db)));
    }
    painter.add(egui::Shape::line(points, egui::Stroke::new(2.0, ACCENT)));

    let font = egui::FontId::proportional(9.0);
    painter.text(
        rect.left_top() + egui::vec2(4.0, 2.0),
        egui::Align2::LEFT_TOP,
        "+12",
        font.clone(),
        MUTED,
    );
    painter.text(
        rect.left_bottom() + egui::vec2(4.0, -2.0),
        egui::Align2::LEFT_BOTTOM,
        "-12",
        font.clone(),
        MUTED,
    );
    painter.text(
        rect.right_bottom() + egui::vec2(-4.0, -2.0),
        egui::Align2::RIGHT_BOTTOM,
        "20 kHz",
        font,
        MUTED,
    );
}

fn configure_style(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::light();
    visuals.panel_fill = BG;
    visuals.window_fill = CARD;
    visuals.extreme_bg_color = CARD;
    visuals.faint_bg_color = BG;
    visuals.selection.bg_fill = ACCENT;
    visuals.selection.stroke.color = egui::Color32::WHITE;
    visuals.widgets.noninteractive.bg_fill = CARD;
    visuals.widgets.noninteractive.bg_stroke.color = BORDER;
    visuals.widgets.inactive.bg_fill = CARD;
    visuals.widgets.inactive.bg_stroke.color = BORDER;
    visuals.widgets.hovered.bg_fill = egui::Color32::from_rgb(0xE6, 0xF2, 0xEF);
    visuals.widgets.hovered.bg_stroke.color = ACCENT;
    visuals.widgets.active.bg_fill = egui::Color32::from_rgb(0xE6, 0xF2, 0xEF);
    visuals.widgets.active.bg_stroke.color = ACCENT;
    visuals.override_text_color = Some(TEXT);
    ctx.set_visuals(visuals);
    let mut style = (*ctx.global_style()).clone();
    style.spacing.item_spacing = egui::vec2(8.0, 6.0);
    style.spacing.button_padding = egui::vec2(10.0, 5.0);
    ctx.set_global_style(style);
}
