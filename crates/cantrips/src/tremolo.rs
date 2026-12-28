//! A tremolo: the level of a sound goes down and up again, several times a second.
//!
//! # How it works
//!
//! A slow wave from -1 to 1 moves the level of each side between full and `1 - depth`:
//!
//! ```text
//! level = 1 - depth * (1 - wave) / 2
//! out   = in * level
//! ```
//!
//! With `pan` the wave of the right side runs up to half a cycle ahead of the left. At 1 one side is at its top while
//! the other is at its bottom, and the sound swings from side to side.
//!
//! The level never changes by more than a full swing in 2 ms. A sine and a triangle are slower than that at every
//! rate here, so they are followed exactly. A square is not: its edges become slopes of 2 ms, and so it chops the
//! sound without a click. The same holds a knob that is turned, or a shape that is changed, while it plays.
//!
//! # Where it comes from
//!
//! Tremolo is amplitude modulation at a few Hz: J. O. Smith, "Physical Audio Signal Processing", "Vibrato
//! Simulation" (<https://ccrma.stanford.edu/~jos/pasp/Vibrato_Simulation.html>) names it so, as what goes with a
//! vibrato. The formula above, the 2 ms and the ranges of the settings are this crate's own. They are new, and nobody
//! has judged them by ear.
//!
//! ```
//! use cantrips::lfo::LfoShape;
//! use cantrips::tremolo::{Tremolo, TremoloConfig};
//!
//! let config = TremoloConfig { rate_hz: 6.0, shape: LfoShape::Triangle, ..TremoloConfig::DEFAULT };
//! let mut tremolo = Tremolo::new(48_000, config).unwrap();
//! let (mut left, mut right) = ([0.25_f32; 256], [0.25_f32; 256]);
//! tremolo.process(&mut left, &mut right).unwrap();
//! ```

use core::error::Error;
use core::fmt;

use crate::lfo::{Lfo, LfoShape};

/// The shortest time in which the level goes all the way from full to nothing, in milliseconds.
const EDGE_MS: f32 = 2.0;
/// How far ahead of the left the right side's wave is at a pan of 1, in cycles.
const APART: f32 = 0.5;

/// Settings of a [`Tremolo`]. A value outside its range is moved to the nearest end, and NaN becomes the default.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TremoloConfig {
    /// How often the level goes down and up in a second: 0.01 to 20 Hz.
    pub rate_hz: f32,
    /// How far down it goes: 0 (not at all) to 1 (to silence).
    pub depth: f32,
    /// How it moves: a sine is smooth, a triangle goes in straight lines, a square chops.
    pub shape: LfoShape,
    /// How differently the two sides move: 0 (together) to 1 (in turn, so the sound swings from side to side).
    pub pan: f32,
}

impl TremoloConfig {
    /// A smooth tremolo five times a second, down to half the level, both sides together.
    pub const DEFAULT: Self = Self {
        rate_hz: 5.0,
        depth: 0.5,
        shape: LfoShape::Sine,
        pan: 0.0,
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
            shape: self.shape,
            pan: held(self.pan, d.pan, 0.0, 1.0),
        }
    }
}

impl Default for TremoloConfig {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// What can go wrong when creating or running a [`Tremolo`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum TremoloError {
    /// The sample rate is not within 4000 to 768000 Hz.
    SampleRate(u32),
    /// The two sides do not have the same length.
    UnevenLengths,
}

impl fmt::Display for TremoloError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SampleRate(rate) => {
                write!(f, "sample rate {rate} Hz is not within 4000 to 768000 Hz")
            }
            Self::UnevenLengths => write!(f, "the two sides do not have the same length"),
        }
    }
}

impl Error for TremoloError {}

/// A stereo tremolo.
///
/// - **It is never louder than what comes in:** the level is between 0 and 1.
/// - **With a depth of 0 the sound passes as it is,** bit for bit.
/// - **No setting clicks.** Whatever changes, the level takes 2 ms for a full swing. A new rate holds at once, and
///   the wave goes on from where it is.
/// - **It needs no memory** beyond itself, and adds no delay.
#[derive(Debug, Clone)]
pub struct Tremolo {
    config: TremoloConfig,
    lfo: Lfo,
    /// The level of each side at the last frame.
    levels: [f32; 2],
    /// The most a level changes from one frame to the next.
    most: f32,
    /// A frame was processed since the start or the last reset: until then the level is where the wave is, at once.
    started: bool,
}

