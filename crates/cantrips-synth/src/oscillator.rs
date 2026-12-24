//! An oscillator with the four classic shapes and clean high notes.
//!
//! # Why a plain saw sounds wrong on high notes
//!
//! A saw that is computed as `2.0 * phase - 1.0` jumps from 1 to -1 once per cycle. A jump holds every
//! frequency, also those above half the sample rate, and those cannot be stored in samples: they come back as
//! tones that do not belong to the note. On low notes they are faint. On high notes they are heard as a second,
//! wrong pitch that moves the other way when the note is bent.
//!
//! # What this oscillator does about it
//!
//! It computes the plain shape and then rounds each jump, and each corner of the triangle, over the two
//! samples before it and the two after it. The rounded jump is the jump smoothed by a cubic B-spline, and what
//! must be added to the plain shape is a small polynomial of the distance to the jump. This needs no table
//! and no memory except the phase.
//!
//! What it costs: the highest harmonics get softer. By calculation, from the B-spline's curve, that is 3.6 dB
//! at a quarter of the sample rate and 9.7 dB at 0.4 of it, and a test measures the saw's harmonics to be
//! within 0.25 dB of that curve. What it does not do: false tones that land near the top of the band are only
//! weakly lowered. The crate's README states the measured levels.
//!
//! All four shapes have their fundamental in the same phase, so a mix of two neighbours ([`set_blend`]) does
//! not cancel.
//!
//! # Where it comes from
//!
//! The polynomials in this file were worked out here by integrating the cubic B-spline once (for a jump) and
//! twice (for a corner). The method is from these papers:
//!
//! - V. Välimäki and A. Huovilainen, "Antialiasing Oscillators in Subtractive Synthesis", IEEE Signal
//!   Processing Magazine 24(2), pp. 116-125, 2007: rounding a jump with a polynomial.
//! - V. Välimäki, J. Pekonen and J. Nam, "Perceptually informed synthesis of bandlimited classical waveforms
//!   using integrated polynomial interpolation", Journal of the Acoustical Society of America 131(1),
//!   pp. 974-986, 2012: the four-sample version from the integrated B-spline, which that paper found the best
//!   of those it compares.
//! - F. Esqueda, V. Välimäki and S. Bilbao, "Rounding Corners with BLAMP", Proc. 19th Int. Conf. on Digital
//!   Audio Effects (DAFx-16), Brno, pp. 121-128, 2016: the same for a corner, with the B-spline integrated
//!   twice.
//!
//! [`set_blend`]: Oscillator::set_blend

use core::f32::consts::TAU;

use cantrips::math::sinf;

use crate::rate_in_range;

/// The shape of one cycle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    /// The fundamental alone.
    Sine,
    /// Odd harmonics that fall off quickly: soft and hollow.
    Triangle,
    /// Every harmonic: bright and full.
    Saw,
    /// High for a part of the cycle and low for the rest. At half and half it has the odd harmonics only.
    Pulse,
}

impl Shape {
    /// The four shapes in the order of [`Oscillator::set_blend`].
    pub const ALL: [Shape; 4] = [Shape::Sine, Shape::Triangle, Shape::Saw, Shape::Pulse];
}

/// An oscillator: a phase that runs from 0 to 1 once per cycle, and a shape read at that phase.
///
/// ```
/// use cantrips_synth::{Oscillator, Shape};
/// let mut osc = Oscillator::new(48_000, Shape::Saw);
/// let mut second = [0.0f32; 48_000];
/// osc.process(440.0, &mut second); // or, sample by sample: osc.tick(440.0)
/// assert!(second.iter().all(|x| x.abs() < 1.001));
/// ```
#[derive(Clone, Debug)]
pub struct Oscillator {
    /// Where in the cycle the next sample is, from 0 up to 1.
    phase: f32,
    /// One divided by the sample rate.
    per_hz: f32,
    /// 0 sine, 1 triangle, 2 saw, 3 pulse, and anything between.
    blend: f32,
    width: f32,
}

impl Oscillator {
    /// An oscillator at the start of its cycle. `rate` is the sample rate in Hz, brought into 8 000 to 192 000.
    #[must_use]
    pub fn new(rate: u32, shape: Shape) -> Self {
        let mut osc = Self {
            phase: 0.0,
            per_hz: 1.0 / rate_in_range(rate),
            blend: 0.0,
            width: 0.5,
        };
        osc.set_shape(shape);
        osc
    }

