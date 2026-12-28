//! The four ready effects that came after the first five: equalizer, compressor, limiter and reverb. What each one's
//! knobs mean, measured from outside, and that each is the crate's own effect behind those knobs, bit for bit.

use std::f64::consts::TAU;

use cantrips::biquad::{BiquadConfig, BiquadMode};
use cantrips::compressor::{Compressor, CompressorConfig};
use cantrips::eq::Equalizer;
use cantrips::limiter::{Limiter, LimiterConfig};
use cantrips::rack::{Effect, Kind, Rack, make};
use cantrips::reverb::{Reverb, ReverbConfig};

const RATE: u32 = 48_000;
/// The limiter looks 5 ms ahead.
const LATE: usize = 240;

fn sine(hz: f64, level: f64, frames: usize) -> Vec<f32> {
    (0..frames)
        .map(|n| (level * (TAU * hz * n as f64 / f64::from(RATE)).sin()) as f32)
        .collect()
}

/// A drum four times a second: a tone of 90 Hz that begins at its largest sample, `level`, and dies away.
fn drums(level: f64, frames: usize) -> Vec<f32> {
    let quarter = RATE as usize / 4;
    (0..frames)
        .map(|n| {
            let t = (n % quarter) as f64 / f64::from(RATE);
            (level * (-30.0 * t).exp() * (TAU * 90.0 * t + TAU / 4.0).sin()) as f32
        })
        .collect()
}

fn noise(seed: u32, frames: usize) -> Vec<f32> {
    let mut state = seed;
    let next = |_| {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 8) as f32 / 8_388_608.0 - 1.0
    };
    (0..frames).map(next).collect()
}

fn largest(sound: &[f32]) -> f32 {
    sound.iter().fold(0.0, |most, x| most.max(x.abs()))
}

/// From a ratio of two levels to dB.
fn db(ratio: f64) -> f64 {
    20.0 * ratio.log10()
}

fn strength(sound: &[f32]) -> f64 {
    (sound.iter().map(|x| f64::from(*x).powi(2)).sum::<f64>() / sound.len() as f64).sqrt()
}

fn bits(sound: &[f32]) -> Vec<u32> {
    sound.iter().map(|x| x.to_bits()).collect()
}

fn made(kind: Kind) -> Box<dyn Effect> {
    make(kind, RATE).unwrap()
}

/// `sound` on both sides through `effect`, in blocks of 128. Returns the two sides.
fn sides(effect: &mut dyn Effect, left: &[f32], right: &[f32]) -> [Vec<f32>; 2] {
    let (mut left, mut right) = (left.to_vec(), right.to_vec());
    for (l, r) in left.chunks_mut(128).zip(right.chunks_mut(128)) {
        effect.process(l, r);
    }
    [left, right]
}

/// The same sound on both sides through `effect`. Both sides come out alike, and one is returned.
fn through(effect: &mut dyn Effect, sound: &[f32]) -> Vec<f32> {
    let [left, right] = sides(effect, sound, sound);
    assert!(bits(&left) == bits(&right), "both sides alike");
    left
}

/// By how many dB a steady tone is louder after `effect`, read from its second half.
fn gain_at(effect: &mut dyn Effect, hz: f64, level: f64) -> f64 {
    let tone = sine(hz, level, RATE as usize);
    let heard = through(effect, &tone);
    let half = tone.len() / 2;
    db(strength(&heard[half..]) / strength(&tone[half..]))
}

// ------------------------------------------------------------- all of them

