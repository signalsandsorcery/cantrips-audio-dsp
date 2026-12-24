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

fn main() {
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
