//! Live microphone capture via cpal (feature `audio`).
//!
//! Honors the plan's cpal gotchas: enumerate devices on every session start
//! (never cache — AirPods UID changes), 1024-sample frames, resample to 16kHz
//! mono before STT. On device route change the stream errors; we drop it and
//! re-enumerate rather than trying to repair.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use crossbeam_channel::{Receiver, Sender};

use super::{FRAME_SIZE, SAMPLE_RATE};
use crate::error::{JarvisError, Result};

/// A running capture session streaming 16kHz mono f32 frames.
pub struct CaptureSession {
    _stream: cpal::Stream,
    pub frames: Receiver<Vec<f32>>,
}

impl CaptureSession {
    /// Start capture on the default input device. Enumerated fresh each call.
    pub fn start() -> Result<CaptureSession> {
        let host = cpal::default_host();
        let device = host
            .default_input_device()
            .ok_or_else(|| JarvisError::AudioDeviceBusy("no input device".into()))?;
        let config = device
            .default_input_config()
            .map_err(|e| JarvisError::AudioDeviceBusy(e.to_string()))?;
        let src_rate = config.sample_rate().0;
        let channels = config.channels() as usize;

        let (tx, rx): (Sender<Vec<f32>>, Receiver<Vec<f32>>) = crossbeam_channel::unbounded();
        let err_fn = |e| tracing::error!("audio stream error: {e}");

        let stream = match config.sample_format() {
            cpal::SampleFormat::F32 => device.build_input_stream(
                &config.into(),
                move |data: &[f32], _| {
                    let mono = downmix_resample(data, channels, src_rate, SAMPLE_RATE);
                    for frame in mono.chunks(FRAME_SIZE) {
                        let _ = tx.send(frame.to_vec());
                    }
                },
                err_fn,
                None,
            ),
            other => {
                return Err(JarvisError::AudioDeviceBusy(format!(
                    "unsupported sample format {other:?}"
                )))
            }
        }
        .map_err(|e| JarvisError::AudioDeviceBusy(e.to_string()))?;

        stream
            .play()
            .map_err(|e| JarvisError::AudioDeviceBusy(e.to_string()))?;
        Ok(CaptureSession { _stream: stream, frames: rx })
    }
}

/// Downmix to mono and linearly resample to `dst_rate`. Good enough for STT;
/// whisper.cpp will not resample for us so we must hit 16kHz exactly.
fn downmix_resample(data: &[f32], channels: usize, src_rate: u32, dst_rate: u32) -> Vec<f32> {
    let mono: Vec<f32> = if channels <= 1 {
        data.to_vec()
    } else {
        data.chunks(channels)
            .map(|c| c.iter().sum::<f32>() / channels as f32)
            .collect()
    };
    if src_rate == dst_rate {
        return mono;
    }
    let ratio = dst_rate as f32 / src_rate as f32;
    let out_len = (mono.len() as f32 * ratio) as usize;
    (0..out_len)
        .map(|i| {
            let src_idx = (i as f32 / ratio) as usize;
            mono.get(src_idx).copied().unwrap_or(0.0)
        })
        .collect()
}
