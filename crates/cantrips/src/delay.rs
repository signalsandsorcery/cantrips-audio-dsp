//! Zero-allocation stereo send delay with feedback and one-pole damping (`#![deny(unsafe_code)]`).

/// Frames the sound takes to move from one delay time to another.
const TIME_FADE: usize = 512;

/// Parameters for [`StereoDelay`].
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
    /// A sample was processed since the start or the last reset: until then a time holds at once.
    started: bool,
    feedback: f32,
    damping: f32,
    mix: f32,
    lp_l: f32,
    lp_r: f32,
}

impl StereoDelay {
    /// Allocates a stereo delay line supporting up to `max_delay_samples` (minimum 1).
    pub fn new(max_delay_samples: usize, config: DelayConfig) -> Self {
        let cap = max_delay_samples.max(1) + 1;
        let mut s = Self {
            buf_l: vec![0.0; cap],
            buf_r: vec![0.0; cap],
            write_pos: 0,
            delay_samples: 1,
            heard: 1,
            next: 1,
            fade_left: 0,
            started: false,
            feedback: 0.0,
            damping: 0.0,
            mix: 0.5,
            lp_l: 0.0,
            lp_r: 0.0,
        };
        s.set_config(config);
        s
    }

    /// Updates delay parameters without reallocating.
    pub fn set_config(&mut self, config: DelayConfig) {
        let max_d = self.buf_l.len().saturating_sub(1).max(1);
        self.delay_samples = config.delay_samples.clamp(1, max_d);
        self.feedback = if config.feedback.is_finite() {
            config.feedback.clamp(0.0, 0.95)
        } else {
            0.0
        };
        self.damping = if config.damping.is_finite() {
            config.damping.clamp(0.0, 0.99)
        } else {
            0.0
        };
        self.mix = if config.mix.is_finite() {
            config.mix.clamp(0.0, 1.0)
        } else {
            0.0
        };
    }

    /// Clears delay buffers and damping state to zero.
    pub fn reset(&mut self) {
        self.buf_l.fill(0.0);
        self.buf_r.fill(0.0);
        self.write_pos = 0;
        self.fade_left = 0;
        self.started = false;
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
                self.fade_left = TIME_FADE;
            } else {
                self.heard = self.delay_samples;
            }
        }
        self.started = true;
        let read_pos = (self.write_pos + cap - self.heard) % cap;

        let mut wet_l = self.buf_l[read_pos];
        let mut wet_r = self.buf_r[read_pos];
        if self.fade_left > 0 {
            let pos = (self.write_pos + cap - self.next) % cap;
            let share = (TIME_FADE + 1 - self.fade_left) as f32 / TIME_FADE as f32;
            wet_l += share * (self.buf_l[pos] - wet_l);
            wet_r += share * (self.buf_r[pos] - wet_r);
            self.fade_left -= 1;
            if self.fade_left == 0 {
                self.heard = self.next;
            }
        }

        // One-pole low-pass damping in the feedback path
        let one_minus_d = 1.0 - self.damping;
        self.lp_l = one_minus_d * wet_l + self.damping * self.lp_l;
        self.lp_r = one_minus_d * wet_r + self.damping * self.lp_r;
        if self.lp_l.abs() < 1e-24 {
            self.lp_l = 0.0;
        }
        if self.lp_r.abs() < 1e-24 {
            self.lp_r = 0.0;
        }

        self.buf_l[self.write_pos] = xl + self.lp_l * self.feedback;
        self.buf_r[self.write_pos] = xr + self.lp_r * self.feedback;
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

#[cfg(test)]
mod tests {
    use super::*;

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

    /// A 100 Hz sine at half scale through a delay whose time changes from frame 24,120 on, a crest; the
    /// largest step between two samples from there on, and before.
    fn turned(from: usize, to: &[usize], every: usize) -> (f32, f32) {
        let config = |delay_samples| DelayConfig {
            delay_samples,
            feedback: 0.5,
            damping: 0.0,
            mix: 1.0,
        };
        let mut d = StereoDelay::new(48_000, config(from));
        let sine = |i: usize| (i as f32 * 100.0 / 48_000.0 * core::f32::consts::TAU).sin() * 0.5;
        let mut out = Vec::new();
        for i in 0..48_000 {
            if i >= 24_120
                && (i - 24_120) % every == 0
                && let Some(&t) = to.get((i - 24_120) / every)
            {
                d.set_config(config(t));
            }
            let (l, r) = d.process_sample(sine(i), sine(i));
            assert_eq!(l, r);
            out.push(l);
        }
        let step = |v: &[f32]| {
            v.windows(2)
                .map(|w| (w[1] - w[0]).abs())
                .fold(0.0, f32::max)
        };
        let own = step(&out[12_000..24_000]);
        (step(&out[24_000..]), own)
    }

    #[test]
    fn a_turned_time_does_not_jump() {
        // One turn to a time half a wave away (the worst case), and a knob that moves in every block of 64.
        let knob: Vec<usize> = (1..=60).map(|k| 4_800 + k * 37).collect();
        for (name, to) in [("one turn", &[5_040][..]), ("a moving knob", &knob)] {
            let (step, own) = turned(4_800, to, 64);
            println!("{name}: largest step {step}, the sine's own {own}");
            assert!(step < own * 2.0, "{name}: {step} against {own}");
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
        for _ in 0..2 * TIME_FADE {
            d.process_sample(0.0, 0.0);
        }
        assert_eq!(echo(&mut d), Some(50), "the last one holds");
    }
}
