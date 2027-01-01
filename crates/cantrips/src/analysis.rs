//! Reads a whole recording and says where it sounds, how strong it is, and what
//! its rhythm, key and loudness are.
//!
//! These are for work done ahead of playing, such as an export. Something
//! that plays later can then know what is coming:
//!
//! - [`Activity`]: the spans in which a recording sounds. Given the vocal stem
//!   of a song, that is where someone sings.
//! - [`Energy`]: how strong the music is over time, from 0 to 1, as a listener
//!   hears it.
//! - [`Rhythm`]: where its sounds begin, and its tempo.
//! - [`KeyFinder`]: its key, such as A minor.
//! - [`Loudness`]: its loudness and true peak, and the gain that brings it to a
//!   target loudness.
//!
//! All take blocks of any size, and the result does not depend on that size.
//! [`Activity`] and [`Energy`] measure level and loudness. They do not recognise
//! a voice in a mix.
//!
//! Memory grows with the recording: 400 bytes a second for [`Activity`], 1600 for
//! [`Rhythm`], and 4 bytes a value for [`Energy`]. [`KeyFinder`] and [`Rhythm`]
//! take time in lumps. So they are not for the audio thread.
//!
//! ```
//! use cantrips::analysis::{Activity, ActivityConfig};
//!
//! // A second of silence, a second of sound, a second of silence.
//! let mut stem = vec![0.0_f32; 3 * 48_000];
//! for (i, x) in stem[48_000..96_000].iter_mut().enumerate() {
//!     *x = if i / 50 % 2 == 0 { 0.2 } else { -0.2 };
//! }
//! let mut activity = Activity::new(48_000, 1)?;
//! activity.process(&[&stem])?;
//! assert_eq!(activity.finish(&ActivityConfig::default()), [48_000..96_000]);
//! # Ok::<(), cantrips::meter::MeterError>(())
//! ```
//!
//! ```
//! use cantrips::analysis::{OnsetConfig, Rhythm};
//!
//! // Eight seconds of a click at 120 BPM.
//! let mut clicks = vec![0.0_f32; 8 * 48_000];
//! for beat in clicks.chunks_mut(24_000) {
//!     for (i, x) in beat[2400..].iter_mut().take(480).enumerate() {
//!         *x = (i as f32 * 0.2).sin() * (1.0 - i as f32 / 480.0);
//!     }
//! }
//! let mut rhythm = Rhythm::new(48_000, 1)?;
//! rhythm.process(&[&clicks])?;
//! let rhythm = rhythm.finish();
//! assert_eq!(rhythm.onsets(&OnsetConfig::default()).len(), 16);
//! assert!((rhythm.tempo().unwrap() - 120.0).abs() < 0.1);
//! # Ok::<(), cantrips::meter::MeterError>(())
//! ```

mod key;
mod loudness;
mod rhythm;
mod spectrum;

pub use key::{Key, KeyFinder, Mode};
pub use loudness::{Loudness, LoudnessGain, LoudnessReading};
pub use rhythm::{Onset, OnsetConfig, Rhythm, RhythmReading};

use alloc::vec;
use alloc::vec::Vec;
use core::ops::Range;

use crate::math::exp10;
use crate::meter::{LoudnessMeter, MeterError, check_block, check_setup, clean};

/// Windows per second in which [`Activity`] measures level.
const WINDOWS_PER_SECOND: u32 = 100;

/// What counts as sounding.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ActivityConfig {
    /// A window quieter than this never counts, in dBFS (RMS).
    pub floor_db: f32,
    /// A window this far below the loudest one does not count, in dB. It keeps
    /// the room and the headphones' spill in a vocal take from counting.
    pub range_db: f32,
    /// A pause shorter than this does not end a span, in milliseconds.
    pub join_ms: f32,
    /// A span shorter than this is left out, in milliseconds.
    pub shortest_ms: f32,
}

