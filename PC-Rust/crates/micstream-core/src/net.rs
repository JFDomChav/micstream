//! Hilo de red: socket UDP no bloqueante -> anillo SPSC de datagramas.

use std::io;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use mio::{Events, Interest, Poll, Token};
use socket2::{Domain, Protocol, Socket, Type};

use crate::ring::PacketRing;
use crate::stats::NetCounters;

const MAX_DRAIN_BATCH: usize = 512;
const MAX_PACKET: usize = 4096;

pub struct NetListener {
    stop: Arc<AtomicBool>,
    waker: Arc<mio::Waker>,
    handle: Option<JoinHandle<()>>,
    pub local_addr: SocketAddr,
    pub rcvbuf_effective: u64,
    pub net: Arc<NetCounters>,
    pub peer: Arc<Mutex<Option<SocketAddr>>>,
}

impl NetListener {
    pub fn start(
        bind_port: u16,
        rcvbuf: usize,
        ring: Arc<PacketRing>,
        net: Arc<NetCounters>,
        peer: Arc<Mutex<Option<SocketAddr>>>,
        wake_tx: crossbeam_channel::Sender<()>,
    ) -> io::Result<Self> {
        let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
        if rcvbuf > 0 {
            let _ = socket.set_recv_buffer_size(rcvbuf);
        }
        let bind_addr: SocketAddr = format!("0.0.0.0:{bind_port}").parse().unwrap();
        socket.bind(&bind_addr.into())?;
        socket.set_nonblocking(true)?;
        let rcvbuf_effective = socket.recv_buffer_size().unwrap_or(0) as u64;
        net.rcvbuf.store(rcvbuf_effective, Ordering::Relaxed);
        let std_socket: std::net::UdpSocket = socket.into();
        let local_addr = std_socket.local_addr()?;
        let mut mio_socket = mio::net::UdpSocket::from_std(std_socket);

        let mut poll = Poll::new()?;
        poll.registry()
            .register(&mut mio_socket, Token(0), Interest::READABLE)?;
        let waker = Arc::new(mio::Waker::new(poll.registry(), Token(1))?);

        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = Arc::clone(&stop);
        let net_thread = Arc::clone(&net);
        let peer_thread = Arc::clone(&peer);
        let handle = std::thread::Builder::new()
            .name("MicDrain".into())
            .spawn(move || {
                let mut events = Events::with_capacity(16);
                let mut batch_buf = vec![0u8; MAX_PACKET];
                while !stop_thread.load(Ordering::Acquire) {
                    match poll.poll(&mut events, Some(Duration::from_millis(50))) {
                        Ok(()) => {}
                        Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                        Err(e) => {
                            net_thread.recv_errors.fetch_add(1, Ordering::Relaxed);
                            tracing::debug!("poll UDP: {e}");
                            break;
                        }
                    }
                    let mut should_stop = false;
                    for event in events.iter() {
                        if event.token() == Token(1) {
                            should_stop = true;
                            continue;
                        }
                        if !event.is_readable() {
                            continue;
                        }
                        let t0 = Instant::now();
                        let mut batch = 0usize;
                        while batch < MAX_DRAIN_BATCH {
                            match mio_socket.recv_from(&mut batch_buf) {
                                Ok((n, addr)) => {
                                    if n == 0 {
                                        continue;
                                    }
                                    ring.push(&batch_buf[..n]);
                                    if let Ok(mut peer) = peer_thread.lock() {
                                        *peer = Some(addr);
                                    }
                                    batch += 1;
                                }
                                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                                Err(e) => {
                                    net_thread.recv_errors.fetch_add(1, Ordering::Relaxed);
                                    let code = e.raw_os_error().unwrap_or(0);
                                    // WSAECONNRESET (10054): ICMP port unreachable.
                                    if code == 10054 {
                                        break;
                                    }
                                    // WSAEMSGSIZE (10040): datagrama demasiado grande.
                                    if code == 10040 {
                                        continue;
                                    }
                                    tracing::debug!("recv UDP: {e}");
                                    break;
                                }
                            }
                        }
                        if batch > 0 {
                            let elapsed = t0.elapsed();
                            net_thread.batches.fetch_add(1, Ordering::Relaxed);
                            net_thread
                                .drain_pkts
                                .fetch_add(batch as u64, Ordering::Relaxed);
                            net_thread
                                .drain_ns
                                .fetch_add(elapsed.as_nanos() as u64, Ordering::Relaxed);
                            net_thread
                                .batch_max
                                .fetch_max(batch as u64, Ordering::Relaxed);
                            let us = elapsed.as_secs_f64() * 1_000_000.0;
                            net_thread.batch_last_us.store(us as u64, Ordering::Relaxed);
                            let bits = us.to_bits();
                            let mut current = net_thread.batch_max_us_bits.load(Ordering::Relaxed);
                            while us > f64::from_bits(current) {
                                match net_thread.batch_max_us_bits.compare_exchange_weak(
                                    current,
                                    bits,
                                    Ordering::Relaxed,
                                    Ordering::Relaxed,
                                ) {
                                    Ok(_) => break,
                                    Err(actual) => current = actual,
                                }
                            }
                            let _ = wake_tx.try_send(());
                        }
                    }
                    if should_stop {
                        break;
                    }
                }
            })?;

        Ok(Self {
            stop,
            waker,
            handle: Some(handle),
            local_addr,
            rcvbuf_effective,
            net,
            peer,
        })
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let _ = self.waker.wake();
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for NetListener {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn receives_datagrams() {
        let ring = Arc::new(PacketRing::new(16, 2048));
        let net = Arc::new(NetCounters::default());
        let peer = Arc::new(Mutex::new(None));
        let (tx, _rx) = crossbeam_channel::bounded(1);
        let mut listener =
            NetListener::start(0, 65536, Arc::clone(&ring), net.clone(), peer, tx).unwrap();
        let addr = listener.local_addr;
        let sender = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        sender.send_to(&[1, 2, 3, 4], addr).unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            if let Some(data) = ring.pop() {
                assert_eq!(data, vec![1, 2, 3, 4]);
                break;
            }
            assert!(Instant::now() < deadline, "no llegó el datagrama");
            std::thread::sleep(Duration::from_millis(10));
        }
        listener.stop();
        assert_eq!(net.snapshot().recv_errors, 0);
    }
}
