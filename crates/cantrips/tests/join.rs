//! A join is silent about itself: no step, no change of a sound that is joined to itself, and over when the cut comes.

use cantrips::join::Join;

fn heard(join: Join, goes: &[f32], comes: &[f32], cut: usize) -> Vec<f32> {
    let both = goes.iter().zip(comes).enumerate();
    both.map(|(n, (goes, comes))| join.mix(*goes, *comes, cut as i64 - n as i64))
        .collect()
}

fn largest_step(x: &[f32]) -> f32 {
    x.windows(2)
        .fold(0.0, |most, pair| most.max((pair[1] - pair[0]).abs()))
}

fn sine(hz: f64, turn: f64, frames: usize) -> Vec<f32> {
    let angle = |n: usize| std::f64::consts::TAU * (hz * n as f64 / 48_000.0 + turn);
    (0..frames).map(|n| (0.5 * angle(n).sin()) as f32).collect()
}

#[test]
fn it_lasts_ten_milliseconds_and_ends_before_the_cut() {
    for (rate, frames) in [(8_000, 80), (44_100, 441), (48_000, 480), (192_000, 1_920)] {
        let join = Join::new(rate);
        assert_eq!(join.frames(), frames, "at {rate}");
        let frames = frames as i64;
        assert_eq!((join.gain(frames + 1), join.gain(i64::MAX)), (0.0, 0.0));
        assert!(join.gain(frames) > 0.0 && join.gain(frames) < 1e-3);
        assert!(join.gain(1) < 1.0 && join.gain(1) > 0.999);
        assert_eq!((join.gain(0), join.gain(i64::MIN)), (1.0, 1.0));
        for before in 1..=frames {
            assert!(join.gain(before) < join.gain(before - 1), "it only rises");
            // Seen from the other end it is the other sound's gain.
            let sum = join.gain(before) + join.gain(frames + 1 - before);
            assert!((sum - 1.0).abs() < 1e-6, "{before}: {sum}");
        }
    }
}

#[test]
fn a_sound_joined_to_itself_does_not_change() {
    let mut noise = 1u32;
    let sound: Vec<f32> = (0..20_000)
        .map(|_| {
            noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (noise >> 16) as f32 / 32_768.0 - 1.0
        })
        .collect();
    for cut in [0, 1, 200, 480, 9_999, 20_000] {
        let same = heard(Join::new(48_000), &sound, &sound, cut) == sound;
        assert!(same, "cut at {cut}");
    }
    // Outside of the join a sound is what it is, however much louder the other one is.
    let join = Join::new(48_000);
    assert_eq!(
        (join.mix(0.3, 1e-9, 0), join.mix(1e-9, 0.3, 481)),
        (1e-9, 1e-9)
    );
}

#[test]
fn there_is_no_step_where_a_plain_cut_makes_one() {
    // The worst cut: the second tone is the opposite of the first.
    let (goes, comes) = (sine(440.0, 0.0, 4_000), sine(440.0, 0.5, 4_000));
    let own = largest_step(&goes);
    // At its steepest the gain rises by one and a half times its mean, and the two are at most 1 apart.
    let slope = 1.5 / 480.0;
    let mut quiet = 0;
    for cut in 2_000..2_110 {
        let joined = heard(Join::new(48_000), &goes, &comes, cut);
        assert!(largest_step(&joined) <= own + slope, "cut at {cut}");
        assert!(joined[..cut - 480] == goes[..cut - 480], "before {cut}");
        assert!(joined[cut..] == comes[cut..], "from {cut} on");
        let half = (1..=480).filter(|n| {
            let gain = Join::new(48_000).gain(*n);
            (1.0 - 2.0 * gain).abs() < 0.5
        });
        quiet = half.count();
    }
    assert!((160..=170).contains(&quiet), "{quiet} frames below half");
    let cut = |cut| largest_step(&heard(Join::over(0), &goes, &comes, cut));
    assert!((2_000..2_110).map(cut).fold(0.0, f32::max) > 0.9);
}

#[test]
fn where_there_is_less_room_it_is_shorter() {
    let join = Join::new(48_000);
    assert_eq!(join.within(100), Join::over(100));
    assert_eq!(join.within(481), join);
    let none = join.within(0);
    assert_eq!((none.gain(1), none.gain(0)), (0.0, 1.0));
}
