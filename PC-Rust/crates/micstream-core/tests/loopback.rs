//! Loopback completo sin hardware: UDP -> anillo -> worker -> pipeline.
//!
//! No abre dispositivos de audio: valida la cadena real de red, descifrado,
//! reordenación y DSP hasta obtener PCM de salida.

use std::net::UdpSocket;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use micstream_core::net::NetListener;
use micstream_core::pipeline::{DecryptedPacket, Pipeline, PipelineConfig};
use micstream_core::protocol::{build_packet_v2, derive_key, FORMAT_PCM16};
use micstream_core::ring::PacketRing;
use micstream_core::stats::{Counters, NetCounters};
use micstream_core::worker::{Worker, WorkerConfig};

#[test]
fn udp_to_pipeline_loopback() {
    let key = derive_key("loopback");
    let ring = Arc::new(PacketRing::new(64, 2048));
    let net_counters = Arc::new(NetCounters::default());
    let counters = Arc::new(Counters::new(16000));
    let peer = Arc::new(Mutex::new(None));
    let stop = Arc::new(AtomicBool::new(false));
    let (wake_tx, wake_rx) = crossbeam_channel::bounded(8);
    let (dec_tx, mut dec_rx) = rtrb::RingBuffer::<DecryptedPacket>::new(128);

    let mut listener = NetListener::start(
        0,
        65536,
        Arc::clone(&ring),
        Arc::clone(&net_counters),
        Arc::clone(&peer),
        wake_tx.clone(),
    )
    .unwrap();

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

    let sender = UdpSocket::bind("127.0.0.1:0").unwrap();
    let target = listener.local_addr;
    for seq in 0..20u32 {
        let samples: Vec<i16> = (0..160)
            .map(|i| {
                let t = (seq as f32 * 160.0 + i as f32) / 16000.0;
                (0.6 * (2.0 * std::f32::consts::PI * 440.0 * t).sin() * 32767.0) as i16
            })
            .collect();
        let payload: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
        let packet = build_packet_v2(&key, 7, seq, 16000, FORMAT_PCM16, 0, 0, &payload).unwrap();
        sender.send_to(&packet, target).unwrap();
        std::thread::sleep(Duration::from_millis(2));
    }

    let mut pipeline = Pipeline::new(
        PipelineConfig {
            output_rate: 16000,
            initial_fill: 1,
            raw: true,
            ..PipelineConfig::default()
        },
        Arc::clone(&counters),
    );

    let deadline = Instant::now() + Duration::from_secs(3);
    let mut received = 0usize;
    while received < 20 && Instant::now() < deadline {
        while let Ok(pkt) = dec_rx.pop() {
            pipeline.ingest(pkt);
            received += 1;
        }
        if received < 20 {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    assert_eq!(received, 20, "no llegaron todos los paquetes descifrados");

    let mut out = vec![0i16; 480];
    pipeline.pull_into(&mut out);
    assert!(out.iter().any(|&v| v != 0), "la salida quedó en silencio");
    assert_eq!(counters.received.load(Ordering::Relaxed), 20);
    assert_eq!(counters.auth_errors.load(Ordering::Relaxed), 0);
    assert_eq!(counters.protocol_errors.load(Ordering::Relaxed), 0);
    assert_eq!(net_counters.snapshot().recv_errors, 0);

    stop.store(true, Ordering::Release);
    let _ = wake_tx.try_send(());
    worker.join();
    listener.stop();
}
