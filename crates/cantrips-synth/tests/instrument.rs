//! The frame by numbers: notes on their exact frame, the same output for any block size, no step when a voice is
//! taken away, when a control jumps or when a note ends, one-voice playing, the ceiling, and bad numbers.

mod util;

use cantrips_synth::{Instrument, InstrumentError, Mode, NoteId, Param, Playing, Voice};
use util::{
    ATTACK, CUTOFF, Classic, DECAY, KIND, Lcg, NOISE, RELEASE, RESONANCE, SHAPE, SUSTAIN, TABLE,
    VOLUME, WIDTH, classic, fingerprint, max_step, peak, render,
};

const RATE: u32 = 48_000;
/// The frames of the 5 ms fade.
const FADE: usize = 240;
/// The frames a control takes to a new value.
const SMOOTH: usize = 960;

/// A voice that shows what the frame tells it. Left: the pitch over 200 while its key is down. Right: how often
/// it was started, over 100.
#[derive(Default)]
struct Probe {
    on: bool,
    starts: u32,
    /// Gives a value that is not a number at this many ticks from now.
    fail_in: Option<u32>,
}

impl Voice for Probe {
    fn start(&mut self, _note: &Playing) {
        self.on = true;
        self.starts += 1;
    }
    fn release(&mut self) {
        self.on = false;
    }
    fn tick(&mut self, note: &Playing, _controls: &[f32]) -> [f32; 2] {
        if let Some(left) = self.fail_in.as_mut() {
            if *left == 0 {
                return [f32::NAN, 0.0];
            }
            *left -= 1;
        }
        if self.on {
            [note.pitch / 200.0, self.starts as f32 / 100.0]
        } else {
            [0.0, 0.0]
        }
    }
    fn level(&self) -> f32 {
        if self.on { 1.0 } else { 0.0 }
    }
    fn is_silent(&self) -> bool {
        !self.on
    }
    fn reset(&mut self) {
        self.on = false;
    }
}

fn probe(voices: usize) -> Instrument<Probe> {
    Instrument::new(RATE, &[], voices, |_| Probe::default()).expect("in range")
}

#[test]
fn notes_start_and_end_on_their_exact_frame() {
    for block in [1usize, 7, 64, 128, 1_000, 5_000] {
        let mut synth = probe(4);
        // All of it is asked for before the first block: frames far beyond a block wait for theirs.
        assert!(synth.note_on(NoteId(1), 60.0, 1.0, 0));
        assert!(synth.note_on(NoteId(2), 72.0, 1.0, 1_001));
        assert!(synth.note_off(NoteId(1), 2_500));
        assert!(synth.note_off(NoteId(2), 2_500));
        assert!(synth.note_on(NoteId(3), 48.0, 1.0, 2_500)); // off and on in the same frame
        assert!(synth.note_off(NoteId(3), 4_999));
        let (left, _) = render(&mut synth, 5_000, block);
        for (n, x) in left.iter().enumerate() {
            let expected = match n {
                0..=1_000 => 0.3,
                1_001..=2_499 => 0.3 + 0.36,
                2_500..=4_998 => 0.24,
                _ => 0.0,
            };
            assert_eq!(*x, expected, "block {block}, frame {n}");
        }
        assert_eq!(synth.sounding(), 0);
    }
}

/// The frames of the shortest note: 20 ms.
const SHORTEST: usize = 960;

#[test]
fn a_tap_is_heard() {
    // On a phone a tap can go down and up on the same frame. The voice gets its 20 ms all the same.
    let mut synth = classic(RATE, 4);
    synth.note_on(NoteId(1), 60.0, 1.0, 0);
    synth.note_off(NoteId(1), 0);
    let (left, _) = render(&mut synth, 4_800, 128);
    assert!(peak(&left) > 0.05, "a tap is too quiet: {}", peak(&left));

    // With no shortest time it ends where it begins, and this voice is silent.
    let mut synth = classic(RATE, 4);
    synth.set_shortest_note(0.0);
    synth.note_on(NoteId(1), 60.0, 1.0, 0);
    synth.note_off(NoteId(1), 0);
    let (left, _) = render(&mut synth, 4_800, 128);
    assert_eq!(peak(&left), 0.0);
}

#[test]
fn a_note_ends_on_the_frame_it_is_20_ms_old_if_its_key_goes_up_sooner() {
    let on = 60.0 / 200.0;
    for block in [1usize, 7, 64, 128, 1_000, 6_000] {
        let mut synth = probe(4);
        synth.note_on(NoteId(1), 60.0, 1.0, 100); // down and up on one frame
        synth.note_off(NoteId(1), 100);
        synth.note_on(NoteId(2), 60.0, 1.0, 2_000); // up after 500 frames
        synth.note_off(NoteId(2), 2_500);
        synth.note_on(NoteId(3), 60.0, 1.0, 3_500); // up after 961: on its own frame
        synth.note_off(NoteId(3), 4_461);
        synth.note_on(NoteId(4), 60.0, 1.0, 5_000); // up after exactly 960
        synth.note_off(NoteId(4), 5_960);
        let (left, _) = render(&mut synth, 6_000, block);
        for (n, x) in left.iter().enumerate() {
            let sounds = (100..100 + SHORTEST).contains(&n)
                || (2_000..2_000 + SHORTEST).contains(&n)
                || (3_500..4_461).contains(&n)
                || (5_000..5_960).contains(&n);
            assert_eq!(
                *x,
                if sounds { on } else { 0.0 },
                "block {block}, frame {n}"
            );
        }
        assert_eq!(synth.sounding(), 0);
    }
}

