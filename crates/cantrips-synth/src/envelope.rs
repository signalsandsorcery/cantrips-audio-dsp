//! The envelope: how loud a note is from the key going down to the last of its sound.
//!
//! Four numbers, as on every classic synth: attack, decay, sustain, release.
//!
//! ```text
//!   1 |    /\
//!     |   /  \__________          sustain
//!     |  /              \
//!   0 |_/________________\___
//!      attack decay       release
//!      key down          key up
//! ```
//!
//! # What the seconds mean
//!
//! - **Attack** is a straight line. It takes `attack` seconds from 0 to 1. From a higher level, when a key goes
//!   down while the last note still sounds, it rises at the same rate and so takes less.
//! - **Decay** is a falling curve, like a capacitor that empties: in every equal stretch of time the distance to
//!   the sustain level shrinks by the same factor. `decay` is the time in which that distance falls by 60 dB,
//!   to a thousandth.
//! - **Sustain** is a level, not a time. The envelope stays there while the key is down.
//! - **Release** is the same kind of curve towards silence: `release` is the time in which the level falls by
//!   60 dB from where it was when the key went up. It goes on falling at that rate, and when it is under
//!   0.00001 (-100 dB) it becomes exactly 0 and the envelope is idle. From full level that is five thirds of
//!   `release`.
//!
//! Sixty decibels is the usual measure for the length of a dying sound, as in a hall's reverberation time.
//! A straight line to zero sounds wrong here: the ear hears level in ratios.

use cantrips::math::exp;

use crate::rate_in_range;

/// ln(1000): what a level that falls by 60 dB falls by, as a power of e.
const SIXTY_DB: f64 = 6.907_755_278_982_137;
/// Under this level a release ends at exactly 0. A distance to the sustain level under it is closed.
const SILENT: f64 = 1e-5;
/// The shortest attack in seconds. Shorter would be a click.
const SHORTEST_ATTACK: f32 = 0.000_5;
/// The shortest decay and release, and the longest of all three times, in seconds.
const TIMES: (f32, f32) = (0.001, 60.0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    Idle,
    Attack,
    /// Decay, and the sustain it ends in.
    Decay,
    Release,
}

/// An envelope with attack, decay, sustain and release.
///
/// ```
/// use cantrips_synth::Envelope;
/// let mut env = Envelope::new(48_000);
/// env.set(0.01, 0.1, 0.5, 0.2); // seconds, seconds, a level, seconds
/// env.gate(true); // key down
/// let mut loudest = 0.0f32;
/// for _ in 0..48_000 {
///     loudest = loudest.max(env.tick());
/// }
/// assert_eq!(loudest, 1.0);
/// assert!((env.level() - 0.5).abs() < 1e-4); // held: at the sustain level
/// env.gate(false); // key up
/// for _ in 0..48_000 {
///     env.tick();
/// }
/// assert!(env.is_idle());
/// ```
#[derive(Clone, Debug)]
pub struct Envelope {
    rate: f64,
    stage: Stage,
    level: f64,
    /// The four values of the last `set`, as they were given.
    given: [f32; 4],
    /// What the level rises by per sample in the attack.
    rise: f64,
    /// What the distance to the sustain level is multiplied by per sample in the decay.
    decay: f64,
    sustain: f64,
    /// What the level is multiplied by per sample in the release.
    release: f64,
}

impl Envelope {
    /// An idle envelope with a 5 ms attack, a 200 ms decay to 0.7 and a 300 ms release. `rate` is the sample
    /// rate in Hz, brought into 8 000 to 192 000.
    #[must_use]
    pub fn new(rate: u32) -> Self {
        let mut envelope = Self {
            rate: f64::from(rate_in_range(rate)),
            stage: Stage::Idle,
            level: 0.0,
            given: [f32::NAN; 4],
            rise: 0.0,
            decay: 0.0,
            sustain: 0.0,
            release: 0.0,
        };
        envelope.set(0.005, 0.2, 0.7, 0.3);
        envelope
    }

    /// Sets attack, decay and release in seconds and the sustain level from 0 to 1. The module text says what
    /// the seconds mean.
    ///
    /// - The attack is brought into 0.0005 to 60 seconds, decay and release into 0.001 to 60.
    /// - A value that is not a number keeps the present one.
    /// - A change is heard from the next sample, also in the middle of a note.
    ///
    /// Call it as often as you like, also at every sample: with the same four values as last time it only
    /// compares them.
    #[inline]
    pub fn set(&mut self, attack: f32, decay: f32, sustain: f32, release: f32) {
        let given = [attack, decay, sustain, release];
        if given != self.given {
            self.change(given);
        }
    }

    fn change(&mut self, given: [f32; 4]) {
        let [attack, decay, sustain, release] = given;
        let rate = self.rate;
        let frames =
            |seconds: f32, shortest: f32| f64::from(seconds.clamp(shortest, TIMES.1)) * rate;
        if !attack.is_nan() {
            self.rise = 1.0 / frames(attack, SHORTEST_ATTACK);
        }
        if !decay.is_nan() {
            self.decay = exp(-SIXTY_DB / frames(decay, TIMES.0));
        }
        if !sustain.is_nan() {
            self.sustain = f64::from(sustain.clamp(0.0, 1.0));
        }
        if !release.is_nan() {
            self.release = exp(-SIXTY_DB / frames(release, TIMES.0));
        }
        self.given = given;
    }

    /// Key down (`true`): the attack begins from the present level, so a note played over a dying one makes no
    /// step. Key up (`false`): the release begins from the present level.
    pub fn gate(&mut self, on: bool) {
        if on {
            self.stage = Stage::Attack;
        } else if self.stage != Stage::Idle {
            self.stage = Stage::Release;
        }
    }

    /// Goes to silence at once. On a sounding envelope this is a step.
    pub fn reset(&mut self) {
        self.stage = Stage::Idle;
        self.level = 0.0;
    }

    /// The level of the next sample, from 0 to 1.
    #[inline]
    pub fn tick(&mut self) -> f32 {
        match self.stage {
            Stage::Idle => {}
            Stage::Attack => {
                self.level += self.rise;
                if self.level >= 1.0 {
                    self.level = 1.0;
                    self.stage = Stage::Decay;
                }
            }
            Stage::Decay => {
                let distance = (self.level - self.sustain) * self.decay;
                self.level = if distance.abs() < SILENT {
                    self.sustain
                } else {
                    self.sustain + distance
                };
            }
            Stage::Release => {
                self.level *= self.release;
                if self.level < SILENT {
                    self.level = 0.0;
                    self.stage = Stage::Idle;
                }
            }
        }
        self.level as f32
    }

    /// Fills `out` with the next levels. The same values as [`tick`](Self::tick) gives.
    pub fn process(&mut self, out: &mut [f32]) {
        for level in out {
            *level = self.tick();
        }
    }

    /// The level of the last sample.
    #[must_use]
    pub fn level(&self) -> f32 {
        self.level as f32
    }

    /// True before the first key down, and again when a release has reached exact silence.
    #[must_use]
    pub fn is_idle(&self) -> bool {
        self.stage == Stage::Idle
    }
}
