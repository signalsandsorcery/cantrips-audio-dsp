//! Delays: [`StereoDelay`], an echo with feedback, damping and ping-pong, and [`DelayLine`], the plain line that can be
//! read between two frames, for delays that move. Neither allocates while it plays.
//!
//! # Reading between two frames
//!
//! A delay that moves smoothly, as in a chorus, is seldom a whole number of frames. [`DelayLine::read`] then works out
//! the value between the frames from the four around it: it lays the one curve of third degree through them, which is
//! Lagrange interpolation of order 3. The weights of the four frames are those of J. O. Smith, "Physical Audio Signal
//! Processing", "Explicit Lagrange Coefficient Formulas"
//! (<https://ccrma.stanford.edu/~jos/pasp/Explicit_Lagrange_Coefficient_Formulas.html>), where `d` counts from the first
//! of the four:
//!
//! ```text
//! h0 = -(d-1)(d-2)(d-3)/6      h1 =  d(d-2)(d-3)/2
//! h2 = -d(d-1)(d-3)/2          h3 =  d(d-1)(d-2)/6
//! ```
//!
//! The same page says that the place asked for should lie between the middle two of the frames. So for a delay of one
//! frame or more the four are chosen with `d` from 1 to 2. On a whole frame the weights are 0, 1, 0, 0 and the answer is
//! exactly that frame. Straight lines between two frames would be cheaper, but they dull the top of the sound, and by an
//! amount that changes as the delay moves.

use alloc::vec;
use alloc::vec::Vec;

use crate::gain::{DEFAULT_GLIDE_MS, Glide};

/// Reference fade length at 48 kHz when moving from one delay time to another.
const TIME_FADE_48K: u64 = 512;

/// Frames the sound takes to move from one delay time to another at `sample_rate` (exact 512 at 48 kHz).
fn time_fade_at(sample_rate: u32) -> usize {
    ((TIME_FADE_48K * u64::from(sample_rate) + 24_000) / 48_000).max(1) as usize
}

/// Parameters for [`StereoDelay`].
///
/// Changed while it plays, feedback, damping and mix move to the new value over 480 frames.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DelayConfig {
    /// Delay time in samples (clamped to `1..=max_delay_samples`). Changed while it plays, the old time fades into the
    /// new one over 512 frames, so it does not click; a change during a fade follows when the fade has ended.
    pub delay_samples: usize,
    /// Feedback amount (`0.0..=0.95`, clamped for guaranteed stability).
    pub feedback: f32,
    /// High-frequency feedback damping (`0.0..=0.99`; `0.0` = bright, `0.9` = dark).
    pub damping: f32,
    /// Wet/dry mix (`0.0` = 100% dry, `1.0` = 100% wet).
    pub mix: f32,
}

/// Pre-allocated stereo delay line with zero heap allocations on the audio thread.
#[derive(Clone, Debug)]
pub struct StereoDelay {
    buf_l: Vec<f32>,
    buf_r: Vec<f32>,
    write_pos: usize,
    /// The time that was asked for.
    delay_samples: usize,
    /// The time that is heard.
    heard: usize,
    /// The time that fades in, while `fade_left` is not 0.
    next: usize,
    fade_left: usize,
    time_fade: usize,
    /// A sample was processed since the start or the last reset: until then a time holds at once.
    started: bool,
    feedback: f32,
    damping: f32,
    damping_pole: f32,
    mix: f32,
    /// Feedback, damping and mix on their way to what was asked for.
    glides: [Glide; 3],
    /// How far the repeats cross to the other side, from 0 (each side its own) to 1 (ping-pong), and its way there.
    crossed: f32,
    cross: Glide,
    gliding: bool,
    /// Sample rate used for parameter glides (defaults to 48 kHz in [`StereoDelay::new`]).
    sample_rate: u32,
    lp_l: f32,
    lp_r: f32,
}

/// A glide over [`DEFAULT_GLIDE_MS`] at `sample_rate` starting at `value`.
fn glide_at(sample_rate: u32, value: f32) -> Glide {
    Glide::new(sample_rate.max(1), DEFAULT_GLIDE_MS, value)
}

impl StereoDelay {
    /// Allocates a stereo delay line supporting up to `max_delay_samples` (minimum 1).
    pub fn new(max_delay_samples: usize, config: DelayConfig) -> Self {
        Self::with_sample_rate(48_000, max_delay_samples, config)
    }

