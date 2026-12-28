//! An equaliser: 1 to 8 filter bands in a row over 1 to 8 channels, with settings that glide.
//!
//! Each band is a [`Biquad`] design. A change of a band's
//! frequency, `Q` or gain takes 20 ms: the filter is designed again every 32
//! frames, and its coefficients move in a straight line in between. A straight
//! line between two stable second-order filters passes only stable ones.
//!
//! The curves are those of a browser's `BiquadFilterNode`; its shelves have a
//! fixed `Q` of 0.7071.

use crate::biquad::{Biquad, BiquadConfig, BiquadMode};
use core::fmt;

/// The most bands an [`Equalizer`] has.
pub const MAX_BANDS: usize = 8;
const MAX_CHANNELS: usize = 8;
const GLIDE_MS: u32 = 20;
/// Frames from one design to the next while a band moves.
const STEP: u32 = 32;
/// Frames handled per pass. This has no effect on the output.
const CHUNK: usize = 64;
/// A filter memory below this becomes 0, so it never becomes subnormal.
const TINY: f64 = 1e-24;

/// Why an [`Equalizer`] refused a call. Nothing changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum EqError {
    /// The sample rate is not 4,000 to 768,000 Hz.
    SampleRate,
    /// The channel count is not 1 to 8.
    ChannelCount,
    /// There are not 1 to [`MAX_BANDS`] bands, or no band has that number.
    Band,
    /// A playing band cannot become another kind of filter. Make a new
    /// [`Equalizer`] and fade from one to the other.
    Kind,
    /// The buffer has the wrong channel count or uneven lengths.
    BufferShape,
}

impl fmt::Display for EqError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::SampleRate => "sample rate must be 4000 to 768000 Hz",
            Self::ChannelCount => "channel count must be 1 to 8",
            Self::Band => "no such band, or not 1 to 8 bands",
            Self::Kind => "a band cannot change its kind of filter",
            Self::BufferShape => "buffer has the wrong channel count or uneven lengths",
        })
    }
}

impl core::error::Error for EqError {}

/// `b0 b1 b2 a1 a2`.
type Coefficients = [f64; 5];

/// The gain of a mode that has one.
fn gain_db(mode: &mut BiquadMode) -> Option<&mut f64> {
    match mode {
        BiquadMode::Peak { gain_db }
        | BiquadMode::LowShelf { gain_db }
        | BiquadMode::HighShelf { gain_db } => Some(gain_db),
        _ => None,
    }
}

/// Frames of a glide.
fn glide(sample_rate: u32) -> u32 {
    sample_rate * GLIDE_MS / 1000
}

fn design(sample_rate: u32, config: BiquadConfig) -> Coefficients {
    Biquad::new(f64::from(sample_rate), config).coefficients()
}

#[derive(Clone, Copy, Debug)]
struct Band {
    /// Where the glide began, and where it goes. In range, so that a glide has no dead part.
    from: BiquadConfig,
    to: BiquadConfig,
    /// Frames of the glide still to come.
    left: u32,
    now: Coefficients,
    /// The change of `now` per frame until the next design.
    slope: Coefficients,
    memory: [[f64; 2]; MAX_CHANNELS],
}

impl Band {
    /// The setting `left` frames before the end of the glide: pitch and `Q` move by ratio, gain in decibels.
    fn at(&self, left: u32, length: u32) -> BiquadConfig {
        let t = 1.0 - f64::from(left) / f64::from(length);
        // Slow at both ends.
        let t = t * t * (3.0 - 2.0 * t);
        let ratio = |a: f64, b: f64| a * libm::pow(b / a, t);
        let mut mode = self.to.mode;
        let mut old = self.from.mode;
        if let (Some(new), Some(old)) = (gain_db(&mut mode), gain_db(&mut old)) {
            *new = *old + (*new - *old) * t;
        }
        BiquadConfig {
            mode,
            freq_hz: ratio(self.from.freq_hz, self.to.freq_hz),
            q: ratio(self.from.q, self.to.q),
        }
    }

    /// Puts the band at a setting at once.
    fn jump(&mut self, rate: u32, config: BiquadConfig) {
        (self.from, self.to, self.left) = (config, config, 0);
        self.now = design(rate, config);
    }

    /// Frames to the next design.
    fn step(&self) -> u32 {
        (self.left - 1) % STEP + 1
    }

    /// Points a moving band's coefficients at the next design.
    fn aim(&mut self, rate: u32) {
        let step = self.step();
        let next = match self.left - step {
            0 => self.to,
            left => self.at(left, glide(rate)),
        };
        let next = design(rate, next);
        self.slope = core::array::from_fn(|i| (next[i] - self.now[i]) / f64::from(step));
    }

