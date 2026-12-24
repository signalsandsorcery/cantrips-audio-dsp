//! The small parts by numbers: what the envelope's seconds mean, where the glide lands, what the LFO and the
//! noise give, and how a table spreads a knob over its range.

mod util;

use cantrips_synth::{Curve, Envelope, Glide, Lfo, LfoShape, Noise, Param, Params, Unit};
use util::{RATES, max_step};

/// The first frame, counted from 1, at which `done` holds.
fn frames_until(env: &mut Envelope, limit: usize, done: impl Fn(f32) -> bool) -> usize {
    (1..=limit)
        .find(|_| done(env.tick()))
        .expect("the envelope never got there")
}

#[test]
fn the_attack_is_a_straight_line_of_the_set_time() {
    for rate in RATES {
        for attack in [0.001f32, 0.01, 0.25, 2.0] {
            let mut env = Envelope::new(rate);
            env.set(attack, 1.0, 1.0, 1.0);
            env.gate(true);
            let frames = (f64::from(attack) * f64::from(rate)).round() as usize;
            let mut levels = vec![0.0f32; frames + 2];
            env.process(&mut levels);
            // Full level at the set time, to within one frame, and not before.
            assert!(
                levels[frames - 2] < 1.0 && levels[frames] == 1.0,
                "{attack} s at {rate}"
            );
            // Half way up at half the time: a straight line.
            assert!((levels[frames / 2 - 1] - 0.5).abs() < 0.5 / frames as f32 + 1e-4);
        }
    }
}

#[test]
fn decay_and_release_fall_by_60_db_in_the_set_time() {
    for rate in RATES {
        for seconds in [0.005f32, 0.1, 1.5] {
            let frames = (f64::from(seconds) * f64::from(rate)).round() as usize;
            let near =
                |found: usize| (found as f64 - frames as f64).abs() <= 1.0 + frames as f64 * 1e-4;

            // Decay from 1 towards 0.25: the distance of 0.75 falls to a thousandth of itself.
            let mut env = Envelope::new(rate);
            env.set(0.001, seconds, 0.25, 1.0);
            env.gate(true);
            frames_until(&mut env, rate as usize, |level| level == 1.0);
            let found = frames_until(&mut env, rate as usize * 10, |level| {
                level - 0.25 <= 0.75e-3
            });
            assert!(
                near(found),
                "decay {seconds} s at {rate}: {found} frames, not {frames}"
            );

            // Release from a held level of 0.25: down to a thousandth of it, then on to exact silence.
            env.set(0.001, 0.001, 0.25, seconds);
            for _ in 0..rate {
                env.tick();
            }
            assert_eq!(env.level(), 0.25);
            env.gate(false);
            let found = frames_until(&mut env, rate as usize * 10, |level| level <= 0.25e-3);
            assert!(
                near(found),
                "release {seconds} s at {rate}: {found} frames, not {frames}"
            );
            assert!(!env.is_idle());
            // Silence comes when the level is under 0.00001, at the same rate of fall.
            let whole = found + frames_until(&mut env, rate as usize * 20, |level| level == 0.0);
            let expected =
                f64::from(seconds) * f64::from(rate) * (0.25f64 / 1e-5).ln() / 1000f64.ln();
            assert!(
                (whole as f64 - expected).abs() <= 2.0 + expected * 1e-4,
                "{whole} frames to silence, not {expected}"
            );
            assert!(env.is_idle() && env.tick() == 0.0);
        }
    }
}

#[test]
fn the_fall_is_a_curve_not_a_line() {
    // In each half of the release time the level falls by the same factor: 30 dB.
    let mut env = Envelope::new(48_000);
    env.set(0.001, 0.001, 1.0, 1.0);
    env.gate(true);
    for _ in 0..4_800 {
        env.tick();
    }
    env.gate(false);
    let mut levels = vec![0.0f32; 48_000];
    env.process(&mut levels);
    let half = f64::from(levels[23_999]);
    let whole = f64::from(levels[47_999]);
    assert!(
        (util::db(half) + 30.0).abs() < 0.01 && (util::db(whole) + 60.0).abs() < 0.01,
        "{half} {whole}"
    );
}