#[test]
fn the_knobs_are_these() {
    let table = |kind: Kind| -> Vec<(&str, &str, f32, f32, f32)> {
        let knobs = kind.knobs().iter();
        knobs
            .map(|k| (k.name, k.unit, k.from, k.to, k.start))
            .collect()
    };
    assert_eq!(
        table(Kind::Equalizer),
        [
            ("Low", "dB", -24.0, 24.0, 0.0),
            ("Mid", "dB", -24.0, 24.0, 0.0),
            ("High", "dB", -24.0, 24.0, 0.0),
            ("Low frequency", "Hz", 20.0, 20_000.0, 120.0),
            ("Mid frequency", "Hz", 20.0, 20_000.0, 1_000.0),
            ("Mid Q", "", 0.1, 20.0, 1.0),
            ("High frequency", "Hz", 20.0, 20_000.0, 6_000.0),
        ]
    );
    assert_eq!(
        table(Kind::Compressor),
        [
            ("Threshold", "dB", -60.0, 0.0, -18.0),
            ("Ratio", "", 1.0, 20.0, 4.0),
            ("Attack", "ms", 0.0, 200.0, 10.0),
            ("Release", "ms", 10.0, 1_000.0, 120.0),
            ("Knee", "dB", 0.0, 24.0, 12.0),
            // No gain that nobody asked for.
            ("Gain", "dB", -24.0, 24.0, 0.0),
        ]
    );
    assert_eq!(
        table(Kind::Limiter),
        [
            ("Ceiling", "dB", -24.0, 0.0, -1.0),
            ("Release", "ms", 10.0, 1_000.0, 60.0)
        ]
    );
    assert_eq!(
        table(Kind::Reverb),
        [("Mix", "", 0.0, 1.0, 0.15), ("Decay", "s", 0.1, 8.0, 1.4)]
    );
    let names: Vec<&str> = Kind::ALL.iter().map(|kind| kind.name()).collect();
    assert_eq!(
        names,
        [
            "Delay",
            "Chorus",
            "Filter",
            "Drive",
            "Tremolo",
            "Equalizer",
            "Compressor",
            "Limiter",
            "Reverb",
            "Duck"
        ]
    );
}

#[test]
fn only_the_limiter_delays_and_by_5_ms_at_every_rate() {
    for (rate, frames) in [
        (4_000, 20),
        (8_000, 40),
        (44_100, 221),
        (48_000, 240),
        (192_000, 960),
        (768_000, 3_840),
    ] {
        for &kind in Kind::ALL {
            let mut effect = make(kind, rate).unwrap();
            let late = if kind == Kind::Limiter { frames } else { 0 };
            assert_eq!(effect.latency(), late, "{} at {rate}", kind.name());
            // At the lowest and the highest rate too it gives numbers.
            let [left, right] = sides(effect.as_mut(), &noise(1, 4_000), &noise(2, 4_000));
            assert!(left.iter().chain(&right).all(|x| x.is_finite()));
        }
    }
}

#[test]
fn rack_delay_scales_glides_by_sample_rate() {
    let mut echo96 = make(Kind::Delay, 96_000).unwrap();
    // Mix = 0 (dry only) before the first frame, then glide to Mix = 1 (wet only, silent buffer -> 0.0).
    echo96.set(3, 0.0);
    let mut l = [1.0f32; 1];
    let mut r = [1.0f32; 1];
    echo96.process(&mut l, &mut r);
    assert_eq!(l[0], 1.0);

    echo96.set(3, 1.0);
    let mut l = vec![1.0f32; 960];
    let mut r = vec![1.0f32; 960];
    echo96.process(&mut l, &mut r);
    // At 96 kHz, 10 ms glide is 960 frames: halfway at frame 480 (not already finished as at 48 kHz).
    assert!(
        l[479] > 0.35 && l[479] < 0.65,
        "at frame 480 of 960: {}",
        l[479]
    );
    assert!(l[959].abs() < 1e-6, "at frame 960: {}", l[959]);
}

// ----------------------------------------------------------------- limiter

