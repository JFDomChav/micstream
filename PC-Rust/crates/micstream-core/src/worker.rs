//! Hilo de trabajo: anillo -> descifrado -> anillo de paquetes para el audio.

use std::net::{SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::error::ProtocolError;
use crate::pipeline::DecryptedPacket;
use crate::protocol::{build_feedback, parse_fb_port, parse_packet};
use crate::ring::PacketRing;
use crate::stats::Counters;

pub struct WorkerConfig {
    pub key: [u8; 32],
    pub feedback: bool,
    pub feedback_interval: Duration,
}

pub struct Worker {
    handle: Option<JoinHandle<()>>,
}

impl Worker {
    pub fn start(
        cfg: WorkerConfig,
        ring: Arc<PacketRing>,
        mut dec_tx: rtrb::Producer<DecryptedPacket>,
        counters: Arc<Counters>,
        peer: Arc<Mutex<Option<SocketAddr>>>,
        wake_rx: crossbeam_channel::Receiver<()>,
        stop: Arc<AtomicBool>,
    ) -> std::io::Result<Self> {
        let feedback_socket = UdpSocket::bind("0.0.0.0:0")?;
        let handle = std::thread::Builder::new()
            .name("MicWork".into())
            .spawn(move || {
                let mut packet = Vec::with_capacity(2048);
                let mut fb_target: Option<SocketAddr> = None;
                let mut last_feedback = Instant::now();
                while !stop.load(Ordering::Acquire) {
                    let mut got_any = false;
                    while ring.pop_into(&mut packet) {
                        got_any = true;
                        counters.received.fetch_add(1, Ordering::Relaxed);

                        if let Some(port) = parse_fb_port(&packet) {
                            if port > 0 {
                                if let Ok(peer) = peer.lock() {
                                    if let Some(addr) = *peer {
                                        fb_target = Some(SocketAddr::new(addr.ip(), port));
                                    }
                                }
                            }
                        }

                        match parse_packet(&cfg.key, &packet) {
                            Ok(audio) => {
                                let recv_at = Instant::now();
                                let Some(dp) = DecryptedPacket::new(
                                    audio.seq,
                                    audio.sample_rate,
                                    audio.format,
                                    audio.sent_ms,
                                    recv_at,
                                    &audio.payload,
                                ) else {
                                    counters.decrypted_dropped.fetch_add(1, Ordering::Relaxed);
                                    continue;
                                };
                                if dec_tx.push(dp).is_err() {
                                    counters.decrypted_dropped.fetch_add(1, Ordering::Relaxed);
                                }
                            }
                            Err(ProtocolError::Auth) => {
                                counters.auth_errors.fetch_add(1, Ordering::Relaxed);
                            }
                            Err(_) => {
                                counters.protocol_errors.fetch_add(1, Ordering::Relaxed);
                            }
                        }
                    }

                    let now = Instant::now();
                    if cfg.feedback && now.duration_since(last_feedback) >= cfg.feedback_interval {
                        last_feedback = now;
                        let target = fb_target.or_else(|| peer.lock().ok().and_then(|p| *p));
                        if let Some(target) = target {
                            let loss = counters.loss_bp.load(Ordering::Relaxed);
                            let seq = counters.last_seq.load(Ordering::Relaxed);
                            let _ = feedback_socket.send_to(&build_feedback(loss, seq), target);
                        }
                    }

                    if got_any {
                        while wake_rx.try_recv().is_ok() {}
                    } else {
                        let _ = wake_rx.recv_timeout(Duration::from_millis(5));
                    }
                }
            })?;
        Ok(Self {
            handle: Some(handle),
        })
    }

    pub fn join(&mut self) {
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.join();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{build_packet_v2, derive_key, FORMAT_PCM16};
    use crate::stats::Counters;
    use std::sync::atomic::AtomicBool;

    #[test]
    fn decrypts_packets_into_ring() {
        let key = derive_key("test");
        let ring = Arc::new(PacketRing::new(16, 2048));
        let counters = Arc::new(Counters::new(48000));
        let peer = Arc::new(Mutex::new(None));
        let (wake_tx, wake_rx) = crossbeam_channel::bounded(4);
        let (dec_tx, mut dec_rx) = rtrb::RingBuffer::<DecryptedPacket>::new(16);
        let stop = Arc::new(AtomicBool::new(false));

        let packet = build_packet_v2(
            &key,
            7,
            1,
            16000,
            FORMAT_PCM16,
            123,
            5005,
            &[1, 2, 3, 4, 5, 6],
        )
        .unwrap();
        ring.push(&packet);

        let mut worker = Worker::start(
            WorkerConfig {
                key,
                feedback: false,
                feedback_interval: Duration::from_secs(1),
            },
            Arc::clone(&ring),
            dec_tx,
            Arc::clone(&counters),
            peer,
            wake_rx,
            Arc::clone(&stop),
        )
        .unwrap();
        let _ = wake_tx.try_send(());

        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            if let Ok(pkt) = dec_rx.pop() {
                assert_eq!(pkt.seq, 1);
                assert_eq!(pkt.sample_rate, 16000);
                assert_eq!(pkt.payload(), &[1, 2, 3, 4, 5, 6]);
                break;
            }
            assert!(Instant::now() < deadline, "no llegó el paquete descifrado");
            std::thread::sleep(Duration::from_millis(5));
        }
        stop.store(true, Ordering::Release);
        let _ = wake_tx.try_send(());
        worker.join();
        assert_eq!(counters.received.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn bad_packet_counts_error() {
        let key = derive_key("test");
        let ring = Arc::new(PacketRing::new(4, 2048));
        let counters = Arc::new(Counters::new(48000));
        let peer = Arc::new(Mutex::new(None));
        let (wake_tx, wake_rx) = crossbeam_channel::bounded(4);
        let (dec_tx, _dec_rx) = rtrb::RingBuffer::<DecryptedPacket>::new(4);
        let stop = Arc::new(AtomicBool::new(false));
        ring.push(&[0x4D, 2, 0, 0, 0]);
        let mut worker = Worker::start(
            WorkerConfig {
                key,
                feedback: false,
                feedback_interval: Duration::from_secs(1),
            },
            ring,
            dec_tx,
            Arc::clone(&counters),
            peer,
            wake_rx,
            Arc::clone(&stop),
        )
        .unwrap();
        let _ = wake_tx.try_send(());
        let deadline = Instant::now() + Duration::from_secs(2);
        while counters.received.load(Ordering::Relaxed) == 0 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        stop.store(true, Ordering::Release);
        let _ = wake_tx.try_send(());
        worker.join();
        assert_eq!(counters.protocol_errors.load(Ordering::Relaxed), 1);
    }
}
