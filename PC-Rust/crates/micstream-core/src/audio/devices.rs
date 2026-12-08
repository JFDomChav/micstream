//! Enumeración y selección de dispositivos de audio.

use cpal::traits::{DeviceTrait, HostTrait};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceInfo {
    pub id: usize,
    pub name: String,
    pub default_rate: u32,
    pub channels: u16,
}

pub fn is_vb_cable_name(name: &str) -> bool {
    let lower = name.to_lowercase();
    lower.contains("cable input") || (lower.contains("vb-audio") && !lower.contains("output"))
}

pub fn is_vb_cable_input_name(name: &str) -> bool {
    name.to_lowercase().contains("cable output")
}

fn info(id: usize, name: String, rate: u32, channels: u16) -> DeviceInfo {
    DeviceInfo {
        id,
        name,
        default_rate: rate,
        channels,
    }
}

pub fn list_output_devices() -> Vec<DeviceInfo> {
    let host = cpal::default_host();
    let Ok(devices) = host.output_devices() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (id, device) in devices.enumerate() {
        let name = device.name().unwrap_or_else(|_| format!("Salida {id}"));
        let (rate, channels) = match device.default_output_config() {
            Ok(cfg) => (cfg.sample_rate().0, cfg.channels()),
            Err(_) => {
                let mut found = (0, 0);
                if let Ok(mut configs) = device.supported_output_configs() {
                    if let Some(cfg) = configs.next() {
                        found = (cfg.max_sample_rate().0, cfg.channels());
                    }
                }
                found
            }
        };
        out.push(info(id, name, rate, channels));
    }
    out
}

pub fn list_input_devices() -> Vec<DeviceInfo> {
    let host = cpal::default_host();
    let Ok(devices) = host.input_devices() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (id, device) in devices.enumerate() {
        let name = device.name().unwrap_or_else(|_| format!("Entrada {id}"));
        let (rate, channels) = match device.default_input_config() {
            Ok(cfg) => (cfg.sample_rate().0, cfg.channels()),
            Err(_) => {
                let mut found = (0, 0);
                if let Ok(mut configs) = device.supported_input_configs() {
                    if let Some(cfg) = configs.next() {
                        found = (cfg.max_sample_rate().0, cfg.channels());
                    }
                }
                found
            }
        };
        out.push(info(id, name, rate, channels));
    }
    out
}

pub fn find_vb_cable() -> Option<DeviceInfo> {
    list_output_devices()
        .into_iter()
        .find(|d| is_vb_cable_name(&d.name))
}

pub fn find_vb_cable_input() -> Option<DeviceInfo> {
    list_input_devices()
        .into_iter()
        .find(|d| is_vb_cable_input_name(&d.name))
}

pub fn find_default_output() -> Option<DeviceInfo> {
    let devices = list_output_devices();
    if devices.is_empty() {
        return None;
    }
    let host = cpal::default_host();
    if let Some(default) = host.default_output_device() {
        if let Ok(name) = default.name() {
            if let Some(found) = devices.iter().find(|d| d.name == name) {
                if !is_vb_cable_name(&found.name) {
                    return Some(found.clone());
                }
            }
        }
    }
    devices.into_iter().find(|d| !is_vb_cable_name(&d.name))
}

pub fn candidate_output_devices() -> Vec<DeviceInfo> {
    let mut devices = list_output_devices();
    devices.sort_by_key(|d| if is_vb_cable_name(&d.name) { 0 } else { 1 });
    devices
}

fn choose<'a>(devices: &'a [DeviceInfo], hint: Option<&str>) -> Option<&'a DeviceInfo> {
    if let Some(hint) = hint {
        let hint_trim = hint.trim();
        if let Ok(idx) = hint_trim.parse::<usize>() {
            if let Some(found) = devices.iter().find(|d| d.id == idx) {
                return Some(found);
            }
        }
        if let Some(found) = devices.iter().find(|d| d.name == hint_trim) {
            return Some(found);
        }
        let lower = hint_trim.to_lowercase();
        if !lower.is_empty() {
            if let Some(found) = devices
                .iter()
                .find(|d| d.name.to_lowercase().contains(&lower))
            {
                return Some(found);
            }
        }
    }
    devices
        .iter()
        .find(|d| is_vb_cable_name(&d.name))
        .or_else(|| {
            let default = find_default_output();
            default
                .and_then(|d| devices.iter().find(|x| x.id == d.id))
                .or_else(|| devices.first())
        })
}

pub fn select_output(hint: Option<&str>) -> Result<DeviceInfo, crate::error::AudioError> {
    let devices = list_output_devices();
    if devices.is_empty() {
        return Err(crate::error::AudioError::NoDevice(
            "no hay dispositivos de salida".into(),
        ));
    }
    choose(&devices, hint).cloned().ok_or_else(|| {
        crate::error::AudioError::NoDevice("dispositivo de salida no encontrado".into())
    })
}

pub fn select_input(hint: Option<&str>) -> Result<DeviceInfo, crate::error::AudioError> {
    let devices = list_input_devices();
    if devices.is_empty() {
        return Err(crate::error::AudioError::NoDevice(
            "no hay dispositivos de entrada".into(),
        ));
    }
    if let Some(hint) = hint {
        let hint = hint.trim();
        if let Ok(idx) = hint.parse::<usize>() {
            if let Some(found) = devices.iter().find(|d| d.id == idx) {
                return Ok(found.clone());
            }
        }
        if let Some(found) = devices.iter().find(|d| d.name == hint) {
            return Ok(found.clone());
        }
        let lower = hint.to_lowercase();
        if let Some(found) = devices
            .iter()
            .find(|d| d.name.to_lowercase().contains(&lower))
        {
            return Ok(found.clone());
        }
    }
    devices
        .iter()
        .find(|d| is_vb_cable_input_name(&d.name))
        .or_else(|| devices.first())
        .cloned()
        .ok_or_else(|| {
            crate::error::AudioError::NoDevice("dispositivo de entrada no encontrado".into())
        })
}

pub fn device_label(info: &DeviceInfo) -> String {
    format!("{} [{}] ({} Hz)", info.name, info.id, info.default_rate)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vb_cable_names() {
        assert!(is_vb_cable_name("CABLE Input (VB-Audio Virtual Cable)"));
        assert!(is_vb_cable_name("VB-Audio VoiceMeeter Input"));
        assert!(!is_vb_cable_name("CABLE Output (VB-Audio Virtual Cable)"));
        assert!(is_vb_cable_input_name(
            "CABLE Output (VB-Audio Virtual Cable)"
        ));
        assert!(!is_vb_cable_input_name(
            "CABLE Input (VB-Audio Virtual Cable)"
        ));
    }
}
