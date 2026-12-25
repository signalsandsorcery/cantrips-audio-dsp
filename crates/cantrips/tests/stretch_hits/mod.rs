//! Where the stretch puts each hit of a recording: is it missing, is it played a second time, is it early or late?
//!
//! The tests of the stretch count hits with this, and so does `examples/stretch_place.rs`: one count for both.
//!
//! No ear and no detector is asked, only the stretch itself. The recording goes in on the left. On the right goes a
//! ramp that rises by the same small step with every frame and stays 300 dB under full level: every frame of the
//! recording that sounds carries its own number. The stretch reads both sides from the same place, so what comes out
//! on the right says which frames of the recording are heard on the left, and how much of each.
//!
//! What the stretch gives is a row of overlaps, each half a piece long. In an overlap the piece before goes on and
//! fades out while a new piece fades in. So every frame on the right is one number, or two numbers mixed by the
//! fade. For each overlap the two pieces are looked for that give all its frames, each to a tenth of a step: the
//! piece before from where it began, or from the frames where it is alone, the new one from what is left. The count
//! stops with a message if no two pieces give an overlap: then the ramp does not read as pieces.
//!
//! A hit is the `LONG` frames from its first one. How much of it a place of the output has is the gain there, each
//! frame of the hit weighed by its own strength. Two pieces that go straight on from one another give one place.
//!
//! - **missing**: no place has a quarter of it.
//! - **played a second time**: two places, 2 ms and more apart, have half of it each.
//! - **early or late**: the place that has the most of it is more than 5 ms from the hit's time, which is its frame
//!   in the recording divided by the speed.
//!
//! It says where the samples went, not what an ear makes of them: a hit that is all there under a louder sound
//! counts as played, and one that is all there 100 ms late counts as late and not as missing.
//!
//! What is counted is the recording played on the left alone, with silence on the right. The ramp changes no sample
//! of that, for two reasons. It is so small that, added to a sample of the recording, it changes no bit of it. And
//! where the recording is silent the ramp is silent too. So what the stretch compares to lay a piece is the same in
//! every frame, and two places that fit equally well still do. Every run is checked: the recording is played once
//! more with nothing on the right, and the count stops with a message if one sample of the left side differs. (It
//! did, twice, while this was written. A ramp at -100 dB decided between two places that fit a saw wave equally
//! well. A ramp that went on through silence decided where clicks with nothing between them were laid, because
//! there every place fits equally: not at all.)
//!
//! A recording on both sides is another matter. To the stretch it is twice as loud, and the stretch has two fixed
//! levels, one under which a piece is silent and one under which a change is too faint to be an attack. Where a
//! recording has changes near that second level, at about -60 dB, the tail of a drum or a low tone, a piece may be
//! laid elsewhere when the recording is louder. So every recording is also played with itself on both sides, and
//! `same` says whether the left side came out the same, sample for sample. Where it did not, the count is still
//! right for the recording on one side, and says nothing of the run on both.

// The tests use one part of this and the example another.
#![allow(dead_code)]

use cantrips::stretch::Stretch;
use std::collections::BTreeMap;

const RATE: u32 = 48_000;
/// Half a piece in frames: a piece is 35 ms long.
const HALF: usize = 840;
/// The ramp's highest value. Beside a sample above 1e-7 it is less than half of that sample's last bit.
const TOP: f64 = 1e-15;
/// The ramp begins this many steps above nought, so that nought means: outside the recording.
const BASE: f64 = 4_096.0;
/// Under this level a frame of the recording carries no number: there the right side is silent as well.
const LEAST: f32 = 1e-6;
/// How near the right side has to be to what two pieces give, in steps of the ramp.
const NEAR: f64 = 0.1;
/// A piece that has less than this of its level in a frame does not say there where it is read from.
const QUIET: f64 = 1e-3;
/// Frames of a hit that are followed: 5 ms.
const LONG: usize = 240;

/// A recording played once at a speed, and where each overlap of the output was read from.
pub struct Placed {
    /// What is heard on the left.
    pub heard: Vec<f32>,
    /// Whether that is, sample for sample, what the recording gives when it is played on both sides.
    pub same: bool,
    speed: f64,
    /// For each overlap the frame that the piece before goes on from, and the frame that the new piece begins at.
    /// None: nothing of that piece sounds in the overlap.
    overlaps: Vec<(Option<i64>, Option<i64>)>,
}

/// What became of the hits of a recording.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Count {
    pub hits: usize,
    /// How many are not played.
    pub missing: usize,
    /// How many are played a second time.
    pub twice: usize,
    /// How many are more than 5 ms early or late.
    pub off: usize,
    /// How far the furthest is from its time, in ms.
    pub furthest: f64,
    /// The hit of which the least is there at its best place, in dB. Nought: every hit is all there.
    pub softest: f64,
    /// Runs in which the stretch lays the recording otherwise when it is on both sides.
    pub otherwise: usize,
}

