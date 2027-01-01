//! The rhythm, the key and the loudness of a whole recording.

use cantrips::analysis::{
    Key, KeyFinder, Loudness, Mode, Onset, OnsetConfig, Rhythm, RhythmReading,
};
use cantrips::meter::MeterError;

/// Ten sounds, 150 to 800 ms apart.
const TIMES: [f64; 10] = [0.30, 0.75, 0.90, 1.70, 2.05, 2.60, 3.00, 3.15, 3.90, 4.50];

fn sine(rate: u32, hz: f64, db: f64, seconds: f64) -> Vec<f32> {
    let size = 10.0_f64.powf(db / 20.0);
    (0..(f64::from(rate) * seconds) as u32)
        .map(|i| {
            (size * (f64::from(i) * hz / f64::from(rate) * std::f64::consts::TAU).sin()) as f32
        })
        .collect()
}

/// A short decaying tone at each time.
fn clicks(rate: u32, times: &[f64], seconds: f64) -> Vec<f32> {
    let mut out = vec![0.0; (f64::from(rate) * seconds) as usize];
    for t in times {
        let start = (t * f64::from(rate)).round() as usize;
        let tone = sine(rate, 1000.0, -6.0, 0.03);
        let len = tone.len() as f32;
        for (i, (x, y)) in out[start..].iter_mut().zip(tone).enumerate() {
            *x += y * (-6.0 * i as f32 / len).exp();
        }
    }
    out
}

fn beats(rate: u32, bpm: f64, seconds: f64) -> Vec<f32> {
    let times: Vec<f64> = (0..)
        .map(|i| 0.1 + f64::from(i) * 60.0 / bpm)
        .take_while(|t| t + 0.05 < seconds)
        .collect();
    clicks(rate, &times, seconds)
}

fn rhythm(rate: u32, block: &[&[f32]]) -> RhythmReading {
    let mut r = Rhythm::new(rate, block.len()).expect("a valid setup");
    r.process(block).expect("a block");
    r.finish()
}

fn onsets(rate: u32, sound: &[f32]) -> Vec<Onset> {
    rhythm(rate, &[sound]).onsets(&OnsetConfig::default())
}

fn key(rate: u32, block: &[&[f32]]) -> Option<Key> {
    let mut k = KeyFinder::new(rate, block.len()).expect("a valid setup");
    k.process(block).expect("a block");
    k.finish()
}

/// Chords of a second each, by MIDI note, each note with its first overtones.
fn chords(rate: u32, chords: &[&[i32]]) -> Vec<f32> {
    let mut out = Vec::new();
    for notes in chords {
        let mut chord = vec![0.0_f32; rate as usize];
        for &note in *notes {
            let hz = 440.0 * 2.0_f64.powf(f64::from(note - 69) / 12.0);
            for overtone in 1..=3 {
                let level = -24.0 - 6.0 * f64::from(overtone);
                let tone = sine(rate, hz * f64::from(overtone), level, 1.0);
                chord.iter_mut().zip(tone).for_each(|(x, y)| *x += y);
            }
        }
        out.extend(chord);
    }
    out
}

const C_MAJOR: [&[i32]; 4] = [
    &[48, 60, 64, 67],
    &[53, 60, 65, 69],
    &[55, 62, 67, 71],
    &[48, 60, 64, 67],
];
const A_MINOR: [&[i32]; 4] = [
    &[45, 57, 60, 64],
    &[50, 57, 62, 65],
    &[52, 56, 59, 64],
    &[45, 57, 60, 64],
];

#[test]
fn every_click_is_found_within_10_ms_at_any_rate() {
    for rate in [8_000, 44_100, 48_000, 96_000, 192_000] {
        let got = onsets(rate, &clicks(rate, &TIMES, 5.0));
        assert_eq!(got.len(), TIMES.len(), "{rate} Hz: {got:?}");
        for (got, want) in got.iter().zip(TIMES) {
            let at = got.frame as f64 / f64::from(rate);
            assert!((at - want).abs() <= 0.010, "{rate} Hz: {at} for {want}");
            assert!(got.strength > 1.5, "{got:?}");
        }
    }
}

#[test]
fn the_earliest_onset_is_at_its_attack() {
    let got = onsets(48_000, &clicks(48_000, &[0.035, 1.0], 2.0));
    assert_eq!(got.len(), 2, "{got:?}");
    assert!(got[0].frame.abs_diff(1680) <= 480, "{got:?}");
}

