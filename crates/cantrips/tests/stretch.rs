//! `Stretch` against a plain version of the same method that has the whole sound and all the time in the world, and
//! against what a listener would notice.

use cantrips::stretch::{MAX_PITCH, MAX_SPEED, MIN_PITCH, MIN_SPEED, Stretch};
use std::f64::consts::TAU;

mod stretch_hits;

const RATE: u32 = 48_000;

/// A sound with no period, so that only one place fits best: a glide, a few tones that beat, and quiet noise.
fn music(frames: usize) -> Vec<f32> {
    let mut noise = 1u32;
    (0..frames)
        .map(|n| {
            let t = n as f64 / f64::from(RATE);
            noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let hiss = f64::from(noise >> 16) / 65_536.0 - 0.5;
            let tones = (TAU * (110.0 * t + 90.0 * t * t)).sin() + (TAU * 331.7 * t).sin();
            ((tones + (TAU * 517.3 * t).sin()) * 0.2 + hiss * 0.05) as f32
        })
        .collect()
}

fn sine(hz: f64, frames: usize) -> Vec<f32> {
    let turn = TAU * hz / f64::from(RATE);
    (0..frames)
        .map(|n| (0.5 * (turn * n as f64).sin()) as f32)
        .collect()
}

/// Up to `most` frames of both sides, in blocks of `block`.
fn play(stretch: &mut Stretch, sound: &[Vec<f32>; 2], block: usize, most: usize) -> [Vec<f32>; 2] {
    let mut heard = [Vec::new(), Vec::new()];
    let mut outs = [vec![0.0; block], vec![0.0; block]];
    while heard[0].len() < most {
        let count = block.min(most - heard[0].len());
        let [left, right] = &mut outs;
        let filled = stretch.process(sound, &mut [&mut left[..count], &mut right[..count]]);
        for (heard, out) in heard.iter_mut().zip(&outs) {
            heard.extend_from_slice(&out[..filled]);
        }
        if filled < count {
            break;
        }
    }
    heard
}

fn all(sound: &[f32], speed: f64) -> Vec<f32> {
    let mut stretch = Stretch::new(RATE);
    stretch.set_speed(speed);
    let sound = [sound.to_vec(), sound.to_vec()];
    let [left, _] = play(&mut stretch, &sound, 256, usize::MAX);
    left
}

/// The method as the paper gives it: whole pieces under a window, added up, each place searched from scratch.
fn whole_file(sound: &[f32], speed: f64) -> Vec<f32> {
    let half = (0.035 * f64::from(RATE) / 2.0).round() as usize;
    let reach = (0.008 * f64::from(RATE)).round() as i64;
    let at = |n: i64| f64::from(*sound.get(n as usize).unwrap_or(&0.0));
    let length = (sound.len() as f64 / speed).ceil() as usize;
    let mut out = vec![0.0f64; length + 2 * half];
    let mut before = 0i64;
    for k in 0..length.div_ceil(half) {
        let wanted = ((k * half) as f64 * speed).round() as i64;
        let mut place = wanted;
        if k > 0 {
            let follows = before + half as i64;
            let mut most = f64::NEG_INFINITY;
            for candidate in (wanted - reach).max(0)..=wanted + reach {
                let (mut product, mut energy) = (0.0, 0.0);
                for n in 0..2 * half as i64 {
                    let x = at(candidate + n);
                    product += at(follows + n) * x;
                    energy += x * x;
                }
                let fit = product / energy.sqrt();
                if fit > most {
                    (most, place) = (fit, candidate);
                }
            }
        }
        for n in 0..2 * half {
            // It rises over the first half, falls over the second, and two that overlap add up to 1.
            let x = 1.0 - (n as f64 / half as f64 - 1.0).abs();
            let window = if k == 0 && n < half {
                1.0
            } else {
                x * x * (3.0 - 2.0 * x)
            };
            out[k * half + n] += window * at(place + n as i64);
        }
        before = place;
    }
    out.truncate(length);
    out.iter().map(|x| *x as f32).collect()
}

fn largest(x: impl Iterator<Item = f32>) -> f32 {
    x.fold(0.0, |most, x| most.max(x.abs()))
}

fn largest_step(x: &[f32]) -> f32 {
    largest(x.windows(2).map(|pair| pair[1] - pair[0]))
}

#[test]
fn it_is_the_whole_file_version() {
    // It comes in slowly, for the plain version knows no attacks. The end is left out: there the sound has nothing more to
    // compare, so any place is as good as another.
    let mut sound = music(36_000);
    for (n, x) in sound.iter_mut().take(9_600).enumerate() {
        *x *= n as f32 / 9_600.0;
    }
    for speed in [0.5, 0.75, 1.5] {
        let (heard, whole) = (all(&sound, speed), whole_file(&sound, speed));
        assert_eq!(heard.len(), whole.len(), "at {speed}");
        let most = heard.len() - 3 * 840;
        let off = largest(heard.iter().zip(&whole).take(most).map(|(a, b)| a - b));
        assert!(off < 1e-5, "at {speed}: off by {off}");
    }
}

#[test]
fn at_its_own_speed_it_is_the_sound() {
    let sound = [music(20_001), sine(300.0, 20_001)];
    let mut stretch = Stretch::new(RATE);
    assert_eq!(play(&mut stretch, &sound, 100, usize::MAX), sound);
}

#[test]
fn blocks_of_any_size_give_the_same_samples() {
    let sound = [music(30_000), sine(300.0, 30_000)];
    let with = |block| {
        let mut stretch = Stretch::new(RATE);
        stretch.set_speed(0.8);
        // In the middle the pitch and the speed change.
        let mut heard = play(&mut stretch, &sound, block, 9_973);
        stretch.set_pitch(1.26);
        stretch.set_speed(0.7);
        let more = play(&mut stretch, &sound, block, usize::MAX);
        heard
            .iter_mut()
            .zip(more)
            .for_each(|(heard, more)| heard.extend(more));
        heard
    };
    let whole = with(1 << 17);
    assert!(
        (41_000..42_000).contains(&whole[0].len()),
        "{}",
        whole[0].len()
    );
    for block in [1, 7, 128, 839, 840, 841] {
        assert_eq!(with(block), whole, "blocks of {block}");
    }
}

/// The strength of a tone in the middle of the sound.
fn strength(x: &[f32], hz: f64) -> f64 {
    let middle = &x[x.len() / 4..x.len() * 3 / 4];
    let (mut a, mut b) = (0.0, 0.0);
    for (n, x) in middle.iter().enumerate() {
        let (sin, cos) = (TAU * hz * n as f64 / f64::from(RATE)).sin_cos();
        let window = 1.0 - (TAU * n as f64 / middle.len() as f64).cos();
        a += f64::from(*x) * sin * window;
        b += f64::from(*x) * cos * window;
    }
    2.0 * a.hypot(b) / middle.len() as f64
}

/// The frequency of a tone, from the places where it goes up through zero, and its level.
fn tone_of(x: &[f32]) -> (f64, f64) {
    let middle = &x[x.len() / 8..x.len() * 7 / 8];
    let ups: Vec<f64> = middle
        .windows(2)
        .enumerate()
        .filter(|(_, pair)| pair[0] < 0.0 && pair[1] >= 0.0)
        .map(|(n, pair)| n as f64 + f64::from(pair[0] / (pair[0] - pair[1])))
        .collect();
    let long = ups[ups.len() - 1] - ups[0];
    let squares: f64 = middle.iter().map(|x| f64::from(*x) * f64::from(*x)).sum();
    (
        (ups.len() - 1) as f64 * f64::from(RATE) / long,
        (2.0 * squares / middle.len() as f64).sqrt(),
    )
}

