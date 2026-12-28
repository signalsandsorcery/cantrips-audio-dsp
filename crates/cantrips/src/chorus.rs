//! A chorus: one sound made to seem several, by copies of it whose delay moves.
//!
//! # How it works
//!
//! Each side has a delay line, and two copies of the sound are read from it. A slow sine moves the two in opposite
//! directions about their places:
//!
//! ```text
//! delay of copy 1 = 12 ms + depth * 4 ms * sine
//! delay of copy 2 = 17 ms - depth * 4 ms * sine
//! out             = (1 - mix) * in + mix * (copy 1 + copy 2) / 2
//! ```
//!
//! A copy whose delay grows sounds flat, and one whose delay shrinks sounds sharp, by as much as the delay changes per
//! second. So while one copy is flat the other is sharp, and together with the sound itself they are three players who
//! are never quite in tune. With `width` the sine of the right side runs up to a quarter of a cycle ahead of the left,
//! and the copies on the two sides are out of tune with each other too.
//!
//! The delays are seldom whole frames, so the line is read between its frames: see [`DelayLine`].
//!
//! # Where it comes from
//!
//! - J. O. Smith, "Physical Audio Signal Processing", "Chorus Effect"
//!   (<https://ccrma.stanford.edu/~jos/pasp/Chorus_Effect.html>): several interpolating taps on one delay line, each
//!   moving back and forth about the place it would have in a fixed tapped delay line, and each tap at its own place
//!   between left and right.
//! - The same book, "Time-Varying Delay-Line Reads"
//!   (<https://ccrma.stanford.edu/~jos/pasp/Time_Varying_Delay_Line_Reads.html>): the rate at which a delay grows is
//!   the part by which the frequency falls. From this: at `rate_hz` 0.8 and `depth` 0.5 a copy's delay changes by at
//!   most 2 pi * 0.8 * 0.002 = 1 % of a second per second, which is 17 cents sharp and flat.
//! - J. Dattorro, "Effect Design, Part 2: Delay-Line Modulation and Chorus", J. Audio Eng. Soc. 45 (10), 1997, on its
//!   first page (764): chorus and flanger are both the sum of a sound and a copy of it whose delay moves, and differ
//!   first of all in the shortest delay, which is less for the flanger. That is why the copies here never come nearer
//!   than 8 ms. Only that page was read for this module; the paper's own settings are not used.
//!
//! The two copies, their times and the ranges of the settings are this crate's own. They are new, and nobody has judged
//! them by ear.
//!
//! ```
//! use cantrips::chorus::{Chorus, ChorusConfig};
//!
//! let mut chorus = Chorus::new(48_000, ChorusConfig::DEFAULT).unwrap();
//! let (mut left, mut right) = ([0.25_f32; 256], [0.25_f32; 256]);
//! chorus.process(&mut left, &mut right).unwrap();
//! ```

use core::error::Error;
use core::fmt;

use crate::delay::DelayLine;
use crate::gain::{DEFAULT_GLIDE_MS, Glide};
use crate::lfo::{Lfo, LfoShape};

/// Where the two copies are when nothing moves them, in milliseconds behind the sound.
const PLACES_MS: [f32; 2] = [12.0, 17.0];
/// How far a copy moves to each side of its place at a depth of 1, in milliseconds.
const SWING_MS: f32 = 4.0;
/// How far ahead of the left the right side's sine is at a width of 1, in cycles.
const APART: f32 = 0.25;
/// The time depth and width take to reach a new setting. A copy's place moves with them, and a place that moves fast
/// is heard as a change of pitch.
const MOVE_MS: f32 = 50.0;
/// A louder input sample than this is held here, so that the sum of the frames around a place stays a number.
const LOUDEST: f32 = 1e9;

/// Settings of a [`Chorus`]. A value outside its range is moved to the nearest end, and NaN becomes the default.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChorusConfig {
    /// How often the copies move there and back in a second: 0.01 to 20 Hz.
    pub rate_hz: f32,
    /// How far they move: 0 (they stand still) to 1 (4 ms to each side). The further and the faster, the more out of
    /// tune.
    pub depth: f32,
    /// How differently the two sides move: 0 (alike) to 1 (the right a quarter of a cycle ahead).
    pub width: f32,
    /// How much of the output is the copies: 0 (none, the sound alone) to 1 (the copies alone).
    pub mix: f32,
}

