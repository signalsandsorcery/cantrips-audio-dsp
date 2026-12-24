//! A low frequency oscillator: a wave too slow to be heard as a tone, used to move something else.
//!
//! Added to a pitch it is vibrato, to a cutoff it is a wah, to a pulse width it is the slow shimmer of a
//! string machine. It is not band-limited as [`Oscillator`](crate::Oscillator) is: at a few Hz there is
//! nothing to limit, and the plain shapes are cheaper.

use core::f32::consts::TAU;

use cantrips::math::sinf;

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

/// A slow wave between -1 and 1.
///
/// ```
/// use cantrips_synth::{Lfo, LfoShape, Oscillator, Shape, ratio};
/// let mut lfo = Lfo::new(48_000, LfoShape::Sine);
/// let mut osc = Oscillator::new(48_000, Shape::Saw);
/// // Vibrato: five times a second, a quarter tone up and down.
/// let sample = osc.tick(440.0 * ratio(0.5 * lfo.tick(5.0)));
/// # assert!(sample.is_finite());
/// ```
#[derive(Clone, Debug)]
pub struct Lfo {
    phase: f32,
    per_hz: f32,
    shape: LfoShape,
}

impl Lfo {
    /// An LFO at the start of its cycle. `rate` is the sample rate in Hz, brought into 8 000 to 192 000.
    #[must_use]
    pub fn new(rate: u32, shape: LfoShape) -> Self {
        Self {
            phase: 0.0,
            per_hz: 1.0 / rate_in_range(rate),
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

    /// The next sample of a wave of `hz`, from -1 to 1. The speed may change at every sample. A speed that is
    /// negative or not a number counts as 0, and a speed above half the sample rate as half the sample rate.
    #[inline]
    pub fn tick(&mut self, hz: f32) -> f32 {
        let step = if hz > 0.0 {
            (hz * self.per_hz).min(0.5)
        } else {
            0.0
        };
        let phase = self.phase;
        let next = phase + step;
        self.phase = if next >= 1.0 { next - 1.0 } else { next };
        match self.shape {
            LfoShape::Sine => sinf(TAU * phase),
            LfoShape::Triangle => {
                if phase < 0.25 {
                    4.0 * phase
                } else if phase < 0.75 {
                    2.0 - 4.0 * phase
                } else {
                    4.0 * phase - 4.0
                }
            }
            LfoShape::Square => {
                if phase < 0.5 {
                    1.0
                } else {
                    -1.0
                }
            }
        }
    }

    /// Fills `out` with the next samples of a wave of `hz`. The same samples as [`tick`](Self::tick) gives.
    pub fn process(&mut self, hz: f32, out: &mut [f32]) {
        for sample in out {
            *sample = self.tick(hz);
        }
    }
}
