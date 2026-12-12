//! Ecualizador gráfico de 10 bandas (biquads RBJ en cascada).
//!
//! El procesado vive en el callback de audio: no asigna, no bloquea y no usa
//! funciones trascendentes por muestra. Los coeficientes se recalculan solo
//! cuando la UI publica un cambio (O(bandas) por evento) y el estado se lleva
//! en arrays fijos.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering};

use serde::{Deserialize, Serialize};

use crate::paths::data_path;

pub const EQ_BANDS: usize = 10;
pub const EQ_FREQS_HZ: [f32; EQ_BANDS] = [
    31.0, 63.0, 125.0, 250.0, 500.0, 1_000.0, 2_000.0, 4_000.0, 8_000.0, 16_000.0,
];
pub const EQ_DEFAULT_Q: f32 = 1.41;
pub const EQ_MIN_GAIN_DB: f32 = -12.0;
pub const EQ_MAX_GAIN_DB: f32 = 12.0;
pub const EQ_MIN_PREAMP_DB: f32 = -24.0;
pub const EQ_MAX_PREAMP_DB: f32 = 12.0;
pub const EQ_XFADE_MS: u32 = 12;
pub const EQ_CONFIG_FILE: &str = "eq_config.json";

pub struct EqPreset {
    /// Nombre estable para CLI/JSON (sin acentos).
    pub name: &'static str,
    /// Etiqueta para la UI.
    pub label: &'static str,
    pub gains_db: [f32; EQ_BANDS],
    pub preamp_db: f32,
}

pub const PRESETS: &[EqPreset] = &[
    EqPreset {
        name: "flat",
        label: "Plano",
        gains_db: [0.0; EQ_BANDS],
        preamp_db: 0.0,
    },
    EqPreset {
        name: "voz",
        label: "Voz",
        gains_db: [-3.0, -2.0, 0.0, 1.5, 2.5, 2.5, 1.5, 1.0, 0.0, -2.0],
        preamp_db: -3.0,
    },
    EqPreset {
        name: "podcast",
        label: "Podcast",
        gains_db: [-4.0, -3.0, -1.0, 1.0, 2.0, 2.0, 1.0, 0.0, -1.0, -3.0],
        preamp_db: -4.0,
    },
    EqPreset {
        name: "musica",
        label: "Música",
        gains_db: [2.0, 2.0, 1.0, 0.0, 0.0, 0.0, 1.0, 1.5, 1.0, 0.5],
        preamp_db: -2.0,
    },
    EqPreset {
        name: "graves",
        label: "Graves +",
        gains_db: [6.0, 5.0, 3.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
        preamp_db: -6.0,
    },
    EqPreset {
        name: "agudos",
        label: "Agudos +",
        gains_db: [0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 4.0],
        preamp_db: -4.0,
    },
];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EqConfig {
    pub version: u32,
    pub enabled: bool,
    pub preamp_db: f32,
    pub q: f32,
    pub gains_db: [f32; EQ_BANDS],
}

impl Default for EqConfig {
    fn default() -> Self {
        Self {
            version: 1,
            enabled: false,
            preamp_db: 0.0,
            q: EQ_DEFAULT_Q,
            gains_db: [0.0; EQ_BANDS],
        }
    }
}

impl EqConfig {
    pub fn normalize(&mut self) {
        self.version = 1;
        self.preamp_db = self.preamp_db.clamp(EQ_MIN_PREAMP_DB, EQ_MAX_PREAMP_DB);
        self.q = if self.q.is_finite() {
            self.q.clamp(0.3, 8.0)
        } else {
            EQ_DEFAULT_Q
        };
        for gain in &mut self.gains_db {
            *gain = if gain.is_finite() {
                gain.clamp(EQ_MIN_GAIN_DB, EQ_MAX_GAIN_DB)
            } else {
                0.0
            };
        }
    }

    pub fn is_flat(&self) -> bool {
        self.gains_db.iter().all(|g| g.abs() < 1e-4) && self.preamp_db.abs() < 1e-4
    }

    /// Sin procesado: desactivado o plano. La salida es la identidad exacta.
    pub fn bypassed(&self) -> bool {
        !self.enabled || self.is_flat()
    }

    pub fn default_path() -> PathBuf {
        data_path(EQ_CONFIG_FILE)
    }

    pub fn load_default() -> Self {
        Self::load(&Self::default_path())
    }

    /// Carga tolerante: si el archivo falta o está corrupto devuelve el EQ plano.
    pub fn load(path: &Path) -> Self {
        Self::try_load(path).unwrap_or_default()
    }

    pub fn try_load(path: &Path) -> Option<Self> {
        let text = fs::read_to_string(path).ok()?;
        let mut cfg: Self = serde_json::from_str(&text).ok()?;
        cfg.normalize();
        Some(cfg)
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let mut cfg = self.clone();
        cfg.normalize();
        let text = serde_json::to_string_pretty(&cfg)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, text)?;
        fs::rename(&tmp, path)?;
        Ok(())
    }

    pub fn apply_preset(&mut self, preset: &EqPreset) {
        self.gains_db = preset.gains_db;
        self.preamp_db = preset.preamp_db;
        self.enabled = true;
        self.normalize();
    }

    pub fn from_preset(name: &str) -> Option<Self> {
        let key = name.trim().to_ascii_lowercase();
        let key = if key == "plano" { "flat" } else { key.as_str() };
        let preset = PRESETS.iter().find(|p| p.name == key)?;
        let mut cfg = Self::default();
        cfg.apply_preset(preset);
        Some(cfg)
    }

    pub fn from_name_or_path(value: &str) -> Option<Self> {
        Self::from_preset(value).or_else(|| {
            let path = Path::new(value);
            if path.is_file() {
                Self::try_load(path)
            } else {
                None
            }
        })
    }

    /// Respuesta en magnitud (dB) de la curva completa, incluido el preamp.
    pub fn response_db(&self, rate: f32, freq: f32) -> f32 {
        let fs = rate.max(8_000.0);
        let mut db = self.preamp_db as f64;
        for (i, &gain) in self.gains_db.iter().enumerate() {
            if gain.abs() < 1e-4 {
                continue;
            }
            let biquad = Biquad::peaking(fs, EQ_FREQS_HZ[i], gain, self.q);
            db += biquad.magnitude_db(fs, freq);
        }
        db as f32
    }

    /// Atenuación de preamp que evita clipar con la curva actual.
    pub fn auto_headroom_db(&self, rate: f32) -> f32 {
        let fs = rate.max(8_000.0);
        let max_f = (fs * 0.45).min(20_000.0);
        let mut peak = 0.0f32;
        const POINTS: usize = 240;
        for i in 0..POINTS {
            let t = i as f32 / (POINTS - 1) as f32;
            let f = 20.0 * (max_f / 20.0).powf(t);
            peak = peak.max(self.response_db(fs, f) - self.preamp_db);
        }
        if peak <= 0.0 {
            0.0
        } else {
            let db = (-peak - 0.5).clamp(EQ_MIN_PREAMP_DB, 0.0);
            (db * 10.0).round() / 10.0
        }
    }
}