#[test]
fn the_shortest_note_can_be_set() {
    let ends = |seconds: &[f32]| {
        let mut synth = probe(4);
        for seconds in seconds {
            synth.set_shortest_note(*seconds);
        }
        synth.note_on(NoteId(1), 60.0, 1.0, 10);
        synth.note_off(NoteId(1), 10);
        let (left, _) = render(&mut synth, 60_000, 128);
        left.iter()
            .rposition(|x| *x != 0.0)
            .map(|last| last + 1 - 10)
    };
    assert_eq!(ends(&[]), Some(SHORTEST));
    assert_eq!(ends(&[0.0]), None);
    assert_eq!(ends(&[0.005]), Some(240));
    assert_eq!(ends(&[0.5]), Some(24_000));
    // Brought into 0 to 1 second, and what is not a number changes nothing.
    assert_eq!(ends(&[-3.0]), None);
    assert_eq!(ends(&[7.0]), Some(48_000));
    assert_eq!(ends(&[0.005, f32::NAN]), Some(240));
}

#[test]
fn a_key_struck_again_before_its_tap_is_over_begins_a_new_note() {
    // Chords: the same id twice within 20 ms. The first note ends when the second begins, the second 20 ms later.
    let mut synth = probe(4);
    synth.note_on(NoteId(1), 60.0, 1.0, 0);
    synth.note_off(NoteId(1), 0);
    synth.note_on(NoteId(1), 72.0, 1.0, 300);
    synth.note_off(NoteId(1), 300);
    let (pitch, _) = render(&mut synth, 2_000, 128);
    let (low, high) = (60.0 / 200.0, 72.0 / 200.0);
    assert_eq!((pitch[0], pitch[299], pitch[300]), (low, low, high));
    assert_eq!(
        (pitch[300 + SHORTEST - 1], pitch[300 + SHORTEST]),
        (high, 0.0)
    );
    assert_eq!(synth.sounding(), 0);

    // One voice: a tap, and another key 300 frames later, which stays down. It is a new note in the same voice, and
    // the end of the tap does not end it.
    let mut synth = probe(4);
    synth.set_mode(Mode::Mono);
    synth.note_on(NoteId(1), 60.0, 1.0, 0);
    synth.note_off(NoteId(1), 0);
    synth.note_on(NoteId(2), 72.0, 1.0, 300);
    synth.note_off(NoteId(2), 5_000);
    let (pitch, starts) = render(&mut synth, 6_000, 128);
    assert_eq!((pitch[299], starts[299]), (60.0 / 200.0, 0.01));
    assert_eq!((pitch[300], starts[300]), (72.0 / 200.0, 0.02));
    assert!(pitch[300..5_000].iter().all(|x| *x == 72.0 / 200.0));
    assert_eq!(pitch[5_000], 0.0);
    assert_eq!(synth.sounding(), 0);
}

#[test]
fn with_no_room_to_wait_a_tap_ends_at_once_and_never_hangs() {
    let mut synth = probe(4);
    synth.note_on(NoteId(1), 60.0, 1.0, 0);
    synth.note_off(NoteId(1), 0);
    // 256 wait: the queue is full.
    for _ in 0..254 {
        assert!(synth.note_off(NoteId(99), 100_000));
    }
    assert!(!synth.note_off(NoteId(99), 100_000));
    let (left, _) = render(&mut synth, 2_000, 128);
    assert_eq!(peak(&left), 0.0);
    assert_eq!(synth.sounding(), 0);
}

/// Plays a fixed, busy piece on `synth` in blocks of `block` and returns the sound. Controls change every 4 800
/// frames, where every block size tried has a block's end.
fn piece(block: usize, mode: Mode) -> Vec<f32> {
    let mut synth = classic(RATE, 6);
    synth.set_mode(mode);
    synth.set_glide(0.03);
    let mut random = Lcg(42);
    let mut sound = Vec::new();
    for part in 0..10 {
        for control in 0..TABLE.len() {
            if random.below(3) == 0 {
                synth.set_position(control, random.unit());
            }
        }
        // Keep it under the ceiling here; the ceiling has its own test.
        synth.set(VOLUME, 0.1);
        // And two controls that change in the middle of this part, on a frame of their own.
        for control in [CUTOFF, WIDTH] {
            synth.set_at(
                control,
                TABLE[control].value_at(random.unit()),
                random.below(4_800),
            );
        }
        for _ in 0..12 {
            let id = NoteId(random.below(10) as u64);
            let frame = random.below(4_800);
            if random.below(3) == 0 {
                synth.note_off(id, frame);
            } else {
                synth.note_on(
                    id,
                    36.0 + random.below(48) as f32 + 0.5 * random.unit(),
                    0.2 + 0.8 * random.unit(),
                    frame,
                );
            }
        }
        if part == 8 {
            synth.all_notes_off();
        }
        let (left, right) = render(&mut synth, 4_800, block);
        assert_eq!(left, right);
        sound.extend(left);
    }
    assert_eq!(synth.faults(), 0);
    sound
}

