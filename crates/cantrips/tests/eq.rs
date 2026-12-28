//! Tests for each equaliser requirement.

use cantrips::biquad::{Biquad, BiquadConfig, BiquadMode};
use cantrips::eq::{EqError, Equalizer, MAX_BANDS};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::hint::black_box;
use std::time::Instant;

thread_local!(static CALLS: Cell<usize> = const { Cell::new(0) });

struct Counting;
// SAFETY: every call is passed unchanged to the system allocator.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let _ = CALLS.try_with(|c| c.set(c.get() + 1));
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        let _ = CALLS.try_with(|c| c.set(c.get() + 1));
        unsafe { System.dealloc(ptr, layout) }
    }
}
#[global_allocator]
static ALLOCATOR: Counting = Counting;

fn low(gain_db: f64) -> BiquadConfig {
    BiquadConfig {
        mode: BiquadMode::LowShelf { gain_db },
        freq_hz: 120.0,
        q: 0.707,
    }
}
fn mid(gain_db: f64) -> BiquadConfig {
    BiquadConfig {
        mode: BiquadMode::Peak { gain_db },
        freq_hz: 1_000.0,
        q: 1.0,
    }
}
fn high(gain_db: f64) -> BiquadConfig {
    BiquadConfig {
        mode: BiquadMode::HighShelf { gain_db },
        freq_hz: 6_000.0,
        q: 0.707,
    }
}

fn noise(seed: u32, n: usize) -> Vec<f32> {
    let mut x = seed;
    (0..n)
        .map(|_| {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            ((x >> 8) as f32 / (1 << 23) as f32 - 1.0) * 0.5
        })
        .collect()
}

/// Runs `sound` in blocks of `block`; `change` is called with the frame before each block.
fn run(
    eq: &mut Equalizer,
    sound: &mut [Vec<f32>],
    block: usize,
    mut change: impl FnMut(&mut Equalizer, usize),
) {
    let n = sound[0].len();
    let mut at = 0;
    while at < n {
        change(eq, at);
        let end = (at + block).min(n);
        let mut part: Vec<&mut [f32]> = sound.iter_mut().map(|c| &mut c[at..end]).collect();
        eq.process(&mut part).unwrap();
        at = end;
    }
}

fn bits(sound: &[Vec<f32>]) -> Vec<u32> {
    sound
        .iter()
        .flatten()
        .map(|s| (s + 0.0).to_bits())
        .collect()
}

#[test]
fn still_bands_are_the_filters_one_after_the_other_in_every_channel() {
    let bands = [low(6.0), mid(-9.0), high(4.0)];
    for channels in 1..=8 {
        let mut eq = Equalizer::new(44_100, channels, &bands).unwrap();
        let mut sound: Vec<_> = (0..channels as u32).map(|c| noise(c + 1, 3_000)).collect();
        let mut want = sound.clone();
        run(&mut eq, &mut sound, 128, |_, _| {});
        for c in &mut want {
            let mut filters = bands.map(|b| Biquad::new(44_100.0, b));
            for s in c {
                // One rounding to f32 after each filter, so nearly and not exactly the same.
                *s = filters.iter_mut().fold(*s, |x, f| f.process_sample(x));
            }
        }
        for (got, want) in sound.iter().flatten().zip(want.iter().flatten()) {
            assert!(
                (got - want).abs() < 1e-6,
                "{channels} channels: {got} for {want}"
            );
        }
    }
}

#[test]
fn a_tone_gets_the_gain_asked_for() {
    for (band, hz, db) in [
        (low(6.0), 20.0, 6.0),
        (low(6.0), 5_000.0, 0.0),
        (mid(-12.0), 1_000.0, -12.0),
        (high(9.0), 18_000.0, 9.0),
    ] {
        let mut eq = Equalizer::new(48_000, 1, &[band]).unwrap();
        let tone = |i: usize| (i as f64 * hz / 48_000.0 * std::f64::consts::TAU).sin() as f32 * 0.1;
        let mut sound = [(0..48_000).map(tone).collect::<Vec<f32>>()];
        run(&mut eq, &mut sound, 512, |_, _| {});
        let peak = sound[0][24_000..]
            .iter()
            .fold(0.0f32, |p, x| p.max(x.abs()));
        let got = 20.0 * f64::from(peak / 0.1).log10();
        assert!((got - db).abs() < 0.15, "{band:?} at {hz} Hz: {got} dB");
    }
}

