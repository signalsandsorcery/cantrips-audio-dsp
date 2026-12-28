//! A rack's second input: the key, which every effect hears and the duck listens to.

use cantrips::rack::{Effect, Kind, Knob, Rack, RackError, make};

const RATE: u32 = 48_000;
/// The duck's knobs.
const AMOUNT: usize = 0;
const ATTACK: usize = 1;
const RELEASE: usize = 2;
/// The rack's fade of 10 ms, in frames.
const FADE: usize = 480;

/// Noise between -1 and 1, made with whole numbers.
fn noises(seed: u64, frames: usize) -> Vec<f32> {
    let mut seed = seed;
    let mut next = || {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (seed >> 40) as f32 / 8_388_608.0 - 1.0
    };
    (0..frames).map(|_| next()).collect()
}

fn bits(samples: &[f32]) -> Vec<u32> {
    samples.iter().map(|x| x.to_bits()).collect()
}

/// The largest step between two samples.
fn step(samples: &[f32]) -> f32 {
    samples
        .windows(2)
        .fold(0.0, |most, w| most.max((w[1] - w[0]).abs()))
}

/// A rack with these effects, in this order.
fn rack(effects: Vec<Box<dyn Effect>>) -> Rack {
    let mut rack = Rack::new(RATE).unwrap();
    for effect in effects {
        assert!(rack.insert(usize::MAX, effect).is_ok());
    }
    rack
}

fn duck() -> Box<dyn Effect> {
    make(Kind::Duck, RATE).unwrap()
}

/// Both sides through the rack in blocks of `block`, with the key if there is one.
fn play(rack: &mut Rack, left: &mut [f32], right: &mut [f32], key: Option<&[f32]>, block: usize) {
    let mut at = 0;
    while at < left.len() {
        let to = left.len().min(at + block);
        match key {
            Some(key) => rack
                .process_with_key(&mut left[at..to], &mut right[at..to], &key[at..to])
                .unwrap(),
            None => rack.process(&mut left[at..to], &mut right[at..to]).unwrap(),
        }
        at = to;
    }
}

/// What a steady 0.5 on both sides comes out as under this key.
fn steady(rack: &mut Rack, key: &[f32], block: usize) -> Vec<f32> {
    let (mut left, mut right) = (vec![0.5; key.len()], vec![0.5; key.len()]);
    play(rack, &mut left, &mut right, Some(key), block);
    assert_eq!(bits(&left), bits(&right));
    left
}

/// By how many dB a sample that went in as 0.5 was turned down.
fn down_db(sample: f32) -> f32 {
    20.0 * (0.5 / sample).log10()
}

static NONE: [Knob; 0] = [];

/// Halves the sound. It does not listen.
struct Half;

impl Effect for Half {
    fn knobs(&self) -> &'static [Knob] {
        &NONE
    }
    fn set(&mut self, _knob: usize, _value: f32) {}
    fn get(&self, _knob: usize) -> f32 {
        0.0
    }
    fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        for sample in left.iter_mut().chain(right.iter_mut()) {
            *sample *= 0.5;
        }
    }
    fn reset(&mut self) {}
}

/// Gives the key itself on the left, and the key the other way up on the right. Without a key it gives 9.
struct Listens;

impl Effect for Listens {
    fn knobs(&self) -> &'static [Knob] {
        &NONE
    }
    fn set(&mut self, _knob: usize, _value: f32) {}
    fn get(&self, _knob: usize) -> f32 {
        0.0
    }
    fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        left.fill(9.0);
        right.fill(9.0);
    }
    fn process_with_key(&mut self, left: &mut [f32], right: &mut [f32], key: &[f32]) {
        assert_eq!((left.len(), right.len()), (key.len(), key.len()));
        left.copy_from_slice(key);
        for (right, key) in right.iter_mut().zip(key) {
            *right = -key;
        }
    }
    fn reset(&mut self) {}
}

