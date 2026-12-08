//! Buffer de reordenación, deduplicación y contabilidad de pérdidas.
//!
//! Sustituye al `JitterBuffer` de Python por una ventana fija de `capacity`
//! slots indexados por `seq % capacity`. No asigna memoria al añadir ni al
//! extraer: el payload se copia a un array fijo de 2 KB.

use std::time::Instant;

use crate::protocol::FORMAT_OPUS;

pub const MAX_PAYLOAD: usize = 2048;
pub const DEFAULT_CAPACITY: usize = 64;

#[derive(Clone)]
pub struct JitterItem {
    pub seq: u32,
    pub sample_rate: u32,
    pub format: u8,
    pub sent_ms: u64,
    pub recv_at: Instant,
    pub len: usize,
    pub data: [u8; MAX_PAYLOAD],
}

impl JitterItem {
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

    pub fn empty() -> Self {
        Self {
            seq: 0,
            sample_rate: 0,
            format: 0,
            sent_ms: 0,
            recv_at: Instant::now(),
            len: 0,
            data: [0u8; MAX_PAYLOAD],
        }
    }

    #[inline]
    pub fn payload(&self) -> &[u8] {
        &self.data[..self.len]
    }

    pub fn duration_ms(&self) -> f32 {
        if self.format == FORMAT_OPUS {
            20.0
        } else if self.sample_rate == 0 {
            0.0
        } else {
            self.len as f32 / (2.0 * self.sample_rate as f32) * 1000.0
        }
    }
}

struct Slot {
    occupied: bool,
    item: JitterItem,
}

pub struct JitterBuffer {
    capacity: usize,
    slots: Vec<Slot>,
    count: usize,
    lowest: Option<u32>,
    last_served: Option<u32>,
    last_seq: Option<u32>,
    pub dropped: u64,
    pub duplicates: u64,
    pub missing: u64,
    pub received_unique: u64,
}

#[inline]
fn seq_after(a: u32, b: u32) -> bool {
    (a.wrapping_sub(b) as i32) > 0
}

#[inline]
fn seq_before(a: u32, b: u32) -> bool {
    (a.wrapping_sub(b) as i32) < 0
}

impl JitterBuffer {
    pub fn new(capacity: usize) -> Self {
        assert!(capacity >= 1);
        let slots = (0..capacity)
            .map(|_| Slot {
                occupied: false,
                item: JitterItem::empty(),
            })
            .collect();
        Self {
            capacity,
            slots,
            count: 0,
            lowest: None,
            last_served: None,
            last_seq: None,
            dropped: 0,
            duplicates: 0,
            missing: 0,
            received_unique: 0,
        }
    }

