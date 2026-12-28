//! A state variable filter: low, band and high pass from one small circuit, 12 dB per octave.
//!
//! # How it works
//!
//! The analogue circuit is two integrators in a loop:
//!
//! ```text
//! high = input - band / resonance - low
//! band = the integral of high
//! low  = the integral of band
//! ```
//!
//! Here each integrator is the trapezoidal one, `out = g * in + state`, with `g = tan(pi * cutoff / rate)`.
//! `high` needs `band` and `low` of the same sample, which need `high`. Putting the two integrators into the
//! first line and solving it for `high` gives the one division of [`Filter::tick`]; nothing is delayed by a
//! sample to get round it. That is why the cutoff may be moved at every sample, and why the curve is the
//! analogue one with only the frequency axis bent, so that the cutoff is exact and half the sample rate takes
//! the place of infinity.
//!
//! The band output is as loud at the cutoff as the low and the high output are there: `resonance` times the
//! input.
//!
//! # Where it comes from
//!
//! - V. Zavalishin, "The Art of VA Filter Design", Native Instruments, first released 2012 (revision 2.1.2,
//!   2020): trapezoidal integration, the feedback loop without a delay, and the state variable filter built
//!   with both.
//! - A. Simper, "Solving the continuous SVF equations using trapezoidal integration and equivalent currents",
//!   Cytomic, 2013: the same filter reached from the circuit.
//! - A. Wishnick, "Time-Varying Filters for Musical Applications", Proc. 17th Int. Conf. on Digital Audio
//!   Effects (DAFx-14), Erlangen, 2014: a proof that this filter stays stable while its cutoff and resonance
//!   change, as long as both stay above 0 and bounded.
//!
//! The few lines of [`Filter::tick`] were written here from the three equations above.

use core::f32::consts::PI;

use crate::math::{cosf, sinf, sqrtf};

use crate::rate_in_range;

/// Which of the three outputs is heard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilterMode {
    /// Passes what is below the cutoff: the classic synth filter.
    Low,
    /// Passes what is near the cutoff.
    Band,
    /// Passes what is above the cutoff.
    High,
}

/// The lowest cutoff in Hz.
const LOWEST_HZ: f32 = 10.0;
/// The highest cutoff as a part of the sample rate.
const HIGHEST: f32 = 0.49;
/// The range of the resonance.
const RESONANCE: (f32, f32) = (0.1, 20.0);
/// When the two states together are smaller than this, both become 0, so that a tail ends and no very small
/// numbers slow the maths down.
const TINY: f32 = 1e-20;

/// A filter with cutoff and resonance.
///
/// ```
/// use cantrips::filter::Filter;
/// let mut filter = Filter::new(48_000);
/// filter.set(800.0, 4.0);
/// let sample = filter.tick(0.5);
/// # assert!(sample.is_finite());
/// assert!((filter.response(800.0) - 4.0).abs() < 1e-3); // at the cutoff, the resonance is the gain
/// ```
#[derive(Clone, Debug)]
pub struct Filter {
    rate: f32,
    cutoff: f32,
    resonance: f32,
    /// tan(pi * cutoff / rate): how far an integrator moves per sample.
    g: f32,
    /// 1 / resonance: how strongly the band output damps the loop.
    damping: f32,
    /// 1 / (1 + g * (g + damping)): the division, done once per setting.
    solve: f32,
    /// What the two integrators hold.
    band_state: f32,
    low_state: f32,
    /// How much of low, band and high is heard.
    mix: [f32; 3],
}

impl Filter {
    /// A low pass at 1 000 Hz without a resonance peak. `rate` is the sample rate in Hz.
    ///
    /// It cannot fail. A rate that is not within 4 000 to 768 000 is brought into that range, and the cutoff is
    /// then not where it was set: check the rate where it comes in, as every effect and the synth kit's
    /// instrument do.
    #[must_use]
    pub fn new(rate: u32) -> Self {
        let mut filter = Self {
            rate: rate_in_range(rate),
            cutoff: 0.0,
            resonance: 0.0,
            g: 0.0,
            damping: 0.0,
            solve: 0.0,
            band_state: 0.0,
            low_state: 0.0,
            mix: [1.0, 0.0, 0.0],
        };
        filter.set(1_000.0, core::f32::consts::FRAC_1_SQRT_2);
        filter
    }