impl Tremolo {
    /// Creates a tremolo for a sample rate in Hz.
    ///
    /// # Errors
    ///
    /// [`TremoloError::SampleRate`] for a rate that is not within 4000 to 768000 Hz.
    pub fn new(sample_rate: u32, config: TremoloConfig) -> Result<Self, TremoloError> {
        if !(crate::MIN_RATE..=crate::MAX_RATE).contains(&sample_rate) {
            return Err(TremoloError::SampleRate(sample_rate));
        }
        let config = config.into_range();
        Ok(Self {
            config,
            lfo: Lfo::new(sample_rate, config.shape),
            levels: [1.0; 2],
            most: 1_000.0 / (EDGE_MS * sample_rate as f32),
            started: false,
        })
    }

    /// The settings in use, each within its range.
    #[must_use]
    pub fn config(&self) -> TremoloConfig {
        self.config
    }

    /// Changes the settings. The wave goes on from where it is.
    pub fn set_config(&mut self, config: TremoloConfig) {
        self.config = config.into_range();
        self.lfo.set_shape(self.config.shape);
    }

    /// Processes both sides in place. NaN and infinity count as silence.
    ///
    /// # Errors
    ///
    /// [`TremoloError::UnevenLengths`] if the two sides differ in length. Nothing has changed then.
    pub fn process(&mut self, left: &mut [f32], right: &mut [f32]) -> Result<(), TremoloError> {
        if left.len() != right.len() {
            return Err(TremoloError::UnevenLengths);
        }
        for (left, right) in left.iter_mut().zip(right) {
            (*left, *right) = self.frame(*left, *right);
        }
        Ok(())
    }

    /// Starts the wave again from the beginning of its cycle. The settings stay.
    pub fn reset(&mut self) {
        self.lfo.reset();
        self.started = false;
    }

