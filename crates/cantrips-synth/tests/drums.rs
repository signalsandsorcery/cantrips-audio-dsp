//! The three drums: what each one does, measured.

mod util;

use cantrips_synth::{Hat, Instrument, Kick, Note, NoteId, Param, Playing, Snare, Voice, render};
use util::{db, fingerprint, level_at, max_step, peak, spectrum};

/// The sample rates a drum must be the same drum at.
const RATES: [u32; 3] = [44_100, 48_000, 96_000];
/// How long a drum takes to come up, in seconds, as the crate has it.
const RISE: f32 = 0.001;

fn defaults<const N: usize>(table: [Param; N]) -> [f32; N] {
    table.map(|control| control.default)
}

/// One hit at full velocity, until the drum is silent.
fn hit<V: Voice>(voice: &mut V, rate: u32, controls: &[f32]) -> Vec<f32> {
    let note = Note {
        key: 60.0,
        velocity: 1.0,
        held: 0.0,
        most: 10.0,
    };
    let [left, right] = render(voice, rate, note, controls);
    assert_eq!(left, right, "a drum is in the middle");
    left
}

/// What a voice is told about a note.
fn playing(key: f32, velocity: f32) -> Playing {
    Playing {
        key,
        pitch: key,
        hz: cantrips_synth::hz(key),
        velocity,
    }
}

/// The root of the mean of the squares, in dB.
fn rms_db(x: &[f32]) -> f64 {
    let sum: f64 = x.iter().map(|v| f64::from(*v).powi(2)).sum();
    10.0 * (sum / x.len() as f64).max(1e-300).log10()
}

/// How often the wave goes up through 0.
fn turns(x: &[f32]) -> usize {
    x.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count()
}

/// The frames of `seconds` at `rate`.
fn frames(seconds: f32, rate: u32) -> usize {
    (seconds * rate as f32) as usize
}

/// What every drum must do: nothing before a hit, then ring for about its decay, then exact silence.
fn rings_and_ends<V: Voice>(mut drum: V, rate: u32, controls: &[f32], decay: f32, name: &str) {
    assert!(drum.is_silent(), "{name}: silent when new");
    assert_eq!(drum.level(), 0.0);
    for _ in 0..100 {
        assert_eq!(drum.tick(&playing(60.0, 1.0), controls), [0.0, 0.0]);
    }
    let x = hit(&mut drum, rate, controls);
    // Sixty decibels in the decay, and the last forty in two thirds of it more.
    let whole = RISE + decay * 5.0 / 3.0;
    let length = x.len() as f32 / rate as f32;
    assert!(
        length > 0.97 * whole && length < 1.03 * whole + 0.001,
        "{name} at {rate}: {length} s, not about {whole}"
    );
    assert_eq!(x.last(), Some(&0.0));
    assert!(x.iter().all(|v| v.is_finite()) && peak(&x) > 0.2);
    // The first sample is far under the largest: a drum comes up, it does not jump.
    assert!(x[0].abs() < 0.1 * peak(&x), "{name}: begins on {}", x[0]);
    assert!(
        drum.is_silent() && drum.level() == 0.0,
        "{name}: silent after"
    );
    assert_eq!(drum.tick(&playing(60.0, 1.0), controls), [0.0, 0.0]);
}

#[test]
fn a_drum_is_silent_until_it_is_hit_and_ends_by_itself() {
    for rate in RATES {
        for decay in [0.05, 0.4] {
            let mut kick = defaults(Kick::TABLE);
            kick[Kick::DECAY] = decay;
            rings_and_ends(Kick::new(rate), rate, &kick, decay, "kick");
            let mut snare = defaults(Snare::TABLE);
            snare[Snare::DECAY] = decay;
            rings_and_ends(Snare::new(rate, 1), rate, &snare, decay, "snare");
            let mut hat = defaults(Hat::TABLE);
            hat[Hat::DECAY] = decay;
            rings_and_ends(Hat::new(rate, 2), rate, &hat, decay, "hat");
        }
    }
}

