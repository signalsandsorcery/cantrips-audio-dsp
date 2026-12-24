//! Small audio processors over plain `f32` buffers. They need no audio device, thread, clock or file.
//!
//! - [`gain::Gain`], [`gain::Pan`] and [`gain::Balance`]: volume and position controls that glide.
//! - [`limiter::Limiter`]: a peak limiter with a guaranteed ceiling.
//! - [`meter`]: level, true-peak and loudness meters.
//! - [`analysis`]: where a recording sounds, and how strong it is over time.
//! - [`clip::Clip`]: a piece of a recording with its fades, for arrangers and editors.
//! - [`join::Join`]: one sound joined to another at an exact frame, with no click.
//! - [`eq::Equalizer`]: filter bands in a row, with settings that glide.
//! - [`drive::Drive`]: the rounded clipping of a guitar pedal.
//! - [`stretch::Stretch`]: a recording slower or faster at its own pitch.
//! - [`compressor::Compressor`]: a compressor with a soft knee and a side-chain.
//! - [`reverb::Reverb`]: a stereo room whose decay time is given in milliseconds.
#![deny(unsafe_code)]
#![warn(missing_docs)]

pub mod analysis;
pub mod biquad;
pub mod clip;
pub mod compressor;
pub mod delay;
pub mod drive;
pub mod eq;
pub mod gain;
pub mod join;
pub mod limiter;
pub mod math;
pub mod meter;
pub mod reverb;
pub mod sampler;
pub mod stretch;
pub mod synth;

#[cfg(doctest)]
#[doc = include_str!("../../../README.md")]
struct Readme;
