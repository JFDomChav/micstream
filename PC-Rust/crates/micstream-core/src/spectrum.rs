//! Espectro por bandas logarítmicas, port de `spectrum_bands` de la DLL C.

use realfft::RealFftPlanner;

/// Magnitudes (0..1) de `num_bands` bandas logarítmicas entre 50 Hz y Nyquist.
pub fn spectrum_bands(samples: &[i16], rate: u32, num_bands: usize) -> Vec<f32> {
    let mut out = vec![0.0f32; num_bands];
    if num_bands == 0 || rate == 0 || samples.len() < 16 {
        return out;
    }
    let n = samples.len().min(65536);
    let mut m = 1usize;
    while m < n {
        m <<= 1;
    }
    if m > 65536 {
        m = 65536;
    }

    let mut planner = RealFftPlanner::<f64>::new();
    let fft = planner.plan_fft_forward(m);
    let mut input = vec![0.0f64; m];
    for i in 0..n {
        let w = 0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / (n - 1) as f64).cos();
        input[i] = samples[i] as f64 / 32768.0 * w;
    }
    let mut spectrum = fft.make_output_vec();
    if fft.process(&mut input, &mut spectrum).is_err() {
        return out;
    }

    let nyq = rate as f64 / 2.0;
    let minf = 50.0f64;
    let mut edges = vec![0.0f64; num_bands + 1];
    if nyq <= minf {
        edges[0] = 0.0;
        if num_bands >= 1 {
            edges[1] = nyq;
        }
    } else {
        let lmin = minf.log10();
        let lmax = nyq.log10();
        for (b, edge) in edges.iter_mut().enumerate() {
            *edge = 10f64.powf(lmin + (lmax - lmin) * b as f64 / num_bands as f64);
        }
        edges[0] = 0.0;
    }

    for b in 0..num_bands {
        let lo = edges[b];
        let hi = edges[b + 1];
        let mut peak = 0.0f64;
        for (k, c) in spectrum.iter().enumerate() {
            let freq = k as f64 * rate as f64 / m as f64;
            if freq >= lo && freq < hi {
                let mag = (c.re * c.re + c.im * c.im).sqrt() / n as f64;
                if mag > peak {
                    peak = mag;
                }
            }
        }
        let mut v = (peak * 4.0).clamp(0.0, 1.0);
        v = v.powf(0.7);
        out[b] = v as f32;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silence_is_zero() {
        let bands = spectrum_bands(&vec![0i16; 2048], 48000, 16);
        assert_eq!(bands.len(), 16);
        assert!(bands.iter().all(|&v| v == 0.0));
    }

    #[test]
    fn tone_peaks_in_expected_band() {
        let rate = 48000u32;
        let n = 4096;
        let freq = 1000.0f32;
        let samples: Vec<i16> = (0..n)
            .map(|i| {
                let t = i as f32 / rate as f32;
                (0.9 * (2.0 * std::f32::consts::PI * freq * t).sin() * 32767.0) as i16
            })
            .collect();
        let bands = spectrum_bands(&samples, rate, 16);
        let (idx, &peak) = bands
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.partial_cmp(b.1).unwrap())
            .unwrap();
        assert!(peak > 0.5, "peak {peak}");
        // 1000 Hz cae en la banda 7 de 16 (50 Hz..24 kHz logarítmico).
        assert!((idx as i32 - 7).abs() <= 1, "banda {idx}");
    }

    #[test]
    fn handles_short_input() {
        let bands = spectrum_bands(&[1, 2, 3], 48000, 8);
        assert_eq!(bands, vec![0.0; 8]);
    }
}
