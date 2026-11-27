use std::path::Path;
use std::sync::Arc;

#[derive(Debug, thiserror::Error)]
pub enum AudioError {
    #[error("cannot read WAV {path}: {source}")]
    Wav { path: String, source: hound::Error },
    #[error("WAV file has no channels")]
    NoChannels,
}

/// Whole sound decoded once into memory, one `f32` slice per channel in `[-1, 1]`.
///
/// Slices are `Arc`-shared with the audio thread, so playback never copies or seeks.
#[derive(Debug, Clone)]
pub struct AudioBuffer {
    pub sample_rate: u32,
    pub channels: Vec<Arc<[f32]>>,
}

impl AudioBuffer {
    pub fn load(path: impl AsRef<Path>) -> Result<Self, AudioError> {
        let path = path.as_ref();
        let err = |source| AudioError::Wav { path: path.display().to_string(), source };
        let mut reader = hound::WavReader::open(path).map_err(err)?;
        let spec = reader.spec();
        let n_ch = spec.channels as usize;
        if n_ch == 0 {
            return Err(AudioError::NoChannels);
        }
        let frames = reader.duration() as usize;
        let mut chans: Vec<Vec<f32>> = (0..n_ch).map(|_| Vec::with_capacity(frames)).collect();

        match spec.sample_format {
            hound::SampleFormat::Float => {
                for (k, s) in reader.samples::<f32>().enumerate() {
                    chans[k % n_ch].push(s.map_err(err)?);
                }
            }
            hound::SampleFormat::Int => {
                let scale = 1.0 / (1u64 << (spec.bits_per_sample - 1)) as f32;
                if spec.bits_per_sample <= 16 {
                    for (k, s) in reader.samples::<i16>().enumerate() {
                        chans[k % n_ch].push(s.map_err(err)? as f32 * scale);
                    }
                } else {
                    for (k, s) in reader.samples::<i32>().enumerate() {
                        chans[k % n_ch].push(s.map_err(err)? as f32 * scale);
                    }
                }
            }
        }
        let buf = Self { sample_rate: spec.sample_rate, channels: chans.into_iter().map(Arc::from).collect() };
        tracing::info!(
            path = %path.display(),
            sample_rate = buf.sample_rate,
            channels = buf.channels.len(),
            seconds = buf.duration(),
            "audio loaded"
        );
        Ok(buf)
    }

    pub fn from_mono(sample_rate: u32, samples: Vec<f32>) -> Self {
        Self { sample_rate, channels: vec![Arc::from(samples)] }
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.channels[0].len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    #[inline]
    pub fn duration(&self) -> f64 {
        self.len() as f64 / self.sample_rate as f64
    }

    /// Time → fractional sample position.
    #[inline]
    pub fn sample_pos(&self, t: f64) -> f64 {
        t * self.sample_rate as f64
    }

    /// Sample index range `[i1, i2)` covering `[t0, t1]`, clamped to the buffer.
    pub fn sample_range(&self, t0: f64, t1: f64) -> (usize, usize) {
        let n = self.len();
        let i1 = (self.sample_pos(t0).round().max(0.0) as usize).min(n);
        let i2 = (self.sample_pos(t1).round().max(0.0) as usize).min(n);
        (i1, i2.max(i1))
    }

    /// Value of the nearest sample of channel `ch` at time `t`.
    pub fn value_at(&self, ch: usize, t: f64) -> Option<f32> {
        let i = self.sample_pos(t).round();
        (i >= 0.0).then(|| self.channels[ch].get(i as usize).copied()).flatten()
    }
}