#[test]
fn silence_nothing_and_steady_sound_have_no_rhythm() {
    let mut seed = 1_u32;
    let mut noise = || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) as f32 / 8_388_608.0 - 1.0
    };
    for rate in [8_000, 48_000, 192_000] {
        let hiss: Vec<f32> = (0..rate * 4).map(|_| 0.1 * noise()).collect();
        for sound in [
            vec![],
            vec![0.0; rate as usize * 4],
            hiss,
            sine(rate, 440.0, -12.0, 4.0),
            sine(rate, 50.0, 0.0, 4.0),
        ] {
            let reading = rhythm(rate, &[&sound]);
            assert_eq!(reading.onsets(&OnsetConfig::default()), []);
            assert_eq!(reading.tempo(), None);
        }
    }
}

#[test]
fn a_sound_cut_off_at_the_end_is_no_onset() {
    for end in (94_000..96_000).step_by(67) {
        let mut sound = clicks(48_000, &[0.5], 1.0);
        let mut tone = sine(48_000, 440.0, -12.0, 2.0);
        for (i, x) in tone[..24_000].iter_mut().enumerate() {
            *x *= i as f32 / 24_000.0;
        }
        sound.extend(tone);
        let got = onsets(48_000, &sound[..end]);
        assert_eq!(got.len(), 1, "cut at {end}: {got:?}");
    }
}

#[test]
fn the_threshold_and_the_spacing_choose() {
    // Two clicks 50 ms apart, the second one louder, then a very soft one.
    let mut sound = clicks(48_000, &[1.0], 4.0);
    for (at, size) in [(50_400, 2.0), (144_000, 0.02)] {
        let click = clicks(48_000, &[0.0], 0.03);
        let to = sound[at..].iter_mut();
        to.zip(click).for_each(|(x, y)| *x += size * y);
    }
    let reading = rhythm(48_000, &[&sound]);
    let count = |threshold, spacing_ms| {
        let config = OnsetConfig {
            threshold,
            spacing_ms,
        };
        reading.onsets(&config).len()
    };
    assert_eq!(count(1.5, 30.0), 3);
    assert_eq!(count(1.5, 200.0), 2, "one of two that are close");
    let apart = OnsetConfig {
        spacing_ms: 200.0,
        ..OnsetConfig::default()
    };
    let kept = reading.onsets(&apart)[0].frame;
    let strongest = reading.onsets(&OnsetConfig::default());
    let want = if strongest[0].strength > strongest[1].strength {
        48_000
    } else {
        50_400
    };
    assert!(kept.abs_diff(want) <= 480, "the stronger one: {kept}");
    assert!(count(8.0, 30.0) < 3, "the soft one is left out");
    assert_eq!(count(f32::INFINITY, 30.0), 0);
    assert_eq!(count(f32::NAN, 30.0), 0);
}

#[test]
fn the_tempo_of_clicks_is_found() {
    for (rate, bpm) in [
        (44_100, 120.0),
        (48_000, 128.0),
        (44_100, 93.5),
        (48_000, 160.0),
        (96_000, 84.0),
    ] {
        let click = beats(rate, bpm, 16.0);
        let got = rhythm(rate, &[&click, &click]).tempo().expect("a tempo");
        assert!((got - bpm).abs() <= 0.1, "{rate} Hz: {got} for {bpm}");
    }
}

#[test]
fn even_beats_read_at_half_speed_from_170_bpm() {
    for (bpm, want) in [(165.0, 165.0), (174.0, 87.0), (65.0, 65.0)] {
        let got = rhythm(48_000, &[&beats(48_000, bpm, 16.0)]).tempo();
        assert!((got.expect("a tempo") - want).abs() <= 0.1, "{got:?}");
    }
}

#[test]
fn silence_and_short_sounds_have_no_tempo() {
    assert_eq!(rhythm(48_000, &[&[]]).tempo(), None);
    assert_eq!(rhythm(44_100, &[&[0.0; 176_400]]).tempo(), None);
    let short = beats(48_000, 120.0, 1.99);
    assert_eq!(rhythm(48_000, &[&short]).tempo(), None);
}

