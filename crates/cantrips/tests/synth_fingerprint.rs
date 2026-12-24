//! `cantrips::synth` gives the same samples as it did when this file was written.
//!
//! The sounds a program made with this voice must not change under it. The test plays a fixed piece that uses
//! every wave, the three filter modes, the sweep, the vibrato, more notes than voices, releases and a reset,
//! at 44.1 and 48 kHz, and compares a hash of every output bit with the recorded one. The voice computes with
//! the pinned `libm` only, so the hash is the same on every platform.
//!
//! If this fails, the voice has changed. Do not record a new hash unless the change of sound is meant and
//! announced in the CHANGELOG.

use cantrips::biquad::{BiquadConfig, BiquadMode};
use cantrips::synth::{Patch, Synth, Wave};

/// FNV-1a over the bits of every sample.
fn fingerprint(hash: &mut u64, samples: &[f32]) {
    for sample in samples {
        for byte in sample.to_bits().to_le_bytes() {
            *hash = (*hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
}

fn piece(rate: u32) -> u64 {
    let patches = [
        (
            Wave::Saw,
            Wave::Square,
            BiquadMode::LowPass,
            7.0,
            0.35,
            2_500.0,
            [4.5, 11.0],
        ),
        (
            Wave::Sine,
            Wave::Triangle,
            BiquadMode::BandPass,
            -1_200.0,
            0.6,
            400.0,
            [0.0, 0.0],
        ),
        (
            Wave::Square,
            Wave::Saw,
            BiquadMode::HighPass,
            1_902.0,
            1.0,
            -300.0,
            [6.0, 40.0],
        ),
        (
            Wave::Triangle,
            Wave::Sine,
            BiquadMode::LowPass,
            0.0,
            0.0,
            0.0,
            [0.5, 200.0],
        ),
    ];
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for (first, second, mode, cents, mix, sweep, vibrato) in patches {
        let patch = Patch {
            waves: [first, second],
            cents,
            mix,
            filter: BiquadConfig {
                mode,
                freq_hz: 1_800.0,
                q: 2.5,
            },
            sweep,
            adsr: [0.004, 0.09, 0.6, 0.12],
            vibrato,
            gain: 0.8,
        };
        let mut synth = Synth::new(rate, patch).expect("the patch is in range");
        let mut buffer = vec![0.0f32; 1_531];
        for block in 0..40u32 {
            match block {
                0 => (0..6).for_each(|n| synth.note_on(n, 36 + 5 * n as u8, 0.3 + 0.1 * n as f32)),
                7 => (0..3).for_each(|n| synth.note_off(2 * n)),
                12 => (10..30).for_each(|n| synth.note_on(n, 20 + 4 * n as u8, 1.0)), // more notes than voices
                20 => (10..30).for_each(|n| synth.note_off(n)),
                30 => synth.reset(),
                31 => synth.note_on(99, 127, 0.01),
                _ => {}
            }
            // Blocks of changing length, also shorter and longer than the voice's own window.
            let length = [1_531, 1, 64, 129, 700][block as usize % 5];
            synth.render(&mut buffer[..length]);
            fingerprint(&mut hash, &buffer[..length]);
        }
    }
    hash
}

#[test]
fn the_voice_gives_the_recorded_samples() {
    assert_eq!(piece(44_100), 11_271_593_601_997_267_854, "44.1 kHz");
    assert_eq!(piece(48_000), 14_580_934_822_340_133_671, "48 kHz");
}