#[test]
fn a_key_played_over_a_dying_note_makes_no_step() {
    let mut env = Envelope::new(48_000);
    env.set(0.01, 0.05, 0.8, 0.3);
    env.gate(true);
    let mut levels = vec![0.0f32; 20_000];
    for (n, level) in levels.iter_mut().enumerate() {
        match n {
            6_000 => env.gate(false),
            7_000 => env.gate(true), // while the release still sounds
            15_000 => env.gate(false),
            15_003 => env.gate(true),
            _ => {}
        }
        *level = env.tick();
    }
    // No step is larger than the attack's own: 1 / 480 per frame.
    let (step, at) = max_step(0.0, &levels);
    assert!(step <= 1.0 / 480.0 + 1e-6, "a step of {step} at frame {at}");
    assert!(levels[6_999] > 0.01 && levels[7_000] > levels[6_999]);
}

#[test]
fn a_change_of_settings_is_taken_up_without_a_step() {
    let mut env = Envelope::new(48_000);
    env.set(0.01, 0.2, 0.5, 0.5);
    env.gate(true);
    let mut levels = vec![0.0f32; 30_000];
    for (n, level) in levels.iter_mut().enumerate() {
        if n == 3_000 {
            env.set(0.01, 0.02, 0.9, 0.5); // a new decay and a higher sustain, in the middle of the decay
        }
        if n == 20_000 {
            env.set(f32::NAN, f32::NAN, f32::NAN, 0.1); // only the release changes
            env.gate(false);
        }
        *level = env.tick();
    }
    // The steepest part is the start of the new, short decay: 0.32 times 0.0072 per frame.
    assert!(max_step(0.0, &levels).0 <= 0.0025);
    assert!((levels[19_999] - 0.9).abs() < 1e-4);
    // 100 ms after the key went up the level is 60 dB down.
    assert!((util::db(f64::from(levels[24_799] / levels[19_999])) + 60.0).abs() < 0.05);
}

#[test]
fn envelope_times_are_brought_into_range() {
    let mut env = Envelope::new(48_000);
    env.set(0.0, 0.0, 7.0, -3.0);
    env.gate(true);
    assert!((24..=25).contains(&frames_until(&mut env, 100, |level| level == 1.0))); // 0.5 ms
    env.tick();
    assert_eq!(env.level(), 1.0); // sustain 7 counts as 1
    env.gate(false);
    assert!(frames_until(&mut env, 1_000, |level| level == 0.0) < 100); // 1 ms to -60 dB
}

#[test]
fn tick_and_process_give_the_same_bits() {
    // Envelope.
    let (mut a, mut b) = (Envelope::new(48_000), Envelope::new(48_000));
    a.gate(true);
    b.gate(true);
    let mut block = vec![0.0f32; 9_000];
    let (first, second) = block.split_at_mut(4_321);
    a.process(first);
    a.gate(false);
    a.process(second);
    let single: Vec<f32> = (0..9_000)
        .map(|n| {
            if n == 4_321 {
                b.gate(false);
            }
            b.tick()
        })
        .collect();
    assert_eq!(block, single);

    // LFO, in every shape.
    for shape in [LfoShape::Sine, LfoShape::Triangle, LfoShape::Square] {
        let (mut a, mut b) = (Lfo::new(48_000, shape), Lfo::new(48_000, shape));
        let mut block = vec![0.0f32; 3_000];
        for piece in block.chunks_mut(77) {
            a.process(6.3, piece);
        }
        assert_eq!(block, (0..3_000).map(|_| b.tick(6.3)).collect::<Vec<f32>>());
    }

    // Glide.
    let (mut a, mut b) = (Glide::new(48_000, 0.01, 0.0), Glide::new(48_000, 0.01, 0.0));
    let mut block = vec![0.0f32; 1_000];
    for piece in block.chunks_mut(33) {
        a.process(5.0, piece);
    }
    assert_eq!(block, (0..1_000).map(|_| b.tick(5.0)).collect::<Vec<f32>>());

    // Noise.
    let (mut a, mut b) = (Noise::new(4), Noise::new(4));
    let mut block = vec![0.0f32; 1_000];
    for piece in block.chunks_mut(41) {
        a.process(piece);
    }
    assert_eq!(block, (0..1_000).map(|_| b.tick()).collect::<Vec<f32>>());
}

