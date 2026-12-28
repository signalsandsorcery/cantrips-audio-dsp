//! From keys and semitones to frequencies, in 12-tone equal temperament or any custom [`TuningTable`].
//!
//! By default twelve equal semitones make an octave, and an octave doubles the frequency. Key 69 is the A above
//! middle C, 440 Hz, as in MIDI. [`TuningTable`] maps all 128 MIDI keys to arbitrary frequencies in Hz for
//! alternate concert pitches, historical temperaments, just intonation and Scala-style microtonal scales.

use cantrips::math::{exp2f, powf};

/// The frequency of a key in Hz in 440 Hz 12-tone equal temperament. Key 60.0 is middle C and key 69.0 is
/// 440 Hz. A fraction is a fraction of a semitone, so 69.5 is a quarter tone above that A.
///
/// ```
/// assert_eq!(cantrips_synth::hz(69.0), 440.0);
/// assert_eq!(cantrips_synth::hz(57.0), 220.0);
/// ```
#[inline]
#[must_use]
pub fn hz(key: f32) -> f32 {
    440.0 * exp2f((key - 69.0) / 12.0)
}

/// The factor that moves a frequency by a number of semitones: 12.0 gives 2.0, and -12.0 gives 0.5.
///
/// Vibrato of a quarter tone reads `osc.tick(note.hz * ratio(0.5 * lfo.tick(5.0)))`.
#[inline]
#[must_use]
pub fn ratio(semitones: f32) -> f32 {
    exp2f(semitones / 12.0)
}

const MIN_TUNING_HZ: f32 = 0.01;
const MAX_TUNING_HZ: f32 = 384_000.0;

#[inline]
fn sanitize_hz(freq: f32, fallback_key: u8) -> f32 {
    if freq.is_finite() && freq > 0.0 {
        freq.clamp(MIN_TUNING_HZ, MAX_TUNING_HZ)
    } else {
        hz(f32::from(fallback_key)).clamp(MIN_TUNING_HZ, MAX_TUNING_HZ)
    }
}

/// Microtonal 128-key tuning table mapping MIDI keys `0..=127` (and fractional pitches between them) to
/// target frequencies in Hz.
///
/// ```
/// use cantrips_synth::TuningTable;
///
/// // 5-limit just intonation anchored on C4 (key 60 = 264 Hz):
/// let ji_cents = [
///     111.731, 203.910, 315.641, 386.314, 498.045, 590.224,
///     701.955, 813.686, 884.359, 996.090, 1088.269, 1200.0,
/// ];
/// let tuning = TuningTable::from_cents(60, 264.0, &ji_cents);
/// assert!((tuning.hz(60.0) - 264.0).abs() < 1e-4);
/// assert!((tuning.hz(64.0) - 330.0).abs() < 2e-2); // pure 5:4 major third
/// assert!((tuning.hz(67.0) - 396.0).abs() < 2e-2); // pure 3:2 fifth
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TuningTable {
    frequencies: [f32; 128],
}

impl Default for TuningTable {
    fn default() -> Self {
        Self::equal_temperament(440.0)
    }
}

impl TuningTable {
    /// Standard 12-tone equal temperament anchored to `a4_hz` on MIDI key 69 (A4).
    ///
    /// Non-finite or non-positive `a4_hz` falls back to `440.0` Hz.
    #[must_use]
    pub fn equal_temperament(a4_hz: f32) -> Self {
        let a4 = if a4_hz.is_finite() && a4_hz > 0.0 {
            a4_hz.clamp(1.0, MAX_TUNING_HZ)
        } else {
            440.0
        };
        let mut frequencies = [0.0f32; 128];
        for (k, slot) in frequencies.iter_mut().enumerate() {
            *slot = (a4 * exp2f((k as f32 - 69.0) / 12.0)).clamp(MIN_TUNING_HZ, MAX_TUNING_HZ);
        }
        Self { frequencies }
    }

    /// Creates a tuning table directly from 128 target frequencies in Hz for MIDI keys `0..=127`.
    ///
    /// Any non-finite or non-positive entry falls back to 440 Hz 12-tone equal temperament for that key.
    #[must_use]
    pub fn from_frequencies(mut frequencies: [f32; 128]) -> Self {
        for (k, slot) in frequencies.iter_mut().enumerate() {
            *slot = sanitize_hz(*slot, k as u8);
        }
        Self { frequencies }
    }

