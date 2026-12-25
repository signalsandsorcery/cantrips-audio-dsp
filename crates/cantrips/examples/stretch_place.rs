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
//! A second table asks of two seconds of each of six recordings, played once at five speeds: is every hit heard,
//! heard once, and within 5 ms of its time? There the hits are counted as an ear would, by fast rises of the level, so
//! that strokes of noise can be counted too: clicks 40 and 30 ms apart, snare rolls with a stroke every 50 and every
//! 40 ms, hi-hats every 60 ms, and the drums over the low tone. Each recording is made five times, with other noise
//! each time, and the table adds the five up: one run of noise can be lucky, or unlucky, by ten hits.
//!
//! A third table has clicks over tones from 55 to 880 Hz and over a chord, sped up, where a cut is allowed nearer to a
//! hit: how much quieter does the tone get for a moment, and how much of a click is lost? One run each.
//!
//! A fourth table has hits over a synth's bass that holds: a saw, a square, and two saws a little apart through a
//! low-pass, at C1, C2 and G2 and as low fifths. Such a wave has an edge in every turn, and an edge must not pass for
//! a hit. Over it: clicks, drums, kicks alone, and flams, whose two strokes are 25 and 15 ms apart.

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
    DrumsAlone,
    /// The bar's kick on every hit.
    Kicks,
}

fn recording(kind: Kind, seed: u32) -> Vec<f32> {
    let mut noise = seed;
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
            let drum = match if matches!(kind, Kind::Kicks) {
                0
            } else {
                hit % 4
            } {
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
                Kind::DrumsAlone | Kind::Kicks => 0.5 * drum,
            }) as f32
        })
        .collect()
}

/// Clicks, `apart` frames from one to the next, over tones: each tone is its frequency in Hz and where in its turn it
/// begins. `seed` begins the noise.
fn clicks_every(seed: u32, apart: usize, frames: usize, tones: &[(f64, f64)]) -> Vec<f32> {
    let mut noise = seed;
    (0..frames)
        .map(|n| {
            let frame = n % apart;
            noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let hiss = f64::from(noise >> 16) / 32_768.0 - 1.0;
            let hiss = if frame == 0 { 1.0 } else { hiss };
            let fall = (-(frame as f64) / f64::from(RATE) * 1_500.0).exp();
            let click = if frame < 96 && n >= apart {
                0.5 * hiss * fall
            } else {
                0.0
            };
            let tone: f64 = tones
                .iter()
                .map(|(hz, begins)| (TAU * (hz * n as f64 / f64::from(RATE) + begins)).sin())
                .sum();
            (click + 0.2 * tone / (tones.len().max(1) as f64).sqrt()) as f32
        })
        .collect()
}