#[test]
fn the_output_does_not_depend_on_the_block_size() {
    for mode in [Mode::Poly, Mode::Mono] {
        let whole = piece(4_800, mode);
        assert!(peak(&whole) > 0.01, "{mode:?}: the piece is silent");
        for block in [1usize, 5, 32, 64, 96, 128, 480] {
            assert_eq!(
                fingerprint(&piece(block, mode)),
                fingerprint(&whole),
                "{mode:?}, blocks of {block}"
            );
        }
    }
}

#[test]
fn a_control_change_begins_on_its_exact_frame() {
    const AT: usize = 5_003;
    let chord = || {
        let mut synth = classic(RATE, 4);
        synth.set(VOLUME, 0.1);
        synth.set(CUTOFF, 300.0);
        for (n, key) in [45.0, 52.0, 57.0].into_iter().enumerate() {
            synth.note_on(NoteId(n as u64), key, 0.8, 0);
        }
        synth
    };
    let (unchanged, _) = render(&mut chord(), 12_000, 128);

    // Named by its frame, far into a later block.
    let mut ahead = chord();
    assert!(ahead.set_at(CUTOFF, 9_000.0, AT));
    assert_eq!(
        ahead.get(CUTOFF),
        300.0,
        "until its frame the old value holds"
    );
    let (ahead_left, _) = render(&mut ahead, 12_000, 128);
    assert_eq!(ahead.get(CUTOFF), 9_000.0);

    // The same by hand: play up to that frame, then set.
    let mut by_hand = chord();
    let (mut by_hand_left, _) = render(&mut by_hand, AT, AT);
    by_hand.set(CUTOFF, 9_000.0);
    by_hand_left.extend(render(&mut by_hand, 12_000 - AT, 128).0);

    assert_eq!(ahead_left, by_hand_left);
    // The first sample that differs from the unchanged sound is the one of that frame.
    let first = ahead_left.iter().zip(&unchanged).position(|(a, b)| a != b);
    assert_eq!(first, Some(AT));

    // What is refused, and what the all-off calls leave alone.
    let mut synth = chord();
    assert!(!synth.set_at(99, 1.0, 5) && !synth.set_at(CUTOFF, f32::NAN, 5));
    assert!(synth.set_at(CUTOFF, 100.0, 700) && synth.set_at(WIDTH, 0.2, 900));
    synth.all_notes_off();
    render(&mut synth, 800, 128);
    synth.all_sound_off();
    render(&mut synth, 800, 128);
    assert_eq!((synth.get(CUTOFF), synth.get(WIDTH)), (100.0, 0.2));
    // Control changes share the queue's 256 places with the notes.
    for n in 0..256 {
        assert!(synth.set_at(WIDTH, 0.5, 10 + n));
    }
    assert!(!synth.set_at(WIDTH, 0.5, 10) && !synth.note_on(NoteId(1), 60.0, 1.0, 0));
}

#[test]
fn sound_under_the_ceiling_passes_bit_for_bit() {
    // One note through the instrument, and the same voice worked by hand without frame or limiter.
    let mut synth = classic(RATE, 4);
    synth.set(CUTOFF, 900.0);
    synth.note_on(NoteId(1), 57.25, 0.9, 100);
    synth.note_off(NoteId(1), 20_000);
    let (left, right) = render(&mut synth, 40_000, 128);

    let mut voice = Classic::new(RATE, 0);
    let mut controls: Vec<f32> = TABLE.iter().map(|param| param.default).collect();
    controls[CUTOFF] = 900.0;
    let note = Playing {
        key: 57.25,
        pitch: 57.25,
        hz: cantrips_synth::hz(57.25),
        velocity: 0.9,
    };
    let mut by_hand = vec![0.0f32; 40_000];
    voice.start(&note);
    let mut silent_from = None;
    for (n, x) in by_hand.iter_mut().enumerate().skip(100) {
        if n == 20_000 {
            voice.release();
        }
        if silent_from.is_none() {
            *x = voice.tick(&note, &controls)[0];
            if n >= 20_000 && voice.is_silent() {
                silent_from = Some(n + 1);
            }
        }
    }
    assert!(peak(&by_hand) > 0.2 && peak(&by_hand) < synth.ceiling());
    assert!(silent_from.is_some_and(|n| n < 40_000));
    assert_eq!(left, by_hand);
    assert_eq!(right, by_hand);
}

/// A low, smooth sound: sines, so that the sound's own steps are small and a click would stand out.
fn sines(voices: usize) -> Instrument<Classic> {
    let mut synth = classic(RATE, voices);
    synth.set(SHAPE, 0.0);
    synth.set(CUTOFF, 20_000.0);
    synth.set(VOLUME, 0.3);
    synth.set(ATTACK, 0.005);
    synth.set(SUSTAIN, 1.0);
    synth
}

/// The largest step a sine of this key makes at level `amp`.
fn slope(key: f32, amp: f32) -> f32 {
    amp * std::f32::consts::TAU * cantrips_synth::hz(key) / RATE as f32
}

