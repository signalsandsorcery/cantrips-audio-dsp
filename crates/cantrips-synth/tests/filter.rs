//! The filter by numbers: its curve against theory, against Cantrips' own biquad, and its behaviour while it is
//! moved as fast as possible.

mod util;

use std::f64::consts::PI;

use cantrips::biquad::{Biquad, BiquadConfig, BiquadMode};
use cantrips_synth::{Filter, FilterMode, Noise};
use util::{Lcg, RATES, db, peak};

const MODES: [FilterMode; 3] = [FilterMode::Low, FilterMode::Band, FilterMode::High];

/// The gain of the analogue circuit at `hz`, with the frequency axis bent by the tangent: worked out here in
/// double precision, apart from the filter's own code.
fn theory(mode: FilterMode, cutoff: f64, resonance: f64, hz: f64, rate: f64) -> f64 {
    let w = (PI * hz / rate).tan() / (PI * cutoff / rate).tan();
    let below = ((1.0 - w * w).powi(2) + (w / resonance).powi(2)).sqrt();
    match mode {
        FilterMode::Low => 1.0 / below,
        FilterMode::Band => w / below,
        FilterMode::High => w * w / below,
    }
}

/// The gain the filter really has on a steady sine of `hz`: the level of its output over that of its input.
fn measured(filter: &mut Filter, hz: f64, rate: u32) -> f64 {
    let step = 2.0 * PI * hz / f64::from(rate);
    let settle = rate as usize; // one second, far longer than any ringing here
    let mut sum = 0.0f64;
    // A whole number of cycles is measured, so the mean square is exact.
    let cycles = (hz / 20.0).ceil().max(1.0);
    let count = (cycles * f64::from(rate) / hz).round() as usize;
    for n in 0..settle + count {
        let y = filter.tick((step * n as f64).sin() as f32);
        if n >= settle {
            sum += f64::from(y) * f64::from(y);
        }
    }
    (2.0 * sum / count as f64).sqrt()
}

