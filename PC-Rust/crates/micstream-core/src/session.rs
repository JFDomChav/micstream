//! Sesión de recepción completa: audio + red + worker + métricas.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::audio::{self, OutputPlan};
use crate::eq::EqControl;
use crate::error::SessionError;
use crate::net::NetListener;
use crate::pipeline::{DecryptedPacket, Pipeline, PipelineConfig};
use crate::ring::{PacketRing, RingStats};
use crate::stats::{Counters, CountersSnapshot, NetCounters, NetSnapshot};
use crate::worker::{Worker, WorkerConfig};

#[derive(Debug, Clone)]
pub struct SessionConfig {
    pub key: [u8; 32],
    pub port: u16,
    pub device: Option<String>,
    pub output_rate: Option<u32>,
    pub block_ms: u32,
    pub initial_fill: usize,
    pub max_fill: usize,
    pub capacity: usize,
    pub feedback: bool,
    pub feedback_interval: Duration,
    pub rcvbuf: usize,
    pub ring_slots: usize,
    pub ring_slot_size: usize,
    pub raw: bool,
    pub max_packet_age_ms: u32,
    pub max_jitter_ms: u32,
    pub trim_ms: u32,
    pub silence_rms: i32,
    /// Control del ecualizador (None = sin EQ). Se comparte con la UI para
    /// cambios en vivo sin reiniciar la sesión.
    pub eq: Option<Arc<EqControl>>,
}

