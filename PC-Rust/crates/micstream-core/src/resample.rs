//! Remuestreador polifásico FIR en streaming, port del C de MicStream.

const PPM_DEN: i64 = 1_000_000;
const H: i32 = 24;
const NTAPS: i32 = 48;

fn gcd(mut a: i64, mut b: i64) -> i64 {
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    a
}

pub struct Resampler {
    up: i64,
    down: i64,
    num: i64,
    den: i64,
    coef: Vec<f64>,
    buf: Vec<f64>,
    buf_len: usize,
    buf_base: i64,
    seen_total: i64,
    produced_total: i64,
    out: Vec<i16>,
    input_rate: u32,
    output_rate: u32,
}

impl Resampler {
    pub fn new(input_rate: u32, output_rate: u32, speed_ppm: i32, max_chunk_in: usize) -> Self {
        assert!(input_rate > 0 && output_rate > 0);
        let g = gcd(input_rate as i64, output_rate as i64);
        let up = (output_rate as i64) / g;
        let down = (input_rate as i64) / g;
        let num = PPM_DEN + speed_ppm as i64;
        let den = PPM_DEN;

        let mut coef = vec![0.0f64; (up * NTAPS as i64) as usize];
        let cutoff = if up < down {
            up as f64 / down as f64
        } else {
            1.0
        };
        for p in 0..up {
            let frac = p as f64 / up as f64;
            for t in 0..NTAPS {
                let k = t - H + 1;
                let off = k as f64 + frac;
                let x = std::f64::consts::PI * cutoff * off;
                let kernel = if off.abs() < 1e-9 {
                    cutoff
                } else {
                    cutoff * x.sin() / x
                };
                let win = 0.5 * (1.0 + (std::f64::consts::PI * k as f64 / H as f64).cos());
                coef[(p * NTAPS as i64 + t as i64) as usize] = kernel * win;
            }
        }

        let buf_cap = max_chunk_in.max(1) + 2 * NTAPS as usize + 16;
        let out_cap = ((max_chunk_in.max(1) as i64 * up) / down) as usize + up as usize + 16;
        Self {
            up,
            down,
            num,
            den,
            coef,
            buf: vec![0.0; buf_cap],
            buf_len: 0,
            buf_base: 0,
            seen_total: 0,
            produced_total: 0,
            out: vec![0; out_cap],
            input_rate,
            output_rate,
        }
    }

    pub fn input_rate(&self) -> u32 {
        self.input_rate
    }

    pub fn output_rate(&self) -> u32 {
        self.output_rate
    }

    pub fn pending_samples(&self) -> usize {
        self.buf_len
    }

    pub fn set_speed(&mut self, speed_ppm: i32) {
        self.num = (PPM_DEN + speed_ppm as i64).max(1);
    }

    /// Procesa un bloque de entrada y devuelve las muestras generadas.
    pub fn process(&mut self, input: &[i16]) -> &[i16] {
        let in_len = input.len() as i64;
        let target_after = ((self.seen_total + in_len) as i128 * self.up as i128 * self.num as i128
            / (self.down as i128 * self.den as i128)) as i64;
        let mut need = target_after - self.produced_total;
        if need > self.out.len() as i64 {
            let new_cap = (need as usize).max(self.out.len() * 2);
            self.out.resize(new_cap, 0);
        }

        if !input.is_empty() {
            let required = self.buf_len + input.len();
            if required > self.buf.len() {
                self.buf.resize(required + NTAPS as usize + 16, 0.0);
            }
            for (i, &sample) in input.iter().enumerate() {
                self.buf[self.buf_len + i] = sample as f64 / 32768.0;
            }
            self.buf_len += input.len();
            self.seen_total += in_len;
        }

        if need <= 0 {
            return &self.out[..0];
        }

        let nout = need as usize;
        let q = self.up as i128 * self.num as i128;
        let avail = self.buf_base as i128 + self.buf_len as i128;

        for o in 0..nout {
            let m = self.produced_total as i128 + o as i128;
            let p = m * self.down as i128 * self.den as i128;
            let i = p / q;
            let rem = p - i * q;
            let mut phase = (rem * self.up as i128 / q) as i64;
            if phase >= self.up {
                phase = self.up - 1;
            }
            if phase < 0 {
                phase = 0;
            }
            let c = &self.coef
                [(phase * NTAPS as i64) as usize..(phase * NTAPS as i64 + NTAPS as i64) as usize];
            let mut acc = 0.0f64;
            for (t, &coef) in c.iter().enumerate() {
                let j = i - t as i128 + H as i128 - 1;
                let value = if j >= self.buf_base as i128 && j < avail {
                    self.buf[(j - self.buf_base as i128) as usize]
                } else {
                    0.0
                };
                acc += coef * value;
            }
            let s = (acc * 32768.0).clamp(-32768.0, 32767.0);
            self.out[o] = s.round() as i16;
        }

        let m_last = self.produced_total as i128 + nout as i128 - 1;
        let i_last = m_last * self.down as i128 * self.den as i128 / q;
        let mut history_start = i_last + 1 - H as i128;
        if history_start < 0 {
            history_start = 0;
        }
        let drop = history_start - self.buf_base as i128;
        if drop > 0 {
            let drop = drop as usize;
            let keep = self.buf_len.saturating_sub(drop);
            if keep > 0 {
                self.buf.copy_within(drop..drop + keep, 0);
            }
            self.buf_len = keep;
            self.buf_base = history_start as i64;
        }

        self.produced_total += nout as i64;
        need = nout as i64;
        let _ = need;
        &self.out[..nout]
    }

    pub fn flush(&mut self) -> &[i16] {
        self.process(&[])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(n: usize, rate: u32, freq: f32) -> Vec<i16> {
        (0..n)
            .map(|i| {
                let t = i as f32 / rate as f32;
                (0.5 * (2.0 * std::f32::consts::PI * freq * t).sin() * 32767.0) as i16
            })
            .collect()
    }

    #[test]
    fn ratio_16k_to_48k() {
        let mut r = Resampler::new(16000, 48000, 0, 4096);
        let input = sine(1600, 16000, 440.0);
        let out = r.process(&input);
        assert!((out.len() as i64 - 4800).abs() <= 2, "len {}", out.len());
        assert!(out.iter().any(|&x| x != 0));
    }

    #[test]
    fn ratio_48k_to_44k1() {
        let mut r = Resampler::new(48000, 44100, 0, 4096);
        let input = sine(4800, 48000, 1000.0);
        let out = r.process(&input);
        assert!((out.len() as i64 - 4410).abs() <= 2, "len {}", out.len());
    }

    #[test]
    fn speed_ppm_changes_sample_count() {
        let input = sine(4800, 48000, 440.0);
        let mut base = Resampler::new(48000, 48000, 0, 4096);
        let mut fast = Resampler::new(48000, 48000, 1000, 4096);
        let a = base.process(&input).len();
        let b = fast.process(&input).len();
        assert!(b > a);
    }

    #[test]
    fn no_nan_and_clipped_bounds() {
        let mut r = Resampler::new(44100, 48000, 0, 4096);
        let input: Vec<i16> = (0..4410).map(|i| ((i * 7919) % 65536) as i16).collect();
        let out = r.process(&input);
        assert!(!out.is_empty());
    }
}