impl Default for ActivityConfig {
    /// For a vocal stem: breaths and gaps between words stay inside a phrase,
    /// and a click is left out.
    fn default() -> Self {
        Self {
            floor_db: -60.0,
            range_db: 45.0,
            join_ms: 400.0,
            shortest_ms: 60.0,
        }
    }
}

/// Finds the spans in which a recording sounds.
#[derive(Clone, Debug)]
pub struct Activity {
    sample_rate: u32,
    channels: Vec<f64>,
    /// The mean square of each whole window, of the loudest channel.
    windows: Vec<f32>,
    /// Frames read in all.
    frames: u64,
}

impl Activity {
    /// An analysis of 1 to 8 channels at 4 to 768 kHz.
    ///
    /// # Errors
    /// If the sample rate or the channel count is out of range.
    pub fn new(sample_rate: u32, channels: usize) -> Result<Self, MeterError> {
        check_setup(sample_rate, channels)?;
        Ok(Self {
            sample_rate,
            channels: vec![0.0; channels],
            windows: Vec::new(),
            frames: 0,
        })
    }

    /// Reads a block of any length, one slice per channel.
    ///
    /// # Errors
    /// If the channel count is wrong or the lengths differ. Nothing is read.
    pub fn process(&mut self, block: &[&[f32]]) -> Result<(), MeterError> {
        let frames = check_block(block, self.channels.len())?;
        let mut start = 0;
        while start < frames {
            let end = self.window_start(self.windows.len() as u64 + 1);
            let left = usize::try_from(end - self.frames).unwrap_or(usize::MAX);
            let len = left.min(frames - start);
            for (sum, input) in self.channels.iter_mut().zip(block) {
                for &x in &input[start..start + len] {
                    let x = f64::from(clean(x));
                    *sum += x * x;
                }
            }
            start += len;
            self.frames += len as u64;
            if self.frames == end {
                self.close_window();
            }
        }
        Ok(())
    }

    /// The spans, in frames, in order and apart from each other.
    #[must_use]
    pub fn finish(mut self, config: &ActivityConfig) -> Vec<Range<u64>> {
        if self.frames > self.window_start(self.windows.len() as u64) {
            self.close_window();
        }
        let power = |db: f32| exp10(f64::from(db) / 10.0) as f32;
        let loudest = self.windows.iter().copied().fold(0.0, f32::max);
        let least = power(config.floor_db).max(loudest * power(-config.range_db));
        let to_frames = |ms: f32| (f64::from(ms) * f64::from(self.sample_rate) / 1000.0) as u64;
        let join = to_frames(config.join_ms);
        let mut spans: Vec<Range<u64>> = Vec::new();
        for (i, &level) in self.windows.iter().enumerate() {
            if level < least || level <= 0.0 {
                continue;
            }
            let start = self.window_start(i as u64);
            let end = self.window_start(i as u64 + 1).min(self.frames);
            match spans.last_mut() {
                Some(last) if start == last.end || start - last.end < join => last.end = end,
                _ => spans.push(start..end),
            }
        }
        let shortest = to_frames(config.shortest_ms);
        spans.retain(|s| s.end - s.start >= shortest);
        spans
    }

    /// The first frame of window `i`. Rounded down from the exact time, so
    /// windows do not drift at a rate that is no multiple of 100.
    fn window_start(&self, i: u64) -> u64 {
        i * u64::from(self.sample_rate) / u64::from(WINDOWS_PER_SECOND)
    }

    fn close_window(&mut self) {
        let len = self.frames - self.window_start(self.windows.len() as u64);
        let mut most = 0.0_f64;
        for sum in &mut self.channels {
            most = most.max(*sum);
            *sum = 0.0;
        }
        self.windows.push((most / len as f64) as f32);
    }
}

/// How far below the strongest moment [`Energy`] reads 0, in LU.
const ENERGY_RANGE: f32 = 30.0;

/// Frames of silence fed at the end, at most, in one piece.
const SILENCE: [f32; 256] = [0.0; 256];

