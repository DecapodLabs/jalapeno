//! Additive sine synthesis, stateful raw-float block rendering, and bounded-memory PCM WAV export.
use std::{
    f64::consts::{PI, TAU},
    io::{self, Write},
};

const MIN_SAMPLE_RATE: u32 = 8000;
const MAX_SAMPLE_RATE: u32 = 192_000;
const MAX_HARMONICS: usize = 32;
const MAX_ENVELOPE_SECONDS: f64 = 60.;

/// Mono additive tone. Durations include a short raised-cosine fade at both ends.
#[derive(Clone, Debug)]
pub struct Tone {
    pub hz: f64,
    pub seconds: f64,
    pub sample_rate: u32,
    pub gain: f64,
    /// Signed amplitudes for the fundamental and successive integer harmonics.
    /// Absolute amplitudes are normalized so output cannot exceed `gain`.
    pub harmonics: Vec<f64>,
}
impl Default for Tone {
    fn default() -> Self {
        Self {
            hz: 440.,
            seconds: 0.25,
            sample_rate: 48000,
            gain: 0.6,
            harmonics: vec![1.],
        }
    }
}

/// Optional raised-cosine attack and release durations for a live [`ToneStream`].
///
/// The default [`Envelope::NONE`] applies no fade at all so blocks continue
/// seamlessly without implicit block-edge fades.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Envelope {
    pub attack_seconds: f64,
    pub release_seconds: f64,
}
impl Envelope {
    /// Zero attack and zero release: pure continuous synthesis with no fades.
    pub const NONE: Self = Self {
        attack_seconds: 0.,
        release_seconds: 0.,
    };

    /// Construct an envelope from attack and release durations in seconds.
    pub const fn new(attack_seconds: f64, release_seconds: f64) -> Self {
        Self {
            attack_seconds,
            release_seconds,
        }
    }

    /// Validate that attack and release durations are finite and within `0..=60` seconds.
    pub fn validate(&self) -> io::Result<()> {
        if !self.attack_seconds.is_finite()
            || !(0.0..=MAX_ENVELOPE_SECONDS).contains(&self.attack_seconds)
        {
            return Err(invalid("attack duration must be finite and 0..60 seconds"));
        }
        if !self.release_seconds.is_finite()
            || !(0.0..=MAX_ENVELOPE_SECONDS).contains(&self.release_seconds)
        {
            return Err(invalid("release duration must be finite and 0..60 seconds"));
        }
        Ok(())
    }
}

/// Configuration for preparing a stateful mono [`ToneStream`].
#[derive(Clone, Debug, PartialEq)]
pub struct StreamConfig {
    pub hz: f64,
    pub sample_rate: u32,
    pub gain: f64,
    /// Signed amplitudes for the fundamental and successive integer harmonics.
    /// Absolute amplitudes are normalized so output cannot exceed `gain`.
    pub harmonics: Vec<f64>,
    /// Explicit attack and release envelope. Defaults to [`Envelope::NONE`].
    pub envelope: Envelope,
}
impl Default for StreamConfig {
    fn default() -> Self {
        Self {
            hz: 440.,
            sample_rate: 48000,
            gain: 0.6,
            harmonics: vec![1.],
            envelope: Envelope::NONE,
        }
    }
}
impl From<&Tone> for StreamConfig {
    fn from(tone: &Tone) -> Self {
        Self {
            hz: tone.hz,
            sample_rate: tone.sample_rate,
            gain: tone.gain,
            harmonics: tone.harmonics.clone(),
            envelope: Envelope::NONE,
        }
    }
}
impl StreamConfig {
    /// Validate synthesis and envelope parameters before preparing a stream.
    pub fn validate(&self) -> io::Result<()> {
        validate_synthesis_params(self.sample_rate, self.hz, self.gain, &self.harmonics)?;
        self.envelope.validate()
    }

