//! Tests for microtonal [`TuningTable`], per-note MPE expression (`set_note_pitch` and
//! `set_note_expression`), and bit-exact deterministic reseeding (`Noise::reseed` and
//! `Instrument::reseed`).

mod util;

use cantrips_synth::{
    Hat, Instrument, Mode, Noise, NoteId, Oscillator, Playing, Shape, Snare, TuningTable, Voice, hz,
};
use util::{
    ATTACK, CUTOFF, Classic, NOISE, RELEASE, RESONANCE, SHAPE, SUSTAIN, VOLUME, classic,
    fingerprint, level_at, max_step, peak, render,
};

const RATE: u32 = 48_000;

#[test]
fn microtonal_just_intonation_chord_hits_exact_pure_ratios() {
    // 5-limit Just Intonation scale anchored on C4 (key 60 = 264.0 Hz), Scala `.scl` style:
    // Major third (key 64) = 5/4 = 386.31371 cents -> 330.0 Hz (12-TET would be 332.619 Hz!)
    // Perfect fifth (key 67) = 3/2 = 701.95500 cents -> 396.0 Hz (12-TET would be 395.553 Hz!)
    let ji_scala_cents: [f32; 12] = [
        111.731_285,
        203.91,
        315.641_3,
        386.313_72,
        498.045,
        590.223_7,
        701.955,
        813.686_3,
        884.358_7,
        996.09,
        1_088.268_7,
        1_200.0,
    ];
    let tuning = TuningTable::from_cents(60, 264.0, &ji_scala_cents);
    assert!((tuning.hz(60.0) - 264.0).abs() < 1e-3);
    assert!((tuning.hz(64.0) - 330.0).abs() < 1e-2);
    assert!((tuning.hz(67.0) - 396.0).abs() < 1e-2);
    assert!((tuning.hz(72.0) - 528.0).abs() < 1e-2);

    // Pure sine voices so we can measure exact beat frequencies & bin centers at high FFT resolution.
    let mut synth = classic(RATE, 4).without_limiter();
    synth.set(SHAPE, 0.0); // Sine
    synth.set(CUTOFF, 20_000.0);
    synth.set(ATTACK, 0.002);
    synth.set(SUSTAIN, 1.0);
    synth.set(VOLUME, 0.25);
    synth.set_tuning(tuning);

    synth.note_on(NoteId(1), 60.0, 1.0, 0);
    synth.note_on(NoteId(2), 64.0, 1.0, 0);
    synth.note_on(NoteId(3), 67.0, 1.0, 0);

    // 2 seconds at 48 kHz -> 65,536-sample FFT gives 0.732 Hz bin spacing, easily separating
    // pure 330.0 Hz (5:4) from 12-TET 332.62 Hz!
    let (left, _) = render(&mut synth, 70_000, 128);
    let steady = &left[2_048..2_048 + 65_536];

    // Hann-windowed coherent correlation so sidelobes 3.5 bins away are < -50 dB (not -21 dB rectangular).
    let coherent_amp = |target_hz: f64| {
        let len = steady.len() as f64;
        let (mut s, mut c, mut w_sum) = (0.0f64, 0.0f64, 0.0f64);
        for (n, &x) in steady.iter().enumerate() {
            let w = 0.5 * (1.0 - (core::f64::consts::TAU * n as f64 / (len - 1.0)).cos());
            let p = core::f64::consts::TAU * target_hz * n as f64 / f64::from(RATE);
            s += f64::from(x) * w * p.sin();
            c += f64::from(x) * w * p.cos();
            w_sum += w;
        }
        2.0 * (s * s + c * c).sqrt() / w_sum
    };

    assert!(
        (coherent_amp(264.0) - 0.25).abs() < 0.01,
        "root 264 Hz: {}",
        coherent_amp(264.0)
    );
    assert!(
        (coherent_amp(330.0) - 0.25).abs() < 0.01,
        "pure 5:4 third 330 Hz: {}",
        coherent_amp(330.0)
    );
    assert!(
        (coherent_amp(396.0) - 0.25).abs() < 0.01,
        "pure 3:2 fifth 396 Hz: {}",
        coherent_amp(396.0)
    );
    assert!(
        coherent_amp(332.619) < 0.01,
        "12-TET major third leaked into JI chord: {}",
        coherent_amp(332.619)
    );

    // Also verify `TuningTable::from_frequencies` retunes held notes live.
    let mut custom = [440.0f32; 128];
    custom[60] = 300.0;
    custom[64] = 375.0;
    custom[67] = 450.0;
    synth.set_tuning(TuningTable::from_frequencies(custom));
    let (retuned, _) = render(&mut synth, 36_000, 128);
    let win = &retuned[2_048..2_048 + 32_768];
    assert!(level_at(win, 300.0, RATE) > 0.22);
    assert!(level_at(win, 375.0, RATE) > 0.22);
    assert!(level_at(win, 450.0, RATE) > 0.22);
}

