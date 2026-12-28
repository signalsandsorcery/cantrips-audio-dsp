//! A room: a stereo reverb made of eight echoes that feed each other.
//!
//! The structure is a feedback delay network, after Jot and Chaigne, "Digital Delay Networks for Designing Artificial
//! Reverberators" (AES Convention 90, 1991), with a Householder matrix chosen here. The all-pass filters before it are
//! after Schroeder, "Natural Sounding Artificial Reverberation" (JAES 10, 1962). The lengths, amounts and levels are this
//! crate's own, and so is the code.
//!
//! ```
//! use cantrips::reverb::{Reverb, ReverbConfig};
//!
//! let config = ReverbConfig { decay_ms: 1_800.0, mix: 1.0, ..ReverbConfig::DEFAULT };
//! let mut room = Reverb::new(48_000, config).unwrap();
//! let (mut left, mut right) = ([0.0_f32; 256], [0.0_f32; 256]);
//! left[0] = 1.0;
//! room.process(&mut left, &mut right).unwrap();
//! ```

use alloc::vec;
use alloc::vec::Vec;
use core::error::Error;
use core::fmt;

use crate::delay::{DelayConfig, StereoDelay};
use crate::gain::{DEFAULT_GLIDE_MS, Glide};
use crate::math::{pow, sqrt};

/// The echoes. An even one hears the left side and an odd one the right side.
const LINES: usize = 8;
/// Their lengths in seconds, from which [`lines`] makes whole frames that share no factor.
const SECONDS: [f64; LINES] = [
    0.029_77, 0.033_31, 0.038_83, 0.042_69, 0.046_81, 0.049_87, 0.054_43, 0.058_19,
];
/// How each echo is heard on the left and on the right. The two rows have nothing in common, so the room is wide.
const LEFT: [f32; LINES] = [1.0, 1.0, -1.0, -1.0, 1.0, 1.0, -1.0, -1.0];
const RIGHT: [f32; LINES] = [1.0, -1.0, 1.0, -1.0, 1.0, -1.0, 1.0, -1.0];
/// Before the echoes each side is smeared by two short all-pass filters: their lengths in seconds.
const SMEAR: [[f64; 2]; 2] = [[0.004_71, 0.012_53], [0.005_23, 0.011_39]];
/// How much of a smear goes round again. With this much the longest one rings for 0.18 s, so a room shorter than
/// twice that gives it less: see [`values`].
const SMEAR_AMOUNT: f64 = 0.62;
/// The longest pre-delay.
const MAX_PRE_DELAY_MS: f32 = 250.0;
/// Below this a sample in the room counts as silence, so a long tail never slows a processor down.
const NOTHING: f32 = 1e-24;
/// A louder input sample than this is held here, so nothing in the room can grow out of what `f32` can hold.
const LOUDEST: f32 = 1e9;

/// Settings of a [`Reverb`]. A value outside its range is moved to the nearest end, and NaN becomes the default.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReverbConfig {
    /// How long low tones take to fall by 60 dB, 100 to 20,000 ms.
    pub decay_ms: f32,
    /// How much sooner high tones die away, 0 (with the low ones) to 0.99 (almost at once).
    pub damping: f32,
    /// How long the room waits before it answers, 0 to 250 ms. It is never less than one frame.
    pub pre_delay_ms: f32,
    /// 0 is the sound without the room, 1 the room alone: what a send wants.
    pub mix: f32,
}

impl ReverbConfig {
    /// A middle-sized room, a quarter of it in the sound.
    pub const DEFAULT: Self = Self {
        decay_ms: 1_500.0,
        damping: 0.35,
        pre_delay_ms: 10.0,
        mix: 0.25,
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
            decay_ms: held(self.decay_ms, d.decay_ms, 100.0, 20_000.0),
            damping: held(self.damping, d.damping, 0.0, 0.99),
            pre_delay_ms: held(self.pre_delay_ms, d.pre_delay_ms, 0.0, MAX_PRE_DELAY_MS),
            mix: held(self.mix, d.mix, 0.0, 1.0),
        }
    }
}

impl Default for ReverbConfig {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// What can go wrong when creating or running a [`Reverb`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ReverbError {
    /// The sample rate is not within 4000 to 768000 Hz.
    SampleRate(u32),
    /// The two sides do not have the same length.
    UnevenLengths,
}

