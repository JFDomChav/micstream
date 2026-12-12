//! Pipeline de reproducción: reordenación, Opus, remuestreo, PLC y deriva.
//!
//! Se ejecuta en el callback de audio. La entrada llega ya descifrada desde el
//! hilo de trabajo (`DecryptedPacket`); aquí no se toca la red ni el cifrado.

use std::collections::VecDeque;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use crate::eq::{EqControl, EqProcessor};
use crate::jitter::{JitterBuffer, JitterItem, MAX_PAYLOAD};
use crate::opus::{OpusDecoder, MAX_OPUS_SAMPLES};
use crate::plc::{duplicate_silence, splice_silence, WaveformPLC};
use crate::protocol::{FORMAT_OPUS, FORMAT_PCM16};
use crate::resample::Resampler;
use crate::stats::Counters;

pub const DEFAULT_OUTPUT_RATE: u32 = 44_100;
pub const DEFAULT_INITIAL_FILL: usize = 3;
pub const DEFAULT_MAX_FILL: usize = 5;
pub const DEFAULT_CAPACITY: usize = 64;
pub const DEFAULT_ACTIVE_TIMEOUT: f32 = 1.0;
pub const DEFAULT_TUNE_INTERVAL: f32 = 0.5;
pub const DEFAULT_TUNE_STEP: i32 = 25;
pub const DEFAULT_STABLE_TIME: f32 = 5.0;
pub const MAX_SPEED_PPM: i32 = 1000;
pub const DRIFT_FF_ALPHA: f32 = 0.03;
pub const LEVEL_ALPHA: f32 = 0.15;
pub const DRIFT_DEAD_ZONE: f32 = 1.0;
pub const MAX_TUNE_DELTA_PPM: i32 = 20;
pub const OUTPUT_BUFFER_MAX_MS: u32 = 40;
pub const DEFAULT_MAX_PACKET_AGE_MS: u32 = 2000;
pub const DEFAULT_MAX_JITTER_MS: u32 = 1000;
pub const DEFAULT_TRIM_MS: u32 = 10;
pub const DEFAULT_SILENCE_RMS: i32 = 200;
pub const MAX_CONCEAL_GAP: u32 = 8;
pub const TRIM_HYSTERESIS: usize = 2;
/// Crossfade lineal al recortar el búfer de salida (no en el empalme de silencios).
pub const DEFAULT_CROSSFADE_MS: f32 = 10.0;
/// Fade-in / fade-out al abrir y cerrar el stream.
pub const DEFAULT_FADE_MS: f32 = 5.0;
/// Paso-alto de un polo para quitar el «pop» grave (continua).
pub const DEFAULT_DC_HZ: f32 = 20.0;

#[derive(Clone)]
pub struct DecryptedPacket {
    pub seq: u32,
    pub sample_rate: u32,
    pub format: u8,
    pub sent_ms: u64,
    pub recv_at: Instant,
    pub len: usize,
    pub data: [u8; MAX_PAYLOAD],
}

impl DecryptedPacket {
    pub fn new(
        seq: u32,
        sample_rate: u32,
        format: u8,
        sent_ms: u64,
        recv_at: Instant,
        payload: &[u8],
    ) -> Option<Self> {
        if payload.len() > MAX_PAYLOAD {
            return None;
        }
        let mut data = [0u8; MAX_PAYLOAD];
        data[..payload.len()].copy_from_slice(payload);
        Some(Self {
            seq,
            sample_rate,
            format,
            sent_ms,
            recv_at,
            len: payload.len(),
            data,
        })
    }

    pub fn payload(&self) -> &[u8] {
        &self.data[..self.len]
    }
}

#[derive(Debug, Clone)]
pub struct PipelineConfig {
    pub output_rate: u32,
    pub initial_fill: usize,
    pub max_fill: usize,
    pub capacity: usize,
    pub active_timeout: f32,
    pub tune_interval_s: f32,
    pub tune_step_ppm: i32,
    pub stable_time: f32,
    pub max_packet_age_ms: u32,
    pub max_jitter_ms: u32,
    pub trim_ms: u32,
    pub silence_rms: i32,
    /// Duración del crossfade lineal al recortar el búfer (0 lo desactiva).
    pub crossfade_ms: f32,
    /// Duración del fade-in y fade-out del stream (0 lo desactiva).
    pub fade_ms: f32,
    /// Corte del paso-alto que elimina la continua (0 lo desactiva).
    pub dc_hz: f32,
    pub raw: bool,
    /// Tamaño real del callback de audio en ms (cpal/WASAPI puede ignorar el
    /// bloque solicitado). Se usa para dimensionar el colchón de arranque.
    pub block_ms: f32,
    /// Control del ecualizador compartido con la UI (None = sin EQ).
    pub eq: Option<Arc<EqControl>>,
}