/// A click is a sudden bend in the wave. The largest bend during a glide, over that of the still filters, against the
/// same for an equaliser that is swapped for another at once.
#[test]
fn a_changed_band_does_not_click() {
    for (from, to) in [
        (mid(0.0), mid(12.0)),
        (low(12.0), low(-12.0)),
        (high(-12.0), high(0.0)),
        (
            mid(12.0),
            BiquadConfig {
                freq_hz: 300.0,
                ..mid(12.0)
            },
        ),
    ] {
        for rate in [44_100, 48_000] {
            let step = std::f64::consts::TAU * 200.0 / f64::from(rate);
            // (1e-4 is 68 dB below the tone.) The change comes at the top of the wave, where a jump is largest.
            let tone = |i: i32| (f64::from(i - 4_800) * step).cos() as f32 * 0.25;
            let sound = || [(0..9_600).map(tone).collect::<Vec<f32>>()];
            let bend = |x: &[f32]| {
                let bends = x.windows(3).map(|w| (w[2] - 2.0 * w[1] + w[0]).abs());
                bends.fold(0.0f32, f32::max)
            };
            let still = |band| {
                let mut x = sound();
                run(
                    &mut Equalizer::new(rate, 1, &[band]).unwrap(),
                    &mut x,
                    480,
                    |_, _| {},
                );
                x[0].clone()
            };
            let (old, new) = (still(from), still(to));
            let calm = bend(&old[4_000..]).max(bend(&new[4_000..]));
            let jump = bend(&[&old[4_700..4_800], &new[4_800..4_900]].concat()) - calm;
            let mut x = sound();
            let mut eq = Equalizer::new(rate, 1, &[from]).unwrap();
            run(&mut eq, &mut x, 480, |eq, at| {
                if at == 4_800 {
                    eq.set_band(0, to).unwrap();
                }
            });
            let glide = bend(&x[0][4_700..7_000]) - calm;
            assert!(
                glide < (jump / 20.0).max(1e-4),
                "{from:?} to {to:?} at {rate}: {glide} against {jump}"
            );
        }
    }
}

#[test]
fn a_glide_ends_after_20_ms_on_the_setting_itself() {
    for rate in [44_100u32, 48_000] {
        let glide = (rate / 50) as usize;
        let mut moved = Equalizer::new(rate, 2, &[mid(0.0), high(3.0)]).unwrap();
        let mut sound = [noise(3, glide * 2), noise(4, glide * 2)];
        run(&mut moved, &mut sound, glide, |eq, at| {
            if at == glide {
                eq.set_band(0, mid(8.0)).unwrap();
            }
        });
        // From here on a pulse sounds as in an equaliser that always had this setting.
        moved.reset();
        let mut fresh = Equalizer::new(rate, 2, &[mid(8.0), high(3.0)]).unwrap();
        let (mut a, mut b) = (
            [noise(5, 500), noise(6, 500)],
            [noise(5, 500), noise(6, 500)],
        );
        run(&mut moved, &mut a, 100, |_, _| {});
        run(&mut fresh, &mut b, 100, |_, _| {});
        assert_eq!(bits(&a), bits(&b));
    }
}

#[test]
fn the_size_of_the_blocks_makes_no_difference() {
    for rate in [44_100, 48_000] {
        let render = |block: usize| {
            let mut eq = Equalizer::new(rate, 3, &[low(3.0), mid(0.0), high(-3.0)]).unwrap();
            let mut sound = [noise(1, 12_000), noise(2, 12_000), noise(3, 12_000)];
            run(&mut eq, &mut sound, block, |eq, at| {
                // The second change comes in the middle of the first one's glide.
                if at == 3_000 {
                    eq.set_band(
                        1,
                        BiquadConfig {
                            freq_hz: 4_000.0,
                            ..mid(9.0)
                        },
                    )
                    .unwrap();
                } else if at == 3_600 {
                    eq.set_band(1, mid(-9.0)).unwrap();
                    eq.set_band(0, low(0.0)).unwrap();
                }
            });
            bits(&sound)
        };
        let want = render(600);
        for block in [1, 8, 25, 100, 200, 300] {
            assert!(render(block) == want, "blocks of {block} at {rate}");
        }
    }
}

#[test]
fn at_0_db_every_sample_passes_bit_for_bit_and_again_after_a_move() {
    let mut eq = Equalizer::new(48_000, 2, &[low(0.0), mid(0.0), high(0.0)]).unwrap();
    let source = [noise(7, 5_000), noise(8, 5_000)];
    let mut sound = source.clone();
    run(&mut eq, &mut sound, 128, |_, _| {});
    assert_eq!(bits(&sound), bits(&source));
    eq.set_band(1, mid(6.0)).unwrap();
    run(&mut eq, &mut sound.clone(), 128, |_, _| {});
    eq.set_band(1, mid(0.0)).unwrap();
    run(
        &mut eq,
        &mut [vec![0.0; 48_000], vec![0.0; 48_000]],
        128,
        |_, _| {},
    );
    let mut sound = source.clone();
    run(&mut eq, &mut sound, 128, |_, _| {});
    assert_eq!(bits(&sound), bits(&source));
}

