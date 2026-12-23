//! Where a recording sounds, and how strong it is over time.

use cantrips::analysis::{Activity, ActivityConfig, Energy};
use cantrips::meter::MeterError;

const RATE: u32 = 48_000;

/// A tone of `db` dBFS peak for each `(ms, db)`, one after another.
fn tones(rate: u32, parts: &[(u32, f32)]) -> Vec<f32> {
    let mut out = Vec::new();
    for &(ms, db) in parts {
        let size = 10.0_f32.powf(db / 20.0);
        let n = (u64::from(rate) * u64::from(ms) / 1000) as usize;
        out.extend((0..n).map(|i| {
            let phase = f64::from(i as u32) * 1000.0 / f64::from(rate);
            size * (phase * std::f64::consts::TAU).sin() as f32
        }));
    }
    out
}

const SILENT: f32 = -200.0;

fn spans(rate: u32, stem: &[f32], config: &ActivityConfig) -> Vec<(u64, u64)> {
    let mut a = Activity::new(rate, 1).expect("a valid setup");
    a.process(&[stem]).expect("a block");
    a.finish(config).iter().map(|s| (s.start, s.end)).collect()
}

/// Spans in milliseconds at 48 kHz.
fn spans_ms(parts: &[(u32, f32)]) -> Vec<(u64, u64)> {
    spans(RATE, &tones(RATE, parts), &ActivityConfig::default())
        .iter()
        .map(|(s, e)| (s / 48, e / 48))
        .collect()
}

#[test]
fn phrases_are_found_and_short_pauses_stay_inside() {
    let got = spans_ms(&[
        (1000, SILENT),
        (500, -12.0),
        (300, SILENT), // a breath
        (700, -18.0),
        (1000, SILENT),
        (400, -30.0),
        (600, SILENT),
    ]);
    assert_eq!(got, [(1000, 2500), (3500, 3900)]);
}

#[test]
fn a_click_the_room_and_silence_are_left_out() {
    // A click of 20 ms, spill 50 dB under the voice, and nothing at all.
    let got = spans_ms(&[
        (500, SILENT),
        (20, -6.0),
        (980, SILENT),
        (1000, -6.0),
        (1000, -56.0),
    ]);
    assert_eq!(got, [(1500, 2500)]);
    assert_eq!(spans_ms(&[(3000, SILENT)]), []);
    // The floor: a recording of noise at -70 dBFS alone is not a voice.
    assert_eq!(spans_ms(&[(3000, -70.0)]), []);
    assert_eq!(spans(RATE, &[], &ActivityConfig::default()), []);
}

#[test]
fn a_span_ends_with_the_recording() {
    // 100 frames past the last whole window.
    let mut stem = tones(RATE, &[(1001, -12.0)]);
    stem.extend_from_within(..52);
    assert_eq!(
        spans(RATE, &stem, &ActivityConfig::default()),
        [(0, 48_100)]
    );
}

#[test]
fn any_channel_counts_and_bad_samples_do_not() {
    let quiet = tones(RATE, &[(1000, -70.0)]);
    let voice = tones(RATE, &[(500, SILENT), (500, -12.0)]);
    let mut a = Activity::new(RATE, 2).expect("a valid setup");
    a.process(&[&quiet, &voice]).expect("a block");
    let got = a.finish(&ActivityConfig::default());
    assert_eq!((got.len(), &got[0]), (1, &(24_000..48_000)));

    let mut broken = voice;
    broken[10] = f32::NAN;
    broken[5000] = f32::INFINITY;
    assert_eq!(
        spans(RATE, &broken, &ActivityConfig::default()),
        [(24_000, 48_000)]
    );
}

#[test]
fn windows_do_not_drift_at_an_odd_rate() {
    // A window at 11 025 Hz is 110.25 frames. Ten minutes in, the span is still in place.
    let rate = 11_025;
    let parts = [(600_000, SILENT), (1000, -12.0), (5, SILENT)];
    let got = spans(rate, &tones(rate, &parts), &ActivityConfig::default());
    let start = 600 * u64::from(rate);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].0, start);
    assert!(got[0].1.abs_diff(start + u64::from(rate)) <= 111, "{got:?}");
}

