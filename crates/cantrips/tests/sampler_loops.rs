//! Loops that change while a note sounds, where a note is in its sound, and
//! finding a loop.

#![allow(clippy::float_cmp)]

mod sampler_util;

use cantrips::sampler::{
    CrossfadeShape, Interpolation, Loop, LoopMode, Note, NoteId, Pool, Region, SamplerConfig, Voice,
};
use sampler_util::{Lcg, RATE, max_step, noise, on, sine, start, voice_out};

const LOOP: Loop = Loop {
    start: 4_800,
    end: 9_600,
    crossfade: 480,
    shape: CrossfadeShape::EqualGain,
    mode: LoopMode::Always,
};

fn looped(looping: Loop) -> Note {
    Note {
        looping: Some(looping),
        ..Note::DEFAULT
    }
}

/// Every frame says its own number, so that the output says what was read.
fn numbered(frames: usize) -> Vec<f32> {
    (0..frames).map(|n| n as f32 / 65_536.0).collect()
}

/// Plays `before` frames, changes the loop, and plays `after` more.
fn changed(sound: &[f32], note: &Note, to: Option<Loop>, before: usize, after: usize) -> Vec<f32> {
    let mut voice = Voice::new(RATE, SamplerConfig::DEFAULT);
    start(&mut voice, sound, note, 0);
    let mut out = voice_out(&mut voice, before, 128).0;
    voice.set_loop(to);
    out.extend(voice_out(&mut voice, after, 128).0);
    out
}

#[test]
fn a_changed_loop_never_jumps() {
    // 100 frames a wave. The loops are whole waves long, so that a loop alone
    // is an endless tone, and only the change could be heard.
    let tone = sine(48_000, 0.01, 0.5, 0.0);
    let own = max_step(0.0, &tone).0;
    let loops = [
        None,
        Some(LOOP),
        Some(Loop { end: 7_200, ..LOOP }),
        Some(Loop {
            start: 2_000,
            end: 2_100,
            crossfade: 100,
            ..LOOP
        }),
        Some(Loop {
            start: 12_000,
            end: 14_000,
            crossfade: 0,
            ..LOOP
        }),
    ];
    let notes = [
        Note::DEFAULT,
        looped(LOOP),
        looped(Loop {
            end: 9_000,
            crossfade: 4_000,
            ..LOOP
        }),
    ];
    let mut checked = 0;
    for note in &notes {
        for to in loops {
            // Before the loops, inside them, in the crossfades, on the last frame, and past the end.
            for before in [
                100, 5_000, 7_111, 8_700, 9_200, 9_599, 9_600, 13_333, 20_050,
            ] {
                let out = changed(&tone, note, to, before, 15_000);
                let (step, at) = max_step(0.0, &out);
                assert!(
                    step <= own * 1.01,
                    "{to:?} after {before}: {step} at {at}, the tone's own is {own}"
                );
                checked += 1;
            }
        }
    }
    assert_eq!(checked, 135);
}

#[test]
fn half_a_wave_off_the_change_is_a_fade_and_not_a_jump() {
    let tone = sine(48_000, 0.01, 0.5, 0.0);
    // The new loop is 19 waves and a half long, so going back by one pass of it turns the wave upside down.
    let to = Loop {
        start: 2_050,
        end: 4_000,
        shape: CrossfadeShape::EqualPower,
        ..LOOP
    };
    let own = max_step(0.0, &tone).0;
    let fades = |ms: f32| {
        let config = SamplerConfig {
            steal_fade_ms: ms,
            ..SamplerConfig::DEFAULT
        };
        let one = |before: usize| {
            let mut voice = Voice::new(RATE, config);
            start(&mut voice, &tone[..], &looped(LOOP), 0);
            voice_out(&mut voice, before, 128);
            voice.set_loop(Some(to));
            max_step(tone[before - 1], &voice_out(&mut voice, 1_500, 128).0).0
        };
        (5_000..5_100).step_by(10).map(one).fold(0.0, f32::max)
    };
    assert!(fades(5.0) < 1.5 * own, "{}", fades(5.0));
    // Without the fade this test hears the jump.
    assert!(fades(0.0) > 5.0 * own, "{}", fades(0.0));
}