/// Measures how strong a recording is over time, from 0 to 1.
///
/// A value is the loudness (ITU-R BS.1770) of the 400 ms around its moment. The
/// strongest moment of the recording is 1, and 30 LU below it or less is 0, in
/// even steps of loudness between. So a quiet master and a loud one of the same
/// music give the same curve.
#[derive(Clone, Debug)]
pub struct Energy {
    meter: LoudnessMeter,
    channels: usize,
    every: u64,
    /// Half the loudness window: a reading describes the moment this long ago.
    late: u64,
    frames: u64,
    readings: Vec<f32>,
}

impl Energy {
    /// An analysis of a mono or stereo recording at 4 to 768 kHz, with a value
    /// for every `every` frames (at least 1), beginning with frame 0.
    ///
    /// The loudness meter moves in steps of 100 ms or less, so a value more
    /// often than that adds little.
    ///
    /// # Errors
    /// If the sample rate is out of range, or there are not 1 or 2 channels.
    pub fn new(sample_rate: u32, channels: usize, every: u32) -> Result<Self, MeterError> {
        Ok(Self {
            meter: LoudnessMeter::new(sample_rate, channels)?,
            channels,
            every: u64::from(every.max(1)),
            late: u64::from(sample_rate) / 5,
            frames: 0,
            readings: Vec::new(),
        })
    }

    /// Reads a block of any length, one slice per channel.
    ///
    /// # Errors
    /// If the channel count is wrong or the lengths differ. Nothing is read.
    pub fn process(&mut self, block: &[&[f32]]) -> Result<(), MeterError> {
        let frames = check_block(block, self.channels)?;
        let mut start = 0;
        while start < frames {
            let next = self.readings.len() as u64 * self.every + self.late;
            let left = usize::try_from(next - self.frames).unwrap_or(usize::MAX);
            let len = left.min(frames - start);
            let mut piece: [&[f32]; 2] = [&[], &[]];
            for (p, input) in piece.iter_mut().zip(block) {
                *p = &input[start..start + len];
            }
            self.meter.process(&piece[..self.channels])?;
            start += len;
            self.frames += len as u64;
            if self.frames == next {
                self.readings.push(self.meter.momentary_lufs());
            }
        }
        Ok(())
    }

    /// The curve: one value for every `every` frames that began. All 0 for
    /// silence.
    #[must_use]
    pub fn finish(mut self) -> Vec<f32> {
        let wanted = usize::try_from(self.frames.div_ceil(self.every)).unwrap_or(usize::MAX);
        // The last moments still wait for the sound after them: there is none.
        while self.readings.len() < wanted {
            let silence = [&SILENCE[..]; 2];
            if self.process(&silence[..self.channels]).is_err() {
                break;
            }
        }
        self.readings.truncate(wanted);
        let strongest = self
            .readings
            .iter()
            .copied()
            .fold(f32::NEG_INFINITY, f32::max);
        for r in &mut self.readings {
            *r = if *r == f32::NEG_INFINITY {
                0.0
            } else {
                (1.0 - (strongest - *r) / ENERGY_RANGE).max(0.0)
            };
        }
        self.readings
    }
}

/// Takes the mean of the channels, a piece at a time.
#[derive(Clone, Debug)]
struct Mono {
    piece: [f32; 256],
}

impl Mono {
    fn new() -> Self {
        Self { piece: [0.0; 256] }
    }

    /// Hands over the mean of a checked block, in order.
    fn each(&mut self, block: &[&[f32]], mut to: impl FnMut(&[f32])) {
        let frames = block.first().map_or(0, |channel| channel.len());
        let part = 1.0 / block.len() as f32;
        for start in (0..frames).step_by(self.piece.len()) {
            let piece = &mut self.piece[..(frames - start).min(256)];
            piece.fill(0.0);
            for channel in block {
                for (sum, &x) in piece.iter_mut().zip(&channel[start..]) {
                    // Made smaller first, so that no sum is too large for f32.
                    *sum += clean(x) * part;
                }
            }
            to(piece);
        }
    }
}