/// Biquad con coeficientes ya normalizados por a0.
#[derive(Clone, Copy, Debug)]
pub struct Biquad {
    pub b0: f32,
    pub b1: f32,
    pub b2: f32,
    pub a1: f32,
    pub a2: f32,
}

impl Default for Biquad {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Biquad {
    pub const IDENTITY: Self = Self {
        b0: 1.0,
        b1: 0.0,
        b2: 0.0,
        a1: 0.0,
        a2: 0.0,
    };

    /// Peaking EQ RBJ. Los coeficientes se calculan en f64 y se guardan en f32
    /// para no perder precisión en las bandas graves (31–63 Hz).
    pub fn peaking(rate: f32, f0: f32, gain_db: f32, q: f32) -> Self {
        if gain_db.abs() < 1e-4 {
            return Self::IDENTITY;
        }
        let fs = rate.max(8_000.0) as f64;
        let f0 = (f0 as f64).clamp(10.0, fs * 0.45);
        let q = (q as f64).clamp(0.3, 8.0);
        let a = 10f64.powf(gain_db as f64 / 40.0);
        let w0 = std::f64::consts::TAU * f0 / fs;
        let alpha = w0.sin() / (2.0 * q);
        let a0 = 1.0 + alpha / a;
        Self {
            b0: ((1.0 + alpha * a) / a0) as f32,
            b1: ((-2.0 * w0.cos()) / a0) as f32,
            b2: ((1.0 - alpha * a) / a0) as f32,
            a1: ((-2.0 * w0.cos()) / a0) as f32,
            a2: ((1.0 - alpha / a) / a0) as f32,
        }
    }

