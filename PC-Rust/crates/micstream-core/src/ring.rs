//! Anillo FIFO SPSC de datagramas sobre memoria preasignada.
//!
//! Un solo productor (hilo de red) y un solo consumidor (hilo de trabajo). No
//! hay locks en el camino caliente: los índices avanzan con Release/Acquire y
//! cada slot lo toca un único hilo. Si el anillo se llena, se descarta el
//! paquete que acaba de llegar (nunca se pisa un slot pendiente).

use std::cell::UnsafeCell;
use std::ptr;
use std::slice;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::time::Instant;

pub const DEFAULT_SLOTS: usize = 4096;
pub const DEFAULT_SLOT_SIZE: usize = 2048;

#[derive(Debug, Clone, Default)]
pub struct RingStats {
    pub slots: usize,
    pub slot_size: usize,
    pub memory_bytes: usize,
    pub depth: usize,
    pub peak_depth: usize,
    pub fill_pct: f32,
    pub pushed: u64,
    pub popped: u64,
    pub bytes: u64,
    pub dropped_full: u64,
    pub dropped_oversize: u64,
    pub wait_ms_last: f64,
    pub wait_ms_avg: f64,
    pub wait_ms_max: f64,
}

pub struct PacketRing {
    slots: usize,
    slot_size: usize,
    buffer: UnsafeCell<Box<[u8]>>,
    lengths: Box<[AtomicU32]>,
    stamps: Box<[AtomicU64]>,
    head: AtomicUsize,
    tail: AtomicUsize,
    pushed: AtomicU64,
    popped: AtomicU64,
    bytes: AtomicU64,
    dropped_full: AtomicU64,
    dropped_oversize: AtomicU64,
    peak: AtomicU64,
    wait_total_ns: AtomicU64,
    wait_max_ns: AtomicU64,
    wait_last_ns: AtomicU64,
    start: Instant,
}

// SAFETY: productor y consumidor solo escriben/leen slots distintos del buffer
// (índices privados) y los metadatos por slot son atómicos.
unsafe impl Sync for PacketRing {}
unsafe impl Send for PacketRing {}

impl PacketRing {
    pub fn new(slots: usize, slot_size: usize) -> Self {
        assert!(slots >= 1, "slots debe ser >= 1");
        assert!(slot_size >= 1, "slot_size debe ser >= 1");
        let lengths = (0..slots).map(|_| AtomicU32::new(0)).collect::<Vec<_>>();
        let stamps = (0..slots).map(|_| AtomicU64::new(0)).collect::<Vec<_>>();
        Self {
            slots,
            slot_size,
            buffer: UnsafeCell::new(vec![0u8; slots * slot_size].into_boxed_slice()),
            lengths: lengths.into_boxed_slice(),
            stamps: stamps.into_boxed_slice(),
            head: AtomicUsize::new(0),
            tail: AtomicUsize::new(0),
            pushed: AtomicU64::new(0),
            popped: AtomicU64::new(0),
            bytes: AtomicU64::new(0),
            dropped_full: AtomicU64::new(0),
            dropped_oversize: AtomicU64::new(0),
            peak: AtomicU64::new(0),
            wait_total_ns: AtomicU64::new(0),
            wait_max_ns: AtomicU64::new(0),
            wait_last_ns: AtomicU64::new(0),
            start: Instant::now(),
        }
    }

    #[inline]
    pub fn capacity(&self) -> usize {
        self.slots
    }

    #[inline]
    pub fn slot_size(&self) -> usize {
        self.slot_size
    }

    #[inline]
    pub fn depth(&self) -> usize {
        let tail = self.tail.load(Ordering::Acquire);
        let head = self.head.load(Ordering::Acquire);
        tail.wrapping_sub(head)
    }

    pub fn clear(&self) {
        self.head.store(0, Ordering::Release);
        self.tail.store(0, Ordering::Release);
    }

    #[inline]
    fn base_ptr(&self) -> *mut u8 {
        // SAFETY: el buffer se asignó una vez y no se reasigna.
        unsafe { (*self.buffer.get()).as_ptr() as *mut u8 }
    }

    /// Copia un datagrama al siguiente slot. `false` si no cupo.
    pub fn push(&self, data: &[u8]) -> bool {
        let n = data.len();
        if n > self.slot_size {
            self.dropped_oversize.fetch_add(1, Ordering::Relaxed);
            return false;
        }
        let head = self.head.load(Ordering::Acquire);
        let tail = self.tail.load(Ordering::Relaxed);
        if tail.wrapping_sub(head) >= self.slots {
            self.dropped_full.fetch_add(1, Ordering::Relaxed);
            return false;
        }
        let idx = tail % self.slots;
        let off = idx * self.slot_size;
        let ptr = self.base_ptr();
        // SAFETY: el productor es el único que escribe este slot (tail no ha
        // avanzado todavía) y el consumidor no puede verlo hasta el store.
        unsafe {
            ptr::copy_nonoverlapping(data.as_ptr(), ptr.add(off), n);
        }
        self.lengths[idx].store(n as u32, Ordering::Relaxed);
        self.stamps[idx].store(self.start.elapsed().as_nanos() as u64, Ordering::Relaxed);
        self.tail.store(tail.wrapping_add(1), Ordering::Release);

        self.pushed.fetch_add(1, Ordering::Relaxed);
        let depth = tail.wrapping_add(1).wrapping_sub(head);
        let mut peak = self.peak.load(Ordering::Relaxed);
        while depth as u64 > peak {
            match self.peak.compare_exchange_weak(
                peak,
                depth as u64,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => break,
                Err(actual) => peak = actual,
            }
        }
        true
    }