#[test]
fn the_pitch_and_the_level_stay() {
    let sound = sine(440.0, 96_000);
    for speed in [0.5, 0.8, 1.25, 1.9] {
        let heard = all(&sound, speed);
        let (hz, level) = tone_of(&heard);
        assert!((hz / 440.0 - 1.0).abs() < 0.001, "at {speed}: {hz} Hz");
        assert!((0.48..0.52).contains(&level), "at {speed}: level {level}");
        // Nothing where the tone would be if the speed had moved it.
        let moved = strength(&heard, 440.0 * speed);
        assert!(moved < 0.005, "at {speed}: {moved} at the moved pitch");
    }
}

/// The sound with a loop written out again and again, and each end joined to what lies before the loop.
fn written_out(sound: &[f32], (from, to): (usize, usize), frames: usize) -> Vec<f32> {
    let join = 480.min(to - from);
    let mut joined = sound[..to].to_vec();
    for n in 0..join {
        let x = (n as f32 + 0.5) / join as f32;
        let gain = x * x * (3.0 - 2.0 * x);
        let comes = (from + n).checked_sub(join).map_or(0.0, |at| sound[at]);
        joined[to - join + n] += gain * (comes - joined[to - join + n]);
    }
    let mut written = joined.clone();
    while written.len() < frames {
        written.extend_from_slice(&joined[from..]);
    }
    written
}

#[test]
fn a_loop_sounds_as_if_it_were_written_out_and_joined() {
    let sound = music(40_000);
    for (from, to) in [
        (5_000, 25_000),
        (12_345, 13_000),
        (0, 40_000),
        (100, 9_000),
        (700, 900),
    ] {
        let written = written_out(&sound, (from, to), 80_000);
        for (speed, pitch) in [(1.0, 1.0), (1.5, 1.0), (0.6, 1.3)] {
            let heard = |sound: &[f32], repeat| {
                let mut stretch = Stretch::new(RATE);
                stretch.set_speed(speed);
                stretch.set_pitch(pitch);
                stretch.set_loop(repeat);
                play(&mut stretch, &[sound.to_vec(), sound.to_vec()], 128, 45_000)
            };
            let [looped, _] = heard(&sound, Some((from, to)));
            let [straight, _] = heard(&written, None);
            let first = looped.iter().zip(&straight).position(|(a, b)| a != b);
            assert_eq!(first, None, "{from} to {to} at {speed} and {pitch}");
            assert_eq!(looped.len(), 45_000);
        }
    }
}

/// How much steeper than the tone itself the steepest step of `heard` is, in percent.
fn steeper(heard: &[f32], own: f32) -> f32 {
    100.0 * (largest_step(heard) / own - 1.0)
}

#[test]
fn a_speed_that_changes_from_round_to_round_makes_no_step() {
    for hz in [110.0, 440.0] {
        // A passage that is cut where the tone is the opposite of itself: some periods and a half.
        let from = 48_000usize;
        let long = ((12_000.0 * hz / 48_000.0_f64).floor() + 0.5) * 48_000.0 / hz;
        let to = from + long.round() as usize;
        let sound = [sine(hz, 200_000), sine(hz, 200_000)];
        let own = largest_step(&sound[0]);
        for pitch in [1.0, 1.5] {
            let mut stretch = Stretch::new(RATE);
            stretch.set_pitch(pitch);
            stretch.set_loop(Some((from, to)));
            stretch.start_at(from);
            let (mut heard, mut speed, mut before) = (Vec::new(), 0.5, from as f64);
            let mut rounds = vec![0usize];
            stretch.set_speed(speed);
            while rounds.len() <= 12 {
                heard.extend_from_slice(&play(&mut stretch, &sound, 64, 64)[0]);
                let now = stretch.position();
                if now < before {
                    rounds.push(heard.len());
                    speed = (speed + 0.05_f64).min(1.0);
                    stretch.set_speed(speed);
                }
                before = now;
            }
            for (round, pair) in rounds.windows(2).enumerate() {
                let speed = (0.5 + 0.05 * round as f64).min(1.0);
                let off = (pair[1] - pair[0]) as f64 - (to - from) as f64 / speed;
                assert!(off.abs() < 240.0, "round {round} is off by {off}");
            }
            // The tone begins out of nothing, and that is a bend of its own.
            let heard = &heard[1_000..];
            let more = steeper(heard, own * pitch as f32);
            println!("{hz} Hz, pitch {pitch}: {more:.2} percent steeper");
            // Where two pieces do not quite agree they fade across, and that bends a low tone more than a high one.
            let most = if hz < 200.0 { 4.0 } else { 1.0 };
            assert!(more < most, "{hz} Hz, pitch {pitch}: {more} percent");
        }
    }
}

const HIT: usize = 6_000;
const HITS: usize = 16;

/// A bar of drums at 120 beats a minute, a hit on every sixteenth, each a kick, a snare or a hat. `rise` is how long a hit
/// takes to get loud, in frames, and `bass` the level of a tone that sounds through all of it.
fn drums(rise: f64, bass: f64) -> Vec<f32> {
    let mut noise = 1u32;
    (0..HITS * HIT)
        .map(|n| {
            let (hit, frame) = (n / HIT, (n % HIT) as f64);
            let at = frame / f64::from(RATE);
            noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let hiss = f64::from(noise >> 16) / 32_768.0 - 1.0;
            let sound = match hit % 4 {
                0 => {
                    let turns = 50.0 * at + 6.0 * (1.0 - (-at * 30.0).exp());
                    (TAU * turns).cos() * (-at * 18.0).exp() + 0.2 * hiss * (-at * 300.0).exp()
                }
                2 => hiss * (-at * 30.0).exp(),
                _ => hiss * (-at * 120.0).exp(),
            };
            let tone = bass * (TAU * 55.0 * n as f64 / f64::from(RATE)).sin();
            (0.5 * sound * ((frame + 1.0) / rise).min(1.0) + tone) as f32
        })
        .collect()
}

/// The attacks around the place of each hit of a round, that have at least a tenth of the loudest one's level: how many
/// there are, and how far from its place the first one is, in frames. The bass is not looked at.
///
/// This is not the count of `stretch_hits`, which plays a recording once: here a loop goes round. It looks at the
/// level in blocks of 1 ms around each hit's time, so a hit that is far from its time is not found by it.
fn attacks(round: &[f32], long: f64) -> Vec<(usize, f64)> {
    const BLOCK: usize = 48;
    let changes: Vec<f32> = round.windows(2).map(|pair| pair[1] - pair[0]).collect();
    let level: Vec<f32> = changes
        .chunks(BLOCK)
        .map(|block| largest(block.iter().copied()))
        .collect();
    (0..HITS)
        .map(|hit| {
            let place = hit as f64 * long / HITS as f64;
            let middle = place as usize / BLOCK;
            let around = middle.saturating_sub(25)..(middle + 40).min(level.len());
            let most = largest(level[around.clone()].iter().copied());
            let (mut found, mut last) = (Vec::new(), 0);
            for n in around {
                let before = largest(level[n.saturating_sub(4)..n].iter().copied());
                let far = found.is_empty() || n > last + 4;
                if level[n] > 0.1 * most && level[n] > 1.7 * before && far {
                    found.push(n);
                    last = n;
                }
            }
            let first = found
                .first()
                .map_or(f64::NAN, |n| (n * BLOCK) as f64 - place);
            (found.len(), first)
        })
        .collect()
}

