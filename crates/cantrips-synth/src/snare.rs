//! A snare drum: the two tones of its skins, and the noise of the wires under it.
//!
//! # How
//!
//! G. Reid, "Synthesizing Drums: The Snare Drum", Sound On Sound, March 2002, and "Practical Snare Drum
//! Synthesis", Sound On Sound, April 2002, say what matters:
//!
//! - the two skins give the lowest way of swinging twice, at about 180 Hz and 330 Hz, and those two tones die
//!   "sometimes at more than twice the rate" of the rest;
//! - the wires are no tone. They act as a source of noise, and the classic drum machines make them from noise
//!   through a high pass with a contour of its own;
//! - the pitch of a snare hardly falls, so there is no drop here.
//!
//! So this drum is two sines, at **Tune** and at 330/180 of it, the upper one half as loud, and noise above
//! **Colour**. The noise dies by 60 dB in **Decay** and the two tones in half of that. **Wires** sets how much
//! of the whole is noise.
//!
//! The recipe and every number but those two frequencies are this crate's own. They are new and have not been
//! judged by ear yet.
//!
//! # Limits
//!
//! - Reid's full model has more partials than the two, and holes in the noise's spectrum. Neither is here.
//! - A harder hit is louder and no brighter. On a real snare it is brighter too.
//! - The noise differs from hit to hit, and with it the largest sample: at the defaults by up to 3 dB to
//!   either side of half of full level, which is the middle of many hits.
//! - The key does not change the drum. Its pitch is **Tune**.

use crate::drum::{Hiss, PEAK, RISE, control, top};
use crate::{Envelope, Filter, FilterMode, Oscillator, Param, Playing, Shape, Unit, Voice};

/// The upper tone against the lower one: Reid's 330 Hz over 180 Hz. And how loud it is against it.
const UPPER: f32 = 330.0 / 180.0;
const UPPER_LEVEL: f32 = 0.5;
/// The part of the decay in which the two tones die.
const SKIN: f32 = 0.5;
/// How loud the noise is against the tones.
const WIRE_GAIN: f32 = 1.0;
/// What brings the largest sample of the default drum to [`PEAK`].
const LEVEL: f32 = PEAK * 0.954_6;

/// A snare drum. The module text says how it is made.
///
/// ```
/// use cantrips_synth::{Note, Snare, render};
///
/// let mut snare = Snare::new(48_000, 0);
/// let controls = Snare::TABLE.map(|control| control.default);
/// let note = Note { key: 38.0, velocity: 0.8, held: 0.0, most: 2.0 };
/// let [left, _right] = render(&mut snare, 48_000, note, &controls);
/// assert!(left.len() < 24_000 && left.last() == Some(&0.0));
/// ```
#[derive(Clone, Debug)]
pub struct Snare {
    low: Oscillator,
    high: Oscillator,
    hiss: Hiss,
    band: Filter,
    top: Filter,
    skin: Envelope,
    wires: Envelope,
}

impl Snare {
    /// The lower tone of the skins, in Hz.
    pub const TUNE: usize = 0;
    /// How much of the sound is the wires' noise, from 0 to 1.
    pub const WIRES: usize = 1;
    /// The time in which the noise falls by 60 dB, in seconds. The tones take half of it.
    pub const DECAY: usize = 2;
    /// The frequency above which the noise lies, in Hz.
    pub const COLOUR: usize = 3;

    /// The controls, in the order in which [`tick`](Voice::tick) reads them.
    pub const TABLE: [Param; 4] = [
        Param::log("tune", "Tune", 120.0, 300.0, 180.0, Unit::Hertz),
        Param::linear("wires", "Wires", 0.0, 1.0, 0.6, Unit::Percent),
        Param::log("decay", "Decay", 0.05, 0.6, 0.2, Unit::Seconds),
        Param::log("colour", "Colour", 1_000.0, 8_000.0, 2_000.0, Unit::Hertz),
    ];

    /// A silent drum. `rate` is the sample rate in Hz, and `number` the seed of its noise: give each voice its
    /// own.
    #[must_use]
    pub fn new(rate: u32, number: usize) -> Snare {
        let mut band = Filter::new(rate);
        band.set_mode(FilterMode::High);
        Snare {
            low: Oscillator::new(rate, Shape::Sine),
            high: Oscillator::new(rate, Shape::Sine),
            hiss: Hiss::new(rate, number),
            band,
            top: top(rate),
            skin: Envelope::new(rate),
            wires: Envelope::new(rate),
        }
    }
}

impl Voice for Snare {
    fn start(&mut self, _note: &Playing) {
        // As for the bass drum: a hit on a silent drum begins on 0, one on a ringing drum goes on.
        if self.is_silent() {
            self.low.reset();
            self.high.reset();
        }
        self.skin.gate(true);
        self.wires.gate(true);
    }

    /// Nothing: nobody holds a drum, it dies away as it would.
    fn release(&mut self) {}

    fn tick(&mut self, note: &Playing, controls: &[f32]) -> [f32; 2] {
        let get = |n| control(&Snare::TABLE, controls, n);
        let (tune, wires, decay) = (get(Snare::TUNE), get(Snare::WIRES), get(Snare::DECAY));
        self.skin.set(RISE, SKIN * decay, 0.0, SKIN * decay);
        self.wires.set(RISE, decay, 0.0, decay);
        self.band.set(get(Snare::COLOUR), 1.0);
        let tones = self.low.tick(tune) + UPPER_LEVEL * self.high.tick(UPPER * tune);
        let skin = tones * self.skin.tick();
        let noise = self.top.tick(self.band.tick(self.hiss.tick())) * self.wires.tick();
        let x = LEVEL * note.velocity * ((1.0 - wires) * skin + WIRE_GAIN * wires * noise);
        [x, x]
    }

    fn level(&self) -> f32 {
        self.skin.level().max(self.wires.level())
    }

    fn is_silent(&self) -> bool {
        self.skin.level() == 0.0 && self.wires.level() == 0.0
    }

    fn reset(&mut self) {
        self.skin.reset();
        self.wires.reset();
        self.band.reset();
        self.top.reset();
    }

    fn reseed(&mut self, seed: u32) {
        self.reset();
        self.low.reset();
        self.high.reset();
        self.hiss.reseed(seed);
    }
}