    /// The band over one pair of channels.
    fn run(&mut self, rate: u32, pair: usize, mut wide: &mut [[f64; 2]]) {
        if self.idle() {
            return;
        }
        while !wide.is_empty() {
            // Up to the next design, or to the end.
            let step = match self.left {
                0 => wide.len(),
                _ => wide.len().min(self.step() as usize),
            };
            let (part, rest) = wide.split_at_mut(step);
            wide = rest;
            let two = &mut self.memory[pair * 2..pair * 2 + 2];
            let mut z = [[two[0][0], two[1][0]], [two[0][1], two[1][1]]];
            let slope = (self.left > 0).then_some(self.slope);
            filter(&mut self.now, slope, &mut z, part);
            two[0] = [z[0][0], z[1][0]];
            two[1] = [z[0][1], z[1][1]];
            if self.left > 0 {
                self.left -= step as u32;
                if self.left == 0 {
                    // Exactly the setting asked for, with no rest of the sums.
                    self.jump(rate, self.to);
                } else if self.left.is_multiple_of(STEP) {
                    self.aim(rate);
                }
            }
        }
    }

    /// A band that changes nothing and has nothing left to ring.
    fn idle(&self) -> bool {
        self.left == 0
            && self.now[0] == 1.0
            && self.now[1..3] == self.now[3..]
            && self.memory.iter().flatten().all(|z| *z == 0.0)
    }
}

/// An equaliser for one signal of 1 to 8 channels.
///
/// ```
/// use cantrips::biquad::{BiquadConfig, BiquadMode};
/// use cantrips::eq::Equalizer;
///
/// let mut eq = Equalizer::new(48_000, 2, &[
///     BiquadConfig { mode: BiquadMode::LowShelf { gain_db: 3.0 }, freq_hz: 120.0, q: 0.7 },
///     BiquadConfig { mode: BiquadMode::Peak { gain_db: -2.0 }, freq_hz: 1_000.0, q: 1.0 },
/// ])?;
/// let (mut left, mut right) = ([0.1_f32; 256], [0.1_f32; 256]);
/// eq.process(&mut [&mut left, &mut right])?;
/// # Ok::<(), cantrips::eq::EqError>(())
/// ```
#[derive(Clone, Debug)]
pub struct Equalizer {
    sample_rate: u32,
    channels: usize,
    count: usize,
    bands: [Band; MAX_BANDS],
    started: bool,
}

impl Equalizer {
    /// An equaliser with one filter for each of `bands`, in that order.
    ///
    /// Frequencies are brought to 10 Hz up to 0.49 times the sample rate, `Q`
    /// to 0.1 up to 20, gains to -48 up to 48 dB. A number that is not finite
    /// becomes 1,000 Hz, a `Q` of 0.707, or 0 dB.
    ///
    /// # Errors
    ///
    /// [`EqError::SampleRate`], [`EqError::ChannelCount`] or [`EqError::Band`].
    pub fn new(sample_rate: u32, channels: usize, bands: &[BiquadConfig]) -> Result<Self, EqError> {
        if !(crate::MIN_RATE..=crate::MAX_RATE).contains(&sample_rate) {
            return Err(EqError::SampleRate);
        }
        if !(1..=MAX_CHANNELS).contains(&channels) {
            return Err(EqError::ChannelCount);
        }
        if !(1..=MAX_BANDS).contains(&bands.len()) {
            return Err(EqError::Band);
        }
        let mut eq = Self {
            sample_rate,
            channels,
            count: bands.len(),
            bands: [Band {
                from: bands[0],
                to: bands[0],
                left: 0,
                now: [0.0; 5],
                slope: [0.0; 5],
                memory: [[0.0; 2]; MAX_CHANNELS],
            }; MAX_BANDS],
            started: false,
        };
        for (i, config) in bands.iter().enumerate() {
            let config = eq.in_range(*config);
            eq.bands[i].jump(sample_rate, config);
        }
        Ok(eq)
    }

    fn in_range(&self, mut c: BiquadConfig) -> BiquadConfig {
        let or = |x: f64, d: f64| if x.is_finite() { x } else { d };
        c.freq_hz = or(c.freq_hz, 1000.0).clamp(10.0, f64::from(self.sample_rate) * 0.49);
        c.q = or(c.q, core::f64::consts::FRAC_1_SQRT_2).clamp(0.1, 20.0);
        if let Some(g) = gain_db(&mut c.mode) {
            *g = or(*g, 0.0).clamp(-48.0, 48.0);
        }
        c
    }