#[test]
fn every_drum_is_heard_once_and_at_its_time() {
    for (rise, bass, speeds) in [
        (1.0, 0.2, &[1.0, 0.75, 0.5, 1.5][..]),
        (144.0, 0.2, &[0.9, 0.5]),
        (384.0, 0.0, &[1.0, 0.9, 0.5]),
    ] {
        let sound = [drums(rise, bass), drums(rise, bass)];
        for &speed in speeds {
            let mut stretch = Stretch::new(RATE);
            stretch.set_speed(speed);
            stretch.set_loop(Some((0, HITS * HIT)));
            let long = (HITS * HIT) as f64 / speed;
            let [heard, _] = play(&mut stretch, &sound, 128, (long * 2.1) as usize);
            let hits: Vec<(usize, f64)> = (0..2)
                .flat_map(|round| attacks(&heard[(f64::from(round) * long) as usize..], long))
                .collect();
            let of = |n: usize| hits.iter().filter(|(count, _)| *count == n).count();
            let far = hits.iter().map(|(_, off)| off.abs()).fold(0.0, f64::max);
            // At its own speed the sound is what it was, so that row says how well the attacks are found here.
            let what = format!("rise {rise}, bass {bass}, speed {speed}");
            let twice = hits.len() - of(1);
            println!(
                "{what}: {twice} of {} are not heard once, up to {far:.0} frames off",
                hits.len()
            );
            assert_eq!(of(0), 0, "{what}: hits are lost");
            assert!(twice <= if rise > 200.0 { 2 } else { 0 }, "{what}: {twice}");
            assert!(far <= 288.0, "{what}: {far} frames off");
        }
    }
}

/// A click of 2 ms on every sixteenth, and silence between them.
fn clicks() -> Vec<f32> {
    clicks_every(HIT)
}

/// The same bar with a click every so many frames.
fn clicks_every(apart: usize) -> Vec<f32> {
    let mut noise = 1u32;
    (0..HITS * HIT)
        .map(|n| {
            let frame = n % apart;
            noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let hiss = f64::from(noise >> 16) / 32_768.0 - 1.0;
            // The first frame of a click is loud, whatever the noise is there.
            let hiss = if frame == 0 { 1.0 } else { hiss };
            let fall = (-(frame as f64) / f64::from(RATE) * 1_500.0).exp();
            if frame < 96 {
                (0.5 * hiss * fall) as f32
            } else {
                0.0
            }
        })
        .collect()
}

#[test]
fn a_hit_after_silence_is_on_its_frame() {
    let sound = [clicks(), clicks()];
    for speed in [0.5, 0.7, 0.9, 1.1, 1.5, 2.0] {
        let mut stretch = Stretch::new(RATE);
        stretch.set_speed(speed);
        stretch.set_loop(Some((0, HITS * HIT)));
        let long = (2 * HITS * HIT) as f64 / speed;
        let [heard, _] = play(&mut stretch, &sound, 128, long as usize);
        // The very first hit begins the sound. Every other one has silence before it.
        for hit in 1..2 * HITS {
            let due = (hit * HIT) as f64 / speed;
            let from = due as usize - 600;
            let first = heard[from..]
                .iter()
                .position(|x| *x != 0.0)
                .map(|n| (from + n) as f64);
            let silent_before = heard[from..from + 300].iter().all(|x| *x == 0.0);
            assert!(silent_before, "speed {speed}, hit {hit}: sound before it");
            let off = first.map_or(f64::NAN, |first| first - due);
            assert!(
                off.abs() <= 1.0,
                "speed {speed}, hit {hit}: {off} frames from its time"
            );
        }
    }
}

#[test]
fn hits_close_together_are_each_heard_once_when_slowed_down() {
    // Slowed down, a piece towards a hit begins well before the place that the speed asks for. With hits closer than
    // 86 ms at half the speed that is before the hit that was just heard, and it must not be heard again.
    for apart in [1_920, 2_400, 3_200, 4_000, 4_800] {
        let sound = [clicks_every(apart), clicks_every(apart)];
        for speed in [0.5, 0.7, 0.9] {
            let mut stretch = Stretch::new(RATE);
            stretch.set_speed(speed);
            stretch.set_loop(Some((0, HITS * HIT)));
            let long = (HITS * HIT) as f64 / speed;
            let [heard, _] = play(&mut stretch, &sound, 128, long as usize - 600);
            // A click begins where sound follows 5 ms of silence.
            let begins = (240..heard.len())
                .filter(|n| heard[*n] != 0.0 && heard[n - 240..*n].iter().all(|x| *x == 0.0))
                .count();
            // All but the first, which has no silence before it.
            let clicks = HITS * HIT / apart - 1;
            assert_eq!(
                begins, clicks,
                "a click every {apart} frames at speed {speed}"
            );
        }
    }
}

/// Two seconds of strokes of noise, `apart` frames apart, each dying away with `ring` frames to 1/e. Every fourth is
/// twice as loud. `bright` strokes are the noise's changes alone, like a hi-hat; the others have a low tone under them,
/// like a snare. Returns the sound and how many strokes it has.
fn strokes(apart: usize, ring: f64, bright: bool) -> (Vec<f32>, usize) {
    strokes_of(1, apart, ring, bright)
}

/// The same from another run of noise.
fn strokes_of(seed: u32, apart: usize, ring: f64, bright: bool) -> (Vec<f32>, usize) {
    let frames = 2 * RATE as usize;
    let mut sound = vec![0.0f32; frames];
    let (mut noise, mut last, mut count) = (seed, 0.0, 0);
    for begin in (apart..frames - apart).step_by(apart) {
        let level = if count % 4 == 0 { 0.6 } else { 0.3 };
        count += 1;
        for k in 0..(6.0 * ring) as usize {
            noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let hiss = f64::from(noise >> 16) / 32_768.0 - 1.0;
            let x = if bright {
                let change = 0.5 * (hiss - last);
                last = hiss;
                change
            } else {
                0.6 * hiss + 0.5 * (TAU * 190.0 * k as f64 / f64::from(RATE)).sin()
            };
            sound[begin + k] = (level * x * (-(k as f64) / ring).exp()) as f32;
        }
    }
    (sound, count)
}

/// What became of the hits of `side` when it is played once at `speed`: how many are missing, played a second time,
/// and more than 5 ms early or late. `alone` has the hits without what sounds under them, and `begins` the frames
/// they begin on. `stretch_hits` says how it counts: it reads where the samples went, not what an ear makes of them.
/// The recording is played on the left alone.
fn hits(side: &[f32], alone: &[f32], begins: &[usize], speed: f64) -> stretch_hits::Count {
    let placed = stretch_hits::place(side, speed);
    if !placed.same {
        println!(
            "speed {speed}: on both sides this recording is laid otherwise, counted is the left side alone"
        );
    }
    placed.count(alone, begins)
}

/// The counts are of the recording on the left alone, which the ramp beside it does not change. On both sides a
/// recording is twice as loud to the stretch, and where it has changes near the level that is too faint for an attack,
/// a piece may then be laid elsewhere. In how many runs of a test that happens is written down, so that a growing
/// number is seen.
fn laid_otherwise_on_both_sides(runs: usize, known: usize) {
    assert_eq!(
        runs, known,
        "runs in which the recording is laid otherwise when it is on both sides"
    );
}