    /// Chooses one shape. The change is heard at once, as a step: for a change without one, move
    /// [`set_blend`](Self::set_blend) there gradually.
    pub fn set_shape(&mut self, shape: Shape) {
        self.blend = match shape {
            Shape::Sine => 0.0,
            Shape::Triangle => 1.0,
            Shape::Saw => 2.0,
            Shape::Pulse => 3.0,
        };
    }

    /// Chooses a shape by number: 0 sine, 1 triangle, 2 saw, 3 pulse. A number between two of them gives a mix of
    /// both, so a control that glides from one shape to another makes no step. At a whole number only that one
    /// shape is computed. A value that is not a number is ignored.
    pub fn set_blend(&mut self, position: f32) {
        if !position.is_nan() {
            self.blend = position.clamp(0.0, 3.0);
        }
    }

    /// Sets the part of the cycle for which a pulse is high, from 0.05 to 0.95. 0.5 is a square. A value that is
    /// not a number is ignored.
    pub fn set_width(&mut self, width: f32) {
        if !width.is_nan() {
            self.width = width.clamp(0.05, 0.95);
        }
    }

    /// Goes back to the start of the cycle. On a sounding oscillator this is a step.
    pub fn reset(&mut self) {
        self.phase = 0.0;
    }

    /// The next sample of a tone of `hz`, between -1 and 1. The frequency may change at every sample. Only a pulse
    /// that is not a square goes further, to at most 1.9 on its short side, because it is centred on 0.
    ///
    /// At 0 Hz the oscillator stands still. A frequency that is negative, not a number, or at or above half the
    /// sample rate gives silence.
    #[inline]
    pub fn tick(&mut self, hz: f32) -> f32 {
        match self.step(hz) {
            Some(step) => self.advance(step),
            None => 0.0,
        }
    }

    /// Fills `out` with the next samples of a tone of `hz`. The same samples as [`tick`](Self::tick) gives.
    pub fn process(&mut self, hz: f32, out: &mut [f32]) {
        match self.step(hz) {
            Some(step) => {
                for sample in out {
                    *sample = self.advance(step);
                }
            }
            None => out.fill(0.0),
        }
    }

    /// The part of a cycle that one sample covers, or `None` for a frequency that cannot be played.
    #[inline]
    fn step(&self, hz: f32) -> Option<f32> {
        let step = hz * self.per_hz;
        // A value that is not a number is in no range.
        (0.0..0.5).contains(&step).then_some(step)
    }

    #[inline]
    fn advance(&mut self, step: f32) -> f32 {
        let phase = self.phase;
        let lower = self.blend as usize; // 0 to 3
        let share = self.blend - lower as f32;
        let mut out = self.shape(lower, phase, step);
        if share > 0.0 {
            out += share * (self.shape(lower + 1, phase, step) - out);
        }
        let next = phase + step;
        self.phase = if next >= 1.0 { next - 1.0 } else { next };
        out
    }

    /// One shape at `phase`, for a tone that moves `step` cycles per sample.
    #[inline]
    fn shape(&self, number: usize, phase: f32, step: f32) -> f32 {
        match number {
            0 => sinf(TAU * phase),
            1 => {
                // A quarter of a cycle ahead, so that it rises through 0 where the sine does.
                let p = wrap(phase + 0.25);
                let plain = 1.0 - 4.0 * (p - 0.5).abs();
                // The slope turns by 8 per cycle at the valley (p = 0) and back at the peak (p = 0.5).
                plain + 8.0 * step * (round_corner(p, step) - round_corner(wrap(p + 0.5), step))
            }
            2 => {
                // Half a cycle ahead: the jump is in the middle, and the fundamental is in phase with the sine.
                let p = wrap(phase + 0.5);
                2.0 * p - 1.0 - 2.0 * round_jump(p, step)
            }
            _ => {
                // High for `width` of the cycle, centred on the sine's peak.
                let width = self.width;
                let p = wrap(phase + 0.5 * width - 0.25);
                let plain = if p < width { 1.0 } else { -1.0 };
                // Up by 2 at p = 0 and down by 2 at p = width. The last term removes the offset of a pulse that
                // is not a square, so the output is centred on 0 at every width.
                plain + 2.0 * (round_jump(p, step) - round_jump(wrap(p - width), step))
                    - (2.0 * width - 1.0)
            }
        }
    }
}

