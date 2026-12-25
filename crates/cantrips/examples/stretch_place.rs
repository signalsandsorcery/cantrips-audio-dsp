//! Where the stretch puts a drum hit, against where the speed says it belongs.
//!
//! ```sh
//! cargo run --release --example stretch_place
//! ```
//!
//! A bar of sixteen hits goes round three times at each speed. For every hit the program finds the frame on which it
//! begins in the output, and prints how far that is from its time: the hit's frame in the recording divided by the speed.
//! Late is counted as more than nought, early as less.
//!
//! Four recordings: clicks with silence between them, the same clicks over a tone of 220 Hz and over one of 55 Hz, and
//! drums whose tails ring into the next hit over the low tone. A period of 55 Hz is longer than the stretch's search is
//! wide. A hit begins at its full level on one frame, so its first frame can be read off.
//!
//! A second table asks of two seconds of each of four recordings, played once at four speeds: is every hit heard,
//! heard once, and within 5 ms of its time? There the hits are counted as an ear would, by fast rises of the level, so that strokes of
//! noise can be counted too: clicks 40 ms apart, a snare roll with a stroke every 50 ms, hi-hats every 60 ms, and the
//! drums over the low tone.

use cantrips::stretch::Stretch;
use std::f64::consts::TAU;

const RATE: u32 = 48_000;
/// Frames from one hit to the next: a sixteenth at 120 beats a minute.
const HIT: usize = 6_000;
const HITS: usize = 16;
const ROUNDS: usize = 3;
/// A change from one frame to the next that is a hit and not a tail or the tone.
const JUMP: f32 = 0.08;

#[derive(Clone, Copy)]
enum Kind {
    Clicks,
    ClicksOverATone(f64),
    Drums,
}

fn recording(kind: Kind) -> Vec<f32> {
    let mut noise = 1u32;
    (0..HITS * HIT)
        .map(|n| {
            let (hit, frame) = (n / HIT, n % HIT);
            let at = frame as f64 / f64::from(RATE);
            noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let hiss = f64::from(noise >> 16) / 32_768.0 - 1.0;
            // The first frame of a hit is always loud, whatever the noise is there.
            let hiss = if frame == 0 { 1.0 } else { hiss };
            let click = if frame < 96 {
                hiss * (-at * 1_500.0).exp()
            } else {
                0.0
            };
            let drum = match hit % 4 {
                0 => {
                    let turns = 50.0 * at + 6.0 * (1.0 - (-at * 30.0).exp());
                    (TAU * turns).cos() * (-at * 18.0).exp() + 0.2 * hiss * (-at * 300.0).exp()
                }
                2 => hiss * (-at * 30.0).exp(),
                _ => hiss * (-at * 120.0).exp(),
            };
            let tone = |hz: f64| 0.2 * (TAU * hz * n as f64 / f64::from(RATE)).sin();
            (match kind {
                Kind::Clicks => 0.5 * click,
                Kind::ClicksOverATone(hz) => 0.5 * click + tone(hz),
                Kind::Drums => 0.5 * drum + tone(55.0),
            }) as f32
        })
        .collect()
}

/// Two seconds of clicks, `apart` frames from one to the next.
fn clicks_every(apart: usize) -> Vec<f32> {
    let mut noise = 1u32;
    (0..2 * RATE as usize)
        .map(|n| {
            let frame = n % apart;
            noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let hiss = f64::from(noise >> 16) / 32_768.0 - 1.0;
            let hiss = if frame == 0 { 1.0 } else { hiss };
            let fall = (-(frame as f64) / f64::from(RATE) * 1_500.0).exp();
            if frame < 96 && n >= apart {
                (0.5 * hiss * fall) as f32
            } else {
                0.0
            }
        })
        .collect()
}

fn play(sound: &[Vec<f32>; 2], speed: f64, frames: usize) -> Vec<f32> {
    let mut stretch = Stretch::new(RATE);
    stretch.set_speed(speed);
    stretch.set_loop(Some((0, HITS * HIT)));
    let mut heard = Vec::with_capacity(frames);
    let (mut left, mut right) = ([0.0f32; 128], [0.0f32; 128]);
    while heard.len() < frames {
        let filled = stretch.process(sound, &mut [&mut left[..], &mut right[..]]);
        heard.extend_from_slice(&left[..filled]);
        if filled < left.len() {
            break;
        }
    }
    heard
}

/// How far from its time each hit begins, in milliseconds, the frames they begin on, and how many were not found
/// within 12 ms of their time.
fn offsets(heard: &[f32], speed: f64) -> (Vec<f64>, Vec<usize>, usize) {
    let near = (0.012 * f64::from(RATE)) as i64;
    let (mut found, mut frames, mut lost) = (Vec::new(), Vec::new(), 0);
    // The very first hit begins the sound: there is nothing before it to be early in.
    for hit in 1..ROUNDS * HITS {
        let due = (hit * HIT) as f64 / speed;
        let first = (due.round() as i64 - near..due.round() as i64 + near)
            .filter(|n| *n >= 1 && (*n as usize) < heard.len())
            .find(|n| (heard[*n as usize] - heard[*n as usize - 1]).abs() > JUMP);
        match first {
            Some(frame) => {
                found.push((frame as f64 - due) * 1_000.0 / f64::from(RATE));
                frames.push(frame as usize);
            }
            None => lost += 1,
        }
    }
    (found, frames, lost)
}

