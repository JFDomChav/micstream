//! Ocultación de pérdidas por forma de onda y empalme de silencios.
//!
//! Port de `PC/plc.py`. Se usa en el callback de audio: las operaciones son
//! O(n) o O(n²) sobre bloques pequeños y no bloquean.

pub const INT16_MAX: i16 = 32767;
pub const INT16_MIN: i16 = -32768;

fn round_i16(value: f32) -> i16 {
    let rounded = value.round_ties_even();
    if rounded > INT16_MAX as f32 {
        INT16_MAX
    } else if rounded < INT16_MIN as f32 {
        INT16_MIN
    } else {
        rounded as i16
    }
}

fn linspace(count: usize) -> Vec<f32> {
    if count == 0 {
        return Vec::new();
    }
    if count == 1 {
        return vec![0.0];
    }
    (0..count).map(|i| i as f32 / (count - 1) as f32).collect()
}

fn hanning(count: usize) -> Vec<f32> {
    if count == 0 {
        return Vec::new();
    }
    if count == 1 {
        return vec![1.0];
    }
    (0..count)
        .map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / (count - 1) as f32).cos())
        .collect()
}

/// Índice y energía de la ventana de `width` muestras de menor energía.
pub fn best_silence_index(x: &[i16], width: usize) -> Option<(usize, f64)> {
    if width == 0 || x.len() < width {
        return None;
    }
    let mut energy: f64 = x[..width]
        .iter()
        .map(|&v| {
            let f = v as f64;
            f * f
        })
        .sum();
    let mut best = 0usize;
    let mut best_energy = energy;
    for i in width..x.len() {
        let old = x[i - width] as f64;
        let new = x[i] as f64;
        energy += new * new - old * old;
        if energy < best_energy {
            best_energy = energy;
            best = i - width + 1;
        }
    }
    Some((best, best_energy))
}

fn cut_at(x: &[i16], start: usize, width: usize, crossfade: usize) -> Vec<i16> {
    let start = start.min(x.len());
    let end = (start + width).min(x.len());
    let a = &x[..start];
    let b = &x[end..];
    if width == 0 || b.is_empty() {
        return x.to_vec();
    }
    let cf = crossfade.min(width / 2).min(a.len()).min(b.len());
    if cf < 2 {
        let mut out = Vec::with_capacity(a.len() + b.len());
        out.extend_from_slice(a);
        out.extend_from_slice(b);
        return out;
    }
    let ramp = linspace(cf);
    let mut out = Vec::with_capacity(a.len() + b.len() - cf);
    out.extend_from_slice(&a[..a.len() - cf]);
    for i in 0..cf {
        let mix = (1.0 - ramp[i]) * a[a.len() - cf + i] as f32 + ramp[i] * b[i] as f32;
        out.push(round_i16(mix));
    }
    out.extend_from_slice(&b[cf..]);
    out
}

fn repeat_at(x: &[i16], idx: usize, width: usize, crossfade: usize) -> Vec<i16> {
    if width == 0 || idx + width > x.len() {
        return x.to_vec();
    }
    let part1 = &x[..idx + width];
    let part2 = &x[idx..];
    let cf = crossfade.min(width / 2).min(part1.len()).min(part2.len());
    if cf < 2 {
        let mut out = Vec::with_capacity(part1.len() + part2.len());
        out.extend_from_slice(part1);
        out.extend_from_slice(part2);
        return out;
    }
    let ramp = linspace(cf);
    let mut out = Vec::with_capacity(part1.len() + part2.len() - cf);
    out.extend_from_slice(&part1[..part1.len() - cf]);
    for i in 0..cf {
        let mix = (1.0 - ramp[i]) * part1[part1.len() - cf + i] as f32 + ramp[i] * part2[i] as f32;
        out.push(round_i16(mix));
    }
    out.extend_from_slice(&part2[cf..]);
    out
}

pub fn splice_silence(x: &[i16], width: usize, threshold: f64, crossfade: usize) -> Vec<i16> {
    let Some((idx, energy)) = best_silence_index(x, width) else {
        return x.to_vec();
    };
    if energy > threshold * threshold * width as f64 {
        return x.to_vec();
    }
    let cut_start = idx + width / 2;
    cut_at(x, cut_start, width, crossfade)
}

