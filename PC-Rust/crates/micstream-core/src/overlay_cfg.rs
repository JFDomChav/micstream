//! Configuración persistente del overlay.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::paths::data_path;

pub const MIN_OPACITY: f32 = 0.2;
pub const MAX_OPACITY: f32 = 1.0;
/// Tamaño mínimo para que quepan la cabecera y las 16 barras sin romperse.
pub const MIN_SIZE: i32 = 64;
/// Tope duro del archivo; el máximo real es la resolución de la pantalla.
pub const MAX_SIZE: i32 = 16_384;
pub const DEFAULT_WIDTH: i32 = 220;
pub const DEFAULT_HEIGHT: i32 = 64;
pub const DEFAULT_VERTICAL_WIDTH: i32 = 64;
pub const DEFAULT_VERTICAL_HEIGHT: i32 = 112;
pub const ORIENTATIONS: [&str; 2] = ["horizontal", "vertical"];

pub fn clamp_opacity(value: f32) -> f32 {
    value.clamp(MIN_OPACITY, MAX_OPACITY)
}

pub fn clamp_size(value: i32) -> i32 {
    value.clamp(MIN_SIZE, MAX_SIZE)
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
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    pub x: i32,
    pub y: i32,
    pub opacity: f32,
    pub orientation: String,
    pub width: i32,
    /// `None` en archivos antiguos: `width` era la dimensión larga.
    pub height: Option<i32>,
}

impl Default for OverlayFile {
    fn default() -> Self {
        Self {
            enabled: true,
            x: 80,
            y: 80,
            opacity: 0.6,
            orientation: "horizontal".into(),
            width: DEFAULT_WIDTH,
            height: None,
        }
    }
}

fn default_enabled() -> bool {
    true
}

#[derive(Debug, Clone)]
pub struct OverlayConfig {
    pub path: PathBuf,
    pub enabled: bool,
    pub x: i32,
    pub y: i32,
    pub opacity: f32,
    pub orientation: String,
    pub width: i32,
    pub height: i32,
}

impl OverlayConfig {
    pub fn new(path: impl AsRef<Path>) -> Self {
        let path = path.as_ref().to_path_buf();
        let mut cfg = Self {
            path,
            enabled: true,
            x: 80,
            y: 80,
            opacity: 0.6,
            orientation: "horizontal".into(),
            width: DEFAULT_WIDTH,
            height: DEFAULT_HEIGHT,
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
        self.enabled = file.enabled;
        self.x = file.x;
        self.y = file.y;
        self.opacity = clamp_opacity(file.opacity);
        self.orientation = normalize_orientation(&file.orientation);

        match file.height {
            Some(height) => {
                self.width = clamp_size(file.width);
                self.height = clamp_size(height);
            }
            None => {
                // Migración: `width` era la dimensión larga del overlay.
                let long = clamp_size(file.width);
                if self.orientation == "vertical" {
                    self.width = DEFAULT_VERTICAL_WIDTH;
                    self.height = long;
                } else {
                    self.width = long;
                    self.height = DEFAULT_HEIGHT;
                }
            }
        }
    }

    pub fn save(&self) {
        let file = OverlayFile {
            enabled: self.enabled,
            x: self.x,
            y: self.y,
            opacity: self.opacity,
            orientation: self.orientation.clone(),
            width: self.width,
            height: Some(self.height),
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
        self.width = clamp_size(value);
        self.save();
    }

    pub fn set_height(&mut self, value: i32) {
        self.height = clamp_size(value);
        self.save();
    }

    pub fn set_size(&mut self, width: i32, height: i32) {
        self.width = clamp_size(width);
        self.height = clamp_size(height);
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
        (clamp_size(self.width), clamp_size(self.height))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamps() {
        assert_eq!(clamp_opacity(0.0), 0.2);
        assert_eq!(clamp_opacity(2.0), 1.0);
        assert_eq!(clamp_size(0), MIN_SIZE);
        assert_eq!(clamp_size(99_999), MAX_SIZE);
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
        cfg.height = 210;
        cfg.orientation = "vertical".into();
        cfg.x = 12;
        cfg.y = 34;
        cfg.save();
        let loaded = OverlayConfig::new(&path);
        assert!((loaded.opacity - 0.33).abs() < 1e-6);
        assert_eq!((loaded.width, loaded.height), (333, 210));
        assert_eq!(loaded.orientation, "vertical");
        assert_eq!((loaded.x, loaded.y), (12, 34));
    }

    #[test]
    fn migrates_old_width_only_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("overlay_config.json");
        fs::write(
            &path,
            r#"{"enabled":true,"x":0,"y":52,"opacity":1.0,"orientation":"vertical","width":112}"#,
        )
        .unwrap();
        let cfg = OverlayConfig::new(&path);
        assert_eq!((cfg.width, cfg.height), (64, 112));

        fs::write(
            &path,
            r#"{"enabled":true,"x":0,"y":52,"opacity":1.0,"orientation":"horizontal","width":220}"#,
        )
        .unwrap();
        let cfg = OverlayConfig::new(&path);
        assert_eq!((cfg.width, cfg.height), (220, 64));
    }
}
