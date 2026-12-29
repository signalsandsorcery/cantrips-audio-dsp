//! Plays a recording slower or faster, and higher or lower, each without the other.
//!
//! [`Stretch`] reads a sound that is in memory and fills blocks of any size. The speed and the pitch can change while it
//! plays, a passage of the sound can repeat, and it can jump. Its memory is fixed when it is made, and nothing on the
//! audio thread allocates, locks or waits.
//!
//! ```
//! use cantrips::stretch::Stretch;
//!
//! let sound: Vec<f32> = (0..48_000).map(|n| (n as f32 * 0.05).sin()).collect();
//! let mut stretch = Stretch::new(48_000);
//! stretch.set_speed(0.5);
//! let (mut left, mut right) = (vec![0.0; 128], vec![0.0; 128]);
//! let mut frames = 0;
//! while stretch.process(&sound[..], &mut [&mut left[..], &mut right[..]]) == 128 {
//!     frames += 128;
//! }
//! // Half the speed, twice as long.
//! assert!((95_800..=96_000).contains(&frames));
//! ```
//!
//! # Method
//!
//! Waveform-similarity overlap-add, after W. Verhelst and M. Roelands, "An overlap-add technique based on waveform
//! similarity (WSOLA) for high quality time-scale modification of speech", ICASSP 1993.
//!
//! The output is made of short pieces of the sound, 35 ms long, that overlap by half. Each piece fades in as the one
//! before it fades out. A piece begins near the place that the speed asks for, and within 8 ms of it where the sound
//! looks most like what would have followed the piece before. So the two that overlap agree, and no pitch changes: the
//! samples themselves are only copied. Both channels are read from the same place, so the stereo picture stays.
//!
//! **An attack is heard once, whole and at its time.** Pieces that are laid by likeness alone can play a drum twice, or fade
//! across it. So the sound a little ahead is searched for attacks, and pieces are laid towards one. After silence it falls
//! on its exact time. Where something sounds before it, the piece that brings it begins within 4 ms of the exact place,
//! where it agrees best with what sounds, and the attack is that much early or late. While it is heard nothing is faded,
//! and no later piece goes back before it. Sped up, there is less room: an attack may then lie in the first quarter of
//! what fades out, or come in the last quarter of what fades in.
//!
//! **That needs room between the attacks.** A roll with hits closer than about 35 ms, or a saw or pad bass note as low
//! as C1 under the drums, is not slowed down evenly: the sound runs ahead, up to a third of a second at half speed,
//! and then stays ahead. No hit is missing. Sped up to twice the speed, a roll with a hit every 30 ms loses hits. The
//! limits below have the figures.
//!
//! What would have followed the piece that plays can reach past the next attack. Where it does, and no candidate
//! reaches that attack, only what lies before it is compared: the note that sounds says where the piece is laid, and
//! not the one that is to come.
//!
//! An attack is a place where the sound's change from frame to frame gets six times stronger, from the 10 ms before it
//! to the 2 ms after it, and three times stronger than the strongest 2 ms in the 25 ms before it. The second part is
//! for waves with an edge in every turn, such as a saw bass, and for tones that beat: what comes again within 25 ms is
//! the sound itself and no attack. Both rules and their numbers are this crate's own, found by measuring, and are not
//! from the paper.
//!
//! **Another pitch** is a second step. The pieces are laid so that the result lasts longer by as much as the pitch goes up,
//! and that result is then read faster by the same amount, with the sampler's windowed sinc between its samples. Upwards,
//! what would not fit below half the sample rate is filtered out first.
//!
//! At speed 1 and pitch 1 the output is the sound itself, bit for bit. Elsewhere the same calls give the same samples on every
//! platform: only `+`, `−`, `×`, `÷` and the square root are used.
//!
//! **The end of a loop is joined to its beginning.** In the last 10 ms of every round the 10 ms from before the loop fade in
//! while the round fades out, and the two gains add up to 1. So a passage may be cut anywhere, a round lasts exactly as long
//! as the passage, and a note on its first frame keeps the whole of its attack. A loop that begins with the sound has
//! silence before it, and its end fades out.
//!
//! # Limits
//!
//! - The speed goes from half to twice the sound's own, and the pitch an octave down and up. That is what the tests cover, and
//!   other values are clamped.
//! - A new speed is heard after at most two overlaps, 35 ms. A new pitch is heard at once, and until the next overlap it
//!   moves the speed with it.
//! - An attack with sound before it is up to 4 ms from its time, and more often near 4 than near nought: what sounds
//!   agrees best with going straight on. `examples/stretch_place.rs` measures it. An attack after silence is on its frame.
//! - An attack that is less than about 8 dB stronger than what sounds before it is not looked for, and can sound twice when
//!   it is slowed down.
//! - Attacks 40 ms apart and more, with silence or noise between them, are each played once and within 5 ms of their
//!   time from half the speed to 1.5 times the speed. One exception was counted: in a roll with a stroke every 40 ms
//!   one stroke in eleven is up to 7 ms off at 1.5 times the speed. `examples/stretch_place.rs` counts all of this, and
//!   what follows, in five recordings of each kind.
//! - Hits closer than a piece is long are not slowed down evenly. With an attack in every piece, the pieces go straight
//!   on, one after another, so that no attack is played twice: the sound then plays at nearly its own speed and runs
//!   ahead of its time, and it stays ahead, since going back would play attacks again. Of 325 clicks 30 ms apart none
//!   is missing and none is played a second time at half the speed, but every one is early, the furthest by 324 ms, and
//!   by 264 ms at 0.7 of the speed: the first clicks come every 35 ms where 60 were asked, until the sound is some 150
//!   ms of the recording ahead. Sped up, 30 ms is too close in another way: at 1.2 times the speed all are within 5 ms,
//!   at 1.5 times almost a third are 5 to 10 ms off, and at twice the speed 45 are missing and others are up to 153 ms
//!   from their time.
//! - Sped up, an attack may lie where a fade begins or ends, and is then quieter in its first frames: by up to 2 dB in
//!   the rolls that were measured at 1.2 and 1.5 times the speed and 3.3 dB at twice the speed, and for a click over a
//!   tone, 40 ms after the click before, by up to 4.5 dB at 1.5 times the speed and 5 dB at twice.
//! - At twice the speed attacks less than about 60 ms apart are too many for pieces of 35 ms: of 240 clicks 40 ms apart
//!   none is missing, and 75 are 5 to 11 ms from their time. In a roll with a stroke every 40 ms a quarter are up to 13
//!   ms off.
//! - Under E1 (41 Hz) a saw bass still takes hits from their time. Its edges are more than 25 ms apart, and so each is
//!   taken for an attack: a saw, or two saws through a low-pass. To the search that is a roll, and slowed down the
//!   sound runs ahead in the same way. Over a saw at C1, 33 Hz, 14 of 28 kicks are more than 5 ms from their time at
//!   half the speed, the furthest 329 ms early. None is missing, and of 58 clicks 3 are played a second time. Sped up,
//!   a tenth to a third of the hits are up to 17 ms off. Looking back further would mend it and break a roll with a
//!   stroke every 30 to 40 ms, which is the same thing to the search: a pulse 33 times a second. A square wave has two
//!   edges in a turn and is safe an octave lower. From E1 up, clicks, drums and kicks over a saw, a square and two saws
//!   through a low-pass are each played once and within 5 ms of their time from half the speed to 1.5 times the speed,
//!   and so are clicks over a chord of plain tones from 0.7 of the speed. Two of some 2,700 were not: one kick over a
//!   square was 5.2 ms off, and one click over two saws a fifth apart, C2 and G2, through a low-pass was 108 ms from
//!   its time at half the speed.
//! - A low note that sounds on does not keep its level. One turn of the low E of a bass, 41 Hz, is 24 ms long, and a
//!   piece's place is looked for within 16 ms: often no place there agrees, two pieces meet out of step, and for a
//!   moment the note is quieter. A saw at E1 dips by 1.2 to 3.6 dB, 7 to 50 times a second, from half the speed to
//!   1.5 times the speed, and a sine by 0.5 to 1.2 dB. No partial is lost: averaged over time the first three are
//!   0.1 to 1.2 dB down. At A1, 55 Hz, the dips are under 1 dB, and from C2, 65 Hz, up there are none.
//! - Before a new note the one that sounds can dip. Plucked saw notes, 750 ms apart, were measured from E1 to A2 at
//!   five speeds: in the 120 to 20 ms before the next note the level was 0.3 to 3 dB under the recording's for the
//!   middle one of sixteen notes and 0.5 to 9 dB for the worst. At A2 a dip lasts about 15 ms and lies 16 to 35 ms
//!   before the new note. It has two causes. What is compared to find a piece's place reaches 35 ms ahead: a new
//!   note in there is louder than the one that sounds and says alone where the piece is laid, and the note that
//!   sounds meets itself out of step. That is mended only where no candidate reaches the new note, which happens
//!   when the sound is slowed down: at 0.5 and 0.75 times the speed notes at A2 stay within 0.6 dB. At 0.9 times
//!   the speed and faster the worst note at A2 still dips by 7 to 9 dB. And a piece towards an attack is laid
//!   within 4 ms of the exact place: under about 125 Hz that is less than one turn of the note, and there may be
//!   no place that agrees.
//!   `examples/stretch_run_up.rs` and `examples/stretch_bass.rs` measure it.
//! - A flam keeps its own gap. Two strokes 15 or 25 ms apart are closer than a piece is long: slowed down, they stay as
//!   far apart as they are in the recording, and the pair as a whole is at its time. Many will want exactly that; who
//!   wants the gap stretched too does not get it: at half the speed the second stroke comes early by the gap, and by up
//!   to 4 ms more. None is missing and none is played a second time, over a saw, over a square and over nothing.
//! - How the hits above are counted: `tests/stretch_hits` reads where the samples of each hit went, for the tests and
//!   for `examples/stretch_place.rs`. A hit is its first 5 ms. It is missing if no place of the output has a quarter of
//!   it, played a second time if two places 2 ms and more apart have half of it each, and early or late by where the
//!   most of it is. That says where the samples went, not what an ear makes of them. Every count of hits here is
//!   of a recording on one side.
//! - The stretch is not indifferent to level. It has two fixed levels: under one a piece is silent, and under the
//!   other, about -60 dB, a change is too faint to be an attack. A recording with changes near the second one, the tail
//!   of a drum or a tone of 55 Hz, can be laid differently when it is 6 dB louder, as it is to the stretch when it is
//!   on both sides and not on one. In the tables of `examples/stretch_place.rs` that happens in about one run in
//!   twenty, and those runs are marked there.
//! - A hit less than 25 ms after another one is an attack only if it is three times as strong, about 5 dB.
//! - A chord under hits is laid by likeness alone, and no place fits three tones at once: for a moment the chord of
//!   plain tones at 220, 277 and 330 Hz is up to 5 dB quieter, sped up.
//! - A noise that dies away fast, such as a closed hi-hat, has a tail that gets louder again for a moment when it is slowed
//!   down: a piece reads a louder part of the tail a second time. In the test at half the speed that is more than 20 dB
//!   under the stroke.
//! - A tone below about 60 Hz has a period that is longer than the search is wide. Then the pieces do not always agree, and
//!   the level of such a tone can move.
//! - Where the speed changes and a loop ends, a tone above 200 Hz gets at most 1 % steeper than it is, and one of 110 Hz up
//!   to 4 %. Nothing clicks, but a low tone can waver there.
//! - The last 35 ms of a sound that is cut off in the middle of a tone have nothing after them to compare with. There the tone
//!   can slip.
//! - The search for the best place takes a fixed amount of work for each frame, about 1,600 multiplications at
//!   48,000 Hz. At its own pitch a stereo sound at 48,000 Hz takes about 1 % of one core of a laptop, and an octave up 3 %.
//!   The block in which a piece begins takes a tenth of a millisecond more than the others.

