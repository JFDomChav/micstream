//! Configuración persistente del overlay (mismas claves que la versión Python).

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::paths::data_path;

pub const MIN_OPACITY: f32 = 0.2;
pub const MAX_OPACITY: f32 = 1.0;
pub const MIN_WIDTH: i32 = 25;
pub const MAX_WIDTH: i32 = 600;
pub const DEFAULT_WIDTH: i32 = 220;
pub const ORIENTATIONS: [&str; 2] = ["horizontal", "vertical"];

pub fn clamp_opacity(value: f32) -> f32 {
    value.clamp(MIN_OPACITY, MAX_OPACITY)
}

pub fn clamp_width(value: i32) -> i32 {
    value.clamp(MIN_WIDTH, MAX_WIDTH)
}

pub fn normalize_orientation(value: &str) -> String {
    if ORIENTATIONS.contains(&value) {
        value.to_string()
    } else {
        "horizontal".to_string()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct OverlayFile {
    pub x: i32,
    pub y: i32,
    pub opacity: f32,
    pub orientation: String,
    pub width: i32,
}

impl Default for OverlayFile {
    fn default() -> Self {
        Self {
            x: 80,
            y: 80,
            opacity: 0.6,
            orientation: "horizontal".into(),
            width: DEFAULT_WIDTH,
        }
    }
}

#[derive(Debug, Clone)]
pub struct OverlayConfig {
    pub path: PathBuf,
    pub x: i32,
    pub y: i32,
    pub opacity: f32,
    pub orientation: String,
    pub width: i32,
}

impl OverlayConfig {
    pub fn new(path: impl AsRef<Path>) -> Self {
        let path = path.as_ref().to_path_buf();
        let mut cfg = Self {
            path,
            x: 80,
            y: 80,
            opacity: 0.6,
            orientation: "horizontal".into(),
            width: DEFAULT_WIDTH,
        };
        cfg.load();
        cfg
    }

    pub fn default_path() -> Self {
        Self::new(data_path("overlay_config.json"))
    }

    pub fn load(&mut self) {
        let Ok(text) = fs::read_to_string(&self.path) else {
            return;
        };
        let Ok(file) = serde_json::from_str::<OverlayFile>(&text) else {
            return;
        };
        self.x = file.x;
        self.y = file.y;
        self.opacity = clamp_opacity(file.opacity);
        self.orientation = normalize_orientation(&file.orientation);
        self.width = clamp_width(file.width);
    }

    pub fn save(&self) {
        let file = OverlayFile {
            x: self.x,
            y: self.y,
            opacity: self.opacity,
            orientation: self.orientation.clone(),
            width: self.width,
        };
        let Ok(text) = serde_json::to_string(&file) else {
            return;
        };
        let tmp = self.path.with_extension("json.tmp");
        if fs::write(&tmp, text).is_ok() {
            let _ = fs::rename(&tmp, &self.path);
        }
    }

    pub fn set_opacity(&mut self, value: f32) {
        self.opacity = clamp_opacity(value);
        self.save();
    }

    pub fn set_width(&mut self, value: i32) {
        self.width = clamp_width(value);
        self.save();
    }

    pub fn set_orientation(&mut self, value: &str) {
        self.orientation = normalize_orientation(value);
        self.save();
    }

    pub fn set_position(&mut self, x: i32, y: i32) {
        self.x = x;
        self.y = y;
        self.save();
    }

    pub fn logical_size(&self) -> (i32, i32) {
        let w = clamp_width(self.width);
        if self.orientation == "vertical" {
            (56, w)
        } else {
            (w, 56)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamps() {
        assert_eq!(clamp_opacity(0.0), 0.2);
        assert_eq!(clamp_opacity(2.0), 1.0);
        assert_eq!(clamp_width(0), 25);
        assert_eq!(clamp_width(9999), 600);
        assert_eq!(normalize_orientation("vertical"), "vertical");
        assert_eq!(normalize_orientation("otra"), "horizontal");
    }

    #[test]
    fn roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("overlay_config.json");
        let mut cfg = OverlayConfig::new(&path);
        cfg.opacity = 0.33;
        cfg.width = 333;
        cfg.orientation = "vertical".into();
        cfg.x = 12;
        cfg.y = 34;
        cfg.save();
        let loaded = OverlayConfig::new(&path);
        assert!((loaded.opacity - 0.33).abs() < 1e-6);
        assert_eq!(loaded.width, 333);
        assert_eq!(loaded.orientation, "vertical");
        assert_eq!((loaded.x, loaded.y), (12, 34));
    }
}