#[test]
fn polyphonic_mpe_per_note_pitch_glide_bends_one_voice_while_other_stays_steady() {
    let mut synth = classic(RATE, 4).without_limiter();
    synth.set(SHAPE, 0.0); // Sine
    synth.set(CUTOFF, 20_000.0);
    synth.set(ATTACK, 0.002);
    synth.set(SUSTAIN, 1.0);
    synth.set(VOLUME, 0.3);

    // Hold two notes simultaneously: Note 1 = C4 (60.0 -> 261.63 Hz), Note 2 = G3 (55.0 -> 196.00 Hz).
    assert!(synth.note_on(NoteId(1), 60.0, 1.0, 0));
    assert!(synth.note_on(NoteId(2), 55.0, 1.0, 0));
    let (before, _) = render(&mut synth, 4_800, 64);

    // Bend ONLY Note 1 up +7 semitones to G4 (67.0 -> 392.00 Hz); Note 2 stays held at G3 (55.0).
    synth.set_note_pitch(NoteId(1), 67.0);
    let (after, _) = render(&mut synth, 24_000, 64);

    // 1. Click-free transition across the bend boundary:
    let max_expected_slope = 0.3 * core::f32::consts::TAU * (hz(67.0) + hz(55.0)) / RATE as f32;
    let (step, at_frame) = max_step(*before.last().unwrap(), &after[..2_400]);
    assert!(
        step <= 1.15 * max_expected_slope,
        "MPE pitch bend clicked with step {step} at frame {at_frame} (bound {max_expected_slope})"
    );

    // 2. After the 20 ms (960-frame) glide settles, Note 2 is STILL at key 55 (196 Hz),
    //    key 60 (261.63 Hz) is gone, and Note 1 is now at key 67 (392 Hz)!
    let settled = &after[4_096..4_096 + 16_384];
    let amp_g3 = level_at(settled, f64::from(hz(55.0)), RATE);
    let amp_c4 = level_at(settled, f64::from(hz(60.0)), RATE);
    let amp_g4 = level_at(settled, f64::from(hz(67.0)), RATE);
    assert!(
        (amp_g3 - 0.30).abs() < 0.02,
        "unbent Note 2 moved: {amp_g3}"
    );
    assert!(
        (amp_g4 - 0.30).abs() < 0.02,
        "bent Note 1 missing at +7 st: {amp_g4}"
    );
    assert!(amp_c4 < 0.005, "old Note 1 pitch still present: {amp_c4}");

    // 3. Mono mode per-note pitchbend also glides smoothly even when portamento `set_glide` is 0.
    let mut mono = classic(RATE, 2).without_limiter();
    mono.set_mode(Mode::Mono);
    mono.set(SHAPE, 0.0);
    mono.set(CUTOFF, 20_000.0);
    mono.set(SUSTAIN, 1.0);
    mono.set(VOLUME, 0.3);
    mono.note_on(NoteId(10), 60.0, 1.0, 0);
    let (m_before, _) = render(&mut mono, 2_400, 64);
    mono.set_note_pitch(NoteId(10), 72.0);
    let (m_after, _) = render(&mut mono, 18_000, 64);
    let mono_bound = 0.3 * core::f32::consts::TAU * hz(72.0) / RATE as f32;
    let (m_step, _) = max_step(*m_before.last().unwrap(), &m_after[..2_000]);
    assert!(m_step <= 1.15 * mono_bound, "mono MPE step {m_step}");
    assert!(
        (level_at(&m_after[1_500..1_500 + 16_384], f64::from(hz(72.0)), RATE) - 0.30).abs() < 0.02
    );
}