impl Default for PipelineConfig {
    fn default() -> Self {
        Self {
            output_rate: DEFAULT_OUTPUT_RATE,
            initial_fill: DEFAULT_INITIAL_FILL,
            max_fill: DEFAULT_MAX_FILL,
            capacity: DEFAULT_CAPACITY,
            active_timeout: DEFAULT_ACTIVE_TIMEOUT,
            tune_interval_s: DEFAULT_TUNE_INTERVAL,
            tune_step_ppm: DEFAULT_TUNE_STEP,
            stable_time: DEFAULT_STABLE_TIME,
            max_packet_age_ms: DEFAULT_MAX_PACKET_AGE_MS,
            max_jitter_ms: DEFAULT_MAX_JITTER_MS,
            trim_ms: DEFAULT_TRIM_MS,
            silence_rms: DEFAULT_SILENCE_RMS,
            crossfade_ms: DEFAULT_CROSSFADE_MS,
            fade_ms: DEFAULT_FADE_MS,
            dc_hz: DEFAULT_DC_HZ,
            raw: false,
            block_ms: 5.0,
            eq: None,
        }
    }
}

pub struct Pipeline {
    cfg: PipelineConfig,
    counters: Arc<Counters>,
    jitter: JitterBuffer,
    fill: usize,
    max_fill: usize,
    started: bool,
    started_at: Instant,
    last_packet_t: Instant,
    last_played_sent: u64,
    newest_sent: u64,
    expected_seq: Option<u32>,
    resampler: Option<Resampler>,
    resampler_speed: Option<i32>,
    speed_ppm: i32,
    out_buf: VecDeque<i16>,
    max_output_buffer: usize,
    crossfade_n: usize,
    crossfade_table: Vec<f32>,
    fade_n: usize,
    fade_table: Vec<f32>,
    fade_in_left: usize,
    fade_out_active: bool,
    fade_out_left: usize,
    fade_out_done: bool,
    dc_a: f32,
    dc_x: f32,
    dc_y: f32,
    dc_enabled: bool,
    eq: Option<EqProcessor>,
    eq_ctl: Option<Arc<EqControl>>,
    recv_times: VecDeque<Instant>,
    tune_t: Instant,
    tune_underruns: u64,
    ewma_size: Option<f32>,
    recv_ewma: Option<f32>,
    packet_ms: f32,
    recv_ppm: i32,
    p_ppm: i32,
    i_gain: i32,
    last_underrun_t: Option<Instant>,
    opus: Option<OpusDecoder>,
    plc: WaveformPLC,
    trim_n: usize,
    cf_n: usize,
    decode_scratch: Vec<i16>,
    latency_min: Option<u32>,
    latency_sum: u64,
    latency_count: u64,
    latency_max: u32,
    latency_last: u32,
}

impl Pipeline {
    pub fn new(cfg: PipelineConfig, counters: Arc<Counters>) -> Self {
        let rate = cfg.output_rate.max(8000);
        let mut cfg = cfg;
        cfg.output_rate = rate;
        let fill = cfg.initial_fill.max(1);
        let max_fill = cfg.max_fill.max(fill);
        let mut out_buf = VecDeque::with_capacity(rate as usize * 200 / 1000);
        out_buf.reserve(rate as usize * 200 / 1000);

        // Tablas precalculadas: en el callback solo hay una lectura y una
        // multiplicación por muestra durante los fades/empalmes.
        let crossfade_raw =
            (rate as f64 * cfg.crossfade_ms.max(0.0) as f64 / 1000.0).round() as usize;
        let crossfade_n = if crossfade_raw >= 2 { crossfade_raw } else { 0 };
        let crossfade_table: Vec<f32> = if crossfade_n >= 2 {
            (0..crossfade_n)
                .map(|i| i as f32 / (crossfade_n - 1) as f32)
                .collect()
        } else {
            Vec::new()
        };

        let fade_raw = (rate as f64 * cfg.fade_ms.max(0.0) as f64 / 1000.0).round() as usize;
        let fade_n = if fade_raw >= 2 { fade_raw } else { 0 };
        let fade_table: Vec<f32> = if fade_n >= 2 {
            (0..fade_n)
                .map(|i| {
                    let t = i as f32 / (fade_n - 1) as f32;
                    0.5 - 0.5 * (std::f32::consts::PI * t).cos()
                })
                .collect()
        } else {
            Vec::new()
        };

        let dc_enabled = cfg.dc_hz > 0.0;
        let dc_a = if dc_enabled {
            (-std::f32::consts::TAU * cfg.dc_hz / rate as f32).exp()
        } else {
            1.0
        };
        let max_output_buffer = ((rate * OUTPUT_BUFFER_MAX_MS / 1000)
            .max(crossfade_n as u32 + 4)
            .max(4)) as usize;

        counters.output_rate.store(rate, Ordering::Relaxed);
        let (eq, eq_ctl) = match cfg.eq.clone() {
            Some(control) => {
                let mut processor = EqProcessor::new(rate, &control.snapshot());
                processor.set_generation(control.generation());
                (Some(processor), Some(control))
            }
            None => (None, None),
        };
        Self {
            cfg: cfg.clone(),
            counters,
            fill,
            max_fill,
            jitter: JitterBuffer::new(cfg.capacity.max(2)),
            started: false,
            started_at: Instant::now(),
            last_packet_t: Instant::now(),
            last_played_sent: 0,
            newest_sent: 0,
            expected_seq: None,
            resampler: None,
            resampler_speed: None,
            speed_ppm: 0,
            out_buf,
            max_output_buffer,
            crossfade_n,
            crossfade_table,
            fade_n,
            fade_table,
            fade_in_left: 0,
            fade_out_active: false,
            fade_out_left: 0,
            fade_out_done: false,
            dc_a,
            dc_x: 0.0,
            dc_y: 0.0,
            dc_enabled,
            eq,
            eq_ctl,
            recv_times: VecDeque::with_capacity(1024),
            tune_t: Instant::now(),
            tune_underruns: 0,
            ewma_size: None,
            recv_ewma: None,
            packet_ms: 20.0,
            recv_ppm: 0,
            p_ppm: 0,
            i_gain: (cfg.tune_step_ppm.max(1) / 5).max(1),
            last_underrun_t: None,
            opus: OpusDecoder::new().ok(),
            plc: WaveformPLC::new(rate as i32, 5, 60),
            trim_n: ((rate * cfg.trim_ms.max(1) / 1000).max(1)) as usize,
            cf_n: ((rate * 5 / 1000).max(1)) as usize,
            decode_scratch: vec![0i16; MAX_OPUS_SAMPLES],
            latency_min: None,
            latency_sum: 0,
            latency_count: 0,
            latency_max: 0,
            latency_last: 0,
        }
    }

