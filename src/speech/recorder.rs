//! Microphone capture: the default input device, mixed to mono, kept in memory until dropped.

use std::sync::{Arc, Mutex};

use anyhow::{bail, Context, Result};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, SizedSample};

use super::wav;

/// Samples recorded so far, shared with the thread that transcribes them.
#[derive(Clone)]
pub struct Audio {
    samples: Arc<Mutex<Vec<f32>>>,
    rate: u32,
}

impl Audio {
    /// Everything recorded so far, at 16 kHz.
    pub fn snapshot(&self) -> Vec<f32> {
        let samples = self.samples.lock().map(|s| s.clone()).unwrap_or_default();
        wav::resample(&samples, self.rate)
    }
}

/// Records until dropped; the stream stays on the thread that started it.
pub struct Recorder {
    _stream: cpal::Stream,
    audio: Audio,
}

impl Recorder {
    pub fn start() -> Result<Self> {
        let device = cpal::default_host()
            .default_input_device()
            .context("no microphone found")?;
        let config = device
            .default_input_config()
            .context("the microphone has no usable format")?;
        let audio = Audio {
            samples: Arc::default(),
            rate: config.sample_rate().0,
        };
        let channels = usize::from(config.channels());
        let stream = match config.sample_format() {
            SampleFormat::F32 => input::<f32>(&device, &config.into(), channels, &audio)?,
            SampleFormat::I16 => input::<i16>(&device, &config.into(), channels, &audio)?,
            SampleFormat::U16 => input::<u16>(&device, &config.into(), channels, &audio)?,
            other => bail!("unsupported microphone format {other}"),
        };
        stream.play().context("could not start the microphone")?;
        Ok(Self {
            _stream: stream,
            audio,
        })
    }

    pub fn audio(&self) -> Audio {
        self.audio.clone()
    }
}

fn input<T: SizedSample>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    channels: usize,
    audio: &Audio,
) -> Result<cpal::Stream>
where
    f32: cpal::FromSample<T>,
{
    let sink = audio.samples.clone();
    let stream = device.build_input_stream(
        config,
        move |data: &[T], _| {
            let floats: Vec<f32> = data.iter().map(|s| s.to_sample::<f32>()).collect();
            if let Ok(mut samples) = sink.lock() {
                samples.extend(mono(&floats, channels));
            }
        },
        |_| {},
        None,
    );
    stream.context("could not open the microphone")
}

/// Interleaved frames of `channels` samples averaged to one.
fn mono(data: &[f32], channels: usize) -> Vec<f32> {
    if channels <= 1 {
        return data.to_vec();
    }
    data.chunks(channels)
        .map(|frame| frame.iter().sum::<f32>() / frame.len() as f32)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stereo_frames_are_averaged_to_mono() {
        assert_eq!(mono(&[1.0, 0.0, 0.5, 0.5], 2), vec![0.5, 0.5]);
        assert_eq!(mono(&[0.25, 0.75], 1), vec![0.25, 0.75]);
    }
}