impl ChorusConfig {
    /// A slow, wide chorus, half of it the sound itself.
    pub const DEFAULT: Self = Self {
        rate_hz: 0.8,
        depth: 0.5,
        width: 1.0,
        mix: 0.5,
    };

    fn into_range(self) -> Self {
        let held = |value: f32, default: f32, from: f32, to: f32| {
            if value.is_nan() {
                default
            } else {
                value.clamp(from, to)
            }
        };
        let d = Self::DEFAULT;
        Self {
            rate_hz: held(self.rate_hz, d.rate_hz, 0.01, 20.0),
            depth: held(self.depth, d.depth, 0.0, 1.0),
            width: held(self.width, d.width, 0.0, 1.0),
            mix: held(self.mix, d.mix, 0.0, 1.0),
        }
    }

    /// What glides: depth, width and mix.
    fn moving(&self) -> [f32; 3] {
        [self.depth, self.width, self.mix]
    }
}

impl Default for ChorusConfig {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// What can go wrong when creating or running a [`Chorus`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ChorusError {
    /// The sample rate is not within 4000 to 768000 Hz.
    SampleRate(u32),
    /// The two sides do not have the same length.
    UnevenLengths,
}

impl fmt::Display for ChorusError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SampleRate(rate) => {
                write!(f, "sample rate {rate} Hz is not within 4000 to 768000 Hz")
            }
            Self::UnevenLengths => write!(f, "the two sides do not have the same length"),
        }
    }
}

impl Error for ChorusError {}

/// A stereo chorus.
///
/// - **It adds no delay** to the sound itself: only the copies are late.
/// - **A tone comes out no louder than it went in.** The output is a mix of the sound and the mean of its copies.
///   Noise can come out up to a quarter higher, because the curve through four frames of noise can rise above them.
/// - **Settings glide.** Depth and width reach a new value in 50 ms and the mix in 10 ms; a new rate holds at once,
///   and the copies go on from where they are.
/// - **All its memory is asked for in [`new`](Self::new):** 21 ms of sound for each side.
#[derive(Debug, Clone)]
pub struct Chorus {
    sample_rate: u32,
    config: ChorusConfig,
    lines: [DelayLine; 2],
    lfo: Lfo,
    /// The copies' places and the swing at a depth of 1, in frames.
    places: [f32; 2],
    swing: f32,
    /// Depth, width and mix on their way to what was asked for, and where they are.
    glides: [Glide; 3],
    values: [f32; 3],
    gliding: bool,
}

impl Chorus {
    /// Creates a chorus for a sample rate in Hz. This is where all its memory is asked for.
    ///
    /// # Errors
    ///
    /// [`ChorusError::SampleRate`] for a rate that is not within 4000 to 768000 Hz.
    pub fn new(sample_rate: u32, config: ChorusConfig) -> Result<Self, ChorusError> {
        if !(crate::MIN_RATE..=crate::MAX_RATE).contains(&sample_rate) {
            return Err(ChorusError::SampleRate(sample_rate));
        }
        let config = config.into_range();
        let frames = |ms: f32| ms * sample_rate as f32 / 1_000.0;
        let longest = frames(PLACES_MS[1] + SWING_MS) as usize + 1;
        let values = config.moving();
        Ok(Self {
            sample_rate,
            config,
            lines: [DelayLine::new(longest), DelayLine::new(longest)],
            lfo: Lfo::new(sample_rate, LfoShape::Sine),
            places: PLACES_MS.map(frames),
            swing: frames(SWING_MS),
            glides: glides(sample_rate, values),
            values,
            // A glide holds a new value at once until it has made its first step. The first frame makes that step.
            gliding: true,
        })
    }

    /// The settings in use, each within its range.
    #[must_use]
    pub fn config(&self) -> ChorusConfig {
        self.config
    }

    /// Changes the settings. The copies go on from where they are.
    pub fn set_config(&mut self, config: ChorusConfig) {
        self.config = config.into_range();
        for (glide, value) in self.glides.iter_mut().zip(self.config.moving()) {
            glide.set(value);
        }
        self.gliding = true;
    }

    /// Processes both sides in place. NaN and infinity count as silence.
    ///
    /// # Errors
    ///
    /// [`ChorusError::UnevenLengths`] if the two sides differ in length. Nothing has changed then.
    pub fn process(&mut self, left: &mut [f32], right: &mut [f32]) -> Result<(), ChorusError> {
        if left.len() != right.len() {
            return Err(ChorusError::UnevenLengths);
        }
        for (left, right) in left.iter_mut().zip(right) {
            (*left, *right) = self.frame(*left, *right);
        }
        Ok(())
    }