#[test]
fn the_limiter_lets_no_sample_out_above_its_ceiling() {
    let two_seconds = 2 * RATE as usize;
    let cases = [
        (-12.0, drums(1.0, two_seconds), "drums at full level"),
        (-6.0, drums(1.0, two_seconds), "drums at full level"),
        (-1.0, drums(2.0, two_seconds), "drums 6 dB over"),
        (-1.0, drums(4.0, two_seconds), "drums 12 dB over"),
        (-1.0, sine(440.0, 2.0, two_seconds), "a tone 6 dB over"),
        (-24.0, noise(9, two_seconds), "noise"),
    ];
    for (ceiling_db, sound, name) in cases {
        let mut limiter = made(Kind::Limiter);
        // Before the first frame: it holds at once.
        limiter.set(0, ceiling_db);
        let heard = through(limiter.as_mut(), &sound);
        let ceiling = 10f32.powf(ceiling_db / 20.0);
        let over = db(f64::from(largest(&heard) / ceiling));
        // To a thousandth of a dB: the limiter works out its ceiling from the dB in its own way.
        assert!(
            over < 0.001,
            "{name}, ceiling {ceiling_db}: {over:.5} dB over"
        );
        println!("{name}, ceiling {ceiling_db}: largest sample {over:+.5} dB from it");
        // And it is a ceiling, not a level far under it.
        assert!(over > -0.5, "{name}, ceiling {ceiling_db}: {over:.3} dB");
    }
}

#[test]
fn under_its_ceiling_the_limiter_changes_nothing_and_is_5_ms_late() {
    let mut limiter = made(Kind::Limiter);
    limiter.set(0, -12.0);
    // 8 dB under the ceiling.
    let tone = sine(440.0, 0.1, RATE as usize);
    let heard = through(limiter.as_mut(), &tone);
    assert_eq!(heard[..LATE], [0.0; LATE]);
    assert!(
        bits(&heard[LATE..]) == bits(&tone[..tone.len() - LATE]),
        "no gain of its own"
    );
    // A drum that begins at full level is first heard on that frame.
    let mut limiter = made(Kind::Limiter);
    let heard = through(limiter.as_mut(), &drums(1.0, 4_000));
    assert_eq!(heard.iter().position(|x| *x != 0.0), Some(LATE));
}

#[test]
fn a_rack_of_one_limiter_is_the_limiter_with_those_settings() {
    let config = LimiterConfig {
        ceiling_db: -9.0,
        release_ms: 200.0,
        look_ahead_ms: 5.0,
        ..LimiterConfig::SAFETY
    };
    let mut alone = Limiter::new(RATE, 2, config).unwrap();
    let (mut wanted_left, mut wanted_right) = (noise(3, 20_000), noise(4, 20_000));
    alone
        .process(&mut [&mut wanted_left, &mut wanted_right])
        .unwrap();

    let mut rack = Rack::new(RATE).unwrap();
    assert!(rack.insert(0, made(Kind::Limiter)).is_ok());
    assert!(rack.set(0, 0, -9.0) && rack.set(0, 1, 200.0));
    assert_eq!(rack.latency(), LATE);
    let (mut left, mut right) = (noise(3, 20_000), noise(4, 20_000));
    for (l, r) in left.chunks_mut(100).zip(right.chunks_mut(100)) {
        rack.process(l, r).unwrap();
    }
    assert!(bits(&left) == bits(&wanted_left) && bits(&right) == bits(&wanted_right));
}

#[test]
fn switched_off_the_limiter_keeps_its_5_ms_and_comes_back_as_a_new_one() {
    let mut rack = Rack::new(RATE).unwrap();
    assert!(rack.insert(0, made(Kind::Limiter)).is_ok());
    assert!(rack.set(0, 0, -12.0));
    // Loud for 9,000 frames, then quiet, far under the ceiling. Off at 3,000, on again at 12,000.
    let sound: Vec<f32> = noise(5, 20_000)
        .iter()
        .enumerate()
        .map(|(n, x)| if n < 9_000 { *x } else { 0.01 * x })
        .collect();
    let (mut left, mut right) = (sound.clone(), sound.clone());
    for (block, (l, r)) in left.chunks_mut(100).zip(right.chunks_mut(100)).enumerate() {
        match block {
            30 => assert!(rack.set_bypass(0, true)),
            120 => assert!(rack.set_bypass(0, false)),
            _ => {}
        }
        assert_eq!(rack.latency(), LATE, "bypass keeps the time");
        rack.process(l, r).unwrap();
    }
    assert!(bits(&left) == bits(&right));
    let ceiling = 10f32.powf(-12.0 / 20.0);
    assert!(largest(&left[..3_000]) <= ceiling && largest(&left[1_000..3_000]) > 0.9 * ceiling);
    // Off, after its fade of 480 frames: the sound that came in, loud and then quiet, 5 ms late.
    assert!(largest(&left[3_480..9_000]) > 0.99);
    assert!(bits(&left[3_480..12_000]) == bits(&sound[3_480 - LATE..12_000 - LATE]));
    // On again, after 240 frames unheard and its fade: a limiter that held the loud sound when it was switched off
    // would still turn this quiet one down. This one is new, so the quiet sound passes as it is.
    let on = 12_000 + LATE + 480;
    assert!(bits(&left[on..]) == bits(&sound[on - LATE..20_000 - LATE]));
}