#[test]
fn a_loop_given_in_time_is_the_same_as_one_from_the_start() {
    let sound = [noise(20_000, 0.5, 1), noise(20_000, 0.5, 2)];
    for key in [60.0, 53.5, 67.0, 80.0] {
        let note = Note {
            key,
            ..looped(LOOP)
        };
        let mut whole = Voice::new(RATE, SamplerConfig::DEFAULT);
        let mut late = Voice::new(RATE, SamplerConfig::DEFAULT);
        start(&mut whole, &sound, &note, 0);
        start(
            &mut late,
            &sound,
            &Note {
                looping: None,
                ..note
            },
            0,
        );
        let mut out = voice_out(&mut late, 1_000, 128);
        late.set_loop(Some(LOOP));
        let rest = voice_out(&mut late, 40_000, 128);
        out.0.extend(rest.0);
        out.1.extend(rest.1);
        assert!(out == voice_out(&mut whole, 41_000, 128), "key {key}");
    }
}

#[test]
fn the_position_is_what_is_read() {
    let sound = numbered(48_000);
    let bare = Loop {
        crossfade: 0,
        ..LOOP
    };
    let mut draw = Lcg(5);
    let mut compared = 0;
    for (key, looping) in [
        (60.0, Some(bare)),
        (60.0, None),
        (48.0, Some(bare)),
        (67.0, Some(bare)),
        (
            71.5,
            Some(Loop {
                start: 700,
                end: 737,
                ..bare
            }),
        ),
    ] {
        let mut voice = Voice::new(RATE, SamplerConfig::DEFAULT);
        let note = Note {
            key,
            looping,
            interpolation: Interpolation::Linear,
            ..Note::DEFAULT
        };
        start(&mut voice, &sound[..], &note, 0);
        for _ in 0..400 {
            let place = voice.position().expect("it sounds");
            // Between the last frame of a loop and its first one, linear interpolation reads neither.
            let turning = looping.is_some_and(|l| place > (l.end - 1) as f64);
            let read =
                f64::from(voice_out(&mut voice, 1 + draw.next_u32() as usize % 200, 64).0[0])
                    * 65_536.0;
            if !turning {
                assert!(
                    (place - read).abs() < 0.01,
                    "key {key}: at {place}, read {read}"
                );
                compared += 1;
            }
        }
    }
    assert!(compared > 1_900, "{compared}");
}

#[test]
fn a_note_past_the_new_end_goes_on_inside_the_loop() {
    let sound = numbered(48_000);
    let mut pool = Pool::new(RATE, 4, SamplerConfig::DEFAULT);
    let note = Note {
        key: 64.0,
        ..Note::DEFAULT
    };
    assert_eq!(pool.position(NoteId(1)), None);
    assert!(!pool.set_loop(NoteId(1), Some(LOOP)));
    on(&mut pool, 1, &sound[..], &note, 10);
    assert_eq!(pool.position(NoteId(1)), Some(0.0));
    let play = |pool: &mut Pool<&[f32]>, frames: usize| {
        sampler_util::pool_out(pool, frames, 256);
        pool.position(NoteId(1)).expect("held")
    };
    assert!(play(&mut pool, 20_000) > 25_000.0);
    // Two changes at once: the last one counts.
    assert!(pool.set_loop(NoteId(1), None));
    assert!(pool.set_loop(NoteId(1), Some(LOOP)));
    for _ in 0..200 {
        let place = play(&mut pool, 333);
        assert!((4_800.0..9_600.0).contains(&place), "{place}");
    }
    // While the crossfade of one change runs, another one waits for it.
    let far = Loop {
        start: 30_000,
        end: 31_000,
        ..LOOP
    };
    pool.set_loop(NoteId(1), Some(Loop { end: 5_000, ..LOOP }));
    play(&mut pool, 20);
    pool.set_loop(NoteId(1), Some(far));
    play(&mut pool, 40_000);
    for _ in 0..200 {
        let place = play(&mut pool, 77);
        assert!((30_000.0..31_000.0).contains(&place), "{place}");
    }
    // Without a loop it plays to its end and is gone.
    pool.set_loop(NoteId(1), None);
    sampler_util::pool_out(&mut pool, 20_000, 256);
    assert_eq!(pool.position(NoteId(1)), None);
}