    /// Sets the cutoff in Hz and the resonance.
    ///
    /// - `cutoff_hz` is brought into 10 Hz to 0.49 of the sample rate.
    /// - `resonance` is the gain at the cutoff, as `Q` in [`biquad`](crate::biquad): 0.707 is flat, 10 is a peak of
    ///   20 dB. It is brought into 0.1 to 20.
    /// - A value that is not a number keeps the present one.
    ///
    /// Call it as often as you like, also at every sample: with the same two values as last time it only
    /// compares them. A new cutoff costs one sine and one cosine.
    #[inline]
    pub fn set(&mut self, cutoff_hz: f32, resonance: f32) {
        if cutoff_hz == self.cutoff && resonance == self.resonance {
            return;
        }
        if !cutoff_hz.is_nan() && cutoff_hz != self.cutoff {
            self.cutoff = cutoff_hz;
            self.g = bend(cutoff_hz.clamp(LOWEST_HZ, HIGHEST * self.rate) / self.rate);
        }
        if !resonance.is_nan() && resonance != self.resonance {
            self.resonance = resonance;
            self.damping = 1.0 / resonance.clamp(RESONANCE.0, RESONANCE.1);
        }
        self.solve = 1.0 / (1.0 + self.g * (self.g + self.damping));
    }

    /// Chooses one of the three outputs. The change is heard at once, as a step: for a change without one, move
    /// [`set_blend`](Self::set_blend) there gradually.
    pub fn set_mode(&mut self, mode: FilterMode) {
        self.mix = match mode {
            FilterMode::Low => [1.0, 0.0, 0.0],
            FilterMode::Band => [0.0, 1.0, 0.0],
            FilterMode::High => [0.0, 0.0, 1.0],
        };
    }

    /// Chooses the output by number: 0 low, 1 band, 2 high. A number between two of them gives a mix of both, so
    /// a control that glides from one kind to another makes no step. A value that is not a number is ignored.
    pub fn set_blend(&mut self, position: f32) {
        if !position.is_nan() {
            let x = position.clamp(0.0, 2.0);
            self.mix = [
                (1.0 - x).max(0.0),
                1.0 - (x - 1.0).abs(),
                (x - 1.0).max(0.0),
            ];
        }
    }

    /// Forgets the sound that is still in the filter. The settings stay.
    pub fn reset(&mut self) {
        self.band_state = 0.0;
        self.low_state = 0.0;
    }

    /// Filters one sample. An input that is not a number counts as silence.
    #[inline]
    pub fn tick(&mut self, input: f32) -> f32 {
        let input = if input.is_finite() { input } else { 0.0 };
        let (g, band_state, low_state) = (self.g, self.band_state, self.low_state);
        // The three lines of the circuit, with the first one solved for `high`.
        let high = (input - (self.damping + g) * band_state - low_state) * self.solve;
        let band = g * high + band_state;
        let low = g * band + low_state;
        // What a trapezoidal integrator holds for the next sample: its output plus its last step.
        let (band_state, low_state) = (g * high + band, g * band + low);
        // Both at once, and only when both are too small to matter. One state alone passes zero twice in every
        // cycle of a ringing filter and must be left alone there.
        let ended = band_state.abs() + low_state.abs() < TINY;
        self.band_state = if ended { 0.0 } else { band_state };
        self.low_state = if ended { 0.0 } else { low_state };
        let out = self.mix[0] * low + self.mix[1] * band + self.mix[2] * high;
        if out.is_finite() {
            out
        } else {
            // Only an input near the largest number there is can get here. Start again from silence.
            self.reset();
            0.0
        }
    }

    /// Filters a block in place. The same samples as [`tick`](Self::tick) gives.
    pub fn process(&mut self, samples: &mut [f32]) {
        for sample in samples {
            *sample = self.tick(*sample);
        }
    }

    /// The gain at `hz` with the present settings: 1.0 leaves a tone of that frequency as loud as it was. Draw
    /// the filter's curve with it. `hz` is brought into 0 to just under half the sample rate.
    ///
    /// This is the curve of the analogue circuit with the frequency axis bent as the module text says, which is
    /// what [`tick`](Self::tick) does to a steady tone.
    #[must_use]
    pub fn response(&self, hz: f32) -> f32 {
        if hz.is_nan() {
            return 0.0;
        }
        // The frequency as a multiple of the cutoff, on the bent axis.
        let w = bend(hz.clamp(0.0, 0.4999 * self.rate) / self.rate) / self.g;
        let [low, band, high] = self.mix;
        // low = 1 / d, band = jw / d, high = -w^2 / d, with d = 1 - w^2 + jw * damping.
        let length = |re: f32, im: f32| sqrtf(re * re + im * im);
        length(low - high * w * w, band * w) / length(1.0 - w * w, self.damping * w)
    }
}

/// tan(pi * x) for x from 0 up to 0.5: where a frequency, as a part of the sample rate, lies on the bent axis.
#[inline]
fn bend(x: f32) -> f32 {
    sinf(PI * x) / cosf(PI * x)
}