#[test]
fn a_drum_comes_up_in_a_millisecond() {
    // A kick that stays on 100 Hz and has no beater: a sine times its level. The level of sample n is n + 1
    // parts of 48, so after half a millisecond it is at 25/48, and after a whole one it is at the top.
    let mut controls = defaults(Kick::TABLE);
    (
        controls[Kick::TUNE],
        controls[Kick::DROP],
        controls[Kick::CLICK],
    ) = (100.0, 0.0, 0.0);
    let x = hit(&mut Kick::new(48_000), 48_000, &controls);
    let turn = |frame: f32| (std::f32::consts::TAU * 100.0 * frame / 48_000.0).sin();
    let wanted = 25.0 / 48.0 * turn(24.0) / turn(48.0);
    assert!(
        (x[24] / x[48] - wanted).abs() < 0.002,
        "{} and not {wanted}",
        x[24] / x[48]
    );
    // The noisy ones come up as fast: in the first quarter of the millisecond they are far under their top.
    let hat = hit(&mut Hat::new(48_000, 0), 48_000, &[]);
    assert!(peak(&hat[..12]) < 0.3 * peak(&hat[..96]));
}

#[test]
fn a_drum_that_is_put_back_is_silent_at_once() {
    fn check<V: Voice>(mut drum: V, name: &str) {
        let note = playing(60.0, 1.0);
        drum.start(&note);
        let sound: Vec<f32> = (0..20).map(|_| drum.tick(&note, &[])[0]).collect();
        assert!(peak(&sound) > 0.01, "{name}: it sounds");
        drum.reset();
        assert!(drum.is_silent() && drum.level() == 0.0, "{name}");
        for _ in 0..200 {
            assert_eq!(
                drum.tick(&note, &[]),
                [0.0, 0.0],
                "{name}: after it was put back"
            );
        }
    }
    // The kick with all of its beater: put back in the middle of the beater's millisecond.
    check(Kick::new(48_000), "kick");
    check(Snare::new(48_000, 0), "snare");
    check(Hat::new(48_000, 0), "hat");
}

#[test]
fn the_kicks_pitch_begins_high_and_falls_to_its_tune_in_the_time_that_is_set() {
    let (tune, drop, drop_time) = (100.0f64, 36.0f64, 0.1f64);
    for rate in RATES {
        let mut controls = defaults(Kick::TABLE);
        controls[Kick::TUNE] = tune as f32;
        controls[Kick::DROP] = drop as f32;
        controls[Kick::DROP_TIME] = drop_time as f32;
        controls[Kick::DECAY] = 2.0;
        controls[Kick::CLICK] = 0.0;
        let x = hit(&mut Kick::new(rate), rate, &controls);
        // The pitch at a time: the distance to the tune is a tenth after every drop time.
        let hz = |seconds: f64| tune * 2f64.powf(drop / 12.0 * 10f64.powf(-seconds / drop_time));
        let expected = |from: usize, to: usize| -> f64 {
            (from..to)
                .map(|n| hz(n as f64 / f64::from(rate)) / f64::from(rate))
                .sum()
        };
        // It begins three octaves up: the first half wave is as short as one of 800 Hz, give or take the fall.
        let first_half = x
            .windows(2)
            .position(|w| w[0] > 0.0 && w[1] <= 0.0)
            .unwrap();
        let at_800 = f64::from(rate) / 1_600.0;
        assert!(
            (first_half as f64) > 0.95 * at_800 && (first_half as f64) < 1.15 * at_800,
            "at {rate}: the first half wave is {first_half} frames"
        );
        // The waves in the first drop time and in the second.
        for (from, to) in [(0.0, 0.1), (0.1, 0.2), (0.2, 0.4)] {
            let (from, to) = (frames(from, rate), frames(to, rate));
            let (counted, wanted) = (turns(&x[from..to]) as f64, expected(from, to));
            assert!(
                (counted - wanted).abs() <= 1.0,
                "at {rate}, {from}..{to}: {counted}, not {wanted}"
            );
        }
        // And then it is on its tune: 100 waves in a second.
        let (from, to) = (frames(0.5, rate), frames(1.5, rate));
        let counted = turns(&x[from..to]);
        assert!(
            (99..=101).contains(&counted),
            "at {rate}: {counted} waves in a second"
        );
    }
}