    /// Forgets the sound in it and starts the movement again. The settings stay, and a move in progress is completed.
    pub fn reset(&mut self) {
        self.lines.iter_mut().for_each(DelayLine::reset);
        self.lfo.reset();
        self.values = self.config.moving();
        self.glides = glides(self.sample_rate, self.values);
        self.gliding = true;
    }

    fn frame(&mut self, left: f32, right: f32) -> (f32, f32) {
        if self.gliding {
            self.values = self.glides.each_mut().map(Glide::step);
            self.gliding = self.glides.iter().any(Glide::is_moving);
        }
        let [depth, width, mix] = self.values;
        // The sine of each side: the right one up to a quarter of a cycle ahead.
        let place = self.lfo.phase();
        let sines = [
            self.lfo.tick(self.config.rate_hz),
            LfoShape::Sine.at(place + APART * width),
        ];
        let moved = self.swing * depth;
        let mut sides = [left, right].map(|sample| {
            if sample.is_finite() {
                sample.clamp(-LOUDEST, LOUDEST)
            } else {
                0.0
            }
        });
        for ((sample, line), sine) in sides.iter_mut().zip(&mut self.lines).zip(sines) {
            line.push(*sample);
            let copies =
                line.read(self.places[0] + moved * sine) + line.read(self.places[1] - moved * sine);
            *sample += mix * (0.5 * copies - *sample);
        }
        (sides[0], sides[1])
    }
}

