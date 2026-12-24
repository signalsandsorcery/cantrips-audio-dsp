//! `Clip` against the plain sum it stands for.

use std::cell::Cell;

use cantrips::clip::{Clip, Fade};

fn noise(frames: usize, seed: u32) -> Vec<f32> {
    let mut state = seed;
    (0..frames)
        .map(|_| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 16) as f32 / 65_536.0 - 0.5
        })
        .collect()
}

fn sound(frames: usize) -> [Vec<f32>; 2] {
    [noise(frames, 1), noise(frames, 2)]
}

fn heard(clip: &Clip<&[Vec<f32>; 2]>, at: isize, frames: usize) -> [Vec<f32>; 2] {
    let mut out = [vec![0.0; frames], vec![0.0; frames]];
    let [left, right] = &mut out;
    clip.mix(at, &mut [left, right]);
    out
}

fn faded(sound: &[Vec<f32>; 2]) -> Clip<&[Vec<f32>; 2]> {
    Clip {
        from: 100,
        frames: 1_000,
        gain: 0.7,
        fade_in: Fade::over(300),
        fade_out: Fade::over(450),
        ..Clip::whole(sound)
    }
}

#[test]
fn a_whole_sound_is_the_sound() {
    let sound = sound(1_000);
    assert_eq!(heard(&Clip::whole(&sound), 0, 1_000), sound);
}

#[test]
fn every_frame_has_the_level_of_the_line() {
    let sound = sound(2_000);
    let clip = faded(&sound);
    let out = heard(&clip, -10, 1_100);
    let line = |at: f64, length: f64| ((at + 0.5) / length).min(1.0);
    for (side, (out, sound)) in out.iter().zip(&sound).enumerate() {
        assert_eq!(out.len(), 1_100);
        for (n, heard) in out.iter().enumerate() {
            let expected = if (10..1_010).contains(&n) {
                let at = (n - 10) as f64;
                0.7 * line(at, 300.0) * line(999.0 - at, 450.0)
            } else {
                0.0
            };
            let sample = f64::from(sound.get(n + 90).copied().unwrap_or(0.0));
            let off = f64::from(*heard) - sample * expected;
            assert!(off.abs() < 1e-7, "side {side}, frame {n}: {off}");
        }
    }
}

#[test]
fn a_straight_fade_and_one_of_equal_power_have_the_levels_of_the_formula() {
    let ones = vec![1.0f32; 100];
    let levels = |fade_in, fade_out| {
        let clip = Clip {
            fade_in,
            fade_out,
            ..Clip::whole(&ones)
        };
        (0..100)
            .map(|n| f64::from(clip.level(n)))
            .collect::<Vec<_>>()
    };
    let up = levels(Fade::over(100), Fade::NONE);
    let down = levels(Fade::NONE, Fade::over(100));
    let round_up = levels(Fade::equal_power(100), Fade::NONE);
    let round_down = levels(Fade::NONE, Fade::equal_power(100));
    for n in 0..100 {
        let line = (n as f64 + 0.5) / 100.0;
        let sine = (line * std::f64::consts::FRAC_PI_2).sin();
        assert!((up[n] - line).abs() < 1e-7, "frame {n}");
        assert!((round_up[n] - sine).abs() < 3e-7, "frame {n}");
        assert!((up[n] + down[n] - 1.0).abs() < 1e-6, "frame {n}");
        let power = round_up[n] * round_up[n] + round_down[n] * round_down[n];
        assert!((power - 1.0).abs() < 1e-6, "frame {n}");
    }
}

#[test]
fn cut_anywhere_and_put_together_again_it_is_the_same_bit_for_bit() {
    let sound = sound(2_000);
    let plain = Clip {
        fade_in: Fade::NONE,
        fade_out: Fade::NONE,
        ..faded(&sound)
    };
    let round = Clip {
        fade_in: Fade::equal_power(300),
        fade_out: Fade::equal_power(450),
        ..faded(&sound)
    };
    for (fades, backwards) in [plain, faded(&sound), round]
        .into_iter()
        .flat_map(|clip| [(clip, false), (clip, true)])
    {
        let clip = Clip { backwards, ..fades };
        let whole = heard(&clip, 0, 1_000);
        // Cut, and each part cut again: also twice inside one fade.
        for (one, two) in [(1, 2), (100, 200), (299, 300), (500, 700), (600, 999)] {
            let (first, rest) = clip.split(two).unwrap();
            let (first, second) = first.split(one).unwrap();
            let mut out = [vec![0.0; 1_000], vec![0.0; 1_000]];
            for (part, start) in [(first, 0), (second, one), (rest, two)] {
                let [left, right] = &mut out;
                part.mix(-(start as isize), &mut [left, right]);
            }
            assert!(out == whole, "cut at {one} and {two}: {clip:?}");
        }
    }
}