#[test]
fn the_kicks_beater_is_a_short_bump_as_high_as_click_says() {
    for rate in RATES {
        let with = |click: f32| {
            let mut controls = defaults(Kick::TABLE);
            controls[Kick::CLICK] = click;
            hit(&mut Kick::new(rate), rate, &controls)
        };
        let (none, half, full) = (with(0.0), with(0.5), with(1.0));
        assert_eq!(none[0], 0.0, "without the beater the drum begins on 0");
        let bump = |x: &[f32]| -> Vec<f32> { x.iter().zip(&none).map(|(a, b)| a - b).collect() };
        let (half, full) = (bump(&half), bump(&full));
        // It is there in the first milliseconds and gone after five.
        let end = frames(0.005, rate);
        assert!(
            peak(&full[end..]) < 1e-4 && peak(&full[..end]) > 0.15,
            "at {rate}"
        );
        // A millisecond long: at its half height for about that time.
        let high = full.iter().filter(|v| **v > 0.5 * peak(&full)).count() as f32 / rate as f32;
        assert!((0.000_8..0.001_3).contains(&high), "at {rate}: {high} s");
        // Half the click is half the bump.
        assert!((peak(&half) / peak(&full) - 0.5).abs() < 0.01);
        // And it is as high at every rate.
        assert!(
            (peak(&full) - 0.23).abs() < 0.02,
            "at {rate}: {}",
            peak(&full)
        );
    }
}

/// The largest step when a drum is hit a second time while it rings, over many moments for the second hit.
fn worst_step_of_a_second_hit<V: Voice>(mut make: impl FnMut() -> V, controls: &[f32]) -> f32 {
    let note = playing(60.0, 1.0);
    (0..40)
        .map(|n| {
            let mut drum = make();
            drum.start(&note);
            let first: Vec<f32> = (0..900 + 13 * n)
                .map(|_| drum.tick(&note, controls)[0])
                .collect();
            drum.start(&note);
            let second: Vec<f32> = (0..200).map(|_| drum.tick(&note, controls)[0]).collect();
            max_step(*first.last().unwrap(), &second).0
        })
        .fold(0.0, f32::max)
}

#[test]
fn a_hit_makes_no_step_also_on_a_drum_that_still_rings() {
    let rate = 48_000;
    let rise_frames = RISE * rate as f32;

    let mut kick = defaults(Kick::TABLE);
    kick[Kick::CLICK] = 0.0;
    let alone = hit(&mut Kick::new(rate), rate, &kick);
    let (step, _) = max_step(0.0, &alone);
    // A sine of at most 200 Hz, four times the tune: no step is larger than its steepest place.
    let steepest = peak(&alone) * std::f32::consts::TAU * 200.0 / rate as f32;
    // And while the level comes up, it adds what it rises by in a frame.
    let bound = 1.05 * (steepest + peak(&alone) / rise_frames);
    assert!(
        step < bound,
        "the kick alone: {step}, a sine that comes up has {bound}"
    );
    // Hit again while it rings, the level comes up in a millisecond from where it is.
    let again = worst_step_of_a_second_hit(|| Kick::new(rate), &kick);
    assert!(
        again < step + 1.2 * peak(&alone) / rise_frames,
        "the kick again: {again}"
    );

    let mut snare = defaults(Snare::TABLE);
    snare[Snare::WIRES] = 0.0;
    let alone = hit(&mut Snare::new(rate, 0), rate, &snare);
    let (step, _) = max_step(0.0, &alone);
    let again = worst_step_of_a_second_hit(|| Snare::new(rate, 0), &snare);
    assert!(
        again < step + 1.2 * peak(&alone) / rise_frames,
        "the snare again: {again}"
    );
}

#[test]
fn the_snare_has_two_tones_and_they_die_in_half_the_time_of_the_wires() {
    let rate = 48_000;
    let mut controls = defaults(Snare::TABLE);
    controls[Snare::TUNE] = 200.0;
    controls[Snare::DECAY] = 0.6;
    controls[Snare::WIRES] = 0.0;
    let skin = hit(&mut Snare::new(rate, 0), rate, &controls);
    // The lower tone where it is set, the upper one at 330/180 of it and half as high, and nothing between.
    // A stretch long enough to tell 367 Hz from 400 Hz.
    let part = &skin[..32_768];
    let level = |hz: f64| level_at(part, hz, rate);
    let (lower, upper, between) = (level(200.0), level(200.0 * 330.0 / 180.0), level(280.0));
    assert!(
        (upper / lower - 0.5).abs() < 0.05,
        "{upper} against {lower}"
    );
    assert!(
        db(between / lower) < -40.0,
        "{} dB between the two",
        db(between / lower)
    );
    // The tones fall by 60 dB in half the decay: by 30 dB in 150 ms.
    let at = |x: &[f32], seconds: f32| rms_db(&x[frames(seconds, rate)..][..960]);
    let fell = at(&skin, 0.05) - at(&skin, 0.2);
    assert!((fell - 30.0).abs() < 1.0, "the tones fell by {fell} dB");
    // The wires fall by 60 dB in the decay: by 30 dB in 300 ms.
    controls[Snare::WIRES] = 1.0;
    let wires = hit(&mut Snare::new(rate, 0), rate, &controls);
    let fell = at(&wires, 0.05) - at(&wires, 0.35);
    assert!((fell - 30.0).abs() < 1.5, "the wires fell by {fell} dB");
    // With the wires at 1 there is no tone left in it.
    let tone = level_at(&wires[..32_768], 200.0, rate);
    assert!(db(tone / lower) < -15.0, "{} dB of tone", db(tone / lower));
    // And the wires are noise above the colour: far less below it.
    let bins = spectrum(&wires[..8_192]);
    let band = |from: f64, to: f64| -> f64 {
        let bin = |hz: f64| (hz * 8_192.0 / f64::from(rate)) as usize;
        let sum: f64 = bins[bin(from)..bin(to)].iter().map(|v| v * v).sum();
        10.0 * (sum / (to - from)).log10()
    };
    assert!(band(100.0, 500.0) < band(3_000.0, 8_000.0) - 20.0);
}