pub fn duplicate_silence(x: &[i16], width: usize, threshold: f64, crossfade: usize) -> Vec<i16> {
    let Some((idx, energy)) = best_silence_index(x, width) else {
        return x.to_vec();
    };
    if energy > threshold * threshold * width as f64 {
        return x.to_vec();
    }
    repeat_at(x, idx, width, crossfade)
}

pub struct WaveformPLC {
    pub output_rate: i32,
    crossfade_ms: i32,
    pub max_conceal_ms: i32,
    cf: usize,
    max_n: usize,
    grain: Option<Vec<i16>>,
    stream: Option<Vec<f32>>,
    stream_i: usize,
    concealed_n: usize,
    active: bool,
    tail: Option<Vec<f32>>,
    budget_n: usize,
    pub total_concealed: u64,
}

impl WaveformPLC {
    pub fn new(output_rate: i32, crossfade_ms: i32, max_conceal_ms: i32) -> Self {
        let mut plc = Self {
            output_rate,
            crossfade_ms,
            max_conceal_ms,
            cf: 1,
            max_n: 1,
            grain: None,
            stream: None,
            stream_i: 0,
            concealed_n: 0,
            active: false,
            tail: None,
            budget_n: 0,
            total_concealed: 0,
        };
        plc.recalc();
        plc
    }

    fn recalc(&mut self) {
        self.cf = ((self.output_rate * self.crossfade_ms / 1000).max(1)) as usize;
        self.max_n = ((self.output_rate * self.max_conceal_ms / 1000).max(self.cf as i32)) as usize;
    }

    pub fn set_rate(&mut self, rate: i32) {
        if rate > 0 && rate != self.output_rate {
            self.output_rate = rate;
            self.recalc();
            self.grain = None;
            self.stream = None;
        }
    }

    pub fn active(&self) -> bool {
        self.active
    }

    pub fn observe(&mut self, audio: &[i16], rate: i32) {
        self.set_rate(rate);
        if audio.is_empty() {
            return;
        }
        self.grain = Some(audio.to_vec());
        self.stream = None;
        self.stream_i = 0;
        self.tail = Some(
            audio[audio.len().saturating_sub(self.cf)..]
                .iter()
                .map(|&v| v as f32)
                .collect(),
        );
        self.active = false;
        self.concealed_n = 0;
        self.budget_n = self.budget_n.saturating_sub(2 * audio.len());
    }

    fn pitch_period(&self, grain: &[i16]) -> Option<usize> {
        let size = grain.len();
        let pmin = ((self.output_rate * 2 / 1000).max(2)) as usize;
        let pmax = (size / 2).min((self.output_rate * 16 / 1000) as usize);
        if pmax <= pmin + 1 {
            return None;
        }
        let mean = grain.iter().map(|&v| v as f64).sum::<f64>() / size as f64;
        let x: Vec<f64> = grain.iter().map(|&v| v as f64 - mean).collect();
        if x.iter().all(|&v| v == 0.0) {
            return None;
        }
        let mut ac = vec![0.0f64; size];
        for lag in 0..size {
            let mut sum = 0.0;
            for i in 0..size - lag {
                sum += x[i] * x[i + lag];
            }
            ac[lag] = sum;
        }
        let base = ac[0];
        if base <= 0.0 {
            return None;
        }
        for value in &mut ac {
            *value /= base;
        }
        let mut best_lag = pmin;
        let mut best = ac[pmin];
        for (lag, &value) in ac.iter().enumerate().take(pmax + 1).skip(pmin + 1) {
            if value > best {
                best = value;
                best_lag = lag;
            }
        }
        if best < 0.35 {
            return None;
        }
        Some(best_lag)
    }