use alloc::vec;
use alloc::vec::Vec;

use crate::join::{Join, smooth};
use crate::math::{ceil, floor, round, sqrt};
use crate::sampler::Source;
use crate::sampler::kernel::{EDGE, H1, PHASES, TAPS};

/// The slowest speed: twice as long.
pub const MIN_SPEED: f64 = 0.5;
/// The fastest speed: half as long.
pub const MAX_SPEED: f64 = 2.0;
/// The lowest pitch: an octave down.
pub const MIN_PITCH: f64 = 0.5;
/// The highest pitch: an octave up.
pub const MAX_PITCH: f64 = 2.0;

/// The length of a piece, in seconds. Half of it overlaps with the piece before.
const PIECE_SECONDS: f64 = 0.035;
/// How far from its place a piece may begin, in seconds.
const REACH_SECONDS: f64 = 0.008;
/// An attack is a place where the sound gets this many times stronger, from the 10 ms before it to the 2 ms after it, and
/// nowhere within 10 ms by more. Strong means: its change from frame to frame, which finds a stick over a bass.
const ATTACK: f64 = 6.0;
const BEFORE_SECONDS: f64 = 0.010;
const AFTER_SECONDS: f64 = 0.002;
/// And its 2 ms are this many times stronger than the strongest 2 ms in the 25 ms before it. A saw wave has an edge in
/// every turn, and below 100 Hz the 10 ms before an edge hold no other: by the first rule alone each turn of a bass note
/// is an attack. Two tones that beat rise in the same way. What comes again and again within 25 ms is the sound itself.
const STRONGER: f64 = 3.0;
const FAR_SECONDS: f64 = 0.025;
/// Weaker than this a change is not looked at, as a mean square.
const FAINT: f64 = 1e-6;
/// Frames before and after a place that are read for one frame at another pitch: the kernel's half, twice as wide when the
/// pitch is an octave up.
const AROUND: usize = TAPS;
/// Frames that are stretched and wait to be read at another pitch.
const TAPE: usize = 2 * AROUND + 512;
/// Below this mean square there is nothing to compare.
const SILENCE: f64 = 1e-10;
/// A frame of the tape in units of its parts.
const ONE: u64 = 1 << 32;
/// Products that are summed side by side.
const LANES: usize = 8;

