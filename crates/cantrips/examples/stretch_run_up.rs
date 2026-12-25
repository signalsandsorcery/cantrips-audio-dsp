//! What the stretch does to a note that sounds while the next note's attack comes near.
//!
//! ```text
//! cargo run --release -p cantrips --example stretch_run_up
//! ```
//!
//! A note every 750 ms, with a period that is a whole number of frames. Two kinds: one that dies away, to 1/e in a
//! quarter of a second, and one that falls to a quarter of its level and then holds it, so that the level it should
//! have before the next note is one number and nothing can be blamed on a wrong comparison.
//!
//! Looked at: the 150 to 5 ms before each next note is due in the output. There the level over one period is
//! compared with the level that the recording has at the place that the speed asks for, in dB. For the middle one
//! and the worst of sixteen notes: the deepest dip, for how long the level is more than 1 dB down, and how long
//! before the next note the deepest place lies.
//!
//! With a period in frames, a speed, `saw` or `sine`, and `holds` or `dies`, it prints every note of that one case:
//!
//! ```text
//! cargo run --release -p cantrips --example stretch_run_up -- 436 0.75 saw dies
//! ```
use cantrips::stretch::Stretch;

const RATE: usize = 48_000;
const EVERY: usize = RATE * 3 / 4;
const NOTES: usize = 16;
const SPEEDS: [f64; 5] = [0.5, 0.75, 0.9, 1.1, 1.5];

/// One period of a sine, or of a saw with partials up to 6 kHz.
fn period(frames: usize, saw: bool) -> Vec<f64> {
    let partials = if saw { 6_000 * frames / RATE } else { 1 };
    (0..frames)
        .map(|n| {
            let turn = std::f64::consts::TAU * n as f64 / frames as f64;
            let sum: f64 = (1..=partials)
                .map(|k| (k as f64 * turn).sin() / k as f64)
                .sum();
            0.3 * sum
        })
        .collect()
}

/// Notes of that period: each begins with the period's first frame.
fn notes(one: &[f64], holds: bool) -> Vec<f32> {
    (0..(NOTES + 2) * EVERY)
        .map(|n| {
            let since = (n % EVERY) as f64 / RATE as f64;
            let level = match holds {
                true => (-since / 0.05).exp().max(0.25),
                false => (-since / 0.25).exp(),
            };
            (one[(n % EVERY) % one.len()] * level) as f32
        })
        .collect()
}

fn stretched(sound: &[f32], speed: f64, frames: usize) -> Vec<f32> {
    let mut stretch = Stretch::new(RATE as u32);
    stretch.set_speed(speed);
    let (mut out, mut left, mut right) = (Vec::with_capacity(frames), [0.0f32; 128], [0.0f32; 128]);
    while out.len() < frames {
        stretch.process(sound, &mut [&mut left[..], &mut right[..]]);
        out.extend_from_slice(&left);
    }
    out
}

/// The level over one period, for every frame that a period can begin on.
fn levels(x: &[f32], frames: usize) -> Vec<f64> {
    let squares: Vec<f64> = x.iter().map(|x| f64::from(*x) * f64::from(*x)).collect();
    let mut sum: f64 = squares[..frames].iter().sum();
    let mut out = Vec::with_capacity(x.len() - frames);
    for n in 0..x.len() - frames {
        out.push((sum.max(0.0) / frames as f64).sqrt());
        sum += squares[n + frames] - squares[n];
    }
    out
}

/// For each note: the deepest dip in dB, the ms it is more than 1 dB down, and how many ms before the next note the
/// deepest place is.
fn run_ups(sound: &[f32], frames: usize, speed: f64) -> Vec<(f64, f64, f64)> {
    let made = ((NOTES + 1) as f64 * EVERY as f64 / speed) as usize + frames;
    let (heard, recorded) = (
        levels(&stretched(sound, speed, made), frames),
        levels(sound, frames),
    );
    (1..=NOTES)
        .map(|note| {
            let attack = (note + 1) * EVERY;
            let due = attack as f64 / speed;
            // A period that is looked at ends 5 ms before the next note is due, for the note may come 4 ms early.
            // And the period it is compared with ends 1 ms before that note in the recording: slowed down, it would
            // else reach into the new note, which is louder, and the comparison would show a dip that is not there.
            let last = (due as usize - RATE / 200 - frames)
                .min(((attack - RATE / 1_000 - frames) as f64 / speed) as usize);
            let (from, to) = ((due - 0.150 * RATE as f64) as usize, last);
            let (mut deepest, mut down, mut at) = (f64::INFINITY, 0usize, 0usize);
            for n in from..to {
                let off = 20.0 * (heard[n] / recorded[(n as f64 * speed) as usize]).log10();
                if off < deepest {
                    (deepest, at) = (off, n);
                }
                down += usize::from(off < -1.0);
            }
            let ms = |frames: f64| frames / RATE as f64 * 1_000.0;
            (deepest, ms(down as f64), ms(due - (at + frames / 2) as f64))
        })
        .collect()
}

fn main() {
    let mut args = std::env::args().skip(1);
    if let (Some(frames), Some(speed)) = (args.next(), args.next()) {
        // One case, every note, for a trace: `436 0.75 sine dies`.
        let (frames, speed): (usize, f64) = (frames.parse().unwrap(), speed.parse().unwrap());
        let saw = args.next().as_deref() == Some("saw");
        let holds = args.next().as_deref() == Some("holds");
        let sound = notes(&period(frames, saw), holds);
        for (note, (deepest, down, at)) in run_ups(&sound, frames, speed).iter().enumerate() {
            let attack = (note + 2) * EVERY;
            println!(
                "the note before frame {attack}: {deepest:+.1} dB, {down:.0} ms down, {at:.0} ms before it"
            );
        }
        return;
    }
    println!(
        "The 150 to 5 ms before the next note. The deepest dip in dB, the ms more than 1 dB down, and where the \
         deepest place is, in ms before the next note: for the middle one of {NOTES} notes, then for the worst."
    );
    for (frames, name) in [(436usize, "A2 110.1 Hz"), (1_165, "E1  41.2 Hz")] {
        for (saw, wave) in [(false, "sine"), (true, "saw")] {
            for (holds, kind) in [(true, "holds"), (false, "dies away")] {
                let sound = notes(&period(frames, saw), holds);
                for speed in SPEEDS {
                    let mut all = run_ups(&sound, frames, speed);
                    all.sort_by(|a, b| b.0.total_cmp(&a.0));
                    let (middle, worst) = (all[NOTES / 2], all[NOTES - 1]);
                    println!(
                        "{name} {wave:<4} {kind:<9} speed {speed:<4}: {:+5.1} dB {:3.0} ms at {:3.0} | {:+5.1} dB {:3.0} ms at {:3.0}",
                        middle.0, middle.1, middle.2, worst.0, worst.1, worst.2
                    );
                }
            }
        }
    }
}