#[test]
fn the_decay_is_the_time_in_which_the_level_falls_by_60_db() {
    for rate in RATES {
        let at =
            |x: &[f32], seconds: f32| rms_db(&x[frames(seconds, rate)..][..frames(0.02, rate)]);
        let mut kick = defaults(Kick::TABLE);
        (kick[Kick::TUNE], kick[Kick::DROP], kick[Kick::DECAY]) = (100.0, 0.0, 0.4);
        let x = hit(&mut Kick::new(rate), rate, &kick);
        let fell = at(&x, 0.02) - at(&x, 0.22);
        assert!(
            (fell - 30.0).abs() < 0.3,
            "the kick at {rate} fell by {fell} dB in half its decay"
        );
        let mut hat = defaults(Hat::TABLE);
        hat[Hat::DECAY] = 0.4;
        let x = hit(&mut Hat::new(rate, 0), rate, &hat);
        let fell = at(&x, 0.02) - at(&x, 0.22);
        assert!(
            (fell - 30.0).abs() < 1.5,
            "the hat at {rate} fell by {fell} dB in half its decay"
        );
    }
}

#[test]
fn the_hat_lies_above_its_colour() {
    let rate = 48_000;
    for metal in [0.0, 1.0] {
        let mut controls = defaults(Hat::TABLE);
        (
            controls[Hat::DECAY],
            controls[Hat::COLOUR],
            controls[Hat::METAL],
        ) = (1.0, 10_000.0, metal);
        let x = hit(&mut Hat::new(rate, 0), rate, &controls);
        let bins = spectrum(&x[..16_384]);
        let band = |from: f64, to: f64| -> f64 {
            let bin = |hz: f64| (hz * 16_384.0 / f64::from(rate)) as usize;
            let sum: f64 = bins[bin(from)..bin(to)].iter().map(|v| v * v).sum();
            10.0 * (sum / (to - from)).log10()
        };
        let (low, high) = (band(500.0, 3_000.0), band(10_000.0, 14_000.0));
        assert!(
            low < high - 20.0,
            "metal {metal}: {low} dB below the colour, {high} dB above"
        );
    }
}