#[test]
fn per_note_mpe_pressure_and_timbre_modulate_voices_independently() {
    let mut synth = classic(RATE, 4).without_limiter();
    synth.set(SHAPE, 2.0); // Sawtooth (rich harmonics)
    synth.set(CUTOFF, 1_200.0);
    synth.set(RESONANCE, 0.707);
    synth.set(ATTACK, 0.002);
    synth.set(SUSTAIN, 1.0);
    synth.set(VOLUME, 0.25);

    // Use C5 (key 72 -> 523.25 Hz) and D5 (key 74 -> 587.33 Hz) so their 4th harmonics
    // (`2093 Hz` vs `2349 Hz`) sit 256 Hz (87 FFT bins) apart with zero sidelobe overlap.
    assert!(synth.note_on(NoteId(1), 72.0, 1.0, 0));
    assert!(synth.note_on(NoteId(2), 74.0, 1.0, 0));
    let _ = render(&mut synth, 2_400, 64);

    synth.set_note_expression(NoteId(1), 1.2, 2.5);
    synth.set_note_expression(NoteId(2), 0.25, -2.0);
    let (left, _) = render(&mut synth, 24_000, 64);
    let settled = &left[4_096..4_096 + 16_384];

    let f1 = f64::from(hz(72.0)); // ~523.25 Hz
    let f2 = f64::from(hz(74.0)); // ~587.33 Hz

    // Fundamental of Note 1 (pressure 1.2, cutoff ~6.8 kHz) vs Note 2 (pressure 0.25, cutoff ~300 Hz).
    let fund1 = level_at(settled, f1, RATE);
    let fund2 = level_at(settled, f2, RATE);
    assert!(
        fund1 > 4.0 * fund2,
        "pressure failed to separate voice levels: fund1={fund1:.4}, fund2={fund2:.4}"
    );

    // 4th harmonic ratio (`4 * f1 = 2093 Hz` vs `4 * f2 = 2349 Hz`), normalized by each note's own fundamental:
    // Note 1's ~6.8 kHz filter passes 2093 Hz nearly flat (~0.25 of fundamental), while Note 2's 300 Hz
    // 12 dB/oct low-pass attenuates 2349 Hz (> 10x gentler than 587 Hz) dramatically!
    let h4_note1 = level_at(settled, 4.0 * f1, RATE) / fund1;
    let h4_note2 = level_at(settled, 4.0 * f2, RATE) / fund2;
    assert!(
        h4_note1 > 8.0 * h4_note2,
        "per-note timbre cutoff failed: bright ratio {h4_note1:.5} vs dark ratio {h4_note2:.5}"
    );

    // Also verify fallback timbre + pressure on a custom table-less (`&[]`) sawtooth voice!
    struct RawSaw(Oscillator, bool);
    impl Voice for RawSaw {
        fn start(&mut self, _: &Playing) {
            self.1 = true;
        }
        fn release(&mut self) {
            self.1 = false;
        }
        fn tick(&mut self, note: &Playing, _: &[f32]) -> [f32; 2] {
            let s = if self.1 {
                self.0.tick(note.hz) * 0.2
            } else {
                0.0
            };
            [s, s]
        }
        fn level(&self) -> f32 {
            if self.1 { 1.0 } else { 0.0 }
        }
        fn is_silent(&self) -> bool {
            !self.1
        }
        fn reset(&mut self) {
            self.1 = false;
            self.0.reset();
        }
    }

    let mut raw_dark = Instrument::new(RATE, &[], 2, |_| {
        RawSaw(Oscillator::new(RATE, Shape::Saw), false)
    })
    .unwrap()
    .without_limiter();
    raw_dark.note_on(NoteId(1), 55.0, 1.0, 0);
    raw_dark.set_note_expression(NoteId(1), 0.5, -2.0);
    let (dark_out, _) = render(&mut raw_dark, 20_000, 128);

    let mut raw_bright = Instrument::new(RATE, &[], 2, |_| {
        RawSaw(Oscillator::new(RATE, Shape::Saw), false)
    })
    .unwrap()
    .without_limiter();
    raw_bright.note_on(NoteId(1), 55.0, 1.0, 0);
    raw_bright.set_note_expression(NoteId(1), 1.0, 2.0);
    let (bright_out, _) = render(&mut raw_bright, 20_000, 128);

    assert!(peak(&bright_out[4_000..]) > 1.8 * peak(&dark_out[4_000..]));
    let hi_bright = level_at(&bright_out[2_048..2_048 + 16_384], 12.0 * f2, RATE);
    let hi_dark = level_at(&dark_out[2_048..2_048 + 16_384], 12.0 * f2, RATE);
    assert!(hi_bright > 6.0 * hi_dark, "{hi_bright} vs {hi_dark}");
}

