//! From keys and semitones to frequencies.
//!
//! Twelve equal semitones make an octave, and an octave doubles the frequency. Key 69 is the A above middle C,
//! 440 Hz, as in MIDI.

use cantrips::math::exp2f;

/// The frequency of a key in Hz. Key 60.0 is middle C and key 69.0 is 440 Hz. A fraction is a fraction of a
/// semitone, so 69.5 is a quarter tone above that A.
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
}