    pub fn output_rate(&self) -> u32 {
        self.cfg.output_rate
    }

    pub fn started(&self) -> bool {
        self.started
    }

    pub fn buffer_size(&self) -> usize {
        self.jitter.size()
    }

    pub fn fill_target(&self) -> usize {
        self.fill
    }

    pub fn output_buffer_len(&self) -> usize {
        self.out_buf.len()
    }

    /// Ajusta el tamaño real del callback (cpal puede ignorar el bloque pedido).
    pub fn set_block_ms(&mut self, ms: f32) {
        if ms > self.cfg.block_ms {
            self.cfg.block_ms = ms;
        }
    }

    pub fn is_active(&self) -> bool {
        self.last_packet_t.elapsed().as_secs_f32() <= self.cfg.active_timeout
    }

    /// Introduce un paquete ya descifrado en el buffer de reordenación.
    pub fn ingest(&mut self, pkt: DecryptedPacket) {
        self.track_latency(pkt.sent_ms);
        if pkt.sent_ms > self.newest_sent {
            self.newest_sent = pkt.sent_ms;
        }
        let item = JitterItem::new(
            pkt.seq,
            pkt.sample_rate,
            pkt.format,
            pkt.sent_ms,
            pkt.recv_at,
            pkt.payload(),
        );
        if let Some(item) = item {
            let duration_ms = item.duration_ms();
            if duration_ms > 0.0 {
                self.packet_ms = duration_ms;
                // cpal/WASAPI puede entregar bloques mucho mayores que 5 ms.
                // En ese caso el colchón debe cubrir al menos un callback más
                // dos paquetes, o el audio se corta en cada callback.
                if self.cfg.block_ms > 6.0 {
                    // Cubrir un callback completo + 30 ms de colchón, en
                    // paquetes de la duración real (5/20 ms según preset).
                    let cushion_ms = 30.0f32;
                    let target = (((self.cfg.block_ms + cushion_ms) / duration_ms).ceil() as usize)
                        .max(self.cfg.initial_fill.max(1));
                    self.max_fill = self.max_fill.max(target + 4);
                    self.fill = self.fill.max(target.min(self.max_fill));
                }
            }
            self.jitter.add(item);
        } else {
            // No debería ocurrir: el slot del anillo ya limita a 2 KB.
        }

        self.recv_times.push_back(pkt.recv_at);
        let cutoff = Instant::now() - std::time::Duration::from_secs(2);
        while self.recv_times.front().is_some_and(|t| *t < cutoff) {
            self.recv_times.pop_front();
        }

        while self.jitter.audio_ms() > self.cfg.max_jitter_ms as f64 {
            self.jitter.evict_oldest();
        }

        self.last_packet_t = Instant::now();
        if !self.started && self.jitter.size() >= self.fill {
            self.started = true;
            self.started_at = Instant::now();
            // El primer audio real entra desde cero: rampa de 5 ms.
            if !self.cfg.raw {
                self.fade_in_left = self.fade_n;
            }
        }
        self.maybe_tune();
        self.publish();
    }