    /// Allocates a stereo delay line whose parameter glides are scaled for `sample_rate`.
    pub fn with_sample_rate(
        sample_rate: u32,
        max_delay_samples: usize,
        config: DelayConfig,
    ) -> Self {
        let sr = sample_rate.max(1);
        let cap = max_delay_samples.max(1) + 1;
        let mut s = Self {
            buf_l: vec![0.0; cap],
            buf_r: vec![0.0; cap],
            write_pos: 0,
            delay_samples: 1,
            heard: 1,
            next: 1,
            fade_left: 0,
            time_fade: time_fade_at(sr),
            started: false,
            feedback: 0.0,
            damping: 0.0,
            damping_pole: 0.0,
            mix: 0.5,
            glides: [glide_at(sr, 0.0), glide_at(sr, 0.0), glide_at(sr, 0.5)],
            crossed: 0.0,
            cross: glide_at(sr, 0.0),
            gliding: true,
            sample_rate: sr,
            lp_l: 0.0,
            lp_r: 0.0,
        };
        s.set_config(config);
        s
    }

    /// Updates the sample rate used for parameter glides (preserving current targets).
    pub fn set_sample_rate(&mut self, sample_rate: u32) {
        let sr = sample_rate.max(1);
        if self.sample_rate == sr {
            return;
        }
        let new_fade = time_fade_at(sr);
        if self.fade_left > 0 {
            self.fade_left = ((self.fade_left as u64 * new_fade as u64)
                .div_ceil(self.time_fade as u64))
            .clamp(1, new_fade as u64) as usize;
        }
        self.time_fade = new_fade;
        self.sample_rate = sr;
        for g in &mut self.glides {
            *g = glide_at(sr, g.wanted());
        }
        self.cross = glide_at(sr, self.cross.wanted());
        self.gliding = true;
    }

    /// Updates delay parameters without reallocating.
    pub fn set_config(&mut self, config: DelayConfig) {
        let max_d = self.buf_l.len().saturating_sub(1).max(1);
        self.delay_samples = config.delay_samples.clamp(1, max_d);
        let feedback = if config.feedback.is_finite() {
            config.feedback.clamp(0.0, 0.95)
        } else {
            0.0
        };
        let damping = if config.damping.is_finite() {
            config.damping.clamp(0.0, 0.99)
        } else {
            0.0
        };
        let mix = if config.mix.is_finite() {
            config.mix.clamp(0.0, 1.0)
        } else {
            0.0
        };
        for (glide, value) in self.glides.iter_mut().zip([feedback, damping, mix]) {
            glide.set(value);
        }
        self.gliding = true;
    }

    /// Ping-pong: the repeats go from side to side. The two sides that come in are taken together, at half the level
    /// of each, so that a sound in the middle keeps its level. The first repeat is heard on the left, the next on the
    /// right, and so on. Without ping-pong each side repeats on its own, as it always did.
    ///
    /// Changed while it plays, the one fades into the other over 480 frames. The dry sound stays where it is.
    pub fn set_ping_pong(&mut self, on: bool) {
        self.cross.set(if on { 1.0 } else { 0.0 });
        self.gliding = true;
    }

    /// Whether ping-pong was asked for.
    #[must_use]
    pub fn ping_pong(&self) -> bool {
        self.cross.wanted() != 0.0
    }

    /// Clears delay buffers and damping state to zero.
    pub fn reset(&mut self) {
        self.buf_l.fill(0.0);
        self.buf_r.fill(0.0);
        self.write_pos = 0;
        self.fade_left = 0;
        self.started = false;
        for g in &mut self.glides {
            *g = glide_at(self.sample_rate, g.wanted());
        }
        self.cross = glide_at(self.sample_rate, self.cross.wanted());
        self.gliding = true;
        self.lp_l = 0.0;
        self.lp_r = 0.0;
    }