#[test]
fn taking_a_voice_away_makes_no_step() {
    // Two voices hold two low notes. A third note takes the older one away. Tried at many moments, so that some
    // fall where the note that goes is at its highest.
    let mut worst = 0.0f32;
    for moment in 0..40 {
        let mut synth = sines(2);
        synth.note_on(NoteId(1), 36.0, 1.0, 0);
        synth.note_on(NoteId(2), 43.0, 1.0, 0);
        let at = 9_000 + 37 * moment;
        synth.note_on(NoteId(3), 40.0, 1.0, at);
        let (left, _) = render(&mut synth, 12_000, 128);
        assert!(peak(&left) < synth.ceiling());
        assert_eq!(
            synth.sounding(),
            2,
            "the note that was taken away is gone after its fade"
        );
        // The sound's own steps, the fade's steepest part (1.5 / 240 of the level) and the new note's attack.
        let bound = slope(36.0, 0.3)
            + slope(43.0, 0.3)
            + slope(40.0, 0.3)
            + 0.3 * 1.5 / FADE as f32
            + 0.3 / 240.0;
        let (step, frame) = max_step(left[at - 101], &left[at - 100..at + 2 * FADE]);
        assert!(
            step <= 1.1 * bound,
            "moment {moment}: a step of {step} at frame {frame}, bound {bound}"
        );
        worst = worst.max(step);
        // Without a fade the note would end in one step, of up to its level of 0.3.
        assert!(left[at - 1].abs() < 0.61);
    }
    assert!(worst > 0.0);
}

#[test]
fn all_sound_off_fades_and_makes_no_step() {
    for moment in 0..40 {
        let mut synth = sines(2);
        synth.note_on(NoteId(1), 36.0, 1.0, 0);
        synth.note_on(NoteId(2), 43.0, 1.0, 0);
        let at = 9_000 + 37 * moment;
        let (mut left, _) = render(&mut synth, at, 128);
        synth.all_sound_off();
        left.extend(render(&mut synth, 1_000, 128).0);
        // The sound's own steps and the fade's steepest part.
        let bound = slope(36.0, 0.3) + slope(43.0, 0.3) + 0.6 * 1.5 / FADE as f32;
        let (step, frame) = max_step(left[at - 101], &left[at - 100..]);
        assert!(
            step <= 1.1 * bound,
            "moment {moment}: a step of {step} at frame {frame}, bound {bound}"
        );
        assert!(left[at + FADE..].iter().all(|x| *x == 0.0));
        assert_eq!(synth.sounding(), 0);
    }
}

#[test]
fn the_seventeenth_note_takes_the_oldest_away() {
    let mut synth = probe(16);
    for n in 0..16 {
        synth.note_on(NoteId(n), 24.0 + n as f32, 1.0, n as usize);
    }
    synth.note_on(NoteId(16), 5.0, 1.0, 1_000);
    let (left, _) = render(&mut synth, 2_000, 128);
    assert!(peak(&left) <= synth.ceiling());
    assert_eq!(synth.sounding(), 16);
    // Letting the first key go changes nothing now: its note is gone. Letting the second go ends one note.
    synth.note_off(NoteId(0), 0);
    render(&mut synth, 64, 64);
    assert_eq!(synth.sounding(), 16);
    synth.note_off(NoteId(1), 0);
    render(&mut synth, 64, 64);
    assert_eq!(synth.sounding(), 15);

    // A note whose key is up goes before one that is held, and the quietest of those first.
    let mut synth = sines(2);
    synth.set(RELEASE, 1.0);
    synth.note_on(NoteId(1), 60.0, 1.0, 0);
    synth.note_on(NoteId(2), 64.0, 1.0, 0);
    synth.note_off(NoteId(2), 4_800);
    synth.note_on(NoteId(3), 67.0, 1.0, 9_600);
    // Two seconds on, both held notes still sound: the newer note 2 was taken, because its key was up. Had the
    // oldest note been taken, note 2 would have died away by now and one note would be left.
    render(&mut synth, 12_000 + 2 * RATE as usize, 128);
    assert_eq!(synth.sounding(), 2);

    // Of two notes whose keys are up, the one let go first is the quieter, and it goes, though it is the newer.
    // The other dies away as if nothing had happened: it ends where the same note ends when played alone.
    const UP: usize = 14_400;
    let ends = |synth: &mut Instrument<Classic>, sounding: usize| {
        // The keys go down in the first block, so play before counting.
        let mut frames = 0;
        loop {
            render(synth, 480, 480);
            frames += 480;
            if synth.sounding() <= sounding || frames >= 10 * RATE as usize {
                return frames;
            }
        }
    };
    let mut alone = sines(3);
    alone.set(RELEASE, 1.0);
    alone.note_on(NoteId(1), 56.0, 1.0, 0);
    alone.note_off(NoteId(1), UP);
    let alone_ends = ends(&mut alone, 0);
    assert!(alone_ends > RATE as usize, "{alone_ends}");

    let mut synth = sines(3);
    synth.set(RELEASE, 1.0);
    for id in 1..=3 {
        synth.note_on(NoteId(id), 55.0 + id as f32, 1.0, 0);
    }
    synth.note_off(NoteId(2), UP - 4_800);
    synth.note_off(NoteId(1), UP);
    synth.note_on(NoteId(4), 72.0, 1.0, UP + 4_800);
    assert_eq!(ends(&mut synth, 2), alone_ends);
}