#[test]
fn the_key_of_chords_is_found_wherever_it_is() {
    for up in 0..12 {
        for (song, mode, tonic) in [(C_MAJOR, Mode::Major, 0), (A_MINOR, Mode::Minor, 9)] {
            let moved: Vec<Vec<i32>> = song
                .iter()
                .map(|chord| chord.iter().map(|n| n + up).collect())
                .collect();
            let moved: Vec<&[i32]> = moved.iter().map(Vec::as_slice).collect();
            let rate = if up % 2 == 0 { 44_100 } else { 48_000 };
            let sound = chords(rate, &moved);
            let got = key(rate, &[&sound, &sound]).expect("a key");
            assert_eq!((got.tonic, got.mode), (((tonic + up) % 12) as u8, mode));
            assert!(got.confidence > 0.6, "{got:?}");
        }
    }
}

#[test]
fn a_key_is_written_by_its_name_and_silence_has_none() {
    let key_of = |tonic, mode| Key {
        tonic,
        mode,
        confidence: 1.0,
    };
    assert_eq!(key_of(6, Mode::Minor).to_string(), "F# minor");
    assert_eq!(key_of(0, Mode::Major).to_string(), "C major");
    assert_eq!(key(48_000, &[&[0.0; 48_000]]), None);
    assert_eq!(key(48_000, &[&[]]), None);
}

#[test]
fn a_recording_reaches_the_target() {
    for (rate, db, channels) in [(48_000, -33.0, 2), (44_100, -8.0, 1), (96_000, -20.0, 2)] {
        let sound = sine(rate, 997.0, db, 5.0);
        let measure = |sound: &[f32]| {
            let mut l = Loudness::new(rate, channels).expect("a valid setup");
            l.process(&[sound, sound][..channels]).expect("a block");
            l.finish()
        };
        let before = measure(&sound);
        // BS.1770: a stereo tone reads its level, and a mono one 3 dB less.
        let want = db as f32 - if channels == 1 { 3.01 } else { 0.0 };
        assert!((before.integrated_lufs - want).abs() < 0.1, "{before:?}");
        assert!((before.true_peak_db - db as f32).abs() < 0.1, "{before:?}");
        assert!(before.range_lu < 0.1, "{before:?}");

        let gain = before.gain_to(-14.0, -1.0);
        assert_eq!(gain.short_db, 0.0);
        let factor = 10.0_f32.powf(gain.db / 20.0);
        let sound: Vec<f32> = sound.iter().map(|x| x * factor).collect();
        let after = measure(&sound);
        assert!((after.integrated_lufs + 14.0).abs() < 0.05, "{after:?}");
    }
}

#[test]
fn the_ceiling_holds_the_gain_back_and_says_by_how_much() {
    // Quiet, with one loud click: the peak is reached long before the target.
    let mut sound = sine(48_000, 997.0, -40.0, 5.0);
    let click = clicks(48_000, &[0.0], 0.03);
    let to = sound[100_000..].iter_mut();
    to.zip(click).for_each(|(x, y)| *x += y);
    let mut l = Loudness::new(48_000, 1).expect("a valid setup");
    l.process(&[&sound]).expect("a block");
    let reading = l.finish();

    let gain = reading.gain_to(-14.0, -1.0);
    assert!((reading.true_peak_db + gain.db + 1.0).abs() < 1e-4);
    let reached = reading.integrated_lufs + gain.db + gain.short_db;
    assert!(
        gain.short_db > 10.0 && (reached + 14.0).abs() < 1e-3,
        "{gain:?}"
    );

    let free = reading.gain_to(-14.0, f32::INFINITY);
    assert_eq!(free.short_db, 0.0);
    assert!((reading.integrated_lufs + free.db + 14.0).abs() < 1e-4);
    for (target, ceiling) in [
        (f32::NAN, -1.0),
        (f32::INFINITY, -1.0),
        (-14.0, f32::NAN),
        (-14.0, f32::NEG_INFINITY),
    ] {
        assert_eq!(reading.gain_to(target, ceiling).db, 0.0);
    }
}