/// The loudest place in `heard[from..to]` where the level rises fast, in dB: 2 ms that are more than six times as
/// strong as the 5 ms before them. None if it rises nowhere.
fn loudest_rise(heard: &[f32], from: usize, to: usize) -> Option<f64> {
    let energy = |from: usize, to: usize| {
        let sum: f64 = heard[from..to].iter().map(|x| f64::from(*x).powi(2)).sum();
        sum / (to - from) as f64
    };
    (from.max(240)..to.min(heard.len() - 96))
        .step_by(8)
        .filter_map(|n| {
            let (before, after) = (energy(n - 240, n), energy(n, n + 96));
            (after > 1e-4 && after > 6.0 * before).then(|| 10.0 * after.log10())
        })
        .reduce(f64::max)
}

/// A stretch made by hand, to see that the count can be wrong: pieces of both sides, each begun at the frame that is
/// given, one every 840 frames and faded into one another as the stretch fades its own.
fn laid_by_hand(both: &[Vec<f32>; 2], places: &[i64]) -> [Vec<f32>; 2] {
    const HALF: usize = 840;
    let at = |side: &[f32], n: i64| {
        let inside = usize::try_from(n).ok().and_then(|n| side.get(n));
        inside.copied().unwrap_or(0.0)
    };
    let mut out = [Vec::new(), Vec::new()];
    for (j, new) in places.iter().enumerate() {
        // The piece before goes on from where it has come to. The first piece has none before it.
        let old = if j == 0 {
            *new
        } else {
            places[j - 1] + HALF as i64
        };
        for n in 0..HALF {
            let x = n as f32 / HALF as f32;
            let rise = x * x * (3.0 - 2.0 * x);
            for (side, out) in both.iter().zip(&mut out) {
                let (a, b) = (at(side, old + n as i64), at(side, *new + n as i64));
                out.push(a + rise * (b - a));
            }
        }
    }
    out
}

#[test]
fn the_count_sees_a_hit_that_is_missing_one_that_is_played_twice_and_late_ones() {
    // The count reads from a ramp on the right side where each piece of the output came from. Here the pieces are
    // laid by hand, so what is true is known: as recorded, then with one click skipped, with one played a second
    // time, and with eight clicks 6 ms late. A count that calls all four the same is worth nothing.
    let sound = clicks_every(4_800);
    let begins: Vec<usize> = (1..19).map(|click| click * 4_800).collect();
    let both = [sound.clone(), stretch_hits::ramp(&sound)];
    let pieces = sound.len() / 840 - 2;
    let count = |from: usize, moved: i64| {
        // From piece `from` on, every piece is read `moved` frames further on.
        let places: Vec<i64> = (0..pieces)
            .map(|j| (j * 840) as i64 + if j >= from { moved } else { 0 })
            .collect();
        let [left, right] = laid_by_hand(&both, &places);
        let placed = stretch_hits::read(left, &right, &sound, 1.0);
        // The ramp gives back the places that were laid, of every piece that holds a click.
        let mut read_back = 0;
        for (j, (old, new)) in placed.overlaps().iter().enumerate().take(pieces - 1) {
            if let Some(new) = new {
                assert_eq!(*new, places[j], "piece {j}");
                read_back += 1;
            }
            if let (Some(old), true) = (old, j > 0) {
                assert_eq!(*old, places[j - 1] + 840, "what piece {j} fades from");
            }
        }
        assert!(read_back >= 15, "only {read_back} pieces were read");
        let found = placed.count(&sound, &begins);
        (found.missing, found.twice, found.off)
    };
    assert_eq!(count(pieces, 0), (0, 0, 0), "as recorded");
    // Piece 60 begins at frame 50,400: between the clicks at 48,000 and at 52,800.
    let (missing, twice, _) = count(60, 4_800);
    assert_eq!((missing, twice), (1, 0), "the click at 52,800 is skipped");
    // Missing is less than a quarter. Piece 62 begins at frame 52,080: the click at 52,800 lies in the last frames of
    // what fades out, and a twentieth of it is there. Piece 28 begins at 23,520: the click at 24,000 lies in the
    // middle of what fades out, and a third of it is there.
    assert_eq!(count(62, 4_800).0, 1, "a twentieth of the click at 52,800");
    assert_eq!(count(28, 4_800).0, 0, "a third of the click at 24,000");
    let (missing, twice, _) = count(60, -4_800);
    assert_eq!(
        (missing, twice),
        (0, 1),
        "the click at 48,000 is played a second time"
    );
    assert_eq!(
        count(60, -288),
        (0, 0, 8),
        "the last eight clicks are 6 ms late"
    );
}

#[test]
fn strokes_that_ring_are_each_heard_once_when_slowed_down() {
    // A snare roll with a stroke every 50 ms, and hi-hats every 60 ms.
    let mut otherwise = 0;
    for (apart, ring, bright) in [(2_400, 500.0, false), (2_880, 250.0, true)] {
        let (sound, count) = strokes(apart, ring, bright);
        let begins: Vec<usize> = (1..=count).map(|stroke| stroke * apart).collect();
        for speed in [0.5, 0.7] {
            let what = format!("strokes {apart} apart at speed {speed}");
            let placed = stretch_hits::place(&sound, speed);
            let found = placed.count(&sound, &begins);
            otherwise += found.otherwise;
            println!(
                "{what}: {} missing, {} twice, {} off, the furthest {:.1} ms{}",
                found.missing,
                found.twice,
                found.off,
                found.furthest,
                if placed.same {
                    ""
                } else {
                    ", laid otherwise on both sides"
                }
            );
            assert_eq!((found.missing, found.twice, found.off), (0, 0, 0), "{what}");
            // The tail of a stroke gets louder again for a moment where a piece reads a louder part of it a second
            // time. That is no second stroke for the count, but an ear may take it for one if it is loud. Measured:
            // 25 dB under the stroke at least.
            let heard = &placed.heard;
            let at: Vec<usize> = begins
                .iter()
                .zip(placed.hits(&sound, &begins))
                .map(|(begin, hit)| {
                    let ms = hit.ms().unwrap_or(0.0);
                    (*begin as f64 / speed + ms * f64::from(RATE) / 1_000.0).round() as usize
                })
                .collect();
            for (stroke, from) in at.iter().enumerate() {
                // The loudest 2 ms of the stroke's first 10.
                let energy = |from: usize| {
                    heard[from..from + 96]
                        .iter()
                        .map(|x| f64::from(*x).powi(2))
                        .sum::<f64>()
                };
                let loudest = (*from..from + 480)
                    .step_by(48)
                    .map(energy)
                    .fold(0.0, f64::max);
                let own = 10.0 * (loudest / 96.0).log10();
                // Its tail: from 10 ms after it to 5 ms before the next one.
                let until = at.get(stroke + 1).map_or(heard.len(), |next| next - 240);
                if let Some(level) = loudest_rise(heard, from + 480, until) {
                    assert!(
                        level < own - 20.0,
                        "{what}: after stroke {} a rise as loud as a stroke ({level:.0} dB, the stroke {own:.0})",
                        stroke + 1
                    );
                }
            }
        }
    }
    laid_otherwise_on_both_sides(otherwise, 0);
}