impl Count {
    pub fn and(self, other: Count) -> Count {
        Count {
            hits: self.hits + other.hits,
            missing: self.missing + other.missing,
            twice: self.twice + other.twice,
            off: self.off + other.off,
            furthest: self.furthest.max(other.furthest),
            softest: self.softest.min(other.softest),
            otherwise: self.otherwise + other.otherwise,
        }
    }
}

/// One hit: the places of the output that have some of it, as (ms from its time, how much of it), the most first.
#[derive(Clone, Debug, Default)]
pub struct Hit {
    pub places: Vec<(f64, f64)>,
}

impl Hit {
    pub fn missing(&self) -> bool {
        self.places.first().is_none_or(|(_, gain)| *gain < 0.25)
    }

    pub fn twice(&self) -> bool {
        let strong: Vec<f64> = self
            .places
            .iter()
            .filter(|(_, gain)| *gain >= 0.5)
            .map(|(ms, _)| *ms)
            .collect();
        let (first, last) = strong
            .iter()
            .fold((f64::MAX, f64::MIN), |(a, b), ms| (a.min(*ms), b.max(*ms)));
        strong.len() >= 2 && last - first >= 2.0
    }

    /// Ms from its time, late is more than nought. None if it is missing.
    pub fn ms(&self) -> Option<f64> {
        (!self.missing()).then(|| self.places[0].0)
    }

    /// How much of it its best place has, in dB.
    pub fn level(&self) -> f64 {
        self.places
            .first()
            .map_or(f64::NEG_INFINITY, |(_, gain)| 20.0 * gain.log10())
    }
}

/// How far the piece that comes in has come, at frame `n` of an overlap: the stretch's own fade, in its own precision.
fn rise(n: i64) -> f64 {
    let x = (n as f32 / HALF as f32).clamp(0.0, 1.0);
    f64::from(x * x * (3.0 - 2.0 * x))
}

/// The ramp's step for a recording of so many frames.
fn step(frames: usize) -> f64 {
    TOP / (frames as f64 + BASE)
}

/// The ramp for a recording: what goes in on the right. Where the recording is silent, so is the ramp.
pub fn ramp(sound: &[f32]) -> Vec<f32> {
    let step = step(sound.len());
    let number = |(n, x): (usize, &f32)| match x.abs() >= LEAST {
        true => ((n as f64 + BASE) * step) as f32,
        false => 0.0,
    };
    sound.iter().enumerate().map(number).collect()
}

/// Plays `sound` once at `speed`, with the ramp on the right, and reads where the pieces came from.
pub fn place(sound: &[f32], speed: f64) -> Placed {
    let both = [sound.to_vec(), ramp(sound)];
    let mut stretch = Stretch::new(RATE);
    stretch.set_speed(speed);
    let (mut heard, mut numbers) = (Vec::new(), Vec::new());
    let (mut left, mut right) = ([0.0f32; 256], [0.0f32; 256]);
    loop {
        let filled = stretch.process(&both, &mut [&mut left[..], &mut right[..]]);
        heard.extend_from_slice(&left[..filled]);
        numbers.extend_from_slice(&right[..filled]);
        if filled < left.len() {
            break;
        }
    }
    let silence = vec![0.0; sound.len()];
    assert!(
        heard == left_of(&[sound.to_vec(), silence], speed),
        "speed {speed}: the ramp changed what the stretch gives for the recording on the left alone"
    );
    let mut placed = read(heard, &numbers, sound, speed);
    placed.same = placed.heard == left_of(&[sound.to_vec(), sound.to_vec()], speed);
    placed
}

/// The left side of what the stretch gives for these two sides, played once at `speed`.
pub fn left_of(both: &[Vec<f32>; 2], speed: f64) -> Vec<f32> {
    let mut stretch = Stretch::new(RATE);
    stretch.set_speed(speed);
    let mut heard = Vec::new();
    let (mut left, mut right) = ([0.0f32; 256], [0.0f32; 256]);
    loop {
        let filled = stretch.process(both, &mut [&mut left[..], &mut right[..]]);
        heard.extend_from_slice(&left[..filled]);
        if filled < left.len() {
            return heard;
        }
    }
}

/// One overlap of the right side, in steps of the ramp, and the numbers that the recording's frames carry.
struct Overlap<'a> {
    said: Vec<f64>,
    numbers: &'a [f64],
}