#[test]
fn the_hats_metal_is_six_squares_that_begin_alike_at_every_hit() {
    let rate = 48_000;
    let mut controls = defaults(Hat::TABLE);
    (
        controls[Hat::DECAY],
        controls[Hat::COLOUR],
        controls[Hat::METAL],
    ) = (1.0, 5_000.0, 1.0);
    let mut hat = Hat::new(rate, 0);
    let x = hit(&mut hat, rate, &controls);
    // Every odd overtone of the six between 6 and 9 kHz, and the widest gap between two of them.
    let squares = [211.0, 277.0, 349.0, 463.0, 607.0, 797.0];
    let mut lines: Vec<(f64, usize)> = Vec::new();
    for (which, hz) in squares.into_iter().enumerate() {
        lines.extend(
            (1..100)
                .step_by(2)
                .map(|n| (hz * f64::from(n), which))
                .filter(|l| l.0 > 6_000.0 && l.0 < 9_000.0),
        );
    }
    lines.sort_by(|a, b| a.0.total_cmp(&b.0));
    let gap = lines
        .windows(2)
        .max_by(|a, b| (a[1].0 - a[0].0).total_cmp(&(b[1].0 - b[0].0)))
        .unwrap();
    assert!(gap[1].0 - gap[0].0 > 80.0);
    let part = &x[2_048..][..16_384];
    let quiet = level_at(part, (gap[0].0 + gap[1].0) / 2.0, rate);
    // Each square has an overtone there that stands alone, and it is far above the gap.
    for (which, square) in squares.into_iter().enumerate() {
        let alone = lines.iter().enumerate().find(|(n, line)| {
            line.1 == which
                && (*n == 0 || line.0 - lines[n - 1].0 > 45.0)
                && (*n + 1 == lines.len() || lines[n + 1].0 - line.0 > 45.0)
        });
        let (_, line) =
            alone.unwrap_or_else(|| panic!("no overtone of square {which} stands alone"));
        let level = level_at(part, line.0, rate);
        assert!(
            db(level / quiet) > 20.0,
            "the square of {square} Hz at {}: {} dB",
            line.0,
            db(level / quiet)
        );
    }
    // A second hit on the silent hat is the same, bit for bit. With noise in it, it is not.
    assert_eq!(
        fingerprint(&hit(&mut hat, rate, &controls)),
        fingerprint(&x)
    );
    controls[Hat::METAL] = 0.5;
    let (first, second) = (
        hit(&mut hat, rate, &controls),
        hit(&mut hat, rate, &controls),
    );
    assert_ne!(fingerprint(&first), fingerprint(&second));
}

/// While Metal is 0 the six squares stand still, which is most of what a hat costs. So a hat whose Metal is
/// turned up later has the same metal in it as one whose Metal is turned up earlier, only later.
#[test]
fn the_hats_squares_stand_still_while_metal_is_0() {
    let note = playing(60.0, 1.0);
    // The metal of a long hat, with the level it has at each frame divided out, from the frame Metal goes to 1.
    let metal_from = |turn: usize| -> Vec<f32> {
        let mut hat = Hat::new(48_000, 0);
        hat.start(&note);
        (0..turn + 2_400)
            .map(|n| {
                let metal = if n < turn { 0.0 } else { 1.0 };
                hat.tick(&note, &[1.0, 8_000.0, metal])[0] / hat.level()
            })
            .skip(turn)
            .collect()
    };
    let (early, late) = (metal_from(1_000), metal_from(1_700));
    // After a few milliseconds nothing of the noise is left in the filters.
    let high = peak(&early[300..]);
    assert!(high > 0.3, "{high}");
    for n in 300..2_400 {
        assert!(
            (early[n] - late[n]).abs() < 1e-3 * high,
            "frame {n}: {} and {}",
            early[n],
            late[n]
        );
    }
}

/// An instrument moves a control in small steps. So Metal turned up in the middle of a hit brings the squares in
/// with no step higher than those the noise had just before.
#[test]
fn metal_turned_up_in_the_middle_of_a_hit_makes_no_click() {
    let step = |x: &[f32]| {
        x.windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0, f32::max)
    };
    for turn in [3_000usize, 4_800, 5_555, 7_001] {
        let mut hats = Instrument::new(48_000, &Hat::TABLE, 1, |n| Hat::new(48_000, n))
            .unwrap()
            .without_limiter();
        assert!(hats.set(Hat::DECAY, 1.0));
        assert!(hats.note_on(NoteId(1), 60.0, 1.0, 0));
        assert!(hats.set_at(Hat::METAL, 1.0, turn));
        let (mut left, mut right) = (vec![0.0f32; 14_400], vec![0.0f32; 14_400]);
        hats.process(&mut left, &mut right);
        let (before, at) = (
            step(&left[turn - 960..turn]),
            step(&left[turn - 1..turn + 1_920]),
        );
        assert!(before > 0.1, "{before}");
        assert!(at < 1.25 * before, "turned at {turn}: {at} after {before}");
        // And the metal is there afterwards.
        assert!(hats.get(Hat::METAL) == 1.0 && peak(&left[turn + 1_920..]) > 0.1);
    }
}

