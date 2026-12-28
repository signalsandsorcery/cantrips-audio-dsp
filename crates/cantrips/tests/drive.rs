//! The drive's shape, its overtones, what folds back, its glides and its limits.

use cantrips::drive::{Drive, DriveConfig, DriveError};
use std::f64::consts::TAU;

const RATE: u32 = 48_000;
/// Open tone and full level, so that only the bend is measured.
const BARE: DriveConfig = DriveConfig {
    drive_db: 0.0,
    tone_hz: 20_000.0,
    level_db: 0.0,
};

fn tone(hertz: f64, level: f64, frames: usize) -> Vec<f32> {
    (0..frames)
        .map(|n| (level * (TAU * hertz * n as f64 / f64::from(RATE)).sin()) as f32)
        .collect()
}

fn driven(config: DriveConfig, sound: &[f32], block: usize) -> Vec<f32> {
    let mut drive = Drive::new(RATE, 1, config).expect("valid");
    let mut out = sound.to_vec();
    for part in out.chunks_mut(block) {
        drive.process(&mut [part]).expect("one channel");
    }
    out
}

/// How strong a frequency is, as the amplitude of a sine, over whole waves of it.
fn strength(sound: &[f32], hertz: f64) -> f64 {
    let (mut a, mut b) = (0.0, 0.0);
    for (n, x) in sound.iter().enumerate() {
        let (sin, cos) = (TAU * hertz * n as f64 / f64::from(RATE)).sin_cos();
        a += f64::from(*x) * sin;
        b += f64::from(*x) * cos;
    }
    2.0 * a.hypot(b) / sound.len() as f64
}

fn db(ratio: f64) -> f64 {
    20.0 * ratio.log10()
}

#[test]
fn a_quiet_sound_stays_clean_and_a_loud_one_gets_overtones() {
    // One second, so that every whole number of hertz fits.
    let measure = |drive_db: f32| {
        let out = driven(
            DriveConfig { drive_db, ..BARE },
            &tone(400.0, 0.01, 96_000),
            256,
        );
        let last = &out[48_000..];
        [1.0, 2.0, 3.0, 5.0].map(|n| strength(last, 400.0 * n))
    };
    let clean = measure(0.0);
    assert!((clean[0] / 0.01 - 1.0).abs() < 0.002, "{clean:?}");
    assert!(db(clean[2] / clean[0]) < -90.0, "{clean:?}");
    // At 1000 times the level the wave is nearly a square: its overtones are the odd ones, and get weaker as 1/n would.
    let loud = measure(60.0);
    let [first, second, third, fifth] = loud;
    assert!((1.2..1.28).contains(&first), "{loud:?}");
    assert!((-10.5..-9.5).contains(&db(third / first)), "{loud:?}");
    assert!((-16.0..-14.0).contains(&db(fifth / first)), "{loud:?}");
    assert!(db(second / first) < -90.0, "{loud:?}");
}

#[test]
fn the_drive_goes_on_above_24_db() {
    // A quiet sine stays on the straight part of the bend, so each 12 dB of drive make it four times as strong.
    let strength_at = |drive_db: f32| {
        let out = driven(
            DriveConfig { drive_db, ..BARE },
            &tone(400.0, 0.000_01, 96_000),
            256,
        );
        strength(&out[48_000..], 400.0)
    };
    let steps = [24.0, 36.0, 48.0, 60.0].map(strength_at);
    for pair in steps.windows(2) {
        let more = db(pair[1] / pair[0]);
        assert!((11.9..12.1).contains(&more), "{more:.2} dB, {steps:?}");
    }
}

#[test]
fn the_very_top_is_softened_as_the_text_says() {
    // The mean between two samples is a little darker than the samples: 0.5 dB at 5 kHz and 2 dB at 10 kHz.
    let loss = |hertz: f64| {
        let out = driven(BARE, &tone(hertz, 0.001, 96_000), 256);
        -db(strength(&out[48_000..], hertz) / 0.001)
    };
    let (five, ten) = (loss(5_000.0), loss(10_000.0));
    println!("the top: {five:.2} dB at 5 kHz, {ten:.2} dB at 10 kHz");
    assert!((0.4..0.6).contains(&five), "{five:.2} dB at 5 kHz");
    assert!((1.9..2.3).contains(&ten), "{ten:.2} dB at 10 kHz");
}