#[test]
fn a_released_note_does_not_go_back_into_a_loop_for_held_ones() {
    let tone = sine(48_000, 0.01, 0.5, 0.0);
    let held = Loop {
        mode: LoopMode::WhileHeld,
        ..LOOP
    };
    let mut note = looped(held);
    note.envelope.release_ms = 10_000.0;
    let mut voice = Voice::new(RATE, SamplerConfig::DEFAULT);
    start(&mut voice, &tone[..], &note, 0);
    voice.release(20_000);
    voice_out(&mut voice, 30_000, 128);
    voice.set_loop(Some(Loop { end: 9_000, ..held }));
    voice_out(&mut voice, 40_000, 128);
    assert_eq!(voice.position(), None, "it must have ended");
}

#[test]
fn block_sizes_change_nothing() {
    let sound = [noise(30_000, 0.5, 3), noise(30_000, 0.5, 4)];
    let play = |block: usize, key: f32| {
        let mut voice = Voice::new(RATE, SamplerConfig::DEFAULT);
        start(
            &mut voice,
            &sound,
            &Note {
                key,
                ..looped(LOOP)
            },
            0,
        );
        let mut out = (Vec::new(), Vec::new());
        for (frames, to) in [
            (9_300, Some(Loop { end: 6_000, ..LOOP })),
            (
                50,
                Some(Loop {
                    start: 20_000,
                    end: 20_050,
                    ..LOOP
                }),
            ),
            (8_000, None),
            (4_000, Some(LOOP)),
            (9_000, None),
        ] {
            let (l, r) = voice_out(&mut voice, frames, block);
            out.0.extend(l);
            out.1.extend(r);
            voice.set_loop(to);
        }
        out
    };
    for key in [60.0, 55.3, 66.0, 90.0] {
        let whole = play(4_096, key);
        for block in [1, 37, 128] {
            assert!(play(block, key) == whole, "key {key}, blocks of {block}");
        }
    }
}

#[test]
fn an_end_is_found_where_the_wave_is_the_same() {
    let tone = sine(48_000, 0.01, 0.5, 0.0);
    for (off, nearest) in [
        (0, 30_000),
        (1, 30_000),
        (37, 30_000),
        (49, 30_000),
        (51, 30_100),
        (99, 30_100),
    ] {
        let rough = Loop {
            start: 10_000,
            end: 30_000 + off,
            shape: CrossfadeShape::EqualPower,
            ..LOOP
        };
        let found = rough.find(&tone, Region::WHOLE, 1_440);
        assert_eq!(
            (found.end, found.shape),
            (nearest, CrossfadeShape::EqualGain),
            "{off}"
        );
        assert_eq!(
            Loop {
                end: rough.end,
                shape: rough.shape,
                ..found
            },
            rough
        );
    }
    // Half a wave off and with no room to move, the two are upside down.
    let stuck = Loop {
        start: 10_000,
        end: 30_050,
        ..LOOP
    };
    assert_eq!(
        stuck.find(&tone, Region::WHOLE, 0).shape,
        CrossfadeShape::EqualPower
    );
    // It stays inside the region, and nonsense comes back as it was.
    let region = Region {
        start: 0,
        end: Some(30_040),
    };
    assert_eq!(
        Loop {
            end: 30_040,
            ..stuck
        }
        .find(&tone, region, 1_440)
        .end,
        30_000
    );
    for wrong in [
        Loop {
            start: 9,
            end: 9,
            ..LOOP
        },
        Loop {
            end: 99_999,
            ..LOOP
        },
    ] {
        assert_eq!(wrong.find(&tone, Region::WHOLE, 1_440), wrong);
    }
    assert_eq!(LOOP.find(&[0.0f32; 0][..], Region::WHOLE, 9), LOOP);
}

