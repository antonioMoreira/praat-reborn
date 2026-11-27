//! Sample-accurate playback of a part of an in-memory sound.
//!
//! The UI sends commands through a lock-free ring buffer; the audio callback reads
//! straight from the shared sample slices (no copy, no seek, no allocation) and
//! publishes its position through an atomic. Looping wraps inside the callback, so
//! there is no gap between repeats.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

use super::AudioBuffer;

#[derive(Debug, thiserror::Error)]
pub enum PlayerError {
    #[error("no audio output device")]
    NoDevice,
    #[error("audio output error: {0}")]
    Cpal(String),
}

#[derive(Debug, Clone, Copy)]
enum Command {
    Play { i1: usize, i2: usize, looped: bool },
    Stop,
}

/// Snapshot of the playback state, cheap to read from the UI every frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlayState {
    pub playing: bool,
    /// Current position in file samples.
    pub sample: u64,
}

struct Shared {
    playing: AtomicBool,
    sample: AtomicU64,
}

pub struct Player {
    tx: rtrb::Producer<Command>,
    shared: Arc<Shared>,
    sample_rate: u32,
    len: usize,
    _stream: cpal::Stream,
}

impl std::fmt::Debug for Player {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Player").field("sample_rate", &self.sample_rate).finish_non_exhaustive()
    }
}

impl Player {
    pub fn new(buffer: &AudioBuffer) -> Result<Self, PlayerError> {
        let host = cpal::default_host();
        let device = host.default_output_device().ok_or(PlayerError::NoDevice)?;
        let default = device.default_output_config().map_err(|e| PlayerError::Cpal(e.to_string()))?;
        let out_channels = default.channels().max(1);

        // Prefer the file's own rate (exact, PipeWire resamples); fall back to the device rate.
        let mut last_err = None;
        for rate in [buffer.sample_rate, default.sample_rate()] {
            let config = cpal::StreamConfig {
                channels: out_channels,
                sample_rate: rate,
                buffer_size: cpal::BufferSize::Default,
            };
            match Self::build(&device, config, buffer) {
                Ok(p) => return Ok(p),
                Err(e) => {
                    tracing::warn!(rate, error = %e, "cannot open output stream at this rate");
                    last_err = Some(e);
                }
            }
        }
        Err(last_err.unwrap_or(PlayerError::NoDevice))
    }

    fn build(device: &cpal::Device, config: cpal::StreamConfig, buffer: &AudioBuffer) -> Result<Self, PlayerError> {
        let (tx, mut rx) = rtrb::RingBuffer::<Command>::new(64);
        let shared = Arc::new(Shared { playing: AtomicBool::new(false), sample: AtomicU64::new(0) });
        let cb_shared = Arc::clone(&shared);

        let left = Arc::clone(&buffer.channels[0]);
        let right = Arc::clone(buffer.channels.get(1).unwrap_or(&buffer.channels[0]));
        let out_ch = config.channels as usize;
        // File samples advanced per output frame (exactly 1.0 when rates match).
        let step = buffer.sample_rate as f64 / config.sample_rate as f64;

        let out_rate = config.sample_rate as f64;
        let mut pos = 0.0f64;
        let mut i1 = 0usize;
        let mut i2 = 0usize;
        let mut looped = false;
        let mut wrapped = false;
        let mut playing = false;
        // Output frames still in flight after the last sample was written (latency tail).
        let mut drain = 0usize;

        let data_cb = move |out: &mut [f32], info: &cpal::OutputCallbackInfo| {
            while let Ok(cmd) = rx.pop() {
                match cmd {
                    Command::Play { i1: a, i2: b, looped: l } => {
                        (i1, i2, looped, playing, pos, wrapped, drain) = (a, b, l, b > a, a as f64, false, 0);
                    }
                    Command::Stop => (playing, drain) = (false, 0),
                }
            }
            let ts = info.timestamp();
            let latency = (ts.playback.duration_since(ts.callback).as_secs_f64() * out_rate) as usize;
            let frames = out.len() / out_ch;
            let buffer_start = pos;
            let was_playing = playing;

            for frame in out.chunks_exact_mut(out_ch) {
                let (l, r) = if playing {
                    let i = pos as usize;
                    let v = if step == 1.0 {
                        (left[i], right[i])
                    } else {
                        // Linear interpolation for rate conversion.
                        let f = (pos - i as f64) as f32;
                        let j = (i + 1).min(i2 - 1);
                        (left[i] + (left[j] - left[i]) * f, right[i] + (right[j] - right[i]) * f)
                    };
                    pos += step;
                    if pos >= i2 as f64 {
                        if looped {
                            pos = i1 as f64 + (pos - i2 as f64);
                            wrapped = true;
                        } else {
                            playing = false;
                            drain = latency + frames;
                        }
                    }
                    v
                } else {
                    (0.0, 0.0)
                };
                match frame {
                    [m] => *m = 0.5 * (l + r),
                    [a, b, rest @ ..] => {
                        *a = l;
                        *b = r;
                        rest.fill(0.0);
                    }
                    [] => {}
                }
            }

            // Publish what is being *heard* now: the buffer start minus the output latency.
            let audible = if was_playing {
                let mut h = buffer_start - latency as f64 * step;
                if h < i1 as f64 {
                    h = if looped && wrapped { h + (i2 - i1) as f64 } else { i1 as f64 };
                }
                Some(h)
            } else if drain > 0 {
                let h = i2 as f64 - drain.min(latency) as f64 * step;
                drain = drain.saturating_sub(frames);
                Some(h.max(i1 as f64))
            } else {
                None
            };
            if let Some(h) = audible {
                cb_shared.sample.store(h as u64, Ordering::Relaxed);
            }
            cb_shared.playing.store(playing || drain > 0, Ordering::Release);
        };

        let stream = device
            .build_output_stream::<f32, _, _>(
                config,
                data_cb,
                |e| tracing::error!(error = %e, "audio stream error"),
                None,
            )
            .map_err(|e| PlayerError::Cpal(e.to_string()))?;
        stream.play().map_err(|e| PlayerError::Cpal(e.to_string()))?;
        tracing::info!(rate = config.sample_rate, channels = config.channels, step, "audio output ready");
        Ok(Self { tx, shared, sample_rate: buffer.sample_rate, len: buffer.len(), _stream: stream })
    }

    /// Play `[t0, t1]` seconds once or on repeat. Replaces whatever is playing.
    pub fn play(&mut self, t0: f64, t1: f64, looped: bool) {
        let sr = self.sample_rate as f64;
        let i1 = ((t0 * sr).round().max(0.0) as usize).min(self.len);
        let i2 = ((t1 * sr).round().max(0.0) as usize).min(self.len);
        if i2 <= i1 {
            return;
        }
        // Mark as playing immediately so the UI starts animating this frame.
        self.shared.sample.store(i1 as u64, Ordering::Relaxed);
        self.shared.playing.store(true, Ordering::Release);
        self.send(Command::Play { i1, i2, looped });
        tracing::debug!(t0, t1, looped, i1, i2, "play");
    }

    pub fn stop(&mut self) {
        self.send(Command::Stop);
        self.shared.playing.store(false, Ordering::Release);
    }

    pub fn state(&self) -> PlayState {
        PlayState {
            playing: self.shared.playing.load(Ordering::Acquire),
            sample: self.shared.sample.load(Ordering::Relaxed),
        }
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    fn send(&mut self, cmd: Command) {
        if self.tx.push(cmd).is_err() {
            tracing::warn!("audio command queue full; dropping command");
        }
    }
}