#[test]
fn deterministic_reseed_replays_bit_for_bit_across_noise_voices_and_limiter() {
    // 1. Standalone Noise::reseed bit-exactness across edge seeds.
    for seed in [0u32, 1, 7, 0xDEAD_BEEF, u32::MAX] {
        let mut expected = Noise::new(seed);
        let mut ref_buf = [0.0f32; 256];
        expected.process(&mut ref_buf);

        let mut reused = Noise::new(seed ^ 0x1234_5678);
        for _ in 0..999 {
            let _ = reused.tick();
        }
        reused.reseed(seed);
        let mut replay_buf = [0.0f32; 256];
        reused.process(&mut replay_buf);
        for (a, b) in ref_buf.iter().zip(&replay_buf) {
            assert_eq!(a.to_bits(), b.to_bits(), "Noise::reseed({seed}) mismatch");
        }
    }

    // 2. Full polyphonic Classic synth replay (with heavy noise, voice stealing, MPE expression and limiter!).
    let play_sequence = |synth: &mut Instrument<Classic>| -> (Vec<f32>, Vec<f32>) {
        synth.set(NOISE, 0.85);
        synth.set(VOLUME, 0.95); // loud enough to engage the safety limiter!
        synth.set(RELEASE, 0.25);
        synth.note_on(NoteId(1), 48.0, 1.0, 0);
        synth.note_on(NoteId(2), 55.0, 0.9, 50);
        synth.note_on(NoteId(3), 60.0, 0.8, 110); // steals voice 1 (2-voice instrument)
        let (mut l, mut r) = render(synth, 1_024, 64);

        synth.set_note_pitch(NoteId(2), 62.0);
        synth.set_note_expression(NoteId(3), 1.3, 1.5);
        synth.note_off(NoteId(2), 200);
        let (l2, r2) = render(synth, 2_048, 97);
        l.extend(l2);
        r.extend(r2);
        (l, r)
    };

    // Fresh instrument vs `reseed(0)` after chaotic dirtying:
    let mut fresh = classic(RATE, 2);
    let (fresh_l, fresh_r) = play_sequence(&mut fresh);

    // Dirty `fresh` thoroughly with unplayed queued notes, mono glides, different controls and limiter hits!
    fresh.set_mode(Mode::Mono);
    fresh.set_glide(0.2);
    fresh.note_on(NoteId(99), 84.0, 1.0, 0);
    let _ = render(&mut fresh, 4_000, 128);
    fresh.note_on(NoteId(100), 36.0, 1.0, 5_000); // left pending in queue!
    fresh.set_mode(Mode::Poly);

    // Reseed with seed 0 (matches initial slot seeds 0, 1, 2, 3!) and replay:
    fresh.reseed(0);
    let (re0_l, re0_r) = play_sequence(&mut fresh);
    assert_eq!(fingerprint(&fresh_l), fingerprint(&re0_l));
    assert_eq!(fingerprint(&fresh_r), fingerprint(&re0_r));

    // Reseed with arbitrary game seed 0xCAFE_BABE twice, with dirty chaos in between:
    fresh.reseed(0xCAFE_BABE);
    let (game1_l, game1_r) = play_sequence(&mut fresh);
    assert_ne!(
        fingerprint(&game1_l),
        fingerprint(&fresh_l),
        "different seed should produce distinct noise realization"
    );

    // Dirty again, then reseed(0xCAFE_BABE) and verify 100% bit-exact match!
    fresh.note_on(NoteId(77), 72.0, 1.0, 0);
    let _ = render(&mut fresh, 3_333, 33);
    fresh.reseed(0xCAFE_BABE);
    let (game2_l, game2_r) = play_sequence(&mut fresh);
    for ((a, b), (ar, br)) in game1_l
        .iter()
        .zip(&game2_l)
        .zip(game1_r.iter().zip(&game2_r))
    {
        assert_eq!(a.to_bits(), b.to_bits());
        assert_eq!(ar.to_bits(), br.to_bits());
    }

    // 3. Built-in noisy drums (`Snare` and `Hat`) also replay bit-for-bit after `Instrument::reseed`.
    let mut snares = Instrument::new(RATE, &Snare::TABLE, 2, |n| Snare::new(RATE, n)).unwrap();
    snares.reseed(0x5150);
    snares.note_on(NoteId(1), 38.0, 1.0, 0);
    snares.note_on(NoteId(2), 38.0, 0.7, 400);
    let (s1, _) = render(&mut snares, 4_000, 128);

    let _ = render(&mut snares, 2_000, 64);
    snares.reseed(0x5150);
    snares.note_on(NoteId(1), 38.0, 1.0, 0);
    snares.note_on(NoteId(2), 38.0, 0.7, 400);
    let (s2, _) = render(&mut snares, 4_000, 128);
    assert_eq!(fingerprint(&s1), fingerprint(&s2));

    let mut hats = Instrument::new(RATE, &Hat::TABLE, 2, |n| Hat::new(RATE, n)).unwrap();
    hats.set(Hat::METAL, 0.5);
    hats.reseed(0x7777);
    hats.note_on(NoteId(1), 42.0, 1.0, 0);
    let (h1, _) = render(&mut hats, 3_000, 64);

    hats.note_on(NoteId(2), 42.0, 1.0, 10);
    let _ = render(&mut hats, 1_500, 64);
    hats.reseed(0x7777);
    hats.note_on(NoteId(1), 42.0, 1.0, 0);
    let (h2, _) = render(&mut hats, 3_000, 64);
    assert_eq!(fingerprint(&h1), fingerprint(&h2));
}
