//! Step 3: a filter. Cutoff and resonance: dark, bright, singing.
//!
//! `cargo run -p cantrips-synth --example step3_filter`

use cantrips_synth::{Filter, Oscillator, Shape};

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

/// The second of a 100 Hz saw through the filter, after a second for the filter to settle.
fn saw_through(cutoff: f32, resonance: f32) -> Vec<f32> {
    let mut osc = Oscillator::new(RATE, Shape::Saw);
    let mut filter = Filter::new(RATE);
    filter.set(cutoff, resonance);
    let sound: Vec<f32> = (0..2 * RATE)
        .map(|_| filter.tick(osc.tick(100.0)))
        .collect();
    sound[RATE as usize..].to_vec()
}

pub fn main() {
    // The saw's harmonics are at 100, 200, 300 Hz and so on. Look at the 10th (1 000 Hz) and the 40th (4 000 Hz).
    let dark = saw_through(500.0, 0.707);
    let bright = saw_through(8_000.0, 0.707);
    let singing = saw_through(1_000.0, 10.0);
    println!("                             1 000 Hz   4 000 Hz");
    for (name, sound) in [
        ("dark: cutoff 500 Hz        ", &dark),
        ("bright: cutoff 8 000 Hz    ", &bright),
        ("singing: 1 000 Hz, Q of 10 ", &singing),
    ] {
        println!(
            "{name} {:7.1} dB {:7.1} dB",
            level_db(sound, 1_000.0),
            level_db(sound, 4_000.0)
        );
    }
    // An octave above the cutoff the low pass takes about 12 dB, and 12 more for each further octave.
    assert!(level_db(&dark, 4_000.0) < level_db(&bright, 4_000.0) - 30.0);
    // Resonance lifts what is at the cutoff: a factor of 10 is 20 dB.
    let lift = level_db(&singing, 1_000.0) - level_db(&bright, 1_000.0);
    assert!((lift - 20.0).abs() < 0.5, "{lift}");

    // The filter can say what it does to any frequency. A page draws its curve from this.
    let mut filter = Filter::new(RATE);
    filter.set(1_000.0, 10.0);
    println!(
        "the curve at 1 000 Hz with a Q of 10: a gain of {:.1}; at 2 000 Hz: {:.2}",
        filter.response(1_000.0),
        filter.response(2_000.0)
    );
}