    fn frame(&mut self, left: f32, right: f32) -> (f32, f32) {
        let TremoloConfig {
            rate_hz,
            depth,
            shape,
            pan,
        } = self.config;
        // The wave of each side: the right one up to half a cycle ahead.
        let place = self.lfo.phase();
        let waves = [self.lfo.tick(rate_hz), shape.at(place + APART * pan)];
        let mut sides = [left, right];
        for ((sample, level), wave) in sides.iter_mut().zip(&mut self.levels).zip(waves) {
            let wanted = (1.0 - depth * 0.5 * (1.0 - wave)).clamp(0.0, 1.0);
            // Towards where the wave is, by no more than a frame's share of the 2 ms, and never past it.
            *level = if !self.started {
                wanted
            } else if wanted > *level {
                (*level + self.most).min(wanted)
            } else {
                (*level - self.most).max(wanted)
            };
            *sample = if sample.is_finite() {
                *sample * *level
            } else {
                0.0
            };
        }
        self.started = true;
        (sides[0], sides[1])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::*;
    use std::{println, vec};

    const SHAPES: [LfoShape; 3] = [LfoShape::Sine, LfoShape::Triangle, LfoShape::Square];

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

    fn settings(rate_hz: f32, depth: f32, shape: LfoShape, pan: f32) -> TremoloConfig {
        TremoloConfig {
            rate_hz,
            depth,
            shape,
            pan,
        }
    }

    fn tremolo(config: TremoloConfig) -> Tremolo {
        Tremolo::new(48_000, config).unwrap()
    }

    /// Both sides after a tremolo that gets them in blocks of `block` frames.
    fn played(tremolo: &mut Tremolo, left: &[f32], right: &[f32], block: usize) -> [Vec<f32>; 2] {
        let (mut left, mut right) = (left.to_vec(), right.to_vec());
        for (l, r) in left.chunks_mut(block).zip(right.chunks_mut(block)) {
            tremolo.process(l, r).unwrap();
        }
        [left, right]
    }

    /// The level of both sides over `frames` frames: what a steady 1 comes out as.
    fn levels(tremolo: &mut Tremolo, frames: usize) -> [Vec<f32>; 2] {
        let ones = vec![1.0; frames];
        played(tremolo, &ones, &ones, 128)
    }

    fn bits(sides: &[Vec<f32>; 2]) -> Vec<u32> {
        sides.iter().flatten().map(|x| x.to_bits()).collect()
    }

    /// The largest step between two samples.
    fn step(samples: &[f32]) -> f32 {
        samples
            .windows(2)
            .fold(0.0, |most, w| most.max((w[1] - w[0]).abs()))
    }

    #[test]
    fn without_depth_the_sound_passes_as_it_is() {
        let (left, right) = (noises(1, 20_000), noises(2, 20_000));
        for shape in SHAPES {
            let mut tremolo = tremolo(settings(7.0, 0.0, shape, 1.0));
            let out = played(&mut tremolo, &left, &right, 128);
            assert_eq!(bits(&out), bits(&[left.clone(), right.clone()]));
        }
    }

    #[test]
    fn the_level_is_the_formula_of_the_text_at_every_frame() {
        // A sine and a triangle are slow enough to be followed exactly, at every rate and at any sample rate.
        for rate in [8_000u32, 44_100, 192_000] {
            for shape in [LfoShape::Sine, LfoShape::Triangle] {
                for (speed, depth, pan) in
                    [(5.0f32, 0.6f32, 0.0f32), (20.0, 1.0, 1.0), (0.3, 0.25, 0.4)]
                {
                    let mut tremolo =
                        Tremolo::new(rate, settings(speed, depth, shape, pan)).unwrap();
                    let mut lfo = Lfo::new(rate, shape);
                    for n in 0..rate as usize {
                        let place = lfo.phase();
                        let waves = [lfo.tick(speed), shape.at(place + 0.5 * pan)];
                        let (mut left, mut right) = ([1.0f32], [1.0f32]);
                        tremolo.process(&mut left, &mut right).unwrap();
                        for (is, wave) in [left[0], right[0]].into_iter().zip(waves) {
                            let wanted = (1.0 - depth * 0.5 * (1.0 - wave)).clamp(0.0, 1.0);
                            assert_eq!(
                                is.to_bits(),
                                wanted.to_bits(),
                                "{rate} {shape:?} frame {n}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn it_goes_from_full_level_down_to_what_depth_says() {
        for shape in SHAPES {
            for depth in [0.0f32, 0.3, 1.0] {
                // A second and a tenth: five whole cycles, and the sixth does not begin.
                let [left, right] = levels(&mut tremolo(settings(5.0, depth, shape, 0.0)), 52_800);
                assert_eq!(left, right, "both sides together");
                let top = left.iter().fold(0.0f32, |most, x| most.max(*x));
                let bottom = left.iter().fold(1.0f32, |least, x| least.min(*x));
                // A triangle's corner can lie between two frames: a frame is 0.0002 of the way at most.
                assert!((top - 1.0).abs() < 1e-4, "{shape:?} {depth}: top {top}");
                assert!(
                    (bottom - (1.0 - depth)).abs() < 1e-4,
                    "{shape:?} {depth}: bottom {bottom}"
                );
                // Five times a second: after its start it rises through the middle five times.
                let middle = 1.0 - 0.5 * depth;
                let rises = left[100..]
                    .windows(2)
                    .filter(|w| w[0] <= middle && w[1] > middle);
                assert_eq!(
                    rises.count(),
                    if depth == 0.0 { 0 } else { 5 },
                    "{shape:?} {depth}"
                );
            }
        }
    }

    #[test]
    fn with_pan_what_one_side_loses_the_other_has() {
        for shape in SHAPES {
            let [left, right] = levels(&mut tremolo(settings(4.0, 0.8, shape, 1.0)), 48_000);
            // Not on a square's slopes, where both sides are on their way.
            let sums = left.iter().zip(&right).map(|(l, r)| l + r);
            let off = sums.filter(|sum| (sum - 1.2).abs() > 1e-5).count();
            assert!(
                off <= if shape == LfoShape::Square { 800 } else { 0 },
                "{shape:?}: {off}"
            );
            let apart = left.iter().zip(&right).map(|(l, r)| (l - r).abs());
            assert!(apart.fold(0.0, f32::max) > 0.79, "{shape:?}");
        }
    }

    #[test]
    fn a_square_chops_with_slopes_of_two_milliseconds() {
        // Ten times a second for 47,000 frames: 19 edges, the last of them whole.
        let [left, right] = levels(
            &mut tremolo(settings(10.0, 1.0, LfoShape::Square, 1.0)),
            47_000,
        );
        // It starts where the wave is: the left side up, the right side down.
        assert_eq!((left[0], right[0]), (1.0, 0.0));
        for side in [&left, &right] {
            // 2 ms are 96 frames at 48 kHz: 96 steps, with 95 frames between the two ends, or one more where the
            // last step falls short by a rounding.
            let most = step(side);
            assert!((most - 1.0 / 96.0).abs() < 1e-6, "{most}");
            let on_the_way = side.iter().filter(|x| **x != 0.0 && **x != 1.0).count();
            assert!((19 * 95..=19 * 96).contains(&on_the_way), "{on_the_way}");
            assert!(side.iter().all(|x| (0.0..=1.0).contains(x)));
            assert!(side.contains(&0.0) && side.contains(&1.0));
        }
    }

    #[test]
    fn whatever_is_turned_the_level_never_jumps() {
        let mut tremolo = tremolo(TremoloConfig::DEFAULT);
        let (mut seed, mut all) = (3u64, Vec::new());
        for _ in 0..2_000 {
            let mut pick = || 0.5 + 0.5 * noise(&mut seed);
            let shape = SHAPES[(pick() * 2.999) as usize];
            tremolo.set_config(settings(20.0 * pick(), pick(), shape, pick()));
            let [left, right] = levels(&mut tremolo, 37);
            all.push((left, right));
        }
        let left: Vec<f32> = all.iter().flat_map(|(l, _)| l.iter().copied()).collect();
        let right: Vec<f32> = all.iter().flat_map(|(_, r)| r.iter().copied()).collect();
        for side in [left, right] {
            let most = step(&side);
            println!("the largest step of the level: {most:.6}");
            assert!(most <= 1.0 / 96.0 + 1e-6, "{most}");
            assert!(most > 0.01, "something did move");
            assert!(side.iter().all(|x| (0.0..=1.0).contains(x)));
        }
    }

    #[test]
    fn it_is_never_louder_than_what_comes_in() {
        let (left, right) = (noises(4, 30_000), noises(5, 30_000));
        for shape in SHAPES {
            let out = played(
                &mut tremolo(settings(13.0, 0.9, shape, 0.6)),
                &left,
                &right,
                64,
            );
            for (out, sound) in out.iter().zip([&left, &right]) {
                assert!(out.iter().zip(sound).all(|(o, i)| o.abs() <= i.abs()));
            }
        }
    }

    #[test]
    fn the_block_size_changes_no_bit() {
        let (left, right) = (noises(6, 9_000), noises(7, 9_000));
        let config = settings(11.0, 1.0, LfoShape::Square, 0.7);
        let whole = played(&mut tremolo(config), &left, &right, 9_000);
        for block in [1, 7, 128, 1_000] {
            assert_eq!(
                bits(&played(&mut tremolo(config), &left, &right, block)),
                bits(&whole)
            );
        }
    }

    #[test]
    fn after_a_reset_it_is_a_new_one() {
        let (left, right) = (noises(8, 6_000), noises(9, 6_000));
        let to = settings(9.0, 1.0, LfoShape::Square, 1.0);
        let mut used = tremolo(TremoloConfig::DEFAULT);
        played(&mut used, &left, &right, 128);
        used.set_config(to);
        played(&mut used, &left[..100], &right[..100], 128);
        used.reset();
        assert_eq!(used.config(), to);
        let again = played(&mut used, &left, &right, 128);
        assert_eq!(
            bits(&again),
            bits(&played(&mut tremolo(to), &left, &right, 128))
        );
    }

    #[test]
    fn what_cannot_be_is_refused_or_brought_into_range() {
        for rate in [0, 3_999, 768_001, u32::MAX] {
            let refused = Tremolo::new(rate, TremoloConfig::DEFAULT).err();
            assert_eq!(refused, Some(TremoloError::SampleRate(rate)));
        }
        assert!(Tremolo::new(4_000, TremoloConfig::DEFAULT).is_ok());
        assert!(Tremolo::new(768_000, TremoloConfig::DEFAULT).is_ok());

        let nan = f32::NAN;
        let mut tremolo = tremolo(settings(nan, nan, LfoShape::Square, nan));
        let square = |rate_hz, depth, pan| settings(rate_hz, depth, LfoShape::Square, pan);
        assert_eq!(tremolo.config(), square(5.0, 0.5, 0.0));
        tremolo.set_config(square(-1.0, 9.0, f32::INFINITY));
        assert_eq!(tremolo.config(), square(0.01, 1.0, 1.0));
        tremolo.set_config(square(1e9, -9.0, f32::NEG_INFINITY));
        assert_eq!(tremolo.config(), square(20.0, 0.0, 0.0));

        // Two sides of different lengths: an error, and nothing has changed.
        let (mut left, mut right) = ([0.5f32; 8], [0.5f32; 7]);
        assert_eq!(
            tremolo.process(&mut left, &mut right),
            Err(TremoloError::UnevenLengths)
        );
        assert_eq!((left, right), ([0.5; 8], [0.5; 7]));
        assert_eq!(
            TremoloError::SampleRate(7).to_string(),
            "sample rate 7 Hz is not within 4000 to 768000 Hz"
        );

        // What is no number is silence, and does not disturb the level.
        let mut tremolo = self::tremolo(TremoloConfig::DEFAULT);
        let (mut left, mut right) = (
            [f32::NAN, f32::INFINITY, 0.5, f32::MAX],
            [f32::NEG_INFINITY, 0.5, f32::NAN, f32::MIN],
        );
        tremolo.process(&mut left, &mut right).unwrap();
        assert_eq!(left[..2], [0.0, 0.0]);
        assert_eq!((right[0], right[2]), (0.0, 0.0));
        assert!(left.iter().chain(&right).all(|x| x.is_finite()));
        assert!(left[2] > 0.25 && right[1] > 0.25);
    }
}
