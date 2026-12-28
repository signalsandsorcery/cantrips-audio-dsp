//! One note of a voice as samples: the same as an instrument gives, and always ending on exact silence.

mod util;

use cantrips_synth::{
    Hat, Instrument, Kick, LONGEST, Note, NoteId, Param, Playing, Snare, Voice, render,
};
use util::{Classic, TABLE, max_step, peak};

const RATES: [u32; 3] = [44_100, 48_000, 96_000];

fn defaults<const N: usize>(table: [Param; N]) -> [f32; N] {
    table.map(|control| control.default)
}

/// The note as an instrument of one voice plays it, without its limiter, for `frames` frames.
fn by_the_instrument<V: Voice, const N: usize>(
    make: impl FnMut(usize) -> V,
    table: [Param; N],
    rate: u32,
    note: Note,
    frames: usize,
) -> Vec<f32> {
    let mut one = Instrument::new(rate, &table, 1, make)
        .unwrap()
        .without_limiter();
    // The instrument holds every note for 20 ms unless it is told otherwise. `render` does not.
    one.set_shortest_note(0.0);
    assert!(one.note_on(NoteId(1), note.key, note.velocity, 0));
    assert!(one.note_off(NoteId(1), (note.held * rate as f32 + 0.5) as usize));
    let (left, right) = util::render(&mut one, frames, 256);
    assert_eq!(left, right);
    assert_eq!(one.sounding(), 0, "the note has ended");
    left
}

#[test]
fn it_gives_the_samples_that_an_instrument_gives() {
    for rate in RATES {
        let frames = 3 * rate as usize;
        let same = |ours: Vec<f32>, theirs: Vec<f32>, name: &str| {
            assert!(
                ours.len() > 1_000 && ours.len() < frames,
                "{name} at {rate}: {} frames",
                ours.len()
            );
            // As numbers: a silent sample of a voice can be 0 with a minus sign, and the instrument adds it to 0.
            assert!(ours == theirs[..ours.len()], "{name} at {rate}");
            assert_eq!(
                peak(&theirs[ours.len()..]),
                0.0,
                "{name} at {rate}: silence after"
            );
        };
        // A voice with a key to hold: a saw through a filter, held for 300 ms.
        let note = Note {
            key: 57.0,
            velocity: 0.7,
            held: 0.3,
            most: 3.0,
        };
        let [left, right] = render(&mut Classic::new(rate, 0), rate, note, &defaults(TABLE));
        assert_eq!(left, right);
        same(
            left,
            by_the_instrument(|n| Classic::new(rate, n), TABLE, rate, note, frames),
            "the classic voice",
        );
        // The drums: the key goes up at once.
        let note = Note {
            key: 40.0,
            velocity: 0.9,
            held: 0.0,
            most: 3.0,
        };
        let [kick, _] = render(&mut Kick::new(rate), rate, note, &defaults(Kick::TABLE));
        same(
            kick,
            by_the_instrument(|_| Kick::new(rate), Kick::TABLE, rate, note, frames),
            "the kick",
        );
        let [snare, _] = render(
            &mut Snare::new(rate, 0),
            rate,
            note,
            &defaults(Snare::TABLE),
        );
        same(
            snare,
            by_the_instrument(|n| Snare::new(rate, n), Snare::TABLE, rate, note, frames),
            "the snare",
        );
        let [hat, _] = render(&mut Hat::new(rate, 0), rate, note, &defaults(Hat::TABLE));
        same(
            hat,
            by_the_instrument(|n| Hat::new(rate, n), Hat::TABLE, rate, note, frames),
            "the hat",
        );
    }
}

#[test]
fn a_voice_that_ends_by_itself_gets_a_sample_of_silence_and_no_fade() {
    let rate = 48_000;
    // Held for half a second: by then the level rests at its sustain, 0.7.
    let note = Note {
        key: 57.0,
        velocity: 1.0,
        held: 0.5,
        most: 3.0,
    };
    let [left, _] = render(&mut Classic::new(rate, 0), rate, note, &defaults(TABLE));
    // The release is 200 ms for 60 dB, and from 0.7 down to -100 dB it takes 323 ms.
    let seconds = left.len() as f32 / rate as f32;
    assert!((0.82..0.83).contains(&seconds), "{seconds} s");
    assert_eq!(left.last(), Some(&0.0));
    assert!(left[left.len() - 3] != 0.0, "no fade: it sounds to its end");
    // The key goes up after `held`: a note held a tenth of a second longer is that much longer.
    let longer = Note { held: 0.6, ..note };
    let [long, _] = render(&mut Classic::new(rate, 0), rate, longer, &defaults(TABLE));
    assert_eq!(long.len(), left.len() + 4_800);
    assert_eq!(long[..24_000], left[..24_000]);
}