// -------------------------------------------------------------- compressor

#[test]
fn under_its_knee_the_compressor_changes_nothing() {
    // The knee is 12 dB wide, half of it under the threshold.
    for (threshold_db, level, name) in [(-18.0, 0.01, "-40 dB"), (-40.0, 0.005, "-46 dB")] {
        let mut compressor = made(Kind::Compressor);
        compressor.set(0, threshold_db);
        let tone = sine(440.0, level, RATE as usize);
        let heard = through(compressor.as_mut(), &tone);
        assert!(
            bits(&heard) == bits(&tone),
            "a tone at {name} under a threshold of {threshold_db}"
        );
    }
}

#[test]
fn over_its_knee_the_compressor_holds_its_ratio() {
    // A tone at full level, 18 dB over the threshold, comes out 18 / ratio over it.
    for (ratio, wanted) in [(4.0, -13.5), (2.0, -9.0), (20.0, -17.1), (1.0, 0.0)] {
        let mut compressor = made(Kind::Compressor);
        compressor.set(1, ratio);
        let gain = gain_at(compressor.as_mut(), 440.0, 1.0);
        assert!((gain - wanted).abs() < 0.1, "ratio {ratio}: {gain:.2} dB");
    }
    // The threshold moves the same line.
    let mut compressor = made(Kind::Compressor);
    compressor.set(0, -30.0);
    let gain = gain_at(compressor.as_mut(), 440.0, 1.0);
    assert!((gain + 22.5).abs() < 0.1, "threshold -30: {gain:.2} dB");
}

#[test]
fn the_knee_and_the_gain_of_the_compressor_are_what_their_knobs_say() {
    // A tone at the threshold. In the middle of a knee of 12 dB a ratio of 4 takes 12 / 8 * 3 / 4 = 1.125 dB.
    let at_threshold = 10f64.powf(-18.0 / 20.0);
    let mut compressor = made(Kind::Compressor);
    let gain = gain_at(compressor.as_mut(), 440.0, at_threshold);
    assert!((gain + 1.125).abs() < 0.1, "knee 12: {gain:.3} dB");
    let mut compressor = made(Kind::Compressor);
    compressor.set(4, 0.0);
    let gain = gain_at(compressor.as_mut(), 440.0, at_threshold);
    assert!(gain.abs() < 0.05, "no knee: {gain:.3} dB");
    // Gain is added to everything, and is 0 until somebody turns it.
    let mut compressor = made(Kind::Compressor);
    compressor.set(5, 6.0);
    let gain = gain_at(compressor.as_mut(), 440.0, 0.01);
    assert!((gain - 6.0).abs() < 0.01, "gain 6: {gain:.3} dB");
}

#[test]
fn the_compressor_of_the_rack_is_the_compressor_with_those_settings() {
    let mut config = CompressorConfig::new();
    config.threshold_db = -30.0;
    config.ratio = 8.0;
    config.attack_ms = 3.0;
    config.release_ms = 400.0;
    config.knee_db = 4.0;
    config.output_gain_db = 5.0;
    let mut alone = Compressor::new(RATE, 2, config).unwrap();
    let (mut wanted_left, mut wanted_right) = (noise(6, 20_000), noise(7, 20_000));
    alone
        .process(&mut [&mut wanted_left, &mut wanted_right])
        .unwrap();

    let mut compressor = made(Kind::Compressor);
    for (knob, value) in [-30.0, 8.0, 3.0, 400.0, 4.0, 5.0].into_iter().enumerate() {
        compressor.set(knob, value);
    }
    let [left, right] = sides(compressor.as_mut(), &noise(6, 20_000), &noise(7, 20_000));
    assert!(bits(&left) == bits(&wanted_left) && bits(&right) == bits(&wanted_right));
}

