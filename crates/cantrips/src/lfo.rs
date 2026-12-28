//! A low frequency oscillator: a wave too slow to be heard as a tone, used to move something else.
//!
//! Added to a pitch it is vibrato, to a cutoff it is a wah, to a pulse width it is the slow shimmer of a
//! string machine, to a level it is tremolo. It is not band-limited as an oscillator for tones has to be: at a
//! few Hz there is nothing to limit, and the plain shapes are cheaper.

use core::f32::consts::TAU;

use crate::math::{floorf, sinf};

use crate::rate_in_range;

/// The shape of an LFO's cycle. Each starts at 0 on its way up, except the square, which starts high.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LfoShape {
    /// The smoothest movement.
    Sine,
    /// Up and down in straight lines.
    Triangle,
    /// High for half the cycle, low for the other half: a trill.
    Square,
}

impl LfoShape {
    /// The wave at one place of its cycle, from -1 to 1. `phase` counts in cycles: 0 is the start, 0.5 the
    /// middle, and 1 is the start again, as is every whole number. A place that is not a number counts as the
    /// start.
    ///
    /// With it two things move alike, one ahead of the other. The right side a quarter of a cycle ahead of the
    /// left:
    ///
    /// ```
    /// use cantrips::lfo::{Lfo, LfoShape};
    /// let shape = LfoShape::Triangle;
    /// let mut lfo = Lfo::new(48_000, shape);
    /// let right = shape.at(lfo.phase() + 0.25);
    /// let left = lfo.tick(2.0);
    /// assert_eq!((left, right), (0.0, 1.0));
    /// ```
    #[inline]
    #[must_use]
    pub fn at(self, phase: f32) -> f32 {
        // The place within one cycle. From 0 up to 1 this changes no bit.
        let phase = if phase.is_finite() {
            phase - floorf(phase)
        } else {
            0.0
        };
        match self {
            Self::Sine => sinf(TAU * phase),
            Self::Triangle => {
                if phase < 0.25 {
                    4.0 * phase
                } else if phase < 0.75 {
                    2.0 - 4.0 * phase
                } else {
                    4.0 * phase - 4.0
                }
            }
            Self::Square => {
                if phase < 0.5 {
                    1.0
                } else {
                    -1.0
                }
            }
        }
    }
}

/// A slow wave between -1 and 1.
///
/// ```
/// use cantrips::lfo::{Lfo, LfoShape};
/// let mut lfo = Lfo::new(48_000, LfoShape::Sine);
/// // Tremolo: five times a second, between full level and half of it.
/// let sample = 0.8 * (0.75 + 0.25 * lfo.tick(5.0));
/// # assert!((0.4..=0.8).contains(&sample));
/// ```
#[derive(Clone, Debug)]
pub struct Lfo {
    phase: f64,
    per_hz: f64,
    shape: LfoShape,
}

impl Lfo {
    /// An LFO at the start of its cycle. `rate` is the sample rate in Hz.
    ///
    /// It cannot fail. A rate that is not within 4 000 to 768 000 is brought into that range, and the speed is
    /// then not the one asked for: check the rate where it comes in, as every effect and the synth kit's
    /// instrument do.
    #[must_use]
    pub fn new(rate: u32, shape: LfoShape) -> Self {
        Self {
            phase: 0.0,
            per_hz: 1.0 / f64::from(rate_in_range(rate)),
            shape,
        }
    }

    /// Chooses the shape. The change is at once.
    pub fn set_shape(&mut self, shape: LfoShape) {
        self.shape = shape;
    }

    /// Goes back to the start of the cycle, so that every note can begin its movement the same way.
    pub fn reset(&mut self) {
        self.phase = 0.0;
    }

    /// Where in its cycle the next sample is, from 0 up to 1. [`LfoShape::at`] says what the wave is at another
    /// place.
    #[inline]
    #[must_use]
    pub fn phase(&self) -> f32 {
        (self.phase as f32).min(1.0 - f32::EPSILON)
    }

    /// The next sample of a wave of `hz`, from -1 to 1. The speed may change at every sample. A speed that is
    /// negative or not a number counts as 0, and a speed above half the sample rate as half the sample rate.
    #[inline]
    pub fn tick(&mut self, hz: f32) -> f32 {
        let phase = self.phase();
        let step = if hz > 0.0 {
            (f64::from(hz) * self.per_hz).min(0.5)
        } else {
            0.0
        };
        let next = self.phase + step;
        self.phase = if next >= 1.0 { next - 1.0 } else { next };
        self.shape.at(phase)
    }

