//! Captura opcional del lado de entrada de VB-Cable para medir el desfase.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{BufferSize, SampleFormat, SampleRate, StreamConfig, SupportedBufferSize};

use crate::audio::devices::{self, DeviceInfo};
use crate::error::AudioError;

pub struct CapturePlan {
    pub info: DeviceInfo,
    pub device: cpal::Device,
    pub config: StreamConfig,
    pub sample_format: SampleFormat,
    pub channels: u16,
    pub rate: u32,
}

fn choose_input_config(
    device: &cpal::Device,
    desired_rate: Option<u32>,
) -> Result<(StreamConfig, SampleFormat, u16, u32), AudioError> {
    let default = device.default_input_config().ok();
    let preferred = desired_rate.or_else(|| default.as_ref().map(|d| d.sample_rate().0));
    let mut best: Option<(cpal::SupportedStreamConfig, u32, i32)> = None;

    if let Ok(configs) = device.supported_input_configs() {
        for supported in configs {
            if !matches!(
                supported.sample_format(),
                SampleFormat::I16 | SampleFormat::F32
            ) {
                continue;
            }
            if supported.channels() != 1 && supported.channels() != 2 {
                continue;
            }
            let rate = preferred
                .unwrap_or(supported.max_sample_rate().0)
                .clamp(supported.min_sample_rate().0, supported.max_sample_rate().0);
            let concrete = supported.with_sample_rate(SampleRate(rate));
            let mut score = 0;
            if Some(rate) == preferred {
                score += 10;
            }
            if concrete.channels() == 1 {
                score += 4;
            }
            if concrete.sample_format() == SampleFormat::I16 {
                score += 2;
            }
            if best.as_ref().is_none_or(|b| score > b.2) {
                best = Some((concrete, rate, score));
            }
        }
    }

    let (supported, rate) = if let Some((supported, rate, _)) = best {
        (supported, rate)
    } else if let Some(default) = default {
        let rate = desired_rate.unwrap_or(default.sample_rate().0);
        (default, rate)
    } else {
        return Err(AudioError::Config(
            "el dispositivo no ofrece configuraciones de entrada".into(),
        ));
    };

    let mut config = supported.config();
    let frames = (rate * 5 / 1000).max(1);
    match supported.buffer_size() {
        SupportedBufferSize::Range { min, max } => {
            config.buffer_size = BufferSize::Fixed(frames.clamp(*min, *max));
        }
        SupportedBufferSize::Unknown => {
            config.buffer_size = BufferSize::Default;
        }
    }
    Ok((
        config,
        supported.sample_format(),
        supported.channels(),
        rate,
    ))
}

pub fn select_capture(
    hint: Option<&str>,
    desired_rate: Option<u32>,
) -> Result<CapturePlan, AudioError> {
    let info = devices::select_input(hint)?;
    let host = cpal::default_host();
    let mut selected: Option<cpal::Device> = None;
    if let Ok(inputs) = host.input_devices() {
        for (id, device) in inputs.enumerate() {
            let name = device.name().unwrap_or_default();
            if id == info.id || name == info.name {
                selected = Some(device);
                break;
            }
        }
    }
    let device = selected.ok_or_else(|| {
        AudioError::Open(format!(
            "no se encontró el dispositivo de entrada '{}'",
            info.name
        ))
    })?;
    let (config, sample_format, channels, rate) = choose_input_config(&device, desired_rate)?;
    Ok(CapturePlan {
        info,
        device,
        config,
        sample_format,
        channels,
        rate,
    })
}

fn stream_error(error: cpal::StreamError) {
    tracing::error!("error del stream de captura: {error}");
}

pub fn build_input<F>(plan: CapturePlan, mut sink: F) -> Result<cpal::Stream, AudioError>
where
    F: FnMut(&[i16]) + Send + 'static,
{
    let channels = plan.channels as usize;
    let mut scratch = vec![0i16; 8192];
    let stream = match plan.sample_format {
        SampleFormat::I16 => plan
            .device
            .build_input_stream::<i16, _, _>(
                &plan.config,
                move |data: &[i16], _| {
                    let frames = data.len() / channels;
                    if scratch.len() < frames {
                        scratch.resize(frames, 0);
                    }
                    for i in 0..frames {
                        scratch[i] = data[i * channels];
                    }
                    sink(&scratch[..frames]);
                },
                stream_error,
                None,
            )
            .map_err(|e| AudioError::Open(e.to_string()))?,
        SampleFormat::F32 => plan
            .device
            .build_input_stream::<f32, _, _>(
                &plan.config,
                move |data: &[f32], _| {
                    let frames = data.len() / channels;
                    if scratch.len() < frames {
                        scratch.resize(frames, 0);
                    }
                    for i in 0..frames {
                        scratch[i] = (data[i * channels].clamp(-1.0, 1.0) * 32767.0) as i16;
                    }
                    sink(&scratch[..frames]);
                },
                stream_error,
                None,
            )
            .map_err(|e| AudioError::Open(e.to_string()))?,
        other => {
            return Err(AudioError::Config(format!(
                "formato de captura no soportado: {other:?}"
            )))
        }
    };
    stream
        .play()
        .map_err(|e| AudioError::Runtime(e.to_string()))?;
    Ok(stream)
}
