use core::fmt;

use super::Mono;
use super::spectrum::Spectra;
use crate::math::{ln, round, sqrt};
use crate::meter::{MeterError, check_block, check_setup};

/// How well each note fits a major and a minor key, from the tonic up, as
/// listeners judged it (Krumhansl and Kessler, 1982).
const MAJOR: [f64; 12] = [
    6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88,
];
const MINOR: [f64; 12] = [
    6.33, 2.68, 3.52, 5.38, 2.60, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17,
];
/// The part of the spectrum that is read, in Hz.
const LOWEST: f64 = 80.0;
const HIGHEST: f64 = 5000.0;

/// Major or minor.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Mode {
    /// Major.
    Major,
    /// Minor.
    Minor,
}

/// A key. It is written as `F# minor`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Key {
    /// The tonic in semitones above C, 0 to 11.
    pub tonic: u8,
    /// Major or minor.
    pub mode: Mode,
    /// How well the notes fit the key, up to 1. Below about 0.4 the music has
    /// no clear key, or changes it.
    pub confidence: f32,
}

impl Key {
    /// The names of the twelve notes from C, with sharps.
    pub const NOTES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mode = match self.mode {
            Mode::Major => "major",
            Mode::Minor => "minor",
        };
        write!(f, "{} {mode}", Self::NOTES[usize::from(self.tonic) % 12])
    }
}

/// Finds the key of a recording.
///
/// It adds up how strong each of the twelve notes is over the whole recording
/// (Fujishima, "Realtime Chord Recognition of Musical Sound", 1999) and takes
/// the key whose notes that fits best (Krumhansl, "Cognitive Foundations of
/// Musical Pitch", 1990). It expects an A of 440 Hz. Music in a mode other than
/// major and minor gives the nearest of those, and drums give any key.
#[derive(Clone, Debug)]
pub struct KeyFinder {
    channels: usize,
    mono: Mono,
    spectra: Spectra,
    notes: Notes,
}

/// How strong each of the twelve notes is, from C.
#[derive(Clone, Debug)]
struct Notes {
    /// The first bin that is read, and the note of each bin from there.
    first: usize,
    of_bin: alloc::vec::Vec<u8>,
    strength: [f64; 12],
}

impl Notes {
    fn add(&mut self, magnitudes: &[f64]) {
        for (&note, m) in self.of_bin.iter().zip(&magnitudes[self.first..]) {
            self.strength[usize::from(note)] += m;
        }
    }
}

impl KeyFinder {
    /// An analysis of 1 to 8 channels at 4 to 768 kHz. It reads their mean.
    ///
    /// # Errors
    /// If the sample rate or the channel count is out of range.
    pub fn new(sample_rate: u32, channels: usize) -> Result<Self, MeterError> {
        check_setup(sample_rate, channels)?;
        let rate = f64::from(sample_rate);
        // Frames of 186 ms or up to twice that, to tell low notes apart.
        let len = (round(rate * 0.186) as usize).next_power_of_two();
        let hz = |bin: usize| bin as f64 * rate / len as f64;
        let first = (1..len / 2).find(|&bin| hz(bin) >= LOWEST).unwrap_or(1);
        let note = |bin: usize| {
            let octaves = ln(hz(bin) / 440.0) / core::f64::consts::LN_2;
            (round(69.0 + 12.0 * octaves) as i64).rem_euclid(12) as u8
        };
        Ok(Self {
            channels,
            mono: Mono::new(),
            spectra: Spectra::new(len, len / 2),
            notes: Notes {
                first,
                of_bin: (first..=len / 2)
                    .take_while(|&bin| hz(bin) <= HIGHEST)
                    .map(note)
                    .collect(),
                strength: [0.0; 12],
            },
        })
    }

    /// Reads a block of any length, one slice per channel.
    ///
    /// # Errors
    /// If the channel count is wrong or the lengths differ. Nothing is read.
    pub fn process(&mut self, block: &[&[f32]]) -> Result<(), MeterError> {
        check_block(block, self.channels)?;
        self.mono.each(block, |mono| {
            self.spectra.process(mono, |m| self.notes.add(m));
        });
        Ok(())
    }

    /// The key that fits best. `None` for silence.
    #[must_use]
    pub fn finish(mut self) -> Option<Key> {
        self.spectra.finish(|m| self.notes.add(m));
        best_key(&self.notes.strength)
    }
}

fn best_key(notes: &[f64; 12]) -> Option<Key> {
    let mut best: Option<Key> = None;
    for tonic in 0..12_u8 {
        for (mode, profile) in [(Mode::Major, &MAJOR), (Mode::Minor, &MINOR)] {
            let mut from_tonic = *notes;
            from_tonic.rotate_left(usize::from(tonic));
            let confidence = correlation(&from_tonic, profile)? as f32;
            if best.is_none_or(|best| confidence > best.confidence) {
                best = Some(Key {
                    tonic,
                    mode,
                    confidence,
                });
            }
        }
    }
    best
}

/// Pearson's correlation, -1 to 1. `None` if the values of one are all equal.
fn correlation(a: &[f64; 12], b: &[f64; 12]) -> Option<f64> {
    let mean = |x: &[f64; 12]| x.iter().sum::<f64>() / 12.0;
    let (mean_a, mean_b) = (mean(a), mean(b));
    let (mut both, mut only_a, mut only_b) = (0.0, 0.0, 0.0);
    for (a, b) in a.iter().zip(b) {
        let (a, b) = (a - mean_a, b - mean_b);
        both += a * b;
        only_a += a * a;
        only_b += b * b;
    }
    let size = sqrt(only_a * only_b);
    (size > 0.0).then(|| both / size)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_key_is_found_from_its_own_notes() {
        for tonic in 0..12_u8 {
            for (mode, profile) in [(Mode::Major, MAJOR), (Mode::Minor, MINOR)] {
                let mut notes = profile;
                notes.rotate_right(usize::from(tonic));
                let key = best_key(&notes).expect("a key");
                assert_eq!((key.tonic, key.mode), (tonic, mode));
                assert!((key.confidence - 1.0).abs() < 1e-6, "{key:?}");
            }
        }
        assert_eq!(best_key(&[0.0; 12]), None);
    }
}
