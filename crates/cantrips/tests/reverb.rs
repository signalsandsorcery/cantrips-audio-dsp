//! What the reverb promises, heard from outside.

use cantrips::reverb::{Reverb, ReverbConfig, ReverbError};

const RATE: u32 = 48_000;
const ROOM: ReverbConfig = ReverbConfig {
    decay_ms: 1_500.0,
    damping: 0.0,
    pre_delay_ms: 0.0,
    mix: 1.0,
};

fn noise(count: usize, seed: u32) -> Vec<f32> {
    let mut state = seed;
    let next = |_| {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 8) as f32 / 8_388_608.0 - 1.0
    };
    (0..count).map(next).collect()
}

fn power(x: &[f32]) -> f64 {
    x.iter().map(|x| f64::from(*x) * f64::from(*x)).sum::<f64>() / x.len() as f64
}

fn db(ratio: f64) -> f64 {
    10.0 * ratio.log10()
}

/// The room's answer to a burst of noise that ends at frame `burst`.
fn tail(rate: u32, config: ReverbConfig, burst: usize, frames: usize) -> [Vec<f32>; 2] {
    let mut room = Reverb::new(rate, config).unwrap();
    let mut sides = [noise(burst, 3), noise(burst, 5)];
    sides.iter_mut().for_each(|side| side.resize(frames, 0.0));
    let [left, right] = &mut sides;
    room.process(left, right).unwrap();
    sides
}

#[test]
fn it_falls_by_60_db_in_the_decay_time_at_any_rate() {
    for rate in [22_050, 48_000, 96_000] {
        // The two shortest are shorter than the smears before the echoes would ring by themselves.
        for decay_ms in [100.0, 150.0, 400.0, 1_500.0, 6_000.0] {
            let second = rate as usize;
            let decay = (decay_ms * rate as f32 / 1_000.0) as usize;
            let config = ReverbConfig { decay_ms, ..ROOM };
            let [left, right] = tail(rate, config, second / 2, second + decay);
            // Two windows that lie half a decay time apart, after the last early echo.
            // A window is never shorter than the longest echo, or it would say how the echoes lie and not how they fall.
            let (from, long) = (second * 7 / 10, (decay / 8).max(second * 6 / 100));
            let at = |start: usize| {
                power(&left[start..start + long]) + power(&right[start..start + long])
            };
            let fell = db(at(from) / at(from + decay / 2));
            assert!(
                (fell - 30.0).abs() < 1.5,
                "{rate} Hz, {decay_ms} ms: {fell:.2} dB in half"
            );
        }
    }
}

#[test]
fn a_longer_decay_is_not_louder() {
    for decay_ms in [300.0, 1_500.0, 8_000.0] {
        let frames = RATE as usize * (3 + decay_ms as usize / 500);
        let (mut left, mut right) = (noise(frames, 7), noise(frames, 11));
        let went_in = power(&left);
        let config = ReverbConfig { decay_ms, ..ROOM };
        Reverb::new(RATE, config)
            .unwrap()
            .process(&mut left, &mut right)
            .unwrap();
        let from = frames - 2 * RATE as usize;
        for side in [&left, &right] {
            let louder = db(power(&side[from..]) / went_in);
            assert!(louder.abs() < 1.5, "{decay_ms} ms: {louder:.2} dB");
        }
    }
}

#[test]
fn the_sides_are_as_strong_as_each_other_and_do_not_say_the_same() {
    // The same sound on both sides comes back wide.
    let mut room = Reverb::new(RATE, ROOM).unwrap();
    let mut left = noise(RATE as usize, 9);
    let mut right = left.clone();
    room.process(&mut left, &mut right).unwrap();
    let (left, right) = (&left[24_000..], &right[24_000..]);
    assert!(db(power(left) / power(right)).abs() < 1.5);
    let both: f64 = left
        .iter()
        .zip(right)
        .map(|(l, r)| f64::from(l * r))
        .sum::<f64>();
    let alike = both / left.len() as f64 / (power(left) * power(right)).sqrt();
    assert!(alike.abs() < 0.3, "{alike:.2}");
}

#[test]
fn damping_takes_the_high_tones_first() {
    let high = |damping: f32| {
        let [left, _] = tail(RATE, ReverbConfig { damping, ..ROOM }, 24_000, 72_000);
        let late = &left[48_000..];
        // The difference of neighbours is what is high.
        let steps: Vec<f32> = late.windows(2).map(|w| w[1] - w[0]).collect();
        db(power(&steps) / power(late))
    };
    let (open, damped) = (high(0.0), high(0.6));
    assert!(damped < open - 12.0, "{open:.1} dB, damped {damped:.1} dB");
}