    fn build_stream(&mut self) {
        let Some(grain) = self.grain.as_ref() else {
            return;
        };
        let g: Vec<f32> = grain.iter().map(|&v| v as f32).collect();
        let size = g.len();
        let cf = self.cf;
        let total = self.max_n + cf + size + 1;
        let period = self.pitch_period(grain);
        if let Some(period) = period {
            if 2 * period <= size {
                let frame = &g[size - 2 * period..];
                let win = hanning(2 * period);
                let mut stream = vec![0.0f32; total + 2 * period];
                let mut wsum = vec![0.0f32; stream.len()];
                let mut k = 0usize;
                while k * period < total {
                    let s = k * period;
                    let end = stream.len().min(s + 2 * period);
                    for i in 0..end - s {
                        stream[s + i] += frame[i] * win[i];
                        wsum[s + i] += win[i];
                    }
                    k += 1;
                }
                for (value, sum) in stream.iter_mut().zip(wsum.iter()) {
                    *value /= (*sum).max(1e-6);
                }
                self.stream = Some(stream);
                return;
            }
        }
        if size < 2 * cf {
            let reps = (total / size.max(1)) + 2;
            let mut stream = Vec::with_capacity(size * reps);
            for _ in 0..reps {
                stream.extend_from_slice(&g);
            }
            self.stream = Some(stream);
            return;
        }
        let step = size - cf;
        let mut stream = vec![0.0f32; total];
        let mut wsum = vec![0.0f32; total];
        let ramp = linspace(cf);
        let mut window = vec![1.0f32; size];
        window[..cf].copy_from_slice(&ramp);
        for i in 0..cf {
            window[size - cf + i] = 1.0 - ramp[i];
        }
        let mut k = 0usize;
        while k * step < total {
            let s = k * step;
            let end = total.min(s + size);
            for i in 0..end - s {
                stream[s + i] += g[i] * window[i];
                wsum[s + i] += window[i];
            }
            k += 1;
        }
        for (value, sum) in stream.iter_mut().zip(wsum.iter()) {
            *value /= (*sum).max(1e-6);
        }
        self.stream = Some(stream);
    }

    fn take(&mut self, n: usize) -> Option<Vec<f32>> {
        let stream = self.stream.as_ref()?;
        if n == 0 {
            return None;
        }
        let remaining = self.max_n.saturating_sub(self.concealed_n);
        let avail = n
            .min(remaining)
            .min(stream.len().saturating_sub(self.stream_i));
        if avail == 0 {
            return None;
        }
        let mut seg = stream[self.stream_i..self.stream_i + avail].to_vec();
        for (i, value) in seg.iter_mut().enumerate() {
            let t = (self.concealed_n + i) as f32;
            *value *= (1.0 - t / self.max_n.max(1) as f32).clamp(0.0, 1.0);
        }
        self.stream_i += avail;
        self.concealed_n += avail;
        if avail < n {
            seg.resize(n, 0.0);
        }
        Some(seg)
    }

    pub fn conceal(&mut self, n: usize) -> Vec<i16> {
        let mut out = vec![0i16; n];
        if n == 0 {
            return out;
        }
        if self.grain.as_ref().is_none_or(|g| g.is_empty()) {
            self.total_concealed += n as u64;
            return out;
        }
        if self.stream.is_none() {
            self.build_stream();
        }
        if !self.active {
            self.active = true;
            let start = self.budget_n.min(self.max_n);
            self.stream_i = start;
            self.concealed_n = start;
        }
        let mut produced = 0usize;
        while produced < n {
            let remaining = self.max_n.saturating_sub(self.concealed_n);
            if remaining == 0 {
                break;
            }
            let stream_len = self.stream.as_ref().map_or(0, |s| s.len());
            if self.stream_i >= stream_len {
                break;
            }
            let avail = (n - produced)
                .min(remaining)
                .min(stream_len - self.stream_i);
            if avail == 0 {
                break;
            }
            let mut seg: Vec<f32> = self
                .stream
                .as_ref()
                .unwrap()
                .iter()
                .skip(self.stream_i)
                .take(avail)
                .copied()
                .collect();
            for (i, value) in seg.iter_mut().enumerate() {
                let t = (self.concealed_n + i) as f32;
                *value *= (1.0 - t / self.max_n.max(1) as f32).clamp(0.0, 1.0);
            }
            if self.concealed_n == 0 {
                if let Some(tail) = &self.tail {
                    let cfn = self.cf.min(tail.len()).min(avail);
                    if cfn > 0 {
                        let ramp = linspace(cfn);
                        for i in 0..cfn {
                            let tail_value = tail[tail.len() - cfn + i];
                            seg[i] = (1.0 - ramp[i]) * tail_value + ramp[i] * seg[i];
                        }
                    }
                }
            }
            for (i, value) in seg.iter().enumerate() {
                out[produced + i] = round_i16(*value);
            }
            produced += avail;
            self.stream_i += avail;
            self.concealed_n += avail;
        }
        self.budget_n = self.concealed_n;
        self.total_concealed += produced as u64;
        out
    }

