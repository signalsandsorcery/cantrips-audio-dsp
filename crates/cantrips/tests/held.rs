//! A key that is down for no time at all is heard, and every note ends once, on its frame, in blocks of any size.

use cantrips::held::Held;

/// 20 ms at 48 kHz.
const LEAST: u64 = 960;

/// Which keys do what on which frame.
#[derive(Clone, Copy)]
enum Hand {
    Down(u8),
    Up(u8),
}
use Hand::{Down, Up};

/// Play it in blocks of these sizes. A note is numbered by the order in which it begins. Back comes the frame each one ends
/// on, in the order in which that is said.
fn play(hands: &[(u64, Hand)], sizes: &[usize], frames: u64) -> Vec<(u32, u64)> {
    let mut held = Held::new(48_000);
    let (mut hands, mut notes) = (hands.iter().peekable(), 0);
    let (mut now, mut ended) = (0, Vec::new());
    for size in sizes.iter().cycle() {
        if now >= frames {
            break;
        }
        // What came during the last block is taken in at the beginning of this one.
        while let Some((_, hand)) = hands.next_if(|(at, _)| *at <= now) {
            match hand {
                Down(key) => {
                    ended.extend(held.down(*key, notes, now).map(|note| (note, now)));
                    notes += 1;
                }
                Up(key) => held.up(*key, now),
            }
        }
        let over = held.over(now, *size);
        ended.extend(over.map(|(note, at)| {
            assert!(at < *size, "outside of the block");
            (note, now + at as u64)
        }));
        now += *size as u64;
    }
    ended
}

#[test]
fn a_tap_with_no_length_lasts_twenty_milliseconds_in_blocks_of_any_size() {
    for size in [1, 32, 64, 127, 128, 256, 480, 959, 960, 961, 1_024, 4_096] {
        assert_eq!(
            play(&[(0, Down(60)), (0, Up(60))], &[size], 5_000),
            [(0, LEAST)],
            "blocks of {size}"
        );
    }
    let ragged = [7, 256, 1, 31, 700];
    assert_eq!(
        play(&[(0, Down(60)), (0, Up(60))], &ragged, 5_000),
        [(0, LEAST)]
    );
}

#[test]
fn a_key_that_is_held_longer_ends_when_it_goes_up() {
    let hands = [(0, Down(60)), (3_200, Up(60))];
    assert_eq!(play(&hands, &[64], 9_000), [(0, 3_200)]);
    // Just before and just after its least time.
    for (up, end) in [(896, LEAST), (960, LEAST), (1_024, 1_024)] {
        assert_eq!(
            play(&[(0, Down(60)), (up, Up(60))], &[64], 9_000),
            [(0, end)]
        );
    }
}

#[test]
fn the_same_key_again_ends_the_note_before_and_begins_its_own_time() {
    let twice = [(0, Down(60)), (0, Up(60)), (256, Down(60)), (256, Up(60))];
    assert_eq!(
        play(&twice, &[256], 9_000),
        [(0, 256), (1, 256 + LEAST)],
        "each ends once"
    );
    // The second finger has not let go.
    assert_eq!(play(&twice[..3], &[256], 9_000), [(0, 256)]);
}

#[test]
fn what_makes_no_sense_changes_nothing() {
    // Up without down, and up twice: the first one counts.
    let hands = [
        (0, Up(60)),
        (0, Down(61)),
        (1_920, Up(61)),
        (1_920, Up(61)),
        (1_920, Up(60)),
        (4_800, Up(61)),
    ];
    assert_eq!(play(&hands, &[64], 9_000), [(0, 1_920)]);
    let mut held = Held::new(48_000);
    assert_eq!(held.down(255, 1, 0), None);
    assert_eq!(held.down(127, 2, 0), Some(1), "above 127 is 127");
    held.up(127, 0);
    held.up(127, 5_000);
    assert_eq!(held.over(0, 961).collect::<Vec<_>>(), [(2, 960)]);
    // At the end of all numbers nothing turns round.
    assert_eq!(held.down(1, 3, u64::MAX - 5), None);
    held.up(1, u64::MAX - 5);
    assert_eq!(held.over(u64::MAX - 5, 64).count(), 0);
}

#[test]
fn notes_that_end_in_one_block_come_in_the_order_of_their_frames() {
    let mut held = Held::at_least(100);
    for (key, from) in [(10, 30), (70, 20), (40, 30), (90, 10)] {
        assert_eq!(held.down(key, key, from), None);
        held.up(key, from);
    }
    let ended: Vec<_> = held.over(64, 128).collect();
    assert_eq!(ended, [(90, 46), (70, 56), (10, 66), (40, 66)]);
    assert_eq!(held.over(64, 128).count(), 0, "each once");
}

#[test]
fn one_that_was_not_asked_for_in_its_block_ends_at_the_beginning_of_the_next() {
    let mut held = Held::at_least(100);
    for key in [1, 2] {
        assert_eq!(held.down(key, key, 0), None);
        held.up(key, 0);
    }
    assert_eq!(held.over(0, 128).next(), Some((1, 100)));
    assert_eq!(held.over(128, 128).collect::<Vec<_>>(), [(2, 0)]);
}

#[test]
fn a_key_is_held_for_a_million_blocks() {
    let mut held = Held::new(48_000);
    assert_eq!(held.down(60, 1, 0), None);
    for block in 0..1_000_000u64 {
        assert_eq!(held.over(128 * block, 128).count(), 0);
    }
    held.up(60, 128_000_001);
    assert_eq!(held.over(128_000_000, 128).collect::<Vec<_>>(), [(1, 1)]);
}