    /// Rellena `dst` con exactamente `dst.len()` muestras.
    pub fn pull_into(&mut self, dst: &mut [i16]) {
        let n = dst.len();
        if n == 0 {
            return;
        }
        // Cierre ordenado: el stream pide un fade-out y espera a que termine.
        if self.counters.fade_out_requested.load(Ordering::Acquire) {
            self.request_fade_out();
        }
        if self.fade_out_done {
            dst.fill(0);
            return;
        }
        if self.cfg.raw {
            self.cap_output_buffer();
        } else {
            self.drain_output_buffer();
        }

        while self.out_buf.len() < n {
            if !self.started {
                self.pad(n - self.out_buf.len());
                break;
            }
            let Some(item) = self.jitter.pop() else {
                if self.is_active() {
                    self.counters.underruns.fetch_add(1, Ordering::Relaxed);
                    self.last_underrun_t = Some(Instant::now());
                    self.grow_fill();
                } else {
                    self.counters.underruns_idle.fetch_add(1, Ordering::Relaxed);
                }
                self.expected_seq = None;
                let missing = n - self.out_buf.len();
                if self.cfg.raw {
                    self.append_silence(missing);
                } else {
                    self.append_conceal(missing);
                }
                break;
            };

            self.packet_ms = item.duration_ms();
            if let Some(expected) = self.expected_seq {
                if item.seq != expected {
                    let gap = item.seq.wrapping_sub(expected);
                    if gap > 0 && gap <= MAX_CONCEAL_GAP {
                        if self.cfg.raw {
                            let per_ms = item.duration_ms();
                            let samples = (per_ms * gap as f32 / 1000.0
                                * self.cfg.output_rate as f32)
                                .round() as usize;
                            self.append_silence(samples);
                        } else {
                            self.conceal_gap(gap, item.duration_ms());
                        }
                    }
                }
            }
            self.expected_seq = Some(item.seq.wrapping_add(1));

            if self.cfg.max_packet_age_ms > 0
                && item.sent_ms > 0
                && self.newest_sent > 0
                && item.sent_ms
                    < self
                        .newest_sent
                        .saturating_sub(self.cfg.max_packet_age_ms as u64)
            {
                continue;
            }
            if item.sent_ms > 0 {
                self.last_played_sent = item.sent_ms;
            }

            let (in_rate, frames) = if item.format == FORMAT_OPUS {
                let Some(decoder) = self.opus.as_mut() else {
                    continue;
                };
                match decoder.decode(item.payload(), &mut self.decode_scratch) {
                    Ok(frames) if frames > 0 => (48000u32, frames),
                    _ => continue,
                }
            } else if item.format == FORMAT_PCM16 {
                if item.len % 2 != 0 || item.len == 0 {
                    continue;
                }
                let frames = item.len / 2;
                for i in 0..frames {
                    self.decode_scratch[i] =
                        i16::from_le_bytes([item.data[2 * i], item.data[2 * i + 1]]);
                }
                (item.sample_rate.max(1), frames)
            } else {
                continue;
            };

            let mut work: Vec<i16> = self.decode_scratch[..frames].to_vec();
            if !(self.cfg.raw && in_rate == self.cfg.output_rate) {
                let recreate = self
                    .resampler
                    .as_ref()
                    .is_none_or(|r| r.input_rate() != in_rate);
                if recreate {
                    self.resampler = Some(Resampler::new(in_rate, self.cfg.output_rate, 0, 8192));
                    self.resampler_speed = Some(0);
                }
                if !self.cfg.raw {
                    let target = self.speed_ppm;
                    let current = self.resampler_speed.unwrap_or(0);
                    let delta = (target - current).clamp(-50, 50);
                    if delta != 0 {
                        self.resampler_speed = Some(current + delta);
                        if let Some(r) = self.resampler.as_mut() {
                            r.set_speed(current + delta);
                        }
                    }
                }
                if let Some(r) = self.resampler.as_mut() {
                    work = r.process(&work).to_vec();
                }
            }

            if !self.cfg.raw {
                if self.plc.active() {
                    work = self.plc.resume(&work, self.cfg.output_rate as i32);
                } else {
                    self.plc.observe(&work, self.cfg.output_rate as i32);
                }
                work = self.maybe_trim(&work);
            }
            self.out_buf.extend(work);
        }

        self.out_buf.make_contiguous();
        dst.copy_from_slice(&self.out_buf.as_slices().0[..n]);
        self.out_buf.drain(..n);
        if !self.cfg.raw {
            self.dc_block(dst);
            if let (Some(eq), Some(control)) = (self.eq.as_mut(), self.eq_ctl.as_ref()) {
                eq.sync(control);
                eq.process(dst);
            }
        }
        self.apply_fades(dst);
        self.publish();
    }

    fn pad(&mut self, n: usize) {
        for _ in 0..n {
            self.out_buf.push_back(0);
        }
    }

    fn append_conceal(&mut self, n: usize) {
        if n == 0 {
            return;
        }
        let out = self.plc.conceal(n);
        self.out_buf.extend(out);
        self.counters
            .concealed_frames
            .fetch_add(1, Ordering::Relaxed);
        let ms = (n as f64 / self.cfg.output_rate as f64 * 1000.0).round() as u64;
        self.counters.concealed_ms.fetch_add(ms, Ordering::Relaxed);
    }

    fn append_silence(&mut self, n: usize) {
        for _ in 0..n {
            self.out_buf.push_back(0);
        }
    }

    fn conceal_gap(&mut self, gap: u32, per_ms: f32) {
        let missing_ms = (per_ms * gap as f32).min(self.plc.max_conceal_ms as f32);
        let n = (missing_ms / 1000.0 * self.cfg.output_rate as f32).round() as usize;
        self.append_conceal(n);
    }