    /// Processes one stereo sample pair with zero allocations.
    #[inline]
    pub fn process_sample(&mut self, in_l: f32, in_r: f32) -> (f32, f32) {
        let xl = if in_l.is_finite() { in_l } else { 0.0 };
        let xr = if in_r.is_finite() { in_r } else { 0.0 };
        let cap = self.buf_l.len();
        if self.fade_left == 0 && self.heard != self.delay_samples {
            if self.started {
                self.next = self.delay_samples;
                self.fade_left = self.time_fade;
            } else {
                self.heard = self.delay_samples;
            }
        }
        self.started = true;
        if self.gliding {
            [self.feedback, self.damping, self.mix] = self.glides.each_mut().map(Glide::step);
            self.damping_pole = if self.sample_rate == 48_000 || self.damping <= 0.0 {
                self.damping
            } else {
                crate::math::powf(self.damping, 48_000.0 / self.sample_rate as f32)
            };
            self.crossed = self.cross.step();
            self.gliding = self.glides.iter().any(Glide::is_moving) || self.cross.is_moving();
        }
        let read_pos = (self.write_pos + cap - self.heard) % cap;

        let mut wet_l = self.buf_l[read_pos];
        let mut wet_r = self.buf_r[read_pos];
        if self.fade_left > 0 {
            let pos = (self.write_pos + cap - self.next) % cap;
            let share = (self.time_fade + 1 - self.fade_left) as f32 / self.time_fade as f32;
            wet_l += share * (self.buf_l[pos] - wet_l);
            wet_r += share * (self.buf_r[pos] - wet_r);
            self.fade_left -= 1;
            if self.fade_left == 0 {
                self.heard = self.next;
            }
        }

        // One-pole low-pass damping in the feedback path
        let one_minus_d = 1.0 - self.damping_pole;
        self.lp_l = one_minus_d * wet_l + self.damping_pole * self.lp_l;
        self.lp_r = one_minus_d * wet_r + self.damping_pole * self.lp_r;
        if self.lp_l.abs() < 1e-24 {
            self.lp_l = 0.0;
        }
        if self.lp_r.abs() < 1e-24 {
            self.lp_r = 0.0;
        }

        // What goes into each side's line: its own input and its own repeats, or with ping-pong the mean of both inputs
        // on the left and the other side's repeats. Between the two it is a part of each.
        let (to_l, to_r, back_l, back_r) = if self.crossed == 0.0 {
            (xl, xr, self.lp_l, self.lp_r)
        } else {
            let c = self.crossed;
            (
                xl + c * (0.5 * (xl + xr) - xl),
                xr - c * xr,
                self.lp_l + c * (self.lp_r - self.lp_l),
                self.lp_r + c * (self.lp_l - self.lp_r),
            )
        };
        let fb_l = to_l + back_l * self.feedback;
        let fb_r = to_r + back_r * self.feedback;
        self.buf_l[self.write_pos] = if fb_l.abs() < 1e-24 { 0.0 } else { fb_l };
        self.buf_r[self.write_pos] = if fb_r.abs() < 1e-24 { 0.0 } else { fb_r };
        self.write_pos = (self.write_pos + 1) % cap;

        let dry = 1.0 - self.mix;
        (dry * xl + self.mix * wet_l, dry * xr + self.mix * wet_r)
    }

    /// Processes stereo buffers in-place with zero allocations.
    pub fn process_block(&mut self, left: &mut [f32], right: &mut [f32]) {
        let n = left.len().min(right.len());
        for i in 0..n {
            let (ol, or) = self.process_sample(left[i], right[i]);
            left[i] = ol;
            right[i] = or;
        }
    }
}

/// A delay line that can be read between two frames, for a delay that moves: chorus, flanger, vibrato.
///
/// Each frame, [`push`](Self::push) the newest sample and [`read`](Self::read) as far back as you like. Its memory is
/// taken once, in [`new`](Self::new).
///
/// ```
/// use cantrips::delay::DelayLine;
/// let mut line = DelayLine::new(480);
/// for n in 0..100 {
///     line.push(n as f32);
/// }
/// assert_eq!(line.read(0.0), 99.0); // the newest
/// assert_eq!(line.read(10.0), 89.0); // ten frames back
/// assert!((line.read(10.5) - 88.5).abs() < 1e-4); // and between two
/// ```
///
/// For a loop, read first and push the sum: the newest sample in the line is then the one of the frame before, so the
/// loop is one frame longer than what `read` was asked for.
#[derive(Clone, Debug)]
pub struct DelayLine {
    samples: Vec<f32>,
    /// Where the newest sample is.
    newest: usize,
    longest: usize,
}

impl DelayLine {
    /// A silent line that can be read up to `longest` frames back (1 at least).
    #[must_use]
    pub fn new(longest: usize) -> Self {
        let longest = longest.max(1);
        Self {
            // Two more than the longest delay: the curve through four frames reaches that far.
            samples: vec![0.0; longest + 3],
            newest: 0,
            longest,
        }
    }