#[test]
fn a_voice_that_was_taken_away_starts_its_next_note_from_silence() {
    // One voice. Note A is held, note B takes it away, B is let go and dies. Then note C: it gets the object
    // that A sounded on, and must sound as it does on a new instrument.
    let play_c = |synth: &mut Instrument<Classic>| {
        synth.note_on(NoteId(3), 55.0, 0.8, 0);
        render(synth, FADE * 4, 128).0
    };
    let settings = |synth: &mut Instrument<Classic>| {
        synth.set(VOLUME, 0.1);
        synth.set(RESONANCE, 8.0);
        synth.set(CUTOFF, 700.0);
        synth.set(RELEASE, 0.05);
    };
    let mut used = classic(RATE, 1);
    settings(&mut used);
    used.note_on(NoteId(1), 45.0, 1.0, 0);
    used.note_on(NoteId(2), 52.0, 1.0, 20_000);
    used.note_off(NoteId(2), 30_000);
    let (before, _) = render(&mut used, 48_000, 128);
    assert!(
        peak(&before) > 0.05 && peak(&before) < used.ceiling(),
        "{}",
        peak(&before)
    );
    assert_eq!(used.sounding(), 0);

    let mut new = classic(RATE, 1);
    settings(&mut new);
    render(&mut new, 128, 128); // so that both have begun and take settings the same way
    assert_eq!(play_c(&mut used), play_c(&mut new));
}

/// A chord of low notes with `set` applied before the first block.
fn chord(set: &dyn Fn(&mut Instrument<Classic>)) -> Instrument<Classic> {
    let mut synth = classic(RATE, 4);
    synth.set(VOLUME, 0.25);
    synth.set(RESONANCE, 0.707);
    synth.set(DECAY, 0.5);
    set(&mut synth);
    for (n, key) in [33.0, 40.0, 45.0, 52.0].into_iter().enumerate() {
        synth.note_on(NoteId(n as u64), key, 0.25, 0);
    }
    synth
}

#[test]
fn a_control_that_jumps_is_heard_gradually() {
    // For every control and both directions: one run in which the control jumps from one end to the other while
    // four voices sound, and one in which it stays. The difference between the two must grow from nothing over
    // the 20 ms of the glide. A control that took its new value at once would make a difference of the size of
    // the sound in the very first frame.
    let mut checked = 0;
    for (control, param) in TABLE.iter().enumerate() {
        if control == ATTACK {
            continue; // nothing is heard of a new attack while notes are held
        }
        for upwards in [true, false] {
            let (from, to) = if upwards { (0.0, 1.0) } else { (1.0, 0.0) };
            let mut largest_first = 0.0f32;
            for at in [14_000usize, 14_101, 14_333] {
                let mut stays = chord(&|synth| assert!(synth.set_position(control, from)));
                let mut jumps = chord(&|synth| assert!(synth.set_position(control, from)));
                let (stays_left, _) = render(&mut stays, at + SMOOTH, 128);
                let (mut jumps_left, _) = render(&mut jumps, at, 128);
                jumps.set_position(control, to);
                jumps_left.extend(render(&mut jumps, SMOOTH, 128).0);
                assert_eq!(stays_left[..at], jumps_left[..at]);
                let level = peak(&stays_left).max(peak(&jumps_left));
                assert!(
                    level < stays.ceiling(),
                    "{}: the limiter would be in the way",
                    param.id
                );
                assert!(jumps_left.iter().all(|x| x.is_finite()));
                // After k frames the control has moved (k + 1) / 960 of its way. The bound allows 2 % of the
                // sound's level per frame; the most that was measured is a twentieth of that in the first frame
                // (the filter's kind) and half of it after a millisecond (the cutoff).
                for k in 0..48 {
                    let difference = (jumps_left[at + k] - stays_left[at + k]).abs();
                    let bound = 0.02 * level * (k + 1) as f32;
                    assert!(
                        difference <= bound,
                        "{} {from} to {to} at {at}: after {k} frames the sound differs by {difference}, bound {bound}",
                        param.id
                    );
                }
                largest_first = largest_first
                    .max((jumps_left[at + SMOOTH - 1] - stays_left[at + SMOOTH - 1]).abs());
                checked += 1;
            }
            // The jump was heard in the end, so the test looked at something. A new release or decay time is
            // not heard while the keys are held, and a pulse width not while the shape is a sine.
            if ![RELEASE, DECAY, WIDTH].contains(&control) {
                assert!(
                    largest_first > 1e-4,
                    "{} {from} to {to} changed nothing",
                    param.id
                );
            }
        }
    }
    assert_eq!(checked, (TABLE.len() - 1) * 6);
}

#[test]
fn the_end_of_a_note_makes_no_step() {
    let mut synth = sines(4);
    synth.set(RELEASE, 0.02);
    synth.note_on(NoteId(1), 45.0, 1.0, 0);
    synth.note_off(NoteId(1), 9_000);
    let (left, _) = render(&mut synth, 14_000, 128);
    assert_eq!(synth.sounding(), 0);
    // From the key going up to silence: the sound's own steps, and the release's steepest part.
    let release = 0.3 * 1000f32.ln() / (0.02 * RATE as f32);
    let (step, frame) = max_step(left[8_899], &left[8_900..]);
    assert!(
        step <= 1.1 * (slope(45.0, 0.3) + release),
        "a step of {step} at frame {frame}"
    );
    // The last sample before silence is under -100 dB of the note's level.
    let last = left
        .iter()
        .rposition(|x| *x != 0.0)
        .expect("the note sounded");
    assert!(
        left[last].abs() <= 0.3e-5 && last < 13_000,
        "the last sample is {} at {last}",
        left[last]
    );
    assert!(left[9_000..last].iter().any(|x| x.abs() > 0.01));
}