#[test]
fn what_folds_back_is_much_quieter_than_with_plain_bending() {
    // The 7th overtone of 5 kHz would be at 35 kHz and folds to 13 kHz; the 9th, at 45 kHz, folds to 3 kHz.
    let sound = tone(5_000.0, 1.0, 96_000);
    let drive_db = 20.0;
    let ours = driven(DriveConfig { drive_db, ..BARE }, &sound, 256);
    let plain: Vec<f32> = sound.iter().map(|x| (x * 10.0).tanh()).collect();
    for hertz in [13_000.0, 3_000.0] {
        let [ours, plain] = [&ours, &plain]
            .map(|s| db(strength(&s[48_000..], hertz) / strength(&s[48_000..], 5_000.0)));
        println!("{hertz} Hz: {ours:.1} dB, with plain bending {plain:.1} dB");
        assert!(
            ours < plain - 8.0,
            "{hertz} Hz: {ours:.1} dB, plain {plain:.1} dB"
        );
    }
}

#[test]
fn the_tone_darkens_and_the_level_is_the_level() {
    let sound = tone(1_000.0, 0.5, 96_000);
    let third = |tone_hz: f32| {
        let out = driven(
            DriveConfig {
                drive_db: 40.0,
                tone_hz,
                ..BARE
            },
            &sound,
            256,
        );
        strength(&out[48_000..], 3_000.0)
    };
    // An octave above its frequency the low-pass takes 12 dB.
    let darker = db(third(1_500.0) / third(20_000.0));
    assert!((-13.5..-11.5).contains(&darker), "{darker:.1} dB");
    let at = |level_db: f32| {
        driven(
            DriveConfig {
                drive_db: 40.0,
                level_db,
                ..BARE
            },
            &sound,
            256,
        )
    };
    for (x, y) in at(-20.0).iter().zip(at(0.0)) {
        assert!((x - y * 0.1).abs() < 1e-6);
    }
}

#[test]
fn settings_glide() {
    // Near 0 Hz a jump of a setting would be a jump of the sound.
    let sound = vec![0.3_f32; 4_800];
    let mut drive = Drive::new(RATE, 1, BARE).expect("valid");
    let (mut last, mut most) = (0.0_f32, 0.0_f32);
    let changes = [(0.0, 0.0), (40.0, 0.0), (40.0, -30.0), (6.0, 6.0)];
    for (n, (drive_db, level_db)) in changes.into_iter().enumerate() {
        drive.set_config(DriveConfig {
            drive_db,
            level_db,
            ..BARE
        });
        let mut out = sound.clone();
        drive.process(&mut [&mut out]).expect("one channel");
        if n > 0 {
            for x in &out {
                most = most.max((x - last).abs());
                last = *x;
            }
        }
        last = out[4_799];
    }
    assert!(most > 0.0 && most < 0.02, "the largest step is {most}");
}

#[test]
fn blocks_and_channels_change_nothing() {
    let sound = tone(777.0, 0.4, 9_999);
    let config = DriveConfig {
        drive_db: 35.0,
        ..DriveConfig::DEFAULT
    };
    let whole = driven(config, &sound, 9_999);
    for block in [1, 63, 128] {
        assert!(driven(config, &sound, block) == whole, "blocks of {block}");
    }
    let mut drive = Drive::new(RATE, 3, config).expect("valid");
    let mut three = [sound.clone(), vec![0.0; 9_999], sound];
    let [a, b, c] = &mut three;
    drive.process(&mut [a, b, c]).expect("three channels");
    assert!(three[0] == whole && three[2] == whole && three[1].iter().all(|x| *x == 0.0));
    // After a reset it is as new.
    drive.reset();
    let mut again = [tone(777.0, 0.4, 9_999), vec![0.0; 9_999], vec![0.0; 9_999]];
    let [a, b, c] = &mut again;
    drive.process(&mut [a, b, c]).expect("three channels");
    assert!(again[0] == whole);
}

