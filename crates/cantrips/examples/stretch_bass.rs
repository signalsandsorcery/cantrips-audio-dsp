//! What the stretch does to a bass note: how far its level moves, how much of its lowest partials is lost, and where
//! a plucked note's level leaves the one it should have.
//!
//! ```text
//! cargo run --release -p cantrips --example stretch_bass
//! ```
//!
//! Each note has a period that is a whole number of frames, so one period of it always holds the same energy and
//! the same lowest partials, wherever the period begins. What is measured over one period of the stretched note,
//! frame by frame, is then the stretch's doing alone:
//!
//! - **level**: the root of the mean square over one period, against the note that went in, in dB: the lowest, the
//!   highest, and how often in a second it dips by more than 1 dB.
//! - **partials**: the first, second and third partial over one period, against the note that went in: the mean
//!   in dB, and for the first the deepest dip.
//! - **plucked**: a saw that dies away, a note every 750 ms. Its level over one period against the level the
//!   recording has at the place that is heard, in dB: lowest and highest in the note's body, from 60 ms after
//!   its start to 120 ms before the next; and the lowest in the 120 to 20 ms before the next note, where pieces
//!   are laid towards its attack, for the middle one of sixteen notes and for the worst.
//!
//! The numbers are the same on every run: nothing here is timed. They were made on one machine, and another may
//! differ in a last digit, since the notes are built with the platform's sine.
use cantrips::stretch::Stretch;

const RATE: usize = 48_000;
/// The periods in frames, and what they are called.
const NOTES: [(usize, &str); 5] = [
    (1_165, "E1  41.2 Hz"),
    (873, "A1  55.0 Hz"),
    (734, "C2  65.4 Hz"),
    (583, "E2  82.3 Hz"),
    (436, "A2 110.1 Hz"),
];
const SPEEDS: [f64; 5] = [0.5, 0.75, 0.9, 1.1, 1.5];
/// Seconds of stretched sound that are made, and the part of them that is looked at.
const MADE: usize = 6 * RATE;
const LOOKED: std::ops::Range<usize> = RATE / 2..MADE - RATE / 2;
/// A plucked note: how often, and the time in which it falls to 1/e.
const EVERY: usize = RATE * 3 / 4;
/// How many plucked notes are looked at.
const NOTES_PLUCKED: usize = 16;
const FALL: f64 = 0.25;

fn db(ratio: f64) -> f64 {
    20.0 * ratio.max(1e-12).log10()
}

/// One period of a sine, or of a saw with partials up to 6 kHz, at a level of 0.5.
fn period(frames: usize, saw: bool) -> Vec<f64> {
    let partials = if saw { 6_000 * frames / RATE } else { 1 };
    (0..frames)
        .map(|n| {
            let turn = std::f64::consts::TAU * n as f64 / frames as f64;
            let sum: f64 = (1..=partials)
                .map(|k| (k as f64 * turn).sin() / k as f64)
                .sum();
            if saw {
                sum / std::f64::consts::PI
            } else {
                0.5 * sum
            }
        })
        .collect()
}

fn stretched(sound: &[f32], speed: f64, frames: usize) -> Vec<f32> {
    let mut stretch = Stretch::new(RATE as u32);
    stretch.set_speed(speed);
    let (mut out, mut left, mut right) = (Vec::with_capacity(frames), [0.0f32; 128], [0.0f32; 128]);
    while out.len() < frames {
        let filled = stretch.process(sound, &mut [&mut left[..], &mut right[..]]);
        assert_eq!(filled, 128, "the sound is long enough");
        out.extend_from_slice(&left);
    }
    out
}

/// For every frame from which a whole period fits: the level of that period, and the size of its partial `k`.
fn over_a_period(x: &[f32], frames: usize, k: usize) -> (Vec<f64>, Vec<f64>) {
    let turn = |n: usize| std::f64::consts::TAU * ((k * n) % frames) as f64 / frames as f64;
    let (mut square, mut cos, mut sin) = (0.0f64, 0.0f64, 0.0f64);
    let (mut level, mut partial) = (Vec::new(), Vec::new());
    for n in 0..x.len() {
        let sample = f64::from(x[n]);
        square += sample * sample;
        cos += sample * turn(n).cos();
        sin += sample * turn(n).sin();
        if n + 1 >= frames {
            level.push((square.max(0.0) / frames as f64).sqrt());
            partial.push(2.0 * (cos * cos + sin * sin).sqrt() / frames as f64);
            let gone = f64::from(x[n + 1 - frames]);
            square -= gone * gone;
            cos -= gone * turn(n + 1 - frames).cos();
            sin -= gone * turn(n + 1 - frames).sin();
        }
    }
    (level, partial)
}