/// The places of a sound in the order in which they are heard: straight on, or round and round between two frames.
///
/// A place past the end of the loop stands for one inside it, so a piece can be read across the end as if the sound were
/// written out again and again.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Path {
    repeat: Option<(usize, usize)>,
    /// Frames before the end of the loop in which its beginning comes in.
    join: Join,
}

/// What is heard at a place: a frame of the sound, and near the end of a loop a second one with its gain.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Tap {
    frame: i64,
    comes: Option<(i64, f32)>,
}

impl Path {
    fn frame(self, place: i64) -> i64 {
        match self.repeat {
            Some((from, to)) if place >= to as i64 => {
                let (from, to) = (from as i64, to as i64);
                from + (place - from).rem_euclid(to - from)
            }
            _ => place,
        }
    }

    fn tap(self, place: i64) -> Tap {
        let frame = self.frame(place);
        let comes = self.repeat.and_then(|(from, to)| {
            let long = (to - from) as i64;
            let join = self.join.within(to - from);
            let before = to as i64 - frame;
            // Before the loop there may be a sound that has not come to it yet, and that is never joined.
            (1..=join.frames() as i64)
                .contains(&before)
                .then(|| (frame - long, join.gain(before)))
        });
        Tap { frame, comes }
    }

    /// One side of what is heard at a place. Outside the sound there is silence.
    fn sample(self, side: &[f32], place: i64) -> f32 {
        let at = |frame: i64| {
            let frame = usize::try_from(frame).ok();
            clean(frame.and_then(|at| side.get(at)).copied().unwrap_or(0.0))
        };
        let tap = self.tap(place);
        let x = at(tap.frame);
        match tap.comes {
            Some((frame, gain)) => x + gain * (at(frame) - x),
            None => x,
        }
    }

    /// The same as [`Path::frame`], for a place between two frames.
    fn real(self, place: f64) -> f64 {
        self.frame(floor(place) as i64) as f64 + (place - floor(place))
    }
}

/// The part of the sound that plays now, in the order in which it is heard.
#[derive(Clone, Copy, Debug)]
struct Leg {
    path: Path,
    /// The place where its overlap began, and the speed in it.
    place: f64,
    pace: f64,
}

impl Leg {
    fn after(self, frames: f64) -> f64 {
        self.path.real(self.place + frames * self.pace)
    }
}

/// The search for the place where the next piece begins. It goes on a little with every frame that is played, so that no
/// block has to wait for all of it.
struct Search {
    /// What would follow the piece that plays, both channels as one.
    wanted: Vec<f32>,
    /// The sound around the place that the speed asks for.
    around: Vec<f32>,
    /// Room for the other side while two are read as one.
    side: Vec<f32>,
    /// How many frames of them are compared: all, or those before an attack that is to come.
    compared: usize,
    /// The place of the first candidate, and how many there are.
    first: i64,
    count: usize,
    /// Candidates compared so far, and the energy of the one that is next.
    done: usize,
    energy: f64,
    /// The best so far, and how well it fits.
    best: i64,
    fit: f64,
}

impl Search {
    /// Compare up to candidate `until`.
    fn go_on(&mut self, until: usize) {
        let length = self.compared;
        while self.done < until.min(self.count) {
            let at = self.done;
            let heard = &self.around[at..at + length];
            if self.energy > SILENCE * length as f64 {
                let fit =
                    f64::from(sum_of_products(&self.wanted[..length], heard)) / sqrt(self.energy);
                if fit > self.fit {
                    (self.fit, self.best) = (fit, self.first + at as i64);
                }
            }
            // The next candidate begins one frame later: one frame leaves, one comes.
            let (leaves, comes) = (self.around[at], self.around[at + length]);
            let square = |x: f32| f64::from(x) * f64::from(x);
            self.energy = (self.energy - square(leaves) + square(comes)).max(0.0);
            self.done += 1;
        }
    }
}