#[test]
fn bad_input_is_silence_and_wrong_shapes_change_nothing() {
    let wild = DriveConfig {
        drive_db: f32::NAN,
        tone_hz: f32::INFINITY,
        level_db: 900.0,
    };
    let mut drive = Drive::new(RATE, 1, wild).expect("brought into range");
    assert_eq!(
        drive.config(),
        DriveConfig {
            level_db: 12.0,
            ..DriveConfig::DEFAULT
        }
    );
    let mut bad = [
        f32::NAN,
        f32::INFINITY,
        -f32::INFINITY,
        f32::MAX,
        f32::MIN,
        1e-42,
        0.0,
        1.0,
    ];
    drive.process(&mut [&mut bad]).expect("one channel");
    // The bend never goes above 1; the tone can swing a little over.
    assert!(bad.iter().all(|x| x.abs() < 1.3 * 3.99), "{bad:?}");
    // A sample that is no number is a 0 and nothing more: what comes after it sounds as after a 0.
    let after = |first: [f32; 3]| {
        // The next sample is not 0, so that the way to it from a 0 is seen.
        let mut sound = first.to_vec();
        sound.push(0.25);
        sound.extend(tone(440.0, 0.3, 2_000));
        driven(DriveConfig::DEFAULT, &sound, 256)
    };
    let clean = after([0.0; 3]);
    assert!(after([f32::NAN, f32::INFINITY, -f32::INFINITY]) == clean);
    assert!(clean[1_000..].iter().any(|x| x.abs() > 0.1));
    let (mut a, mut b) = ([0.5; 4], [0.5; 5]);
    assert_eq!(
        drive.process(&mut [&mut a, &mut b]),
        Err(DriveError::BufferShape)
    );
    assert_eq!(a, [0.5; 4]);
    assert_eq!(drive.process(&mut [&mut []]), Ok(()));
    assert_eq!(
        Drive::new(3_999, 1, BARE).err(),
        Some(DriveError::SampleRate)
    );
    assert_eq!(
        Drive::new(768_001, 1, BARE).err(),
        Some(DriveError::SampleRate)
    );
    assert!(Drive::new(4_000, 1, BARE).is_ok());
    assert!(Drive::new(768_000, 1, BARE).is_ok());
    assert_eq!(
        Drive::new(RATE, 9, BARE).err(),
        Some(DriveError::ChannelCount)
    );
}

#[test]
#[ignore = "a listening file; set DRIVE_OUT to a folder"]
fn listen() {
    let Some(folder) = std::env::var_os("DRIVE_OUT") else {
        return;
    };
    // A plucked chord, clean and then driven.
    let rate = f64::from(RATE);
    let chord: Vec<f32> = (0..RATE as usize * 3)
        .map(|n| {
            let t = n as f64 / rate;
            let string = |hertz: f64, at: f64| {
                let t = t - at;
                if t < 0.0 {
                    return 0.0;
                }
                (1..12)
                    .map(f64::from)
                    .map(|k| (TAU * hertz * k * t).sin() / k * (-t * (0.8 + 0.5 * k)).exp())
                    .sum::<f64>()
            };
            (0.12 * (string(82.41, 0.0) + string(123.47, 0.02) + string(164.81, 0.04))) as f32
        })
        .collect();
    let mut out = chord.clone();
    out.extend(driven(
        DriveConfig {
            drive_db: 32.0,
            ..DriveConfig::DEFAULT
        },
        &chord,
        256,
    ));
    let bytes: Vec<u8> = out.iter().flat_map(|x| x.to_le_bytes()).collect();
    std::fs::write(std::path::Path::new(&folder).join("drive.f32"), bytes).expect("written");
}