/// Brings a phase that is at most one cycle off back into 0 to 1. Rounding can make it exactly 1.
#[inline]
fn wrap(phase: f32) -> f32 {
    if phase >= 1.0 {
        phase - 1.0
    } else if phase < 0.0 {
        phase + 1.0
    } else {
        phase
    }
}

/// What must be added to round a jump of +1 that happens where the phase is 0, at `phase`, for a tone that moves
/// `step` cycles per sample: the rounding of the jump that was, and of the same jump of the next cycle.
#[inline]
fn round_jump(phase: f32, step: f32) -> f32 {
    let reach = 2.0 * step;
    let mut sum = 0.0;
    if phase < reach {
        sum -= half_jump(phase / step);
    }
    if phase > 1.0 - reach {
        sum += half_jump((1.0 - phase) / step);
    }
    sum
}

/// The same for a corner at phase 0 where the slope grows by 1 per sample.
#[inline]
fn round_corner(phase: f32, step: f32) -> f32 {
    let reach = 2.0 * step;
    let mut sum = 0.0;
    if phase < reach {
        sum += corner(phase / step);
    }
    if phase > 1.0 - reach {
        sum += corner((1.0 - phase) / step);
    }
    sum
}

/// The rounding of a jump of +1, `a` samples before it: what must be added there. After the jump it is the same
/// with the opposite sign. Zero from two samples away.
///
/// The rounded jump is the integral of the cubic B-spline, which rises from 0 to 1 over four samples and is at
/// one half at the jump itself.
#[inline]
fn half_jump(a: f32) -> f32 {
    if a < 1.0 {
        0.5 + a * (-2.0 / 3.0 + a * a * (1.0 / 3.0 - a / 8.0))
    } else {
        let b = (2.0 - a).max(0.0);
        b * b * b * b / 24.0
    }
}

/// The rounding of a corner where the slope grows by 1 per sample, `a` samples before or after it. Zero from
/// two samples away.
///
/// This is the integral of the rounding of a jump: the same on both sides of the corner.
#[inline]
fn corner(a: f32) -> f32 {
    if a < 1.0 {
        7.0 / 30.0 + a * (-0.5 + a * (1.0 / 3.0 + a * a * (-1.0 / 12.0 + a / 40.0)))
    } else {
        let b = (2.0 - a).max(0.0);
        b * b * b * b * b / 120.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_corrections_are_continuous_and_end_at_zero() {
        // Each polynomial meets its neighbour, and both end at 0.
        assert!((half_jump(1.0 - 1e-6) - half_jump(1.0 + 1e-6)).abs() < 1e-5);
        assert!((half_jump(1.0) - 1.0 / 24.0).abs() < 1e-6);
        assert!(half_jump(2.0) == 0.0 && half_jump(2.5) == 0.0 && half_jump(0.0) == 0.5);
        assert!((corner(1.0 - 1e-6) - corner(1.0 + 1e-6)).abs() < 1e-5);
        assert!((corner(1.0) - 1.0 / 120.0).abs() < 1e-6);
        assert!((corner(0.0) - 7.0 / 30.0).abs() < 1e-7);
        assert!(corner(2.0) == 0.0 && corner(2.5) == 0.0);
        // The corner's rounding is the integral of the jump's.
        let (mut sum, n) = (0.0f64, 200_000);
        for i in 0..n {
            let a = 2.0 * (i as f32 + 0.5) / n as f32;
            sum += f64::from(half_jump(a)) * 2.0 / f64::from(n);
        }
        assert!((sum - f64::from(corner(0.0))).abs() < 1e-5, "{sum}");
    }

    #[test]
    fn a_phase_at_the_very_end_of_the_cycle_is_before_the_jump() {
        // Rounding can bring a phase to exactly 1. That is the last moment before the jump, not the first after.
        assert_eq!(round_jump(1.0, 0.01), 0.5);
        assert_eq!(round_jump(0.0, 0.01), -0.5);
        assert_eq!(round_jump(0.5, 0.0), 0.0);
    }

    #[test]
    fn the_shapes_share_their_phase() {
        // A quarter of the way through the cycle every shape is at its positive side.
        for shape in Shape::ALL {
            let mut osc = Oscillator::new(48_000, shape);
            let mut out = [0.0f32; 480];
            osc.process(100.0, &mut out);
            assert!(out[120] > 0.45, "{shape:?} {}", out[120]);
            assert!(out[360] < -0.45, "{shape:?} {}", out[360]);
        }
    }
}