fn sum_of_products(a: &[f32], b: &[f32]) -> f32 {
    let mut lanes = [0.0f32; LANES];
    let (a, rest_a) = a.as_chunks::<LANES>();
    let (b, rest_b) = b.as_chunks::<LANES>();
    for (a, b) in a.iter().zip(b) {
        for n in 0..LANES {
            lanes[n] += a[n] * b[n];
        }
    }
    let rest: f32 = rest_a.iter().zip(rest_b).map(|(a, b)| a * b).sum();
    lanes.iter().sum::<f32>() + rest
}

/// A sample that can be calculated with.
fn clean(x: f32) -> f32 {
    if x.is_finite() { x } else { 0.0 }
}

/// Finds the attacks in a part of the sound. It looks at the sound alone and remembers nothing, so an attack is always found
/// at the same frame.
struct Attacks {
    before: usize,
    after: usize,
    far: usize,
    /// The strength of the changes, added up from the first one looked at. Whole numbers, so that a sum does not depend on
    /// where it was begun.
    sums: Vec<u64>,
    /// How many times stronger the sound gets at each place.
    rises: Vec<f32>,
}

impl Attacks {
    /// How many sums a search of `count` places needs: the changes from 25 ms before the first rise to 2 ms after the
    /// last, and nought before them.
    fn sums_for(&self, count: usize) -> usize {
        count + 2 * self.before + self.far + self.after + 1
    }

    fn new(rate: f64, most: usize) -> Attacks {
        let before = round(BEFORE_SECONDS * rate) as usize;
        let after = round(AFTER_SECONDS * rate) as usize;
        let far = (round(FAR_SECONDS * rate) as usize).max(before);
        let mut attacks = Attacks {
            before,
            after,
            far,
            sums: Vec::new(),
            rises: vec![0.0; most + 2 * before],
        };
        attacks.sums = vec![0; attacks.sums_for(most)];
        attacks
    }

    /// Looks at the places from `from` up to, but not including, `to`, and calls `found` with each attack in turn.
    fn find<S: Source + ?Sized>(
        &mut self,
        sound: &S,
        path: Path,
        (from, to): (i64, i64),
        mut found: impl FnMut(i64),
    ) {
        let (before, after, far) = (self.before, self.after, self.far);
        let count = ((to - from).max(0) as usize).min(self.rises.len() - 2 * before);
        let first = from - (before + far) as i64;
        // Changes, as squares of whole numbers.
        let needed = self.sums_for(count);
        let sums = &mut self.sums[..needed];
        let sides = [sound.channel(0), sound.channel(1).or(sound.channel(0))];
        let mut sum = 0u64;
        sums[0] = 0;
        if path.repeat.is_none()
            && let (Some(c0), Some(c1)) = (sides[0], sides[1])
            && first >= 1
            && let start = (first - 1) as usize
            && let end = start + needed
            && end <= c0.len()
            && end <= c1.len()
        {
            let s0 = &c0[start..end];
            let s1 = &c1[start..end];
            let mut last = [clean(s0[0]), clean(s1[0])];
            for ((out, &x0), &x1) in sums[1..].iter_mut().zip(&s0[1..]).zip(&s1[1..]) {
                let n0 = clean(x0);
                let n1 = clean(x1);
                let d0 = (f64::from(n0 - last[0]) * 65_536.0).clamp(-1e6, 1e6) as i64;
                let d1 = (f64::from(n1 - last[1]) * 65_536.0).clamp(-1e6, 1e6) as i64;
                sum += (d0 * d0) as u64 + (d1 * d1) as u64;
                last = [n0, n1];
                *out = sum;
            }
        } else {
            let at = |place: i64| sides.map(|side| path.sample(side.unwrap_or_default(), place));
            let mut last = at(first - 1);
            for (n, out) in sums[1..].iter_mut().enumerate() {
                let now = at(first + n as i64);
                for (last, now) in last.iter_mut().zip(now) {
                    let change = (f64::from(now - *last) * 65_536.0).clamp(-1e6, 1e6) as i64;
                    sum += (change * change) as u64;
                    *last = now;
                }
                *out = sum;
            }
        }
        // rises[n] belongs to the place `first + far + n`.
        let faint = FAINT * 2.0 * 65_536.0 * 65_536.0;
        let step = (after / 4).max(1);
        let rises = &mut self.rises[..count + 2 * before];
        for (n, rise) in rises.iter_mut().enumerate() {
            let here = n + far;
            let mean = |from: usize, to: usize| (sums[to] - sums[from]) as f64 / (to - from) as f64;
            let (old, new) = (mean(here - before, here), mean(here, here + after));
            if new <= faint {
                *rise = 0.0;
                continue;
            }
            let mut old = old;
            if new >= ATTACK * old {
                // Only then is the strongest stretch before it looked for, a quarter of its length apart.
                let (mut most, mut at) = (0, here - far);
                while at + after <= here {
                    most = most.max(sums[at + after] - sums[at]);
                    at += step;
                }
                old = old.max(most as f64 / after as f64 * (STRONGER / ATTACK));
            }
            *rise = (new / (old + 0.1 * faint)) as f32;
        }
        for n in before..before + count {
            let rise = rises[n];
            if f64::from(rise) < ATTACK || rise <= rises[n - 1] || rise < rises[n + 1] {
                continue;
            }
            // Of two that are equal, the first is the attack.
            let (left, right) = (&rises[n - before..n], &rises[n..n + before]);
            if left.iter().all(|other| *other < rise) && right.iter().all(|other| *other <= rise) {
                found(from + (n - before) as i64);
            }
        }
    }
}