    #[inline]
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    #[inline]
    pub fn size(&self) -> usize {
        self.count
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    pub fn last_seq(&self) -> Option<u32> {
        self.last_seq
    }

    pub fn lowest_seq(&self) -> Option<u32> {
        self.lowest
    }

    /// Pérdida estimada en puntos básicos (0..10000).
    pub fn loss_bp(&self) -> u32 {
        let total = self.missing + self.received_unique;
        if total == 0 {
            0
        } else {
            ((self.missing as f64 / total as f64) * 10_000.0).round() as u32
        }
    }

    /// Audio acumulado en el buffer, en milisegundos.
    pub fn audio_ms(&self) -> f64 {
        self.slots
            .iter()
            .filter(|s| s.occupied)
            .map(|s| s.item.duration_ms() as f64)
            .sum()
    }

    pub fn add(&mut self, item: JitterItem) -> bool {
        let seq = item.seq;
        if let Some(served) = self.last_served {
            if !seq_after(seq, served) {
                self.dropped += 1;
                return false;
            }
        }

        let idx = seq as usize % self.capacity;
        if self.slots[idx].occupied {
            if self.slots[idx].item.seq == seq {
                self.duplicates += 1;
                return false;
            }
            // Colisión: el slot pertenece a una secuencia más antigua.
            let old = self.slots[idx].item.seq;
            self.slots[idx].occupied = false;
            self.count -= 1;
            self.dropped += 1;
            if self.lowest == Some(old) {
                self.lowest = self.find_lowest();
            }
        }

        if self.count >= self.capacity {
            self.evict_lowest();
        }

        match self.last_seq {
            None => self.last_seq = Some(seq),
            Some(prev) => {
                let gap = seq.wrapping_sub(prev);
                if gap == 0 {
                    self.duplicates += 1;
                    return false;
                }
                if gap < 0x8000_0000 {
                    self.missing += (gap - 1) as u64;
                    self.last_seq = Some(seq);
                }
                // gap >= 0x8000_0000: paquete rezagado; no se mueve la base.
            }
        }

        self.received_unique += 1;
        self.slots[idx].item = item;
        self.slots[idx].occupied = true;
        self.count += 1;
        self.lowest = Some(match self.lowest {
            None => seq,
            Some(current) => {
                if seq_before(seq, current) {
                    seq
                } else {
                    current
                }
            }
        });
        true
    }

    pub fn pop(&mut self) -> Option<JitterItem> {
        let seq = self.lowest?;
        let idx = seq as usize % self.capacity;
        if !self.slots[idx].occupied || self.slots[idx].item.seq != seq {
            self.lowest = self.find_lowest();
            return self.pop();
        }
        let item = std::mem::replace(&mut self.slots[idx].item, JitterItem::empty());
        self.slots[idx].occupied = false;
        self.count -= 1;
        self.last_served = Some(seq);
        self.lowest = self.find_lowest();
        Some(item)
    }

    pub fn evict_oldest(&mut self) {
        self.evict_lowest();
    }

    pub fn clear(&mut self) {
        for slot in &mut self.slots {
            slot.occupied = false;
        }
        self.count = 0;
        self.lowest = None;
        self.last_served = None;
        self.last_seq = None;
        self.missing = 0;
        self.received_unique = 0;
    }

    fn find_lowest(&self) -> Option<u32> {
        let mut best: Option<u32> = None;
        for slot in &self.slots {
            if !slot.occupied {
                continue;
            }
            let seq = slot.item.seq;
            best = Some(match best {
                None => seq,
                Some(current) => {
                    if seq_before(seq, current) {
                        seq
                    } else {
                        current
                    }
                }
            });
        }
        best
    }

    fn evict_lowest(&mut self) {
        let Some(seq) = self.lowest else {
            return;
        };
        let idx = seq as usize % self.capacity;
        if self.slots[idx].occupied && self.slots[idx].item.seq == seq {
            self.slots[idx].occupied = false;
            self.count -= 1;
            self.dropped += 1;
            self.lowest = self.find_lowest();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::FORMAT_PCM16;

    fn item(seq: u32, len: usize) -> JitterItem {
        JitterItem::new(
            seq,
            16000,
            FORMAT_PCM16,
            0,
            Instant::now(),
            &vec![seq as u8; len],
        )
        .unwrap()
    }

    #[test]
    fn reorders_and_deduplicates() {
        let mut jb = JitterBuffer::new(8);
        assert!(jb.add(item(2, 8)));
        assert!(jb.add(item(1, 8)));
        assert!(!jb.add(item(1, 8)));
        assert_eq!(jb.duplicates, 1);
        assert!(jb.add(item(3, 8)));
        assert_eq!(jb.size(), 3);
        let seqs: Vec<u32> = (0..3).map(|_| jb.pop().unwrap().seq).collect();
        assert_eq!(seqs, vec![1, 2, 3]);
        assert!(jb.pop().is_none());
        assert_eq!(jb.size(), 0);
    }

    #[test]
    fn late_packets_are_dropped() {
        let mut jb = JitterBuffer::new(8);
        jb.add(item(5, 8));
        jb.add(item(6, 8));
        assert_eq!(jb.pop().unwrap().seq, 5);
        assert!(!jb.add(item(5, 8)));
        assert_eq!(jb.dropped, 1);
    }

    #[test]
    fn capacity_evicts_oldest() {
        let mut jb = JitterBuffer::new(2);
        jb.add(item(1, 8));
        jb.add(item(2, 8));
        jb.add(item(3, 8));
        assert_eq!(jb.size(), 2);
        assert_eq!(jb.pop().unwrap().seq, 2);
        assert_eq!(jb.pop().unwrap().seq, 3);
        assert_eq!(jb.dropped, 1);
    }

    #[test]
    fn loss_estimation() {
        let mut jb = JitterBuffer::new(8);
        jb.add(item(1, 8));
        jb.add(item(3, 8));
        jb.add(item(4, 8));
        // 1 recibido, hueco de 1 (seq 2), luego 3 y 4.
        assert_eq!(jb.missing, 1);
        assert_eq!(jb.received_unique, 3);
        assert_eq!(jb.loss_bp(), 2500);
    }

    #[test]
    fn sequence_wrap_is_ordered() {
        let mut jb = JitterBuffer::new(8);
        jb.add(item(u32::MAX - 1, 8));
        jb.add(item(u32::MAX, 8));
        jb.add(item(0, 8));
        jb.add(item(1, 8));
        let seqs: Vec<u32> = (0..4).map(|_| jb.pop().unwrap().seq).collect();
        assert_eq!(seqs, vec![u32::MAX - 1, u32::MAX, 0, 1]);
    }

    #[test]
    fn audio_ms() {
        let mut jb = JitterBuffer::new(8);
        // 640 bytes = 320 muestras a 16 kHz = 20 ms.
        jb.add(item(1, 640));
        assert!((jb.audio_ms() - 20.0).abs() < 1e-6);
    }
}