#[test]
fn sped_up_hits_40_ms_apart_are_each_heard_once_and_on_time() {
    // With a whole fade kept clear on each side of every cut, the pieces fell behind their place: the clicks came
    // more slowly than asked. At 1.5 times the speed 50 of 240 such clicks were missing, and the others came later
    // with every click, up to 317 ms.
    let apart = 1_920;
    let sound = clicks_every(apart);
    for speed in [1.2, 1.5] {
        let heard = all(&sound, speed);
        // A click begins where sound follows 5 ms of silence.
        let begins: Vec<usize> = (240..heard.len())
            .filter(|n| heard[*n] != 0.0 && heard[n - 240..*n].iter().all(|x| *x == 0.0))
            .collect();
        // All but the first, which has no silence before it.
        assert_eq!(begins.len(), HITS * HIT / apart - 1, "speed {speed}");
        for (click, at) in begins.iter().enumerate() {
            let due = ((click + 1) * apart) as f64 / speed;
            let off = (*at as f64 - due) * 1_000.0 / f64::from(RATE);
            assert!(
                off.abs() < 5.0,
                "speed {speed}: click {} is {off:.1} ms from its time",
                click + 1
            );
            // Its first frame is 0.5 in the recording. A fade may take a little of it: 0.42 is the least measured.
            assert!(
                heard[*at].abs() > 0.4,
                "speed {speed}: click {} begins at {}",
                click + 1,
                heard[*at]
            );
        }
    }
}

#[test]
fn sped_up_hits_30_ms_apart_are_each_played_once() {
    // Closer than the pieces are long. At 1.5 times the speed each of 66 clicks is played, and once. 21 of them are
    // more than 5 ms from their time, the furthest 10 ms. With a tenth of the fade allowed at the front of what fades
    // out, and not a quarter, 30 are. Before any was allowed, 16 were missing and the others were up to 312 ms from
    // their time.
    //
    // The limits were: at most 2 clicks not heard within 10 ms of their time, which is half way to the next click. By
    // that rule 1 was not. They are now: none missing, none twice, none further than 10.5 ms, at most 22 further
    // than 5 ms.
    let (apart, speed) = (1_440, 1.5);
    let sound = clicks_every(apart);
    let begins: Vec<usize> = (1..=(HITS * HIT - 1) / apart)
        .map(|click| click * apart)
        .collect();
    let found = hits(&sound, &sound, &begins, speed);
    println!(
        "of {} clicks {} are missing, {} are played twice, {} are more than 5 ms off, the furthest {:.1} ms",
        found.hits, found.missing, found.twice, found.off, found.furthest
    );
    assert_eq!((found.missing, found.twice), (0, 0));
    assert!(
        found.furthest <= 10.5,
        "a click is {:.1} ms off",
        found.furthest
    );
    assert!(
        found.off <= 22,
        "{} clicks are more than 5 ms off",
        found.off
    );
    laid_otherwise_on_both_sides(found.otherwise, 0);
}

#[test]
fn sped_up_a_tone_under_hits_close_together_falls_into_no_hole() {
    // A tone of 880 Hz under clicks 40 ms apart. An attack that is let go by in what fades out leaves the next piece
    // few places to begin at. With one place left, the piece did not agree with the tone, and for 2 ms where the two
    // were joined the tone was 20 dB down, at 1.2 times the speed.
    let tone = |n: usize| (0.2 * (TAU * 880.0 * n as f64 / f64::from(RATE)).sin()) as f32;
    let side: Vec<f32> = clicks_every(1_920)
        .iter()
        .enumerate()
        .map(|(n, x)| x + tone(n))
        .collect();
    for speed in [1.2, 1.5] {
        let heard = all(&side, speed);
        // A click begins with a jump that the tone never makes. Not within 3 ms of one, and not in the sound's own
        // fades at its ends: 2 ms at a time.
        let jumps: Vec<usize> = (1..heard.len())
            .filter(|n| (heard[*n] - heard[n - 1]).abs() > 0.08)
            .collect();
        let mut least = f64::INFINITY;
        for from in (4_800..heard.len() - 4_800).step_by(24) {
            if jumps
                .iter()
                .any(|jump| from < jump + 144 && *jump < from + 96 + 144)
            {
                continue;
            }
            let square: f64 = heard[from..from + 96]
                .iter()
                .map(|x| f64::from(*x).powi(2))
                .sum();
            least = least.min(10.0 * (square / 96.0 / 0.02).log10());
        }
        println!("speed {speed}: the tone is at least {least:.2} dB of what it was");
        assert!(least > -1.0, "speed {speed}: the tone drops by {least} dB");
    }
}

#[test]
fn hits_over_a_bass_with_an_edge_in_every_turn_keep_their_time() {
    // A saw, a square and two saws through a low-pass, at C2, 65 Hz, under clicks 60 ms apart. A turn of the saw lasts
    // 15 ms and has one edge, and the 10 ms before an edge hold no other: each edge passed for an attack. Then 12 of
    // these 29 clicks over the saw were played a second time at half the speed, and they were up to 357 ms from their
    // time.
    let alone = clicks_every(2_880);
    let begins: Vec<usize> = (2..alone.len() / 2_880 - 2)
        .map(|click| click * 2_880)
        .collect();
    let saw = |hz: f64, n: usize| 2.0 * (hz * n as f64 / f64::from(RATE)).fract() - 1.0;
    let smooth = 1.0 - (-TAU * 700.0 / f64::from(RATE)).exp();
    let mut otherwise = 0;
    for wave in ["saw", "square", "two saws through a low-pass"] {
        let mut low = 0.0;
        let side: Vec<f32> = (0..alone.len())
            .map(|n| {
                let x = 0.2
                    * match wave {
                        "saw" => saw(65.406, n),
                        "square" => saw(65.406, n).signum(),
                        _ => 0.5 * (saw(65.406 * 0.997, n) + saw(65.406 * 1.003, n)),
                    };
                low += smooth * (x - low);
                alone[n] + (if wave.starts_with("two") { low } else { x }) as f32
            })
            .collect();
        for speed in [0.5, 0.7, 1.2, 1.5] {
            let found = hits(&side, &alone, &begins, speed);
            otherwise += found.otherwise;
            let furthest = found.furthest;
            println!(
                "{wave}, speed {speed}: {} missing, {} twice, the furthest {furthest:.1} ms",
                found.missing, found.twice
            );
            assert_eq!(
                (found.missing, found.twice),
                (0, 0),
                "{wave}, speed {speed}"
            );
            assert!(
                furthest <= 5.0,
                "{wave}, speed {speed}: a click is {furthest:.1} ms from its time"
            );
        }
    }
    laid_otherwise_on_both_sides(otherwise, 0);
}

#[test]
fn hits_over_tones_that_beat_keep_their_time() {
    // Three plain tones, a major chord at 220 Hz, get louder and quieter about 55 times a second. Each rise passed
    // for an attack: clicks over it left their time, by up to 42 ms at 0.7 of the speed.
    let alone = clicks_every(2_880);
    let begins: Vec<usize> = (2..alone.len() / 2_880 - 2)
        .map(|click| click * 2_880)
        .collect();
    let side: Vec<f32> = (0..alone.len())
        .map(|n| {
            let tone =
                |hz: f64, begins: f64| (TAU * (hz * n as f64 / f64::from(RATE) + begins)).sin();
            let chord = tone(220.0, 0.0) + tone(277.18, 0.2) + tone(329.63, 0.4);
            alone[n] + (0.2 * chord / 3.0f64.sqrt()) as f32
        })
        .collect();
    let mut otherwise = 0;
    for speed in [0.7, 1.2, 1.5] {
        let found = hits(&side, &alone, &begins, speed);
        otherwise += found.otherwise;
        let furthest = found.furthest;
        println!(
            "speed {speed}: {} missing, {} twice, the furthest {furthest:.1} ms",
            found.missing, found.twice
        );
        assert_eq!((found.missing, found.twice), (0, 0), "speed {speed}");
        assert!(
            furthest <= 5.0,
            "speed {speed}: a click is {furthest:.1} ms from its time"
        );
    }
    laid_otherwise_on_both_sides(otherwise, 0);
}