/// `sinc` under its window at a pre-scaled half-wing coordinate `u_scaled = distance * PHASES >= 0`.
#[inline(always)]
fn kernel_scaled(u_scaled: f64) -> f32 {
    let idx = u_scaled as usize;
    if idx >= EDGE {
        return 0.0;
    }
    let part = (u_scaled - idx as f64) as f32;
    H1[idx] + part * (H1[idx + 1] - H1[idx])
}

/// Plays a sound at a speed from [`MIN_SPEED`] to [`MAX_SPEED`] and at a pitch from [`MIN_PITCH`] to [`MAX_PITCH`].
///
/// It keeps places in the sound and no samples of its own beyond the piece that plays, so give every call of
/// [`process`](Stretch::process) the same sound. After a change to another sound call [`seek`](Stretch::seek).
///
/// The sound is read frame by frame: its own sample rate is not looked at, and [`Stretch::new`] should get that rate.
pub struct Stretch {
    /// Half a piece, and how far a piece may be from its place.
    half: usize,
    reach: usize,
    /// How far the new piece has come in, from 0 to 1.
    rise: Vec<f32>,
    /// For each side, the end of the old piece and the beginning of the new one.
    old: [Vec<f32>; 2],
    new: [Vec<f32>; 2],
    search: Search,
    attacks: Attacks,
    path: Path,
    /// The loop from the next piece on.
    new_path: Option<Path>,
    speed: f64,
    pitch: f64,
    /// The place that the speed asks for where the present overlap began, and the speed in it: frames of the sound for one
    /// that is stretched.
    place: f64,
    pace: f64,
    /// The overlap before this one. What is heard can still be in it.
    before: Leg,
    /// Where the piece that comes in was read.
    piece: i64,
    /// Frames of the present overlap that have been played. `half` when it is over.
    played: usize,
    /// The next piece begins here, whatever would fit best.
    jump: Option<usize>,
    /// Whether anything has been played since it was made or came to the end.
    sounding: bool,
    /// What is stretched, for each side, and waits to be read at the pitch. `made` frames of it are there.
    tape: [Vec<f32>; 2],
    made: usize,
    /// Where it is read next: a frame of it, and a part of a frame in units of 2^-32.
    at: usize,
    part: u64,
}

impl Stretch {
    /// Makes room for everything it will need. The rate is clamped to 4,000 to 768,000 Hz.
    pub fn new(sample_rate: u32) -> Stretch {
        let clamped = sample_rate.clamp(crate::MIN_RATE, crate::MAX_RATE);
        let rate = f64::from(clamped);
        let half = round(PIECE_SECONDS * rate / 2.0) as usize;
        let reach = round(REACH_SECONDS * rate) as usize;
        let room = |frames: usize| vec![0.0f32; frames];
        let path = Path {
            repeat: None,
            join: Join::new(clamped),
        };
        Stretch {
            half,
            reach,
            rise: (0..half).map(|n| smooth(n as f32 / half as f32)).collect(),
            old: [room(half), room(half)],
            new: [room(half), room(half)],
            search: Search {
                wanted: room(2 * half),
                around: room(2 * half + 2 * reach + 1),
                side: room(2 * half + 2 * reach + 1),
                compared: 2 * half,
                first: 0,
                count: 0,
                done: 0,
                energy: 0.0,
                best: 0,
                fit: 0.0,
            },
            attacks: Attacks::new(rate, 10 * half + 6 * reach),
            path,
            new_path: None,
            speed: 1.0,
            pitch: 1.0,
            place: 0.0,
            pace: 1.0,
            before: Leg {
                path,
                place: 0.0,
                pace: 1.0,
            },
            piece: 0,
            played: half,
            jump: Some(0),
            sounding: false,
            tape: [room(TAPE), room(TAPE)],
            made: 0,
            at: 0,
            part: 0,
        }
    }

    /// Changes the speed. 1 is the sound's own. It holds from the next overlap on, within 35 ms, and is clamped to
    /// [`MIN_SPEED`]..=[`MAX_SPEED`]. NaN changes nothing.
    pub fn set_speed(&mut self, speed: f64) {
        if !speed.is_nan() {
            self.speed = speed.clamp(MIN_SPEED, MAX_SPEED);
        }
    }

    /// The speed set last.
    pub fn speed(&self) -> f64 {
        self.speed
    }

    /// Changes the pitch, without the speed: 2 is an octave up, and `2^(n / 12)` is `n` semitones. 1 is the sound's own. It is
    /// heard at once, and is clamped to [`MIN_PITCH`]..=[`MAX_PITCH`]. NaN changes nothing.
    pub fn set_pitch(&mut self, pitch: f64) {
        if !pitch.is_nan() {
            self.pitch = pitch.clamp(MIN_PITCH, MAX_PITCH);
        }
    }

    /// The pitch set last.
    pub fn pitch(&self) -> f64 {
        self.pitch
    }

    /// Goes to a frame of the sound. What plays fades out as the new place fades in, over half a piece: 17.5 ms. The
    /// first call before anything has played needs no fade.
    pub fn seek(&mut self, frame: usize) {
        self.jump = Some(frame);
    }

    /// Begins at a frame as if nothing had played before: no fade, and no memory of what was heard. For a player that
    /// stands still, or that has been given another sound. In the middle of a sound that plays it can click.
    pub fn start_at(&mut self, frame: usize) {
        self.end(frame);
        self.empty_tape();
    }

    /// Repeats the frames from the first up to, but not including, the second. `None` ends it, and so does a pair that is
    /// empty or the wrong way round.
    ///
    /// In the last 10 ms of every round the 10 ms from before the loop fade in, so the seam makes no click wherever it is, and
    /// a round lasts as long as the passage at any speed. A new loop holds from the next overlap on. If the place that is
    /// heard is past its end, it goes on inside the loop, over a fade.
    pub fn set_loop(&mut self, repeat: Option<(usize, usize)>) {
        let repeat = repeat.filter(|(from, to)| from < to && *to <= i64::MAX as usize / 4);
        self.new_path = Some(Path {
            repeat,
            ..self.path
        });
    }