#[test]
fn every_hit_on_a_silent_kick_is_the_same_and_so_are_the_snares_tones() {
    for rate in RATES {
        let controls = defaults(Kick::TABLE);
        let mut kick = Kick::new(rate);
        let first = hit(&mut kick, rate, &controls);
        assert_eq!(
            fingerprint(&hit(&mut kick, rate, &controls)),
            fingerprint(&first)
        );
        assert_eq!(
            fingerprint(&hit(&mut Kick::new(rate), rate, &controls)),
            fingerprint(&first)
        );

        let mut controls = defaults(Snare::TABLE);
        controls[Snare::WIRES] = 0.0;
        let mut snare = Snare::new(rate, 0);
        // The noise goes on and is multiplied by 0, so a silent sample can be 0 with either sign.
        let first = hit(&mut snare, rate, &controls);
        assert_eq!(hit(&mut snare, rate, &controls), first);
    }
}

#[test]
fn a_control_that_is_missing_or_no_number_is_its_default_and_one_out_of_range_is_brought_in() {
    fn check<V: Voice, const N: usize>(make: impl Fn() -> V, table: [Param; N], name: &str) {
        let print = |controls: &[f32]| fingerprint(&hit(&mut make(), 48_000, controls));
        let usual = print(&defaults(table));
        assert_eq!(print(&[]), usual, "{name}: no controls");
        assert_eq!(print(&[f32::NAN; N]), usual, "{name}: no numbers");
        assert_eq!(
            print(&defaults(table)[..1]),
            usual,
            "{name}: only the first"
        );
        assert_eq!(
            print(&[f32::INFINITY; N]),
            print(&table.map(|c| c.max)),
            "{name}: too high"
        );
        assert_eq!(
            print(&[-f32::INFINITY; N]),
            print(&table.map(|c| c.min)),
            "{name}: too low"
        );
        assert_ne!(print(&table.map(|c| c.max)), print(&table.map(|c| c.min)));
    }
    check(|| Kick::new(48_000), Kick::TABLE, "kick");
    check(|| Snare::new(48_000, 3), Snare::TABLE, "snare");
    check(|| Hat::new(48_000, 3), Hat::TABLE, "hat");
}

#[test]
fn every_control_changes_the_sound() {
    fn check<V: Voice, const N: usize>(make: impl Fn() -> V, table: [Param; N], name: &str) {
        let usual = fingerprint(&hit(&mut make(), 48_000, &defaults(table)));
        for n in 0..N {
            for end in [table[n].min, table[n].max] {
                let mut controls = defaults(table);
                controls[n] = end;
                let other = fingerprint(&hit(&mut make(), 48_000, &controls));
                assert!(
                    end == table[n].default || other != usual,
                    "{name}: {} at {end}",
                    table[n].id
                );
            }
        }
    }
    check(|| Kick::new(48_000), Kick::TABLE, "kick");
    check(|| Snare::new(48_000, 3), Snare::TABLE, "snare");
    check(|| Hat::new(48_000, 3), Hat::TABLE, "hat");
}

#[test]
fn the_velocity_is_the_level_and_the_key_changes_nothing() {
    fn check<V: Voice>(make: impl Fn() -> V, name: &str) {
        let played = |key: f32, velocity: f32| {
            let note = Note {
                key,
                velocity,
                held: 0.0,
                most: 10.0,
            };
            render(&mut make(), 48_000, note, &[])[0].clone()
        };
        let (full, half) = (played(60.0, 1.0), played(60.0, 0.5));
        assert!(
            full.iter().zip(&half).all(|(a, b)| 0.5 * a == *b),
            "{name}: half the velocity"
        );
        assert_eq!(played(24.0, 1.0), full, "{name}: another key");
        assert_eq!(
            played(60.0, 2.0),
            full,
            "{name}: more than all the velocity"
        );
    }
    check(|| Kick::new(48_000), "kick");
    check(|| Snare::new(48_000, 3), "snare");
    check(|| Hat::new(48_000, 3), "hat");
}

/// The largest samples of 200 hits, five each on 40 drums, sorted.
fn peaks<V: Voice>(make: impl Fn(usize) -> V, rate: u32, controls: &[f32]) -> Vec<f32> {
    let mut all: Vec<f32> = (0..40)
        .flat_map(|seed| {
            let mut drum = make(seed);
            (0..5)
                .map(|_| peak(&hit(&mut drum, rate, controls)))
                .collect::<Vec<_>>()
        })
        .collect();
    all.sort_by(f32::total_cmp);
    all
}