impl Overlap<'_> {
    /// The number on frame `n` of a piece that begins at `from`. Nought: silent, outside the recording, or no piece.
    fn number(&self, from: Option<i64>, n: usize) -> f64 {
        let at = from.and_then(|from| usize::try_from(from + n as i64).ok());
        at.and_then(|at| self.numbers.get(at))
            .copied()
            .unwrap_or(0.0)
    }

    /// Do these two pieces give every frame of the overlap? In its first and last frames one of the two is under a
    /// thousandth of its level, 60 dB down: too quiet to say where it is read from. What such a piece can add
    /// there is let go by, so a piece that sounds in those frames alone counts as not there.
    fn fits(&self, old: Option<i64>, new: Option<i64>) -> bool {
        let top = self.numbers.len() as f64 + BASE;
        self.said.iter().enumerate().all(|(n, said)| {
            let (a, b) = (self.number(old, n), self.number(new, n));
            let rise = rise(n as i64);
            let quiet = rise.min(1.0 - rise);
            let let_go = if quiet < QUIET { quiet * top } else { 0.0 };
            (said - (a + rise * (b - a))).abs() <= NEAR + let_go
        })
    }

    /// Where one piece may begin if the other begins at `other`: from every frame what the other leaves over. The
    /// places that most speaks for come first, and at the end: nowhere. A frame speaks as loudly as the piece is
    /// loud in it, because that is how exactly it says the place.
    fn guesses(&self, other: Option<i64>, comes_in: bool) -> Vec<Option<i64>> {
        let mut votes: BTreeMap<i64, f64> = BTreeMap::new();
        for (n, said) in self.said.iter().enumerate() {
            let rise = rise(n as i64);
            let (mine, theirs) = if comes_in {
                (rise, 1.0 - rise)
            } else {
                (1.0 - rise, rise)
            };
            let left = said - theirs * self.number(other, n);
            if mine >= QUIET && left.abs() > NEAR {
                *votes
                    .entry((left / mine - BASE).round() as i64 - n as i64)
                    .or_default() += mine * mine;
            }
        }
        most(votes)
    }

    /// Where both may begin if nothing is known and both sound in the same frames. If the new piece goes straight
    /// on from the one before, every frame is its own number. If not, two frames give two places.
    fn pairs(&self) -> Vec<(Option<i64>, Option<i64>)> {
        let sounding: Vec<usize> = (0..self.said.len())
            .filter(|n| self.said[*n] != 0.0)
            .collect();
        let mut straight: BTreeMap<i64, f64> = BTreeMap::new();
        for n in &sounding {
            *straight
                .entry((self.said[*n] - BASE).round() as i64 - *n as i64)
                .or_default() += 1.0;
        }
        let mut found: Vec<(Option<i64>, Option<i64>)> = most(straight)
            .into_iter()
            .map(|place| (place, place))
            .collect();
        let mut votes: BTreeMap<(i64, i64), usize> = BTreeMap::new();
        for (k, first) in sounding.iter().enumerate() {
            // A partner whose fade is further on, the further the better.
            let Some(second) = sounding[k..]
                .iter()
                .rev()
                .find(|n| rise(**n as i64) - rise(*first as i64) >= 0.01)
            else {
                break;
            };
            let (a, b) = (rise(*first as i64), rise(*second as i64));
            let (x, y) = (
                self.said[*first] - *first as f64,
                self.said[*second] - *second as f64,
            );
            let apart = (y - x) / (b - a);
            let old = (x - BASE - a * apart).round() as i64;
            *votes.entry((old, old + apart.round() as i64)).or_default() += 1;
        }
        let mut pairs: Vec<((i64, i64), usize)> = votes.into_iter().collect();
        pairs.sort_by_key(|pair| std::cmp::Reverse(pair.1));
        found.extend(
            pairs
                .iter()
                .take(6)
                .map(|((old, new), _)| (Some(*old), Some(*new))),
        );
        found
    }

    /// The two pieces of the overlap: the one before, which goes on from `goes_on` if that is known, and the new one.
    fn pieces(&self, goes_on: Option<i64>) -> Option<(Option<i64>, Option<i64>)> {
        let mut tries = Vec::new();
        // The piece before first, then the new one from what is left.
        let olds = if goes_on.is_some() {
            vec![goes_on]
        } else {
            self.guesses(None, false)
        };
        for old in olds {
            tries.extend(self.guesses(old, true).into_iter().map(|new| (old, new)));
        }
        // The new one first.
        for new in self.guesses(None, true) {
            tries.extend(self.guesses(new, false).into_iter().map(|old| (old, new)));
        }
        tries.extend(self.pairs());
        // A piece of which nothing sounds here is not known: any silent place would do for it.
        let sounds = |piece: Option<i64>| {
            piece.filter(|from| (0..self.said.len()).any(|n| self.number(Some(*from), n) != 0.0))
        };
        tries
            .into_iter()
            .find(|(old, new)| self.fits(*old, *new))
            .map(|(old, new)| (sounds(old), sounds(new)))
    }
}