impl fmt::Display for ReverbError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SampleRate(rate) => {
                write!(f, "sample rate {rate} Hz is not within 4000 to 768000 Hz")
            }
            Self::UnevenLengths => write!(f, "the two sides do not have the same length"),
        }
    }
}

impl Error for ReverbError {}

/// Sound that comes back after as many frames as it has room for.
#[derive(Debug, Clone)]
struct Line {
    samples: Vec<f32>,
    at: usize,
}

impl Line {
    fn new(frames: usize) -> Self {
        Self {
            samples: vec![0.0; frames.max(1)],
            at: 0,
        }
    }

    fn read(&self) -> f32 {
        self.samples[self.at]
    }

    fn write(&mut self, sample: f32) {
        self.samples[self.at] = if sample.abs() < NOTHING { 0.0 } else { sample };
        self.at += 1;
        if self.at == self.samples.len() {
            self.at = 0;
        }
    }

    /// An all-pass filter around this line: every tone as strong as before, but smeared in time.
    fn smear(&mut self, input: f32, amount: f32) -> f32 {
        let old = self.read();
        let new = input + amount * old;
        self.write(new);
        old - amount * new
    }

    fn clear(&mut self) {
        self.samples.fill(0.0);
        self.at = 0;
    }
}

/// What moves when a setting changes: the gain of each echo, the damping, the level of the room, the mix, and the
/// amount of each of the four smears.
const MOVING: usize = LINES + 7;
const DAMPING: usize = LINES;
const LEVEL: usize = LINES + 1;
const MIX: usize = LINES + 2;
const SMEARS: usize = LINES + 3;

/// A stereo reverb.
///
/// - **`decay_ms` is what it says:** low tones fall by 60 dB in that time, at any sample rate.
/// - **A longer decay is not a louder one.** With steady noise and no damping the room is as loud as what goes in.
/// - **Settings glide.** Decay, damping and mix move to a new value over 10 ms. A new pre-delay fades in.
/// - **It never rings for ever.** The room only loses, whatever its settings and however they change.
#[derive(Debug, Clone)]
pub struct Reverb {
    sample_rate: u32,
    config: ReverbConfig,
    before: StereoDelay,
    smear: [[Line; 2]; 2],
    lines: [Line; LINES],
    /// The low part of each echo, for the damping.
    low: [f32; LINES],
    glides: [Glide; MOVING],
    values: [f32; MOVING],
    gliding: bool,
}

impl Reverb {
    /// Creates a room for a sample rate in Hz. This is where all its memory is asked for.
    pub fn new(sample_rate: u32, config: ReverbConfig) -> Result<Self, ReverbError> {
        if !(crate::MIN_RATE..=crate::MAX_RATE).contains(&sample_rate) {
            return Err(ReverbError::SampleRate(sample_rate));
        }
        let config = config.into_range();
        let lines = lines(sample_rate);
        let smear = SMEAR.map(|side| side.map(|seconds| Line::new(frames(sample_rate, seconds))));
        let values = values(sample_rate, &lines, &smear, &config);
        let longest = pre_delay(sample_rate, MAX_PRE_DELAY_MS);
        Ok(Self {
            sample_rate,
            config,
            before: StereoDelay::with_sample_rate(
                sample_rate,
                longest.delay_samples,
                pre_delay(sample_rate, config.pre_delay_ms),
            ),
            smear,
            lines,
            low: [0.0; LINES],
            glides: values.map(|value| Glide::new(sample_rate, DEFAULT_GLIDE_MS, value)),
            values,
            // A glide holds a new value at once until it has made its first step. The first frame makes that step.
            gliding: true,
        })
    }

    /// The settings in use, each within its range.
    pub fn config(&self) -> ReverbConfig {
        self.config
    }

    /// Changes the settings. What rings goes on ringing with the new ones.
    pub fn set_config(&mut self, config: ReverbConfig) {
        self.config = config.into_range();
        let wanted = values(self.sample_rate, &self.lines, &self.smear, &self.config);
        for (glide, value) in self.glides.iter_mut().zip(wanted) {
            glide.set(value);
        }
        self.gliding = true;
        self.before
            .set_config(pre_delay(self.sample_rate, self.config.pre_delay_ms));
    }

    /// Processes both sides in place. On an error nothing changes. NaN and infinity count as silence.
    pub fn process(&mut self, left: &mut [f32], right: &mut [f32]) -> Result<(), ReverbError> {
        if left.len() != right.len() {
            return Err(ReverbError::UnevenLengths);
        }
        for (left, right) in left.iter_mut().zip(right) {
            (*left, *right) = self.frame(*left, *right);
        }
        Ok(())
    }