#[test]
fn at_their_defaults_the_drums_are_as_high_as_each_other_half_of_full_level() {
    let apart = |x: f32| f64::from(x / 0.5).log10() * 20.0;
    for rate in RATES {
        // The kick has no noise in it: every hit is the same.
        let kick = peaks(|_| Kick::new(rate), rate, &defaults(Kick::TABLE));
        assert!(
            apart(kick[0]).abs() < 0.05 && kick[0] == kick[199],
            "the kick at {rate}: {}",
            kick[0]
        );
        // The snare and the hat: the middle of many hits, and how far a hit goes from it.
        let snare = peaks(|seed| Snare::new(rate, seed), rate, &defaults(Snare::TABLE));
        let hat = peaks(|seed| Hat::new(rate, seed), rate, &defaults(Hat::TABLE));
        println!(
            "at {rate}: snare {:+.2} dB ({:+.2} to {:+.2}), hat {:+.2} dB ({:+.2} to {:+.2})",
            apart(snare[100]),
            apart(snare[0]),
            apart(snare[199]),
            apart(hat[100]),
            apart(hat[0]),
            apart(hat[199]),
        );
        assert!(
            (apart(snare[100]) - [0.0, 0.0, 0.34][RATES.iter().position(|r| *r == rate).unwrap()])
                .abs()
                < 0.15,
            "the snare at {rate}: {}",
            snare[100]
        );
        assert!(apart(snare[0]) > -3.0 && apart(snare[199]) < 3.0);
        if rate < 96_000 {
            assert!(
                apart(hat[100]).abs() < 0.3,
                "the hat at {rate}: {}",
                hat[100]
            );
            assert!(apart(hat[0]) > -3.5 && apart(hat[199]) < 3.5);
        } else {
            // More samples catch more of the peaks of a wave that lies this high.
            assert!(
                (1.0..1.6).contains(&apart(hat[100])),
                "the hat at {rate}: {}",
                hat[100]
            );
            assert!(apart(hat[0]) > -3.5 && apart(hat[199]) < 5.5);
        }
    }
}

#[test]
fn the_hats_metal_is_about_as_high_as_its_noise_and_half_of_each_is_as_loud_as_both() {
    let rate = 48_000;
    let with = |metal: f32| {
        let mut controls = defaults(Hat::TABLE);
        controls[Hat::METAL] = metal;
        controls
    };
    // The squares alone: every hit the same, and its largest sample near the middle of the noise's, 0.5.
    let squares = peak(&hit(&mut Hat::new(rate, 0), rate, &with(1.0)));
    assert!((squares - 0.5).abs() < 0.03, "the squares alone: {squares}");
    // The first 20 ms of 40 hits.
    let power = |metal: f32| {
        let all: Vec<f32> = (0..40)
            .flat_map(|seed| hit(&mut Hat::new(rate, seed), rate, &with(metal))[..960].to_vec())
            .collect();
        10f64.powf(rms_db(&all) / 10.0)
    };
    // Noise and squares have nothing in common, so half of each has half the power of each.
    let (half, both) = (power(0.5), (power(0.0) + power(1.0)) / 2.0);
    let apart = 10.0 * (half / both).log10();
    assert!(
        apart.abs() < 0.5,
        "half metal is {apart} dB from the mean of both"
    );
}

#[test]
fn the_noise_is_as_loud_at_every_sample_rate() {
    // The first 20 ms of 40 hits, each on a drum of its own.
    fn loudness<V: Voice>(make: impl Fn(u32, usize) -> V, rate: u32, controls: &[f32]) -> f64 {
        let all: Vec<f32> = (0..40)
            .flat_map(|seed| {
                hit(&mut make(rate, seed), rate, controls)[..frames(0.02, rate)].to_vec()
            })
            .collect();
        rms_db(&all)
    }
    let mut snare = defaults(Snare::TABLE);
    snare[Snare::WIRES] = 1.0;
    let hat = defaults(Hat::TABLE);
    let at = |rate: u32| {
        [
            loudness(Snare::new, rate, &snare),
            loudness(Hat::new, rate, &hat),
        ]
    };
    let usual = at(48_000);
    for rate in [44_100, 96_000] {
        for (drum, (here, there)) in at(rate).into_iter().zip(usual).enumerate() {
            assert!(
                (here - there).abs() < 0.5,
                "drum {drum} at {rate}: {here} dB, at 48 000 {there} dB"
            );
        }
    }
}

