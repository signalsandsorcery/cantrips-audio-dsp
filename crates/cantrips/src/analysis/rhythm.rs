use alloc::vec;
use alloc::vec::Vec;

use super::Mono;
use super::spectrum::{Spectra, autocorrelation};
use crate::math::{exp, floor, ln, round, sqrt};
use crate::meter::{MeterError, check_block, check_setup};

/// The tempos that are looked for, in BPM.
const SLOWEST: f64 = 60.0;
const FASTEST: f64 = 200.0;
/// Shorter recordings have no tempo.
const SHORTEST_SECONDS: u64 = 2;
/// The flux at a frame is an onset only if none within this many frames on
/// either side is larger.
const NEAR: usize = 3;
/// It is compared to the mean from this many frames before it.
const BEFORE: usize = 9;
/// The least flux of an onset, times the square root of the number of
/// frequencies. Steady hiss and tones stay under 1.3 from 8 to 192 kHz, and a
/// click at -60 dBFS is above 3.
const LEAST: f64 = 2.0;

/// What counts as an onset.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OnsetConfig {
    /// How far an onset stands out from the moments around it, in standard
    /// deviations of the whole recording. Lower finds softer onsets, and more
    /// that are none.
    pub threshold: f32,
    /// Of two onsets closer than this, the stronger one is kept, in
    /// milliseconds.
    pub spacing_ms: f32,
}

impl Default for OnsetConfig {
    /// For drums and other music with clear attacks.
    fn default() -> Self {
        Self {
            threshold: 1.5,
            spacing_ms: 30.0,
        }
    }
}

/// The beginning of a sound.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Onset {
    /// Where it begins, in frames from the start of the recording.
    pub frame: u64,
    /// How far it stands out from the mean of the recording, in standard
    /// deviations.
    pub strength: f32,
}

/// Finds the onsets and the tempo of a recording.
///
/// It follows how much louder each part of the spectrum gets from one moment to
/// the next, 200 times a second (the spectral flux of Bello and others, "A
/// Tutorial on Onset Detection in Music Signals", 2005).
#[derive(Clone, Debug)]
pub struct Rhythm {
    sample_rate: u32,
    channels: usize,
    mono: Mono,
    hop: usize,
    len: usize,
    spectra: Spectra,
    flux: Flux,
    frames: u64,
}

/// How much louder the spectrum got, for each spectrum.
#[derive(Clone, Debug, Default)]
struct Flux {
    last: Vec<f64>,
    values: Vec<f64>,
}

impl Flux {
    fn add(&mut self, magnitudes: &[f64]) {
        let loud = |m: f64| ln(1.0 + 1000.0 * m);
        if self.last.is_empty() {
            self.last.extend(magnitudes.iter().map(|&m| loud(m)));
            self.values.push(0.0);
            return;
        }
        let mut sum = 0.0;
        for (last, &m) in self.last.iter_mut().zip(magnitudes) {
            let now = loud(m);
            sum += (now - *last).max(0.0);
            *last = now;
        }
        self.values.push(sum);
    }
}

impl Rhythm {
    /// An analysis of 1 to 8 channels at 4 to 768 kHz. It reads their mean.
    ///
    /// # Errors
    /// If the sample rate or the channel count is out of range.
    pub fn new(sample_rate: u32, channels: usize) -> Result<Self, MeterError> {
        check_setup(sample_rate, channels)?;
        let rate = f64::from(sample_rate);
        // Frames of 23 ms or up to twice that, every 5 ms.
        let len = (round(rate * 0.023) as usize).next_power_of_two();
        let hop = round(rate * 0.005) as usize;
        Ok(Self {
            sample_rate,
            channels,
            mono: Mono::new(),
            hop,
            len,
            spectra: Spectra::new(len, hop),
            flux: Flux::default(),
            frames: 0,
        })
    }

    /// Reads a block of any length, one slice per channel.
    ///
    /// # Errors
    /// If the channel count is wrong or the lengths differ. Nothing is read.
    pub fn process(&mut self, block: &[&[f32]]) -> Result<(), MeterError> {
        self.frames += check_block(block, self.channels)? as u64;
        self.mono.each(block, |mono| {
            self.spectra.process(mono, |m| self.flux.add(m));
        });
        Ok(())
    }

    /// What was found.
    #[must_use]
    pub fn finish(self) -> RhythmReading {
        // The frames that reach past the end are left out: a sound that is cut
        // off there spreads over the spectrum, which looks like an onset.
        let per_second = f64::from(self.sample_rate) / self.hop as f64;
        RhythmReading {
            envelope: above_local_mean(&self.flux.values, round(per_second * 0.5) as usize),
            least: LEAST * sqrt((self.len / 2 + 1) as f64),
            per_second,
            hop: self.hop as u64,
            // A sound raises the spectrum fastest while it enters the rising
            // half of the window, at three quarters of the frame.
            late: self.len as u64 * 3 / 4,
            frames: self.frames,
            sample_rate: self.sample_rate,
        }
    }
}

/// Sums of the first 0, 1, 2 and so on values, to take means of any stretch.
fn running_sums(values: &[f64]) -> Vec<f64> {
    let mut sums = vec![0.0; values.len() + 1];
    for (i, v) in values.iter().enumerate() {
        sums[i + 1] = sums[i] + v;
    }
    sums
}