// --------------------------------------------------------------- equalizer

#[test]
fn each_band_of_the_equalizer_has_its_gain_at_its_frequency() {
    // With every gain at 0 nothing is changed.
    let mut flat = made(Kind::Equalizer);
    let sound = noise(8, 10_000);
    let heard = through(flat.as_mut(), &sound);
    let off = heard.iter().zip(&sound).map(|(a, b)| (a - b).abs());
    assert!(off.fold(0.0, f32::max) < 1e-6);

    // One knob turned, and by how many dB a tone at each frequency is then louder, within how much.
    let near = |knob: usize, value: f32, hz: f64, wanted: f64, within: f64| {
        let mut eq = made(Kind::Equalizer);
        eq.set(knob, value);
        let gain = gain_at(eq.as_mut(), hz, 0.1);
        assert!(
            (gain - wanted).abs() < within,
            "knob {knob} at {value}, {hz} Hz: {gain:.2} dB"
        );
    };
    // The low shelf: half its gain at 120 Hz, all of it far below, nothing far above.
    near(0, 12.0, 120.0, 6.0, 0.1);
    near(0, 12.0, 20.0, 12.0, 0.5);
    near(0, 12.0, 1_000.0, 0.0, 0.3);
    near(0, -24.0, 120.0, -12.0, 0.1);
    // The bell: all of its gain at 1 kHz, nothing far from it.
    near(1, 12.0, 1_000.0, 12.0, 0.05);
    near(1, -24.0, 1_000.0, -24.0, 0.05);
    near(1, 12.0, 100.0, 0.0, 0.3);
    near(1, 12.0, 10_000.0, 0.0, 0.3);
    // The high shelf: half its gain at 6 kHz, all of it far above, nothing far below.
    near(2, -12.0, 6_000.0, -6.0, 0.1);
    near(2, -12.0, 20_000.0, -12.0, 0.5);
    near(2, -12.0, 500.0, 0.0, 0.3);
    near(2, 24.0, 6_000.0, 12.0, 0.1);
}

#[test]
fn the_frequencies_and_the_width_of_the_equalizer_follow_their_knobs() {
    let tuned = |knobs: &[(usize, f32)], hz: f64| {
        let mut eq = made(Kind::Equalizer);
        for (knob, value) in knobs {
            eq.set(*knob, *value);
        }
        gain_at(eq.as_mut(), hz, 0.1)
    };
    // Each band moved: its mark is where its frequency knob says.
    let low = tuned(&[(0, 12.0), (3, 500.0)], 500.0);
    let mid = tuned(&[(1, 12.0), (4, 3_000.0)], 3_000.0);
    let high = tuned(&[(2, 12.0), (6, 2_000.0)], 2_000.0);
    assert!((low - 6.0).abs() < 0.1 && (mid - 12.0).abs() < 0.05 && (high - 6.0).abs() < 0.1);
    // A narrow bell leaves more alone a third of an octave beside it.
    let wide = tuned(&[(1, 12.0), (5, 1.0)], 1_260.0);
    let narrow = tuned(&[(1, 12.0), (5, 8.0)], 1_260.0);
    assert!(wide > 9.0 && narrow < 4.0, "{wide:.2} {narrow:.2}");
}

