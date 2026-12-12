//! Sonda de desfase entre el audio recibido y lo que sale por VB-Cable.

use std::collections::VecDeque;

/// Envolvente por picos a ~`env_hz` muestras/s.
pub fn envelope(x: &[i16], rate: u32, env_hz: u32) -> Vec<f32> {
    let k = ((rate as f32 / env_hz as f32).round() as usize).max(1);
    let n = x.len() - (x.len() % k);
    if n < k {
        return Vec::new();
    }
    (0..n / k)
        .map(|i| {
            x[i * k..(i + 1) * k]
                .iter()
                .map(|&v| (v as i32).unsigned_abs() as f32)
                .fold(0.0f32, f32::max)
        })
        .collect()
}

pub struct LatencyProbe {
    pub rate: u32,
    env_hz: u32,
    max_delay: usize,
    window: usize,
    rx: VecDeque<f32>,
    vb: VecDeque<f32>,
}

impl LatencyProbe {
    pub fn new(rate: u32) -> Self {
        let env_hz = 500u32;
        let max_delay = 10_000 * env_hz as usize / 1000;
        let window = 4 * env_hz as usize;
        Self {
            rate,
            env_hz,
            max_delay,
            window,
            rx: VecDeque::with_capacity(window + max_delay + 2),
            vb: VecDeque::with_capacity(window + max_delay + 2),
        }
    }

    fn push_env(buf: &mut VecDeque<f32>, values: Vec<f32>, cap: usize) {
        for v in values {
            if buf.len() == cap {
                buf.pop_front();
            }
            buf.push_back(v);
        }
    }

    pub fn push_received(&mut self, x: &[i16]) {
        let cap = self.window + self.max_delay + 2;
        Self::push_env(&mut self.rx, envelope(x, self.rate, self.env_hz), cap);
    }

    pub fn push_vb(&mut self, x: &[i16]) {
        let cap = self.window + self.max_delay + 2;
        Self::push_env(&mut self.vb, envelope(x, self.rate, self.env_hz), cap);
    }

    pub fn delay_ms(&self) -> Option<(f32, f32)> {
        if self.rx.len() < self.window || self.vb.len() < self.window {
            return None;
        }
        let a: Vec<f32> = self
            .rx
            .iter()
            .skip(self.rx.len() - self.window)
            .copied()
            .collect();
        let b: Vec<f32> = self
            .vb
            .iter()
            .skip(self.vb.len() - self.window)
            .copied()
            .collect();
        let mean_a = a.iter().sum::<f32>() / a.len() as f32;
        let mean_b = b.iter().sum::<f32>() / b.len() as f32;
        let a: Vec<f32> = a.iter().map(|v| v - mean_a).collect();
        let b: Vec<f32> = b.iter().map(|v| v - mean_b).collect();
        let na = a.iter().map(|v| v * v).sum::<f32>().sqrt();
        let nb = b.iter().map(|v| v * v).sum::<f32>().sqrt();
        if na <= 1e-9 || nb <= 1e-9 {
            return None;
        }
        let a: Vec<f32> = a.iter().map(|v| v / na).collect();
        let b: Vec<f32> = b.iter().map(|v| v / nb).collect();

        let mut best_d = 0usize;
        let mut best = f32::MIN;
        for d in 0..=self.max_delay {
            if d >= self.window {
                break;
            }
            let n = self.window - d;
            let mut sum = 0.0f32;
            for i in 0..n {
                sum += b[i] * a[i + d];
            }
            if sum > best {
                best = sum;
                best_d = d;
            }
        }
        Some((best_d as f32 * 1000.0 / self.env_hz as f32, best))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn envelope_peaks() {
        let x = vec![0i16, 10, -20, 0, 0, 5];
        let env = envelope(&x, 1000, 500);
        assert_eq!(env, vec![10.0, 20.0, 5.0]);
    }

    #[test]
    fn detects_delay() {
        let mut probe = LatencyProbe::new(1000);
        let base: Vec<i16> = (0..4000)
            .map(|i| ((i as f32 * 0.31).sin() * 12000.0) as i16)
            .collect();
        probe.push_received(&base);
        probe.push_vb(&base);
        let (delay, conf) = probe.delay_ms().unwrap();
        assert!(delay.abs() < 1.0, "delay {delay}");
        assert!(conf > 0.9);
    }

    #[test]
    fn no_signal_is_none() {
        let mut probe = LatencyProbe::new(1000);
        let silence = vec![0i16; 4000];
        probe.push_received(&silence);
        probe.push_vb(&silence);
        assert!(probe.delay_ms().is_none());
    }
}