#[test]
fn a_sound_that_is_cut_is_faded_to_exact_silence_over_its_last_5_ms() {
    for rate in RATES {
        let mut kick = defaults(Kick::TABLE);
        kick[Kick::TUNE] = 60.0;
        kick[Kick::DECAY] = 2.0;
        let mut snare = defaults(Snare::TABLE);
        snare[Snare::WIRES] = 0.0;
        snare[Snare::DECAY] = 0.6;
        for most in [0.02, 0.03, 0.05, 0.1] {
            let note = |most: f32| Note {
                key: 36.0,
                velocity: 1.0,
                held: 0.0,
                most,
            };
            let cut = [
                render(&mut Kick::new(rate), rate, note(most), &kick),
                render(&mut Snare::new(rate, 0), rate, note(most), &snare),
            ];
            let whole = [
                render(&mut Kick::new(rate), rate, note(3.0), &kick),
                render(&mut Snare::new(rate, 0), rate, note(3.0), &snare),
            ];
            for (drum, ([cut, right], [whole, _])) in cut.into_iter().zip(whole).enumerate() {
                let what = format!("drum {drum} at {rate}, cut at {most} s");
                assert_eq!(cut, right);
                // As long as was asked for, and the last sample is exactly 0.
                let frames = (most * rate as f32 + 0.5) as usize;
                assert_eq!(cut.len(), frames, "{what}");
                assert_eq!(cut[frames - 1], 0.0, "{what}");
                // Untouched up to 5 ms before the end.
                let fade = (0.005 * rate as f32) as usize;
                let from = frames - fade;
                assert!(
                    cut[..from] == whole[..from],
                    "{what}: changed before the fade"
                );
                // In the fade every sample is the whole one, made smaller, and smaller and smaller.
                let gains: Vec<f32> = (from..frames)
                    .filter(|n| whole[*n].abs() > 0.01)
                    .map(|n| cut[n] / whole[n])
                    .collect();
                assert!(
                    gains.len() > fade / 2,
                    "{what}: the drum still sounds there"
                );
                assert!(
                    gains.windows(2).all(|g| g[1] < g[0]),
                    "{what}: the fade goes down only"
                );
                assert!(
                    gains[0] < 1.0 && gains[0] > 0.99 && *gains.last().unwrap() >= 0.0,
                    "{what}"
                );
                // No step: nothing steeper than the sound itself, plus what the fade falls by in a frame.
                let allowed = max_step(0.0, &whole).0 + 1.6 * peak(&whole) / fade as f32;
                assert!(
                    max_step(cut[from - 1], &cut[from..]).0 < allowed,
                    "{what}: a step in the fade"
                );
                // The fade is flat where it begins: a quarter in, the sound is still at 0.84 and not at 0.75.
                let quarter = from + fade / 4;
                if whole[quarter].abs() > 0.01 {
                    let gain = cut[quarter] / whole[quarter];
                    assert!((gain - 0.84).abs() < 0.02, "{what}: {gain} a quarter in");
                }
                // In the middle of the fade the sound is at half.
                let middle = from + fade / 2;
                if whole[middle].abs() > 0.01 {
                    let gain = cut[middle] / whole[middle];
                    assert!((gain - 0.5).abs() < 0.02, "{what}: {gain} in the middle");
                }
            }
        }
    }
}

#[test]
fn a_cut_shorter_than_the_fade_is_all_fade() {
    let note = Note {
        key: 36.0,
        velocity: 1.0,
        held: 0.0,
        most: 0.001,
    };
    let [left, _] = render(&mut Kick::new(48_000), 48_000, note, &[]);
    assert_eq!(left.len(), 48);
    assert_eq!(left[47], 0.0);
    let one = Note {
        most: 1.0 / 48_000.0,
        ..note
    };
    assert_eq!(render(&mut Kick::new(48_000), 48_000, one, &[])[0], [0.0]);
}