fn energy(rate: u32, sound: &[f32], every: u32) -> Vec<f32> {
    let mut e = Energy::new(rate, 1, every).expect("a valid setup");
    e.process(&[sound]).expect("a block");
    e.finish()
}

#[test]
fn energy_follows_loudness_at_its_moment() {
    let parts = [(3000, -30.0), (3000, -15.0), (3000, SILENT)];
    let got = energy(RATE, &tones(RATE, &parts), RATE / 10);
    assert_eq!(got.len(), 90, "a value for each 100 ms");
    for (i, v) in got.iter().enumerate() {
        // 15 LU below the strongest is half way down the 30.
        let want = match i {
            2..=27 => 0.5,
            32..=57 => 1.0,
            63..=90 => 0.0,
            _ => continue,
        };
        assert!((v - want).abs() < 0.01, "value {i}: {v}, not {want}");
    }
    // The step lies in the middle between the two: not early, not late.
    let power = |v: f32| 10.0_f32.powf((v - 1.0) * 3.0);
    let half = f32::midpoint(power(0.5), 1.0);
    assert!((power(got[30]) - half).abs() < 0.03, "{}", got[30]);
}

#[test]
fn energy_does_not_depend_on_the_level_of_the_master() {
    let parts = [(1000, -20.0), (1000, -10.0), (1000, -14.0)];
    let loud = tones(RATE, &parts);
    let quiet: Vec<f32> = loud.iter().map(|x| x * 0.1).collect();
    let (a, b) = (energy(RATE, &loud, 4800), energy(RATE, &quiet, 4800));
    assert!(a.iter().zip(&b).all(|(a, b)| (a - b).abs() < 1e-3));
    assert_eq!(energy(RATE, &[0.0; 9601], 4800), [0.0; 3]);
    assert_eq!(energy(RATE, &[], 4800), []);
    // Shorter than the loudness window.
    assert_eq!(energy(RATE, &loud[..100], 4800).len(), 1);
}

#[test]
fn block_sizes_change_nothing() {
    let sound = tones(
        44_100,
        &[(700, -30.0), (900, -8.0), (500, SILENT), (333, -20.0)],
    );
    let mut whole = Energy::new(44_100, 2, 1000).expect("a valid setup");
    whole.process(&[&sound, &sound]).expect("a block");
    let whole = whole.finish();
    let one = spans(44_100, &sound, &ActivityConfig::default());
    for size in [1, 64, 441, 5000] {
        let mut e = Energy::new(44_100, 2, 1000).expect("a valid setup");
        let mut a = Activity::new(44_100, 1).expect("a valid setup");
        for block in sound.chunks(size) {
            e.process(&[block, block]).expect("a block");
            a.process(&[block]).expect("a block");
        }
        assert_eq!(e.finish(), whole, "blocks of {size}");
        let got: Vec<_> = a
            .finish(&ActivityConfig::default())
            .iter()
            .map(|s| (s.start, s.end))
            .collect();
        assert_eq!(got, one, "blocks of {size}");
    }
}

#[test]
fn what_cannot_be_measured_is_refused() {
    assert!(matches!(
        Activity::new(100, 1),
        Err(MeterError::SampleRate(100))
    ));
    assert!(matches!(
        Activity::new(RATE, 0),
        Err(MeterError::Channels(0))
    ));
    assert!(Energy::new(RATE, 3, 100).is_err());
    let mut a = Activity::new(RATE, 2).expect("a valid setup");
    assert_eq!(
        a.process(&[&[0.0; 4], &[0.0; 5]]),
        Err(MeterError::UnevenLengths)
    );
    let mut e = Energy::new(RATE, 2, 0).expect("0 counts as 1");
    assert!(e.process(&[&[0.0; 4]]).is_err());
}