#[test]
fn an_effect_that_does_not_listen_gives_the_same_bits_with_a_key_and_without() {
    let (sound_left, sound_right) = (noises(1, 9_600), noises(2, 9_600));
    let key = noises(3, 9_600);
    let five = [
        Kind::Delay,
        Kind::Chorus,
        Kind::Filter,
        Kind::Drive,
        Kind::Tremolo,
    ];
    let mut rows: Vec<Vec<Kind>> = five.iter().map(|kind| vec![*kind]).collect();
    rows.push(five.to_vec());
    for row in rows {
        let make_rack = || {
            let mut effects: Vec<Box<dyn Effect>> = Vec::new();
            for kind in &row {
                effects.push(make(*kind, RATE).unwrap());
            }
            effects.push(Box::new(Half));
            rack(effects)
        };
        let (mut left, mut right) = (sound_left.clone(), sound_right.clone());
        play(&mut make_rack(), &mut left, &mut right, None, 100);
        let (mut keyed_left, mut keyed_right) = (sound_left.clone(), sound_right.clone());
        play(
            &mut make_rack(),
            &mut keyed_left,
            &mut keyed_right,
            Some(&key),
            100,
        );
        assert!(bits(&left) != bits(&sound_left), "{row:?} does something");
        assert_eq!(bits(&left), bits(&keyed_left), "{row:?}");
        assert_eq!(bits(&right), bits(&keyed_right), "{row:?}");
    }
}

#[test]
fn under_a_silent_key_and_without_a_key_the_duck_changes_no_bit() {
    let (sound_left, sound_right) = (noises(4, 9_600), noises(5, 9_600));
    for key in [Some(vec![0.0f32; 9_600]), None] {
        let mut rack = rack(vec![duck()]);
        let (mut left, mut right) = (sound_left.clone(), sound_right.clone());
        play(&mut rack, &mut left, &mut right, key.as_deref(), 100);
        assert_eq!(bits(&left), bits(&sound_left));
        assert_eq!(bits(&right), bits(&sound_right));
    }
}

#[test]
fn at_amount_0_the_duck_changes_no_bit_whatever_the_key_does() {
    let (sound_left, sound_right) = (noises(6, 9_600), noises(7, 9_600));
    let key = noises(8, 9_600);
    let mut rack = rack(vec![duck()]);
    assert!(rack.set(0, AMOUNT, 0.0));
    let (mut left, mut right) = (sound_left.clone(), sound_right.clone());
    play(&mut rack, &mut left, &mut right, Some(&key), 100);
    assert_eq!(bits(&left), bits(&sound_left));
    assert_eq!(bits(&right), bits(&sound_right));
    // And turned to 0 while it ducks, it lets the sound come back whole.
    assert!(rack.set(0, AMOUNT, 12.0));
    let ducked = steady(&mut rack, &[1.0; 9_600], 100);
    assert!(down_db(ducked[9_599]) > 11.0);
    assert!(rack.set(0, AMOUNT, 0.0));
    let back = steady(&mut rack, &[1.0; 48_000], 100);
    assert_eq!(back[47_999], 0.5);
}

#[test]
fn a_key_at_full_level_turns_the_sound_down_by_the_amount_and_a_lower_one_by_less() {
    for amount in [6.0f32, 12.0, 24.0] {
        // Full level, half way down to the floor in dB, and just under the floor.
        for (key, part) in [(1.0f32, 1.0f32), (0.177_83, 0.5), (0.031, 0.0)] {
            let mut rack = rack(vec![duck()]);
            assert!(rack.set(0, AMOUNT, amount));
            assert_eq!(rack.get(0, AMOUNT), Some(amount));
            let out = steady(&mut rack, &vec![key; 48_000], 100);
            let down = down_db(out[47_999]);
            assert!(
                (down - part * amount).abs() < 0.02,
                "amount {amount}, key {key}: {down} dB"
            );
            if part == 0.0 {
                assert_eq!(bits(&out), bits(&[0.5; 48_000]));
            }
        }
    }
    // The key's sign does not matter, and both sides go down alike though they differ.
    let mut rack = rack(vec![duck()]);
    let (mut left, mut right) = (vec![0.5; 48_000], vec![-0.25; 48_000]);
    play(&mut rack, &mut left, &mut right, Some(&[-1.0; 48_000]), 100);
    assert!((down_db(left[47_999]) - 12.0).abs() < 0.02);
    assert_eq!(right[47_999], -0.5 * left[47_999]);
}

