//! A drive: the rounded clipping of a guitar pedal or a warm amplifier, over 1 to 8 channels.
//!
//! The sound is made louder, bent by `tanh`, filtered and brought to a level. The louder it goes in, the more overtones it
//! gets.
//!
//! **No harsh ringing.** Bending makes overtones above what the sample rate can hold, and they fold back as tones that do not
//! belong to the music. This drive does not bend each sample but takes the mean of the bent line between two samples, by the
//! antiderivative of `tanh` (Parker, Zavalishin and Le Bivic, "Reducing the aliasing of nonlinear waveshaping using
//! continuous-time convolution", DAFx 2016). That makes what folds back much quieter, with no oversampling. It delays the
//! sound by half a sample and softens the very top: at 48 kHz by 0.5 dB at 5 kHz and 2 dB at 10 kHz.

use crate::biquad::{BiquadConfig, BiquadMode};
use crate::eq::{EqError, Equalizer};
use crate::gain::{DEFAULT_GLIDE_MS, Glide, db_to_gain};
use crate::math::exp10;
use core::fmt;

const MAX_CHANNELS: usize = 8;
/// Frames handled per pass. This has no effect on the output.
const CHUNK: usize = 64;
/// Two samples nearer than this are bent by their middle: the difference of the antiderivative would be mostly rounding.
const NEAR: f64 = 1e-5;

/// The settings of a [`Drive`]. A number that is not finite takes the value of [`DriveConfig::DEFAULT`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DriveConfig {
    /// How much louder the sound goes into the bend, 0 to 60 dB. At 0 dB quiet sounds stay clean.
    pub drive_db: f32,
    /// The tone: above this frequency the bent sound gets darker, 200 to 20,000 Hz, by 12 dB an octave.
    pub tone_hz: f32,
    /// The level afterwards, -60 to 12 dB. At 0 dB the loudest sample is about 1.
    pub level_db: f32,
}

impl DriveConfig {
    /// 24 dB of drive, a tone of 5 kHz and a level of -12 dB.
    pub const DEFAULT: Self = Self {
        drive_db: 24.0,
        tone_hz: 5_000.0,
        level_db: -12.0,
    };

    fn in_range(self) -> Self {
        let or = |x: f32, d: f32, lo: f32, hi: f32| if x.is_finite() { x } else { d }.clamp(lo, hi);
        let d = Self::DEFAULT;
        Self {
            drive_db: or(self.drive_db, d.drive_db, 0.0, 60.0),
            tone_hz: or(self.tone_hz, d.tone_hz, 200.0, 20_000.0),
            level_db: or(self.level_db, d.level_db, -60.0, 12.0),
        }
    }

    fn tone(&self) -> BiquadConfig {
        BiquadConfig {
            mode: BiquadMode::LowPass,
            freq_hz: f64::from(self.tone_hz),
            q: core::f64::consts::FRAC_1_SQRT_2,
        }
    }
}

impl Default for DriveConfig {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// Why a [`Drive`] refused a call. Nothing changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum DriveError {
    /// The sample rate is not 4,000 to 768,000 Hz.
    SampleRate,
    /// The channel count is not 1 to 8.
    ChannelCount,
    /// The buffer has the wrong channel count or uneven lengths.
    BufferShape,
}

impl fmt::Display for DriveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::SampleRate => "sample rate must be 4000 to 768000 Hz",
            Self::ChannelCount => "channel count must be 1 to 8",
            Self::BufferShape => "buffer has the wrong channel count or uneven lengths",
        })
    }
}

impl core::error::Error for DriveError {}

/// A sample that went into the bend, and the antiderivative there.
#[derive(Clone, Copy, Debug, Default)]
struct Last {
    x: f64,
    area: f64,
}

/// A drive for one signal of 1 to 8 channels. Settings changed while it plays glide.
///
/// ```
/// use cantrips::drive::{Drive, DriveConfig};
///
/// let mut drive = Drive::new(48_000, 2, DriveConfig { drive_db: 30.0, ..DriveConfig::DEFAULT })?;
/// let (mut left, mut right) = ([0.1_f32; 256], [0.1_f32; 256]);
/// drive.process(&mut [&mut left, &mut right])?;
/// # Ok::<(), cantrips::drive::DriveError>(())
/// ```
#[derive(Clone, Debug)]
pub struct Drive {
    config: DriveConfig,
    sample_rate: u32,
    channels: usize,
    into: Glide,
    level: Glide,
    tone: Equalizer,
    last: [Last; MAX_CHANNELS],
}

