//! The effects give the same bits on every platform, in `portable-math` builds.
//!
//! Each effect plays the same sound: a tone and noise, quiet, loud and silent by turns, in blocks of changing length, at
//! 44.1 and 48 kHz. Its settings change on the way. Every output bit goes into a hash, which is compared with the
//! recorded one. The sound itself is made with basic arithmetic only.
//!
//! If this fails on one platform only, that platform computes something else. If it fails on all, the effect has
//! changed: do not record a new hash unless the change of sound is meant and announced in the CHANGELOG.
#![cfg(feature = "portable-math")]

use cantrips::biquad::{BiquadConfig, BiquadMode};
use cantrips::chorus::{Chorus, ChorusConfig};
use cantrips::clip::{Clip, Fade};
use cantrips::compressor::{Compressor, CompressorConfig, CurveMode, DetectorMode};
use cantrips::drive::{Drive, DriveConfig};
use cantrips::eq::Equalizer;
use cantrips::filter::{Filter, FilterMode};
use cantrips::lfo::{Lfo, LfoShape};
use cantrips::limiter::{Limiter, LimiterConfig};
use cantrips::rack::{Kind, Rack, make};
use cantrips::reverb::{Reverb, ReverbConfig};
use cantrips::tremolo::{Tremolo, TremoloConfig};

const FRAMES: usize = 40_000;
const BLOCKS: [usize; 5] = [128, 1, 64, 1_531, 700];

/// A tone on the left, noise on the right.
fn sound() -> [Vec<f32>; 2] {
    let (mut x, mut y, mut seed) = (0.0f32, 0.9f32, 11u64);
    (0..FRAMES)
        .map(|n| {
            let level = [0.05, 1.0, 0.3, 0.0, 0.8][n / 1_000 % 5];
            x += 0.031 * y;
            y -= 0.031 * x;
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            let noise = (seed >> 40) as f32 / 8_388_608.0 - 1.0;
            (x * level, noise * level)
        })
        .unzip::<_, _, Vec<_>, Vec<_>>()
        .into()
}