    /// The frame of the sound that is heard next, with its part. At the end it is the sound's length.
    pub fn position(&self) -> f64 {
        if let Some(frame) = self.jump {
            return frame as f64;
        }
        // The stretched frames that are made and not yet heard.
        let waits = (self.made - self.at) as f64 - self.part as f64 / ONE as f64;
        let now = Leg {
            path: self.path,
            place: self.place,
            pace: self.pace,
        };
        match self.played as f64 - waits {
            // What waits is less than an overlap, so it is in this one or in the one before.
            frames if frames < 0.0 => self.before.after(self.half as f64 + frames),
            frames => now.after(frames),
        }
    }

    /// Fills the buffers, one for each side, and returns how many frames were filled before the sound ended. The rest is
    /// silent. All buffers should have the same length: the shortest counts, and the others are silent after it.
    ///
    /// Of a sound with more than two channels, the first two are played. A sound with one channel goes to both sides, and
    /// a single buffer gets the first channel.
    pub fn process<S: Source + ?Sized>(&mut self, sound: &S, outs: &mut [&mut [f32]]) -> usize {
        let frames = outs.iter().map(|out| out.len()).min().unwrap_or(0);
        let step = (self.pitch * ONE as f64) as u64;
        let mut filled = 0;
        while filled < frames {
            // As much as fits on the tape, and no more than is needed: so blocks of any size give the same samples.
            let room = ((TAPE - AROUND - 1 - self.at) as u64 * ONE - self.part) / step;
            let count = (frames - filled).min(room as usize).max(1);
            let last = self.at + ((self.part + (count as u64 - 1) * step) / ONE) as usize;
            self.make(sound, last + AROUND + 1);
            let mut done = 0;
            while done < count && self.at < self.made {
                let heard = self.heard();
                for (side, out) in outs.iter_mut().enumerate() {
                    out[filled + done] = heard[side.min(1)];
                }
                self.part += step;
                self.at += (self.part / ONE) as usize;
                self.part %= ONE;
                done += 1;
            }
            filled += done;
            if done < count {
                // The sound is over, and nothing of it is left. What comes after it begins anew.
                self.empty_tape();
                break;
            }
            self.move_tape();
        }
        for out in outs {
            out[filled..].fill(0.0);
        }
        filled
    }

    /// The next frame, both sides: the tape at the place where it is read.
    #[inline]
    fn heard(&self) -> [f32; 2] {
        let [left, right] = &self.tape;
        if self.pitch == 1.0 && self.part == 0 {
            return [left[self.at], right[self.at]];
        }
        // Upwards the kernel is wider by as much. That is the filter.
        let wide = self.pitch.max(1.0);
        let scaled_step = (PHASES as f64) / wide;
        let reach = (TAPS / 2) as f64 * wide;
        let part = self.part as f64 / ONE as f64;
        let from = self.at.saturating_sub((reach - part) as usize);
        let to = (self.at + 1 + (reach + part) as usize).min(self.made);
        let mid = (self.at + 1).clamp(from, to);
        let len = to - from;
        let left_len = mid - from;
        let mut gains = [0.0f32; 2 * AROUND + 4];
        let mut u_left = ((self.at as f64 + part) - from as f64) * scaled_step;
        for g in &mut gains[..left_len] {
            *g = kernel_scaled(u_left.max(0.0));
            u_left -= scaled_step;
        }
        let mut u_right = (mid as f64 - (self.at as f64 + part)) * scaled_step;
        for g in &mut gains[left_len..len] {
            *g = kernel_scaled(u_right.max(0.0));
            u_right += scaled_step;
        }
        let mut sl = [0.0f32; 4];
        let mut sr = [0.0f32; 4];
        let (gc, gr) = gains[..len].as_chunks::<4>();
        let (lc, lr) = left[from..to].as_chunks::<4>();
        let (rc, rr) = right[from..to].as_chunks::<4>();
        for ((g, l), r) in gc.iter().zip(lc.iter()).zip(rc.iter()) {
            sl[0] += g[0] * l[0];
            sr[0] += g[0] * r[0];
            sl[1] += g[1] * l[1];
            sr[1] += g[1] * r[1];
            sl[2] += g[2] * l[2];
            sr[2] += g[2] * r[2];
            sl[3] += g[3] * l[3];
            sr[3] += g[3] * r[3];
        }
        let mut sum_l = (sl[0] + sl[1]) + (sl[2] + sl[3]);
        let mut sum_r = (sr[0] + sr[1]) + (sr[2] + sr[3]);
        for ((&g, &l), &r) in gr.iter().zip(lr.iter()).zip(rr.iter()) {
            sum_l += g * l;
            sum_r += g * r;
        }
        let w = wide as f32;
        [sum_l / w, sum_r / w]
    }

    /// Stretches until `until` frames are on the tape, or the sound is over.
    fn make<S: Source + ?Sized>(&mut self, sound: &S, until: usize) {
        if until <= self.made {
            return;
        }
        let mut tape = core::mem::take(&mut self.tape);
        let [left, right] = &mut tape;
        let to = self.made..until;
        self.made += self.stretch(sound, [&mut left[to.clone()], &mut right[to]]);
        self.tape = tape;
    }

    /// Forgets what has been read, but for what the kernel still needs.
    fn move_tape(&mut self) {
        let gone = self.at.saturating_sub(AROUND);
        // Moving costs something, so not for every small block.
        if self.at + 1 + AROUND >= TAPE - 1 - TAPE / 4 {
            for side in &mut self.tape {
                side.copy_within(gone..self.made, 0);
            }
            self.at -= gone;
            self.made -= gone;
        }
    }

    fn empty_tape(&mut self) {
        (self.made, self.at, self.part) = (0, 0, 0);
    }