#[test]
fn attack_and_release_are_the_times_for_63_percent_of_the_way() {
    for (attack, release) in [(5.0f32, 120.0f32), (50.0, 500.0), (0.5, 20.0)] {
        let mut rack = rack(vec![duck()]);
        // The first pair is what a new duck has: nothing is set for it.
        if (attack, release) != (5.0, 120.0) {
            assert!(rack.set(0, ATTACK, attack) && rack.set(0, RELEASE, release));
        }
        assert_eq!(
            (rack.get(0, ATTACK), rack.get(0, RELEASE)),
            (Some(attack), Some(release))
        );
        let (after_attack, after_release) = ((attack * 48.0) as usize, (release * 48.0) as usize);
        // The key comes, stays for a second, and goes.
        let mut key = vec![1.0f32; 48_000];
        key.extend(vec![0.0; 384_000]);
        let out = steady(&mut rack, &key, 100);
        let (down, back) = (
            down_db(out[after_attack]),
            down_db(out[48_000 + after_release]),
        );
        assert!(
            (down - 12.0 * 0.632).abs() < 0.25,
            "attack {attack} ms: {down} dB"
        );
        assert!(
            (back - 12.0 * 0.368).abs() < 0.25,
            "release {release} ms: {back} dB"
        );
        // It goes down and comes back with no step, and at the end nothing is left of it.
        assert!(
            step(&out) < 0.5 * 12.0 / 8.686 / (attack * 48.0) * 1.1,
            "{}",
            step(&out)
        );
        assert_eq!(out[431_999], 0.5);
    }
}

/// The first frame that did not come out as the 0.5 that went in.
fn first_changed(out: &[f32]) -> Option<usize> {
    out.iter().position(|x| *x != 0.5)
}

#[test]
fn the_key_is_heard_on_its_frame_however_the_sound_is_cut_and_a_late_key_ducks_late() {
    let mut key = vec![0.0f32; 1_000];
    key.extend(vec![1.0; 3_800]);
    let whole = steady(&mut rack(vec![duck()]), &key, 4_800);
    assert_eq!(first_changed(&whole), Some(1_000));
    for block in [1, 7, 64, 100, 128, 512] {
        let out = steady(&mut rack(vec![duck()]), &key, block);
        assert_eq!(bits(&out), bits(&whole), "blocks of {block}");
    }
    // A key that is handed over a block of 128 frames too late.
    let mut late = vec![0.0f32; 128];
    late.extend(&key[..4_672]);
    let out = steady(&mut rack(vec![duck()]), &late, 128);
    assert_eq!(first_changed(&out), Some(1_128));
    assert_eq!(bits(&out[128..]), bits(&whole[..4_672]));
}

#[test]
fn every_effect_in_the_row_hears_the_key_as_it_was_given_with_silence_for_what_is_no_number() {
    let mut key = noises(9, 2_000);
    (key[5], key[70], key[1_999]) = (f32::NAN, f32::INFINITY, f32::NEG_INFINITY);
    let mut heard = key.clone();
    (heard[5], heard[70], heard[1_999]) = (0.0, 0.0, 0.0);
    for block in [1, 7, 64, 100, 2_000] {
        // An effect before it changes the sound and not the key.
        let mut rack = rack(vec![Box::new(Half), Box::new(Listens), Box::new(Half)]);
        let (mut left, mut right) = (noises(10, 2_000), noises(11, 2_000));
        play(&mut rack, &mut left, &mut right, Some(&key), block);
        for n in 0..2_000 {
            assert_eq!(left[n].to_bits(), (0.5 * heard[n]).to_bits(), "frame {n}");
            assert_eq!(right[n].to_bits(), (-0.5 * heard[n]).to_bits(), "frame {n}");
        }
    }
    // Without a key the effect is told so.
    let mut rack = rack(vec![Box::new(Listens)]);
    let (mut left, mut right) = (vec![0.0; 100], vec![0.0; 100]);
    rack.process(&mut left, &mut right).unwrap();
    assert_eq!(left, [9.0; 100]);
}