    /// Empties the room. The settings stay, and a move in progress is completed.
    pub fn reset(&mut self) {
        self.before.reset();
        self.smear
            .as_flattened_mut()
            .iter_mut()
            .for_each(Line::clear);
        self.lines.iter_mut().for_each(Line::clear);
        self.low = [0.0; LINES];
        self.values = values(self.sample_rate, &self.lines, &self.smear, &self.config);
        self.glides = self
            .values
            .map(|value| Glide::new(self.sample_rate, DEFAULT_GLIDE_MS, value));
        self.gliding = true;
    }

    fn frame(&mut self, left: f32, right: f32) -> (f32, f32) {
        if self.gliding {
            self.values = self.glides.each_mut().map(Glide::step);
            self.gliding = self.glides.iter().any(Glide::is_moving);
        }
        let clean = |x: f32| {
            if x.is_finite() {
                x.clamp(-LOUDEST, LOUDEST)
            } else {
                0.0
            }
        };
        let dry = (clean(left), clean(right));
        let sent = self.before.process_sample(dry.0, dry.1);
        let (amounts, [smear_left, smear_right]) = (&self.values[SMEARS..], &mut self.smear);
        let smeared = |x: f32, (line, amount): (&mut Line, &f32)| line.smear(x, *amount);
        let input = [
            smear_left
                .iter_mut()
                .zip(&amounts[..2])
                .fold(sent.0, smeared),
            smear_right
                .iter_mut()
                .zip(&amounts[2..])
                .fold(sent.1, smeared),
        ];

        let damping = self.values[DAMPING];
        let (mut wet, mut back) = ((0.0, 0.0), [0.0; LINES]);
        for n in 0..LINES {
            let echo = self.lines[n].read();
            wet.0 += LEFT[n] * echo;
            wet.1 += RIGHT[n] * echo;
            self.low[n] = echo + damping * (self.low[n] - echo);
            if self.low[n].abs() < NOTHING {
                self.low[n] = 0.0;
            }
            back[n] = self.values[n] * self.low[n];
        }
        // Each echo goes back into every line. This mix of them (a Householder reflection) neither adds nor loses
        // strength, so only the gains of the lines decide how long the room rings.
        let shared = back.iter().sum::<f32>() * (2.0 / LINES as f32);
        for (n, (line, back)) in self.lines.iter_mut().zip(back).enumerate() {
            line.write(input[n % 2] + back - shared);
        }

        let (level, mix) = (self.values[LEVEL], self.values[MIX]);
        let out = |dry: f32, wet: f32| dry * (1.0 - mix) + wet * level * mix;
        (out(dry.0, wet.0), out(dry.1, wet.1))
    }
}

fn frames(sample_rate: u32, seconds: f64) -> usize {
    (seconds * f64::from(sample_rate)) as usize
}

/// The echoes for a sample rate. Each is made longer, frame by frame, until its length shares no factor with an echo
/// before it. Two echoes then fall on the same frame only after the product of their lengths, at 48 kHz after 47
/// seconds and more, and not again and again.
fn lines(sample_rate: u32) -> [Line; LINES] {
    let mut lengths = [1; LINES];
    for n in 0..LINES {
        let mut length = frames(sample_rate, SECONDS[n]);
        while lengths[..n].iter().any(|other| shared(length, *other) > 1) {
            length += 1;
        }
        lengths[n] = length;
    }
    lengths.map(Line::new)
}

