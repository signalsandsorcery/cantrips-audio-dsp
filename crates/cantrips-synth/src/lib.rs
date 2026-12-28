//! A kit for building a synthesizer. **You write one voice. The kit makes it an instrument.**
//!
//! The parts each work alone, one sample at a time with `tick` or on a whole block with `process`. Both give
//! the same bits.
//!
//! - [`Oscillator`]: sine, triangle, saw and pulse, with clean high notes.
//! - [`Noise`]: white noise that repeats from its seed.
//! - [`Filter`]: low, band and high pass with cutoff and resonance. It may be moved at every sample. It is
//!   Cantrips' own, `cantrips::filter::Filter`, handed on under this name.
//! - [`Envelope`]: attack, decay, sustain, release.
//! - [`Lfo`]: a slow wave that moves other things. It is Cantrips' own too, `cantrips::lfo::Lfo`.
//! - [`Glide`]: a value that reaches its target in a set time.
//! - [`hz`] and [`ratio`]: from keys and semitones to frequencies.
//! - [`Click`]: the three sounds of a metronome, made once.
//!
//! Three voices are written already, each a drum: [`Kick`], [`Snare`] and [`Hat`]. And [`render`] plays one note
//! of any voice into a buffer before audio starts, for a sound that is then played from memory.
//!
//! The frame turns one [`Voice`], written by you, into an [`Instrument`]:
//!
//! - chords of up to 16 notes, or one voice with glide ([`Mode`]);
//! - when all voices are in use, a note is taken away without a click;
//! - notes start and end, and controls begin to change, on the exact frame;
//! - every control of your table ([`Param`]) moves smoothly to a new value;
//! - a limiter is always last.
//!
//! The instrument checks the sample rate, once: it refuses one that is not within 4 000 to 768 000 Hz. The parts
//! trust the rate they are given and cannot fail, so a voice is made of them without a check on every part. Used
//! alone with a rate out of range, a part brings it into range and is then out of tune.
//!
//! Nothing allocates, locks or waits after `new`. The output does not depend on the block size. A value from
//! outside that is not a number is ignored or becomes silence.
#![cfg_attr(not(feature = "std"), no_std)]
#![deny(unsafe_code)]
#![warn(missing_docs)]

extern crate alloc;
#[cfg(test)]
extern crate std;

mod click;
mod drum;
mod envelope;
mod glide;
mod hat;
mod instrument;
mod kick;
mod noise;
mod oscillator;
mod param;
mod pitch;
mod render;
mod snare;

pub use cantrips::filter::{Filter, FilterMode};
pub use cantrips::lfo::{Lfo, LfoShape};
pub use cantrips::sampler::NoteId;
pub use click::{Click, Stress};
pub use envelope::Envelope;
pub use glide::Glide;
pub use hat::Hat;
pub use instrument::{Instrument, InstrumentError, Mode, Playing, Voice};
pub use kick::Kick;
pub use noise::Noise;
pub use oscillator::{Oscillator, Shape};
pub use param::{Curve, Param, Params, Unit};
pub use pitch::{TuningTable, hz, ratio};
pub use render::{LONGEST, Note, render};
pub use snare::Snare;

/// The lowest and the highest sample rate. [`Instrument`] refuses others. The parts trust the rate they are given
/// and bring another into this range, so that they cannot fail.
pub(crate) const RATES: (u32, u32) = (4_000, 768_000);

/// The sample rate a part works at, as a number to calculate with.
pub(crate) fn rate_in_range(rate: u32) -> f32 {
    rate.clamp(RATES.0, RATES.1) as f32
}

#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