#[test]
fn the_curve_is_the_one_of_theory() {
    for rate in RATES {
        for mode in MODES {
            for (cutoff, resonance) in [
                (200.0f32, 0.707f32),
                (1_000.0, 0.5),
                (1_000.0, 4.0),
                (5_000.0, 12.0),
                (12_000.0, 2.0),
            ] {
                let mut filter = Filter::new(rate);
                filter.set_mode(mode);
                filter.set(cutoff, resonance);
                for hz in [
                    50.0, 200.0, 630.0, 1_000.0, 2_500.0, 5_000.0, 9_000.0, 15_000.0, 19_000.0,
                ] {
                    let expected = theory(
                        mode,
                        f64::from(cutoff),
                        f64::from(resonance),
                        hz,
                        f64::from(rate),
                    );
                    let stated = f64::from(filter.response(hz as f32));
                    // What `response` says is theory, as far as single precision goes.
                    assert!(
                        db(stated / expected).abs() < 0.02,
                        "{mode:?} {cutoff} Hz q {resonance} at {hz} Hz, {rate}: response {stated}, theory {expected}"
                    );
                    // What the filter does is theory too. Under -80 dB the sine's own rounding is in the way.
                    if expected > 1e-4 {
                        filter.reset();
                        let found = measured(&mut filter, hz, rate);
                        assert!(
                            db(found / expected).abs() < 0.05,
                            "{mode:?} {cutoff} Hz q {resonance} at {hz} Hz, {rate}: measured {found}, theory {expected}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn it_gives_the_samples_of_cantrips_own_biquad() {
    // The biquad of `cantrips::biquad` is built another way (from a transfer function) and computes in double
    // precision. For the same cutoff and resonance both must filter noise to the same samples.
    for rate in RATES {
        for (cutoff, resonance) in [(300.0f32, 0.707f32), (2_000.0, 5.0), (9_000.0, 1.5)] {
            for (mode, other, scale) in [
                (FilterMode::Low, BiquadMode::LowPass, 1.0),
                (FilterMode::High, BiquadMode::HighPass, 1.0),
                // The biquad's band pass has a peak of 1, the filter's a peak of `resonance`.
                (FilterMode::Band, BiquadMode::BandPass, resonance),
            ] {
                let mut filter = Filter::new(rate);
                filter.set_mode(mode);
                filter.set(cutoff, resonance);
                let config = BiquadConfig {
                    mode: other,
                    freq_hz: f64::from(cutoff),
                    q: f64::from(resonance),
                };
                let mut biquad = Biquad::new(f64::from(rate), config);
                let mut noise = Noise::new(3);
                let mut worst = 0.0f32;
                for _ in 0..20_000 {
                    let x = noise.tick();
                    worst = worst.max((filter.tick(x) - scale * biquad.process_sample(x)).abs());
                }
                assert!(
                    worst < 2e-4,
                    "{mode:?} {cutoff} Hz q {resonance} at {rate}: {worst} apart"
                );
            }
        }
    }
}

#[test]
fn it_stays_bounded_while_it_is_moved_as_fast_as_possible() {
    for rate in RATES {
        for pattern in 0..3 {
            let mut filter = Filter::new(rate);
            let mut noise = Noise::new(11);
            let mut random = Lcg(5);
            let mut loudest = 0.0f32;
            for n in 0..rate as usize * 4 {
                // From end to end of both ranges at every sample, or to a random place.
                let (cutoff, resonance) = match pattern {
                    0 => (if n % 2 == 0 { 10.0 } else { 30_000.0 }, 20.0),
                    1 => (
                        if n % 2 == 0 { 10.0 } else { 30_000.0 },
                        if n % 3 == 0 { 0.1 } else { 20.0 },
                    ),
                    _ => (
                        10.0 * 2_000.0f32.powf(random.unit()),
                        0.1 * 200.0f32.powf(random.unit()),
                    ),
                };
                filter.set(cutoff, resonance);
                filter.set_blend(2.0 * random.unit());
                // Full-level noise for three seconds, then nothing.
                let input = if n < rate as usize * 3 {
                    noise.tick()
                } else {
                    0.0
                };
                let y = filter.tick(input);
                assert!(y.is_finite());
                if n < rate as usize * 3 {
                    loudest = loudest.max(y.abs());
                } else if n > rate as usize * 3 + rate as usize / 2 {
                    // Half a second after the input ended, the ringing has gone. A filter that had lost its
                    // balance would still sound.
                    assert!(y.abs() < 1e-3, "pattern {pattern} at {rate}: still {y}");
                }
            }
            // A steady filter at its highest resonance gives 20 times a tone at the cutoff. Moved like this, with
            // full-level noise, the most that was measured is 61.
            assert!(loudest < 90.0, "pattern {pattern} at {rate}: {loudest}");
        }
    }
}

#[test]
fn a_tail_ends_in_exact_silence() {
    // A click into a filter that rings for long: 30 Hz with the highest resonance. The ringing falls by 41 dB
    // per second, and is set to 0 when it is under 1e-20, between 8 and 9 seconds after the click. Left to
    // itself it would go on for 22 seconds, through numbers so small that many processors work on them very
    // slowly.
    let mut filter = Filter::new(48_000);
    filter.set(30.0, 20.0);
    filter.tick(1.0);
    let mut tail = vec![0.0f32; 48_000 * 10];
    filter.process(&mut tail);
    // Up to the end it falls at its own speed: 41 dB in each second.
    let loudest = |second: usize| peak(&tail[48_000 * second..48_000 * (second + 1)]);
    for second in 1..8 {
        let fall = db(f64::from(loudest(second) / loudest(second - 1)));
        assert!((fall + 41.0).abs() < 0.5, "second {second}: {fall} dB");
    }
    assert!(
        tail[48_000 * 9..].iter().all(|x| *x == 0.0),
        "the filter still rings after 9 seconds"
    );
}

#[test]
fn tick_and_process_give_the_same_bits() {
    let (mut a, mut b) = (Filter::new(44_100), Filter::new(44_100));
    let mut noise = Noise::new(1);
    let input: Vec<f32> = (0..4_000).map(|_| noise.tick()).collect();
    let mut block = input.clone();
    for (n, piece) in block.chunks_mut(173).enumerate() {
        a.set(500.0 + 300.0 * n as f32, 3.0);
        a.process(piece);
    }
    let single: Vec<f32> = input
        .iter()
        .enumerate()
        .map(|(n, x)| {
            b.set(500.0 + 300.0 * (n / 173) as f32, 3.0);
            b.tick(*x)
        })
        .collect();
    assert_eq!(block, single);
}

#[test]
fn a_whole_number_is_one_kind() {
    let run = |set: &dyn Fn(&mut Filter)| {
        let mut filter = Filter::new(48_000);
        set(&mut filter);
        filter.set(1_500.0, 2.0);
        let mut noise = Noise::new(9);
        (0..1_000)
            .map(|_| filter.tick(noise.tick()))
            .collect::<Vec<f32>>()
    };
    for (number, mode) in MODES.into_iter().enumerate() {
        assert_eq!(
            run(&|f| f.set_blend(number as f32)),
            run(&|f| f.set_mode(mode))
        );
    }
}

#[test]
fn bad_numbers_do_not_get_through() {
    let mut filter = Filter::new(48_000);
    filter.set(1_000.0, 2.0);
    let before = filter.response(1_000.0);
    filter.set(f32::NAN, f32::NAN);
    filter.set_blend(f32::NAN);
    assert_eq!(filter.response(1_000.0), before);
    assert_eq!(filter.response(f32::NAN), 0.0);
    filter.set(f32::INFINITY, f32::NEG_INFINITY); // brought into range
    for input in [
        f32::NAN,
        f32::INFINITY,
        f32::MAX,
        -f32::MAX,
        0.5,
        f32::NEG_INFINITY,
        0.25,
    ] {
        assert!(filter.tick(input).is_finite(), "{input}");
    }
    filter.set(1_000.0, 2.0);
    let mut later = [0.1f32; 4_800];
    filter.process(&mut later);
    assert!(later.iter().all(|x| x.is_finite()) && peak(&later) < 1.0);
    // An input that is not a number counts as silence: what is in the filter rings on.
    let (mut a, mut b) = (Filter::new(48_000), Filter::new(48_000));
    for (bad, silence) in [
        (1.0, 1.0),
        (f32::NAN, 0.0),
        (f32::INFINITY, 0.0),
        (0.5, 0.5),
    ] {
        let (left, right) = (a.tick(bad), b.tick(silence));
        assert!(left == right && left != 0.0, "{bad}: {left} and {right}");
    }
}