#[test]
fn one_voice_playing_glides_and_starts_only_from_no_key() {
    let mut synth = probe(4);
    synth.set_mode(Mode::Mono);
    synth.set_glide(0.01); // 480 frames
    synth.note_on(NoteId(1), 60.0, 1.0, 0); // from no key: a start, on pitch at once
    synth.note_on(NoteId(2), 72.0, 1.0, 1_000); // over a held key: the pitch glides, no start
    synth.note_on(NoteId(3), 48.0, 1.0, 3_000);
    synth.note_off(NoteId(3), 5_000); // back to the newest key still held: 72
    synth.note_off(NoteId(1), 6_000); // not the sounding key: nothing is heard of it
    synth.note_off(NoteId(2), 7_000); // the last key: the note ends
    synth.note_on(NoteId(4), 55.0, 1.0, 8_000); // from no key again: a second start
    let (pitch, starts) = render(&mut synth, 9_000, 128);
    let key = |n: usize| pitch[n] * 200.0;
    let on = |n: usize, key: f32| pitch[n] == key / 200.0;
    assert!(on(0, 60.0) && on(999, 60.0));
    assert!(
        key(1_000) > 60.0 && key(1_000) < 60.1,
        "the glide begins at the key's frame: {}",
        key(1_000)
    );
    assert!((key(1_240) - 66.0).abs() < 0.1 && on(1_479, 72.0) && on(2_999, 72.0));
    assert!((key(3_240) - 60.0).abs() < 0.1 && on(3_479, 48.0));
    assert!(key(5_000) > 48.0 && on(5_479, 72.0) && on(6_999, 72.0));
    assert!(on(7_000, 0.0) && on(8_000, 55.0));
    // One start for the first six thousand frames, a second one for the note from no key.
    assert!(starts[..7_000].iter().all(|x| *x == 0.01));
    assert_eq!(starts[8_500], 0.02);
    assert_eq!(synth.sounding(), 1);

    // More keys than the eight it remembers: the oldest is forgotten, nothing breaks.
    let mut synth = probe(1);
    synth.set_mode(Mode::Mono);
    synth.set_shortest_note(0.0); // the note here is shorter than 20 ms
    for n in 0..12u64 {
        synth.note_on(NoteId(n), 40.0 + n as f32, 1.0, 0);
    }
    for n in (0..12u64).rev() {
        synth.note_off(NoteId(n), 100 * (12 - n as usize));
    }
    let (pitch, _) = render(&mut synth, 2_000, 64);
    assert_eq!(pitch[50], 51.0 / 200.0);
    assert_eq!(pitch[750], 44.0 / 200.0); // eight keys down from the top: the last that was remembered
    assert_eq!(pitch[850], 0.0);
    assert_eq!(synth.sounding(), 0);
}

#[test]
fn a_new_note_in_one_voice_playing_goes_on_from_the_release() {
    // A note played while the last one still rings uses the same voice: no second voice, no step.
    let mut synth = sines(4);
    synth.set_mode(Mode::Mono);
    synth.set(RELEASE, 0.5);
    synth.note_on(NoteId(1), 40.0, 1.0, 0);
    synth.note_off(NoteId(1), 6_000);
    synth.note_on(NoteId(2), 40.0, 1.0, 9_000);
    let (left, _) = render(&mut synth, 12_000, 128);
    assert_eq!(synth.sounding(), 1);
    let (step, frame) = max_step(0.0, &left);
    assert!(
        step <= 1.1 * (slope(40.0, 0.3) + 0.3 / 240.0),
        "a step of {step} at frame {frame}"
    );
}

#[test]
fn no_sound_gets_above_the_ceiling() {
    // Random sounds, played at random, as loud as the table allows.
    let mut random = Lcg(7);
    for run in 0..6 {
        let mut synth = classic(RATE, 16);
        synth.set_mode(if run % 3 == 2 { Mode::Mono } else { Mode::Poly });
        let ceiling = synth.ceiling();
        let (mut left, mut right) = ([0.0f32; 128], [0.0f32; 128]);
        let mut loudest = 0.0f32;
        for block in 0..600 {
            if block % 50 == 0 {
                for control in 0..TABLE.len() {
                    synth.set_position(control, random.unit());
                }
                synth.set(VOLUME, 1.0);
            }
            for _ in 0..random.below(4) {
                let id = NoteId(random.below(40) as u64);
                if random.below(4) == 0 {
                    synth.note_off(id, random.below(128));
                } else {
                    synth.note_on(id, 20.0 + 90.0 * random.unit(), 1.0, random.below(128));
                }
            }
            if random.below(200) == 0 {
                synth.all_sound_off();
            }
            synth.process(&mut left, &mut right);
            for x in left.iter().chain(&right) {
                assert!(
                    x.is_finite() && x.abs() <= ceiling,
                    "run {run}, block {block}: {x} over {ceiling}"
                );
            }
            loudest = loudest.max(peak(&left));
        }
        assert!(
            loudest > 0.9 * ceiling,
            "run {run} never came near the ceiling: {loudest}"
        );
        assert_eq!(synth.faults(), 0);
    }
}