fn mean_square(x: &[f64]) -> f64 {
    (x.iter().map(|x| x * x).sum::<f64>() / x.len() as f64).sqrt()
}

fn lowest(x: &[f64]) -> f64 {
    x.iter().copied().fold(f64::INFINITY, f64::min)
}

fn highest(x: &[f64]) -> f64 {
    x.iter().copied().fold(0.0, f64::max)
}

fn main() {
    println!(
        "A steady note: level and partials over one period, against the note that went in, in dB."
    );
    for (wave, saw) in [("sine", false), ("saw", true)] {
        for (frames, name) in NOTES {
            let one = period(frames, saw);
            let sound: Vec<f32> = (0..10 * RATE).map(|n| one[n % frames] as f32).collect();
            let (level_in, _) = over_a_period(&sound[..2 * frames], frames, 1);
            let partials_in: Vec<f64> = (1..=3)
                .map(|k| over_a_period(&sound[..2 * frames], frames, k).1[0])
                .collect();
            for speed in SPEEDS {
                let out = stretched(&sound, speed, MADE);
                let (level, first) = over_a_period(&out[LOOKED], frames, 1);
                let dips = level
                    .windows(2)
                    .filter(|w| db(w[0] / level_in[0]) >= -1.0 && db(w[1] / level_in[0]) < -1.0)
                    .count();
                let seconds = level.len() as f64 / RATE as f64;
                print!(
                    "{wave} {name} speed {speed}: level {:+.1} to {:+.1}, {:.1} dips a second; first partial {:+.1}, at its lowest {:+.1}",
                    db(lowest(&level) / level_in[0]),
                    db(highest(&level) / level_in[0]),
                    dips as f64 / seconds,
                    db(mean_square(&first) / partials_in[0]),
                    db(lowest(&first) / partials_in[0]),
                );
                if saw {
                    for k in 2..=3 {
                        let (_, partial) = over_a_period(&out[LOOKED], frames, k);
                        print!(
                            "; partial {k} {:+.1}",
                            db(mean_square(&partial) / partials_in[k - 1])
                        );
                    }
                }
                println!();
            }
        }
    }
    println!(
        "A plucked saw: its level over one period against the recording's at the place that is heard, in dB."
    );
    for (frames, name) in NOTES {
        let one = period(frames, true);
        let sound: Vec<f32> = (0..(NOTES_PLUCKED + 2) * EVERY)
            .map(|n| {
                // Each note begins with the saw's edge, as a string does that is let go.
                let since = (n % EVERY) as f64 / RATE as f64;
                (one[(n % EVERY) % frames] * (-since / FALL).exp()) as f32
            })
            .collect();
        let (level_in, _) = over_a_period(&sound, frames, 1);
        for speed in SPEEDS {
            // Sixteen notes, after the first.
            let made = ((NOTES_PLUCKED + 1) as f64 * EVERY as f64 / speed) as usize;
            let out = stretched(&sound, speed, made);
            let (level, _) = over_a_period(&out, frames, 1);
            // The body of all notes, and for each note the lowest level in the time before the next.
            let mut body = (f64::INFINITY, f64::NEG_INFINITY);
            let mut before = [f64::INFINITY; NOTES_PLUCKED];
            let first = (EVERY as f64 / speed) as usize;
            for (n, level) in level.iter().enumerate().take(made - frames).skip(first) {
                // The middle of the period that begins at frame n, and where that is in the recording.
                let heard = (n + frames / 2) as f64 * speed;
                // Milliseconds of the stretched note since its start, and until the next one.
                let since = heard % EVERY as f64 / speed / RATE as f64 * 1_000.0;
                let left = EVERY as f64 / speed / RATE as f64 * 1_000.0 - since;
                if since < 60.0 || left < 20.0 {
                    continue;
                }
                let at = (heard - frames as f64 / 2.0).round() as usize;
                // The period it is compared with ends 1 ms before the next note in the recording. Slowed down it
                // would else reach into that note, which is louder, and show a dip that is not there.
                let next = (heard / EVERY as f64).ceil() as usize * EVERY;
                if at + frames + RATE / 1_000 > next {
                    continue;
                }
                let off = db(level / level_in[at]);
                if left < 120.0 {
                    let note = (heard / EVERY as f64) as usize - 1;
                    before[note] = before[note].min(off);
                } else {
                    body = (body.0.min(off), body.1.max(off));
                }
            }
            before.sort_by(f64::total_cmp);
            println!(
                "plucked saw {name} speed {speed}: body {:+.1} to {:+.1}; lowest before the next note: the middle one of {NOTES_PLUCKED} notes {:+.1}, the worst {:+.1}",
                body.0,
                body.1,
                before[NOTES_PLUCKED / 2],
                before[0]
            );
        }
    }
}
