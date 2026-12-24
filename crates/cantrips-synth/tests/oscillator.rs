//! The oscillator by numbers: false tones over the keyboard, tuning, the level of its harmonics, and the same
//! bits from `tick` and `process`.
//!
//! **False tones.** A steady tone is rendered at 44.1 and 48 kHz and its spectrum taken. Everything that is not
//! at a harmonic of the note is a false tone. Its level is given in dB under the strongest harmonic. The
//! bounds below are what was measured, rounded up by 3 dB.
//!
//! `cargo test -p cantrips-synth --test oscillator -- --ignored --nocapture` prints the table of the README,
//! with a plain saw and a saw rounded over two samples beside it.

mod util;

use cantrips_synth::{Oscillator, Shape, hz};
use util::{RATES, db, false_tones, level_at};

/// Samples in a measurement.
const LENGTH: usize = 1 << 15;
/// The keys measured: every octave from C1 to C8, a little off the key so that no false tone hides under a
/// harmonic.
const KEYS: [f32; 8] = [24.31, 36.31, 48.31, 60.31, 72.31, 84.31, 96.31, 108.31];

fn tone(rate: u32, shape: Shape, width: f32, key: f32) -> Vec<f32> {
    let mut osc = Oscillator::new(rate, shape);
    osc.set_width(width);
    let mut out = vec![0.0f32; LENGTH];
    osc.process(hz(key), &mut out);
    out
}

/// A saw with no rounding, and one rounded over one sample to each side: what the kit's oscillator is compared
/// with.
fn other_saw(rate: u32, key: f32, rounded: bool) -> Vec<f32> {
    let step = hz(key) / rate as f32;
    let mut phase = 0.5f32;
    (0..LENGTH)
        .map(|_| {
            let mut y = 2.0 * phase - 1.0;
            if rounded {
                if phase < step {
                    let t = phase / step;
                    y -= 2.0 * t - t * t - 1.0;
                } else if phase > 1.0 - step {
                    let t = (phase - 1.0) / step;
                    y -= t * t + 2.0 * t + 1.0;
                }
            }
            phase += step;
            if phase >= 1.0 {
                phase -= 1.0;
            }
            y
        })
        .collect()
}

/// The bounds for saw, square, a pulse of 20 % and triangle at both rates, in dB under the strongest harmonic:
/// the key, the bound below 10 kHz, the bound anywhere in the band.
const BOUNDS: [(f32, f64, f64); 8] = [
    (24.31, -99.0, -65.0),
    (36.31, -92.0, -59.0),
    (48.31, -88.0, -54.0),
    (60.31, -85.0, -47.0),
    (72.31, -81.0, -42.0),
    (84.31, -73.0, -37.0),
    (96.31, -68.0, -32.0),
    (108.31, -66.0, -30.0),
];

#[test]
fn false_tones_stay_under_the_stated_levels() {
    for rate in RATES {
        for (key, below_10k, anywhere) in BOUNDS {
            for (shape, width) in [
                (Shape::Saw, 0.5),
                (Shape::Pulse, 0.5),
                (Shape::Pulse, 0.2),
                (Shape::Triangle, 0.5),
            ] {
                let found = false_tones(&tone(rate, shape, width, key), f64::from(hz(key)), rate);
                assert!(
                    found.below_10k_db <= below_10k && found.anywhere_db <= anywhere,
                    "{shape:?} width {width} key {key} at {rate}: {:.1} dB below 10 kHz (bound {below_10k}), {:.1} dB anywhere (bound {anywhere})",
                    found.below_10k_db,
                    found.anywhere_db
                );
            }
        }
    }
}

#[test]
fn a_sine_has_no_false_tones() {
    for rate in RATES {
        for key in KEYS {
            let found = false_tones(&tone(rate, Shape::Sine, 0.5, key), f64::from(hz(key)), rate);
            assert!(
                found.anywhere_db < -100.0,
                "key {key} at {rate}: {:.1} dB",
                found.anywhere_db
            );
        }
    }
}

#[test]
#[ignore = "prints the table of the README"]
fn table_of_false_tones() {
    for rate in RATES {
        println!(
            "\n{rate} Hz: false tones in dB under the strongest harmonic, below 10 kHz / anywhere"
        );
        println!("| Key | Plain saw | Saw, 2 samples | Saw | Square | Pulse 20 % | Triangle |");
        println!("|---|---|---|---|---|---|---|");
        for key in KEYS {
            let f = f64::from(hz(key));
            let cell = |x: &[f32]| {
                let found = false_tones(x, f, rate);
                format!("{:.0} / {:.0}", found.below_10k_db, found.anywhere_db)
            };
            println!(
                "| {:.0} ({:.0} Hz) | {} | {} | {} | {} | {} | {} |",
                key.floor(),
                f,
                cell(&other_saw(rate, key, false)),
                cell(&other_saw(rate, key, true)),
                cell(&tone(rate, Shape::Saw, 0.5, key)),
                cell(&tone(rate, Shape::Pulse, 0.5, key)),
                cell(&tone(rate, Shape::Pulse, 0.2, key)),
                cell(&tone(rate, Shape::Triangle, 0.5, key)),
            );
        }
    }
}