    /// Moves a band to a new frequency, `Q` and gain, in 20 ms. Before the
    /// first frame after `new` or [`reset`](Self::reset) it applies at once.
    /// Values are brought into range as in [`new`](Self::new).
    ///
    /// # Errors
    ///
    /// [`EqError::Band`] for a band that is not there, and [`EqError::Kind`]
    /// for another kind of filter.
    pub fn set_band(&mut self, band: usize, config: BiquadConfig) -> Result<(), EqError> {
        if band >= self.count {
            return Err(EqError::Band);
        }
        let config = self.in_range(config);
        let b = &mut self.bands[band];
        if core::mem::discriminant(&b.to.mode) != core::mem::discriminant(&config.mode) {
            return Err(EqError::Kind);
        }
        if !self.started {
            b.jump(self.sample_rate, config);
        } else if b.to != config {
            let length = glide(self.sample_rate);
            (b.from, b.to, b.left) = (b.at(b.left, length), config, length);
            b.aim(self.sample_rate);
        }
        Ok(())
    }

    /// Filters the channels in place. Zero frames is valid.
    ///
    /// NaN and infinite samples count as 0. A band at 0 dB that has finished
    /// moving and ringing leaves every finite sample bit for bit. The blocks'
    /// sizes make no difference to the sound.
    ///
    /// # Errors
    ///
    /// [`EqError::BufferShape`]. Audio and state are then unchanged.
    pub fn process(&mut self, channels: &mut [&mut [f32]]) -> Result<(), EqError> {
        let frames = channels.first().map_or(0, |c| c.len());
        if channels.len() != self.channels || channels.iter().any(|c| c.len() != frames) {
            return Err(EqError::BufferShape);
        }
        if frames == 0 {
            return Ok(());
        }
        self.started = true;
        let mut wide = [[0.0f64; 2]; CHUNK];
        for (pair, two) in channels.chunks_mut(2).enumerate() {
            // Two channels at a time, so that a compiler does them in one step.
            // Each pair replays the bands' movement from the same start.
            let mut bands = self.bands;
            let last = pair == (self.channels - 1) / 2;
            for at in (0..frames).step_by(CHUNK) {
                let n = CHUNK.min(frames - at);
                let wide = &mut wide[..n];
                for (c, samples) in two.iter().enumerate() {
                    for (w, s) in wide.iter_mut().zip(&samples[at..at + n]) {
                        w[c] = if s.is_finite() { f64::from(*s) } else { 0.0 };
                    }
                }
                if two.len() == 1 {
                    wide.iter_mut().for_each(|w| w[1] = 0.0);
                }
                for band in &mut bands[..self.count] {
                    band.run(self.sample_rate, pair, wide);
                }
                for (c, samples) in two.iter_mut().enumerate() {
                    for (w, s) in wide.iter().zip(&mut samples[at..at + n]) {
                        *s = w[c] as f32;
                    }
                }
            }
            for (kept, ran) in self.bands[..self.count].iter_mut().zip(bands) {
                let memory = kept.memory;
                if last {
                    *kept = ran;
                }
                kept.memory = memory;
                let these = pair * 2..pair * 2 + 2;
                kept.memory[these.clone()].copy_from_slice(&ran.memory[these]);
            }
        }
        Ok(())
    }

    /// Clears the sound still ringing and finishes every move. Settings stay.
    pub fn reset(&mut self) {
        for band in &mut self.bands[..self.count] {
            band.jump(self.sample_rate, band.to);
            band.memory = [[0.0; 2]; MAX_CHANNELS];
        }
        self.started = false;
    }

    /// The setting a band has or moves to, or `None` if there is no such band.
    #[must_use]
    pub fn band(&self, band: usize) -> Option<BiquadConfig> {
        self.bands[..self.count].get(band).map(|b| b.to)
    }
}

#[inline]
fn tidy(z: f64) -> f64 {
    if z.abs() < TINY { 0.0 } else { z }
}

/// The filter itself: direct form II transposed, two channels side by side.
#[inline]
fn filter(
    k: &mut Coefficients,
    slope: Option<Coefficients>,
    z: &mut [[f64; 2]; 2],
    wide: &mut [[f64; 2]],
) {
    let [mut z1, mut z2] = *z;
    for x in wide {
        if let Some(slope) = &slope {
            for (k, s) in k.iter_mut().zip(slope) {
                *k += s;
            }
        }
        let [b0, b1, b2, a1, a2] = *k;
        let mut y = [0.0; 2];
        for c in 0..2 {
            y[c] = b0 * x[c] + z1[c];
            z1[c] = tidy((b1 * x[c] + z2[c]) - a1 * y[c]);
            z2[c] = tidy(b2 * x[c] - a2 * y[c]);
        }
        *x = y;
    }
    *z = [z1, z2];
}