/// What stands above the mean of `half` values on either side.
fn above_local_mean(values: &[f64], half: usize) -> Vec<f64> {
    let sums = running_sums(values);
    let above = |(i, v): (usize, &f64)| {
        let (from, to) = (i.saturating_sub(half), (i + half + 1).min(values.len()));
        (v - (sums[to] - sums[from]) / (to - from) as f64).max(0.0)
    };
    values.iter().enumerate().map(above).collect()
}

/// The rhythm of a whole recording, from [`Rhythm::finish`].
#[derive(Clone, Debug)]
pub struct RhythmReading {
    envelope: Vec<f64>,
    /// Steady sound stays under this.
    least: f64,
    per_second: f64,
    hop: u64,
    late: u64,
    frames: u64,
    sample_rate: u32,
}

impl RhythmReading {
    /// The onsets, in order (the peak picking of Dixon, "Onset Detection
    /// Revisited", 2006).
    ///
    /// On clicks they are within 10 ms of the attack. An onset is a change, so
    /// a sound that is there from the first 20 ms of the recording on has none,
    /// nor has one in the last 12 ms. Silence and steady sound have none.
    #[must_use]
    pub fn onsets(&self, config: &OnsetConfig) -> Vec<Onset> {
        let count = self.envelope.len();
        let mean = self.envelope.iter().sum::<f64>() / count as f64;
        let squares = self.envelope.iter().map(|v| (v - mean) * (v - mean));
        let deviation = sqrt(squares.sum::<f64>() / count as f64);
        // Also when there is nothing at all, and the mean is no number.
        if deviation.is_nan() || deviation <= 1e-12 {
            return Vec::new();
        }
        let z: Vec<f64> = self
            .envelope
            .iter()
            .map(|v| (v - mean) / deviation)
            .collect();
        let sums = running_sums(&z);
        let spacing = f64::from(config.spacing_ms) / 1000.0 * self.per_second;
        // Index and height of each onset.
        let mut found: Vec<(usize, f64)> = Vec::new();
        for (n, &height) in z.iter().enumerate() {
            let to = (n + NEAR + 1).min(count);
            if self.envelope[n] < self.least {
                continue;
            }
            if z[n.saturating_sub(NEAR)..to].iter().any(|&v| v > height) {
                continue;
            }
            let from = n.saturating_sub(BEFORE);
            let around = (sums[to] - sums[from]) / (to - from) as f64;
            let enough = height >= around + f64::from(config.threshold);
            if !enough {
                continue;
            }
            match found.last_mut() {
                Some(last) if ((n - last.0) as f64) < spacing => {
                    if height > last.1 {
                        *last = (n, height);
                    }
                }
                _ => found.push((n, height)),
            }
        }
        let onset = |(n, height): (usize, f64)| Onset {
            frame: n as u64 * self.hop + self.late,
            strength: height as f32,
        };
        found.into_iter().map(onset).collect()
    }

    /// The tempo in BPM, 60 to 200, to a hundredth. `None` if the recording is
    /// shorter than 2 seconds or has no onsets, such as silence or a hiss.
    ///
    /// One tempo is given for the whole recording. Tempos near 120 BPM are
    /// preferred (Ellis, "Beat Tracking by Dynamic Programming", 2007), so beats
    /// that are all alike read at half their speed from about 170 BPM.
    #[must_use]
    pub fn tempo(&self) -> Option<f64> {
        if self.frames < SHORTEST_SECONDS * u64::from(self.sample_rate) {
            return None;
        }
        if !self.envelope.iter().any(|&v| v >= self.least) {
            return None;
        }
        let alike = autocorrelation(&self.envelope);
        let score = |bpm: f64| {
            let octaves = ln(bpm / 120.0) / core::f64::consts::LN_2;
            exp(-0.5 * octaves * octaves) * beats_alike(&alike, 60.0 * self.per_second / bpm)
        };
        // In steps of half a BPM, then of a hundredth around the best.
        let halves = (0..=280).map(|i| SLOWEST + f64::from(i) * 0.5);
        let (rough, most) = best(halves, score)?;
        if most <= 0.0 {
            return None;
        }
        let hundredths = (-100..=100)
            .map(|i| rough + f64::from(i) * 0.01)
            .filter(|bpm| (SLOWEST..=FASTEST).contains(bpm));
        let (bpm, _) = best(hundredths, score)?;
        Some(round(bpm * 100.0) / 100.0)
    }
}

/// The first of the tempos with the highest score, and that score.
fn best(tempos: impl Iterator<Item = f64>, score: impl Fn(f64) -> f64) -> Option<(f64, f64)> {
    let mut best: Option<(f64, f64)> = None;
    for bpm in tempos {
        let score = score(bpm);
        if best.is_none_or(|(_, most)| score > most) {
            best = Some((bpm, score));
        }
    }
    best
}

/// How alike the recording is to itself one beat later, two beats later and so
/// on, up to 32 beats or half its length: the mean.
fn beats_alike(alike: &[f64], beat: f64) -> f64 {
    let (mut sum, mut beats) = (0.0, 0.0);
    while beats < 32.0 && (beats + 1.0) * beat < alike.len() as f64 / 2.0 {
        beats += 1.0;
        let lag = beats * beat;
        let below = floor(lag) as usize;
        // Fewer values meet at a long lag.
        let at = |lag: usize| alike[lag] / (alike.len() - lag) as f64;
        let (a, b) = (at(below), at(below + 1));
        sum += a + (b - a) * (lag - below as f64);
    }
    if beats > 0.0 { sum / beats } else { 0.0 }
}