    /// Fills `out` with the next samples of a wave of `hz`. The same samples as [`tick`](Self::tick) gives.
    pub fn process(&mut self, hz: f32, out: &mut [f32]) {
        for sample in out {
            *sample = self.tick(hz);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHAPES: [LfoShape; 3] = [LfoShape::Sine, LfoShape::Triangle, LfoShape::Square];

    #[test]
    fn the_wave_at_the_lfos_own_place_is_its_next_sample() {
        for shape in SHAPES {
            let mut lfo = Lfo::new(48_000, shape);
            for n in 0..60_000 {
                let hz = [3.7, 0.05, 911.0, 20.0][n / 15_000];
                let place = lfo.phase();
                assert!((0.0..1.0).contains(&place));
                let there = shape.at(place);
                assert_eq!(there.to_bits(), lfo.tick(hz).to_bits(), "{shape:?} at {n}");
            }
        }
    }

    #[test]
    fn each_shape_is_where_it_should_be_in_its_cycle() {
        let quarters = |shape: LfoShape| [0.0, 0.25, 0.5, 0.75].map(|place| shape.at(place));
        assert_eq!(quarters(LfoShape::Triangle), [0.0, 1.0, 0.0, -1.0]);
        assert_eq!(quarters(LfoShape::Square), [1.0, 1.0, -1.0, -1.0]);
        for (is, wanted) in quarters(LfoShape::Sine).iter().zip([0.0, 1.0, 0.0, -1.0]) {
            assert!((is - wanted).abs() < 1e-6, "{is} for {wanted}");
        }
        // A quarter of a cycle ahead of the start, each shape is at its top.
        for shape in SHAPES {
            assert!(shape.at(0.25) > 0.999_99, "{shape:?}");
        }
    }

    #[test]
    fn every_whole_number_of_cycles_away_is_the_same_place() {
        for shape in SHAPES {
            for step in 0..400 {
                // Places an f32 holds exactly, also with a few cycles added.
                let place = step as f32 / 512.0;
                let here = shape.at(place);
                assert!((-1.0..=1.0).contains(&here));
                for cycles in [1.0f32, -1.0, 2.0, -7.0, 64.0] {
                    let there = shape.at(place + cycles);
                    assert_eq!(
                        there.to_bits(),
                        here.to_bits(),
                        "{shape:?} {place} {cycles}"
                    );
                }
            }
            // Just before the start is the end of the cycle before, not a place outside it.
            let before = shape.at(-1e-9);
            assert!(
                (before - shape.at(0.999_999_9)).abs() < 1e-5,
                "{shape:?}: {before}"
            );
        }
    }

    #[test]
    fn a_place_that_is_no_number_is_the_start() {
        for shape in SHAPES {
            for place in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
                assert_eq!(shape.at(place).to_bits(), shape.at(0.0).to_bits());
            }
            for place in [
                1e30f32,
                -1e30,
                f32::MAX,
                f32::MIN_POSITIVE,
                -f32::MIN_POSITIVE,
            ] {
                assert!(
                    (-1.0..=1.0).contains(&shape.at(place)),
                    "{shape:?} at {place}"
                );
            }
        }
    }

    #[test]
    fn slow_lfos_advance_smoothly_past_half_cycle_at_high_sample_rates() {
        for rate in [192_000u32, 384_000, 768_000] {
            for hz in [0.005f32, 0.01] {
                let mut lfo = Lfo::new(rate, LfoShape::Triangle);
                // Advance 60 % of a full cycle — well past `phase = 0.25` and `phase = 0.5` where `f32`
                // phase accumulators previously stalled (`step < 0.5 * ULP`).
                let total_frames = (0.60 * f64::from(rate) / f64::from(hz)).round() as u64;
                let check_every = u64::from(rate); // once per second of audio
                let mut prev_phase = -1.0f32;
                for frame in 0..total_frames {
                    if frame % check_every == 0 {
                        let p = lfo.phase();
                        assert!((0.0..1.0).contains(&p), "{rate} Hz, {hz} Hz: {p}");
                        assert!(
                            p > prev_phase,
                            "stalled at {rate} Hz, {hz} Hz, frame {frame}: {p} <= {prev_phase}"
                        );
                        prev_phase = p;
                    }
                    let _ = lfo.tick(hz);
                }
                let final_phase = lfo.phase();
                assert!(
                    (final_phase - 0.60).abs() < 1e-4,
                    "{rate} Hz, {hz} Hz: ended at {final_phase}, expected ~0.60"
                );
            }
        }
    }
}