    /// Copia el datagrama más antiguo a `out` (reutilizando su capacidad).
    pub fn pop_into(&self, out: &mut Vec<u8>) -> bool {
        let tail = self.tail.load(Ordering::Acquire);
        let head = self.head.load(Ordering::Relaxed);
        if head == tail {
            return false;
        }
        let idx = head % self.slots;
        let off = idx * self.slot_size;
        let n = self.lengths[idx].load(Ordering::Relaxed) as usize;
        let ptr = self.base_ptr();
        out.clear();
        out.reserve(n);
        // SAFETY: el consumidor es el único que lee este slot; el productor no
        // puede reutilizarlo hasta que head avance.
        unsafe {
            out.extend_from_slice(slice::from_raw_parts(ptr.add(off), n));
        }
        let stamp = self.stamps[idx].load(Ordering::Relaxed);
        let now = self.start.elapsed().as_nanos() as u64;
        let wait = now.saturating_sub(stamp);
        self.head.store(head.wrapping_add(1), Ordering::Release);

        self.popped.fetch_add(1, Ordering::Relaxed);
        self.bytes.fetch_add(n as u64, Ordering::Relaxed);
        self.wait_last_ns.store(wait, Ordering::Relaxed);
        self.wait_total_ns.fetch_add(wait, Ordering::Relaxed);
        let mut max = self.wait_max_ns.load(Ordering::Relaxed);
        while wait > max {
            match self.wait_max_ns.compare_exchange_weak(
                max,
                wait,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => break,
                Err(actual) => max = actual,
            }
        }
        true
    }

    pub fn pop(&self) -> Option<Vec<u8>> {
        let mut out = Vec::new();
        if self.pop_into(&mut out) {
            Some(out)
        } else {
            None
        }
    }

    pub fn stats(&self) -> RingStats {
        let depth = self.depth();
        let popped = self.popped.load(Ordering::Relaxed);
        let wait_total = self.wait_total_ns.load(Ordering::Relaxed);
        RingStats {
            slots: self.slots,
            slot_size: self.slot_size,
            memory_bytes: self.slots * self.slot_size,
            depth,
            peak_depth: self.peak.load(Ordering::Relaxed) as usize,
            fill_pct: depth as f32 * 100.0 / self.slots as f32,
            pushed: self.pushed.load(Ordering::Relaxed),
            popped,
            bytes: self.bytes.load(Ordering::Relaxed),
            dropped_full: self.dropped_full.load(Ordering::Relaxed),
            dropped_oversize: self.dropped_oversize.load(Ordering::Relaxed),
            wait_ms_last: self.wait_last_ns.load(Ordering::Relaxed) as f64 / 1_000_000.0,
            wait_ms_avg: if popped == 0 {
                0.0
            } else {
                wait_total as f64 / popped as f64 / 1_000_000.0
            },
            wait_ms_max: self.wait_max_ns.load(Ordering::Relaxed) as f64 / 1_000_000.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn fifo_and_wrap() {
        let ring = PacketRing::new(4, 8);
        for i in 0..10u8 {
            assert!(ring.push(&[i, i + 1, i + 2]));
            let out = ring.pop().unwrap();
            assert_eq!(out, vec![i, i + 1, i + 2]);
        }
        assert_eq!(ring.depth(), 0);
        assert_eq!(ring.stats().pushed, 10);
        assert_eq!(ring.stats().popped, 10);
    }

    #[test]
    fn wraps_and_keeps_order() {
        let ring = PacketRing::new(4, 4);
        for round in 0..25u8 {
            for j in 0..3u8 {
                assert!(ring.push(&[round, j, 0, 0]));
            }
            for j in 0..3u8 {
                assert_eq!(ring.pop().unwrap(), vec![round, j, 0, 0]);
            }
        }
    }

    #[test]
    fn full_and_oversize() {
        let ring = PacketRing::new(2, 4);
        assert!(ring.push(&[1, 2, 3, 4]));
        assert!(ring.push(&[5, 6, 7, 8]));
        assert!(!ring.push(&[9, 9, 9, 9]));
        assert_eq!(ring.stats().dropped_full, 1);
        assert!(!ring.push(&[0; 5]));
        assert_eq!(ring.stats().dropped_oversize, 1);
        assert_eq!(ring.depth(), 2);
        assert_eq!(ring.stats().peak_depth, 2);
    }

    #[test]
    fn pop_into_reuses_buffer() {
        let ring = PacketRing::new(2, 8);
        ring.push(&[1, 2, 3]);
        let mut out = Vec::with_capacity(8);
        assert!(ring.pop_into(&mut out));
        assert_eq!(out, vec![1, 2, 3]);
        out.clear();
        ring.push(&[4, 5]);
        assert!(ring.pop_into(&mut out));
        assert_eq!(out, vec![4, 5]);
    }

    #[test]
    fn concurrent_producer_consumer() {
        let ring = Arc::new(PacketRing::new(64, 16));
        let producer = {
            let ring = Arc::clone(&ring);
            std::thread::spawn(move || {
                for i in 0..10_000u32 {
                    let data = i.to_be_bytes();
                    while !ring.push(&data) {
                        std::hint::spin_loop();
                    }
                }
            })
        };
        let consumer = {
            let ring = Arc::clone(&ring);
            std::thread::spawn(move || {
                let mut last = 0u32;
                let mut count = 0u64;
                while count < 10_000 {
                    if let Some(data) = ring.pop() {
                        let value = u32::from_be_bytes(data.try_into().unwrap());
                        // Puede haber descartes si el anillo se llena, pero el
                        // orden de lo que llega debe ser monótono.
                        assert!(value >= last);
                        last = value;
                        count += 1;
                    } else {
                        std::hint::spin_loop();
                    }
                }
            })
        };
        producer.join().unwrap();
        consumer.join().unwrap();
        assert_eq!(ring.stats().popped, 10_000);
    }
}