#[test]
fn an_effect_that_fades_hears_the_key_for_the_frames_it_runs() {
    let key = noises(12, 3_000);
    for block in [1, 7, 64, 100, 3_000] {
        let mut rack = rack(vec![]);
        let (mut left, mut right) = (vec![0.25; 3_000], vec![0.25; 3_000]);
        play(
            &mut rack,
            &mut left[..333],
            &mut right[..333],
            Some(&key[..333]),
            block,
        );
        // Put in while it plays, it waits for the time of a fade, as every change of the order does, and then
        // fades in over the key that belongs to each frame.
        assert!(rack.insert(0, Box::new(Listens)).is_ok());
        play(
            &mut rack,
            &mut left[333..1_500],
            &mut right[333..1_500],
            Some(&key[333..1_500]),
            block,
        );
        for n in 333 + 2 * FADE..1_500 {
            assert_eq!(left[n].to_bits(), key[n].to_bits(), "frame {n}");
        }
        let half = 333 + FADE + FADE / 2;
        assert_eq!(left[333..333 + FADE], [0.25; FADE]);
        let part = (left[half] - 0.25) / (key[half] - 0.25);
        assert!((part - 0.5).abs() < 0.01, "{part}");
        // Switched off on a frame that is no start of a block: the fade ends in the middle of one.
        assert!(rack.set_bypass(0, true));
        play(
            &mut rack,
            &mut left[1_500..],
            &mut right[1_500..],
            Some(&key[1_500..]),
            block,
        );
        let part = (left[1_500 + FADE / 2] - 0.25) / (key[1_500 + FADE / 2] - 0.25);
        assert!((part - 0.5).abs() < 0.01, "{part}");
        assert_eq!(left[1_500 + FADE..], [0.25; 1_500 - FADE]);
    }
}

#[test]
fn the_duck_put_in_swapped_and_taken_out_while_it_plays_fades_and_does_not_click() {
    let key = [1.0f32; 9_600];
    let mut rack = rack(vec![]);
    let mut out = steady(&mut rack, &key[..2_400], 100);
    // In: it comes in over the fade, and goes down as its attack says.
    assert!(rack.insert(0, duck()).is_ok());
    out.extend(steady(&mut rack, &key, 100));
    assert!((down_db(out[11_999]) - 12.0).abs() < 0.02);
    // Swapped for another effect while it holds the sound 12 dB down: it fades out, then the other fades in.
    assert!(rack.remove(0));
    assert!(rack.insert(0, Box::new(Half)).is_ok());
    out.extend(steady(&mut rack, &key[..4_800], 100));
    assert_eq!(out[16_799], 0.25);
    let returned = rack.take_removed().expect("the duck has faded out");
    assert_eq!(returned.knobs()[0].name, "Amount");
    // And back.
    assert!(rack.remove(0));
    assert!(rack.insert(0, returned).is_ok());
    out.extend(steady(&mut rack, &key, 100));
    assert!((down_db(out[26_399]) - 12.0).abs() < 0.02);
    // Taken out: the sound comes back whole.
    assert!(rack.remove(0));
    out.extend(steady(&mut rack, &key[..4_800], 100));
    assert_eq!(out[31_199], 0.5);
    // Switched off and on is a fade too.
    assert!(rack.insert(0, duck()).is_ok());
    out.extend(steady(&mut rack, &key, 100));
    assert!(rack.set_bypass(0, true));
    out.extend(steady(&mut rack, &key[..4_800], 100));
    assert_eq!(out[45_599], 0.5);
    assert!(rack.set_bypass(0, false));
    out.extend(steady(&mut rack, &key, 100));
    assert!((down_db(out[55_199]) - 12.0).abs() < 0.02);
    // The steepest fade here is 0.375 of level in 480 frames, at one and a half times its mean in the middle.
    assert!(step(&out) < 1.6 * 0.375 / FADE as f32, "{}", step(&out));
    assert!(out.iter().all(|x| (0.125..=0.5).contains(x)));
}

#[test]
fn without_a_key_the_duck_lets_go_and_a_reset_empties_it() {
    let mut rack = rack(vec![duck()]);
    let ducked = steady(&mut rack, &[1.0; 9_600], 100);
    assert!(down_db(ducked[9_599]) > 11.9);
    // No key any more: it comes back as its release says, with no step.
    let (mut left, mut right) = (vec![0.5; 96_000], vec![0.5; 96_000]);
    play(&mut rack, &mut left, &mut right, None, 100);
    let after_release = down_db(left[120 * 48]);
    assert!(
        (after_release - 12.0 * 0.368).abs() < 0.25,
        "{after_release}"
    );
    assert!(step(&left) < 0.001 && (left[0] - ducked[9_599]).abs() < 0.001);
    assert_eq!((left[95_999], right[95_999]), (0.5, 0.5));
    // Emptied while it ducks, it has let go at once.
    let ducked = steady(&mut rack, &[1.0; 9_600], 100);
    assert!(down_db(ducked[9_599]) > 11.9);
    rack.reset();
    let after = steady(&mut rack, &[0.0; 100], 100);
    assert_eq!(after, [0.5; 100]);
}