#[test]
fn a_wrong_call_is_refused_and_changes_nothing() {
    let new =
        |rate, channels, bands: &[BiquadConfig]| Equalizer::new(rate, channels, bands).map(|_| ());
    assert_eq!(new(3_999, 2, &[mid(1.0)]), Err(EqError::SampleRate));
    assert_eq!(new(768_001, 2, &[mid(1.0)]), Err(EqError::SampleRate));
    assert_eq!(new(4_000, 2, &[mid(1.0)]), Ok(()));
    assert_eq!(new(768_000, 2, &[mid(1.0)]), Ok(()));
    assert_eq!(new(48_000, 0, &[mid(1.0)]), Err(EqError::ChannelCount));
    assert_eq!(new(48_000, 9, &[mid(1.0)]), Err(EqError::ChannelCount));
    assert_eq!(new(48_000, 2, &[]), Err(EqError::Band));
    assert_eq!(
        new(48_000, 2, &[mid(1.0); MAX_BANDS + 1]),
        Err(EqError::Band)
    );
    let mut eq = Equalizer::new(48_000, 2, &[mid(6.0)]).unwrap();
    let (mut a, mut b) = ([0.5f32; 8], [0.5f32; 7]);
    assert_eq!(eq.process(&mut [&mut a, &mut b]), Err(EqError::BufferShape));
    assert_eq!(eq.process(&mut [&mut a]), Err(EqError::BufferShape));
    assert_eq!(a, [0.5; 8]);
    assert_eq!(eq.process(&mut [&mut [], &mut []]), Ok(()));
    assert_eq!(eq.set_band(1, mid(0.0)), Err(EqError::Band));
    assert_eq!(eq.set_band(0, low(0.0)), Err(EqError::Kind));
    assert_eq!(eq.band(0), Some(mid(6.0)));
    assert_eq!(eq.band(1), None);
}

#[test]
fn bad_numbers_neither_sound_nor_stay() {
    let odd = BiquadConfig {
        mode: BiquadMode::Peak { gain_db: f64::NAN },
        freq_hz: f64::INFINITY,
        q: f64::NAN,
    };
    let mut eq = Equalizer::new(48_000, 1, &[odd, mid(6.0)]).unwrap();
    assert_eq!(eq.band(0).unwrap().freq_hz, 1_000.0);
    let mut sound = [noise(1, 4_000)];
    sound[0][100] = f32::NAN;
    sound[0][200] = f32::INFINITY;
    run(&mut eq, &mut sound, 64, |eq, at| {
        // Every corner of the settings, faster than a glide.
        let k = at / 64;
        let corner = BiquadConfig {
            mode: BiquadMode::Peak {
                gain_db: [1e9, -1e9, f64::NAN][k % 3],
            },
            freq_hz: [0.0, 1e9, 440.0, -5.0][k % 4],
            q: [0.0, 1e9][k % 2],
        };
        eq.set_band(0, corner).unwrap();
    });
    assert!(sound[0].iter().all(|x| x.is_finite() && x.abs() < 1e4));
    // (A sharp filter at 10 Hz rightly rings for a long time.)
    eq.set_band(0, mid(3.0)).unwrap();
    let mut silence = [vec![0.0f32; 480_000]];
    run(&mut eq, &mut silence, 480, |_, _| {});
    assert!(silence[0][470_000..].iter().all(|x| *x == 0.0), "rings on");
}

#[test]
fn processing_never_allocates() {
    let mut eq = Equalizer::new(48_000, 2, &[low(3.0), mid(3.0), high(3.0)]).unwrap();
    let (mut a, mut b) = ([0.1f32; 128], [0.1f32; 128]);
    let before = CALLS.with(Cell::get);
    for i in 0..500 {
        eq.set_band(i % 3, [low, mid, high][i % 3](i as f64 % 12.0))
            .unwrap();
        eq.process(&mut [&mut a, &mut b]).unwrap();
        if i % 100 == 0 {
            eq.reset();
        }
    }
    assert_eq!(CALLS.with(Cell::get), before);
}

#[test]
#[ignore = "timing"]
fn three_bands_are_fast() {
    for (what, moving, quiet) in [
        ("still", false, false),
        ("moving", true, false),
        ("ringing out", false, true),
    ] {
        let mut eq = Equalizer::new(48_000, 2, &[low(3.0), mid(-2.0), high(2.0)]).unwrap();
        let source = noise(1, 128);
        let (mut a, mut b) = ([0.0f32; 128], [0.0f32; 128]);
        let mut best = f64::MAX;
        for _ in 0..20 {
            let start = Instant::now();
            for i in 0..2_000 {
                if !quiet || i == 0 {
                    a.copy_from_slice(black_box(&source));
                    b.copy_from_slice(black_box(&source));
                }
                if moving {
                    eq.set_band(1, mid(f64::from(i % 7))).unwrap();
                }
                eq.process(&mut [&mut a, &mut b]).unwrap();
                black_box((&a, &b));
                if quiet {
                    a.fill(0.0);
                    b.fill(0.0);
                }
            }
            best = best.min(start.elapsed().as_nanos() as f64 / 256_000.0);
        }
        println!("{what}: {best:.2} ns per frame");
        assert!(best <= 50.0); // roomy: meant for a desktop computer
    }
}