    /// The longest delay it can be read at, in frames.
    #[must_use]
    pub fn longest(&self) -> usize {
        self.longest
    }

    /// Takes the next sample. One that is not a number counts as silence.
    #[inline]
    pub fn push(&mut self, sample: f32) {
        self.newest += 1;
        if self.newest == self.samples.len() {
            self.newest = 0;
        }
        self.samples[self.newest] = if sample.is_finite() { sample } else { 0.0 };
    }

    /// The sample of a whole number of frames ago: 0 is the newest. More than the longest counts as the longest.
    #[inline]
    #[must_use]
    pub fn at(&self, frames: usize) -> f32 {
        self.back(frames.min(self.longest))
    }

    /// The sound `frames` ago, which need not be a whole number: 0 is the newest sample. Less than 0, or not a number,
    /// counts as 0, and more than the longest as the longest.
    ///
    /// A whole number gives exactly that sample. Below one frame the four frames cannot lie around the place asked
    /// for, and the top of the sound is met less exactly there.
    ///
    /// The place between two frames is as exact as an `f32` holds it: to a thousandth of a frame up to 8,000 frames,
    /// and coarser beyond.
    #[inline]
    #[must_use]
    pub fn read(&self, frames: f32) -> f32 {
        // A comparison with something that is not a number is false.
        let frames = if frames >= 0.0 {
            frames.min(self.longest as f32)
        } else {
            0.0
        };
        let whole = (frames as usize).min(self.longest);
        // The first of the four frames, and how far behind it the place lies: 1 to 2 from one frame on.
        let first = whole.saturating_sub(1);
        let d = frames - first as f32;
        let (a, b, c) = (d - 1.0, d - 2.0, d - 3.0);
        let h = [
            -(a * b * c) / 6.0,
            d * b * c / 2.0,
            -(d * a * c) / 2.0,
            d * a * b / 6.0,
        ];
        h[0] * self.back(first)
            + h[1] * self.back(first + 1)
            + h[2] * self.back(first + 2)
            + h[3] * self.back(first + 3)
    }

    /// Makes it silent.
    pub fn reset(&mut self) {
        self.samples.fill(0.0);
        self.newest = 0;
    }

