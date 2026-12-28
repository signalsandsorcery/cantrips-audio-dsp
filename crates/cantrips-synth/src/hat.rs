//! A hi-hat: the high part of six square waves that are out of tune with each other, and of noise.
//!
//! # How
//!
//! The simplest hat is noise from a high band. G. Reid, "Practical Cymbal Synthesis", Sound On Sound, July 2002,
//! finds that a patch whose body is noise has "some of the characteristics of a cymbal without ever sounding
//! anything like a cymbal", and describes what the classic drum machine does instead: "six square-wave
//! oscillators tuned enharmonically", mixed and sent through filters that keep the high part.
//!
//! This hat has both, and **Metal** sets how much of each: at 0 it is noise alone, at 1 the six squares alone.
//! What lies above **Colour** is kept, by two high passes in a row, since the squares are loudest far below it.
//! The sound dies by 60 dB in **Decay**. About 50 ms is a closed hat and about 300 ms an open one.
//!
//! The six frequencies are six prime numbers of hertz between 200 and 800, each about a third above the one
//! before, so that no two share an overtone that can be heard. They, the recipe and every other number are this
//! crate's own. They are new and have not been judged by ear yet.
//!
//! # Limits
//!
//! - Reid's article splits the squares into three bands with a contour each. Here there is one band.
//! - An open hat does not stop when a closed one is played. Whoever plays them does that: one instrument with
//!   one voice for both, so that the new note takes the old one away.
//! - The squares begin alike at every hit on a silent hat. The noise goes on, so with **Metal** under 1 the
//!   largest sample differs from hit to hit: at the defaults by up to 3.5 dB to either side of half of full
//!   level, which is the middle of many hits.
//! - At 96 000 Hz the largest sample is about 1.3 dB higher than at 48 000 Hz and the loudness is the same.
//!   More samples catch more of the wave's peaks.
//! - The squares are a little duller at 44 100 Hz than at 96 000 Hz, by about 2 dB in level: the oscillator
//!   that keeps them clean loses some of its highest overtones near half the sample rate.
//! - While **Metal** is 0 the squares stand still, and they begin when it leaves 0. An instrument moves a
//!   control in small steps, so they come in softly. A voice that is ticked by hand with **Metal** jumping
//!   from 0 to 1 in the middle of a hit gets all six edges at once: a step about twice as high as the
//!   highest the sound has anyway.
//! - The key does not change the drum.

use cantrips::math::sqrtf;

use crate::drum::{FULL_RATE_HZ, Hiss, PEAK, RISE, control, top};
use crate::{
    Envelope, Filter, FilterMode, Oscillator, Param, Playing, Shape, Unit, Voice, rate_in_range,
};

/// The six squares, in Hz: primes, each about a third above the one before.
const METAL_HZ: [f32; 6] = [211.0, 277.0, 349.0, 463.0, 607.0, 797.0];
/// What makes the largest sample of the squares about that of the noise.
const METAL_GAIN: f32 = 1.4;
/// What brings the largest sample of the default drum to [`PEAK`].
const LEVEL: f32 = PEAK * 1.565;

/// A hi-hat. The module text says how it is made.
///
/// ```
/// use cantrips_synth::{Hat, Note, render};
///
/// let mut hat = Hat::new(48_000, 0);
/// let mut controls = Hat::TABLE.map(|control| control.default);
/// let note = Note { key: 42.0, velocity: 1.0, held: 0.0, most: 2.0 };
/// let [closed, _] = render(&mut hat, 48_000, note, &controls);
/// controls[Hat::DECAY] = 0.3;
/// let [open, _] = render(&mut hat, 48_000, note, &controls);
/// assert!(open.len() > 5 * closed.len());
/// ```
#[derive(Clone, Debug)]
pub struct Hat {
    metal: [Oscillator; 6],
    hiss: Hiss,
    band: [Filter; 2],
    top: Filter,
    level: Envelope,
    rate: f32,
}

impl Hat {
    /// The time in which the level falls by 60 dB, in seconds.
    pub const DECAY: usize = 0;
    /// The frequency above which the sound lies, in Hz.
    pub const COLOUR: usize = 1;
    /// How much of the sound is the six squares and not noise, from 0 to 1.
    pub const METAL: usize = 2;

    /// The controls, in the order in which [`tick`](Voice::tick) reads them.
    pub const TABLE: [Param; 3] = [
        Param::log("decay", "Decay", 0.02, 1.0, 0.05, Unit::Seconds),
        Param::log("colour", "Colour", 5_000.0, 12_000.0, 8_000.0, Unit::Hertz),
        Param::linear("metal", "Metal", 0.0, 1.0, 0.0, Unit::Percent),
    ];

    /// A silent hat. `rate` is the sample rate in Hz, and `number` the seed of its noise: give each voice its
    /// own.
    #[must_use]
    pub fn new(rate: u32, number: usize) -> Hat {
        let mut band = [Filter::new(rate), Filter::new(rate)];
        for stage in &mut band {
            stage.set_mode(FilterMode::High);
        }
        Hat {
            metal: [(); 6].map(|()| Oscillator::new(rate, Shape::Pulse)),
            hiss: Hiss::new(rate, number),
            band,
            top: top(rate),
            level: Envelope::new(rate),
            rate: rate_in_range(rate),
        }
    }
}

impl Voice for Hat {
    fn start(&mut self, _note: &Playing) {
        // A hit on a silent hat begins with every square at the start of its wave, so every such hit has the
        // same metal in it.
        if self.is_silent() {
            for square in &mut self.metal {
                square.reset();
            }
        }
        self.level.gate(true);
    }

    /// Nothing: nobody holds a drum, it dies away as it would.
    fn release(&mut self) {}

    fn tick(&mut self, note: &Playing, controls: &[f32]) -> [f32; 2] {
        let get = |n| control(&Hat::TABLE, controls, n);
        let (decay, metal) = (get(Hat::DECAY), get(Hat::METAL));
        self.level.set(RISE, decay, 0.0, decay);
        let colour = if self.rate < FULL_RATE_HZ {
            get(Hat::COLOUR) * (self.rate / FULL_RATE_HZ)
        } else {
            get(Hat::COLOUR)
        };
        // While Metal is 0 the squares stand still: nobody would hear them, and they are most of what a hat
        // costs. Turned up in the middle of a hit, they go on from where they stood.
        let squares: f32 = if metal > 0.0 {
            (self.metal.iter_mut().zip(METAL_HZ))
                .map(|(square, hz)| square.tick(hz))
                .sum()
        } else {
            0.0
        };
        // The square roots keep the whole as loud on the way from one to the other: the two have nothing in
        // common, so their powers add.
        let body = sqrtf(1.0 - metal) * self.hiss.tick() + sqrtf(metal) * METAL_GAIN * squares;
        let body = self.band.iter_mut().fold(body, |sound, stage| {
            stage.set(colour, core::f32::consts::FRAC_1_SQRT_2);
            stage.tick(sound)
        });
        let body = self.top.tick(body);
        let x = LEVEL * note.velocity * body * self.level.tick();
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
        for stage in &mut self.band {
            stage.reset();
        }
        self.top.reset();
    }

    fn reseed(&mut self, seed: u32) {
        self.reset();
        for square in &mut self.metal {
            square.reset();
        }
        self.hiss.reseed(seed);
    }
}