#[test]
fn the_pre_delay_holds_the_whole_room_back() {
    let first = |pre_delay_ms: f32| {
        let config = ReverbConfig {
            pre_delay_ms,
            ..ROOM
        };
        let mut room = Reverb::new(RATE, config).unwrap();
        let (mut left, mut right) = (vec![0.0; 24_000], vec![0.0; 24_000]);
        left[0] = 1.0;
        room.process(&mut left, &mut right).unwrap();
        left.iter().position(|x| *x != 0.0).unwrap()
    };
    // The room without a pre-delay waits one frame, which is within the 4,800.
    assert_eq!(first(100.0) - first(0.0), 4_799);
}

#[test]
fn mix_0_is_the_sound_itself_and_the_room_comes_to_rest() {
    let config = ReverbConfig { mix: 0.0, ..ROOM };
    let sound = noise(9_600, 1);
    let (mut left, mut right) = (sound.clone(), sound.clone());
    Reverb::new(RATE, config)
        .unwrap()
        .process(&mut left, &mut right)
        .unwrap();
    assert_eq!((&left, &right), (&sound, &sound));

    let config = ReverbConfig {
        decay_ms: 100.0,
        ..ROOM
    };
    // After 1.2 s a room of 0.1 s has lost 720 dB. That is still a number, so it is the room that calls it silence.
    let [left, right] = tail(RATE, config, 4_800, 96_000);
    assert!(
        left[62_400..]
            .iter()
            .chain(&right[62_400..])
            .all(|x| *x == 0.0)
    );
}

#[test]
fn any_block_size_gives_the_same_samples() {
    let render = |sizes: &[usize]| {
        let mut room = Reverb::new(RATE, ReverbConfig::DEFAULT).unwrap();
        let (mut left, mut right) = (noise(20_000, 2), noise(20_000, 4));
        let mut at = 0;
        for size in sizes.iter().cycle() {
            let end = (at + size).min(left.len());
            room.process(&mut left[at..end], &mut right[at..end])
                .unwrap();
            at = end;
            if at == left.len() {
                break;
            }
        }
        (left, right)
    };
    assert_eq!(render(&[20_000]), render(&[1, 127, 64, 333]));
}

#[test]
fn settings_change_without_a_click_and_never_make_it_grow() {
    let slow = |n: usize| (n as f32 * 0.01).sin() * 0.5;
    let run = |changing: bool| {
        let mut room = Reverb::new(RATE, ROOM).unwrap();
        let (mut step, mut last, mut most) = (0.0f32, 0.0f32, 0.0f32);
        for block in 0..1_500usize {
            if changing && block > 200 && block % 9 == 0 {
                room.set_config(ReverbConfig {
                    decay_ms: [100.0, 20_000.0, 900.0][block / 9 % 3],
                    damping: [0.0, 0.9][block / 9 % 2],
                    pre_delay_ms: 0.0,
                    mix: [1.0, 0.2, 0.6][block / 9 % 3],
                });
            }
            let mut left: [f32; 128] = std::array::from_fn(|n| slow(block * 128 + n));
            let mut right = left;
            room.process(&mut left, &mut right).unwrap();
            for x in left {
                if block > 200 {
                    step = step.max((x - last).abs());
                }
                most = most.max(x.abs());
                last = x;
            }
        }
        (step, most)
    };
    let ((still, _), (moved, most)) = (run(false), run(true));
    // A 10 ms glide of a sound that stays below 4 moves by at most 4 · 1.5 / 480 = 0.0125 with each frame.
    assert!(
        moved < 3.0 * still + 0.0125,
        "{moved} where nothing changes {still}"
    );
    assert!(most < 4.0, "{most}");
}

#[test]
fn bad_input_is_silence_and_reset_is_a_new_room() {
    let mut room = Reverb::new(RATE, ReverbConfig::DEFAULT).unwrap();
    let (mut left, mut right) = (vec![f32::NAN; 9_600], vec![f32::INFINITY; 9_600]);
    room.process(&mut left, &mut right).unwrap();
    assert!(left.iter().chain(&right).all(|x| *x == 0.0));
    let (mut left, mut right) = (vec![f32::MAX; 96_000], vec![f32::MIN; 96_000]);
    room.process(&mut left, &mut right).unwrap();
    assert!(left.iter().chain(&right).all(|x| x.is_finite()));

    room.reset();
    let mut fresh = Reverb::new(RATE, ReverbConfig::DEFAULT).unwrap();
    let (mut a, mut b) = (
        (noise(9_600, 6), noise(9_600, 8)),
        (noise(9_600, 6), noise(9_600, 8)),
    );
    room.process(&mut a.0, &mut a.1).unwrap();
    fresh.process(&mut b.0, &mut b.1).unwrap();
    assert_eq!(a, b);
}