#[test]
fn a_note_that_is_none_gives_nothing() {
    let good = Note {
        key: 60.0,
        velocity: 1.0,
        held: 0.0,
        most: 1.0,
    };
    let empty = |note: Note| {
        let [left, right] = render(&mut Kick::new(48_000), 48_000, note, &[]);
        left.is_empty() && right.is_empty()
    };
    assert!(!empty(good));
    for bad in [
        Note {
            key: f32::NAN,
            ..good
        },
        Note {
            key: f32::INFINITY,
            ..good
        },
        Note {
            velocity: f32::NAN,
            ..good
        },
        Note {
            velocity: 0.0,
            ..good
        },
        Note {
            velocity: -1.0,
            ..good
        },
        Note { most: 0.0, ..good },
        Note { most: -1.0, ..good },
        Note {
            most: f32::NAN,
            ..good
        },
    ] {
        assert!(empty(bad), "{bad:?}");
    }
    // A time to hold that is no number counts as none, a key is brought into 0 to 127, and a velocity over 1
    // is 1.
    let sound = |note: Note| render(&mut Classic::new(48_000, 0), 48_000, note, &defaults(TABLE));
    assert_eq!(
        sound(Note {
            held: f32::NAN,
            ..good
        }),
        sound(good)
    );
    assert_eq!(
        sound(Note { key: 500.0, ..good }),
        sound(Note { key: 127.0, ..good })
    );
    assert_eq!(
        sound(Note {
            velocity: 3.0,
            ..good
        }),
        sound(good)
    );
}

#[test]
fn the_longest_sound_is_a_minute() {
    // A key that is never let go, at the lowest rate there is.
    let note = Note {
        key: 60.0,
        velocity: 1.0,
        held: f32::INFINITY,
        most: f32::INFINITY,
    };
    let [left, right] = render(&mut Classic::new(8_000, 0), 8_000, note, &defaults(TABLE));
    assert_eq!(LONGEST, 60.0);
    assert_eq!(left.len(), 480_000);
    assert_eq!(left.len(), right.len());
    assert_eq!(left.last(), Some(&0.0));
    assert!(
        peak(&left[470_000..479_000]) > 0.05,
        "it sounded to the end"
    );
}

/// A voice that goes wrong after ten samples.
struct Broken(usize, bool);

impl Voice for Broken {
    fn start(&mut self, _note: &Playing) {
        self.0 = 0;
    }
    fn release(&mut self) {}
    fn tick(&mut self, _note: &Playing, _controls: &[f32]) -> [f32; 2] {
        self.0 += 1;
        let wrong = if self.1 { f32::NAN } else { f32::INFINITY };
        if self.0 > 10 {
            [0.25, wrong]
        } else {
            [0.25, 0.25]
        }
    }
    fn level(&self) -> f32 {
        1.0
    }
    fn is_silent(&self) -> bool {
        false
    }
    fn reset(&mut self) {}
}

#[test]
fn a_drum_whose_key_is_held_lasts_as_long_as_the_key_as_in_an_instrument() {
    // The hat is silent after 84 ms. Held for half a second, the sound ends when the key goes up.
    let note = Note {
        key: 42.0,
        velocity: 1.0,
        held: 0.5,
        most: 2.0,
    };
    let [left, _] = render(&mut Hat::new(48_000, 0), 48_000, note, &[]);
    assert_eq!(left.len(), 24_002);
    assert_eq!(peak(&left[4_100..]), 0.0);
    let theirs = by_the_instrument(|n| Hat::new(48_000, n), Hat::TABLE, 48_000, note, 48_000);
    assert!(left == theirs[..left.len()]);
}

#[test]
fn a_sample_that_is_no_number_ends_the_sound_before_it() {
    for wrong in [true, false] {
        let note = Note {
            key: 60.0,
            velocity: 1.0,
            held: 1.0,
            most: 1.0,
        };
        let [left, right] = render(&mut Broken(0, wrong), 48_000, note, &[]);
        assert_eq!(left.len(), 11);
        assert_eq!(left, right);
        assert_eq!(left[..10], [0.25; 10]);
        assert_eq!(left[10], 0.0);
    }
}

#[test]
fn a_voice_is_put_back_to_silence_first_and_a_rate_out_of_range_is_brought_in() {
    let note = Note {
        key: 36.0,
        velocity: 1.0,
        held: 0.0,
        most: 0.5,
    };
    // A kick that still rings gives the same as a new one.
    let mut kick = Kick::new(48_000);
    kick.start(&Playing {
        key: 36.0,
        pitch: 36.0,
        hz: 65.4,
        velocity: 1.0,
    });
    for _ in 0..500 {
        kick.tick(
            &Playing {
                key: 36.0,
                pitch: 36.0,
                hz: 65.4,
                velocity: 1.0,
            },
            &[],
        );
    }
    assert_eq!(
        render(&mut kick, 48_000, note, &[]),
        render(&mut Kick::new(48_000), 48_000, note, &[])
    );
    // The parts bring a rate into 4 000 to 768 000, and so does this.
    let [low, _] = render(&mut Kick::new(100), 100, note, &[]);
    assert_eq!(low.len(), 2_000);
    let [high, _] = render(&mut Kick::new(1_000_000), 1_000_000, note, &[]);
    assert_eq!(high.len(), 384_000);
}