#[test]
fn a_peak_after_the_last_sample_counts() {
    // At a quarter of the rate and 45 degrees, samples sit 3 dB under the top.
    let sound: Vec<f32> = (0..6).map(|i| if i % 4 < 2 { 0.5 } else { -0.5 }).collect();
    let peak = |padded: &[f32]| {
        let mut l = Loudness::new(48_000, 1).expect("a valid setup");
        l.process(&[padded]).expect("a block");
        l.finish().true_peak_db
    };
    let mut padded = sound.clone();
    padded.resize(64, 0.0);
    assert_eq!(peak(&sound), peak(&padded));
    assert!(peak(&sound) > -5.0);
}

#[test]
fn silence_is_left_as_it_is() {
    let mut l = Loudness::new(48_000, 2).expect("a valid setup");
    l.process(&[&[0.0; 96_000], &[0.0; 96_000]])
        .expect("a block");
    let reading = l.finish();
    assert_eq!(reading.integrated_lufs, f32::NEG_INFINITY);
    assert_eq!(reading.true_peak_db, f32::NEG_INFINITY);
    assert_eq!(reading.gain_to(-14.0, -1.0).db, 0.0);
}

#[test]
fn the_block_size_changes_nothing() {
    let mut left = chords(44_100, &C_MAJOR);
    let click = beats(44_100, 110.0, 4.0);
    left.iter_mut().zip(&click).for_each(|(x, y)| *x += y);
    let right = sine(44_100, 220.0, -30.0, 4.0);
    let run = |size: usize| {
        let mut r = Rhythm::new(44_100, 2).expect("a valid setup");
        let mut k = KeyFinder::new(44_100, 2).expect("a valid setup");
        let mut l = Loudness::new(44_100, 2).expect("a valid setup");
        for (a, b) in left.chunks(size).zip(right.chunks(size)) {
            r.process(&[a, b]).expect("a block");
            k.process(&[a, b]).expect("a block");
            l.process(&[a, b]).expect("a block");
        }
        let r = r.finish();
        let onsets = r.onsets(&OnsetConfig::default());
        (onsets, r.tempo(), k.finish(), l.finish())
    };
    let whole = run(left.len());
    assert!(!whole.0.is_empty() && whole.1.is_some());
    for size in [1, 255, 256, 257, 4096] {
        assert_eq!(run(size), whole, "blocks of {size}");
    }
}

#[test]
fn bad_samples_are_silence() {
    let good = beats(48_000, 120.0, 4.0);
    let (mut bad, mut clean) = (good.clone(), good);
    for (i, value) in [
        (5_000, f32::NAN),
        (50_000, f32::INFINITY),
        (90_000, f32::NEG_INFINITY),
    ] {
        bad[i] = value;
        clean[i] = 0.0;
    }
    let (a, b) = (rhythm(48_000, &[&bad]), rhythm(48_000, &[&clean]));
    let config = OnsetConfig::default();
    assert_eq!(a.onsets(&config), b.onsets(&config));
    assert_eq!(a.tempo(), b.tempo());
    assert_eq!(key(48_000, &[&bad]), key(48_000, &[&clean]));
    // The largest numbers there are do not run over.
    let huge = [f32::MAX; 96_000];
    let r = rhythm(48_000, &[&huge, &huge]);
    assert!(r.onsets(&config).iter().all(|o| o.strength.is_finite()));
    assert!(key(48_000, &[&huge, &huge]).is_none_or(|k| k.confidence.is_finite()));
}

#[test]
fn a_wrong_setup_or_block_is_refused() {
    assert_eq!(
        Rhythm::new(3_999, 1).err(),
        Some(MeterError::SampleRate(3_999))
    );
    assert_eq!(
        KeyFinder::new(48_000, 9).err(),
        Some(MeterError::Channels(9))
    );
    assert_eq!(
        Loudness::new(48_000, 0).err(),
        Some(MeterError::Channels(0))
    );
    assert!(Rhythm::new(768_000, 8).is_ok() && KeyFinder::new(768_000, 8).is_ok());
    let uneven: [&[f32]; 2] = [&[0.0; 4], &[0.0; 5]];
    let refused = Some(MeterError::UnevenLengths);
    assert_eq!(
        Rhythm::new(48_000, 2).expect("ok").process(&uneven).err(),
        refused
    );
    assert_eq!(
        KeyFinder::new(48_000, 2)
            .expect("ok")
            .process(&uneven)
            .err(),
        refused
    );
    assert_eq!(
        Loudness::new(48_000, 2).expect("ok").process(&uneven).err(),
        refused
    );
}
