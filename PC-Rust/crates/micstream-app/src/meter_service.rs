//! Medidores, espectrograma y sonda de latencia en un hilo independiente de la UI.
//!
//! Así el overlay sigue actualizándose aunque la ventana principal esté oculta
//! en la bandeja y eframe no repinte.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::Sender;

use crate::native::OverlayCommand;
use crate::probe::LatencyProbe;
use crate::ui::{AudioLevelFeed, DisplayNormalizer, OverlayFeed};

pub const BANDS: usize = 16;
pub const HISTORY: usize = 96;

#[derive(Clone)]
pub struct MeterSnapshot {
    pub recv: Vec<f32>,
    pub vb: Vec<f32>,
    pub delay: Option<(f32, f32)>,
}

impl Default for MeterSnapshot {
    fn default() -> Self {
        Self {
            recv: vec![0.0; BANDS],
            vb: vec![0.0; BANDS],
            delay: None,
        }
    }
}

#[derive(Clone, Default)]
pub struct TestTap {
    pub active: Arc<AtomicBool>,
    pub tx: Arc<Mutex<Option<rtrb::Producer<i16>>>>,
}

pub struct MeterService {
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
    overlay_tx: Sender<OverlayCommand>,
}

impl MeterService {
    pub fn start(
        rate: u32,
        mut meter_rx: rtrb::Consumer<i16>,
        mut vb_rx: Option<rtrb::Consumer<i16>>,
        overlay_tx: Sender<OverlayCommand>,
        shared: Arc<Mutex<MeterSnapshot>>,
        test: Option<TestTap>,
    ) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = Arc::clone(&stop);
        let tx = overlay_tx.clone();
        let handle = std::thread::Builder::new()
            .name("MicMeters".into())
            .spawn(move || {
                let mut recv_feed = AudioLevelFeed::new(rate, 2048, BANDS);
                let mut vb_feed = AudioLevelFeed::new(rate, 2048, BANDS);
                let mut recv_norm = DisplayNormalizer::new();
                let mut vb_norm = DisplayNormalizer::new();
                let mut overlay = OverlayFeed::new(BANDS, HISTORY);
                let mut probe = LatencyProbe::new(rate);
                let mut buf: Vec<i16> = Vec::with_capacity(8192);
                let mut last_meter = Instant::now();
                let mut last_delay = Instant::now();
                let mut last_overlay = Instant::now();

                while !stop_thread.load(Ordering::Acquire) {
                    buf.clear();
                    while let Ok(sample) = meter_rx.pop() {
                        buf.push(sample);
                        if buf.len() >= 131_072 {
                            break;
                        }
                    }
                    if !buf.is_empty() {
                        recv_feed.push(&buf);
                        probe.push_received(&buf);
                        if let Some(test) = test.as_ref() {
                            if test.active.load(Ordering::Relaxed) {
                                if let Ok(mut guard) = test.tx.lock() {
                                    if let Some(tx) = guard.as_mut() {
                                        for &sample in &buf {
                                            let _ = tx.push(sample);
                                        }
                                    }
                                }
                            }
                        }
                    }

                    if let Some(rx) = vb_rx.as_mut() {
                        buf.clear();
                        while let Ok(sample) = rx.pop() {
                            buf.push(sample);
                            if buf.len() >= 131_072 {
                                break;
                            }
                        }
                        if !buf.is_empty() {
                            vb_feed.push(&buf);
                            probe.push_vb(&buf);
                        }
                    }

                    let now = Instant::now();
                    if now.duration_since(last_meter) >= Duration::from_millis(50) {
                        last_meter = now;
                        let recv_bands = recv_feed.bands();
                        overlay.push(&recv_bands);
                        let recv_display = recv_norm.normalize_bands(&recv_bands);
                        let vb_display = vb_norm.normalize_bands(&vb_feed.bands());
                        if let Ok(mut snapshot) = shared.lock() {
                            snapshot.recv = recv_display;
                            snapshot.vb = vb_display;
                        }
                    }
                    if now.duration_since(last_delay) >= Duration::from_millis(500) {
                        last_delay = now;
                        let delay = probe.delay_ms();
                        if let Ok(mut snapshot) = shared.lock() {
                            snapshot.delay = delay;
                        }
                    }
                    if now.duration_since(last_overlay) >= Duration::from_millis(66) {
                        last_overlay = now;
                        let (frame, history) = overlay.frame();
                        let _ = tx.send(OverlayCommand::SetFrame(frame, history, BANDS));
                    }

                    std::thread::sleep(Duration::from_millis(5));
                }

                let _ = tx.send(OverlayCommand::SetFrame(vec![0.0; BANDS], 1, BANDS));
            })
            .ok();

        Self {
            stop,
            handle,
            overlay_tx,
        }
    }

    pub fn stop(&mut self) {
        if self.stop.swap(true, Ordering::Release) {
            return;
        }
        let _ = self
            .overlay_tx
            .send(OverlayCommand::SetFrame(vec![0.0; BANDS], 1, BANDS));
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for MeterService {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn produces_frames_without_ui() {
        let (mut tx, rx) = rtrb::RingBuffer::<i16>::new(8192);
        let (overlay_tx, overlay_rx) = crossbeam_channel::unbounded();
        let shared = Arc::new(Mutex::new(MeterSnapshot::default()));
        let mut service =
            MeterService::start(48000, rx, None, overlay_tx, Arc::clone(&shared), None);

        for i in 0..8192 {
            let t = i as f32 / 48000.0;
            let sample = (0.8 * (2.0 * std::f32::consts::PI * 440.0 * t).sin() * 32767.0) as i16;
            let _ = tx.push(sample);
        }

        let deadline = Instant::now() + Duration::from_secs(2);
        let mut got_frame = false;
        while Instant::now() < deadline {
            if let Ok(OverlayCommand::SetFrame(frame, _, _)) =
                overlay_rx.recv_timeout(Duration::from_millis(100))
            {
                if frame.iter().any(|&v| v > 0.0) {
                    got_frame = true;
                    break;
                }
            }
        }
        service.stop();
        assert!(got_frame, "el hilo de medidores no envió frames");
        assert!(
            shared.lock().unwrap().recv.iter().any(|&v| v > 0.0),
            "la instantánea de medidores quedó a cero"
        );
    }
}