/// Both zeros count as one.
fn fingerprint(sides: &[Vec<f32>; 2]) -> u64 {
    let all = || sides.iter().flatten();
    assert!(all().all(|x| x.is_finite()) && all().any(|x| x.abs() > 0.05));
    all().fold(0xcbf2_9ce4_8422_2325, |hash, x| {
        let bits = if *x == 0.0 { 0 } else { x.to_bits() };
        bits.to_le_bytes().iter().fold(hash, |hash, byte| {
            (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
        })
    })
}

/// The sound after `effect`, which gets the number of the block and its two sides.
fn played(mut effect: impl FnMut(usize, &mut [f32], &mut [f32])) -> u64 {
    let mut sides = sound();
    let [left, right] = &mut sides;
    let (mut at, mut block) = (0, 0);
    while at < FRAMES {
        let to = FRAMES.min(at + BLOCKS[block % BLOCKS.len()]);
        effect(block, &mut left[at..to], &mut right[at..to]);
        (at, block) = (to, block + 1);
    }
    fingerprint(&sides)
}

fn drive(rate: u32) -> u64 {
    let mut drive = Drive::new(rate, 2, DriveConfig::DEFAULT).unwrap();
    played(|block, left, right| {
        if block == 30 {
            drive.set_config(DriveConfig {
                drive_db: 47.0,
                tone_hz: 1_300.0,
                level_db: -6.0,
            });
        }
        drive.process(&mut [left, right]).unwrap();
    })
}

fn reverb(rate: u32) -> u64 {
    let mut reverb = Reverb::new(rate, ReverbConfig::DEFAULT).unwrap();
    played(|block, left, right| {
        if block == 30 {
            reverb.set_config(ReverbConfig {
                decay_ms: 7_000.0,
                damping: 0.8,
                pre_delay_ms: 33.0,
                mix: 0.7,
            });
        }
        reverb.process(left, right).unwrap();
    })
}

fn equalizer(rate: u32) -> u64 {
    let band = |mode, freq_hz, q| BiquadConfig { mode, freq_hz, q };
    let bands = [
        band(BiquadMode::HighPass, 40.0, 0.7),
        band(BiquadMode::LowShelf { gain_db: 5.0 }, 180.0, 0.7),
        band(BiquadMode::Peak { gain_db: -9.0 }, 900.0, 3.0),
        band(BiquadMode::BandPass, 2_000.0, 0.5),
        band(BiquadMode::HighShelf { gain_db: 4.0 }, 6_000.0, 0.7),
        band(BiquadMode::LowPass, 15_000.0, 0.7),
    ];
    let mut equalizer = Equalizer::new(rate, 2, &bands).unwrap();
    played(|block, left, right| {
        if block == 30 {
            let moved = band(BiquadMode::Peak { gain_db: 7.0 }, 350.0, 1.1);
            equalizer.set_band(2, moved).unwrap();
        }
        equalizer.process(&mut [left, right]).unwrap();
    })
}

fn compressor(rate: u32) -> u64 {
    let mut compressor = Compressor::new(rate, 2, CompressorConfig::new()).unwrap();
    played(|block, left, right| {
        match block {
            15 => compressor.set_curve(CurveMode::LinearExcess),
            30 => compressor.set_detector(DetectorMode::ThresholdGated),
            45 => compressor.set_curve(CurveMode::Decibel),
            _ => {}
        }
        compressor.process(&mut [left, right]).unwrap();
    })
}

fn limiter(rate: u32) -> u64 {
    let config = LimiterConfig {
        look_ahead_ms: 1.5,
        ..LimiterConfig::SAFETY
    };
    let mut limiter = Limiter::new(rate, 2, config).unwrap();
    played(|block, left, right| {
        if block == 30 {
            limiter.set_ceiling_db(-11.0);
            limiter.set_release_ms(300.0);
        }
        limiter.process(&mut [left, right]).unwrap();
    })
}

fn chorus(rate: u32) -> u64 {
    let mut chorus = Chorus::new(rate, ChorusConfig::DEFAULT).unwrap();
    played(|block, left, right| {
        if block == 30 {
            chorus.set_config(ChorusConfig {
                rate_hz: 4.3,
                depth: 0.9,
                width: 0.4,
                mix: 0.8,
            });
        }
        chorus.process(left, right).unwrap();
    })
}

fn tremolo(rate: u32) -> u64 {
    let mut tremolo = Tremolo::new(rate, TremoloConfig::DEFAULT).unwrap();
    played(|block, left, right| {
        let shape = match block {
            20 => LfoShape::Triangle,
            40 => LfoShape::Square,
            _ => tremolo.config().shape,
        };
        if block.is_multiple_of(20) {
            tremolo.set_config(TremoloConfig {
                rate_hz: 3.0 + block as f32 / 4.0,
                depth: 0.9,
                shape,
                pan: 0.6,
            });
        }
        tremolo.process(left, right).unwrap();
    })
}

<<<<<<< HEAD
/// The first five ready effects in a rack, with knobs turned, one switched off and on, one moved and one taken out.
=======
/// The ready effects in a rack, with knobs turned, one switched off and on, one moved and one taken out. The duck
/// is the last of them. No key is given here, so it changes no bit, and the hash is the one of the five before it.
>>>>>>> 3245e4b (Rack: a second input, and a duck that listens to it)
fn rack(rate: u32) -> u64 {
    let mut rack = Rack::new(rate).unwrap();
    for &kind in &Kind::ALL[..5] {
        assert!(rack.insert(usize::MAX, make(kind, rate).unwrap()).is_ok());
    }
    played(|block, left, right| {
        match block {
            // The delay's time and ping-pong, the filter's sweep, the drive's mix.
            10 => assert!(rack.set(0, 0, 90.0) && rack.set(0, 4, 1.0)),
            20 => assert!(rack.set(2, 3, 2.5) && rack.set(2, 0, 1.0) && rack.set(3, 3, 0.4)),
            30 => assert!(rack.set_bypass(1, true)),
            40 => assert!(rack.move_to(0, 4)),
            50 => assert!(rack.set_bypass(0, false) && rack.remove(1)),
            _ => {}
        }
        rack.process(left, right).unwrap();
    })
}

/// The four ready effects that came later, in a rack: equalizer, compressor, limiter and reverb, with knobs turned,
/// the limiter, which delays, switched off and on, and the equalizer moved behind the reverb.
fn later_rack(rate: u32) -> u64 {
    let mut rack = Rack::new(rate).unwrap();
    for kind in [
        Kind::Equalizer,
        Kind::Compressor,
        Kind::Limiter,
        Kind::Reverb,
    ] {
        assert!(rack.insert(usize::MAX, make(kind, rate).unwrap()).is_ok());
    }
    // Before the first frame: bass up, a low threshold, a ceiling of -6 dB.
    assert!(rack.set(0, 0, 9.0) && rack.set(1, 0, -30.0) && rack.set(2, 0, -6.0));
    played(|block, left, right| {
        match block {
            // The bell and its width, the compressor's ratio and gain, the room's decay and mix.
            10 => assert!(rack.set(0, 1, -12.0) && rack.set(0, 5, 4.0)),
            20 => assert!(rack.set(1, 1, 12.0) && rack.set(1, 5, 6.0) && rack.set(3, 1, 0.6)),
            30 => assert!(rack.set_bypass(2, true) && rack.set(3, 0, 0.5)),
            // After the move the limiter is the second: its ceiling, and then its release as it comes back.
            40 => assert!(rack.move_to(0, 3) && rack.set(1, 0, -20.0)),
            50 => assert!(rack.set_bypass(1, false) && rack.set(1, 1, 250.0)),
            _ => {}
        }
        rack.process(left, right).unwrap();
    })
}

/// The duck in a rack, listening to the noise of the right side as it comes in, with its knobs turned.
fn duck(rate: u32) -> u64 {
    let mut rack = Rack::new(rate).unwrap();
    assert!(rack.insert(0, make(Kind::Duck, rate).unwrap()).is_ok());
    let mut key = Vec::with_capacity(FRAMES);
    played(|block, left, right| {
        match block {
            10 => assert!(rack.set(0, 0, 24.0) && rack.set(0, 1, 0.5)),
            25 => assert!(rack.set(0, 2, 30.0)),
            40 => assert!(rack.set_bypass(0, true)),
            45 => assert!(rack.set_bypass(0, false) && rack.set(0, 0, 6.0)),
            _ => {}
        }
        key.clear();
        key.extend_from_slice(right);
        rack.process_with_key(left, right, &key).unwrap();
    })
}

/// The filter with its cutoff moved by the slow wave at every sample: the two parts in one, in every shape and kind.
fn swept_filter(rate: u32) -> u64 {
    let mut filters = [Filter::new(rate), Filter::new(rate)];
    let mut lfo = Lfo::new(rate, LfoShape::Sine);
    played(|block, left, right| {
        match block {
            20 => lfo.set_shape(LfoShape::Triangle),
            40 => {
                lfo.set_shape(LfoShape::Square);
                filters[0].set_mode(FilterMode::Band);
            }
            60 => filters[1].set_blend(1.5),
            _ => {}
        }
        for (l, r) in left.iter_mut().zip(right.iter_mut()) {
            let cutoff = 1_000.0 * (1.0 + 0.9 * lfo.tick(3.0 + block as f32));
            filters[0].set(cutoff, 4.0);
            filters[1].set(2.0 * cutoff, 0.8);
            (*l, *r) = (filters[0].tick(*l), filters[1].tick(*r));
        }
    })
}

/// A clip has no sample rate.
fn clip() -> u64 {
    let source = sound();
    let clip = Clip {
        gain: 0.7,
        fade_in: Fade::equal_power(9_001),
        fade_out: Fade::over(777),
        ..Clip::whole(&source[1][..])
    };
    let (first, second) = clip.split(5_003).unwrap();
    let mut out = [vec![0.0; FRAMES], vec![0.0; FRAMES]];
    let [left, right] = &mut out;
    first.mix(0, &mut [left, right]);
    let backwards = Clip {
        backwards: true,
        ..second
    };
    backwards.mix(-5_003, &mut [left, right]);
    fingerprint(&out)
}

/// Plays at a sample rate and gives the hash.
type Effect = fn(u32) -> u64;

#[test]
fn every_effect_gives_the_recorded_bits() {
    let mut found = vec![("clip", 0, clip())];
    let effects: [(&str, Effect); 10] = [
        ("drive", drive),
        ("reverb", reverb),
        ("equalizer", equalizer),
        ("compressor", compressor),
        ("limiter", limiter),
        ("swept filter", swept_filter),
        ("chorus", chorus),
        ("tremolo", tremolo),
        ("rack", rack),
        ("later rack", later_rack),
        ("duck", duck),
    ];
    for (name, effect) in effects {
        found.extend([44_100, 48_000].map(|rate| (name, rate, effect(rate))));
    }
    let recorded = [
        ("clip", 0, 0x36c4_6770_70d4_0455),
        ("drive", 44_100, 0x2391_3ce7_37ca_5afe),
        ("drive", 48_000, 0x0fb1_e03d_67df_8af7),
        ("reverb", 44_100, 0x8716_be10_bab9_63a4),
        ("reverb", 48_000, 0x4b4c_8114_3f7f_18f0),
        ("equalizer", 44_100, 0x470b_6851_5574_8903),
        ("equalizer", 48_000, 0x8fea_b1a3_bb24_e4ac),
        ("compressor", 44_100, 0x230d_141f_59ff_025d),
        ("compressor", 48_000, 0x5095_5bcf_677f_e14c),
        ("limiter", 44_100, 0xf46b_34d5_42da_fc39),
        ("limiter", 48_000, 0x3d3a_5ec5_9903_3e0c),
        ("swept filter", 44_100, 0xeb89_d924_7447_ef68),
        ("swept filter", 48_000, 0x050e_7b10_76b2_5959),
        ("chorus", 44_100, 0xc20d_74cd_d4f2_33a2),
        ("chorus", 48_000, 0x6db6_3cc3_bda9_e6a0),
        ("tremolo", 44_100, 0x587f_9a33_2896_d359),
        ("tremolo", 48_000, 0x6305_0cb9_4986_af38),
        ("rack", 44_100, 0xd07d_9178_dc64_cdc3),
        ("rack", 48_000, 0x6e40_b558_2524_6f31),
        ("later rack", 44_100, 0x2fec_9c99_9edb_b02c),
        ("later rack", 48_000, 0xed66_3aad_8162_5257),
        ("duck", 44_100, 0x5d6f_eb22_8316_a1d9),
        ("duck", 48_000, 0xb382_4d7d_867d_6873),
    ];
    let list = |all: &[(&str, u32, u64)]| {
        let lines = all.iter().map(|(n, r, h)| format!("{n} {r}: {h:#018x}\n"));
        lines.collect::<String>()
    };
    assert_eq!(list(&found), list(&recorded), "found, recorded");
}