    /// The sample `frames` ago, which is less than the line's length.
    #[inline]
    fn back(&self, frames: usize) -> f32 {
        let at = if self.newest >= frames {
            self.newest - frames
        } else {
            self.newest + self.samples.len() - frames
        };
        self.samples[at]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::*;
    use std::{println, vec};

    #[test]
    fn delay_places_impulse_at_exact_offset_and_decays_with_feedback() {
        let mut d = StereoDelay::new(
            64,
            DelayConfig {
                delay_samples: 16,
                feedback: 0.5,
                damping: 0.0,
                mix: 1.0,
            },
        );
        let mut l = vec![0.0f32; 64];
        let mut r = vec![0.0f32; 64];
        l[0] = 1.0;
        r[0] = -1.0;

        d.process_block(&mut l, &mut r);
        assert_eq!(l[0], 0.0);
        assert!((l[16] - 1.0).abs() < 1e-6);
        assert!((r[16] + 1.0).abs() < 1e-6);
        assert!((l[32] - 0.5).abs() < 1e-6);
        assert!((l[48] - 0.25).abs() < 1e-6);
    }

    #[test]
    fn delay_wraparound_and_non_finite_guard_with_zero_runtime_alloc() {
        let mut d = StereoDelay::new(
            16,
            DelayConfig {
                delay_samples: 8,
                feedback: 0.7,
                damping: 0.5,
                mix: 0.5,
            },
        );
        let cap_l = d.buf_l.capacity();
        let cap_r = d.buf_r.capacity();

        let mut l = vec![0.25f32; 64];
        let mut r = vec![-0.25f32; 64];
        l[5] = f32::NAN;
        r[12] = f32::INFINITY;
        d.process_block(&mut l, &mut r);

        assert!(l.iter().all(|s| s.is_finite()));
        assert!(r.iter().all(|s| s.is_finite()));
        assert_eq!(d.buf_l.capacity(), cap_l);
        assert_eq!(d.buf_r.capacity(), cap_r);

        d.reset();
        let (zl, zr) = d.process_sample(0.0, 0.0);
        assert_eq!((zl, zr), (0.0, 0.0));
    }

    /// A 100 Hz sine at half scale through a delay that changes at a crest, by `to` one after the other in every block
    /// of 64: the largest step between two samples from there on, and before the change or once it is over.
    fn turned(from: DelayConfig, to: &[DelayConfig]) -> (f32, f32) {
        let mut d = StereoDelay::new(48_000, from);
        let sine = |i: usize| (i as f32 * 100.0 / 48_000.0 * core::f32::consts::TAU).sin() * 0.5;
        let (mut last, mut largest, mut own) = (0.0f32, 0.0f32, 0.0f32);
        for i in 0..560_000 {
            if i >= 48_120
                && (i - 48_120) % 64 == 0
                && let Some(&c) = to.get((i - 48_120) / 64)
            {
                d.set_config(c);
            }
            let (l, r) = d.process_sample(sine(i), sine(i));
            assert_eq!(l, r);
            let step = (l - last).abs();
            last = l;
            if (36_000..48_120).contains(&i) || i > 550_000 {
                own = own.max(step);
            } else if i >= 48_120 {
                largest = largest.max(step);
            }
        }
        (largest, own)
    }

    #[test]
    fn a_turned_knob_does_not_jump() {
        let base = DelayConfig {
            delay_samples: 5_040, // half a wave late: the worst case
            feedback: 0.5,
            damping: 0.2,
            mix: 1.0,
        };
        type Set = fn(&mut DelayConfig, f32);
        let knobs: [(&str, Set, f32, f32); 7] = [
            (
                "time",
                |c, v| c.delay_samples = v as usize,
                4_800.0,
                5_040.0,
            ),
            ("mix up", |c, v| c.mix = v, 0.0, 1.0),
            ("mix down", |c, v| c.mix = v, 1.0, 0.0),
            ("feedback up", |c, v| c.feedback = v, 0.0, 0.95),
            ("feedback down", |c, v| c.feedback = v, 0.95, 0.0),
            ("damping up", |c, v| c.damping = v, 0.0, 0.99),
            ("damping down", |c, v| c.damping = v, 0.99, 0.0),
        ];
        for (name, set, a, b) in knobs {
            for steps in [1, 10, 60] {
                let at = |k: usize| {
                    let mut c = base;
                    set(&mut c, a + (b - a) * k as f32 / steps as f32);
                    c
                };
                let to: Vec<_> = (1..=steps).map(at).collect();
                let (step, own) = turned(at(0), &to);
                println!("{name} in {steps}: largest step {step:.4}, the sound's own {own:.4}");
                assert!(step < own * 2.0, "{name} in {steps}: {step} against {own}");
            }
        }
    }

    #[test]
    fn a_new_time_holds_at_once_in_silence_and_exactly_after_the_fade() {
        let config = |delay_samples| DelayConfig {
            delay_samples,
            feedback: 0.0,
            damping: 0.0,
            mix: 1.0,
        };
        let echo = |d: &mut StereoDelay| {
            let first = d.process_sample(1.0, 1.0).0;
            assert_eq!(first, 0.0);
            (1..100).find(|_| d.process_sample(0.0, 0.0).0 == 1.0)
        };
        let mut d = StereoDelay::new(64, config(9));
        d.set_config(config(20));
        assert_eq!(echo(&mut d), Some(20), "nothing was heard yet");
        d.set_config(config(30));
        d.reset();
        assert_eq!(echo(&mut d), Some(30), "after a reset");
        // Two changes while it plays: the second waits for the first one's fade.
        d.set_config(config(40));
        d.process_sample(0.0, 0.0);
        d.set_config(config(50));
        for _ in 0..2 * time_fade_at(48_000) {
            d.process_sample(0.0, 0.0);
        }
        assert_eq!(echo(&mut d), Some(50), "the last one holds");
    }

    #[test]
    fn settings_hold_at_once_in_silence_and_exactly_after_their_glide() {
        let config = |feedback, damping, mix| DelayConfig {
            delay_samples: 8,
            feedback,
            damping,
            mix,
        };
        let mut d = StereoDelay::new(16, config(0.1, 0.1, 0.1));
        d.set_config(config(0.7, 0.3, 0.6));
        d.process_sample(0.0, 0.0);
        assert_eq!((d.feedback, d.damping, d.mix), (0.7, 0.3, 0.6));
        d.set_config(config(0.2, 0.5, 0.9));
        d.process_sample(0.0, 0.0);
        assert!(d.mix > 0.6 && d.mix < 0.61 && d.gliding);
        for _ in 1..480 {
            d.process_sample(0.0, 0.0);
        }
        assert_eq!((d.feedback, d.damping, d.mix), (0.2, 0.5, 0.9));
        assert!(!d.gliding, "nothing is computed any more");
        d.set_config(config(0.4, 0.4, 0.4));
        d.reset();
        d.process_sample(0.0, 0.0);
        assert_eq!((d.feedback, d.damping, d.mix), (0.4, 0.4, 0.4));
    }

    // ───────────── the line that is read between frames ─────────────

    /// Noise between -1 and 1, made with whole numbers.
    fn noise(seed: &mut u64) -> f32 {
        *seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (*seed >> 40) as f32 / 8_388_608.0 - 1.0
    }

    #[test]
    fn a_whole_number_of_frames_gives_that_sample_bit_for_bit() {
        let mut line = DelayLine::new(50);
        assert_eq!(line.longest(), 50);
        let mut seed = 9;
        let mut all = Vec::new();
        // More than twice round the line.
        for _ in 0..130 {
            all.push(noise(&mut seed));
            line.push(*all.last().unwrap());
            for back in 0..all.len().min(51) {
                let was = all[all.len() - 1 - back];
                assert_eq!(line.at(back).to_bits(), was.to_bits());
                assert_eq!(
                    line.read(back as f32).to_bits(),
                    was.to_bits(),
                    "{back} back"
                );
            }
        }
    }

    /// The largest error of a 1 kHz tone at 48 kHz read `back(n)` frames back at frame n, against the tone itself.
    fn error(longest: usize, back: impl Fn(usize) -> f32) -> f32 {
        let tone = |at: f64| (at * 1_000.0 / 48_000.0 * core::f64::consts::TAU).sin();
        let mut line = DelayLine::new(longest);
        let mut worst = 0.0f32;
        for n in 0..4_000 {
            line.push(tone(n as f64) as f32);
            if n > longest + 3 {
                let frames = back(n);
                let wanted = tone(n as f64 - f64::from(frames)) as f32;
                worst = worst.max((line.read(frames) - wanted).abs());
            }
        }
        worst
    }

    #[test]
    fn between_two_frames_a_tone_is_met() {
        // Straight lines between the frames would miss this tone by 0.002. The curve through four frames that lie
        // around the place misses it by 0.000007 at the most, half way between two frames.
        for frames in [1.5f32, 7.25, 100.5, 299.99, 1.001] {
            let worst = error(300, |_| frames);
            println!("{frames} frames back: off by {worst:.7}");
            assert!(worst < 9e-6, "{frames}: {worst}");
        }
        // Below one frame the four frames lie to one side, and it is less exact: 0.000012.
        for frames in [0.25f32, 0.5, 0.99] {
            let worst = error(300, |_| frames);
            println!("{frames} frames back: off by {worst:.7}");
            assert!(worst < 2e-5, "{frames}: {worst}");
        }
        assert!(error(300, |_| 0.5) > 9e-6, "to one side it is less exact");
    }

    #[test]
    fn a_delay_that_moves_meets_the_tone_all_the_way() {
        // From 10 to 90 frames and back, a hundredth of a frame at a time.
        let sweep = |n: usize| {
            let at = (n % 16_000) as f32 * 0.01;
            10.0 + if at < 80.0 { at } else { 160.0 - at }
        };
        let worst = error(100, sweep);
        println!("moving: off by {worst:.7}");
        assert!(worst < 9e-6, "{worst}");
    }

    #[test]
    fn a_straight_line_is_met_between_its_frames() {
        let mut line = DelayLine::new(64);
        for n in 0..200 {
            line.push(n as f32 * 0.001);
        }
        for frames in [0.3f32, 1.0, 1.7, 20.25, 63.9, 64.0] {
            let wanted = (199.0 - frames) * 0.001;
            assert!((line.read(frames) - wanted).abs() < 1e-6, "{frames}");
        }
    }

    #[test]
    fn what_cannot_be_is_the_nearest_that_can_and_nothing_grows() {
        let mut line = DelayLine::new(8);
        let room = line.samples.capacity();
        for sample in [0.5, f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.25] {
            line.push(sample);
        }
        // What was not a number is silence.
        assert_eq!(
            [0, 1, 2, 3, 4].map(|back| line.at(back)),
            [0.25, 0.0, 0.0, 0.0, 0.5]
        );
        for frames in [f32::NAN, -3.0, f32::NEG_INFINITY, -0.0] {
            assert_eq!(line.read(frames), 0.25, "{frames} is the newest");
        }
        for _ in 0..20 {
            line.push(1.0);
        }
        line.push(0.75);
        for _ in 0..8 {
            line.push(1.0);
        }
        assert_eq!(line.at(8), 0.75);
        assert_eq!(line.at(usize::MAX), 0.75);
        for frames in [8.0, 9.0, 1e9, f32::INFINITY] {
            assert_eq!(line.read(frames), 0.75, "{frames} is the longest");
        }
        assert_eq!(DelayLine::new(0).longest(), 1);
        line.reset();
        assert_eq!(line.read(3.5), 0.0);
        assert_eq!(line.samples.capacity(), room);
    }

    // ───────────── ping-pong ─────────────

    fn echoes(feedback: f32) -> DelayConfig {
        DelayConfig {
            delay_samples: 16,
            feedback,
            damping: 0.0,
            mix: 1.0,
        }
    }

    #[test]
    fn ping_pong_sends_the_repeats_from_side_to_side() {
        let mut d = StereoDelay::new(64, echoes(0.5));
        assert!(!d.ping_pong());
        d.set_ping_pong(true);
        assert!(d.ping_pong());
        let mut l = vec![0.0f32; 80];
        let mut r = vec![0.0f32; 80];
        // On both sides: the sum goes to the left at the level of one side.
        (l[0], r[0]) = (1.0, 1.0);
        d.process_block(&mut l, &mut r);
        let heard: Vec<_> = (0..80).filter(|&i| l[i] != 0.0 || r[i] != 0.0).collect();
        assert_eq!(heard, [16, 32, 48, 64]);
        assert_eq!((l[16], r[16]), (1.0, 0.0));
        assert_eq!((l[32], r[32]), (0.0, 0.5));
        assert_eq!((l[48], r[48]), (0.25, 0.0));
        assert_eq!((l[64], r[64]), (0.0, 0.125));

        // What comes in on the right alone begins on the left too, at half its level.
        let mut d = StereoDelay::new(64, echoes(0.5));
        d.set_ping_pong(true);
        let mut l = vec![0.0f32; 40];
        let mut r = vec![0.0f32; 40];
        r[0] = 1.0;
        d.process_block(&mut l, &mut r);
        assert_eq!((l[16], r[16], l[32], r[32]), (0.5, 0.0, 0.0, 0.25));
    }

    #[test]
    fn without_ping_pong_each_side_repeats_on_its_own_as_before() {
        let config = DelayConfig {
            delay_samples: 37,
            feedback: 0.6,
            damping: 0.3,
            mix: 0.5,
        };
        // Switched off, it is the delay that was never asked. And nothing crosses: one side alone through a delay gives
        // what that side gives beside any other.
        let mut delays = [(); 4].map(|()| StereoDelay::new(64, config));
        delays[0].set_ping_pong(false);
        let mut seed = 5;
        for _ in 0..2_000 {
            let (x, y) = (noise(&mut seed), noise(&mut seed));
            let [off, plain, left, right] = &mut delays;
            let (l, r) = off.process_sample(x, y);
            assert_eq!((l, r), plain.process_sample(x, y));
            assert_eq!(l.to_bits(), left.process_sample(x, 0.0).0.to_bits());
            assert_eq!(r.to_bits(), right.process_sample(0.0, y).1.to_bits());
        }
    }

    #[test]
    fn ping_pong_fades_in_and_out_with_no_jump() {
        let sine = |i: usize| (i as f32 * 100.0 / 48_000.0 * core::f32::consts::TAU).sin() * 0.5;
        for on in [true, false] {
            let mut d = StereoDelay::new(
                48_000,
                DelayConfig {
                    delay_samples: 5_040, // half a wave late: the worst case
                    feedback: 0.5,
                    damping: 0.2,
                    mix: 1.0,
                },
            );
            d.set_ping_pong(!on);
            let (mut last, mut largest, mut own) = ((0.0f32, 0.0f32), 0.0f32, 0.0f32);
            for i in 0..120_000 {
                if i == 48_120 {
                    d.set_ping_pong(on);
                }
                // The right side a quarter of a wave behind, so that the two sides are not the same.
                let now = d.process_sample(sine(i), sine(i + 360));
                let step = (now.0 - last.0).abs().max((now.1 - last.1).abs());
                last = now;
                // The sound's own steps: before the change, and when the new sound has settled.
                if (36_000..48_120).contains(&i) || i > 110_000 {
                    own = own.max(step);
                } else if i >= 48_120 {
                    largest = largest.max(step);
                }
            }
            println!("ping-pong {on}: largest step {largest:.4}, the sound's own {own:.4}");
            assert!(largest < own * 2.0, "to {on}: {largest} against {own}");
        }
    }

    #[test]
    fn ping_pong_holds_at_once_in_silence_and_exactly_after_its_fade() {
        let mut d = StereoDelay::new(16, echoes(0.0));
        d.set_ping_pong(true);
        d.process_sample(0.0, 0.0);
        assert_eq!(d.crossed, 1.0, "nothing was heard yet");
        d.set_ping_pong(false);
        d.process_sample(0.0, 0.0);
        assert!(d.crossed < 1.0 && d.crossed > 0.99 && d.gliding);
        for _ in 1..480 {
            d.process_sample(0.0, 0.0);
        }
        assert_eq!(d.crossed, 0.0);
        assert!(!d.gliding, "nothing is computed any more");
        d.set_ping_pong(true);
        d.reset();
        d.process_sample(0.0, 0.0);
        assert_eq!(d.crossed, 1.0, "after a reset");
    }

    #[test]
    fn with_sample_rate_scales_glide_duration() {
        let mut d96 = StereoDelay::with_sample_rate(96_000, 16, echoes(0.0));
        d96.set_ping_pong(true);
        d96.process_sample(0.0, 0.0);
        assert_eq!(d96.crossed, 1.0);
        d96.set_ping_pong(false);
        for _ in 0..480 {
            d96.process_sample(0.0, 0.0);
        }
        // At 96 kHz, 10 ms glide is 960 frames — still moving at frame 480.
        assert!(d96.crossed > 0.4 && d96.crossed < 0.6 && d96.gliding);
        for _ in 0..480 {
            d96.process_sample(0.0, 0.0);
        }
        assert_eq!(d96.crossed, 0.0);
        assert!(!d96.gliding);
    }

    #[test]
    fn time_fade_and_damping_scale_with_sample_rate_and_stay_exact_at_48k() {
        assert_eq!(time_fade_at(48_000), 512);
        assert_eq!(time_fade_at(96_000), 1024);
        assert_eq!(time_fade_at(24_000), 256);

        let cfg = |delay_samples, damping| DelayConfig {
            delay_samples,
            feedback: 0.5,
            damping,
            mix: 1.0,
        };

        // Time fade scales with sample rate, including after set_sample_rate.
        let mut d = StereoDelay::with_sample_rate(96_000, 64, cfg(10, 0.0));
        d.process_sample(0.0, 0.0);
        d.set_config(cfg(20, 0.0));
        for _ in 0..512 {
            d.process_sample(0.0, 0.0);
        }
        assert_eq!(d.heard, 10, "at 96 kHz, 512 frames is only halfway");
        for _ in 0..512 {
            d.process_sample(0.0, 0.0);
        }
        assert_eq!(d.heard, 20);

        d.set_sample_rate(24_000);
        assert_eq!(d.time_fade, 256);
        d.set_config(cfg(30, 0.0));
        for _ in 0..256 {
            d.process_sample(0.0, 0.0);
        }
        assert_eq!(d.heard, 30);

        // Damping pole is bit-identical at 48 kHz and scales by 48_000 / sr elsewhere.
        let mut d48 = StereoDelay::with_sample_rate(48_000, 16, cfg(4, 0.36));
        let mut d96 = StereoDelay::with_sample_rate(96_000, 16, cfg(4, 0.36));
        let mut d24 = StereoDelay::with_sample_rate(24_000, 16, cfg(4, 0.36));
        d48.process_sample(0.0, 0.0);
        d96.process_sample(0.0, 0.0);
        d24.process_sample(0.0, 0.0);
        assert_eq!(d48.damping_pole.to_bits(), 0.36f32.to_bits());
        assert!((d96.damping_pole * d96.damping_pole - d48.damping_pole).abs() < 1e-5);
        assert!((d24.damping_pole - d48.damping_pole * d48.damping_pole).abs() < 1e-5);
    }
}