#[test]
fn a_voice_that_gives_a_bad_number_is_silenced_alone() {
    let mut number = 0;
    let mut synth = Instrument::new(RATE, &[], 4, |_| {
        number += 1;
        Probe {
            fail_in: (number == 2).then_some(300),
            ..Probe::default()
        }
    })
    .expect("in range");
    synth.note_on(NoteId(1), 60.0, 1.0, 0);
    synth.note_on(NoteId(2), 40.0, 1.0, 0); // the second object: it fails after 300 frames
    let (left, right) = render(&mut synth, 1_000, 128);
    assert!(left.iter().chain(&right).all(|x| x.is_finite()));
    assert_eq!((left[299], left[300], left[999]), (0.5, 0.3, 0.3));
    assert_eq!((synth.faults(), synth.sounding()), (1, 1));
}

#[test]
fn bad_calls_change_nothing() {
    let mut synth = classic(RATE, 99); // brought down to 16
    for (key, velocity) in [
        (f32::NAN, 1.0),
        (f32::INFINITY, 1.0),
        (60.0, f32::NAN),
        (60.0, 0.0),
        (60.0, -1.0),
    ] {
        assert!(!synth.note_on(NoteId(1), key, velocity, 0));
    }
    assert!(!synth.set(CUTOFF, f32::NAN) && !synth.set(99, 1.0) && !synth.set_position(99, 0.5));
    synth.set_glide(f32::NAN);
    synth.set_ceiling_db(f32::NAN);
    let (left, _) = render(&mut synth, 256, 128);
    assert!(left.iter().all(|x| *x == 0.0));

    // The table is found by id, and a setting is brought into its range.
    assert_eq!(
        (
            synth.index("cutoff"),
            synth.index("kind"),
            synth.index("Cutoff")
        ),
        (Some(CUTOFF), Some(KIND), None)
    );
    assert_eq!(synth.table().len(), TABLE.len());
    assert!(
        synth.set(CUTOFF, 1e9) && synth.get(CUTOFF) == 20_000.0 && synth.position(CUTOFF) == 1.0
    );
    assert!(synth.set(SHAPE, 2.4) && synth.get(SHAPE) == 2.0);
    assert_eq!(
        (synth.get(NOISE), synth.get(99), synth.rate()),
        (0.0, 0.0, RATE)
    );

    // 256 notes can wait. The next is refused, and nothing is lost of the others.
    for n in 0..256u64 {
        assert!(synth.note_on(NoteId(n), 60.0, 0.1, 10_000 + n as usize));
    }
    assert!(!synth.note_on(NoteId(999), 60.0, 0.1, 5) && !synth.note_off(NoteId(0), 5));
    render(&mut synth, 10_016, 128);
    assert_eq!(synth.sounding(), 16);
    // Unequal buffers: the shorter length is played, the rest is silence. An empty block is nothing.
    let (mut left, mut right) = ([9.0f32; 100], [9.0f32; 60]);
    synth.process(&mut left, &mut right);
    assert!(left[60..].iter().all(|x| *x == 0.0) && left[..60] == right[..]);
    synth.process(&mut [], &mut []);
    // Everything off, at once: silent 5 ms later.
    synth.all_sound_off();
    render(&mut synth, FADE, 128);
    assert_eq!(synth.sounding(), 0);
}

#[test]
fn rates_and_voices_are_brought_into_range() {
    let table = [Param::linear(
        "x",
        "X",
        0.0,
        1.0,
        0.5,
        cantrips_synth::Unit::None,
    )];
    let mut made = 0;
    let _ = Instrument::new(RATE, &table, 1_000, |number| {
        assert_eq!(number, made);
        made += 1;
        Probe::default()
    });
    assert_eq!(made, 32);
}

#[test]
fn a_sample_rate_out_of_range_is_refused_before_a_voice_is_made() {
    for rate in [0, 1, 3_999, 768_001, u32::MAX] {
        let mut made = 0;
        let refused = Instrument::new(rate, &[], 4, |_| {
            made += 1;
            Probe::default()
        });
        assert_eq!(refused.err(), Some(InstrumentError::SampleRate(rate)));
        assert_eq!(made, 0, "{rate}");
    }
    let said = InstrumentError::SampleRate(3_999).to_string();
    assert_eq!(said, "sample rate 3999 Hz is not within 4000 to 768000 Hz");
    for rate in [4_000, 8_000, 192_000, 352_800, 384_000, 705_600, 768_000] {
        let made = Instrument::new(rate, &[], 4, |_| Probe::default());
        assert_eq!(made.map(|synth| synth.rate()), Ok(rate));
    }
}

/// The same notes for an instrument with its limiter and for one without.
fn a_chord(synth: &mut Instrument<Classic>, volume: f32) -> (Vec<f32>, Vec<f32>) {
    synth.set(CUTOFF, 1_200.0);
    synth.set(VOLUME, volume);
    for (n, key) in [45.0f32, 52.25, 57.0, 60.5, 64.0, 69.0]
        .into_iter()
        .enumerate()
    {
        assert!(synth.note_on(NoteId(n as u64), key, 0.9, 700 * n));
        assert!(synth.note_off(NoteId(n as u64), 15_000 + 900 * n));
    }
    render(synth, 30_000, 128)
}

#[test]
fn without_its_limiter_an_instrument_sounds_the_same_under_the_ceiling_bit_for_bit() {
    let mut limited = classic(RATE, 8);
    let mut plain = classic(RATE, 8).without_limiter();
    let (ceiling, quiet) = (limited.ceiling(), 0.12);
    let with = a_chord(&mut limited, quiet);
    let without = a_chord(&mut plain, quiet);
    // The chord is a sound, and the limiter had nothing to do.
    assert!(
        peak(&with.0) > 0.1 && peak(&with.0) < 0.9 * ceiling,
        "{}",
        peak(&with.0)
    );
    assert_eq!(with, without);
    assert_eq!((limited.faults(), plain.faults()), (0, 0));
}

