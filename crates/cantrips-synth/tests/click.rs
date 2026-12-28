//! The metronome's click by numbers: its length, its two pitches and levels, how it rises and falls, and that it
//! begins and ends in silence.

mod util;

use cantrips_synth::{Click, Stress};
use util::{fingerprint, max_step, peak};

/// From the lowest rate a part works at to the highest.
const RATES: [u32; 8] = [
    4_000, 8_000, 22_050, 44_100, 48_000, 96_000, 192_000, 768_000,
];

/// The three clicks, each with its pitch and its level.
fn all(click: &Click) -> [(&[f32], f32, f32); 3] {
    let sounds = [click.bar(), click.group(), click.beat()];
    [0, 1, 2].map(|n| (sounds[n], Click::HZ[n], Click::LEVELS[n]))
}

/// How often the wave goes up through zero.
fn turns(sound: &[f32]) -> usize {
    sound
        .windows(2)
        .filter(|pair| pair[0] <= 0.0 && pair[1] > 0.0)
        .count()
}

fn energy(sound: &[f32]) -> f64 {
    sound.iter().map(|x| f64::from(*x) * f64::from(*x)).sum()
}

#[test]
fn a_click_is_25_ms_long_and_begins_and_ends_on_exact_silence() {
    for rate in RATES {
        let click = Click::new(rate);
        for (sound, hz, _) in all(&click) {
            assert_eq!(sound.len(), rate as usize * 25 / 1_000, "{hz} Hz at {rate}");
            assert_eq!(sound[0], 0.0, "{hz} Hz at {rate}");
            assert_eq!(sound[sound.len() - 1], 0.0, "{hz} Hz at {rate}");
            // A sample can fall on a place where the wave is at 0, so a few are looked at.
            assert!(sound[1] != 0.0 && peak(&sound[sound.len() / 2..][..4]) > 0.0);
        }
    }
}

#[test]
fn every_sample_is_a_number_and_the_largest_is_the_level() {
    for rate in RATES {
        let click = Click::new(rate);
        for (sound, hz, level) in all(&click) {
            assert!(sound.iter().all(|x| x.is_finite()));
            let largest = peak(sound);
            assert!(
                (largest - level).abs() <= level * 1e-6,
                "{hz} Hz at {rate}: {largest}, not {level}"
            );
        }
    }
    // The bar is the loudest and a plain beat the softest.
    const { assert!(Click::LEVELS[0] > Click::LEVELS[1] && Click::LEVELS[1] > Click::LEVELS[2]) }
}

#[test]
fn the_bar_is_an_octave_above_the_beat_and_a_group_a_fifth() {
    const { assert!(Click::HZ[0] == 2.0 * Click::HZ[2] && Click::HZ[1] == 1.5 * Click::HZ[2]) }
    for rate in RATES {
        let click = Click::new(rate);
        // 25 ms of 1 760 Hz are 44 turns, of 1 320 Hz 33 and of 880 Hz 22.
        assert_eq!(turns(click.bar()), 44, "at {rate}");
        assert_eq!(turns(click.group()), 33, "at {rate}");
        assert_eq!(turns(click.beat()), 22, "at {rate}");
    }
}

#[test]
fn it_rises_for_a_millisecond() {
    for rate in RATES {
        let click = Click::new(rate);
        let rise = rate as usize / 1_000;
        for (sound, hz, level) in all(&click) {
            // The largest sample of the wave before it is brought to its level is at least 0.7, so nothing in the
            // rise is above the level over 0.7, times how far the rise has come.
            for (frame, sample) in sound.iter().enumerate().take(rise) {
                let most = level / 0.7 * frame as f32 / rise as f32 + 1e-6;
                assert!(
                    sample.abs() <= most,
                    "{hz} Hz at {rate}, frame {frame}: {sample} is above {most}"
                );
            }
            // And after it the tone is there: a sample near the level within the next millisecond and a half.
            let then = peak(&sound[rise..rise * 5 / 2]);
            assert!(then > 0.7 * level, "{hz} Hz at {rate}: {then}");
        }
    }
}

#[test]
fn it_falls_fast_and_without_a_step() {
    for rate in RATES {
        let click = Click::new(rate);
        for (sound, hz, level) in all(&click) {
            // The cube of the time that is left: the second half holds under a hundredth of the energy. With a
            // straight fall it would be an eighth.
            let half = sound.len() / 2;
            let share = energy(&sound[half..]) / energy(sound);
            assert!(share < 0.012, "{hz} Hz at {rate}: {share}");
            // And the last tenth is 60 dB below the level.
            let tail = peak(&sound[sound.len() * 9 / 10..]);
            assert!(tail < level * 1.2e-3, "{hz} Hz at {rate}: {tail}");
            // No step is larger than the tone itself makes at its level, from silence before to silence after.
            let own = level / 0.7 * 2.0 * (core::f32::consts::PI * hz / rate as f32).sin();
            let (step, at) = max_step(0.0, sound);
            assert!(
                step <= own,
                "{hz} Hz at {rate}: a step of {step} at {at}, the tone makes {own}"
            );
        }
    }
}

#[test]
fn it_is_the_same_sound_at_every_rate() {
    let at_48k = Click::new(48_000);
    for rate in RATES {
        let click = Click::new(rate);
        for ((sound, hz, _), (reference, _, _)) in all(&click).into_iter().zip(all(&at_48k)) {
            // The energy of a second of it. At 4 000 and 8 000 Hz the higher tone has few samples in a turn, so its
            // largest sample is found less exactly.
            let ratio = energy(sound) / f64::from(rate) / (energy(reference) / 48_000.0);
            let near = if rate < 20_000 { 0.35 } else { 0.03 };
            assert!((ratio - 1.0).abs() < near, "{hz} Hz at {rate}: {ratio}");
        }
    }
}

#[test]
fn it_is_made_alike_each_time_and_a_rate_out_of_range_is_brought_into_it() {
    assert_eq!(Click::new(44_100), Click::new(44_100));
    assert_ne!(Click::new(44_100), Click::new(48_000));
    assert_eq!(Click::new(0), Click::new(4_000));
    assert_eq!(Click::new(3_999), Click::new(4_000));
    assert_eq!(Click::new(768_001), Click::new(768_000));
    assert_eq!(Click::new(u32::MAX), Click::new(768_000));
}

/// A program that plays this click must not get another one under it, on any platform. The click is made with the
/// same arithmetic everywhere, with or without the feature `portable-math`, so its bits can be written down.
///
/// If this fails, the click has changed. Do not write down a new number unless the change of sound is meant and
/// announced in the CHANGELOG.
#[test]
fn the_click_is_the_one_that_was_written_down() {
    let bits = |rate: u32| {
        let click = Click::new(rate);
        [click.bar(), click.group(), click.beat()].map(fingerprint)
    };
    assert_eq!(
        bits(44_100),
        [0x620a2f42973a42ed, 0x2d8b4416a09c020d, 0x89f9b51e78748f1a,],
        "at 44 100 Hz"
    );
    assert_eq!(
        bits(48_000),
        [0xc690fcd7ff993862, 0xe440f9002427993a, 0x02533b4dca89f263,],
        "at 48 000 Hz"
    );
}

#[test]
fn of_gives_the_sound_for_a_stress() {
    let click = Click::new(48_000);
    assert_eq!(click.of(Stress::Bar), click.bar());
    assert_eq!(click.of(Stress::Group), click.group());
    assert_eq!(click.of(Stress::Beat), click.beat());
    assert!(click.bar() != click.group() && click.group() != click.beat());
}