#[test]
fn a_soft_stroke_and_a_strong_one_close_behind_are_both_heard_when_sped_up() {
    // A flam: a soft stroke, and 25 ms later one twice as strong. The second is less than 25 ms after another hit, and
    // is still an attack, since it is more than three times as strong. At 1.2 times the speed both are heard, once.
    // Over a saw the strokes were up to 212 ms from their time while the saw's edges passed for attacks.
    let frames = 2 * RATE as usize;
    let (mut alone, mut begins, mut noise) = (vec![0.0f32; frames], Vec::new(), 1u32);
    for pair in (12_000..frames - 12_000).step_by(12_000) {
        for (begin, level) in [(pair, 0.25), (pair + 1_200, 0.5)] {
            begins.push(begin);
            for k in 0..600 {
                noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let hiss = f64::from(noise >> 16) / 32_768.0 - 1.0;
                let hiss = if k == 0 { 1.0 } else { hiss };
                alone[begin + k] += (level * hiss * (-(k as f64) / 100.0).exp()) as f32;
            }
        }
    }
    let saw = |n: usize| (0.2 * (2.0 * (65.406 * n as f64 / f64::from(RATE)).fract() - 1.0)) as f32;
    let over: Vec<f32> = alone.iter().enumerate().map(|(n, x)| x + saw(n)).collect();
    let mut otherwise = 0;
    for (name, side) in [("alone", &alone), ("over a saw", &over)] {
        let found = hits(side, &alone, &begins, 1.2);
        otherwise += found.otherwise;
        let furthest = found.furthest;
        println!(
            "{name}: {} missing, {} twice, the furthest {furthest:.1} ms",
            found.missing, found.twice
        );
        assert_eq!((found.missing, found.twice), (0, 0), "{name}");
        assert!(
            furthest <= 5.0,
            "{name}: a stroke is {furthest:.1} ms from its time"
        );
    }
    laid_otherwise_on_both_sides(otherwise, 0);
}

#[test]
fn sped_up_a_roll_keeps_every_stroke_near_its_time() {
    // Strokes 50 ms apart at 1.5 times the speed. Which strokes went wrong depended on where the pieces happened to
    // fall (in five rolls 37 of 190 strokes were more than 5 ms off, the furthest 16.5 ms), so five rolls are played
    // that differ in their noise alone.
    let (apart, speed) = (2_400, 1.5);
    let mut otherwise = 0;
    for seed in [1, 2, 3, 4, 5] {
        let (sound, count) = strokes_of(seed, apart, 500.0, false);
        let begins: Vec<usize> = (1..=count).map(|stroke| stroke * apart).collect();
        let found = hits(&sound, &sound, &begins, speed);
        otherwise += found.otherwise;
        println!(
            "roll {seed}: {} missing, {} twice, the furthest {:.1} ms",
            found.missing, found.twice, found.furthest
        );
        assert_eq!((found.missing, found.twice), (0, 0), "roll {seed}");
        assert!(
            found.furthest < 5.0,
            "roll {seed}: a stroke is {:.1} ms from its time",
            found.furthest
        );
    }
    // Rolls 1, 3 and 4: the tail of each stroke falls to the level that is too faint for an attack.
    laid_otherwise_on_both_sides(otherwise, 3);
}

#[test]
fn slowed_down_an_attack_is_the_recording_itself_while_it_is_heard() {
    // Clicks over a tone, so that every sample tells where it is from. For the 2 ms of each click nothing is faded:
    // the samples are the recording's own. Sped up there is not always room for that, and a fade may take some of
    // a hit's first frames.
    let tone = |n: usize| (0.2 * (TAU * 220.0 * n as f64 / f64::from(RATE)).sin()) as f32;
    let side: Vec<f32> = clicks()
        .iter()
        .enumerate()
        .map(|(n, x)| x + tone(n))
        .collect();
    let sound = [side.clone(), side.clone()];
    for speed in [0.5, 0.7, 0.9] {
        let mut stretch = Stretch::new(RATE);
        stretch.set_speed(speed);
        stretch.set_loop(Some((0, HITS * HIT)));
        let round = (HITS * HIT) as f64 / speed;
        let [heard, _] = play(&mut stretch, &sound, 128, round as usize - 1_000);
        for hit in 1..HITS - 1 {
            // The click's first frame is a jump of 0.5: the first such within 6 ms of its time.
            let due = ((hit * HIT) as f64 / speed) as usize;
            let at = (due - 288..due + 288).find(|n| (heard[*n] - heard[n - 1]).abs() > 0.3);
            let at = at.unwrap_or_else(|| panic!("speed {speed}: hit {hit} is not found"));
            let own = &side[hit * HIT..hit * HIT + 96];
            assert_eq!(&heard[at..at + 96], own, "speed {speed}, hit {hit}");
        }
    }
}

#[test]
fn a_tone_before_a_hit_keeps_its_level() {
    // The same clicks over a tone of 220 Hz. Here a piece is laid where it agrees with the tone, not on the exact
    // place: two pieces that do not agree would let the tone drop for a moment before every hit.
    const PERIOD: usize = 218;
    let tone = |n: usize| (0.2 * (TAU * 220.0 * n as f64 / f64::from(RATE)).sin()) as f32;
    let side: Vec<f32> = clicks()
        .iter()
        .enumerate()
        .map(|(n, x)| x + tone(n))
        .collect();
    let sound = [side.clone(), side];
    for speed in [0.5, 1.1, 1.5, 2.0] {
        let mut stretch = Stretch::new(RATE);
        stretch.set_speed(speed);
        stretch.set_loop(Some((0, HITS * HIT)));
        let round = (HITS * HIT) as f64 / speed;
        let [heard, _] = play(&mut stretch, &sound, 128, round as usize - 1_000);
        // The 40 ms before each hit and the 30 ms after it, a period at a time. The hit may be up to 4 ms early or
        // late, and lasts 2 ms.
        let mut least = f64::INFINITY;
        for hit in 1..HITS - 1 {
            let due = ((hit * HIT) as f64 / speed) as usize;
            let before = (due - 1_920..due - 192 - PERIOD).step_by(PERIOD / 4);
            for from in before.chain((due + 336..due + 1_776).step_by(PERIOD / 4)) {
                let square: f64 = heard[from..from + PERIOD]
                    .iter()
                    .map(|x| f64::from(*x).powi(2))
                    .sum();
                least = least.min(10.0 * (square / PERIOD as f64 / 0.02).log10());
            }
        }
        println!("speed {speed}: the tone is at least {least:.2} dB of what it was");
        assert!(least > -0.5, "speed {speed}: the tone drops by {least} dB");
    }
}

/// The level over one period of `frames`, for every frame that a period can begin on.
fn levels(x: &[f32], frames: usize) -> Vec<f64> {
    let squares: Vec<f64> = x.iter().map(|x| f64::from(*x).powi(2)).collect();
    let mut sum: f64 = squares[..frames].iter().sum();
    let mut levels = Vec::with_capacity(x.len() - frames);
    for n in 0..x.len() - frames {
        levels.push((sum.max(0.0) / frames as f64).sqrt());
        sum += squares[n + frames] - squares[n];
    }
    levels
}