#[test]
fn any_block_size_gives_the_same_samples() {
    fn played<V: Voice, const N: usize>(
        make: impl Fn(usize) -> V,
        table: [Param; N],
        block: usize,
    ) -> u64 {
        let mut drums = Instrument::new(48_000, &table, 4, make)
            .unwrap()
            .without_limiter();
        for (n, frame) in [0usize, 5_000, 5_300, 11_111, 30_000]
            .into_iter()
            .enumerate()
        {
            assert!(drums.note_on(NoteId(n as u64), 60.0, 0.9 - 0.1 * n as f32, frame));
            assert!(drums.note_off(NoteId(n as u64), frame + 100));
        }
        // Every control on its way to its highest, from the middle of the second hit on.
        for (control, row) in table.iter().enumerate() {
            assert!(drums.set_at(control, row.max, 5_100));
        }
        let (left, right) = util::render(&mut drums, 48_000, block);
        assert_eq!(left, right);
        assert!(peak(&left[40_000..]) > 0.0 || peak(&left[..5_000]) > 0.1);
        fingerprint(&left)
    }
    for block in [1, 7, 64, 500] {
        assert_eq!(
            played(|_| Kick::new(48_000), Kick::TABLE, block),
            played(|_| Kick::new(48_000), Kick::TABLE, 48_000)
        );
        assert_eq!(
            played(|n| Snare::new(48_000, n), Snare::TABLE, block),
            played(|n| Snare::new(48_000, n), Snare::TABLE, 48_000)
        );
        assert_eq!(
            played(|n| Hat::new(48_000, n), Hat::TABLE, block),
            played(|n| Hat::new(48_000, n), Hat::TABLE, 48_000)
        );
    }
}

/// A program that plays these drums must not get others under it.
///
/// The drums use the kit's maths while they play, so their bits are the same everywhere only where that is the
/// portable one: this test looks only then, which is how the workspace is tested on every platform.
///
/// If this fails, a drum has changed. Do not write down a new number unless the change of sound is meant and
/// announced in the CHANGELOG.
#[test]
fn the_drums_are_the_ones_that_were_written_down() {
    if !cantrips::math::PORTABLE {
        println!("not looked at: this build has the system's maths");
        return;
    }
    let bits = |rate: u32| {
        [
            fingerprint(&hit(&mut Kick::new(rate), rate, &[])),
            fingerprint(&hit(&mut Snare::new(rate, 0), rate, &[])),
            fingerprint(&hit(&mut Hat::new(rate, 0), rate, &[])),
            fingerprint(&hit(&mut Hat::new(rate, 0), rate, &[0.3, 7_000.0, 1.0])),
        ]
    };
    assert_eq!(
        bits(44_100),
        [
            0x7b6a6a25b5ded45e,
            0x461778679da834e8,
            0x4d81db6fd76bc28a,
            0x88d7dd14b2acca76,
        ],
        "at 44 100 Hz"
    );
    assert_eq!(
        bits(48_000),
        [
            0xad741f06947f7e27,
            0xee931d3a7958752c,
            0x349d8495727a2e61,
            0x9cf2bce57770a29b,
        ],
        "at 48 000 Hz"
    );
}

#[test]
fn drums_stay_finite_and_healthy_from_4_khz_up_to_768_khz() {
    for rate in [4_000u32, 6_000, 8_000, 16_000, 352_800, 384_000, 768_000] {
        let kick = hit(&mut Kick::new(rate), rate, &defaults(Kick::TABLE));
        assert!(
            kick.iter().all(|v| v.is_finite()) && peak(&kick) > 0.2 && kick.last() == Some(&0.0),
            "kick at {rate}: peak {}",
            peak(&kick)
        );

        let snare = hit(&mut Snare::new(rate, 1), rate, &defaults(Snare::TABLE));
        assert!(
            snare.iter().all(|v| v.is_finite())
                && peak(&snare) > 0.15
                && snare.last() == Some(&0.0),
            "snare at {rate}: peak {}",
            peak(&snare)
        );

        for metal in [0.0f32, 0.5, 1.0] {
            for colour in [5_000.0f32, 8_000.0, 12_000.0] {
                let controls = [0.05, colour, metal];
                let hat = hit(&mut Hat::new(rate, 2), rate, &controls);
                assert!(
                    hat.iter().all(|v| v.is_finite())
                        && peak(&hat) > 0.08
                        && hat.last() == Some(&0.0),
                    "hat at {rate} (colour {colour}, metal {metal}): peak {}",
                    peak(&hat)
                );
            }
        }
    }
}