#[test]
fn without_its_limiter_nothing_holds_an_instrument_under_a_ceiling() {
    let mut limited = classic(RATE, 8);
    let mut plain = classic(RATE, 8).without_limiter();
    let ceiling = limited.ceiling();
    assert!((ceiling - 0.708).abs() < 0.001);
    assert_eq!(plain.ceiling(), f32::INFINITY);
    // There is no ceiling to move.
    plain.set_ceiling_db(-24.0);
    assert_eq!(plain.ceiling(), f32::INFINITY);

    let with = a_chord(&mut limited, 1.0);
    let without = a_chord(&mut plain, 1.0);
    assert!(peak(&with.0) <= ceiling);
    assert!(peak(&without.0) > 1.5 * ceiling, "{}", peak(&without.0));
    assert!(without.0.iter().chain(&without.1).all(|x| x.is_finite()));
    // Loud is the quiet chord times a factor, sample for sample: nothing was in the way. The volume control
    // is the last thing in this voice, so the two differ only by rounding.
    let mut quiet = classic(RATE, 8).without_limiter();
    let quiet = a_chord(&mut quiet, 0.5);
    for (n, (loud, quiet)) in without.0.iter().zip(&quiet.0).enumerate() {
        assert!(
            (loud - 2.0 * quiet).abs() <= 1e-5,
            "frame {n}: {loud} and {quiet}"
        );
    }
}

/// A voice whose numbers are so large that two of them add up to none.
struct Huge(bool);

impl Voice for Huge {
    fn start(&mut self, _note: &Playing) {
        self.0 = true;
    }
    fn release(&mut self) {
        self.0 = false;
    }
    fn tick(&mut self, _note: &Playing, _controls: &[f32]) -> [f32; 2] {
        if self.0 {
            [f32::MAX, -f32::MAX]
        } else {
            [0.0, 0.0]
        }
    }
    fn level(&self) -> f32 {
        1.0
    }
    fn is_silent(&self) -> bool {
        !self.0
    }
    fn reset(&mut self) {
        self.0 = false;
    }
}

#[test]
fn without_a_limiter_a_sum_that_is_no_number_is_silence_and_is_counted() {
    let mut synth = Instrument::new(RATE, &[], 4, |_| Huge(false))
        .expect("in range")
        .without_limiter();
    synth.set_shortest_note(0.0); // the second note here is shorter than 20 ms
    // One such voice alone gives numbers, and they pass.
    assert!(synth.note_on(NoteId(1), 60.0, 1.0, 0));
    assert!(synth.note_on(NoteId(2), 64.0, 1.0, 100));
    assert!(synth.note_off(NoteId(2), 150));
    let (left, right) = render(&mut synth, 300, 64);
    for n in 0..300 {
        let both = (100..150).contains(&n);
        let want = if both {
            (0.0, 0.0)
        } else {
            (f32::MAX, -f32::MAX)
        };
        assert_eq!((left[n], right[n]), want, "frame {n}");
    }
    // Both sides of 50 frames.
    assert_eq!(synth.faults(), 100);
}

#[test]
fn notes_that_are_taken_away_are_counted() {
    let mut synth = probe(4);
    for n in 0..4u64 {
        synth.note_on(NoteId(n), 60.0 + n as f32, 1.0, 0);
    }
    render(&mut synth, 1_000, 128);
    assert_eq!((synth.sounding(), synth.taken_away()), (4, 0));
    // A fifth key takes one away, and three more take three.
    synth.note_on(NoteId(4), 70.0, 1.0, 0);
    render(&mut synth, 1_000, 128);
    assert_eq!((synth.sounding(), synth.taken_away()), (4, 1));
    for n in 5..8u64 {
        synth.note_on(NoteId(n), 60.0 + n as f32, 1.0, 10 * n as usize);
    }
    render(&mut synth, 1_000, 128);
    assert_eq!((synth.sounding(), synth.taken_away()), (4, 4));
    // A note that ends by itself was not taken away, and a new one in its place takes nothing.
    for n in 4..8u64 {
        synth.note_off(NoteId(n), 0);
    }
    render(&mut synth, 1_000, 128);
    synth.note_on(NoteId(9), 50.0, 1.0, 0);
    render(&mut synth, 1_000, 128);
    assert_eq!((synth.sounding(), synth.taken_away()), (1, 4));
    // Nor is a note that the app silences itself.
    synth.all_sound_off();
    render(&mut synth, 1_000, 128);
    assert_eq!((synth.sounding(), synth.taken_away()), (0, 4));
}

#[test]
#[ignore = "prints the sizes for the README"]
fn sizes() {
    use std::mem::size_of;
    println!("a Classic voice: {} bytes", size_of::<Classic>());
    println!(
        "an Instrument<Classic>, without what it points to: {} bytes",
        size_of::<Instrument<Classic>>()
    );
    println!(
        "32 voice objects with their note: about {} bytes",
        32 * (size_of::<Classic>() + 48)
    );
    println!("the controls of a chunk: {} bytes", 32 * TABLE.len() * 4);
}
