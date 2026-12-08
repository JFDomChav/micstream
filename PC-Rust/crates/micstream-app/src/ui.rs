//! Componentes de visualización: medidores, normalización y espectrograma.

use std::collections::VecDeque;

use eframe::egui;
use micstream_core::spectrum::spectrum_bands;

pub struct AudioLevelFeed {
    pub rate: u32,
    pub window: usize,
    pub num_bands: usize,
    buf: Vec<i16>,
    pos: usize,
    filled: usize,
}

impl AudioLevelFeed {
    pub fn new(rate: u32, window: usize, num_bands: usize) -> Self {
        Self {
            rate,
            window: window.max(16),
            num_bands,
            buf: vec![0i16; window.max(16)],
            pos: 0,
            filled: 0,
        }
    }

    pub fn push(&mut self, frames: &[i16]) {
        let n = frames.len();
        if n == 0 {
            return;
        }
        if n >= self.window {
            self.buf.copy_from_slice(&frames[n - self.window..]);
            self.pos = 0;
            self.filled = self.window;
            return;
        }
        let end = self.pos + n;
        if end <= self.window {
            self.buf[self.pos..end].copy_from_slice(frames);
        } else {
            let over = end - self.window;
            let first = n - over;
            self.buf[self.pos..].copy_from_slice(&frames[..first]);
            self.buf[..over].copy_from_slice(&frames[first..]);
        }
        self.pos = end % self.window;
        self.filled = (self.filled + n).min(self.window);
    }

    pub fn samples(&self) -> Vec<i16> {
        if self.filled < 16 {
            return Vec::new();
        }
        if self.pos == 0 {
            return self.buf.clone();
        }
        let mut out = Vec::with_capacity(self.window);
        out.extend_from_slice(&self.buf[self.pos..]);
        out.extend_from_slice(&self.buf[..self.pos]);
        out
    }

    pub fn bands(&self) -> Vec<f32> {
        spectrum_bands(&self.samples(), self.rate, self.num_bands)
    }
}

pub struct DisplayNormalizer {
    pub decay: f32,
    pub floor: f32,
    pub curve: f32,
    pub reference: f32,
}

impl DisplayNormalizer {
    pub fn new() -> Self {
        Self {
            decay: 0.8,
            floor: 0.005,
            curve: 0.5,
            reference: 0.005,
        }
    }

    pub fn update(&mut self, bands: &[f32]) -> f32 {
        let live = bands.iter().copied().fold(0.0f32, f32::max);
        self.reference = (self.reference * self.decay).max(live).max(self.floor);
        self.reference
    }

    pub fn normalize(&self, value: f32) -> f32 {
        if value <= 1e-6 || self.reference <= 0.0 {
            0.0
        } else {
            (value / self.reference).min(1.0).powf(self.curve)
        }
    }

    pub fn normalize_bands(&mut self, bands: &[f32]) -> Vec<f32> {
        self.update(bands);
        bands.iter().map(|&v| self.normalize(v)).collect()
    }
}

pub struct Spectrogram {
    pub num_bands: usize,
    pub history: usize,
    columns: VecDeque<Vec<f32>>,
}

impl Spectrogram {
    pub fn new(num_bands: usize, history: usize) -> Self {
        Self {
            num_bands,
            history: history.max(1),
            columns: VecDeque::with_capacity(history.max(1)),
        }
    }

    pub fn add_column(&mut self, bands: &[f32]) {
        if bands.len() != self.num_bands {
            return;
        }
        let col: Vec<f32> = bands.iter().map(|v| v.clamp(0.0, 1.0)).collect();
        if self.columns.len() == self.history {
            self.columns.pop_front();
        }
        self.columns.push_back(col);
    }

    /// Frame plano (columnas x bandas), de la más antigua a la más nueva.
    pub fn flat(&self) -> (Vec<f32>, usize) {
        let history = self.columns.len();
        if history == 0 {
            return (vec![0.0; self.num_bands], 1);
        }
        let mut out = Vec::with_capacity(history * self.num_bands);
        for col in &self.columns {
            out.extend_from_slice(col);
        }
        (out, history)
    }
}

/// Vista del overlay: espectrograma + normalización AGC de la vista.
pub struct OverlayFeed {
    pub spec: Spectrogram,
    pub norm: DisplayNormalizer,
}

impl OverlayFeed {
    pub fn new(num_bands: usize, history: usize) -> Self {
        Self {
            spec: Spectrogram::new(num_bands, history),
            norm: DisplayNormalizer::new(),
        }
    }

    pub fn push(&mut self, bands: &[f32]) {
        self.norm.update(bands);
        let normalized: Vec<f32> = bands.iter().map(|&v| self.norm.normalize(v)).collect();
        self.spec.add_column(&normalized);
    }

    pub fn frame(&self) -> (Vec<f32>, usize) {
        self.spec.flat()
    }
}

pub fn draw_bars(ui: &mut egui::Ui, display: &[f32], height: f32) {
    let width = ui.available_width().max(1.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, egui::Color32::from_rgb(0x10, 0x1a, 0x18));
    let bands = display.len().max(1);
    let band_w = rect.width() / bands as f32;
    let fill = egui::Color32::from_rgb(0x1f, 0x8f, 0x6b);
    for (i, &value) in display.iter().enumerate() {
        let v = value.clamp(0.0, 1.0);
        let h = (rect.height() * v).max(1.0);
        let x0 = rect.left() + i as f32 * band_w + 1.0;
        let x1 = rect.left() + (i + 1) as f32 * band_w - 1.0;
        painter.rect_filled(
            egui::Rect::from_min_max(
                egui::pos2(x0, rect.bottom() - h),
                egui::pos2(x1.max(x0 + 1.0), rect.bottom()),
            ),
            0.0,
            fill,
        );
    }
}