    fn cap_output_buffer(&mut self) {
        let excess = self.out_buf.len().saturating_sub(self.max_output_buffer);
        if excess == 0 {
            return;
        }
        // Sin crossfade configurado (p. ej. tests) se conserva el recorte directo.
        if self.crossfade_n < 2 {
            self.out_buf.drain(..excess);
            self.counters.raw_trims.fetch_add(1, Ordering::Relaxed);
            return;
        }
        if excess >= self.crossfade_n && self.crossfade_trim(excess) {
            self.counters.raw_trims.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn drain_output_buffer(&mut self) {
        let mut guard = 0;
        while self.out_buf.len() > self.max_output_buffer && guard < 64 {
            self.out_buf.make_contiguous();
            let slice = self.out_buf.as_slices().0;
            let trimmed =
                splice_silence(slice, self.trim_n, self.cfg.silence_rms as f64, self.cf_n);
            if trimmed.len() < slice.len() {
                // Reutiliza la capacidad del VecDeque: evita otra asignación.
                self.out_buf.clear();
                self.out_buf.extend(trimmed.iter().copied());
                guard += 1;
                continue;
            }

            let excess = self.out_buf.len() - self.max_output_buffer;
            if self.crossfade_n < 2 {
                // Solo si se desactiva el crossfade (tests).
                self.out_buf.drain(..excess);
                self.counters.latency_resets.fetch_add(1, Ordering::Relaxed);
                guard += 1;
                continue;
            }
            if excess < self.crossfade_n {
                // Faltan menos de 10 ms para empalmar: el exceso queda acotado
                // a < crossfade_n y se resuelve en el siguiente callback.
                break;
            }
            if !self.crossfade_trim(excess) {
                break;
            }
            self.counters.latency_resets.fetch_add(1, Ordering::Relaxed);
            guard += 1;
        }
    }

    /// Quita `excess` muestras del frente con un crossfade lineal.
    ///
    /// Mezcla el primer tramo del búfer con el que entra y descarta el bloque
    /// sobrante. O(crossfade_n + excess), sin asignar memoria.
    fn crossfade_trim(&mut self, excess: usize) -> bool {
        let cf = self.crossfade_n;
        if cf < 2 || excess < cf || self.out_buf.len() < cf + excess {
            return false;
        }
        let table = &self.crossfade_table;
        let buf = self.out_buf.make_contiguous();
        for i in 0..cf {
            let w = table[i];
            let a = buf[i] as f32;
            let b = buf[excess + i] as f32;
            let v = a + (b - a) * w;
            buf[i] = v.round().clamp(-32768.0, 32767.0) as i16;
        }
        self.out_buf.drain(cf..cf + excess);
        true
    }

    fn request_fade_out(&mut self) {
        if self.fade_out_active || self.fade_out_done {
            return;
        }
        self.fade_out_active = true;
        self.fade_out_left = self.fade_n;
        if self.fade_n == 0 {
            self.fade_out_done = true;
            self.counters.fade_out_done.store(true, Ordering::Release);
        }
    }

    /// Aplica fade-in (arranque) y fade-out (cierre) sobre el bloque final.
    fn apply_fades(&mut self, dst: &mut [i16]) {
        if self.fade_in_left > 0 {
            let n = self.fade_n;
            for sample in dst.iter_mut() {
                if self.fade_in_left == 0 {
                    break;
                }
                let idx = n - self.fade_in_left;
                let gain = self.fade_table[idx];
                *sample = (*sample as f32 * gain).round().clamp(-32768.0, 32767.0) as i16;
                self.fade_in_left -= 1;
            }
        }

        if self.fade_out_active && !self.fade_out_done {
            let n = self.fade_n;
            let mut zero_from = dst.len();
            for (i, sample) in dst.iter_mut().enumerate() {
                if self.fade_out_left == 0 {
                    zero_from = i;
                    break;
                }
                let idx = n - self.fade_out_left;
                let gain = 1.0 - self.fade_table[idx];
                *sample = (*sample as f32 * gain).round().clamp(-32768.0, 32767.0) as i16;
                self.fade_out_left -= 1;
            }
            if self.fade_out_left == 0 {
                self.fade_out_done = true;
                for sample in &mut dst[zero_from..] {
                    *sample = 0;
                }
                self.counters.fade_out_done.store(true, Ordering::Release);
            }
        }
    }

    /// Paso-alto de un polo: y[n] = a·(y[n-1] + x[n] − x[n-1]).
    /// Quita la continua y los «pops» graves sin tocar la voz.
    fn dc_block(&mut self, dst: &mut [i16]) {
        if !self.dc_enabled {
            return;
        }
        let a = self.dc_a;
        for sample in dst.iter_mut() {
            let x = *sample as f32;
            let y = a * (self.dc_y + x - self.dc_x);
            self.dc_x = x;
            self.dc_y = y;
            *sample = y.round().clamp(-32768.0, 32767.0) as i16;
        }
    }

    fn maybe_trim(&self, y: &[i16]) -> Vec<i16> {
        if !self.started || y.is_empty() {
            return y.to_vec();
        }
        let size = self.jitter.size();
        if size > self.fill + TRIM_HYSTERESIS {
            let trimmed = splice_silence(y, self.trim_n, self.cfg.silence_rms as f64, self.cf_n);
            if trimmed.len() < y.len() {
                return trimmed;
            }
        } else if size + TRIM_HYSTERESIS < self.fill {
            let extended =
                duplicate_silence(y, self.trim_n, self.cfg.silence_rms as f64, self.cf_n);
            if extended.len() > y.len() {
                return extended;
            }
        }
        y.to_vec()
    }

    fn grow_fill(&mut self) {
        if self.max_fill > self.cfg.initial_fill.max(1) {
            self.fill = (self.fill + 1).min(self.max_fill);
        }
    }

    fn maybe_tune(&mut self) {
        if self.cfg.raw {
            return;
        }
        let now = Instant::now();
        if now.duration_since(self.tune_t).as_secs_f32() < self.cfg.tune_interval_s {
            return;
        }
        let start_window = 3.0 * self.cfg.tune_interval_s;
        if !self.started || now.duration_since(self.started_at).as_secs_f32() < start_window {
            return;
        }
        self.tune_t = now;

        if self.fill > self.cfg.initial_fill.max(1)
            && self
                .last_underrun_t
                .is_none_or(|t| now.duration_since(t).as_secs_f32() > self.cfg.stable_time)
        {
            self.fill -= 1;
        }

        let rate = self.recv_rate();
        if rate > 0.0 {
            self.recv_ewma = Some(match self.recv_ewma {
                None => rate,
                Some(prev) => (1.0 - DRIFT_FF_ALPHA) * prev + DRIFT_FF_ALPHA * rate,
            });
        }
        let mut ff = 0.0;
        if let Some(ewma) = self.recv_ewma {
            if self.packet_ms > 0.0 {
                let nominal = 1000.0 / self.packet_ms;
                if nominal > 0.0 {
                    ff = (nominal - ewma) / nominal * 1_000_000.0;
                }
            }
        }
        self.recv_ppm = ff.round() as i32;

        let size = self.jitter.size() as f32;
        self.ewma_size = Some(match self.ewma_size {
            None => size,
            Some(prev) => (1.0 - LEVEL_ALPHA) * prev + LEVEL_ALPHA * size,
        });
        let mut error = self.fill as f32 - self.ewma_size.unwrap_or(size);
        let underruns = self.counters.underruns.load(Ordering::Relaxed);
        if underruns > self.tune_underruns {
            self.tune_underruns = underruns;
            error = error.max(1.0) + 2.0;
        }
        let e = if error > DRIFT_DEAD_ZONE {
            error - DRIFT_DEAD_ZONE
        } else if error < -DRIFT_DEAD_ZONE {
            error + DRIFT_DEAD_ZONE
        } else {
            0.0
        };
        let p_term = self.cfg.tune_step_ppm as f32 * e;
        if e != 0.0 {
            self.p_ppm += (self.i_gain as f32 * e) as i32;
        } else {
            self.p_ppm = (self.p_ppm as f32 * 0.95) as i32;
        }
        self.p_ppm = self.p_ppm.clamp(-MAX_SPEED_PPM, MAX_SPEED_PPM);

        let raw = (p_term as i32 + self.p_ppm).clamp(-MAX_SPEED_PPM, MAX_SPEED_PPM);
        let delta = (raw - self.speed_ppm).clamp(-MAX_TUNE_DELTA_PPM, MAX_TUNE_DELTA_PPM);
        self.speed_ppm = (self.speed_ppm + delta).clamp(-MAX_SPEED_PPM, MAX_SPEED_PPM);
    }

    fn track_latency(&mut self, sent_ms: u64) {
        if sent_ms == 0 {
            return;
        }
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        let lat = now_ms.saturating_sub(sent_ms).min(u32::MAX as u64) as u32;
        self.latency_last = lat;
        self.latency_count += 1;
        self.latency_sum += lat as u64;
        self.latency_min = Some(self.latency_min.map_or(lat, |m| m.min(lat)));
        self.latency_max = self.latency_max.max(lat);
    }

    fn recv_rate(&self) -> f32 {
        if self.recv_times.len() < 2 {
            return 0.0;
        }
        let first = self.recv_times.front().copied().unwrap();
        let last = self.recv_times.back().copied().unwrap();
        let window = last.saturating_duration_since(first).as_secs_f32();
        if window <= 0.0 {
            0.0
        } else {
            (self.recv_times.len() - 1) as f32 / window
        }
    }

    fn buffer_latency_ms(&self) -> u32 {
        let jitter = self.jitter.audio_ms();
        let output = self.out_buf.len() as f64 / self.cfg.output_rate as f64 * 1000.0;
        (jitter + output).round() as u32
    }

    fn publish(&self) {
        let c = &self.counters;
        c.buffer.store(self.jitter.size() as u32, Ordering::Relaxed);
        c.jitter_fill.store(self.fill as u32, Ordering::Relaxed);
        c.loss_bp.store(self.jitter.loss_bp(), Ordering::Relaxed);
        c.duplicates
            .store(self.jitter.duplicates, Ordering::Relaxed);
        c.dropped.store(self.jitter.dropped, Ordering::Relaxed);
        c.speed_ppm.store(self.speed_ppm, Ordering::Relaxed);
        c.recv_ppm.store(self.recv_ppm, Ordering::Relaxed);
        c.latency_last.store(self.latency_last, Ordering::Relaxed);
        c.latency_min
            .store(self.latency_min.unwrap_or(0), Ordering::Relaxed);
        c.latency_max.store(self.latency_max, Ordering::Relaxed);
        c.latency_avg.store(
            if self.latency_count == 0 {
                0
            } else {
                (self.latency_sum / self.latency_count) as u32
            },
            Ordering::Relaxed,
        );
        c.latency_buffer_ms
            .store(self.buffer_latency_ms(), Ordering::Relaxed);
        c.newest_sent.store(self.newest_sent, Ordering::Relaxed);
        c.last_played_sent
            .store(self.last_played_sent, Ordering::Relaxed);
        c.last_seq
            .store(self.jitter.last_seq().unwrap_or(0), Ordering::Relaxed);
        c.recv_rate_bits
            .store(self.recv_rate().to_bits(), Ordering::Relaxed);
        c.started.store(self.started, Ordering::Relaxed);
        c.active.store(self.is_active(), Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::eq::{EqConfig, EqControl};
    use crate::protocol::{FORMAT_OPUS, FORMAT_PCM16};
    use std::time::Instant;

    fn counters(rate: u32) -> Arc<Counters> {
        Arc::new(Counters::new(rate))
    }

    fn pcm_packet(seq: u32, rate: u32, samples: &[i16]) -> DecryptedPacket {
        let mut payload = Vec::with_capacity(samples.len() * 2);
        for &s in samples {
            payload.extend_from_slice(&s.to_le_bytes());
        }
        DecryptedPacket::new(seq, rate, FORMAT_PCM16, 1, Instant::now(), &payload).unwrap()
    }

    fn sine(n: usize, rate: u32) -> Vec<i16> {
        (0..n)
            .map(|i| {
                let t = i as f32 / rate as f32;
                (0.5 * (2.0 * std::f32::consts::PI * 440.0 * t).sin() * 32767.0) as i16
            })
            .collect()
    }

    fn rms(samples: &[i16]) -> f64 {
        let sum: f64 = samples.iter().map(|&s| (s as f64) * (s as f64)).sum();
        (sum / samples.len() as f64).sqrt()
    }

    #[test]
    fn eq_cut_applies_in_pipeline() {
        let rate = 48_000;
        let mut eq_cfg = EqConfig {
            enabled: true,
            ..EqConfig::default()
        };
        eq_cfg.gains_db[4] = -6.0; // banda de 500 Hz
        let control = Arc::new(EqControl::new(&eq_cfg));
        let c = counters(rate);
        let mut p = Pipeline::new(
            PipelineConfig {
                output_rate: rate,
                initial_fill: 1,
                raw: false,
                fade_ms: 0.0,
                dc_hz: 0.0,
                eq: Some(Arc::clone(&control)),
                ..PipelineConfig::default()
            },
            c,
        );
        let input = sine(1_000, rate);
        p.ingest(pcm_packet(1, rate, &input));
        let mut out = vec![0i16; 1_000];
        p.pull_into(&mut out);
        let expected = 10f32.powf(eq_cfg.response_db(rate as f32, 440.0) / 20.0) as f64;
        let ratio = rms(&out[600..]) / rms(&input[600..]);
        assert!(
            (ratio - expected).abs() < 0.05,
            "ratio {ratio}, esperado {expected}"
        );
    }

    #[test]
    fn raw_same_rate_is_identity() {
        let c = counters(16000);
        let mut p = Pipeline::new(
            PipelineConfig {
                output_rate: 16000,
                initial_fill: 1,
                raw: true,
                ..PipelineConfig::default()
            },
            c,
        );
        let input = sine(160, 16000);
        p.ingest(pcm_packet(1, 16000, &input));
        let mut out = vec![0i16; 160];
        p.pull_into(&mut out);
        assert_eq!(out, input);
    }

    #[test]
    fn startup_waits_for_fill() {
        let c = counters(16000);
        let mut p = Pipeline::new(
            PipelineConfig {
                output_rate: 16000,
                initial_fill: 2,
                raw: true,
                ..PipelineConfig::default()
            },
            c,
        );
        let input = sine(160, 16000);
        p.ingest(pcm_packet(1, 16000, &input));
        let mut out = vec![0i16; 160];
        p.pull_into(&mut out);
        assert!(out.iter().all(|&v| v == 0), "aún no debe empezar");
        p.ingest(pcm_packet(2, 16000, &input));
        p.pull_into(&mut out);
        assert_eq!(out, input);
    }

    #[test]
    fn underrun_conceals_and_counts() {
        let c = counters(16000);
        let mut p = Pipeline::new(
            PipelineConfig {
                output_rate: 16000,
                initial_fill: 1,
                raw: false,
                // El test compara la onda exacta: sin fade ni DC.
                fade_ms: 0.0,
                dc_hz: 0.0,
                ..PipelineConfig::default()
            },
            Arc::clone(&c),
        );
        let input = sine(160, 16000);
        p.ingest(pcm_packet(1, 16000, &input));
        let mut out = vec![0i16; 320];
        p.pull_into(&mut out);
        assert_eq!(&out[..160], &input[..]);
        assert!(c.underruns.load(Ordering::Relaxed) >= 1);
        assert!(c.concealed_frames.load(Ordering::Relaxed) >= 1);
    }

    #[test]
    fn gap_is_concealed() {
        let c = counters(16000);
        let mut p = Pipeline::new(
            PipelineConfig {
                output_rate: 16000,
                initial_fill: 1,
                raw: false,
                ..PipelineConfig::default()
            },
            Arc::clone(&c),
        );
        let input = sine(160, 16000);
        p.ingest(pcm_packet(1, 16000, &input));
        p.ingest(pcm_packet(3, 16000, &input));
        let mut out = vec![0i16; 480];
        p.pull_into(&mut out);
        assert!(c.concealed_frames.load(Ordering::Relaxed) >= 1);
    }

    #[test]
    fn raw_mismatched_rate_is_resampled() {
        let c = counters(48000);
        let mut p = Pipeline::new(
            PipelineConfig {
                output_rate: 48000,
                initial_fill: 1,
                raw: true,
                ..PipelineConfig::default()
            },
            c,
        );
        let input = sine(160, 16000);
        p.ingest(pcm_packet(1, 16000, &input));
        let mut out = vec![0i16; 480];
        p.pull_into(&mut out);
        assert!(out.iter().any(|&v| v != 0));
    }

    #[test]
    fn opus_packet_without_decoder_is_ignored() {
        let c = counters(48000);
        let mut p = Pipeline::new(
            PipelineConfig {
                output_rate: 48000,
                initial_fill: 1,
                raw: true,
                ..PipelineConfig::default()
            },
            c,
        );
        let pkt =
            DecryptedPacket::new(1, 48000, FORMAT_OPUS, 0, Instant::now(), &[0xFF, 0xFF]).unwrap();
        p.ingest(pkt);
        let mut out = vec![0i16; 480];
        p.pull_into(&mut out);
        // Con libopus disponible el paquete inválido se descarta; sin él, también.
        assert!(out.iter().all(|&v| v == 0));
    }

    #[test]
    fn crossfade_trim_removes_without_step() {
        let c = counters(48000);
        let mut p = Pipeline::new(
            PipelineConfig {
                output_rate: 48000,
                initial_fill: 1,
                raw: true,
                crossfade_ms: 10.0,
                fade_ms: 0.0,
                dc_hz: 0.0,
                ..PipelineConfig::default()
            },
            c,
        );
        let cf = p.crossfade_n;
        let max = p.max_output_buffer;
        assert!(cf >= 400, "crossfade de 10 ms a 48 kHz: {cf}");

        let extra = 300;
        let n = max + cf + extra;
        let tone: Vec<i16> = (0..n)
            .map(|i| {
                let t = i as f32 / 48000.0;
                (0.5 * (2.0 * std::f32::consts::PI * 440.0 * t).sin() * 32767.0) as i16
            })
            .collect();
        p.out_buf.clear();
        p.out_buf.extend(tone.iter().copied());

        p.drain_output_buffer();

        assert_eq!(p.out_buf.len(), max);
        let buf = p.out_buf.make_contiguous();
        // El primer sample es el original: el empalme entra sin escalón.
        assert_eq!(buf[0], tone[0]);
        // Un corte duro daría un salto de hasta 2·amplitud (~32767 LSB).
        let mut max_step = 0i32;
        for w in buf.windows(2) {
            let d = (w[1] as i32 - w[0] as i32).abs();
            if d > max_step {
                max_step = d;
            }
        }
        assert!(max_step < 2000, "salto máximo {max_step} LSB");
    }

    #[test]
    fn fade_in_starts_from_silence() {
        let c = counters(48000);
        let mut p = Pipeline::new(
            PipelineConfig {
                output_rate: 48000,
                fade_ms: 5.0,
                dc_hz: 0.0,
                ..PipelineConfig::default()
            },
            c,
        );
        let n = p.fade_n;
        assert!(n >= 200, "fade de 5 ms a 48 kHz: {n}");
        p.fade_in_left = n;
        let mut buf = vec![10000i16; n + 32];
        p.apply_fades(&mut buf);
        assert_eq!(buf[0], 0);
        assert!(buf[n - 1] >= 9900, "último sample del fade: {}", buf[n - 1]);
        assert_eq!(buf[n], 10000);
        assert_eq!(p.fade_in_left, 0);
    }

    #[test]
    fn fade_out_reaches_zero() {
        let c = counters(48000);
        let mut p = Pipeline::new(
            PipelineConfig {
                output_rate: 48000,
                fade_ms: 5.0,
                dc_hz: 0.0,
                ..PipelineConfig::default()
            },
            Arc::clone(&c),
        );
        let n = p.fade_n;
        p.fade_out_active = true;
        p.fade_out_left = n;
        let mut buf = vec![10000i16; n + 32];
        p.apply_fades(&mut buf);
        assert_eq!(buf[n - 1], 0);
        assert!(buf[n..].iter().all(|&v| v == 0));
        assert!(p.fade_out_done);
        assert!(c.fade_out_done.load(Ordering::Acquire));
    }

    #[test]
    fn dc_block_removes_offset() {
        let c = counters(48000);
        let mut p = Pipeline::new(
            PipelineConfig {
                output_rate: 48000,
                dc_hz: 20.0,
                ..PipelineConfig::default()
            },
            c,
        );
        let mut buf = vec![10000i16; 48000];
        p.dc_block(&mut buf);
        let tail = &buf[47000..];
        let mean = tail.iter().map(|&v| v as f64).sum::<f64>() / tail.len() as f64;
        assert!(mean.abs() < 5.0, "media residual {mean}");
        assert!(buf[0].abs() <= 10000);
    }
}