#[test]
fn blocks_of_any_size_give_the_same_samples() {
    let sound = sound(2_000);
    let clip = faded(&sound);
    let whole = heard(&clip, -50, 1_200);
    let mut pieces = [Vec::new(), Vec::new()];
    let mut at = 0usize;
    for size in [1, 7, 64, 128, 333, 256, 411] {
        let [left, right] = heard(&clip, at as isize - 50, size);
        pieces[0].extend(left);
        pieces[1].extend(right);
        at += size;
    }
    assert_eq!(at, 1_200);
    assert!(pieces == whole);
}

#[test]
fn a_sound_that_fades_into_itself_is_not_changed() {
    let sound = sound(1_000);
    let whole = Clip::whole(&sound);
    let first = Clip {
        fade_out: Fade::over(200),
        ..whole.part(0..600).unwrap()
    };
    let second = Clip {
        fade_in: Fade::over(200),
        ..whole.part(400..1_000).unwrap()
    };
    let mut out = [vec![0.0; 1_000], vec![0.0; 1_000]];
    let [left, right] = &mut out;
    first.mix(0, &mut [left, right]);
    second.mix(-400, &mut [left, right]);
    for (out, sound) in out.iter().zip(&sound) {
        for (n, (a, b)) in out.iter().zip(sound).enumerate() {
            assert!((a - b).abs() <= 1e-7, "frame {n}: {a} and not {b}");
        }
    }
}

#[test]
fn a_cut_fade_is_dropped_when_nothing_of_it_is_left() {
    let sound = sound(2_000);
    let (first, second) = faded(&sound).split(400).unwrap();
    assert_eq!(
        (first.fade_in, first.fade_out),
        (Fade::over(300), Fade::NONE)
    );
    assert_eq!(
        (second.fade_in, second.fade_out),
        (Fade::NONE, Fade::over(450))
    );
    let (first, second) = first.split(100).unwrap();
    assert_eq!(
        (first.fade_in.inside(), second.fade_in.inside()),
        (300, 200)
    );
}

#[test]
fn what_is_not_there_is_silent_and_nothing_is_cut_outside() {
    let sound = [vec![f32::NAN; 10], vec![0.5; 5]];
    let clip = Clip {
        from: usize::MAX - 2,
        frames: 100,
        ..Clip::whole(&sound)
    };
    let silent = [vec![0.0; 100], vec![0.0; 100]];
    assert_eq!(heard(&clip, 0, 100), silent);
    // Such a clip can be cut and turned round, and a fade can be as long as a number can say.
    let endless = Clip {
        backwards: true,
        fade_in: Fade::over(usize::MAX),
        fade_out: Fade::equal_power(usize::MAX),
        ..clip
    };
    for part in [endless, endless.part(10..90).unwrap()] {
        assert_eq!(heard(&part, 0, 100), silent);
        // Where a number has 32 bits, as in a browser, such a fade is 4 thousand million frames long.
        let level = part.level(50);
        assert!(level > 0.0 && level < 1e-12, "{level}");
    }
    assert_eq!(heard(&Clip::whole(&sound), isize::MAX, 100), silent);
    assert_eq!(heard(&Clip::whole(&sound), isize::MIN, 100), silent);
    assert_eq!(heard(&Clip::whole(&sound), 0, 100)[0], silent[0]);
    // A range from the caller that is the wrong way round is no part either.
    let whole = Clip::whole(&sound);
    for range in [0..0, 3..3, 0..101, 9..200] {
        assert!(whole.part(range).is_none());
    }
    assert!(whole.split(0).is_none() && whole.split(whole.frames).is_none());
}

#[test]
fn one_channel_goes_to_both_sides_and_a_single_buffer_gets_the_first() {
    let one = noise(100, 3);
    let mut out = [vec![0.0; 100], vec![0.0; 100]];
    let [left, right] = &mut out;
    Clip::whole(&one).mix(0, &mut [left, right]);
    assert!(out[0] == one && out[1] == one);
    let two = sound(100);
    let mut single = vec![0.0; 100];
    Clip::whole(&two).mix(0, &mut [&mut single]);
    assert_eq!(single, two[0]);
}

/// A sound that notices if the clip is asked for more than it needs.
struct Counted(Vec<f32>, Cell<usize>);

impl cantrips::sampler::Source for Counted {
    fn channel_count(&self) -> usize {
        1
    }
    fn channel(&self, index: usize) -> Option<&[f32]> {
        self.1.set(self.1.get() + 1);
        (index == 0).then_some(&self.0)
    }
}

#[test]
fn a_clip_that_is_not_in_the_block_is_not_read() {
    let sound = Counted(noise(100, 4), Cell::new(0));
    let clip = Clip {
        source: &sound,
        from: 0,
        frames: 100,
        backwards: false,
        gain: 1.0,
        fade_in: Fade::NONE,
        fade_out: Fade::NONE,
    };
    let mut out = vec![0.0; 64];
    clip.mix(100, &mut [&mut out]);
    assert_eq!(sound.1.get(), 0);
}