    /// The sound at the present speed and at its own pitch, bent by as much as the pitch will undo. Returns how many frames
    /// there were before it ended.
    fn stretch<S: Source + ?Sized>(&mut self, sound: &S, mut outs: [&mut [f32]; 2]) -> usize {
        let frames = outs[0].len();
        let mut filled = 0;
        while filled < frames {
            if (self.played == self.half || (self.jump.is_some() && !self.sounding))
                && !self.next_piece(sound)
            {
                break;
            }
            let left = self.until_the_end(sound.frames());
            let count = (frames - filled).min(self.half - self.played).min(left);
            if count == 0 {
                self.end(sound.frames());
                break;
            }
            let from = self.played;
            for (side, out) in outs.iter_mut().enumerate() {
                let out = &mut out[filled..filled + count];
                let (old, new) = (&self.old[side], &self.new[side]);
                for (n, x) in out.iter_mut().enumerate() {
                    let n = from + n;
                    // Written like this it is the old sample exactly where the two are equal.
                    *x = old[n] + self.rise[n] * (new[n] - old[n]);
                }
            }
            self.played += count;
            filled += count;
            // As much of the search as of the overlap.
            self.search
                .go_on((self.search.count * self.played).div_ceil(self.half));
        }
        filled
    }

    /// Frames that can be played in this overlap before the sound ends.
    fn until_the_end(&self, length: usize) -> usize {
        if self.path.repeat.is_some_and(|(_, to)| to <= length) {
            return usize::MAX;
        }
        let left = length as f64 - self.place;
        (ceil(left / self.pace).max(0.0) as usize).saturating_sub(self.played)
    }

    /// The sound is over. It stays at its end: a loop or a jump can take it back.
    fn end(&mut self, length: usize) {
        self.jump = Some(length);
        self.played = self.half;
        self.sounding = false;
    }

    /// Takes the next piece: where it begins, and its samples up to the middle. False if the sound is over.
    fn next_piece<S: Source + ?Sized>(&mut self, sound: &S) -> bool {
        let length = sound.frames();
        // Where the piece that plays goes on, along the path that it was read from.
        let (old_path, follows) = (self.path, self.piece + self.half as i64);
        self.path = self.new_path.take().unwrap_or(self.path);
        // A loop that reaches past the end of the sound ends with it.
        if let Some((from, to)) = self.path.repeat
            && to > length
        {
            self.path.repeat = (from < length).then_some((from, length));
        }
        self.before = Leg {
            path: old_path,
            place: self.place,
            pace: self.pace,
        };
        match self.jump.take() {
            Some(frame) => {
                self.place = frame as f64;
                self.piece = frame as i64;
            }
            None => {
                self.place += self.half as f64 * self.pace;
                self.piece = self.best(sound, old_path, follows);
                self.lap();
            }
        }
        if self.path.repeat.is_none() && self.place >= length as f64 {
            self.end(length);
            return false;
        }
        self.pace = self.speed / self.pitch;
        self.played = 0;
        for side in 0..2 {
            read(sound, side, self.path, self.piece, &mut self.new[side]);
            if self.sounding {
                read(sound, side, old_path, follows, &mut self.old[side]);
            } else {
                // Nothing to fade from: the sound begins with its first sample as it is.
                self.old[side].copy_from_slice(&self.new[side]);
            }
        }
        self.sounding = true;
        let next = self.place + self.half as f64 * self.pace;
        let follows = self.piece + self.half as i64;
        self.prepare(sound, next, self.path, follows, follows);
        true
    }

    /// Where the next piece begins: the best place that was found. The piece that plays goes on at `follows` along
    /// `old_path`.
    fn best<S: Source + ?Sized>(&mut self, sound: &S, old_path: Path, follows: i64) -> i64 {
        let mut same = follows;
        let mut unbroken = true;
        if self.path != old_path {
            // Count from the real frame, which means the same on both paths.
            let real = old_path.real(self.place);
            same += round(real - self.place) as i64;
            self.place = real;
            unbroken = (0..2 * self.half as i64)
                .all(|n| self.path.tap(same + n) == old_path.tap(follows + n));
            self.prepare(sound, real, old_path, follows, same);
        }
        // At the sound's own speed the piece that follows is the best there is, and no search can beat it.
        let off = (same - round(self.place) as i64).unsigned_abs() as usize;
        if self.pace == 1.0 && unbroken && off <= self.reach {
            return same;
        }
        self.search.go_on(self.search.count);
        self.search.best
    }

    /// Keeps the numbers small while a loop goes round: as soon as everything that can be read lies past its end, count
    /// from its beginning again.
    fn lap(&mut self) {
        let Some((from, to)) = self.path.repeat else {
            return;
        };
        let lowest = self.piece.min(self.place as i64 - self.reach as i64);
        let long = (to - from) as i64;
        let laps = (lowest - from as i64).div_euclid(long);
        if lowest >= to as i64 && laps > 0 {
            self.piece -= laps * long;
            self.place -= (laps * long) as f64;
        }
    }