/// Glides that start at `values`: depth, width and mix.
fn glides(sample_rate: u32, values: [f32; 3]) -> [Glide; 3] {
    let [depth, width, mix] = values;
    [
        Glide::new(sample_rate, MOVE_MS, depth),
        Glide::new(sample_rate, MOVE_MS, width),
        Glide::new(sample_rate, DEFAULT_GLIDE_MS, mix),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::*;
    use std::println;

    use core::f64::consts::TAU;

    /// Noise between -1 and 1, made with whole numbers.
    fn noise(seed: &mut u64) -> f32 {
        *seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (*seed >> 40) as f32 / 8_388_608.0 - 1.0
    }

    fn noises(seed: u64, frames: usize) -> Vec<f32> {
        let mut seed = seed;
        (0..frames).map(|_| noise(&mut seed)).collect()
    }

    fn settings(rate_hz: f32, depth: f32, width: f32, mix: f32) -> ChorusConfig {
        ChorusConfig {
            rate_hz,
            depth,
            width,
            mix,
        }
    }

    fn chorus(config: ChorusConfig) -> Chorus {
        Chorus::new(48_000, config).unwrap()
    }

    /// Both sides after a chorus that gets them in blocks of `block` frames.
    fn played(chorus: &mut Chorus, left: &[f32], right: &[f32], block: usize) -> [Vec<f32>; 2] {
        let (mut left, mut right) = (left.to_vec(), right.to_vec());
        for (l, r) in left.chunks_mut(block).zip(right.chunks_mut(block)) {
            chorus.process(l, r).unwrap();
        }
        [left, right]
    }

    fn bits(sides: &[Vec<f32>; 2]) -> Vec<u32> {
        sides.iter().flatten().map(|x| x.to_bits()).collect()
    }

    fn peak(samples: &[f32]) -> f32 {
        samples.iter().fold(0.0, |most, x| most.max(x.abs()))
    }

    #[test]
    fn the_copies_are_where_the_text_says_at_every_frame() {
        // A tone on the left and the same tone a quarter of a wave on, on the right. The copies alone are heard, and
        // compared with the tone worked out for the place each copy should be at.
        for rate in [8_000u32, 44_100, 48_000, 192_000] {
            for (speed, depth, width) in
                [(1.0f32, 1.0f32, 0.0f32), (3.3, 0.5, 1.0), (0.2, 0.0, 0.7)]
            {
                let mut chorus = Chorus::new(rate, settings(speed, depth, width, 1.0)).unwrap();
                let mut lfo = Lfo::new(rate, LfoShape::Sine);
                let per_ms = f64::from(rate) / 1_000.0;
                let tone = |side: usize, at: f64| (TAU * (at / 48.0 + 0.25 * side as f64)).sin();
                let mut worst = 0.0f64;
                for n in 0..2 * rate as usize {
                    let place = lfo.phase();
                    let sines = [lfo.tick(speed), LfoShape::Sine.at(place + 0.25 * width)];
                    let (mut left, mut right) =
                        ([tone(0, n as f64) as f32], [tone(1, n as f64) as f32]);
                    chorus.process(&mut left, &mut right).unwrap();
                    if n < rate as usize / 10 {
                        continue; // the line is still filling
                    }
                    for (side, (is, sine)) in [left[0], right[0]].into_iter().zip(sines).enumerate()
                    {
                        let moved = 4.0 * per_ms * f64::from(depth) * f64::from(sine);
                        let copy = |frames: f64| tone(side, n as f64 - frames);
                        let wanted =
                            0.5 * (copy(12.0 * per_ms + moved) + copy(17.0 * per_ms - moved));
                        worst = worst.max((f64::from(is) - wanted).abs());
                    }
                }
                println!("{rate} Hz, depth {depth}, width {width}: off by {worst:.7}");
                assert!(worst < 1e-4, "{rate} {speed} {depth} {width}: {worst}");
            }
        }
    }

    #[test]
    fn without_mix_the_sound_passes_as_it_is() {
        let (left, right) = (noises(1, 20_000), noises(2, 20_000));
        let mut chorus = chorus(settings(5.0, 1.0, 1.0, 0.0));
        let out = played(&mut chorus, &left, &right, 128);
        assert_eq!(bits(&out), bits(&[left, right]));
    }

    #[test]
    fn width_makes_the_two_sides_differ() {
        let sound = noises(3, 30_000);
        let alike = played(
            &mut chorus(settings(2.0, 1.0, 0.0, 0.5)),
            &sound,
            &sound,
            128,
        );
        assert_eq!(alike[0], alike[1]);
        let wide = played(
            &mut chorus(settings(2.0, 1.0, 1.0, 0.5)),
            &sound,
            &sound,
            128,
        );
        let apart = wide[0].iter().zip(&wide[1]).map(|(l, r)| (l - r).abs());
        assert!(apart.fold(0.0, f32::max) > 0.2);
        // The left side does not know of the width.
        assert_eq!(wide[0], alike[0]);
        // Without depth nothing moves, and there is nothing to be wide with.
        let still = played(
            &mut chorus(settings(2.0, 0.0, 1.0, 0.5)),
            &sound,
            &sound,
            128,
        );
        assert_eq!(still[0], still[1]);
    }

    #[test]
    fn it_is_not_louder_than_what_comes_in() {
        // A tone keeps under its own peak. Noise may come out a quarter higher at most: the curve through four frames
        // of noise can rise above them.
        let tone: Vec<f32> = (0..48_000)
            .map(|n| (TAU * n as f64 * 440.0 / 48_000.0).sin() as f32)
            .collect();
        let noise = noises(4, 48_000);
        for mix in [0.0, 0.3, 0.5, 1.0] {
            let config = settings(7.0, 1.0, 1.0, mix);
            let out = played(&mut chorus(config), &tone, &tone, 64);
            assert!(peak(&out[0]) <= 1.001 && peak(&out[1]) <= 1.001, "{mix}");
            let out = played(&mut chorus(config), &noise, &noise, 64);
            assert!(peak(&out[0]) <= 1.25 && peak(&out[1]) <= 1.25, "{mix}");
        }
    }

    /// The largest step between two samples in `samples`.
    fn step(samples: &[f32]) -> f32 {
        samples
            .windows(2)
            .fold(0.0, |most, w| most.max((w[1] - w[0]).abs()))
    }

    #[test]
    fn a_turned_knob_makes_no_jump() {
        let tone: Vec<f32> = (0..96_000)
            .map(|n| 0.5 * (TAU * n as f64 * 220.0 / 48_000.0).sin() as f32)
            .collect();
        let (from, to) = (settings(0.5, 0.0, 0.0, 0.2), settings(6.0, 1.0, 1.0, 0.9));
        for (from, to) in [(from, to), (to, from)] {
            let mut chorus = chorus(from);
            let mut out = played(&mut chorus, &tone[..24_000], &tone[..24_000], 128);
            chorus.set_config(to);
            let after = played(&mut chorus, &tone[24_000..], &tone[24_000..], 128);
            for (side, more) in out.iter_mut().zip(after) {
                side.extend(more);
                // The sound's own steps, before the change and when the new settings have settled.
                let own = step(&side[12_000..24_000]).max(step(&side[48_000..]));
                let around = step(&side[23_990..48_000]);
                println!("around the change {around:.5}, the sound's own {own:.5}");
                assert!(around < 2.0 * own, "{around} against {own}");
            }
        }
    }

    #[test]
    fn the_block_size_changes_no_bit() {
        let (left, right) = (noises(5, 9_000), noises(6, 9_000));
        let whole = played(&mut chorus(ChorusConfig::DEFAULT), &left, &right, 9_000);
        for block in [1, 7, 128, 1_000] {
            let mut chorus = chorus(ChorusConfig::DEFAULT);
            assert_eq!(
                bits(&played(&mut chorus, &left, &right, block)),
                bits(&whole)
            );
        }
    }

    #[test]
    fn after_a_reset_it_is_a_new_one() {
        let (left, right) = (noises(7, 6_000), noises(8, 6_000));
        let to = settings(3.0, 0.9, 0.4, 0.8);
        let mut used = chorus(ChorusConfig::DEFAULT);
        played(&mut used, &left, &right, 128);
        used.set_config(to);
        played(&mut used, &left[..100], &right[..100], 128);
        used.reset();
        assert_eq!(used.config(), to);
        let again = played(&mut used, &left, &right, 128);
        assert_eq!(
            bits(&again),
            bits(&played(&mut chorus(to), &left, &right, 128))
        );
    }

    #[test]
    fn what_cannot_be_is_refused_or_brought_into_range() {
        for rate in [0, 3_999, 768_001, u32::MAX] {
            let refused = Chorus::new(rate, ChorusConfig::DEFAULT).err();
            assert_eq!(refused, Some(ChorusError::SampleRate(rate)));
        }
        assert!(Chorus::new(4_000, ChorusConfig::DEFAULT).is_ok());
        assert!(Chorus::new(768_000, ChorusConfig::DEFAULT).is_ok());

        let nan = f32::NAN;
        let mut chorus = chorus(settings(nan, nan, nan, nan));
        assert_eq!(chorus.config(), ChorusConfig::DEFAULT);
        chorus.set_config(settings(-1.0, 9.0, -0.5, f32::INFINITY));
        assert_eq!(chorus.config(), settings(0.01, 1.0, 0.0, 1.0));
        chorus.set_config(settings(1e9, -9.0, 7.0, f32::NEG_INFINITY));
        assert_eq!(chorus.config(), settings(20.0, 0.0, 1.0, 0.0));

        // Two sides of different lengths: an error, and nothing has changed.
        let (mut left, mut right) = ([0.5f32; 8], [0.5f32; 7]);
        assert_eq!(
            chorus.process(&mut left, &mut right),
            Err(ChorusError::UnevenLengths)
        );
        assert_eq!((left, right), ([0.5; 8], [0.5; 7]));
        assert_eq!(
            ChorusError::UnevenLengths.to_string(),
            "the two sides do not have the same length"
        );
    }

    #[test]
    fn what_is_no_number_does_not_get_through() {
        let mut chorus = chorus(settings(9.0, 1.0, 1.0, 0.7));
        let bad = [
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::MAX,
            f32::MIN,
            1e30,
        ];
        let mut seed = 9;
        for n in 0..20_000 {
            let (mut left, mut right) = ([noise(&mut seed)], [bad[n % bad.len()]]);
            if n.is_multiple_of(7) {
                left[0] = bad[n % 5];
            }
            chorus.process(&mut left, &mut right).unwrap();
            assert!(left[0].is_finite() && right[0].is_finite(), "frame {n}");
        }
        // The largest number there is on every frame: the sum of the frames around a place must still be a number.
        let mut largest = ([f32::MAX; 1_500], [f32::MIN; 1_500]);
        chorus.process(&mut largest.0, &mut largest.1).unwrap();
        assert!(largest.0.iter().chain(&largest.1).all(|x| x.is_finite()));
        // And when the bad sound has left the line, nothing of it is left.
        let mut silence = ([0.0f32; 2_000], [0.0f32; 2_000]);
        chorus.process(&mut silence.0, &mut silence.1).unwrap();
        assert_eq!(silence.0[1_100..], [0.0; 900]);
        assert_eq!(silence.1[1_100..], [0.0; 900]);
    }
}