/// The recording played once, from its beginning to its end.
fn once(side: &[f32], speed: f64) -> Vec<f32> {
    let mut stretch = Stretch::new(RATE);
    stretch.set_speed(speed);
    let mut heard = Vec::new();
    let (mut left, mut right) = ([0.0f32; 128], [0.0f32; 128]);
    loop {
        let filled = stretch.process(side, &mut [&mut left[..], &mut right[..]]);
        heard.extend_from_slice(&left[..filled]);
        if filled < left.len() {
            return heard;
        }
    }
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
fn strokes(seed: u32, apart: usize, ring: f64, bright: bool) -> Vec<f32> {
    let frames = 2 * RATE as usize;
    let mut sound = vec![0.0f32; frames];
    let (mut noise, mut last) = (seed, 0.0);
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

/// What became of the hits of a recording.
#[derive(Clone, Copy, Default)]
struct Count {
    /// How many hits were looked at.
    hits: usize,
    /// How many of them are not heard.
    missed: usize,
    /// How many are heard more than once.
    doubled: usize,
    /// How many are more than 5 ms from their time.
    off: usize,
    /// How far the furthest is from its time, in ms.
    furthest: f64,
    /// The hit that lost the most of its level, in dB against the recording. Nought: none lost any.
    softest: f64,
}

impl Count {
    fn and(self, other: Count) -> Count {
        Count {
            hits: self.hits + other.hits,
            missed: self.missed + other.missed,
            doubled: self.doubled + other.doubled,
            off: self.off + other.off,
            furthest: self.furthest.max(other.furthest),
            softest: self.softest.min(other.softest),
        }
    }
}

/// Plays the recording once at a speed and compares the hits that are heard with the recording's own, which begin on
/// the frames `begins`.
///
/// A rise belongs to the hit whose time is nearest. It counts as that hit if it is no more than 12 dB quieter than the
/// hit is in the recording: the tail of a hit that gets a little louder again is not a second hit. The count finds a
/// hit a little before its first frame, in the recording as in the output, and that lead is taken off.
fn heard_once(side: &[f32], begins: &[usize], speed: f64) -> Count {
    let own = rises(side);
    let found = rises(&once(side, speed));
    // For each hit that the count finds in the recording: where it is due in the output, and its level.
    let hits: Vec<(f64, f64)> = begins
        .iter()
        .filter_map(|begin| {
            let (at, level) = own.iter().min_by_key(|(at, _)| at.abs_diff(*begin))?;
            let lead = *at as f64 - *begin as f64;
            (lead.abs() <= 240.0).then_some((*begin as f64 / speed + lead, *level))
        })
        .collect();
    let mut count = Count {
        hits: hits.len(),
        ..Count::default()
    };
    for (n, (due, level)) in hits.iter().enumerate() {
        // From half way after the hit before to half way before the next.
        let before = hits.get(n.wrapping_sub(1)).map(|hit| due - hit.0);
        let after = hits.get(n + 1).map(|hit| hit.0 - due);
        let (before, after) = (
            before.or(after).unwrap_or(0.0),
            after.or(before).unwrap_or(0.0),
        );
        let near = due - before / 2.0..due + after / 2.0;
        let mine: Vec<(f64, f64)> = found
            .iter()
            .filter(|(at, loud)| near.contains(&(*at as f64)) && *loud >= level - 12.0)
            .map(|(at, loud)| {
                let ms = (*at as f64 - due).abs() * 1_000.0 / f64::from(RATE);
                (ms, loud - level)
            })
            .collect();
        match mine.len() {
            0 => count.missed += 1,
            1 => {}
            _ => count.doubled += 1,
        }
        if let Some((nearest, _)) = mine
            .iter()
            .copied()
            .reduce(|a, b| if b.0 < a.0 { b } else { a })
        {
            count.furthest = count.furthest.max(nearest);
            if nearest > 5.0 {
                count.off += 1;
            }
            let loudest = mine
                .iter()
                .map(|(_, loud)| *loud)
                .fold(f64::NEG_INFINITY, f64::max);
            count.softest = count.softest.min(loudest);
        }
    }
    count
}

/// Three seconds of clicks over tones, sped up. Returns what became of the clicks, and the quietest moment of the
/// tones between them, in dB against the recording.
///
/// A click begins with a jump of 0.5 from one frame to the next, and no tone here changes by more than 0.03 in a frame.
/// So each click is looked for as the largest jump nearer to its time than to a neighbour's: one more than 12 dB
/// smaller than in the recording counts as lost. The tones are measured over one turn of the lowest thing in them,
/// and not within 3 ms of a click.
fn under_clicks(tones: &[(f64, f64)], lowest: f64, apart: usize, speed: f64) -> (Count, f64) {
    let side = clicks_every(1, apart, 3 * RATE as usize, tones);
    let heard = once(&side, speed);
    let level = |x: &[f32]| x.iter().map(|x| f64::from(*x).powi(2)).sum::<f64>() / x.len() as f64;
    let turn = ((f64::from(RATE) / lowest).round() as usize).max(96);
    let own = level(&side[apart + 200..apart + 200 + turn.min(apart - 300)]);
    let gap = apart as f64 / speed;
    let mut count = Count::default();
    let mut clicks = Vec::new();
    // Not the first two and the last two: the sound's ends have their own fades.
    for click in 2..side.len() / apart - 2 {
        let due = (click * apart) as f64 / speed;
        let (from, to) = ((due - gap / 2.0) as usize, (due + gap / 2.0) as usize);
        let (at, jump) = (from.max(1)..to.min(heard.len()))
            .map(|n| (n, (heard[n] - heard[n - 1]).abs()))
            .fold(
                (0, 0.0f32),
                |most, now| if now.1 > most.1 { now } else { most },
            );
        let kept = 20.0 * (f64::from(jump) / 0.5).max(1e-3).log10();
        count.hits += 1;
        clicks.push(at);
        if kept < -12.0 {
            count.missed += 1;
            continue;
        }
        let ms = (at as f64 - due).abs() * 1_000.0 / f64::from(RATE);
        count.furthest = count.furthest.max(ms);
        count.off += usize::from(ms > 5.0);
        count.softest = count.softest.min(kept);
    }
    let window = turn.min((gap as usize).saturating_sub(300)).max(48);
    let ends = (2.0 * gap) as usize;
    let (mut least, mut from) = (0.0f64, ends);
    while from + window + ends < heard.len() {
        if !clicks
            .iter()
            .any(|click| from < click + 144 && *click < from + window + 48)
        {
            let now = 10.0 * (level(&heard[from..from + window]) / own).max(1e-9).log10();
            least = least.min(now);
        }
        from += window / 4;
    }
    (count, least)
}

/// A wave with an edge in every turn, as a synth's bass has.
#[derive(Clone, Copy)]
enum Wave {
    Saw,
    Square,
    /// Two saws, 0.3 % under and over the note, through a low-pass at 700 Hz.
    Pad,
}

/// Notes of a wave that hold, each at its frequency in Hz, at a level of 0.2 together.
fn bass(wave: Wave, notes: &[f64], frames: usize) -> Vec<f32> {
    let saw = |hz: f64, n: usize| 2.0 * (hz * n as f64 / f64::from(RATE)).fract() - 1.0;
    let smooth = 1.0 - (-TAU * 700.0 / f64::from(RATE)).exp();
    let mut low = 0.0;
    (0..frames)
        .map(|n| {
            let sum: f64 = notes
                .iter()
                .map(|hz| match wave {
                    Wave::Saw => saw(*hz, n),
                    Wave::Square => saw(*hz, n).signum(),
                    Wave::Pad => 0.5 * (saw(hz * 0.997, n) + saw(hz * 1.003, n)),
                })
                .sum();
            let x = 0.2 * sum / (notes.len().max(1) as f64).sqrt();
            low += smooth * (x - low);
            (if matches!(wave, Wave::Pad) { low } else { x }) as f32
        })
        .collect()
}

/// Two seconds of strokes of a dry stick, 4 ms of noise each, in pairs: a soft one, and `gap` frames later one twice
/// as strong. A pair every 250 ms. Returns the sound and the frames the strokes begin on.
fn flams(seed: u32, gap: usize) -> (Vec<f32>, Vec<usize>) {
    let frames = 2 * RATE as usize;
    let (mut sound, mut begins, mut noise) = (vec![0.0f32; frames], Vec::new(), seed);
    for pair in (12_000..frames - 12_000).step_by(12_000) {
        for (begin, level) in [(pair, 0.25), (pair + gap, 0.5)] {
            begins.push(begin);
            for k in 0..600 {
                noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let hiss = f64::from(noise >> 16) / 32_768.0 - 1.0;
                let hiss = if k == 0 { 1.0 } else { hiss };
                sound[begin + k] += (level * hiss * (-(k as f64) / 100.0).exp()) as f32;
            }
        }
    }
    (sound, begins)
}

/// What became of hits that were played over something else.
///
/// `alone` has the hits without what sounds under them, `begins` the frames they begin on, `heard` is the output. A hit
/// is looked for by its own first 2 ms, which nothing else has: by their changes from frame to frame, so that a low
/// wave under the hit counts for little. Where they fit best, between half way from the hit before and half way to the
/// next, the hit is. How much of it is there is the fit: 1 is all of it. Less than a quarter counts as lost. A second
/// place 2 ms and more away with half of it counts as heard twice.
fn found_by_itself(alone: &[f32], begins: &[usize], heard: &[f32], speed: f64) -> Count {
    let changes = |sound: &[f32], from: usize| -> Vec<f64> {
        (from..from + 96)
            .map(|n| f64::from(sound[n]) - f64::from(sound[n - 1]))
            .collect()
    };
    let moves: Vec<f64> = (0..heard.len())
        .map(|n| f64::from(heard[n]) - f64::from(heard[n.max(1) - 1]))
        .collect();
    let mut count = Count::default();
    for (n, begin) in begins.iter().enumerate() {
        let own = changes(alone, *begin);
        let whole: f64 = own.iter().map(|x| x * x).sum();
        let due = *begin as f64 / speed;
        let before = n.checked_sub(1).map(|n| (begin - begins[n]) as f64 / speed);
        let after = begins.get(n + 1).map(|next| (next - begin) as f64 / speed);
        let (before, after) = (
            before.or(after).unwrap_or(0.0),
            after.or(before).unwrap_or(0.0),
        );
        let from = (due - before / 2.0).max(1.0) as usize;
        let to = ((due + after / 2.0) as usize).min(moves.len().saturating_sub(96));
        let fits: Vec<(usize, f64)> = (from..to)
            .map(|at| {
                let fit: f64 = own
                    .iter()
                    .zip(&moves[at..at + 96])
                    .map(|(a, b)| a * b)
                    .sum();
                (at, fit / whole)
            })
            .collect();
        let best = fits
            .iter()
            .copied()
            .fold((0, 0.0), |a, b| if b.1 > a.1 { b } else { a });
        count.hits += 1;
        if best.1 < 0.25 {
            count.missed += 1;
            continue;
        }
        let twice = fits
            .iter()
            .any(|(at, fit)| at.abs_diff(best.0) >= 96 && *fit >= 0.5);
        count.doubled += usize::from(twice);
        let ms = (best.0 as f64 - due).abs() * 1_000.0 / f64::from(RATE);
        count.furthest = count.furthest.max(ms);
        count.off += usize::from(ms > 5.0);
        count.softest = count.softest.min(20.0 * best.1.log10());
    }
    count
}

/// Makes a recording from the number that begins its noise.
type Make<'a> = &'a dyn Fn(u32) -> Vec<f32>;
/// Hits without anything under them, and the frames they begin on.
type Hits = (Vec<f32>, Vec<usize>);
/// A name, tones as [`clicks_every`] takes them, and the lowest thing in them in Hz.
type Tones<'a> = (&'a str, &'a [(f64, f64)], f64);

fn main() {
    println!(
        "Is every hit heard, once, and within 5 ms of its time? Two seconds of each recording, played once: five \
         recordings with other noise in each, added up."
    );
    println!(
        "{:<28} {:>5} {:>5} {:>7} {:>8} {:>13} {:>12} {:>11}",
        "recording",
        "speed",
        "hits",
        "missed",
        "doubled",
        "off by > 5 ms",
        "furthest, ms",
        "softest, dB"
    );
    let every = |apart: usize| {
        (apart..2 * RATE as usize - apart)
            .step_by(apart)
            .collect::<Vec<usize>>()
    };
    let two_seconds = 2 * RATE as usize;
    let recordings: [(&str, usize, Make); 6] = [
        ("clicks 40 ms apart", 1_920, &|seed| {
            clicks_every(seed, 1_920, two_seconds, &[])
        }),
        ("clicks 30 ms apart", 1_440, &|seed| {
            clicks_every(seed, 1_440, two_seconds, &[])
        }),
        ("snare roll, 50 ms apart", 2_400, &|seed| {
            strokes(seed, 2_400, 500.0, false)
        }),
        ("snare roll, 40 ms apart", 1_920, &|seed| {
            strokes(seed, 1_920, 400.0, false)
        }),
        ("hi-hats, 60 ms apart", 2_880, &|seed| {
            strokes(seed, 2_880, 250.0, true)
        }),
        ("drums over 55 Hz, 125 ms", HIT, &|seed| {
            recording(Kind::Drums, seed)
        }),
    ];
    for (name, apart, make) in recordings {
        for speed in [0.5, 0.7, 1.2, 1.5, 2.0] {
            let count = (1..=5)
                .map(|seed| heard_once(&make(seed), &every(apart), speed))
                .fold(Count::default(), Count::and);
            println!(
                "{name:<28} {speed:>5.2} {:>5} {:>7} {:>8} {:>13} {:>12.1} {:>11.1}",
                count.hits, count.missed, count.doubled, count.off, count.furthest, count.softest
            );
        }
    }
    println!();
    println!(
        "Clicks over tones, sped up. At each speed: the tone's quietest moment in dB, the softest click that is \
         kept in dB, clicks lost, clicks more than 5 ms from their time. Three seconds, one run."
    );
    println!(
        "{:<24} {:>6}   {:<24} {:<24} {:<24}",
        "tones, Hz", "clicks", "speed 1.2", "speed 1.5", "speed 2"
    );
    let tones: [Tones; 6] = [
        ("55", &[(55.0, 0.0)], 55.0),
        ("110", &[(110.0, 0.0)], 110.0),
        ("220", &[(220.0, 0.0)], 220.0),
        ("440", &[(440.0, 0.0)], 440.0),
        ("880", &[(880.0, 0.0)], 880.0),
        // A major chord as a piano is tuned. Its three tones meet about 55 times a second.
        (
            "220 + 277.18 + 329.63",
            &[(220.0, 0.0), (277.18, 0.2), (329.63, 0.4)],
            55.0,
        ),
    ];
    for (name, tones, lowest) in tones {
        for apart in [1_920usize, 2_880, 4_320] {
            print!("{name:<24} {:>3} ms  ", apart / 48);
            for speed in [1.2, 1.5, 2.0] {
                let (count, tone) = under_clicks(tones, lowest, apart, speed);
                let cell = format!(
                    "{tone:.1} {:.1} {} {}",
                    count.softest, count.missed, count.off
                );
                print!(" {cell:<24}");
            }
            println!();
        }
    }
    println!();
    println!(
        "Hits over a bass that holds. At each speed: hits lost, heard twice, more than 5 ms from their time, and \
         the furthest in ms. Two seconds each. The basses of a wave are added up: E1, C2, G2 and C2 + G2, and apart \
         from them C1 and C1 + G1, whose turn of 31 ms is longer than the 25 ms that the search looks back."
    );
    println!(
        "{:<22} {:<12} {:>5}   {:<18} {:<18} {:<18} {:<18}",
        "hits", "bass", "hits", "speed 0.5", "speed 0.7", "speed 1.2", "speed 1.5"
    );
    let (c1, e1, g1, c2, g2) = (32.703, 41.203, 48.999, 65.406, 97.999);
    let from_e1: [&[f64]; 4] = [&[e1], &[c2], &[g2], &[c2, g2]];
    let with_c1: [&[f64]; 2] = [&[c1], &[c1, g1]];
    let silence: [&[f64]; 1] = [&[]];
    let bar = |kind: Kind| -> Hits {
        let begins = (1..HITS - 1).map(|hit| hit * HIT).collect();
        (recording(kind, 1), begins)
    };
    let over: [(&str, Hits); 5] = [
        ("clicks 60 ms apart", {
            let begins = (2..two_seconds / 2_880 - 2)
                .map(|click| click * 2_880)
                .collect();
            (clicks_every(1, 2_880, two_seconds, &[]), begins)
        }),
        ("drums, 125 ms apart", bar(Kind::DrumsAlone)),
        ("kicks, 125 ms apart", bar(Kind::Kicks)),
        ("flams, 25 ms", flams(1, 1_200)),
        ("flams, 15 ms", flams(1, 720)),
    ];
    for (name, (alone, begins)) in &over {
        let basses: [(&str, Wave, &[&[f64]]); 7] = [
            ("none", Wave::Saw, &silence),
            ("saw", Wave::Saw, &from_e1),
            ("saw, C1", Wave::Saw, &with_c1),
            ("square", Wave::Square, &from_e1),
            ("square, C1", Wave::Square, &with_c1),
            ("pad", Wave::Pad, &from_e1),
            ("pad, C1", Wave::Pad, &with_c1),
        ];
        for (wave_name, wave, notes) in basses {
            let mut line = String::new();
            let mut hits = 0;
            for speed in [0.5, 0.7, 1.2, 1.5] {
                let mut count = Count::default();
                for notes in notes {
                    let under = bass(wave, notes, alone.len());
                    let side: Vec<f32> = alone
                        .iter()
                        .zip(&under)
                        .map(|(hit, under)| hit + under)
                        .collect();
                    count = count.and(found_by_itself(alone, begins, &once(&side, speed), speed));
                }
                hits = count.hits;
                let cell = format!(
                    "{} {} {} ({:.1})",
                    count.missed, count.doubled, count.off, count.furthest
                );
                line.push_str(&format!(" {cell:<18}"));
            }
            println!("{name:<22} {wave_name:<12} {hits:>5}  {line}");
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
        let side = recording(kind, 1);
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
