//! Small audio processors over plain `f32` buffers. They need no audio device, thread, clock or file.
//!
//! - [`gain::Gain`], [`gain::Pan`] and [`gain::Balance`]: volume and position controls that glide.
//! - [`limiter::Limiter`]: a peak limiter with a guaranteed ceiling.
//! - [`meter`]: level, true-peak and loudness meters.
//! - [`analysis`]: where a recording sounds, and how strong it is over time.
//! - [`clip::Clip`]: a piece of a recording with its fades, for arrangers and editors.
//! - [`held::Held`]: keys under a hand, so that the shortest tap is still heard.
//! - [`join::Join`]: one sound joined to another at an exact frame, with no click.
//! - [`eq::Equalizer`]: filter bands in a row, with settings that glide.
//! - [`drive::Drive`]: the rounded clipping of a guitar pedal.
//! - [`stretch::Stretch`]: a recording slower or faster at its own pitch.
//! - [`compressor::Compressor`]: a compressor with a soft knee and a side-chain.
//! - [`reverb::Reverb`]: a stereo room whose decay time is given in milliseconds.
//! - [`delay::StereoDelay`]: an echo with feedback, damping and ping-pong, and [`delay::DelayLine`], the line under
//!   an effect whose delay moves.
//! - [`chorus::Chorus`]: one sound made to seem several.
//! - [`tremolo::Tremolo`]: the level goes down and up, or the sound swings from side to side.
//! - [`rack::Rack`]: up to sixteen effects in a row, changed while it plays with no click.
//! - [`filter::Filter`]: low, band and high pass with cutoff and resonance, which may be moved at every sample.
//! - [`lfo::Lfo`]: a slow wave that moves other things.
//! - [`resample::Resampler`]: streaming arbitrary-ratio multi-channel sample-rate conversion and varispeed.
//!
//! # Sample rates
//!
//! Whatever takes sound in and gives sound out checks its sample rate when it is made, and refuses one that is not
//! within 4,000 to 768,000 Hz with its own error: each effect here, the rack, and the instrument of the synth kit. The
//! parts that such a thing is built from, [`filter::Filter`] and [`lfo::Lfo`], trust the rate they are given. They
//! cannot fail, so that a voice may be made of them without a check on every part; a rate out of range they bring into
//! it, and are then out of tune. So check the rate once, where it comes in.
#![cfg_attr(not(feature = "std"), no_std)]
#![deny(unsafe_code)]
#![warn(missing_docs)]

extern crate alloc;
#[cfg(test)]
extern crate std;

pub mod analysis;
pub mod biquad;
pub mod chorus;
pub mod clip;
pub mod compressor;
pub mod delay;
pub mod drive;
pub mod eq;
pub mod filter;
pub mod gain;
pub mod held;
pub mod join;
pub mod lfo;
pub mod limiter;
pub mod math;
pub mod meter;
pub mod rack;
pub mod resample;
pub mod reverb;
pub mod sampler;
pub mod stretch;
pub mod synth;
pub mod tremolo;

/// Lowest supported sample rate across `cantrips`, in Hz.
pub(crate) const MIN_RATE: u32 = 4_000;
/// Highest supported sample rate across `cantrips`, in Hz.
pub(crate) const MAX_RATE: u32 = 768_000;

/// The sample rate a part works at that trusts its rate, as a number to calculate with: brought into 4 000 to
/// 768 000 Hz. The crate text says who checks it.
pub(crate) fn rate_in_range(rate: u32) -> f32 {
    rate.clamp(MIN_RATE, MAX_RATE) as f32
}

#[cfg(doctest)]
#[doc = include_str!("../../../README.md")]
struct Readme;
