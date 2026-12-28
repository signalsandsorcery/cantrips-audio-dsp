//! What the drums share: how they read a control, and their noise.

use cantrips::math::sqrtf;

use crate::{Filter, Noise, Param, rate_in_range};

/// How long a drum takes to come up after it is struck, in seconds: short enough to be a hit, and long enough that
/// a hit over a drum that still rings makes no step.
pub(crate) const RISE: f32 = 0.001;

/// The largest sample of every drum at its defaults and full velocity, give or take what the module of each one
/// says: half of full level, 6 dB under it. Three of them at once still fit under 0 dB most of the time.
pub(crate) const PEAK: f32 = 0.5;

/// The value of control `n`, brought into the range of its row. If it is missing or not a number, the row's
/// default.
#[inline]
pub(crate) fn control(table: &[Param], controls: &[f32], n: usize) -> f32 {
    table[n].in_range(controls.get(n).copied().unwrap_or(f32::NAN))
}

/// Where the sound of a noisy drum ends, in Hz.
const TOP_HZ: f32 = 16_000.0;
/// The lowest sample rate at which [`TOP_HZ`] lies below half the sample rate.
pub(crate) const FULL_RATE_HZ: f32 = 2.0 * TOP_HZ;

/// Noise for a drum, with the same power in each hertz at every sample rate.
///
/// White noise has its power spread evenly up to half the sample rate. At 96 000 Hz half of it lies above what
/// anybody hears, so the part that is heard would be 3 dB lower than at 48 000 Hz. So the noise is made louder
/// by the square root of the rate, and the drum sends it through [`top`], which takes away most of what lies
/// above the hearing.
#[derive(Clone, Debug)]
pub(crate) struct Hiss {
    noise: Noise,
    gain: f32,
}

impl Hiss {
    pub(crate) fn new(rate: u32, seed: usize) -> Self {
        let r = rate_in_range(rate);
        Self {
            noise: Noise::new(seed as u32),
            gain: sqrtf(r.max(FULL_RATE_HZ) / 48_000.0),
        }
    }

    #[inline]
    pub(crate) fn tick(&mut self) -> f32 {
        self.noise.tick() * self.gain
    }

    pub(crate) fn reseed(&mut self, seed: u32) {
        self.noise.reseed(seed);
    }
}

/// A low pass at 16 kHz (or 0.45 of the sample rate below 32 kHz): the last part of a noisy drum. With it the
/// drum is as loud at every sample rate from 44 100 Hz up, and its largest sample is about as large, while rates
/// below 32 kHz stay safely under half the sample rate.
pub(crate) fn top(rate: u32) -> Filter {
    let r = rate_in_range(rate);
    let cutoff = if r < FULL_RATE_HZ { 0.45 * r } else { TOP_HZ };
    let mut top = Filter::new(rate);
    top.set(cutoff, core::f32::consts::FRAC_1_SQRT_2);
    top
}