#[test]
fn slowed_down_a_note_keeps_its_level_before_the_next_note() {
    // Notes at 110 Hz that die away, one every 750 ms. What would have followed the piece that plays reaches into the
    // next note, which is louder. Compared as a whole, that note alone said where the next piece was laid: the note
    // that sounded met itself out of step, and its level fell by 5 to 9 dB for 15 ms. The saw's ninth note is one
    // where the next attack is not yet looked for and still lies in what is compared.
    const TURN: usize = 436;
    const EVERY: usize = 36_000;
    let wave = |partials: usize| -> Vec<f64> {
        (0..TURN)
            .map(|n| {
                let turn = TAU * n as f64 / TURN as f64;
                let sum: f64 = (1..=partials)
                    .map(|k| (k as f64 * turn).sin() / k as f64)
                    .sum();
                0.3 * sum
            })
            .collect()
    };
    for (name, partials, speed, notes) in [("sine", 1, 0.5, 4), ("saw", 54, 0.75, 10)] {
        let turn = wave(partials);
        let sound: Vec<f32> = (0..(notes + 1) * EVERY)
            .map(|n| {
                let since = (n % EVERY) as f64 / f64::from(RATE);
                (turn[(n % EVERY) % TURN] * (-since / 0.25).exp()) as f32
            })
            .collect();
        let heard = all(&sound, speed);
        let (heard, recorded) = (levels(&heard, TURN), levels(&sound, TURN));
        let mut least = f64::INFINITY;
        for note in 1..=notes {
            let attack = note * EVERY;
            let due = attack as f64 / speed;
            // A period that is looked at ends 5 ms before the note is due, for it may come 4 ms early. The period it
            // is compared with ends 1 ms before that note in the recording, and so holds nothing of it.
            let last =
                (due as usize - 240 - TURN).min(((attack - 48 - TURN) as f64 / speed) as usize);
            for n in due as usize - 7_200..last {
                let off = 20.0 * (heard[n] / recorded[(n as f64 * speed) as usize]).log10();
                least = least.min(off);
            }
        }
        println!("{name} at {speed}: at least {least:+.2} dB of its level before the next note");
        assert!(
            least > -1.0,
            "{name} at {speed}: {least:+.2} dB before a next note"
        );
    }
}

#[test]
fn slowed_down_hits_over_a_tone_are_not_early_on_the_whole() {
    // A piece is laid towards the next attack only when that attack is near enough to fall inside it. An attack
    // further off is only where the comparison ends. Aimed at from too far, the pieces lie early, and so do the
    // clicks: by 1.5 ms on the whole, over this tone at half the speed.
    let (mut sum, mut clicks) = (0.0, 0);
    for apart in [4_080, 4_560, 5_040, 5_520, 6_000, 6_480, 6_960] {
        let alone = clicks_every(apart);
        let begins: Vec<usize> = (1..alone.len() / apart - 1)
            .map(|click| click * apart)
            .collect();
        let side: Vec<f32> = (0..alone.len())
            .map(|n| alone[n] + (0.2 * (TAU * 220.0 * n as f64 / f64::from(RATE)).sin()) as f32)
            .collect();
        let placed = stretch_hits::place(&side, 0.5);
        let found = placed.count(&alone, &begins);
        assert_eq!((found.missing, found.twice), (0, 0), "{apart} apart");
        for hit in placed.hits(&alone, &begins) {
            sum += hit.ms().unwrap();
            clicks += 1;
        }
    }
    let mean = sum / f64::from(clicks);
    println!(
        "{clicks} clicks over a tone at half the speed are {mean:+.2} ms from their time on the whole"
    );
    assert!(mean.abs() < 0.75, "{mean:+.2} ms on the whole");
}

#[test]
fn sped_up_a_stroke_in_a_roll_keeps_its_level() {
    // Where a candidate holds the next attack, the whole of it is compared, attack and all: the attack says where
    // the piece goes, and it meets itself in the piece that plays. Compared only up to the attack, the piece is laid
    // by what sounds before, a fade falls on the attack, and the stroke loses 3 dB of its first frames.
    let (apart, speed) = (1_920, 1.5);
    let mut softest = 0.0f64;
    for seed in [1, 2, 3, 4, 5] {
        let (sound, count) = strokes_of(seed, apart, 400.0, false);
        let begins: Vec<usize> = (1..=count).map(|stroke| stroke * apart).collect();
        let found = stretch_hits::place(&sound, speed).count(&sound, &begins);
        assert_eq!((found.missing, found.twice), (0, 0), "roll {seed}");
        softest = softest.min(found.softest);
    }
    println!("strokes 40 ms apart at {speed}: the softest has {softest:+.1} dB of its level");
    assert!(softest > -2.3, "{softest:+.1} dB of a stroke");
}

#[test]
fn another_pitch_is_exact_and_the_length_stays() {
    let sound = sine(440.0, 48_000);
    for pitch in [0.5, 2.0_f64.powf(-5.0 / 12.0), 1.5, 2.0] {
        for speed in [0.5, 1.7] {
            let mut stretch = Stretch::new(RATE);
            stretch.set_speed(speed);
            stretch.set_pitch(pitch);
            let [heard, _] = play(
                &mut stretch,
                &[sound.clone(), sound.clone()],
                256,
                usize::MAX,
            );
            let long = 48_000.0 / speed;
            assert!(
                (heard.len() as f64 - long).abs() <= 2.0,
                "{} frames, not {long}",
                heard.len()
            );
            let (hz, level) = tone_of(&heard);
            let off = hz / (440.0 * pitch) - 1.0;
            assert!(off.abs() < 0.001, "{pitch} at {speed}: {hz} Hz");
            assert!(
                (0.48..0.52).contains(&level),
                "{pitch} at {speed}: level {level}"
            );
        }
    }
}

#[test]
fn what_does_not_fit_at_a_higher_pitch_is_left_out() {
    let sound = [sine(15_000.0, 48_000), sine(9_000.0, 48_000)];
    let mut stretch = Stretch::new(RATE);
    stretch.set_pitch(2.0);
    let [too_high, fits] = play(&mut stretch, &sound, 256, usize::MAX);
    let middle = |x: &[f32]| largest(x[4_000..40_000].iter().copied());
    assert!(middle(&too_high) < 0.0005, "{}", middle(&too_high));
    assert!(middle(&fits) > 0.4, "{}", middle(&fits));
}

#[test]
fn the_position_is_what_is_heard() {
    let sound = [music(40_000), music(40_000)];
    for (speed, pitch) in [(1.0, 1.0), (0.5, 1.0), (0.5, 2.0), (1.6, 0.7)] {
        let mut stretch = Stretch::new(RATE);
        stretch.set_speed(speed);
        stretch.set_pitch(pitch);
        for blocks in 1..150 {
            play(&mut stretch, &sound, 100, 100);
            let off = stretch.position() - f64::from(blocks) * 100.0 * speed;
            assert!(
                off.abs() < 0.01,
                "{speed} and {pitch}: off by {off} after {blocks}"
            );
        }
    }
}