#[test]
fn a_glide_arrives_on_time_and_exactly() {
    for rate in RATES {
        let mut glide = Glide::new(rate, 0.05, 60.0);
        let frames = (0.05 * rate as f32).round() as usize;
        let way: Vec<f32> = (0..frames + 10).map(|_| glide.tick(67.3)).collect();
        assert!(way[frames - 2] < 67.3 && way[frames - 1] == 67.3 && !glide.is_moving());
        // A straight line: every step is the same, to within rounding.
        let step = 7.3 / frames as f32;
        assert!(
            way.windows(2)
                .take(frames - 1)
                .all(|w| (w[1] - w[0] - step).abs() < 1e-4)
        );
        // A new target on the way starts from where the value is, with no step.
        let mut glide = Glide::new(rate, 0.05, 0.0);
        let mut last = 0.0;
        for n in 0..frames * 3 {
            let value = glide.tick(if n < frames / 2 { 1.0 } else { -1.0 });
            assert!((value - last).abs() <= 2.0 / frames as f32 + 1e-6);
            last = value;
        }
        assert_eq!(last, -1.0);
    }
    // No time is a jump, and what is not a number is ignored.
    let mut glide = Glide::new(48_000, 0.0, 1.0);
    assert_eq!(glide.tick(9.0), 9.0);
    assert_eq!(glide.tick(f32::NAN), 9.0);
    glide.jump(f32::INFINITY);
    glide.set_time(f32::NAN);
    assert_eq!(glide.tick(9.0), 9.0);
}

#[test]
fn the_lfo_has_the_set_speed_and_range() {
    for shape in [LfoShape::Sine, LfoShape::Triangle, LfoShape::Square] {
        let mut lfo = Lfo::new(48_000, shape);
        let wave: Vec<f32> = (0..480_000).map(|_| lfo.tick(5.0)).collect();
        let rises = wave
            .windows(2)
            .filter(|w| w[0] <= 0.0 && w[1] > 0.0)
            .count();
        assert!(
            (49..=51).contains(&rises),
            "{shape:?}: {rises} cycles in ten seconds"
        );
        assert!(wave.iter().all(|x| x.abs() <= 1.0) && util::peak(&wave) > 0.999);
        // A quarter of a cycle in, each shape is at its top.
        assert!(wave[2_400] > 0.999, "{shape:?}");
        lfo.reset();
        assert_eq!(lfo.tick(5.0), wave[0]);
    }
    let mut lfo = Lfo::new(48_000, LfoShape::Sine);
    lfo.tick(5.0);
    let held = lfo.tick(f32::NAN);
    assert_eq!(lfo.tick(-3.0), held); // it stands still
    assert!(lfo.tick(f32::INFINITY).is_finite());
}

#[test]
fn noise_repeats_from_its_seed_and_is_even() {
    let take = |seed| {
        let mut noise = Noise::new(seed);
        (0..100_000).map(|_| noise.tick()).collect::<Vec<f32>>()
    };
    assert_eq!(take(1), take(1));
    for seed in [0u32, 1, 2, 3, u32::MAX, 0x1234_5678] {
        let x = take(seed);
        assert!(x.iter().all(|v| (-1.0..1.0).contains(v)));
        let mean = x.iter().map(|v| f64::from(*v)).sum::<f64>() / x.len() as f64;
        let power = x.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>() / x.len() as f64;
        // Even between -1 and 1: no offset, and a mean square of a third.
        assert!(
            mean.abs() < 0.01 && (power - 1.0 / 3.0).abs() < 0.01,
            "seed {seed}: {mean} {power}"
        );
        // One sample says nothing about the next.
        let pairs = x
            .windows(2)
            .map(|w| f64::from(w[0]) * f64::from(w[1]))
            .sum::<f64>()
            / x.len() as f64;
        assert!(pairs.abs() < 0.01, "seed {seed}: {pairs}");
    }
    // Voices with seeds 0, 1, 2 do not make the same noise.
    assert_ne!(take(0)[..8], take(1)[..8]);
    assert_ne!(take(1)[..8], take(2)[..8]);
}