/// The largest number that divides both.
fn shared(mut a: usize, mut b: usize) -> usize {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

/// The delay before the room, which passes nothing but the delayed sound.
fn pre_delay(sample_rate: u32, ms: f32) -> DelayConfig {
    DelayConfig {
        delay_samples: ((f64::from(ms) * f64::from(sample_rate) / 1_000.0) as usize).max(1),
        feedback: 0.0,
        damping: 0.0,
        mix: 1.0,
    }
}

/// Where everything that glides should stand.
fn values(
    sample_rate: u32,
    lines: &[Line; LINES],
    smear: &[[Line; 2]; 2],
    config: &ReverbConfig,
) -> [f32; MOVING] {
    let decay = f64::from(config.decay_ms) * f64::from(sample_rate) / 1_000.0;
    // After `decay` frames, however often a sound went round in them, 60 dB are gone.
    let gain = |line: &Line| pow(10.0, -3.0 * line.samples.len() as f64 / decay);
    // Of a steady sound's strength, this share is replaced each time round. The square root of it brings the sum of all
    // rounds to the strength that went in.
    let kept = lines
        .iter()
        .map(|line| gain(line) * gain(line))
        .sum::<f64>()
        / LINES as f64;
    let mut values = [0.0; MOVING];
    for (value, line) in values.iter_mut().zip(lines) {
        *value = gain(line) as f32;
    }
    // `low[n]` is a per-sample one-pole filter, so scale its pole from the 48 kHz reference
    // to keep the damping cutoff consistent in Hz across sample rates (bit-identical at 48 kHz).
    values[DAMPING] = if config.damping <= 0.0 || sample_rate == 48_000 {
        config.damping
    } else {
        pow(f64::from(config.damping), 48_000.0 / f64::from(sample_rate)).clamp(0.0, 0.999) as f32
    };
    values[LEVEL] = sqrt((1.0 - kept) / LINES as f64) as f32;
    values[MIX] = config.mix;
    // A smear is a small echo of its own. It rings for half as long as the room at the most, so that the room alone
    // is heard as the sound falls. As long as the room, it would make the fall slower than `decay_ms` says.
    for (value, line) in values[SMEARS..].iter_mut().zip(smear.as_flattened()) {
        *value = SMEAR_AMOUNT.min(gain(line) * gain(line)) as f32;
    }
    values
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_two_echoes_share_a_factor_and_each_keeps_its_length() {
        for rate in [
            4_000, 8_000, 11_025, 22_050, 44_100, 48_000, 88_200, 96_000, 176_400, 192_000,
            352_800, 384_000, 705_600, 768_000,
        ] {
            let lengths = lines(rate).map(|line| line.samples.len());
            for (n, length) in lengths.iter().enumerate() {
                for other in &lengths[..n] {
                    assert_eq!(shared(*length, *other), 1, "{rate} Hz: {lengths:?}");
                }
                let asked = frames(rate, SECONDS[n]);
                assert!(
                    (asked..asked + 24).contains(length),
                    "{rate} Hz: {lengths:?}"
                );
            }
        }
    }

    #[test]
    fn nothing_quieter_than_silence_is_kept_in_the_room() {
        let config = ReverbConfig {
            decay_ms: 100.0,
            ..ReverbConfig::DEFAULT
        };
        let mut room = Reverb::new(48_000, config).unwrap();
        let (mut left, mut right) = ([0.5f32; 64], [-0.5f32; 64]);
        room.process(&mut left, &mut right).unwrap();
        // While it dies away, every sample it holds is either loud enough to count or exactly 0. A sample in
        // between would be on its way to the numbers that slow a processor down.
        let mut kept = 0;
        for _ in 0..1_500 {
            let (mut left, mut right) = ([0.0f32; 64], [0.0f32; 64]);
            room.process(&mut left, &mut right).unwrap();
            let lines = room.smear.as_flattened().iter().chain(&room.lines);
            let held = lines.flat_map(|line| &line.samples).chain(&room.low);
            for sample in held {
                assert!(*sample == 0.0 || sample.abs() >= NOTHING, "{sample:e}");
                kept += usize::from(*sample != 0.0);
            }
        }
        assert!(kept > 100_000, "{kept}");
        let lines = room.smear.as_flattened().iter().chain(&room.lines);
        assert!(lines.flat_map(|line| &line.samples).all(|x| *x == 0.0));
    }

    #[test]
    fn damping_pole_scales_with_sample_rate() {
        let config = ReverbConfig {
            damping: 0.36,
            ..ReverbConfig::DEFAULT
        };
        let r48 = Reverb::new(48_000, config).unwrap();
        let r96 = Reverb::new(96_000, config).unwrap();
        let r24 = Reverb::new(24_000, config).unwrap();

        let d48 = f64::from(r48.values[DAMPING]);
        let d96 = f64::from(r96.values[DAMPING]);
        let d24 = f64::from(r24.values[DAMPING]);

        // Bit-identical at the 48 kHz reference.
        assert!((d48 - 0.36).abs() < 1e-6, "{d48}");
        // Two frames at 96 kHz decay the same as one frame at 48 kHz.
        assert!((d96 * d96 - d48).abs() < 1e-5, "{d96}^2 vs {d48}");
        // One frame at 24 kHz decays the same as two frames at 48 kHz.
        assert!((d24 - d48 * d48).abs() < 1e-5, "{d24} vs {d48}^2");
    }
}