#[test]
fn the_position_stays_inside_the_loop() {
    let sound = [music(40_000), music(40_000)];
    let mut stretch = Stretch::new(RATE);
    stretch.set_speed(1.3);
    stretch.seek(9_000);
    stretch.set_loop(Some((10_000, 14_000)));
    let mut before = 9_000.0;
    for _ in 0..500 {
        play(&mut stretch, &sound, 64, 64);
        let now = stretch.position();
        assert!((9_000.0..14_000.0).contains(&now), "at {now}");
        let ran = if now < before { now + 4_000.0 } else { now } - before;
        assert!((ran - 64.0 * 1.3).abs() < 1e-6, "ran {ran} from {before}");
        before = now;
    }
}

#[test]
fn a_new_speed_is_heard_soon_and_makes_no_click() {
    let sound = [sine(220.0, 480_000), sine(330.0, 480_000)];
    let own = [largest_step(&sound[0]), largest_step(&sound[1])];
    let mut stretch = Stretch::new(RATE);
    // The last sample before each change, so that the change itself is looked at too.
    let mut last = [0.0, 0.0];
    for turn in 0..60 {
        let speed = 0.5 + f64::from(turn * 7 % 11) / 10.0;
        stretch.set_speed(speed);
        let more = play(&mut stretch, &sound, 100, 840);
        let from = stretch.position();
        let after = play(&mut stretch, &sound, 100, 2_000);
        let ran = stretch.position() - from;
        assert!((ran - 2_000.0 * speed).abs() < 1e-6, "at {speed}: {ran}");
        for side in 0..2 {
            let mut heard = vec![last[side]];
            heard.extend_from_slice(&more[side]);
            heard.extend_from_slice(&after[side]);
            last[side] = after[side][1_999];
            let step = largest_step(&heard);
            assert!(step < 1.6 * own[side], "at {speed}: a step of {step}");
        }
    }
}

#[test]
fn a_jump_and_a_changed_loop_make_no_click() {
    let sound = [sine(220.0, 480_000), sine(220.0, 480_000)];
    // Two waves that fade across may be out of step, and one fades within 840 frames.
    let own = largest_step(&sound[0]) + 0.5 * 2.0 / 840.0 * 2.0;
    for speed in [1.0, 0.7] {
        let mut stretch = Stretch::new(RATE);
        stretch.set_speed(speed);
        let mut heard = Vec::new();
        for turn in 0..200usize {
            match turn % 4 {
                0 => stretch.seek(turn * 1_777 % 90_000),
                // A loop whose end was just passed, and a moment later no loop.
                1 => {
                    let now = stretch.position() as usize;
                    stretch.set_loop(Some((now / 2, now + 700)));
                }
                2 => stretch.set_loop(None),
                _ => stretch.set_loop(Some((1_000, 1_000 + turn * 31))),
            }
            // An odd count, so that the changes fall on every part of an overlap.
            let [more, _] = play(&mut stretch, &sound, 97, 1_301);
            assert_eq!(more.len(), 1_301);
            heard.extend(more);
        }
        let step = largest_step(&heard);
        assert!(step < own, "at {speed}: a step of {step}, allowed {own}");
    }
}

#[test]
fn a_loop_set_ahead_of_its_end_changes_nothing_until_then() {
    // The last one is the same wave again and again where the loop is set, so many places look equally good there.
    let mut wave = music(60_000);
    let one = sine(400.0, 120);
    for (n, x) in wave.iter_mut().enumerate().take(12_000) {
        *x = one[n % 120];
    }
    for (left, speed) in [(music(60_000), 1.0), (music(60_000), 0.75), (wave, 1.0)] {
        let sound = [left.clone(), left];
        let run = |repeat| {
            let mut stretch = Stretch::new(RATE);
            stretch.set_speed(speed);
            let mut heard = play(&mut stretch, &sound, 128, 5_003);
            stretch.set_loop(repeat);
            let more = play(&mut stretch, &sound, 128, 15_000);
            heard[0].extend_from_slice(&more[0]);
            std::mem::take(&mut heard[0])
        };
        assert!(run(None) == run(Some((2_000, 40_000))), "at {speed}");
    }
}

#[test]
fn a_loop_that_ends_at_its_own_speed_goes_on_in_step() {
    let sound = [sine(440.0, 96_000), sine(440.0, 96_000)];
    // A loop that is cut where the tone is opposite to itself.
    let (from, to) = (20_000, 20_000 + 55 * 109 + 55);
    let mut quietest = f32::MAX;
    for wait in (0..12_000).step_by(211) {
        let mut stretch = Stretch::new(RATE);
        stretch.set_loop(Some((from, to)));
        stretch.start_at(from);
        play(&mut stretch, &sound, 64, wait + 900);
        stretch.set_loop(None);
        let [heard, _] = play(&mut stretch, &sound, 64, 2_400);
        let mean = heard.iter().map(|x| x.abs()).sum::<f32>() / 2_400.0;
        quietest = quietest.min(mean);
    }
    // The tone itself has 0.318. Two waves out of step for a whole overlap would leave 0.256.
    assert!(quietest > 0.28, "{quietest}");
}

#[test]
fn it_ends_where_the_sound_ends_and_can_go_on() {
    let sound = [music(10_000), music(10_000)];
    let mut stretch = Stretch::new(RATE);
    stretch.set_speed(0.5);
    let (mut left, mut right) = (vec![9.0; 30_000], vec![9.0; 30_000]);
    let outs = &mut [&mut left[..], &mut right[..]];
    assert_eq!(stretch.process(&sound, outs), 20_000);
    assert!(
        left[20_000..]
            .iter()
            .chain(&right[20_000..])
            .all(|x| *x == 0.0)
    );
    assert_eq!(stretch.position(), 10_000.0);
    assert_eq!(play(&mut stretch, &sound, 64, 64)[0].len(), 0);
    stretch.set_speed(1.0);
    stretch.seek(4_000);
    assert_eq!(
        play(&mut stretch, &sound, 64, usize::MAX)[0],
        sound[0][4_000..]
    );
    // A loop takes it back too.
    stretch.set_loop(Some((1_000, 9_000)));
    assert_eq!(play(&mut stretch, &sound, 64, 640)[0].len(), 640);
}

#[test]
fn bad_input_is_silence() {
    let mut stretch = Stretch::new(0);
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 0.0, -1.0] {
        stretch.set_speed(bad);
        stretch.set_pitch(bad);
        assert!((MIN_PITCH..=MAX_PITCH).contains(&stretch.pitch()));
        assert!((MIN_SPEED..=MAX_SPEED).contains(&stretch.speed()));
    }
    let broken = [vec![f32::NAN; 9_000], vec![f32::INFINITY; 9_000]];
    let [left, right] = play(&mut stretch, &broken, 64, 5_000);
    assert!(left.iter().chain(&right).all(|x| *x == 0.0));
    let empty = [Vec::new(), Vec::new()];
    stretch.start_at(0);
    stretch.set_loop(Some((usize::MAX - 1, usize::MAX)));
    assert_eq!(play(&mut stretch, &empty, 64, 64)[0].len(), 0);
    stretch.seek(usize::MAX);
    stretch.set_loop(Some((9, 3)));
    assert_eq!(play(&mut stretch, &empty, 64, 64)[0].len(), 0);
    assert_eq!(stretch.process(&broken, &mut []), 0);
}

#[test]
fn one_channel_goes_to_both_sides() {
    let sound = music(4_000);
    let mut stretch = Stretch::new(RATE);
    let (mut left, mut right) = (vec![0.0; 4_000], vec![0.0; 4_000]);
    stretch.process(&sound[..], &mut [&mut left[..], &mut right[..]]);
    assert_eq!((&left, &right), (&sound, &sound));
}