#[test]
fn a_table_row_spreads_the_knob_over_its_range() {
    let cutoff = Param::log("cutoff", "Cutoff", 20.0, 20_000.0, 2_000.0, Unit::Hertz);
    let volume = Param::linear("volume", "Volume", 0.0, 1.0, 0.8, Unit::Percent);
    let shape = Param::choice("shape", "Shape", &["Sine", "Triangle", "Saw", "Pulse"], 2);
    assert_eq!(
        (cutoff.value_at(0.0), cutoff.value_at(1.0)),
        (20.0, 20_000.0)
    );
    assert!((cutoff.value_at(1.0 / 3.0) - 200.0).abs() < 0.01); // a third of the way is one of three decades
    assert_eq!(volume.value_at(0.25), 0.25);
    assert_eq!(
        (shape.min, shape.max, shape.default, shape.curve),
        (0.0, 3.0, 2.0, Curve::Steps)
    );
    assert_eq!(
        (
            shape.value_at(0.4),
            shape.value_at(0.6),
            shape.value_at(1.0)
        ),
        (1.0, 2.0, 3.0)
    );
    for param in [cutoff, volume, shape] {
        // A choice has only four places; the others have every place.
        let places = if param.curve == Curve::Steps { 4 } else { 11 };
        for place in 0..places {
            let position = place as f32 / (places - 1) as f32;
            let back = param.position_of(param.value_at(position));
            assert!(
                (back - position).abs() < 1e-5,
                "{}: {position} came back as {back}",
                param.id
            );
        }
        // Out of range, and not a number.
        assert_eq!(param.value_at(-1.0), param.min);
        assert_eq!(param.value_at(f32::NAN), param.min);
        assert_eq!(param.in_range(1e9), param.max);
        assert_eq!(param.in_range(f32::NAN), param.default);
        assert_eq!(param.position_of(-1e9), 0.0);
    }
}

#[test]
fn controls_glide_to_what_was_set() {
    let table = [
        Param::linear("volume", "Volume", 0.0, 1.0, 0.8, Unit::Percent),
        Param::log("cutoff", "Cutoff", 20.0, 20_000.0, 2_000.0, Unit::Hertz),
    ];
    let mut controls = Params::new(48_000, &table);
    assert_eq!(
        (controls.index("cutoff"), controls.index("nothing")),
        (Some(1), None)
    );
    // Before the first frame a setting holds at once.
    assert!(controls.set(1, 500.0));
    assert_eq!(controls.tick(), &[0.8, 500.0]);
    // After that it is reached in 20 ms: 960 frames, in equal steps.
    assert!(controls.set(0, 0.2));
    assert!(controls.set_position(1, 1.0));
    let mut last = 0.8;
    for n in 1..=960 {
        let now = controls.tick()[0];
        assert!((last - now - 0.6 / 960.0).abs() < 1e-5, "frame {n}");
        last = now;
    }
    assert_eq!(controls.tick(), &[0.2, 20_000.0]);
    assert!(!controls.is_moving());
    assert_eq!(
        (controls.get(0), controls.get(1), controls.get(2)),
        (0.2, 20_000.0, 0.0)
    );
    assert_eq!(controls.position(1), 1.0);
    // What cannot be set changes nothing.
    assert!(
        !controls.set(2, 1.0) && !controls.set(0, f32::NAN) && !controls.set_position(0, f32::NAN)
    );
    assert!(controls.set(0, 55.0));
    assert_eq!(controls.get(0), 1.0);
}
