//! A bass drum: a low tone whose pitch falls, and the knock of the beater.
//!
//! # How
//!
//! A struck skin is tighter while it is far out, so its pitch is highest at the hit and falls as the sound dies:
//! "a couple of semitones" on a real bass drum, says G. Reid, "Synthesizing Drums: The Bass Drum", Sound On
//! Sound, January 2002. The drum machines went much further. K. J. Werner, J. S. Abel and J. O. Smith, "A
//! Physically-Informed, Circuit-Bendable, Digital Model of the Roland TR-808 Bass Drum Circuit", Proc. of the
//! 17th Int. Conference on Digital Audio Effects (DAFx-14), Erlangen, 2014, describe a filter that rings when a
//! pulse of a millisecond hits it, and in section 8 "a brief increase in the center frequency ... by more than an
//! octave during the attack". Reid's "Practical Bass Drum Synthesis", Sound On Sound, February 2002, describes
//! the other classic way: an oscillator near a sine whose pitch a contour pulls down, and beside it noise through
//! a low pass for the beater.
//!
//! This drum takes those ideas and nothing else from them:
//!
//! - a sine that begins **Drop** semitones above **Tune** and falls to it. The distance shrinks by the same factor
//!   in every equal stretch of time, as the level of a ringing thing does, and **Drop time** is the time in which
//!   it shrinks to a tenth;
//! - the level dies the same way, by 60 dB in **Decay**;
//! - the beater is a pulse of a millisecond through a low pass at 3 kHz, as loud as **Click** says. A pulse of
//!   that length is what starts the drum in the circuit that Werner, Abel and Smith describe.
//!
//! The recipe and every number are this crate's own. They are new and have not been judged by ear yet.
//!
//! # Limits
//!
//! - One sine is the whole body. A real bass drum has a cluster of partials between 250 Hz and 1 kHz (Reid, the
//!   same article); this one has none, so it is the drum of a drum machine.
//! - There is no noise in it, so every hit on a silent drum is the same, bit for bit. At the defaults its
//!   largest sample is half of full level.
//! - The key does not change the drum. Its pitch is **Tune**.

use cantrips::math::expf;

use crate::drum::{PEAK, RISE, control};
use crate::{
    Envelope, Filter, Oscillator, Param, Playing, Shape, Unit, Voice, rate_in_range, ratio,
};

/// How long the beater's pulse is, in seconds, and the frequency of the low pass that rounds it.
const KNOCK: f32 = 0.001;
const KNOCK_HZ: f32 = 3_000.0;
/// How loud the beater is against the tone with Click at 1.
const KNOCK_GAIN: f32 = 0.5;
/// What brings the largest sample of the default drum to [`PEAK`].
const LEVEL: f32 = PEAK * 0.920_6;

/// A bass drum. The module text says how it is made.
///
/// ```
/// use cantrips_synth::{Kick, Note, render};
///
/// let mut kick = Kick::new(48_000);
/// let mut controls = Kick::TABLE.map(|control| control.default);
/// controls[Kick::TUNE] = 45.0;
/// // A hit, and at most two seconds of it.
/// let note = Note { key: 36.0, velocity: 1.0, held: 0.0, most: 2.0 };
/// let [left, _right] = render(&mut kick, 48_000, note, &controls);
/// assert!(left.len() < 48_000 && left.last() == Some(&0.0));
/// ```
#[derive(Clone, Debug)]
pub struct Kick {
    tone: Oscillator,
    lid: Filter,
    level: Envelope,
    rate: f32,
    /// The frames of the beater's pulse that are still to come.
    pulse: u32,
    /// How much of the drop is still to come, from 1 to 0.
    bend: f32,
    /// The drop time that was set last, and what it makes `bend` shrink by in a frame.
    fall: (f32, f32),
}

impl Kick {
    /// The pitch the drum ends on, in Hz.
    pub const TUNE: usize = 0;
    /// How far above that it begins, in semitones.
    pub const DROP: usize = 1;
    /// The time in which that distance shrinks to a tenth, in seconds.
    pub const DROP_TIME: usize = 2;
    /// The time in which the level falls by 60 dB, in seconds.
    pub const DECAY: usize = 3;
    /// How loud the beater is, from 0 to 1.
    pub const CLICK: usize = 4;

    /// The controls, in the order in which [`tick`](Voice::tick) reads them.
    pub const TABLE: [Param; 5] = [
        Param::log("tune", "Tune", 30.0, 100.0, 50.0, Unit::Hertz),
        Param::linear("drop", "Drop", 0.0, 36.0, 24.0, Unit::Semitones),
        Param::log("drop_time", "Drop time", 0.005, 0.2, 0.06, Unit::Seconds),
        Param::log("decay", "Decay", 0.05, 2.0, 0.35, Unit::Seconds),
        Param::linear("click", "Click", 0.0, 1.0, 0.3, Unit::Percent),
    ];

    /// A silent drum. `rate` is the sample rate in Hz.
    #[must_use]
    pub fn new(rate: u32) -> Kick {
        let mut lid = Filter::new(rate);
        lid.set(KNOCK_HZ, core::f32::consts::FRAC_1_SQRT_2);
        Kick {
            tone: Oscillator::new(rate, Shape::Sine),
            lid,
            level: Envelope::new(rate),
            rate: rate_in_range(rate),
            pulse: 0,
            bend: 0.0,
            fall: (f32::NAN, 0.0),
        }
    }
}

impl Voice for Kick {
    fn start(&mut self, _note: &Playing) {
        // A hit on a silent drum begins at the start of the wave, on 0, so every such hit is the same. A hit on
        // a drum that still rings goes on from where the wave is, and so makes no step.
        if self.is_silent() {
            self.tone.reset();
        }
        self.bend = 1.0;
        self.pulse = (KNOCK * self.rate) as u32;
        self.level.gate(true);
    }

    /// Nothing: nobody holds a drum, it dies away as it would.
    fn release(&mut self) {}

    fn tick(&mut self, note: &Playing, controls: &[f32]) -> [f32; 2] {
        let get = |n| control(&Kick::TABLE, controls, n);
        let seconds = get(Kick::DROP_TIME);
        if seconds != self.fall.0 {
            // To a tenth in that time.
            self.fall = (
                seconds,
                expf(-core::f32::consts::LN_10 / (seconds * self.rate)),
            );
        }
        let hz = get(Kick::TUNE) * ratio(get(Kick::DROP) * self.bend);
        self.bend *= self.fall.1;
        if self.bend < 1e-6 {
            self.bend = 0.0;
        }
        let decay = get(Kick::DECAY);
        self.level.set(RISE, decay, 0.0, decay);
        let tone = self.tone.tick(hz) * self.level.tick();
        let pulse = if self.pulse > 0 { 1.0 } else { 0.0 };
        self.pulse = self.pulse.saturating_sub(1);
        let knock = self.lid.tick(pulse);
        let x = LEVEL * note.velocity * (tone + KNOCK_GAIN * get(Kick::CLICK) * knock);
        [x, x]
    }

    fn level(&self) -> f32 {
        self.level.level()
    }

    fn is_silent(&self) -> bool {
        self.level.level() == 0.0
    }

    fn reset(&mut self) {
        self.level.reset();
        self.lid.reset();
        self.pulse = 0;
    }

    fn reseed(&mut self, _seed: u32) {
        self.reset();
        self.tone.reset();
        self.bend = 0.0;
    }
}
