//! Apertura de streams de salida con cpal (WASAPI en Windows).

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{BufferSize, SampleFormat, SampleRate, StreamConfig, SupportedBufferSize};

use crate::audio::devices::{self, DeviceInfo};
use crate::error::AudioError;

pub struct OutputPlan {
    pub info: DeviceInfo,
    pub device: cpal::Device,
    pub config: StreamConfig,
    pub sample_format: SampleFormat,
    pub channels: u16,
    pub rate: u32,
    pub block_frames: u32,
}

struct Chosen {
    supported: cpal::SupportedStreamConfig,
    rate: u32,
    score: i32,
}
fn choose_config(
    device: &cpal::Device,
    desired_rate: Option<u32>,
    block_ms: u32,
) -> Result<OutputPlanConfig, AudioError> {
    let default = device.default_output_config().ok();
    let preferred_rate = desired_rate.or_else(|| default.as_ref().map(|d| d.sample_rate().0));

    let mut best: Option<Chosen> = None;
    if let Ok(configs) = device.supported_output_configs() {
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
            let rate = preferred_rate
                .unwrap_or(supported.max_sample_rate().0)
                .clamp(supported.min_sample_rate().0, supported.max_sample_rate().0);
            let concrete = supported.with_sample_rate(SampleRate(rate));
            let mut score = 0;
            if concrete.channels() == 1 {
                score += 100;
            }
            if concrete.sample_format() == SampleFormat::I16 {
                score += 20;
            }
            if Some(rate) == preferred_rate {
                score += 10;
            }
            if default.as_ref().is_some_and(|d| d.sample_rate().0 == rate) {
                score += 2;
            }
            if best.as_ref().is_none_or(|b| score > b.score) {
                best = Some(Chosen {
                    supported: concrete,
                    rate,
                    score,
                });
            }
        }
    }

    let chosen = if let Some(chosen) = best {
        chosen
    } else if let Some(default) = default {
        let format = default.sample_format();
        if !matches!(format, SampleFormat::I16 | SampleFormat::F32) {
            return Err(AudioError::Config(format!(
                "formato de muestra no soportado: {format:?}"
            )));
        }
        if default.channels() != 1 && default.channels() != 2 {
            return Err(AudioError::Config(format!(
                "canales no soportados: {}",
                default.channels()
            )));
        }
        let rate = desired_rate.unwrap_or(default.sample_rate().0);
        Chosen {
            supported: default,
            rate,
            score: 0,
        }
    } else {
        return Err(AudioError::Config(
            "el dispositivo no ofrece configuraciones de salida".into(),
        ));
    };

    let supported = chosen.supported;
    let mut config = supported.config();
    let mut block_frames = (chosen.rate * block_ms.max(1) / 1000).max(1);
    match supported.buffer_size() {
        SupportedBufferSize::Range { min, max } => {
            block_frames = block_frames.clamp(*min, *max);
            config.buffer_size = BufferSize::Fixed(block_frames);
        }
        SupportedBufferSize::Unknown => {
            config.buffer_size = BufferSize::Default;
        }
    }
    Ok(OutputPlanConfig {
        config,
        sample_format: supported.sample_format(),
        channels: supported.channels(),
        rate: chosen.rate,
        block_frames,
    })
}

struct OutputPlanConfig {
    config: StreamConfig,
    sample_format: SampleFormat,
    channels: u16,
    rate: u32,
    block_frames: u32,
}

pub fn select_output(
    hint: Option<&str>,
    desired_rate: Option<u32>,
    block_ms: u32,
) -> Result<OutputPlan, AudioError> {
    let info = devices::select_output(hint)?;
    let host = cpal::default_host();
    let mut selected: Option<cpal::Device> = None;
    if let Ok(outputs) = host.output_devices() {
        for (id, device) in outputs.enumerate() {
            let name = device.name().unwrap_or_default();
            if id == info.id || name == info.name {
                selected = Some(device);
                break;
            }
        }
    }
    let device = selected.ok_or_else(|| {
        AudioError::Open(format!("no se encontró el dispositivo '{}'", info.name))
    })?;
    let chosen = choose_config(&device, desired_rate, block_ms)?;
    Ok(OutputPlan {
        info,
        device,
        config: chosen.config,
        sample_format: chosen.sample_format,
        channels: chosen.channels,
        rate: chosen.rate,
        block_frames: chosen.block_frames,
    })
}

fn stream_error(error: cpal::StreamError) {
    tracing::error!("error del stream de audio: {error}");
}

pub fn build_output<F>(plan: OutputPlan, mut fill: F) -> Result<cpal::Stream, AudioError>
where
    F: FnMut(&mut [i16]) + Send + 'static,
{
    let channels = plan.channels as usize;
    let mut scratch = vec![0i16; 8192];
    let stream = match plan.sample_format {
        SampleFormat::I16 => plan
            .device
            .build_output_stream::<i16, _, _>(
                &plan.config,
                move |data: &mut [i16], _| {
                    let frames = data.len() / channels;
                    if scratch.len() < frames {
                        scratch.resize(frames, 0);
                    }
                    fill(&mut scratch[..frames]);
                    for i in 0..frames {
                        let value = scratch[i];
                        for ch in 0..channels {
                            data[i * channels + ch] = value;
                        }
                    }
                },
                stream_error,
                None,
            )
            .map_err(|e| AudioError::Open(e.to_string()))?,
        SampleFormat::F32 => plan
            .device
            .build_output_stream::<f32, _, _>(
                &plan.config,
                move |data: &mut [f32], _| {
                    let frames = data.len() / channels;
                    if scratch.len() < frames {
                        scratch.resize(frames, 0);
                    }
                    fill(&mut scratch[..frames]);
                    for i in 0..frames {
                        let value = (scratch[i] as f32 / 32768.0).clamp(-1.0, 1.0);
                        for ch in 0..channels {
                            data[i * channels + ch] = value;
                        }
                    }
                },
                stream_error,
                None,
            )
            .map_err(|e| AudioError::Open(e.to_string()))?,
        other => {
            return Err(AudioError::Config(format!(
                "formato de salida no soportado: {other:?}"
            )))
        }
    };
    stream
        .play()
        .map_err(|e| AudioError::Runtime(e.to_string()))?;
    Ok(stream)
}