/// The level of the tone between the clicks: the quietest and the loudest stretch of one period, in dB against the
/// tone as it was recorded. Where two pieces are joined that do not agree, the tone gets quieter or louder for a moment.
/// The end of a round is left out: there the loop fades into its beginning, which has silence before it.
fn tone_level(heard: &[f32], hits: &[usize], hz: f64, speed: f64) -> (f64, f64) {
    let round = (HITS * HIT) as f64 / speed;
    let period = (f64::from(RATE) / hz).round() as usize;
    let own = 0.2 / std::f64::consts::SQRT_2;
    let (mut least, mut most) = (f64::INFINITY, f64::NEG_INFINITY);
    let mut from = HIT;
    while from + period < heard.len() {
        // Not where a click is: it lasts 2 ms.
        let in_round = (from + period) as f64 % round;
        let at_the_join = in_round < (period + 144) as f64 || in_round > round - 624.0;
        if !at_the_join
            && !hits
                .iter()
                .any(|hit| from < hit + 144 && *hit < from + period + 48)
        {
            let square: f64 = heard[from..from + period]
                .iter()
                .map(|x| f64::from(*x) * f64::from(*x))
                .sum();
            let level = 10.0 * (square / period as f64 / (own * own)).max(1e-12).log10();
            (least, most) = (least.min(level), most.max(level));
        }
        from += period / 4;
    }
    (least, most)
}

