//! Contadores compartidos entre hilos y instantáneas para la UI.

use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, Ordering};

#[derive(Debug, Default)]
pub struct Counters {
    pub received: AtomicU64,
    pub auth_errors: AtomicU64,
    pub protocol_errors: AtomicU64,
    pub dropped: AtomicU64,
    pub duplicates: AtomicU64,
    pub underruns: AtomicU64,
    pub underruns_idle: AtomicU64,
    pub concealed_frames: AtomicU64,
    pub concealed_ms: AtomicU64,
    pub raw_trims: AtomicU64,
    pub latency_resets: AtomicU64,
    pub audio_errors: AtomicU64,
    pub decrypted_dropped: AtomicU64,

    pub buffer: AtomicU32,
    pub jitter_fill: AtomicU32,
    pub loss_bp: AtomicU32,
    pub speed_ppm: AtomicI32,
    pub recv_ppm: AtomicI32,

    pub latency_min: AtomicU32,
    pub latency_avg: AtomicU32,
    pub latency_max: AtomicU32,
    pub latency_last: AtomicU32,
    pub latency_buffer_ms: AtomicU32,

    pub newest_sent: AtomicU64,
    pub last_played_sent: AtomicU64,
    pub last_seq: AtomicU32,

    pub recv_rate_bits: AtomicU32,
    pub started: AtomicBool,
    pub active: AtomicBool,
    pub fade_out_requested: AtomicBool,
    pub fade_out_done: AtomicBool,
    pub output_rate: AtomicU32,
}

impl Counters {
    pub fn new(output_rate: u32) -> Self {
        let c = Self::default();
        c.output_rate.store(output_rate, Ordering::Relaxed);
        c
    }

    pub fn snapshot(&self) -> CountersSnapshot {
        let newest = self.newest_sent.load(Ordering::Relaxed);
        let played = self.last_played_sent.load(Ordering::Relaxed);
        CountersSnapshot {
            received: self.received.load(Ordering::Relaxed),
            auth_errors: self.auth_errors.load(Ordering::Relaxed),
            protocol_errors: self.protocol_errors.load(Ordering::Relaxed),
            dropped: self.dropped.load(Ordering::Relaxed),
            duplicates: self.duplicates.load(Ordering::Relaxed),
            underruns: self.underruns.load(Ordering::Relaxed),
            underruns_idle: self.underruns_idle.load(Ordering::Relaxed),
            concealed_frames: self.concealed_frames.load(Ordering::Relaxed),
            concealed_ms: self.concealed_ms.load(Ordering::Relaxed),
            raw_trims: self.raw_trims.load(Ordering::Relaxed),
            latency_resets: self.latency_resets.load(Ordering::Relaxed),
            audio_errors: self.audio_errors.load(Ordering::Relaxed),
            decrypted_dropped: self.decrypted_dropped.load(Ordering::Relaxed),
            buffer: self.buffer.load(Ordering::Relaxed),
            jitter_fill: self.jitter_fill.load(Ordering::Relaxed),
            loss_bp: self.loss_bp.load(Ordering::Relaxed),
            speed_ppm: self.speed_ppm.load(Ordering::Relaxed),
            recv_ppm: self.recv_ppm.load(Ordering::Relaxed),
            latency_min: self.latency_min.load(Ordering::Relaxed),
            latency_avg: self.latency_avg.load(Ordering::Relaxed),
            latency_max: self.latency_max.load(Ordering::Relaxed),
            latency_last: self.latency_last.load(Ordering::Relaxed),
            latency_buffer_ms: self.latency_buffer_ms.load(Ordering::Relaxed),
            latency_cola_ms: newest.saturating_sub(played).min(u32::MAX as u64) as u32,
            last_seq: self.last_seq.load(Ordering::Relaxed),
            recv_rate: f32::from_bits(self.recv_rate_bits.load(Ordering::Relaxed)),
            started: self.started.load(Ordering::Relaxed),
            active: self.active.load(Ordering::Relaxed),
            output_rate: self.output_rate.load(Ordering::Relaxed),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct CountersSnapshot {
    pub received: u64,
    pub auth_errors: u64,
    pub protocol_errors: u64,
    pub dropped: u64,
    pub duplicates: u64,
    pub underruns: u64,
    pub underruns_idle: u64,
    pub concealed_frames: u64,
    pub concealed_ms: u64,
    pub raw_trims: u64,
    pub latency_resets: u64,
    pub audio_errors: u64,
    pub decrypted_dropped: u64,
    pub buffer: u32,
    pub jitter_fill: u32,
    pub loss_bp: u32,
    pub speed_ppm: i32,
    pub recv_ppm: i32,
    pub latency_min: u32,
    pub latency_avg: u32,
    pub latency_max: u32,
    pub latency_last: u32,
    pub latency_buffer_ms: u32,
    pub latency_cola_ms: u32,
    pub last_seq: u32,
    pub recv_rate: f32,
    pub started: bool,
    pub active: bool,
    pub output_rate: u32,
}

#[derive(Debug, Default)]
pub struct NetCounters {
    pub rcvbuf: AtomicU64,
    pub recv_errors: AtomicU64,
    pub batches: AtomicU64,
    pub batch_max: AtomicU64,
    pub batch_last_us: AtomicU64,
    pub batch_max_us_bits: AtomicU64,
    pub drain_pkts: AtomicU64,
    pub drain_ns: AtomicU64,
}

impl NetCounters {
    pub fn snapshot(&self) -> NetSnapshot {
        let drain_pkts = self.drain_pkts.load(Ordering::Relaxed);
        let drain_ns = self.drain_ns.load(Ordering::Relaxed);
        NetSnapshot {
            rcvbuf: self.rcvbuf.load(Ordering::Relaxed),
            recv_errors: self.recv_errors.load(Ordering::Relaxed),
            batches: self.batches.load(Ordering::Relaxed),
            batch_max: self.batch_max.load(Ordering::Relaxed),
            batch_last_us: self.batch_last_us.load(Ordering::Relaxed),
            batch_max_us: f64::from_bits(self.batch_max_us_bits.load(Ordering::Relaxed)),
            drain_pkts,
            drain_ns,
            drain_us: if drain_pkts == 0 {
                0.0
            } else {
                drain_ns as f64 / drain_pkts as f64 / 1000.0
            },
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct NetSnapshot {
    pub rcvbuf: u64,
    pub recv_errors: u64,
    pub batches: u64,
    pub batch_max: u64,
    pub batch_last_us: u64,
    pub batch_max_us: f64,
    pub drain_pkts: u64,
    pub drain_ns: u64,
    pub drain_us: f64,
}