    pub fn resume(&mut self, audio: &[i16], rate: i32) -> Vec<i16> {
        self.set_rate(rate);
        if audio.is_empty() {
            return Vec::new();
        }
        let mut out: Vec<i16> = audio.to_vec();
        if self.active && self.stream.is_some() && self.grain.is_some() {
            let cf = self.cf.min(out.len());
            if let Some(cont) = self.take(cf) {
                let ramp = linspace(cf);
                for i in 0..cf {
                    let mixed = (1.0 - ramp[i]) * cont[i] + ramp[i] * out[i] as f32;
                    out[i] = round_i16(mixed);
                }
            }
        }
        self.grain = Some(out.clone());
        self.stream = None;
        self.stream_i = 0;
        self.tail = Some(
            out[out.len().saturating_sub(self.cf)..]
                .iter()
                .map(|&v| v as f32)
                .collect(),
        );
        self.active = false;
        self.concealed_n = 0;
        self.budget_n = self.budget_n.saturating_sub(2 * out.len());
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn voice(n: usize) -> Vec<i16> {
        (0..n)
            .map(|i| {
                let t = i as f32 / 48000.0;
                (0.4 * (2.0 * std::f32::consts::PI * 220.0 * t).sin() * 32767.0) as i16
            })
            .collect()
    }

    #[test]
    fn best_silence_finds_quiet_window() {
        let mut x = vec![20000i16; 100];
        for v in &mut x[40..60] {
            *v = 0;
        }
        let (idx, energy) = best_silence_index(&x, 10).unwrap();
        assert!((40..=50).contains(&idx), "idx {idx}");
        assert_eq!(energy, 0.0);
    }

    #[test]
    fn splice_shortens_only_on_silence() {
        let loud = vec![20000i16; 480];
        let same = splice_silence(&loud, 48, 200.0, 24);
        assert_eq!(same.len(), loud.len());

        let mut quiet = voice(4800);
        for v in &mut quiet[2000..2100] {
            *v = 0;
        }
        let cut = splice_silence(&quiet, 48, 200.0, 24);
        assert!(cut.len() < quiet.len());
    }

    #[test]
    fn duplicate_lengthens_only_on_silence() {
        let mut quiet = voice(4800);
        for v in &mut quiet[2000..2100] {
            *v = 0;
        }
        let longer = duplicate_silence(&quiet, 48, 200.0, 24);
        assert!(longer.len() > quiet.len());
    }

    #[test]
    fn conceals_and_resumes_without_panicking() {
        let mut plc = WaveformPLC::new(48000, 5, 60);
        let frame = voice(480);
        plc.observe(&frame, 48000);
        let out = plc.conceal(240);
        assert_eq!(out.len(), 240);
        assert!(plc.active());
        assert!(out.iter().any(|&v| v != 0));
        let resumed = plc.resume(&voice(240), 48000);
        assert_eq!(resumed.len(), 240);
        assert!(!plc.active());
    }

    #[test]
    fn conceal_is_bounded_by_max_ms() {
        let mut plc = WaveformPLC::new(48000, 5, 20);
        plc.observe(&voice(480), 48000);
        let out = plc.conceal(9600);
        assert_eq!(out.len(), 9600);
        // Después del presupuesto de 20 ms, el resto queda a cero.
        assert!(out[960..].iter().all(|&v| v == 0));
    }

    #[test]
    fn no_grain_gives_silence() {
        let mut plc = WaveformPLC::new(48000, 5, 60);
        let out = plc.conceal(480);
        assert_eq!(out, vec![0i16; 480]);
    }
}