#[test]
fn the_equalizer_of_the_rack_is_the_equalizer_with_those_settings() {
    let shelf = std::f64::consts::FRAC_1_SQRT_2;
    let bands = [
        (BiquadMode::LowShelf { gain_db: 7.0 }, 200.0, shelf),
        (BiquadMode::Peak { gain_db: -9.0 }, 2_500.0, 3.0),
        (BiquadMode::HighShelf { gain_db: 4.0 }, 8_000.0, shelf),
    ]
    .map(|(mode, freq_hz, q)| BiquadConfig { mode, freq_hz, q });
    let mut alone = Equalizer::new(RATE, 2, &bands).unwrap();
    let (mut wanted_left, mut wanted_right) = (noise(10, 20_000), noise(11, 20_000));
    alone
        .process(&mut [&mut wanted_left, &mut wanted_right])
        .unwrap();

    let mut eq = made(Kind::Equalizer);
    let knobs = [7.0, -9.0, 4.0, 200.0, 2_500.0, 3.0, 8_000.0];
    for (knob, value) in knobs.into_iter().enumerate() {
        eq.set(knob, value);
    }
    let [left, right] = sides(eq.as_mut(), &noise(10, 20_000), &noise(11, 20_000));
    assert!(bits(&left) == bits(&wanted_left) && bits(&right) == bits(&wanted_right));
}

// ------------------------------------------------------------------ reverb

/// Noise with its high part taken away, so that the room's damping, which takes high tones sooner, has little to do.
fn low_noise(seed: u32, frames: usize) -> Vec<f32> {
    let mut low = 0.0f32;
    noise(seed, frames)
        .iter()
        .map(|x| {
            low += 0.02 * (x - low);
            low * 8.0
        })
        .collect()
}

#[test]
fn the_reverb_falls_by_60_db_in_the_time_of_its_decay_knob() {
    for seconds in [0.5f32, 1.4, 3.0] {
        let mut room = made(Kind::Reverb);
        room.set(0, 1.0);
        room.set(1, seconds);
        // Half a second of low noise, and then the room alone.
        let (second, decay) = (RATE as usize, (seconds * RATE as f32) as usize);
        let burst = |seed: u32| {
            let mut side = low_noise(seed, second / 2);
            side.resize(second + decay, 0.0);
            side
        };
        let [left, right] = sides(room.as_mut(), &burst(3), &burst(5));
        // Two windows half a decay apart, after the last early echo, and each longer than the longest echo.
        let (from, long) = (second * 7 / 10, (decay / 8).max(second * 6 / 100));
        let at = |start: usize| {
            let (l, r) = (&left[start..start + long], &right[start..start + long]);
            (strength(l).powi(2) + strength(r).powi(2)).sqrt()
        };
        let fell = db(at(from) / at(from + decay / 2));
        assert!(
            (fell - 30.0).abs() < 2.0,
            "{seconds} s: {fell:.2} dB in half of it"
        );
    }
}

#[test]
fn the_mix_of_the_reverb_goes_from_the_sound_alone_to_the_room_alone() {
    let sound = noise(12, 6_000);
    let mut room = made(Kind::Reverb);
    room.set(0, 0.0);
    let heard = through(room.as_mut(), &sound);
    let off = heard.iter().zip(&sound).map(|(a, b)| (a - b).abs());
    assert!(off.fold(0.0, f32::max) < 1e-6, "mix 0");
    // The room alone answers a little later: the first frame holds nothing of the sound.
    let mut room = made(Kind::Reverb);
    room.set(0, 1.0);
    let [left, right] = sides(room.as_mut(), &sound, &sound);
    assert_eq!((left[0], right[0]), (0.0, 0.0));
    assert!(strength(&left[2_000..]) > 0.05 && bits(&left) != bits(&right));
}

#[test]
fn the_reverb_of_the_rack_is_the_reverb_with_those_settings() {
    let config = ReverbConfig {
        decay_ms: 2_500.0,
        mix: 0.4,
        ..ReverbConfig::DEFAULT
    };
    let mut alone = Reverb::new(RATE, config).unwrap();
    let (mut wanted_left, mut wanted_right) = (noise(13, 20_000), noise(14, 20_000));
    alone.process(&mut wanted_left, &mut wanted_right).unwrap();

    let mut room = made(Kind::Reverb);
    room.set(0, 0.4);
    room.set(1, 2.5);
    let [left, right] = sides(room.as_mut(), &noise(13, 20_000), &noise(14, 20_000));
    assert!(bits(&left) == bits(&wanted_left) && bits(&right) == bits(&wanted_right));
}