impl Drive {
    /// A drive for a sample rate in Hz and a number of channels.
    ///
    /// # Errors
    ///
    /// [`DriveError::SampleRate`] or [`DriveError::ChannelCount`].
    pub fn new(sample_rate: u32, channels: usize, config: DriveConfig) -> Result<Self, DriveError> {
        let config = config.in_range();
        let tone =
            Equalizer::new(sample_rate, channels, &[config.tone()]).map_err(|e| match e {
                EqError::SampleRate => DriveError::SampleRate,
                _ => DriveError::ChannelCount,
            })?;
        let glide = |gain: f32| Glide::new(sample_rate, DEFAULT_GLIDE_MS, gain);
        Ok(Self {
            config,
            sample_rate,
            channels,
            into: glide(into(config.drive_db)),
            level: glide(db_to_gain(config.level_db)),
            tone,
            last: [Last::default(); MAX_CHANNELS],
        })
    }

    /// The settings it has or moves to.
    #[must_use]
    pub fn config(&self) -> DriveConfig {
        self.config
    }

    /// Changes the settings. While it plays, drive and level take 10 ms and the tone 20.
    pub fn set_config(&mut self, config: DriveConfig) {
        self.config = config.in_range();
        self.into.set(into(self.config.drive_db));
        self.level.set(db_to_gain(self.config.level_db));
        // The band is there and stays a low-pass, so it is never refused.
        let _ = self.tone.set_band(0, self.config.tone());
    }

    /// Bends the channels in place. Zero frames is valid.
    ///
    /// NaN and infinite samples count as 0. The blocks' sizes make no difference to the sound. Nothing is allocated.
    ///
    /// # Errors
    ///
    /// [`DriveError::BufferShape`]. Audio and state are then unchanged.
    pub fn process(&mut self, channels: &mut [&mut [f32]]) -> Result<(), DriveError> {
        let frames = channels.first().map_or(0, |c| c.len());
        if channels.len() != self.channels || channels.iter().any(|c| c.len() != frames) {
            return Err(DriveError::BufferShape);
        }
        let mut gains = [0.0_f32; CHUNK];
        for at in (0..frames).step_by(CHUNK) {
            let end = frames.min(at + CHUNK);
            let gains = &mut gains[..end - at];
            gains.fill_with(|| self.into.step());
            for (channel, last) in channels.iter_mut().zip(&mut self.last) {
                for (sample, gain) in channel[at..end].iter_mut().zip(&*gains) {
                    let x = if sample.is_finite() { *sample } else { 0.0 };
                    *sample = bend(last, f64::from(x) * f64::from(*gain)) as f32;
                }
            }
        }
        // The shape was checked above, and the tone has the same one.
        let _ = self.tone.process(channels);
        for at in (0..frames).step_by(CHUNK) {
            let end = frames.min(at + CHUNK);
            let gains = &mut gains[..end - at];
            gains.fill_with(|| self.level.step());
            for channel in channels.iter_mut() {
                for (sample, gain) in channel[at..end].iter_mut().zip(&*gains) {
                    *sample *= gain;
                }
            }
        }
        Ok(())
    }

    /// Clears the sound still ringing and finishes every move. Settings stay.
    pub fn reset(&mut self) {
        for glide in [&mut self.into, &mut self.level] {
            *glide = Glide::new(self.sample_rate, DEFAULT_GLIDE_MS, glide.wanted());
        }
        self.tone.reset();
        self.last = [Last::default(); MAX_CHANNELS];
    }
}

/// How many times louder the sound goes into the bend. `db_to_gain` stops at 24 dB, and the drive goes to 60.
fn into(drive_db: f32) -> f32 {
    exp10(f64::from(drive_db) / 20.0) as f32
}

/// The antiderivative of `tanh`, the logarithm of `cosh`, in a form that does not overflow.
///
/// It and [`bend`] take their functions from `libm` on every system, so the bend has the same bits everywhere.
#[inline]
fn area(x: f64) -> f64 {
    x.abs() + libm::log1p(libm::exp(-2.0 * x.abs())) - core::f64::consts::LN_2
}

/// The mean of `tanh` over the way from the last sample to this one.
#[inline]
fn bend(last: &mut Last, x: f64) -> f64 {
    let now = Last { x, area: area(x) };
    let was = core::mem::replace(last, now);
    let way = x - was.x;
    if way.abs() < NEAR {
        libm::tanh(0.5 * (x + was.x))
    } else {
        (now.area - was.area) / way
    }
}