    /// Creates a repeating scale from cent offsets anchored at `(root_key, root_hz)`.
    ///
    /// Supports both Scala (`.scl`) convention and zero-anchored degree lists:
    /// - **Scala `.scl` style** (first entry is non-zero, e.g. `[111.73, ..., 1088.27, 1200.0]`): degree `0`
    ///   is implicit `0.0` cents (unison), there are `octave_cents.len()` degrees per repeating period, and the
    ///   last entry gives the repeating period in cents (typically `1200.0` for an octave, or e.g. `1901.955`
    ///   for a Bohlen-Pierce tritave).
    /// - **Zero-anchored style** (first entry is `0.0`, e.g. `[0.0, 111.73, ..., 1088.27]`): lists each
    ///   degree's offset in cents within a `1200.0`-cent octave (if `1200.0` is also appended at the end, it is
    ///   treated as the period rather than a duplicate unison degree).
    ///
    /// An empty slice or any non-finite cent entry falls back to 12-tone equal temperament anchored at
    /// `(root_key, root_hz)`.
    #[must_use]
    pub fn from_cents(root_key: u8, root_hz: f32, octave_cents: &[f32]) -> Self {
        let root = root_key.min(127);
        let base_hz = sanitize_hz(root_hz, root);
        let mut frequencies = [0.0f32; 128];

        if octave_cents.is_empty() || octave_cents.iter().any(|c| !c.is_finite()) {
            for (k, slot) in frequencies.iter_mut().enumerate() {
                let cents = (i32::from(k as u8) - i32::from(root)) as f32 * 100.0;
                *slot = (base_hz * exp2f(cents / 1200.0)).clamp(MIN_TUNING_HZ, MAX_TUNING_HZ);
            }
            return Self { frequencies };
        }

        let explicit_zero = octave_cents[0].abs() <= 1e-4;
        let (degree_count, period_cents) = if explicit_zero {
            let len = octave_cents.len();
            if len >= 2 && (octave_cents[len - 1] - 1200.0).abs() <= 1e-2 {
                (len - 1, octave_cents[len - 1])
            } else {
                (len, 1200.0)
            }
        } else {
            let len = octave_cents.len();
            (len, octave_cents[len - 1])
        };

        let n = degree_count as i32;
        for (k, slot) in frequencies.iter_mut().enumerate() {
            let offset = k as i32 - i32::from(root);
            let periods = offset.div_euclid(n);
            let deg = offset.rem_euclid(n) as usize;
            let deg_cents = if explicit_zero {
                octave_cents[deg]
            } else if deg == 0 {
                0.0
            } else {
                octave_cents[deg - 1]
            };
            let total_cents = periods as f32 * period_cents + deg_cents;
            *slot = (base_hz * exp2f(total_cents / 1200.0)).clamp(MIN_TUNING_HZ, MAX_TUNING_HZ);
        }

        Self { frequencies }
    }

    /// The 128 target frequencies in Hz for integer MIDI keys `0..=127`.
    #[must_use]
    pub const fn frequencies(&self) -> &[f32; 128] {
        &self.frequencies
    }

    /// Target frequency in Hz for a possibly fractional `key` (clamped to `0.0..=127.0`).
    ///
    /// Integer keys return their table entry bit for bit; fractional keys interpolate geometrically
    /// (linearly in logarithmic pitch) between adjacent table entries.
    #[inline]
    #[must_use]
    pub fn hz(&self, key: f32) -> f32 {
        if !key.is_finite() {
            return self.frequencies[60];
        }
        let clamped = key.clamp(0.0, 127.0);
        let idx = clamped as usize;
        let frac = clamped - idx as f32;
        if frac == 0.0 || idx >= 127 {
            self.frequencies[idx.min(127)]
        } else {
            let f0 = self.frequencies[idx];
            let f1 = self.frequencies[idx + 1];
            f0 * powf(f1 / f0, frac)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_and_semitones() {
        assert_eq!(hz(69.0), 440.0);
        assert_eq!(hz(81.0), 880.0);
        assert!((hz(60.0) - 261.625_58).abs() < 1e-3);
        assert_eq!(ratio(0.0), 1.0);
        assert_eq!(ratio(-24.0), 0.25);
        assert!((hz(69.5) / hz(69.0) - ratio(0.5)).abs() < 1e-6);
    }

    #[test]
    fn tuning_table_equal_frequencies_and_scala_cents() {
        let et432 = TuningTable::equal_temperament(432.0);
        assert!((et432.hz(69.0) - 432.0).abs() < 1e-4);
        assert!((et432.hz(57.0) - 216.0).abs() < 1e-4);
        assert!((et432.hz(69.5) - 432.0 * ratio(0.5)).abs() < 1e-3);

        // Both Scala-style (ending in 1200.0) and zero-anchored cent slices give the same frequencies.
        let scala = [386.3137, 701.955, 1200.0];
        let zeroed = [0.0, 386.3137, 701.955];
        let t_scala = TuningTable::from_cents(60, 264.0, &scala);
        let t_zeroed = TuningTable::from_cents(60, 264.0, &zeroed);
        assert_eq!(t_scala.frequencies(), t_zeroed.frequencies());
        assert!((t_scala.hz(60.0) - 264.0).abs() < 1e-4);
        assert!((t_scala.hz(61.0) - 330.0).abs() < 1e-2); // 5/4
        assert!((t_scala.hz(62.0) - 396.0).abs() < 1e-2); // 3/2
        assert!((t_scala.hz(63.0) - 528.0).abs() < 1e-2); // 2/1 octave
        assert!((t_scala.hz(57.0) - 132.0).abs() < 1e-2); // 1/2 octave below
    }
}