    /// Says where the next piece may begin, and reads what the search will compare: the sound around `place`, and what goes
    /// on at `follows` along `old_path`. On the present path that is `same`.
    fn prepare<S: Source + ?Sized>(
        &mut self,
        sound: &S,
        place: f64,
        old_path: Path,
        follows: i64,
        same: i64,
    ) {
        let (half, reach) = (self.half as i64, self.reach as i64);
        let wanted = round(place) as i64;
        let settled = self.attacks.after as i64;
        // An attack is heard once, whole, and at its time. For that, pieces have to be laid towards it before the one that
        // plays would come to it, and early enough to have faded in.
        let ahead = wanted + (2.0 * half as f64 * self.pace.max(1.0)) as i64 + reach;
        let (mut heard, mut now) = (None, false);
        // Slowed down, a piece towards an attack begins before the place that the speed asks for, by more the further
        // ahead the attack is. An attack that was heard may lie there, so the search for attacks reaches back as far.
        let back = ((ahead - wanted) as f64 * (1.0 / self.pace - 1.0)).max(0.0) as i64;
        // And as far ahead as what is compared reaches: see `ends` below.
        let look = (
            (wanted - reach - 2 * settled - back).min(same - settled),
            ahead.max(same + 2 * half),
        );
        // Sped up, there is less room between attacks than a whole fade on each side of a cut takes: with attacks 40 ms
        // apart the pieces fell behind their place, and the sound was slower than asked. So an attack may then lie in
        // the first quarter of what fades out, or come in the last quarter of what fades in.
        //
        // Both are measured, not derived: `examples/stretch_place.rs` prints the tables they were chosen by. At the
        // front: of 66 clicks 30 ms apart at 1.5 times the speed, 21 are more than 5 ms off with a quarter of the
        // fade, as many with a third, 30 with a tenth of it or with none, and 12 with half of it. With half the hits
        // were quieter when this was chosen; that has not been counted again. At the back there is no flat stretch:
        // more than a quarter puts more attacks on their time and takes more of their level.
        let (early, late) = match self.pace > 1.0 {
            true => (half / 4, half - half / 4),
            false => (0, half),
        };
        // The last attack that was heard lies in what fades out, and is let go by.
        let mut eased = false;
        // The first attack past the frames that fade out.
        let mut ends = None;
        self.attacks.find(sound, self.path, look, |attack| {
            if attack < same - settled + early {
                heard = Some(attack);
                eased = attack >= same - settled;
            } else if attack < same + half {
                now = true;
            } else {
                ends = ends.or(Some(attack));
            }
        });
        // A piece is laid towards it if it is near enough. Further off it is only where the comparison may end.
        let next = ends.filter(|attack| *attack < ahead);
        // Where a piece has to begin for the next attack to fall on its exact time.
        let mut exact = None;
        let (first, count) = if now {
            // It is in the frames that would fade out: go straight on.
            (same, 1)
        } else {
            // Nothing that was heard as an attack comes again.
            let least = heard.map_or(0, |attack| attack + settled).max(0);
            let (from, count) = match next {
                Some(attack) => {
                    let left = ((attack as f64 - place) / self.pace).max(late as f64);
                    let from = attack - round(left) as i64;
                    exact = Some(from.max(least));
                    match (from - same).abs() <= reach / 2 {
                        true => (same, 1),
                        false => (from - reach / 2, reach + 1),
                    }
                }
                None => (wanted - reach, 2 * reach + 1),
            };
            // Beginning later, the search still ends where it would have: a piece is never further ahead of its
            // place than the search is wide. Else, slowed down, it could go straight on, and on, at the sound's own
            // speed, while its place falls behind.
            let first = from.max(least);
            let count = (count - (first - from)).max(1);
            // An attack that is let go by in what fades out leaves the next piece fewer places to begin at. With too
            // few of them none fits a tone that sounds on, and the tone falls into a hole where the two are joined.
            // Then the pieces go straight on instead, as they do when slowed down.
            if eased && count <= reach / 2 {
                exact = None;
                (same, 1)
            } else {
                (first, count)
            }
        };
        let search = &mut self.search;
        search.first = first;
        search.count = count as usize;
        search.done = 0;
        search.best = wanted.clamp(first, first + count - 1);
        search.fit = f64::NEG_INFINITY;
        both(
            sound,
            old_path,
            follows,
            &mut search.wanted,
            &mut search.side,
        );
        // Only what lies before the next attack is compared, in what would have followed and in every candidate. Past
        // it the new note sounds, mostly louder than the one that is heard now. Compared too, it alone would say where
        // the piece is laid, and the note that is heard would meet itself out of step and drop for a moment.
        let whole = search.wanted.len() as i64;
        let long = match ends {
            // Only where no candidate reaches the attack: a candidate that has it too is compared as before.
            Some(attack) if count > 1 && first + count - 1 + whole <= attack => {
                (attack - same).min(whole) as usize
            }
            _ => whole as usize,
        };
        search.compared = long;
        let around = &mut search.around[..long + search.count];
        both(sound, self.path, search.first, around, &mut search.side);
        let energy = |x: &[f32]| x.iter().map(|x| f64::from(*x) * f64::from(*x)).sum::<f64>();
        search.energy = energy(&around[..long]);
        if energy(&search.wanted[..long]) < SILENCE * long as f64 {
            // After silence any place is as good as the right one.
            search.done = search.count;
        }
        // Towards an attack, and the piece that plays is silent for as long as the new one comes in: nothing is faded
        // from, so the new piece begins where the attack falls on its exact time.
        if let Some(exact) = exact
            && energy(&search.wanted[..self.half]) < SILENCE * self.half as f64
        {
            search.done = search.count;
            search.best = exact;
        }
    }
}

/// Reads one side of the sound along the path. Outside the sound there is silence.
fn read<S: Source + ?Sized>(sound: &S, side: usize, path: Path, from: i64, to: &mut [f32]) {
    let channel = sound.channel(side).or_else(|| sound.channel(0));
    let samples = channel.unwrap_or_default();
    if path.repeat.is_none()
        && from >= 0
        && let start = from as usize
        && let Some(src) = samples.get(start..start + to.len())
    {
        for (dst, &s) in to.iter_mut().zip(src) {
            *dst = clean(s);
        }
        return;
    }
    for (n, x) in to.iter_mut().enumerate() {
        *x = path.sample(samples, from + n as i64);
    }
}

/// Reads both sides as one.
fn both<S: Source + ?Sized>(sound: &S, path: Path, from: i64, to: &mut [f32], side: &mut [f32]) {
    let len = to.len();
    if path.repeat.is_none()
        && from >= 0
        && let start = from as usize
        && let Some(c0) = sound.channel(0).and_then(|s| s.get(start..start + len))
        && let Some(c1) = sound
            .channel(1)
            .or_else(|| sound.channel(0))
            .and_then(|s| s.get(start..start + len))
    {
        for ((dst, &l), &r) in to.iter_mut().zip(c0).zip(c1) {
            *dst = 0.5 * (clean(l) + clean(r));
        }
        return;
    }
    let side = &mut side[..len];
    read(sound, 0, path, from, to);
    read(sound, 1, path, from, side);
    for (x, right) in to.iter_mut().zip(side) {
        *x = 0.5 * (*x + *right);
    }
}