/// The four places with the most votes, each with its neighbours, since a quiet frame says its place only roughly.
/// And then: none.
fn most(votes: BTreeMap<i64, f64>) -> Vec<Option<i64>> {
    let mut votes: Vec<(i64, f64)> = votes.into_iter().collect();
    votes.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut places = Vec::new();
    for (place, _) in votes.iter().take(4) {
        places.extend([0, -1, 1, -2, 2, -3, 3].map(|off| Some(place + off)));
    }
    places.push(None);
    places
}

/// Reads where the pieces came from: `heard` is the left side of the output and `numbers` its right side, of the
/// recording `sound` that was played at `speed` with its ramp on the right. `same` is true until somebody compares.
pub fn read(heard: Vec<f32>, numbers: &[f32], sound: &[f32], speed: f64) -> Placed {
    let step = step(sound.len());
    // In steps, and from the ramp as it went in: a number has only as many digits as a sample holds.
    let carried: Vec<f64> = ramp(sound).iter().map(|x| f64::from(*x) / step).collect();
    let mut overlaps: Vec<(Option<i64>, Option<i64>)> = Vec::new();
    for (j, right) in numbers.chunks(HALF).enumerate() {
        let overlap = Overlap {
            said: right.iter().map(|x| f64::from(*x) / step).collect(),
            numbers: &carried,
        };
        // A piece goes on from where it began, half a piece later.
        let goes_on = overlaps
            .last()
            .and_then(|(_, new)| *new)
            .map(|new| new + HALF as i64);
        let Some(pieces) = overlap.pieces(goes_on) else {
            panic!(
                "the ramp does not read as pieces: overlap {j}, after {:?}",
                overlaps.last()
            );
        };
        overlaps.push(pieces);
    }
    Placed {
        heard,
        same: true,
        speed,
        overlaps,
    }
}

impl Placed {
    /// Where the pieces were read from, for a look at them: for each overlap the frame the piece before goes on from
    /// and the frame the new piece begins at.
    pub fn overlaps(&self) -> &[(Option<i64>, Option<i64>)] {
        &self.overlaps
    }

    /// What became of the hit whose first frame is `begin`. `alone` has the hits without what sounds under them: its
    /// frames say how strong the hit is where.
    pub fn hit(&self, alone: &[f32], begin: usize) -> Hit {
        let strength: Vec<f64> = (begin..begin + LONG)
            .map(|n| f64::from(*alone.get(n).unwrap_or(&0.0)).powi(2))
            .collect();
        let whole: f64 = strength.iter().sum::<f64>().max(1e-30);
        let half = HALF as i64;
        // For each frame of the output that the hit's first frame falls on: how much of the hit is there.
        let mut places: BTreeMap<i64, f64> = BTreeMap::new();
        for (j, (old, new)) in self.overlaps.iter().enumerate() {
            for (from, comes_in) in [(*old, false), (*new, true)] {
                let Some(from) = from else {
                    continue;
                };
                // The hit's frame k is frame `at + k` of this half piece.
                let at = begin as i64 - from;
                if at <= -(LONG as i64) || at >= half {
                    continue;
                }
                let gain: f64 = strength
                    .iter()
                    .enumerate()
                    .filter(|(k, _)| (0..half).contains(&(at + *k as i64)))
                    .map(|(k, strength)| {
                        let in_new = rise(at + k as i64);
                        strength * if comes_in { in_new } else { 1.0 - in_new }
                    })
                    .sum();
                *places.entry(j as i64 * half + at).or_default() += gain / whole;
            }
        }
        let due = begin as f64 / self.speed;
        let mut places: Vec<(f64, f64)> = places
            .into_iter()
            .map(|(frame, gain)| ((frame as f64 - due) * 1_000.0 / f64::from(RATE), gain))
            .collect();
        places.sort_by(|a, b| b.1.total_cmp(&a.1));
        Hit { places }
    }

    /// All the hits that begin on `begins`.
    pub fn hits(&self, alone: &[f32], begins: &[usize]) -> Vec<Hit> {
        begins.iter().map(|begin| self.hit(alone, *begin)).collect()
    }

    /// What became of the hits that begin on `begins`.
    pub fn count(&self, alone: &[f32], begins: &[usize]) -> Count {
        let mut count = Count {
            hits: begins.len(),
            otherwise: usize::from(!self.same),
            ..Count::default()
        };
        for hit in self.hits(alone, begins) {
            count.missing += usize::from(hit.missing());
            count.twice += usize::from(hit.twice());
            if let Some(ms) = hit.ms() {
                count.off += usize::from(ms.abs() > 5.0);
                count.furthest = count.furthest.max(ms.abs());
                count.softest = count.softest.min(hit.level());
            }
        }
        count
    }
}