#[test]
fn a_second_change_waits_for_the_fade_of_the_first() {
    let tone = sine(48_000, 0.01, 0.5, 0.0);
    let own = max_step(0.0, &tone).0;
    // Each of the two loops is a whole number of waves and a half long, so each change is a fade.
    let first = Loop {
        start: 2_050,
        end: 4_000,
        ..LOOP
    };
    let second = Loop {
        start: 1_000,
        end: 2_950,
        ..LOOP
    };
    // The second change comes while the fade of the first one runs: 240 frames at this rate.
    for between in [1, 20, 100, 200] {
        let mut voice = Voice::new(RATE, SamplerConfig::DEFAULT);
        start(&mut voice, &tone[..], &looped(LOOP), 0);
        voice_out(&mut voice, 5_000, 128);
        voice.set_loop(Some(first));
        let mut out = voice_out(&mut voice, between, 128).0;
        voice.set_loop(Some(second));
        out.extend(voice_out(&mut voice, 3_000, 128).0);
        let step = max_step(tone[4_999], &out).0;
        assert!(step < 1.5 * own, "{between} frames between: {step}");
        let place = voice.position().expect("it sounds");
        assert!((1_000.0..2_950.0).contains(&place), "{place}");
    }
}

#[test]
fn a_one_shot_keeps_no_loop() {
    let sound = noise(12_000, 0.5, 7);
    let note = Note {
        one_shot: true,
        ..Note::DEFAULT
    };
    let plain = changed(&sound, &note, None, 5_000, 9_000);
    assert!(changed(&sound, &note, Some(LOOP), 5_000, 9_000) == plain);
    assert!(plain[4_000..6_000].iter().any(|x| *x != 0.0) && plain[13_000..] == [0.0; 1_000]);
}

/// Plays until the note is at `place` of its sound or past it.
fn play_to(voice: &mut Voice<&[f32]>, place: f64) {
    while voice.position().expect("it sounds") < place {
        voice_out(voice, 16, 16);
    }
}

#[test]
fn the_fade_of_a_change_is_as_long_at_every_pitch() {
    // 0.6 where the new loop is and 0.2 where the old one is, so that the fade between them is a ramp.
    let mut sound = vec![0.6f32; 10_000];
    sound.extend(vec![0.2f32; 20_000]);
    let bare = Loop {
        crossfade: 0,
        ..LOOP
    };
    let old = Loop {
        start: 12_000,
        end: 20_000,
        ..bare
    };
    let new = Loop {
        start: 2_000,
        end: 6_000,
        ..bare
    };
    for key in [48.0, 60.0, 72.0] {
        let mut voice = Voice::new(RATE, SamplerConfig::DEFAULT);
        let note = Note {
            key,
            interpolation: Interpolation::Linear,
            ..looped(old)
        };
        start(&mut voice, &sound[..], &note, 0);
        play_to(&mut voice, 15_000.0);
        voice.set_loop(Some(new));
        let out = voice_out(&mut voice, 2_000, 128).0;
        let between = out.iter().filter(|x| (0.201..0.599).contains(*x)).count();
        // The steal fade is 5 ms: 240 frames of the output.
        assert!((232..=248).contains(&between), "key {key}: {between}");
        assert!((out[1_999] - 0.6).abs() < 1e-6);
    }
}

#[test]
fn a_change_is_heard_soon() {
    // With no fade the change is a jump in a sound that says its frames, so the first changed frame can be seen.
    let sound = numbered(48_000);
    let config = SamplerConfig {
        steal_fade_ms: 0.0,
        ..SamplerConfig::DEFAULT
    };
    let back = Loop {
        start: 100,
        end: 200,
        crossfade: 0,
        ..LOOP
    };
    let mut draw = Lcg(11);
    let mut most = 0.0f64;
    for key in [60.0, 72.0, 48.0, 65.5] {
        let step = 2f64.powf((f64::from(key) - 60.0) / 12.0);
        for _ in 0..200 {
            let mut voice = Voice::new(RATE, config);
            let note = Note {
                key,
                interpolation: Interpolation::Linear,
                ..Note::DEFAULT
            };
            start(&mut voice, &sound[..], &note, 0);
            let before = 4_000 + draw.next_u32() as usize % 500;
            voice_out(&mut voice, before, 1 + draw.next_u32() as usize % 200);
            voice.set_loop(Some(back));
            let out = voice_out(&mut voice, 400, 64).0;
            let unchanged = out.windows(2).take_while(|pair| pair[1] > pair[0]).count() + 1;
            most = most.max(unchanged as f64 * step);
        }
    }
    println!("a change is heard at most {most:.1} sound frames ahead");
    // The text of `Voice::set_loop` says 94.
    assert!(most > 80.0 && most <= 94.0, "{most}");
}