/// A piece in which the key comes and goes, the duck's knobs are turned and the chain is changed, each on a set
/// frame, played in blocks of `block`.
fn piece(block: usize) -> Vec<u32> {
    let mut rack = rack(vec![duck(), make(Kind::Delay, RATE).unwrap()]);
    let (mut left, mut right) = (noises(13, 12_000), noises(14, 12_000));
    let mut key = noises(15, 12_000);
    for (n, sample) in key.iter_mut().enumerate() {
        *sample *= [1.0, 0.0, 0.2][n / 1_500 % 3];
    }
    let mut at = 0;
    for (frame, change) in [1_000usize, 2_222, 3_333, 4_000, 5_001, 7_777, 12_000]
        .into_iter()
        .enumerate()
    {
        play(
            &mut rack,
            &mut left[at..change],
            &mut right[at..change],
            Some(&key[at..change]),
            block,
        );
        at = change;
        match frame {
            0 => assert!(rack.set(0, AMOUNT, 20.0) && rack.set(0, ATTACK, 1.0)),
            1 => assert!(rack.insert(0, Box::new(Half)).is_ok()),
            2 => assert!(rack.set_bypass(1, true)),
            3 => assert!(rack.set_bypass(1, false) && rack.set(1, RELEASE, 40.0)),
            4 => assert!(rack.move_to(1, 2)),
            5 => assert!(rack.remove(2)),
            _ => {}
        }
    }
    assert!(left.iter().chain(&right).all(|x| x.is_finite()));
    bits(&left).into_iter().chain(bits(&right)).collect()
}

#[test]
fn with_a_key_the_block_size_changes_no_bit() {
    let whole = piece(12_000);
    for block in [1, 7, 64, 500] {
        assert!(piece(block) == whole, "blocks of {block}");
    }
}

#[test]
fn a_key_of_another_length_is_refused_and_nothing_has_changed() {
    let mut rack = rack(vec![duck()]);
    let (mut left, mut right) = (vec![0.5; 64], vec![0.5; 64]);
    for key in [vec![1.0f32; 63], vec![1.0; 65], vec![]] {
        let refused = rack.process_with_key(&mut left, &mut right, &key);
        assert_eq!(refused, Err(RackError::UnevenLengths));
    }
    let refused = rack.process_with_key(&mut left, &mut right[..63], &[1.0; 64]);
    assert_eq!(refused, Err(RackError::UnevenLengths));
    assert_eq!((left, right), (vec![0.5; 64], vec![0.5; 64]));
    // Nothing was heard of those keys either.
    let out = steady(&mut rack, &[0.0; 64], 64);
    assert_eq!(out, [0.5; 64]);
    assert!(rack.process_with_key(&mut [], &mut [], &[]).is_ok());
}

#[test]
fn the_duck_is_one_of_the_ready_effects_with_three_knobs() {
    assert!(Kind::ALL.contains(&Kind::Duck));
    assert_eq!(Kind::Duck.name(), "Duck");
    let knobs = Kind::Duck.knobs();
    let table: Vec<_> = knobs
        .iter()
        .map(|knob| (knob.name, knob.unit, knob.from, knob.to, knob.start))
        .collect();
    assert_eq!(
        table,
        [
            ("Amount", "dB", 0.0, 24.0, 12.0),
            ("Attack", "ms", 0.5, 100.0, 5.0),
            ("Release", "ms", 20.0, 1_000.0, 120.0),
        ]
    );
    for rate in [4_000, 8_000, 44_100, 96_000, 192_000, 768_000] {
        let mut duck = make(Kind::Duck, rate).unwrap();
        assert_eq!(duck.latency(), 0);
        for (n, knob) in knobs.iter().enumerate() {
            assert_eq!(duck.get(n), knob.start);
            duck.set(n, 1e9);
            assert_eq!(duck.get(n), knob.to);
            duck.set(n, -1e9);
            assert_eq!(duck.get(n), knob.from);
            duck.set(n, f32::NAN);
            assert_eq!(duck.get(n), knob.from);
        }
        duck.set(3, 1.0);
        assert_eq!(duck.get(3), 0.0);
    }
    assert!(make(Kind::Duck, 3_999).is_err());
    assert!(make(Kind::Duck, 768_001).is_err());
}