impl Default for SessionConfig {
    fn default() -> Self {
        Self {
            key: [0u8; 32],
            port: 5004,
            device: None,
            output_rate: None,
            block_ms: 5,
            initial_fill: 3,
            max_fill: 5,
            capacity: 64,
            feedback: true,
            feedback_interval: Duration::from_secs(1),
            rcvbuf: 1 << 20,
            ring_slots: 4096,
            ring_slot_size: 2048,
            raw: false,
            max_packet_age_ms: 2000,
            max_jitter_ms: 1000,
            trim_ms: 10,
            silence_rms: 200,
            eq: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct SessionStats {
    pub counters: CountersSnapshot,
    pub ring: RingStats,
    pub net: NetSnapshot,
    pub output_rate: u32,
    pub raw: bool,
    pub device: String,
}

pub struct Session {
    stream: Option<cpal::Stream>,
    capture_stream: Option<cpal::Stream>,
    net: NetListener,
    worker: Worker,
    stop: Arc<AtomicBool>,
    wake_tx: crossbeam_channel::Sender<()>,
    counters: Arc<Counters>,
    ring: Arc<PacketRing>,
    net_counters: Arc<NetCounters>,
    meter_rx: Option<rtrb::Consumer<i16>>,
    vb_rx: Option<rtrb::Consumer<i16>>,
    eq: Option<Arc<EqControl>>,
    output_rate: u32,
    raw: bool,
    device: String,
}

impl Session {
    pub fn start(cfg: SessionConfig) -> Result<Self, SessionError> {
        let plan: OutputPlan =
            audio::select_output(cfg.device.as_deref(), cfg.output_rate, cfg.block_ms)?;
        let rate = plan.rate;
        let device = plan.info.name.clone();

        let counters = Arc::new(Counters::new(rate));
        let ring = Arc::new(PacketRing::new(cfg.ring_slots, cfg.ring_slot_size));
        let net_counters = Arc::new(NetCounters::default());
        let peer = Arc::new(Mutex::new(None));
        let stop = Arc::new(AtomicBool::new(false));
        let (wake_tx, wake_rx) = crossbeam_channel::bounded::<()>(1);

        let (dec_tx, mut dec_rx) = rtrb::RingBuffer::<DecryptedPacket>::new(1024);
        let (mut meter_tx, meter_rx) = rtrb::RingBuffer::<i16>::new(rate as usize);

        let pipeline_cfg = PipelineConfig {
            output_rate: rate,
            initial_fill: cfg.initial_fill,
            max_fill: cfg.max_fill,
            capacity: cfg.capacity,
            raw: cfg.raw,
            max_packet_age_ms: cfg.max_packet_age_ms,
            max_jitter_ms: cfg.max_jitter_ms,
            trim_ms: cfg.trim_ms,
            silence_rms: cfg.silence_rms,
            block_ms: plan.block_frames as f32 / plan.rate as f32 * 1000.0,
            eq: cfg.eq.clone(),
            ..PipelineConfig::default()
        };
        let mut pipeline = Pipeline::new(pipeline_cfg, Arc::clone(&counters));
        tracing::info!(
            "Audio: {} Hz, {} canales, bloque solicitado {} frames",
            plan.rate,
            plan.channels,
            plan.block_frames
        );
        let mut scratch = vec![0i16; 8192];
        let mut first_callback = true;
        let callback = move |out: &mut [i16]| {
            pipeline.set_block_ms(out.len() as f32 / rate as f32 * 1000.0);
            if first_callback {
                first_callback = false;
                tracing::info!(
                    "Callback de audio real: {} frames ({:.2} ms)",
                    out.len(),
                    out.len() as f32 / rate as f32 * 1000.0
                );
            }
            for _ in 0..256 {
                match dec_rx.pop() {
                    Ok(pkt) => pipeline.ingest(pkt),
                    Err(_) => break,
                }
            }
            let n = out.len();
            if scratch.len() < n {
                scratch.resize(n, 0);
            }
            pipeline.pull_into(&mut scratch[..n]);
            for &sample in &scratch[..n] {
                let _ = meter_tx.push(sample);
            }
            out.copy_from_slice(&scratch[..n]);
        };
        let stream = audio::build_output(plan, callback)?;

        let net = NetListener::start(
            cfg.port,
            cfg.rcvbuf,
            Arc::clone(&ring),
            Arc::clone(&net_counters),
            Arc::clone(&peer),
            wake_tx.clone(),
        )?;

        let worker = Worker::start(
            WorkerConfig {
                key: cfg.key,
                feedback: cfg.feedback,
                feedback_interval: cfg.feedback_interval,
            },
            Arc::clone(&ring),
            dec_tx,
            Arc::clone(&counters),
            Arc::clone(&peer),
            wake_rx,
            Arc::clone(&stop),
        )?;

        let (capture_stream, vb_rx) = if cfg.raw {
            (None, None)
        } else {
            match open_vb_capture(rate) {
                Ok((stream, rx)) => (Some(stream), Some(rx)),
                Err(e) => {
                    tracing::debug!("captura VB-Cable no disponible: {e}");
                    (None, None)
                }
            }
        };

        tracing::info!(
            "Escuchando en UDP :{} (salida {} Hz, dispositivo '{}', anillo {}x{} B)",
            cfg.port,
            rate,
            device,
            cfg.ring_slots,
            cfg.ring_slot_size
        );

        Ok(Self {
            stream: Some(stream),
            capture_stream,
            net,
            worker,
            stop,
            wake_tx,
            counters,
            ring,
            net_counters,
            meter_rx: Some(meter_rx),
            vb_rx,
            eq: cfg.eq.clone(),
            output_rate: rate,
            raw: cfg.raw,
            device,
        })
    }

    pub fn stats(&self) -> SessionStats {
        SessionStats {
            counters: self.counters.snapshot(),
            ring: self.ring.stats(),
            net: self.net_counters.snapshot(),
            output_rate: self.output_rate,
            raw: self.raw,
            device: self.device.clone(),
        }
    }

    pub fn output_rate(&self) -> u32 {
        self.output_rate
    }

    pub fn raw(&self) -> bool {
        self.raw
    }

    pub fn device(&self) -> &str {
        &self.device
    }

    /// Control del ecualizador compartido con la UI (para cambios en vivo).
    pub fn eq_control(&self) -> Option<Arc<EqControl>> {
        self.eq.clone()
    }

    /// Extrae las muestras de audio para los medidores de la UI.
    pub fn drain_meter(&mut self, out: &mut Vec<i16>) {
        let Some(rx) = self.meter_rx.as_mut() else {
            return;
        };
        while let Ok(sample) = rx.pop() {
            out.push(sample);
            if out.len() >= 131_072 {
                break;
            }
        }
    }

    /// Transfiere el consumidor de medidores a un hilo independiente.
    pub fn take_meter_consumer(&mut self) -> Option<rtrb::Consumer<i16>> {
        self.meter_rx.take()
    }

    /// Transfiere el consumidor de VB-Cable a un hilo independiente.
    pub fn take_vb_consumer(&mut self) -> Option<rtrb::Consumer<i16>> {
        self.vb_rx.take()
    }

    /// Extrae las muestras capturadas de VB-Cable para la sonda de desfase.
    pub fn drain_vb(&mut self, out: &mut Vec<i16>) {
        let Some(rx) = self.vb_rx.as_mut() else {
            return;
        };
        while let Ok(sample) = rx.pop() {
            out.push(sample);
            if out.len() >= 131_072 {
                break;
            }
        }
    }

    pub fn stop(&mut self) {
        // Cierre ordenado: se pide un fade-out de 5 ms al pipeline y se espera
        // (con timeout) a que el callback lo termine antes de cerrar el stream.
        if self.stream.is_some() {
            self.counters
                .fade_out_requested
                .store(true, Ordering::Release);
            let deadline = std::time::Instant::now() + Duration::from_millis(120);
            while !self.counters.fade_out_done.load(Ordering::Acquire)
                && std::time::Instant::now() < deadline
            {
                std::thread::sleep(Duration::from_millis(2));
            }
        }
        self.stop.store(true, Ordering::Release);
        let _ = self.wake_tx.try_send(());
        // Detener primero los callbacks de audio.
        self.stream.take();
        self.capture_stream.take();
        self.net.stop();
        self.worker.join();
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stop();
    }
}

fn open_vb_capture(
    rate: u32,
) -> Result<(cpal::Stream, rtrb::Consumer<i16>), crate::error::AudioError> {
    let info = audio::find_vb_cable_input().ok_or_else(|| {
        crate::error::AudioError::NoDevice("VB-Cable de entrada no encontrado".into())
    })?;
    let plan = audio::select_capture(Some(&info.name), Some(rate))?;
    let (mut tx, rx) = rtrb::RingBuffer::<i16>::new(rate as usize);
    let stream = audio::build_input(plan, move |samples| {
        for &sample in samples {
            let _ = tx.push(sample);
        }
    })?;
    Ok((stream, rx))
}