    /// Validate configuration and build a prepared, allocation-free [`ToneStream`].
    pub fn prepare(&self) -> io::Result<ToneStream> {
        ToneStream::new(self)
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Partial {
    amplitude: f64,
    phase_inc: f64,
    phase: f64,
}

#[derive(Clone, Copy, Debug)]
struct ReleaseState {
    elapsed: u64,
    start_level: f64,
}

/// Prepared, stateful mono `f32` additive-sine block renderer.
///
/// Retains phase and sample position across arbitrary block sizes with zero heap
/// allocations, file I/O, or blocking work in [`ToneStream::fill`]. Partials at
/// or above Nyquist are omitted at preparation time while retaining their
/// normalization weight so output remains bounded by `gain`.
#[derive(Clone, Debug)]
pub struct ToneStream {
    sample_rate: u32,
    hz: f64,
    gain: f64,
    normalization: f64,
    partials: [Partial; MAX_HARMONICS],
    active_partials: usize,
    frame: u64,
    attack_frames: u64,
    release_frames: u64,
    release: Option<ReleaseState>,
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

fn validate_synthesis_params(
    sample_rate: u32,
    hz: f64,
    gain: f64,
    harmonics: &[f64],
) -> io::Result<()> {
    if !(MIN_SAMPLE_RATE..=MAX_SAMPLE_RATE).contains(&sample_rate) {
        return Err(invalid("sample rate must be 8000..192000"));
    }
    if !hz.is_finite() || hz < 1. || hz >= sample_rate as f64 / 2. {
        return Err(invalid(
            "frequency must be finite, >= 1 Hz and below Nyquist",
        ));
    }
    if !gain.is_finite() || !(0.0..=1.).contains(&gain) {
        return Err(invalid("gain must be finite and 0..1"));
    }
    if harmonics.is_empty()
        || harmonics.len() > MAX_HARMONICS
        || harmonics.iter().any(|v| !v.is_finite() || v.abs() > 1.)
    {
        return Err(invalid("need 1..32 finite harmonic amplitudes in -1..1"));
    }
    Ok(())
}

fn envelope_frames(seconds: f64, sample_rate: u32) -> u64 {
    if seconds == 0. {
        0
    } else {
        (seconds * sample_rate as f64).ceil() as u64
    }
}

/// Compute `(frame * phase_inc) mod 1.0` without precision loss across large frame counts.
fn wrapped_cycles(mut frame: u64, phase_inc: f64) -> f64 {
    let mut acc = 0.;
    let mut term = phase_inc;
    while frame != 0 {
        if frame & 1 != 0 {
            acc += term;
            if acc >= 1. {
                acc -= 1.;
            }
        }
        term += term;
        if term >= 1. {
            term -= 1.;
        }
        frame >>= 1;
    }
    acc
}

impl ToneStream {
    /// Validate configuration and prepare a stateful mono block renderer.
    ///
    /// Invalid configurations return an `InvalidInput` error before any samples
    /// can be rendered.
    pub fn new(config: &StreamConfig) -> io::Result<Self> {
        config.validate()?;
        let nyquist = config.sample_rate as f64 / 2.;
        let normalization = config
            .harmonics
            .iter()
            .map(|v| v.abs())
            .sum::<f64>()
            .max(1.);
        let mut partials = [Partial::default(); MAX_HARMONICS];
        let mut active_partials = 0;
        for (i, &amplitude) in config.harmonics.iter().enumerate() {
            let partial_hz = config.hz * (i + 1) as f64;
            if partial_hz < nyquist && amplitude != 0. {
                partials[active_partials] = Partial {
                    amplitude,
                    phase_inc: partial_hz / config.sample_rate as f64,
                    phase: 0.,
                };
                active_partials += 1;
            }
        }
        Ok(Self {
            sample_rate: config.sample_rate,
            hz: config.hz,
            gain: config.gain,
            normalization,
            partials,
            active_partials,
            frame: 0,
            attack_frames: envelope_frames(config.envelope.attack_seconds, config.sample_rate),
            release_frames: envelope_frames(config.envelope.release_seconds, config.sample_rate),
            release: None,
        })
    }

    /// Configured sample rate in Hz.
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Configured fundamental frequency in Hz.
    pub fn hz(&self) -> f64 {
        self.hz
    }

    /// Configured output gain ceiling in `0.0..=1.0`.
    pub fn gain(&self) -> f64 {
        self.gain
    }

    /// Number of non-zero partials strictly below Nyquist.
    pub fn active_partial_count(&self) -> usize {
        self.active_partials
    }

    /// Current mono sample position (number of frames rendered since start or seek).
    pub fn frame(&self) -> u64 {
        self.frame
    }

    /// Whether [`ToneStream::release`] has been triggered.
    pub fn is_releasing(&self) -> bool {
        self.release.is_some()
    }

    /// Whether a triggered release has completed and subsequent samples are silent.
    pub fn is_finished(&self) -> bool {
        matches!(self.release, Some(rel) if rel.elapsed >= self.release_frames)
    }

    fn attack_level(&self) -> f64 {
        if self.attack_frames == 0 || self.frame >= self.attack_frames {
            1.
        } else {
            (1. - (PI * self.frame as f64 / self.attack_frames as f64).cos()) * 0.5
        }
    }

    fn current_envelope_level(&self) -> f64 {
        match self.release {
            None => self.attack_level(),
            Some(rel) => {
                if self.release_frames == 0 || rel.elapsed >= self.release_frames {
                    0.
                } else {
                    let progress = rel.elapsed as f64 / self.release_frames as f64;
                    rel.start_level * (1. + (PI * progress).cos()) * 0.5
                }
            }
        }
    }

    /// Reset phase and sample position to frame 0 and clear any release state.
    ///
    /// Subsequent [`ToneStream::fill`] calls reproduce the exact initial samples.
    pub fn reset(&mut self) {
        self.frame = 0;
        self.release = None;
        for partial in &mut self.partials[..self.active_partials] {
            partial.phase = 0.;
        }
    }

    /// Seek to an explicit mono sample position and clear any release state.
    ///
    /// Calling `seek(0)` is equivalent to [`ToneStream::reset`].
    pub fn seek(&mut self, frame: u64) {
        self.frame = frame;
        self.release = None;
        for partial in &mut self.partials[..self.active_partials] {
            partial.phase = wrapped_cycles(frame, partial.phase_inc);
        }
    }

    /// Begin the configured release ramp from the current envelope level.
    ///
    /// Calling `release()` again while already releasing is a no-op. If the
    /// configured release duration is zero, the stream finishes immediately.
    pub fn release(&mut self) {
        if self.release.is_none() {
            let start_level = self.attack_level();
            self.release = Some(ReleaseState {
                elapsed: 0,
                start_level,
            });
        }
    }

    /// Validate and update attack/release durations without resetting oscillator phase.
    pub fn set_envelope(&mut self, envelope: Envelope) -> io::Result<()> {
        envelope.validate()?;
        let new_attack = envelope_frames(envelope.attack_seconds, self.sample_rate);
        let new_release = envelope_frames(envelope.release_seconds, self.sample_rate);
        if let Some(rel) = self.release {
            if self.release_frames == 0 || rel.elapsed >= self.release_frames {
                self.release = Some(ReleaseState {
                    elapsed: new_release,
                    start_level: 0.,
                });
            } else {
                let level = self.current_envelope_level();
                self.release = Some(ReleaseState {
                    elapsed: 0,
                    start_level: level,
                });
            }
        }
        self.attack_frames = new_attack;
        self.release_frames = new_release;
        Ok(())
    }

    /// Fill a caller-provided mono buffer with raw `f32` samples in `[-gain, gain]`.
    ///
    /// Performs no heap allocation, file I/O, or blocking work. An empty slice
    /// leaves phase and sample position untouched. Consecutive calls continue
    /// phase seamlessly without inserting block-edge fades.
    pub fn fill(&mut self, output: &mut [f32]) {
        if output.is_empty() {
            return;
        }
        for slot in output.iter_mut() {
            let envelope = match &mut self.release {
                None => self.attack_level(),
                Some(rel) => {
                    if self.release_frames == 0 || rel.elapsed >= self.release_frames {
                        self.frame = self.frame.saturating_add(1);
                        *slot = 0.;
                        continue;
                    }
                    let progress = (rel.elapsed + 1) as f64 / self.release_frames as f64;
                    rel.elapsed += 1;
                    rel.start_level * (1. + (PI * progress).cos()) * 0.5
                }
            };
            let mut sum = 0.;
            for partial in &mut self.partials[..self.active_partials] {
                sum += partial.amplitude * (TAU * partial.phase).sin();
                partial.phase += partial.phase_inc;
                if partial.phase >= 1. {
                    partial.phase -= 1.;
                }
            }
            self.frame = self.frame.saturating_add(1);
            if self.gain == 0. || envelope == 0. || self.active_partials == 0 {
                *slot = 0.;
            } else {
                let scaled =
                    (sum / self.normalization * self.gain * envelope).clamp(-self.gain, self.gain);
                *slot = if scaled == 0. { 0. } else { scaled as f32 };
            }
        }
    }
}

impl Tone {
    /// Validate all parameters before writing anything. At most ten minutes,
    /// 32 harmonics and 192 kHz. Returns the output mono sample count.
    pub fn validate(&self) -> io::Result<u32> {
        validate_synthesis_params(self.sample_rate, self.hz, self.gain, &self.harmonics)?;
        if !self.seconds.is_finite() || !(0.01..=600.).contains(&self.seconds) {
            return Err(invalid("duration must be finite and 0.01..600 seconds"));
        }
        let frames = (self.seconds * self.sample_rate as f64).ceil() as u32;
        if frames as u64 * self.harmonics.len() as u64 > 200_000_000 {
            return Err(invalid(
                "tone workload exceeds 200 million sample-partial pairs",
            ));
        }
        Ok(frames)
    }

    /// Prepare a continuous stateful [`ToneStream`] from this tone's frequency,
    /// sample rate, gain, and harmonics with no implicit fades (`Envelope::NONE`).
    ///
    /// `self.seconds` is ignored because a live stream runs across arbitrary
    /// blocks until explicitly released.
    pub fn stream(&self) -> io::Result<ToneStream> {
        ToneStream::new(&StreamConfig::from(self))
    }

    /// Prepare a stateful [`ToneStream`] from this tone with an explicit
    /// attack/release [`Envelope`].
    pub fn stream_with_envelope(&self, envelope: Envelope) -> io::Result<ToneStream> {
        ToneStream::new(&StreamConfig {
            envelope,
            ..StreamConfig::from(self)
        })
    }

    /// Stream mono PCM16 RIFF/WAVE. Partials at or above Nyquist are omitted;
    /// omitted partials retain their normalization weight for stable headroom.
    /// Scratch storage is constant regardless of duration. I/O errors propagate.
    pub fn write_wav(&self, mut output: impl Write) -> io::Result<()> {
        let frames = self.validate()?;
        let bytes = frames * 2;
        output.write_all(b"RIFF")?;
        output.write_all(&(bytes + 36).to_le_bytes())?;
        output.write_all(b"WAVEfmt ")?;
        output.write_all(&16u32.to_le_bytes())?;
        output.write_all(&1u16.to_le_bytes())?;
        output.write_all(&1u16.to_le_bytes())?;
        output.write_all(&self.sample_rate.to_le_bytes())?;
        output.write_all(&(self.sample_rate * 2).to_le_bytes())?;
        output.write_all(&2u16.to_le_bytes())?;
        output.write_all(&16u16.to_le_bytes())?;
        output.write_all(b"data")?;
        output.write_all(&bytes.to_le_bytes())?;
        let normalization = self.harmonics.iter().map(|v| v.abs()).sum::<f64>().max(1.);
        let fade = (self.sample_rate as f64 * 0.005).min((frames - 1) as f64 / 2.);
        let mut block = [0u8; 2048];
        let mut used = 0;
        for frame in 0..frames {
            let t = frame as f64 / self.sample_rate as f64;
            let value = self
                .harmonics
                .iter()
                .enumerate()
                .filter_map(|(i, &amplitude)| {
                    let hz = self.hz * (i + 1) as f64;
                    (hz < self.sample_rate as f64 / 2.).then(|| amplitude * (TAU * hz * t).sin())
                })
                .sum::<f64>();
            let edge = frame.min(frames - 1 - frame) as f64;
            let envelope = if edge < fade {
                (1. - (PI * edge / fade).cos()) * 0.5
            } else {
                1.
            };
            let pcm =
                (value / normalization * self.gain * envelope * i16::MAX as f64).round() as i16;
            block[used..used + 2].copy_from_slice(&pcm.to_le_bytes());
            used += 2;
            if used == block.len() {
                output.write_all(&block)?;
                used = 0;
            }
        }
        output.write_all(&block[..used])
    }
}
