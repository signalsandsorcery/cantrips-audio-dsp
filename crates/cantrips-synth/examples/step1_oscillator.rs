//! Step 1: an oscillator. A bare tone, and why a plain saw sounds wrong on high notes.
//!
//! `cargo run -p cantrips-synth --example step1_oscillator`

use cantrips_synth::{Oscillator, Shape};

const RATE: u32 = 48_000;

/// How loud the tone of `hz` is in one second of sound, in dB. 0 dB is a sine of full level.
fn level_db(sound: &[f32], hz: f32) -> f32 {
    let (mut sin, mut cos) = (0.0f64, 0.0f64);
    for (n, x) in sound.iter().enumerate() {
        let angle = std::f64::consts::TAU * f64::from(hz) * n as f64 / f64::from(RATE);
        sin += f64::from(*x) * angle.sin();
        cos += f64::from(*x) * angle.cos();
    }
    (10.0 * ((sin * sin + cos * cos) / (f64::from(RATE) / 2.0).powi(2)).log10()) as f32
}

pub fn main() {
    let note = 2_800.0; // a high note, in Hz

    // A saw the plain way: a phase that runs from 0 to 1 once per cycle, read as a ramp from -1 to 1.
    let mut phase = 0.0f32;
    let plain: Vec<f32> = (0..RATE)
        .map(|_| {
            phase = (phase + note / RATE as f32) % 1.0;
            2.0 * phase - 1.0
        })
        .collect();

    // The kit's oscillator: the same ramp, with its jump rounded.
    let mut osc = Oscillator::new(RATE, Shape::Saw);
    let clean: Vec<f32> = (0..RATE).map(|_| osc.tick(note)).collect();

    // A saw of 2 800 Hz has harmonics at 5 600, 8 400 and so on. The sixteenth, at 44 800 Hz, is above half the
    // sample rate. It cannot be stored, and comes back at 48 000 - 44 800 = 3 200 Hz: a tone that is no part of
    // the note.
    let (plain_false, clean_false) = (level_db(&plain, 3_200.0), level_db(&clean, 3_200.0));
    println!(
        "the note itself, at 2 800 Hz:   plain saw {:6.1} dB, kit's saw {:6.1} dB",
        level_db(&plain, note),
        level_db(&clean, note)
    );
    println!(
        "a false tone, at 3 200 Hz:      plain saw {plain_false:6.1} dB, kit's saw {clean_false:6.1} dB"
    );
    assert!(
        plain_false > -30.0,
        "the plain saw's false tone is easy to hear"
    );
    assert!(
        clean_false < -100.0,
        "the kit's saw has it far below hearing"
    );
}