/// What the rounding does to a harmonic at `part` of the sample rate, by calculation: the fourth power of
/// sin(pi x) / (pi x).
fn softening(part: f64) -> f64 {
    let x = std::f64::consts::PI * part;
    (x.sin() / x).powi(4)
}

#[test]
fn the_harmonics_of_a_saw_have_the_calculated_levels() {
    // Harmonic k of a perfect saw has the amplitude 2 / (pi k). The rounding makes the high ones softer.
    for rate in RATES {
        let key = 69.0f32 + 0.31;
        let f = f64::from(hz(key));
        let x = tone(rate, Shape::Saw, 0.5, key);
        let mut k = 1.0;
        while k * f < 0.45 * f64::from(rate) {
            let expected = 2.0 / (std::f64::consts::PI * k) * softening(k * f / f64::from(rate));
            let found = level_at(&x, k * f, rate);
            assert!(
                (db(found / expected)).abs() < 0.25,
                "harmonic {k} at {rate}: {:.2} dB off",
                db(found / expected)
            );
            k += 1.0;
        }
    }
    // The figures of the module text.
    assert!((db(softening(0.25)) + 3.6).abs() < 0.1);
    assert!((db(softening(0.4)) + 9.7).abs() < 0.1);
}

#[test]
fn the_pitch_is_exact() {
    // Ten seconds of a sine: the number of cycles is the frequency times ten, to within one.
    for rate in RATES {
        for f in [27.5f32, 440.0, 1_234.5, 7_040.0] {
            let mut osc = Oscillator::new(rate, Shape::Sine);
            let (mut last, mut cycles) = (0.0f32, 0i64);
            for _ in 0..rate * 10 {
                let x = osc.tick(f);
                cycles += i64::from(last < 0.0 && x >= 0.0);
                last = x;
            }
            let expected = (f64::from(f) * 10.0).round() as i64;
            assert!(
                (cycles - expected).abs() <= 1,
                "{f} Hz at {rate}: {cycles} cycles"
            );
        }
    }
}

#[test]
fn tick_and_process_give_the_same_bits() {
    for position in [0.0f32, 1.0, 2.0, 3.0, 0.4, 1.5, 2.75] {
        let (mut a, mut b) = (
            Oscillator::new(48_000, Shape::Sine),
            Oscillator::new(48_000, Shape::Sine),
        );
        for osc in [&mut a, &mut b] {
            osc.set_blend(position);
            osc.set_width(0.3);
        }
        let mut block = vec![0.0f32; 5_000];
        // In uneven pieces, to see that a block's ends leave no mark.
        for piece in block.chunks_mut(331) {
            a.process(1_661.0, piece);
        }
        let single: Vec<f32> = (0..5_000).map(|_| b.tick(1_661.0)).collect();
        assert_eq!(block, single, "blend {position}");
    }
}

#[test]
fn a_whole_number_is_one_shape_and_between_is_a_mix() {
    let render = |set: &dyn Fn(&mut Oscillator)| {
        let mut osc = Oscillator::new(48_000, Shape::Sine);
        set(&mut osc);
        let mut out = vec![0.0f32; 2_000];
        osc.process(523.25, &mut out);
        out
    };
    for (number, shape) in Shape::ALL.into_iter().enumerate() {
        assert_eq!(
            render(&|o| o.set_blend(number as f32)),
            render(&|o| o.set_shape(shape))
        );
    }
    let (saw, pulse, mix) = (
        render(&|o| o.set_blend(2.0)),
        render(&|o| o.set_blend(3.0)),
        render(&|o| o.set_blend(2.25)),
    );
    for ((s, p), m) in saw.iter().zip(&pulse).zip(&mix) {
        assert!((m - (0.75 * s + 0.25 * p)).abs() < 1e-6);
    }
}

#[test]
fn a_frequency_that_cannot_be_played_is_silence() {
    let mut osc = Oscillator::new(48_000, Shape::Saw);
    for bad in [
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        -1.0,
        24_000.0,
        30_000.0,
        100_000.0,
        1e9,
    ] {
        assert_eq!(osc.tick(bad), 0.0, "{bad}");
        let mut block = [1.0f32; 8];
        osc.process(bad, &mut block);
        assert_eq!(block, [0.0; 8], "{bad}");
    }
    // It plays on afterwards.
    let mut out = [0.0f32; 480];
    osc.process(100.0, &mut out);
    assert!(out.iter().all(|x| x.is_finite()) && util::peak(&out) > 0.9);
    // Bad settings are ignored.
    osc.set_width(f32::NAN);
    osc.set_blend(f32::NAN);
    assert!(osc.tick(100.0).is_finite());
}

#[test]
fn every_shape_stays_in_its_range() {
    for rate in RATES {
        for key in [12.0f32, 60.0, 100.0, 127.0] {
            for shape in Shape::ALL {
                let x = tone(rate, shape, 0.5, key);
                assert!(
                    util::peak(&x) <= 1.0 + 1e-5,
                    "{shape:?} key {key}: {}",
                    util::peak(&x)
                );
            }
            let narrow = tone(rate, Shape::Pulse, 0.05, key);
            assert!(
                util::peak(&narrow) <= 1.9 + 1e-5,
                "key {key}: {}",
                util::peak(&narrow)
            );
        }
    }
}