/// Two seconds of strokes of noise, `apart` frames apart, each dying away with `ring` frames to 1/e. Every fourth is
/// twice as loud. `bright` strokes are the noise's changes alone, like a hi-hat; the others have a low tone under them,
/// like a snare.
fn strokes(apart: usize, ring: f64, bright: bool) -> Vec<f32> {
    let frames = 2 * RATE as usize;
    let mut sound = vec![0.0f32; frames];
    let (mut noise, mut last) = (1u32, 0.0);
    for (count, begin) in (apart..frames - apart).step_by(apart).enumerate() {
        let level = if count % 4 == 0 { 0.6 } else { 0.3 };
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
    sound
}

/// Where the level rises fast, as an ear would count beginnings: 2 ms are more than six times as strong as the 5 ms
/// before them. It is the change from frame to frame that is measured, so that a low tone under the hits does not
/// count. With each place the level of the loudest 2 ms of the 10 that follow, in dB.
fn rises(sound: &[f32]) -> Vec<(usize, f64)> {
    let changes: Vec<f64> = (0..sound.len())
        .map(|n| f64::from(sound[n]) - f64::from(sound[n.max(1) - 1]))
        .collect();
    // Past the end there is silence.
    let energy = |from: usize, to: usize| {
        changes[from.min(changes.len())..to.min(changes.len())]
            .iter()
            .map(|x| x * x)
            .sum::<f64>()
            / (to - from) as f64
    };
    let mut found: Vec<(usize, f64)> = Vec::new();
    for n in (240..sound.len().saturating_sub(96)).step_by(8) {
        let (before, after) = (energy(n - 240, n), energy(n, n + 96));
        let far = found.last().is_none_or(|(last, _)| n > last + 480);
        if after > 1e-5 && after > 6.0 * before && far {
            let loudest = (n..n + 480)
                .step_by(48)
                .map(|from| energy(from, from + 96))
                .fold(0.0, f64::max);
            found.push((n, 10.0 * loudest.log10()));
        }
    }
    found
}

/// Plays the recording once at a speed and compares the hits that are heard with the recording's own, which begin on
/// the frames `begins`. Returns how many hits were looked at, how many of them are not heard, how many are heard more
/// than once, how many are more than 5 ms from their time, and how far the furthest is, in ms.
///
/// A rise belongs to the hit whose time is nearest. It counts as that hit if it is no more than 12 dB quieter than the
/// hit is in the recording: the tail of a hit that gets a little louder again is not a second hit. The count finds a
/// hit a little before its first frame, in the recording as in the output, and that lead is taken off.
fn heard_once(side: &[f32], begins: &[usize], speed: f64) -> (usize, usize, usize, usize, f64) {
    let own = rises(side);
    let mut stretch = Stretch::new(RATE);
    stretch.set_speed(speed);
    let mut heard = Vec::new();
    let (mut left, mut right) = ([0.0f32; 128], [0.0f32; 128]);
    loop {
        let filled = stretch.process(side, &mut [&mut left[..], &mut right[..]]);
        heard.extend_from_slice(&left[..filled]);
        if filled < left.len() {
            break;
        }
    }
    let found = rises(&heard);
    // For each hit that the count finds in the recording: where it is due in the output, and its level.
    let hits: Vec<(f64, f64)> = begins
        .iter()
        .filter_map(|begin| {
            let (at, level) = own.iter().min_by_key(|(at, _)| at.abs_diff(*begin))?;
            let lead = *at as f64 - *begin as f64;
            (lead.abs() <= 240.0).then_some((*begin as f64 / speed + lead, *level))
        })
        .collect();
    let (mut missed, mut doubled, mut off, mut furthest) = (0, 0, 0, 0.0f64);
    for (n, (due, level)) in hits.iter().enumerate() {
        // From half way after the hit before to half way before the next.
        let before = hits.get(n.wrapping_sub(1)).map(|hit| due - hit.0);
        let after = hits.get(n + 1).map(|hit| hit.0 - due);
        let (before, after) = (
            before.or(after).unwrap_or(0.0),
            after.or(before).unwrap_or(0.0),
        );
        let near = due - before / 2.0..due + after / 2.0;
        let mine: Vec<f64> = found
            .iter()
            .filter(|(at, loud)| near.contains(&(*at as f64)) && *loud >= level - 12.0)
            .map(|(at, _)| (*at as f64 - due).abs() * 1_000.0 / f64::from(RATE))
            .collect();
        match mine.len() {
            0 => missed += 1,
            1 => {}
            _ => doubled += 1,
        }
        if let Some(nearest) = mine.iter().copied().reduce(f64::min) {
            furthest = furthest.max(nearest);
            if nearest > 5.0 {
                off += 1;
            }
        }
    }
    (hits.len(), missed, doubled, off, furthest)
}

fn main() {
    println!(
        "Is every hit heard, once, and within 5 ms of its time? Two seconds of each recording, played once."
    );
    println!(
        "{:<28} {:>5} {:>5} {:>7} {:>8} {:>13} {:>12}",
        "recording", "speed", "hits", "missed", "doubled", "off by > 5 ms", "furthest, ms"
    );
    let every = |apart: usize| {
        (apart..2 * RATE as usize - apart)
            .step_by(apart)
            .collect::<Vec<usize>>()
    };
    for (name, side, apart) in [
        ("clicks 40 ms apart", clicks_every(1_920), 1_920),
        (
            "snare roll, 50 ms apart",
            strokes(2_400, 500.0, false),
            2_400,
        ),
        ("hi-hats, 60 ms apart", strokes(2_880, 250.0, true), 2_880),
        ("drums over 55 Hz, 125 ms", recording(Kind::Drums), HIT),
    ] {
        for speed in [0.5, 0.7, 1.5, 2.0] {
            let (hits, missed, doubled, off, furthest) = heard_once(&side, &every(apart), speed);
            println!(
                "{name:<28} {speed:>5.2} {hits:>5} {missed:>7} {doubled:>8} {off:>13} {furthest:>12.1}"
            );
        }
    }
    println!();
    println!(
        "ms from its time; late is more than nought. {} hits at each speed.",
        ROUNDS * HITS - 1
    );
    println!(
        "{:<20} {:>5} {:>7} {:>7} {:>7} {:>7} {:>6} {:>6} {:>6} {:>5}  {:<16} {:<14}",
        "recording",
        "speed",
        "least",
        "median",
        "mean",
        "most",
        "early",
        "exact",
        "late",
        "lost",
        "the samples",
        "the tone, dB"
    );
    for (name, kind) in [
        ("clicks", Kind::Clicks),
        ("clicks over 220 Hz", Kind::ClicksOverATone(220.0)),
        ("clicks over 55 Hz", Kind::ClicksOverATone(55.0)),
        ("drums over 55 Hz", Kind::Drums),
    ] {
        let side = recording(kind);
        let sound = [side.clone(), side];
        for speed in [0.5, 0.7, 0.9, 1.0, 1.1, 1.5, 2.0] {
            let frames = ((ROUNDS * HITS * HIT) as f64 / speed) as usize + HIT;
            let heard = play(&sound, speed, frames);
            let (mut off, hits, lost) = offsets(&heard, speed);
            // A number made from every sample's bits (64-bit FNV-1a): the same number, the same sound.
            let print = heard
                .iter()
                .flat_map(|x| x.to_bits().to_le_bytes())
                .fold(0xcbf2_9ce4_8422_2325u64, |hash, byte| {
                    (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
                });
            let tone = match kind {
                Kind::ClicksOverATone(hz) => {
                    let (least, most) = tone_level(&heard, &hits, hz, speed);
                    format!("{least:+.1} to {most:+.1}")
                }
                _ => String::new(),
            };
            off.sort_by(f64::total_cmp);
            let count = off.len().max(1) as f64;
            let mean = off.iter().sum::<f64>() / count;
            let median = off.get(off.len() / 2).copied().unwrap_or(f64::NAN);
            // Within half a millisecond is called exact here.
            let early = off.iter().filter(|ms| **ms < -0.5).count();
            let late = off.iter().filter(|ms| **ms > 0.5).count();
            println!(
                "{name:<20} {speed:>5.2} {:>7.2} {median:>7.2} {mean:>7.2} {:>7.2} {early:>6} {:>6} {late:>6} {lost:>5}  {print:016x} {tone}",
                off.first().copied().unwrap_or(f64::NAN),
                off.last().copied().unwrap_or(f64::NAN),
                off.len() - early - late,
            );
        }
    }
}
