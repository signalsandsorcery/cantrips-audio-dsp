//! A value that moves to its target in a set time and lands on it exactly.
//!
//! Two things in a synth need it. A control that jumps is heard as a click, so the frame lets every control
//! glide for 20 ms. And a pitch that slides from one note to the next is the glide (or portamento) of one-voice
//! playing.

use crate::rate_in_range;

/// The longest glide in seconds.
const LONGEST: f32 = 60.0;

/// A value on its way to a target, in a straight line.
///
/// ```
/// use cantrips_synth::Glide;
/// let mut pitch = Glide::new(48_000, 0.1, 60.0); // 100 ms, starting on key 60
/// let first = pitch.tick(72.0); // an octave up: on its way
/// assert!(first > 60.0 && first < 60.01);
/// for _ in 0..4_799 {
///     pitch.tick(72.0);
/// }
/// assert_eq!(pitch.value(), 72.0); // there after 4 800 samples, exactly
/// ```
#[derive(Clone, Debug)]
pub struct Glide {
    rate: f32,
    /// The time of a glide in frames.
    frames: u32,
    value: f32,
    target: f32,
    /// What the value changes by per frame.
    step: f32,
    /// Frames until the target is reached.
    left: u32,
}

impl Glide {
    /// A value that rests at `value` and will take `seconds` for each move. `rate` is the sample rate in Hz,
    /// brought into 8 000 to 192 000.
    #[must_use]
    pub fn new(rate: u32, seconds: f32, value: f32) -> Self {
        let value = if value.is_finite() { value } else { 0.0 };
        let mut glide = Self {
            rate: rate_in_range(rate),
            frames: 0,
            value,
            target: value,
            step: 0.0,
            left: 0,
        };
        glide.set_time(seconds);
        glide
    }

    /// Sets the time of the moves that begin after this call, from 0 (a jump) to 60 seconds. A value that is
    /// not a number is ignored.
    pub fn set_time(&mut self, seconds: f32) {
        if !seconds.is_nan() {
            self.frames = (seconds.clamp(0.0, LONGEST) * self.rate + 0.5) as u32;
        }
    }

    /// Goes to `value` at once and rests there. A value that is not a number is ignored.
    pub fn jump(&mut self, value: f32) {
        if value.is_finite() {
            self.value = value;
            self.target = value;
            self.left = 0;
        }
    }

    /// The value of the next sample, one step nearer to `target`.
    ///
    /// A target other than the last one begins a new move from the present value, which takes the whole time
    /// again. A target that is not a number is ignored. While the target stays the same and is reached, this
    /// only compares two numbers.
    #[inline]
    pub fn tick(&mut self, target: f32) -> f32 {
        if target != self.target && target.is_finite() {
            self.target = target;
            self.left = self.frames;
            if self.left == 0 {
                self.value = target;
            } else {
                self.step = (target - self.value) / self.left as f32;
            }
        }
        if self.left > 0 {
            self.left -= 1;
            // Counted back from the target, so that the last step lands on it exactly and rounding does not
            // add up on the way.
            self.value = self.target - self.step * self.left as f32;
        }
        self.value
    }

    /// Fills `out` with the next values on the way to `target`. The same values as [`tick`](Self::tick) gives.
    pub fn process(&mut self, target: f32, out: &mut [f32]) {
        for value in out {
            *value = self.tick(target);
        }
    }

    /// The value of the last sample.
    #[must_use]
    pub fn value(&self) -> f32 {
        self.value
    }

    /// True while the value is on its way.
    #[must_use]
    pub fn is_moving(&self) -> bool {
        self.left > 0
    }
}