    #[inline(always)]
    pub fn process(&self, state: &mut BiquadState, x: f32) -> f32 {
        // Forma directa II transpuesta: estable y con estado mínimo.
        let y = self.b0 * x + state.z1;
        state.z1 = self.b1 * x - self.a1 * y + state.z2;
        state.z2 = self.b2 * x - self.a2 * y;
        y
    }

    pub fn magnitude_db(&self, rate: f32, freq: f32) -> f64 {
        let w = std::f64::consts::TAU * freq as f64 / rate.max(8_000.0) as f64;
        let (sin, cos) = w.sin_cos();
        // z^-1 = e^{-jw}
        let zr = cos;
        let zi = -sin;
        let z2r = zr * zr - zi * zi;
        let z2i = 2.0 * zr * zi;
        let b0 = self.b0 as f64;
        let b1 = self.b1 as f64;
        let b2 = self.b2 as f64;
        let a1 = self.a1 as f64;
        let a2 = self.a2 as f64;
        let nr = b0 + b1 * zr + b2 * z2r;
        let ni = b1 * zi + b2 * z2i;
        let dr = 1.0 + a1 * zr + a2 * z2r;
        let di = a1 * zi + a2 * z2i;
        let mag2 = (nr * nr + ni * ni) / (dr * dr + di * di).max(1e-30);
        10.0 * mag2.max(1e-30).log10()
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct BiquadState {
    pub z1: f32,
    pub z2: f32,
}

impl BiquadState {
    #[inline(always)]
    pub fn reset(&mut self) {
        self.z1 = 0.0;
        self.z2 = 0.0;
    }
}

fn db_to_mdb(db: f32) -> i32 {
    (db.clamp(-96.0, 24.0) * 1000.0).round() as i32
}

fn mdb_to_db(mdb: i32) -> f32 {
    mdb as f32 / 1000.0
}

fn q_to_mq(q: f32) -> i32 {
    (q.clamp(0.3, 8.0) * 1000.0).round() as i32
}

fn mq_to_q(mq: i32) -> f32 {
    mq as f32 / 1000.0
}

/// Parámetros compartidos entre la UI y el callback de audio.
///
/// Escritor único (UI) y lector único (audio). La `generation` se publica con
/// `Release` después de las ganancias; si el lector ve una generación nueva,
/// ve todos los valores. Si hay una escritura a medias, `try_read` devuelve
/// `None` y el callback conserva los coeficientes anteriores un bloque más.
#[derive(Debug)]
pub struct EqControl {
    enabled: AtomicBool,
    preamp_mdb: AtomicI32,
    q_mdb: AtomicI32,
    gains_mdb: [AtomicI32; EQ_BANDS],
    generation: AtomicU32,
}

impl EqControl {
    pub fn new(cfg: &EqConfig) -> Self {
        let mut cfg = cfg.clone();
        cfg.normalize();
        Self {
            enabled: AtomicBool::new(cfg.enabled),
            preamp_mdb: AtomicI32::new(db_to_mdb(cfg.preamp_db)),
            q_mdb: AtomicI32::new(q_to_mq(cfg.q)),
            gains_mdb: std::array::from_fn(|i| AtomicI32::new(db_to_mdb(cfg.gains_db[i]))),
            generation: AtomicU32::new(1),
        }
    }

    pub fn generation(&self) -> u32 {
        self.generation.load(Ordering::Acquire)
    }

    pub fn apply(&self, cfg: &EqConfig) {
        let mut cfg = cfg.clone();
        cfg.normalize();
        self.enabled.store(cfg.enabled, Ordering::Relaxed);
        self.preamp_mdb
            .store(db_to_mdb(cfg.preamp_db), Ordering::Relaxed);
        self.q_mdb.store(q_to_mq(cfg.q), Ordering::Relaxed);
        for (slot, gain) in self.gains_mdb.iter().zip(cfg.gains_db) {
            slot.store(db_to_mdb(gain), Ordering::Relaxed);
        }
        self.generation.fetch_add(1, Ordering::Release);
    }

    pub fn snapshot(&self) -> EqConfig {
        let mut cfg = EqConfig {
            enabled: self.enabled.load(Ordering::Acquire),
            preamp_db: mdb_to_db(self.preamp_mdb.load(Ordering::Acquire)),
            q: mq_to_q(self.q_mdb.load(Ordering::Acquire)),
            ..EqConfig::default()
        };
        for (slot, gain) in self.gains_mdb.iter().zip(cfg.gains_db.iter_mut()) {
            *gain = mdb_to_db(slot.load(Ordering::Acquire));
        }
        cfg
    }

    /// Devuelve `(generación, config)` solo si hay un cambio completo y coherente.
    pub fn try_read(&self, last_generation: u32) -> Option<(u32, EqConfig)> {
        let g1 = self.generation.load(Ordering::Acquire);
        if g1 == last_generation {
            return None;
        }
        let mut cfg = EqConfig {
            enabled: self.enabled.load(Ordering::Acquire),
            preamp_db: mdb_to_db(self.preamp_mdb.load(Ordering::Acquire)),
            q: mq_to_q(self.q_mdb.load(Ordering::Acquire)),
            ..EqConfig::default()
        };
        for (slot, gain) in self.gains_mdb.iter().zip(cfg.gains_db.iter_mut()) {
            *gain = mdb_to_db(slot.load(Ordering::Acquire));
        }
        let g2 = self.generation.load(Ordering::Acquire);
        if g2 != g1 {
            // El escritor publicó otra versión mientras leíamos: reintentar en
            // el siguiente bloque, sin esperas ni bucles en el callback.
            return None;
        }
        cfg.normalize();
        Some((g1, cfg))
    }
}

/// Procesador de audio. Arrays fijos: no asigna memoria en `process`.
pub struct EqProcessor {
    rate: u32,
    q: f32,
    preamp: f32,
    prev_preamp: f32,
    enabled: bool,
    prev_enabled: bool,
    gains: [f32; EQ_BANDS],
    coeffs: [Biquad; EQ_BANDS],
    state: [BiquadState; EQ_BANDS],
    prev_coeffs: [Biquad; EQ_BANDS],
    prev_state: [BiquadState; EQ_BANDS],
    last_generation: u32,
    xfade_n: usize,
    xfade_left: usize,
    xfade_table: Vec<f32>,
    bypass: bool,
}

impl EqProcessor {
    pub fn new(rate: u32, cfg: &EqConfig) -> Self {
        let rate = rate.max(8_000);
        let xfade_n = (rate as u64 * EQ_XFADE_MS as u64).div_ceil(1000) as usize;
        let xfade_n = xfade_n.max(2);
        let xfade_table = (0..xfade_n)
            .map(|i| i as f32 / (xfade_n - 1) as f32)
            .collect();
        let mut processor = Self {
            rate,
            q: EQ_DEFAULT_Q,
            preamp: 1.0,
            prev_preamp: 1.0,
            enabled: false,
            prev_enabled: false,
            gains: [0.0; EQ_BANDS],
            coeffs: [Biquad::IDENTITY; EQ_BANDS],
            state: [BiquadState::default(); EQ_BANDS],
            prev_coeffs: [Biquad::IDENTITY; EQ_BANDS],
            prev_state: [BiquadState::default(); EQ_BANDS],
            last_generation: 0,
            xfade_n,
            xfade_left: 0,
            xfade_table,
            bypass: true,
        };
        processor.install(cfg, false);
        processor
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }

    pub fn is_bypassed(&self) -> bool {
        self.bypass && self.xfade_left == 0
    }

    /// Marca la generación ya instalada por `new` para no repetir el trabajo
    /// en el primer callback.
    pub fn set_generation(&mut self, generation: u32) {
        self.last_generation = generation;
    }

    pub fn sync(&mut self, control: &EqControl) {
        if let Some((generation, cfg)) = control.try_read(self.last_generation) {
            self.last_generation = generation;
            self.install(&cfg, true);
        }
    }

    fn install(&mut self, cfg: &EqConfig, crossfade: bool) {
        let mut cfg = cfg.clone();
        cfg.normalize();
        let old_enabled = self.enabled;
        let new_enabled = cfg.enabled && !cfg.is_flat();

        if crossfade && (old_enabled || new_enabled) {
            self.prev_coeffs = self.coeffs;
            self.prev_state = self.state;
            self.prev_enabled = old_enabled;
            self.prev_preamp = self.preamp;
            self.xfade_left = self.xfade_n;
        } else {
            self.prev_enabled = false;
            self.prev_preamp = 1.0;
            self.xfade_left = 0;
            for state in &mut self.state {
                state.reset();
            }
            for state in &mut self.prev_state {
                state.reset();
            }
        }

        // Al reactivar desde bypass el estado viejo ya no representa la señal
        // filtrada: arrancar desde cero y entrar con crossfade.
        if !old_enabled && new_enabled {
            for state in &mut self.state {
                state.reset();
            }
        }

        self.gains = cfg.gains_db;
        self.q = cfg.q;
        self.preamp = 10f32.powf(cfg.preamp_db / 20.0);
        self.enabled = new_enabled;
        self.bypass = !new_enabled;
        for ((coeff, &gain), &freq) in self
            .coeffs
            .iter_mut()
            .zip(self.gains.iter())
            .zip(EQ_FREQS_HZ.iter())
        {
            *coeff = Biquad::peaking(self.rate as f32, freq, gain, self.q);
        }
    }

    pub fn process(&mut self, dst: &mut [i16]) {
        if self.bypass && self.xfade_left == 0 {
            self.flush_denormals();
            return;
        }
        // Sin audio real el pipeline entrega ceros: resetear el estado y salir
        // sin recorrer los filtros. Evita denormales y trabajo inútil en reposo.
        if dst.iter().all(|&s| s == 0) {
            self.reset_state();
            return;
        }

        for sample in dst.iter_mut() {
            let x = *sample as f32;
            let new = if self.enabled {
                let mut y = x * self.preamp;
                for (coeff, state) in self.coeffs.iter().zip(self.state.iter_mut()) {
                    y = coeff.process(state, y);
                }
                y
            } else {
                x
            };

            let y = if self.xfade_left > 0 {
                let index = self.xfade_n - self.xfade_left;
                let w = self.xfade_table[index];
                self.xfade_left -= 1;
                let old = if self.prev_enabled {
                    let mut y = x * self.prev_preamp;
                    for (coeff, state) in self.prev_coeffs.iter().zip(self.prev_state.iter_mut()) {
                        y = coeff.process(state, y);
                    }
                    y
                } else {
                    x
                };
                old + (new - old) * w
            } else {
                new
            };

            *sample = y.round().clamp(-32768.0, 32767.0) as i16;
        }

        if self.xfade_left == 0 {
            self.prev_enabled = false;
        }
        self.flush_denormals();
    }

    fn reset_state(&mut self) {
        for state in &mut self.state {
            state.reset();
        }
        for state in &mut self.prev_state {
            state.reset();
        }
        self.xfade_left = 0;
        self.prev_enabled = false;
    }

    fn flush_denormals(&mut self) {
        for state in &mut self.state {
            if state.z1.abs() < 1e-20 {
                state.z1 = 0.0;
            }
            if state.z2.abs() < 1e-20 {
                state.z2 = 0.0;
            }
        }
        for state in &mut self.prev_state {
            if state.z1.abs() < 1e-20 {
                state.z1 = 0.0;
            }
            if state.z2.abs() < 1e-20 {
                state.z2 = 0.0;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(rate: u32, freq: f32, amp: f32, n: usize) -> Vec<i16> {
        (0..n)
            .map(|i| {
                let t = i as f32 / rate as f32;
                (amp * (std::f32::consts::TAU * freq * t).sin()) as i16
            })
            .collect()
    }

    fn rms(samples: &[i16]) -> f64 {
        let sum: f64 = samples.iter().map(|&s| (s as f64) * (s as f64)).sum();
        (sum / samples.len() as f64).sqrt()
    }

    #[test]
    fn flat_is_identity() {
        let config = EqConfig {
            enabled: true,
            ..EqConfig::default()
        };
        let mut processor = EqProcessor::new(48_000, &config);
        let input = sine(48_000, 1_000.0, 8_000.0, 2_048);
        let mut out = input.clone();
        processor.process(&mut out);
        assert_eq!(out, input);
    }

    #[test]
    fn boost_at_center_doubles_amplitude() {
        let mut config = EqConfig {
            enabled: true,
            ..EqConfig::default()
        };
        config.gains_db[5] = 6.0;
        let mut processor = EqProcessor::new(48_000, &config);
        let input = sine(48_000, 1_000.0, 8_000.0, 9_600);
        let mut out = input.clone();
        processor.process(&mut out);
        let ratio = rms(&out[4_800..]) / rms(&input[4_800..]);
        assert!((ratio - 1.995).abs() < 0.05, "ratio {ratio}");
    }

    #[test]
    fn cut_at_center_quarters_amplitude() {
        let mut config = EqConfig {
            enabled: true,
            ..EqConfig::default()
        };
        config.gains_db[5] = -12.0;
        let mut processor = EqProcessor::new(48_000, &config);
        let input = sine(48_000, 1_000.0, 16_000.0, 9_600);
        let mut out = input.clone();
        processor.process(&mut out);
        let ratio = rms(&out[4_800..]) / rms(&input[4_800..]);
        assert!((ratio - 0.251).abs() < 0.02, "ratio {ratio}");
    }

    #[test]
    fn preamp_clamps_without_wrap() {
        let config = EqConfig {
            enabled: true,
            preamp_db: 12.0,
            ..EqConfig::default()
        };
        let mut processor = EqProcessor::new(48_000, &config);
        let mut out = vec![32_767i16; 64];
        processor.process(&mut out);
        assert!(out.iter().all(|&s| s == 32_767));
        let mut out = vec![-32_768i16; 64];
        processor.process(&mut out);
        assert!(out.iter().all(|&s| s == -32_768));
    }

    #[test]
    fn response_matches_band_gain() {
        let mut config = EqConfig {
            enabled: true,
            ..EqConfig::default()
        };
        config.gains_db[5] = 6.0;
        let db = config.response_db(48_000.0, 1_000.0);
        assert!((db - 6.0).abs() < 0.1, "respuesta en 1 kHz: {db}");
        let far = config.response_db(48_000.0, 20_000.0);
        assert!(far.abs() < 1.0, "respuesta en 20 kHz: {far}");
    }

    #[test]
    fn low_and_high_bands_stay_on_target() {
        let mut config = EqConfig {
            enabled: true,
            ..EqConfig::default()
        };
        config.gains_db[0] = 12.0;
        let low = config.response_db(44_100.0, 31.0);
        assert!((low - 12.0).abs() < 0.2, "31 Hz: {low} dB");

        config.gains_db[0] = 0.0;
        config.gains_db[9] = -12.0;
        let high = config.response_db(44_100.0, 16_000.0);
        assert!((high + 12.0).abs() < 0.3, "16 kHz: {high} dB");
    }

    #[test]
    fn auto_headroom_avoids_positive_peak() {
        let mut config = EqConfig {
            enabled: true,
            ..EqConfig::default()
        };
        config.gains_db[5] = 6.0;
        config.preamp_db = config.auto_headroom_db(48_000.0);
        for i in 0..240 {
            let t = i as f32 / 239.0;
            let freq = 20.0 * (20_000.0f32 / 20.0).powf(t);
            let db = config.response_db(48_000.0, freq);
            assert!(db <= 0.05, "{freq} Hz -> {db} dB");
        }
    }

    #[test]
    fn control_applies_live_changes() {
        let flat = EqConfig {
            enabled: true,
            ..EqConfig::default()
        };
        let control = EqControl::new(&flat);
        let mut processor = EqProcessor::new(48_000, &flat);
        processor.set_generation(control.generation());

        let mut boosted = flat.clone();
        boosted.gains_db[5] = 6.0;
        control.apply(&boosted);

        let input = sine(48_000, 1_000.0, 8_000.0, 12_000);
        let mut out = input.clone();
        processor.sync(&control);
        processor.process(&mut out);
        let ratio = rms(&out[9_600..]) / rms(&input[9_600..]);
        assert!((ratio - 1.995).abs() < 0.05, "ratio {ratio}");
    }

    #[test]
    fn config_roundtrip_and_clamps() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("eq_config.json");
        let mut config = EqConfig {
            enabled: true,
            preamp_db: -3.5,
            ..EqConfig::default()
        };
        config.gains_db[0] = 4.0;
        config.save(&path).unwrap();
        let loaded = EqConfig::load(&path);
        assert!(loaded.enabled);
        assert!((loaded.preamp_db + 3.5).abs() < 1e-4);
        assert!((loaded.gains_db[0] - 4.0).abs() < 1e-4);

        let invalid =
            r#"{"enabled":true,"preamp_db":-100.0,"q":0.0,"gains_db":[100.0,0,0,0,0,0,0,0,0,0]}"#;
        fs::write(&path, invalid).unwrap();
        let loaded = EqConfig::load(&path);
        assert_eq!(loaded.preamp_db, EQ_MIN_PREAMP_DB);
        assert_eq!(loaded.q, 0.3);
        assert_eq!(loaded.gains_db[0], EQ_MAX_GAIN_DB);
    }

    #[test]
    fn presets_parse() {
        assert!(EqConfig::from_preset("voz").is_some());
        assert!(EqConfig::from_preset("Plano").is_some());
        assert!(EqConfig::from_preset("otro").is_none());
        let preset = EqConfig::from_preset("voz").unwrap();
        assert!(preset.enabled);
        assert!(preset.gains_db.iter().any(|&g| g != 0.0));
    }
}