#[test]
fn settings_are_held_in_their_ranges_and_errors_are_named() {
    let wild = ReverbConfig {
        decay_ms: f32::INFINITY,
        damping: 7.0,
        pre_delay_ms: -3.0,
        mix: f32::NAN,
    };
    let held = Reverb::new(RATE, wild).unwrap().config();
    let expected = ReverbConfig {
        decay_ms: 20_000.0,
        damping: 0.99,
        pre_delay_ms: 0.0,
        mix: ReverbConfig::DEFAULT.mix,
    };
    assert_eq!(held, expected);
    assert_eq!(
        Reverb::new(3_999, ROOM).unwrap_err(),
        ReverbError::SampleRate(3_999)
    );
    assert_eq!(
        Reverb::new(768_001, ROOM).unwrap_err(),
        ReverbError::SampleRate(768_001)
    );
    assert!(Reverb::new(4_000, ROOM).is_ok());
    assert!(Reverb::new(768_000, ROOM).is_ok());
    let mut room = Reverb::new(RATE, ROOM).unwrap();
    let uneven = room.process(&mut [0.0; 3], &mut [0.0; 4]);
    assert_eq!(uneven.unwrap_err(), ReverbError::UnevenLengths);
}

/// Sounds made here from sums and noise, each dry first and then in a room, as 16-bit stereo WAV files.
#[test]
#[ignore = "listening files; set REVERB_OUT to a folder"]
fn listen() {
    use std::f64::consts::TAU;
    let Some(folder) = std::env::var_os("REVERB_OUT") else {
        return;
    };
    let rate = f64::from(RATE);
    let seconds = |s: f64| (s * rate) as usize;
    let mut random = noise(RATE as usize * 8, 21).into_iter().cycle();
    let mut hiss = move || f64::from(random.next().unwrap_or(0.0));

    // A plucked string: overtones that die away the sooner the higher they are.
    let string = |out: &mut [f64], at: f64, hertz: f64, level: f64| {
        for (n, x) in out.iter_mut().enumerate().skip(seconds(at)) {
            let t = n as f64 / rate - at;
            let tone = |k: f64| (TAU * hertz * k * t).sin() / k * (-t * (0.8 + 0.5 * k)).exp();
            *x += level * (1..12).map(f64::from).map(tone).sum::<f64>();
        }
    };
    // A burst of noise that dies away, through a simple low-pass: a clap, a snare or a hi-hat.
    let mut burst = |out: &mut [f64], at: f64, length: f64, dark: f64, level: f64| {
        let mut low = 0.0;
        for (n, x) in out
            .iter_mut()
            .enumerate()
            .skip(seconds(at))
            .take(seconds(length * 6.0))
        {
            let t = n as f64 / rate - at;
            low += (1.0 - dark) * (hiss() - low);
            *x += level * low * (-t / length).exp();
        }
    };
    // A bass drum: a tone that falls.
    let kick = |out: &mut [f64], at: f64| {
        for (n, x) in out
            .iter_mut()
            .enumerate()
            .skip(seconds(at))
            .take(seconds(0.4))
        {
            let t = n as f64 / rate - at;
            let turns = 45.0 * t + 80.0 * 0.03 * (1.0 - (-t / 0.03).exp());
            *x += 0.8 * (TAU * turns).sin() * (-t / 0.12).exp();
        }
    };

    let mut claps_and_notes = vec![0.0; seconds(3.0)];
    for at in [0.0, 0.5] {
        for part in 0..3 {
            burst(
                &mut claps_and_notes,
                at + 0.011 * f64::from(part),
                0.012,
                0.3,
                0.5,
            );
        }
    }
    for (at, hertz) in [(1.0, 220.0), (1.5, 277.18), (2.0, 329.63)] {
        string(&mut claps_and_notes, at, hertz, 0.25);
    }

    let mut chord = vec![0.0; seconds(3.0)];
    for (n, hertz) in [82.41, 123.47, 164.81, 196.0, 246.94, 329.63]
        .into_iter()
        .enumerate()
    {
        string(&mut chord, 0.025 * n as f64, hertz, 0.09);
    }

    let mut drums = vec![0.0; seconds(2.4)];
    for step in 0..16 {
        let at = 0.15 * f64::from(step);
        if step % 4 == 0 || step == 10 {
            kick(&mut drums, at);
        }
        if step % 8 == 4 {
            burst(&mut drums, at, 0.06, 0.5, 0.6);
        }
        burst(
            &mut drums,
            at,
            0.015,
            0.0,
            if step % 2 == 0 { 0.12 } else { 0.06 },
        );
    }

    // Noise through two resonances that move, in syllables: no voice, but it starts and stops like one.
    let mut speech = vec![0.0; seconds(3.0)];
    let (mut a, mut b) = ([0.0; 2], [0.0; 2]);
    for (n, x) in speech.iter_mut().enumerate() {
        let t = n as f64 / rate;
        let syllable = (t / 0.28).floor();
        let inside = t - 0.28 * syllable;
        let open = if inside < 0.19 && syllable as usize % 5 != 4 {
            (inside / 0.02).min(1.0) * ((0.19 - inside) / 0.04).min(1.0)
        } else {
            0.0
        };
        let source = hiss();
        let ring = |state: &mut [f64; 2], hertz: f64| {
            let turn = TAU * hertz / rate;
            let y = source + 2.0 * 0.985 * turn.cos() * state[0] - 0.985 * 0.985 * state[1];
            *state = [y, state[0]];
            y
        };
        let first = ring(&mut a, 500.0 + 250.0 * (syllable * 1.7).sin());
        let second = ring(&mut b, 1_500.0 + 500.0 * (syllable * 2.9).cos());
        *x = 0.004 * open * (first + 0.5 * second);
    }

    let room = |decay_ms: f32, damping: f32, pre_delay_ms: f32, mix: f32| ReverbConfig {
        decay_ms,
        damping,
        pre_delay_ms,
        mix,
    };
    let files = [
        (
            "1-small-room-claps-and-notes",
            &claps_and_notes,
            room(350.0, 0.45, 3.0, 0.35),
        ),
        (
            "2-large-room-claps-and-notes",
            &claps_and_notes,
            room(1_800.0, 0.35, 20.0, 0.35),
        ),
        (
            "3-long-tail-claps-and-notes",
            &claps_and_notes,
            room(8_000.0, 0.2, 30.0, 0.4),
        ),
        ("4-guitar-chord", &chord, room(1_500.0, 0.35, 10.0, 0.3)),
        ("5-drums", &drums, room(900.0, 0.5, 10.0, 0.25)),
        (
            "6-noise-bursts-like-a-voice",
            &speech,
            room(2_200.0, 0.4, 25.0, 0.3),
        ),
    ];
    for (name, sound, config) in files {
        // The sound as it is, half a second of silence, then the same in the room with its whole tail.
        let dry: Vec<f32> = sound.iter().map(|x| *x as f32).collect();
        let tail = (f64::from(config.decay_ms) / 1_000.0 * rate) as usize + seconds(0.5);
        let (mut left, mut right) = (dry.clone(), dry.clone());
        left.resize(dry.len() + tail, 0.0);
        right.resize(dry.len() + tail, 0.0);
        let mut reverb = Reverb::new(RATE, config).unwrap();
        reverb.process(&mut left, &mut right).unwrap();
        let gap = vec![0.0f32; seconds(0.5)];
        let sides = [
            [&dry[..], &gap[..], &left[..]].concat(),
            [&dry[..], &gap[..], &right[..]].concat(),
        ];
        let peak = sides.iter().flatten().fold(0.0f32, |p, x| p.max(x.abs()));
        let scale = 0.7 / peak.max(0.7);

        let frames = sides[0].len();
        let mut bytes = Vec::with_capacity(44 + frames * 4);
        let data = (frames * 4) as u32;
        bytes.extend(b"RIFF");
        bytes.extend((36 + data).to_le_bytes());
        bytes.extend(b"WAVEfmt ");
        bytes.extend(16u32.to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(2u16.to_le_bytes());
        bytes.extend(RATE.to_le_bytes());
        bytes.extend((RATE * 4).to_le_bytes());
        bytes.extend(4u16.to_le_bytes());
        bytes.extend(16u16.to_le_bytes());
        bytes.extend(b"data");
        bytes.extend(data.to_le_bytes());
        for n in 0..frames {
            for side in &sides {
                bytes.extend(((side[n] * scale * 32_767.0).round() as i16).to_le_bytes());
            }
        }
        let path = std::path::Path::new(&folder).join(format!("{name}.wav"));
        std::fs::write(&path, bytes).expect("written");
        println!(
            "{}: {:.1} s, peak {:.2}",
            path.display(),
            frames as f64 / rate,
            peak * scale
        );
    }
}
