//! Verifies that all IIR, delay, reverb, ballistics and resampler states flush subnormals in software
//! (`|x| < 1e-24 -> 0.0`) so WASM Web Workers and RISC-V cores never hit subnormal traps.

use cantrips::biquad::{Biquad, BiquadConfig, BiquadMode};
use cantrips::delay::{DelayConfig, StereoDelay};
use cantrips::eq::Equalizer;
use cantrips::filter::Filter;
use cantrips::meter::{Ballistics, BallisticsConfig, Coefficients};
use cantrips::resample::Resampler;
use cantrips::reverb::{Reverb, ReverbConfig};

#[test]
fn iir_delay_reverb_and_meter_states_never_emit_or_trap_subnormals() {
    let sub = f32::from_bits(1); // smallest positive f32 subnormal (~1.4e-45)
    assert!(sub.is_subnormal());

    // 1. Biquad: impulse decay + subnormal excitation
    let mut bq = Biquad::new(
        48_000.0,
        BiquadConfig {
            mode: BiquadMode::LowPass,
            freq_hz: 400.0,
            q: 4.0,
        },
    );
    let _ = bq.process_sample(1.0);
    for _ in 0..96_000 {
        let y = bq.process_sample(0.0);
        assert!(!y.is_subnormal(), "Biquad emitted subnormal {y:e}");
    }
    assert_eq!(bq.process_sample(0.0), 0.0);
    assert!(!bq.process_sample(sub).is_subnormal());

    // 2. Equalizer
    let mut eq = Equalizer::new(
        48_000,
        1,
        &[BiquadConfig {
            mode: BiquadMode::Peak { gain_db: 12.0 },
            freq_hz: 500.0,
            q: 6.0,
        }],
    )
    .unwrap();
    let mut block = [0.0f32; 64];
    block[0] = 1.0;
    eq.process(&mut [&mut block]).unwrap();
    for _ in 0..600 {
        let mut silence = [0.0f32; 64];
        eq.process(&mut [&mut silence]).unwrap();
        assert!(silence.iter().all(|x| !x.is_subnormal()));
    }
    let mut final_block = [0.0f32; 64];
    eq.process(&mut [&mut final_block]).unwrap();
    assert!(
        final_block
            .iter()
            .all(|&x| !x.is_subnormal() && x.abs() < 1e-22)
    );

    // 3. SVF Filter
    let mut svf = Filter::new(48_000);
    svf.set(300.0, 8.0);
    let _ = svf.tick(1.0);
    for _ in 0..20_000 {
        let y = svf.tick(0.0);
        assert!(!y.is_subnormal(), "Filter emitted subnormal {y:e}");
    }
    assert_eq!(svf.tick(0.0), 0.0);

    // 4. StereoDelay with feedback + damping (including tiny feedback edge case)
    for feedback in [0.5f32, 1e-15] {
        let mut delay = StereoDelay::with_sample_rate(
            48_000,
            16,
            DelayConfig {
                delay_samples: 4,
                feedback,
                damping: 0.6,
                mix: 1.0,
            },
        );
        let _ = delay.process_sample(1.0, -1.0);
        for _ in 0..2_000 {
            let (l, r) = delay.process_sample(0.0, 0.0);
            assert!(
                !l.is_subnormal() && !r.is_subnormal(),
                "StereoDelay emitted subnormal ({l:e}, {r:e})"
            );
        }
        assert_eq!(delay.process_sample(0.0, 0.0), (0.0, 0.0));
        let (sl, sr) = delay.process_sample(sub, -sub);
        assert!(!sl.is_subnormal() && !sr.is_subnormal());
    }

    // 5. Reverb tail decay
    let mut reverb = Reverb::new(
        48_000,
        ReverbConfig {
            decay_ms: 100.0,
            damping: 0.5,
            pre_delay_ms: 2.0,
            mix: 1.0,
        },
    )
    .unwrap();
    let (mut l, mut r) = ([0.0f32; 64], [0.0f32; 64]);
    l[0] = 0.8;
    r[0] = -0.8;
    reverb.process(&mut l, &mut r).unwrap();
    for _ in 0..1_500 {
        let (mut l, mut r) = ([0.0f32; 64], [0.0f32; 64]);
        reverb.process(&mut l, &mut r).unwrap();
        assert!(l.iter().chain(&r).all(|x| !x.is_subnormal()));
    }
    let (mut l, mut r) = ([0.0f32; 64], [0.0f32; 64]);
    reverb.process(&mut l, &mut r).unwrap();
    assert!(l.iter().chain(&r).all(|&x| x == 0.0));

    // 6. Display meter Ballistics decay
    let coeff = Coefficients::new(
        &BallisticsConfig {
            decay_db_per_s: 200.0,
            hold_s: 0.0,
            rms_tau_s: 0.01,
        },
        48_000.0,
        480,
    );
    let mut ballistics = Ballistics::<1>::new();
    let _ = ballistics.process([1.0], [1.0], &coeff);
    let mut last = ballistics.process([0.0], [0.0], &coeff);
    for _ in 0..600 {
        last = ballistics.process([0.0], [0.0], &coeff);
        assert!(
            !last.peak[0].is_subnormal() && !last.rms[0].is_subnormal(),
            "Ballistics emitted subnormal: {last:?}"
        );
    }
    assert_eq!((last.peak[0], last.rms[0]), (0.0, 0.0));

    // 7. Resampler fed subnormal samples
    let mut resampler = Resampler::new(1, 48_000, 44_100).unwrap();
    let sub_in = [sub; 128];
    let mut sub_out = [0.0f32; 128];
    let (_, w) = resampler.process(&[&sub_in], &mut [&mut sub_out]);
    assert!(w > 0);
    assert!(sub_out[..w].iter().all(|&x| x == 0.0));
}
