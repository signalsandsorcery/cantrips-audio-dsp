//! What the stretch costs: the time of each call of `process` for a block of 128 frames at 48 kHz, at six speeds, over
//! three sounds: drum hits over a low tone, the same hits over a saw bass, and the tone alone.
//!
//! ```text
//! cargo run --release -p cantrips --example stretch_cost
//! ```
//!
//! Most calls only fade two pieces into each other. The call in which a piece begins also looks for the place where it
//! fits and for the attacks around it: that call is the p99 and the slowest one here, and it is the one that counts for
//! a sound thread. A figure is of the machine it was taken on, and of what else that machine did.
use cantrips::stretch::Stretch;
use std::time::Instant;

const RATE: u32 = 48_000;
const BLOCK: usize = 128;
const CALLS: usize = 3_750; // ten seconds of output

/// A tone of 110 Hz, or with `saw` a saw wave of 55 Hz, whose edge in every turn is what the search for attacks has
/// to tell from a hit. With `hits` a burst of noise of 30 ms every 125 ms. Both sides alike.
fn sound(frames: usize, hits: bool, saw: bool) -> Vec<f32> {
    let mut noise = 1u32;
    (0..frames)
        .map(|n| {
            let seconds = n as f64 / f64::from(RATE);
            let tone = if saw {
                0.2 * (2.0 * (55.0 * seconds).fract() - 1.0)
            } else {
                0.2 * (std::f64::consts::TAU * 110.0 * seconds).sin()
            };
            noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let hiss = f64::from(noise >> 16) / 32_768.0 - 1.0;
            let since = (n % 6_000) as f64 / f64::from(RATE);
            let hit = if hits && n >= 6_000 {
                0.5 * hiss * (-since * 150.0).exp()
            } else {
                0.0
            };
            (tone + hit) as f32
        })
        .collect()
}

fn main() {
    let block_ns = BLOCK as f64 / f64::from(RATE) * 1e9;
    for (name, hits, saw) in [
        ("hits over a tone", true, false),
        ("hits over a saw bass", true, true),
        ("a tone alone", false, false),
    ] {
        let sound = sound(CALLS * BLOCK * 2 + 4 * RATE as usize, hits, saw);
        for speed in [0.5, 0.7, 1.0, 1.2, 1.5, 2.0] {
            let mut times = Vec::with_capacity(CALLS);
            // Twice: the first pass warms the machine up and is thrown away.
            for pass in 0..2 {
                let mut stretch = Stretch::new(RATE);
                stretch.set_speed(speed);
                let (mut left, mut right) = ([0.0f32; BLOCK], [0.0f32; BLOCK]);
                let mut sum = 0.0f32;
                times.clear();
                for _ in 0..CALLS {
                    let before = Instant::now();
                    let filled = stretch.process(&sound[..], &mut [&mut left[..], &mut right[..]]);
                    times.push(before.elapsed().as_nanos() as u64);
                    assert_eq!(filled, BLOCK, "the sound is long enough");
                    sum += left[0] + right[BLOCK - 1];
                }
                assert!(sum.is_finite());
                let _ = pass;
            }
            times.sort_unstable();
            let (median, p99, max) = (times[CALLS / 2], times[CALLS * 99 / 100], times[CALLS - 1]);
            println!(
                "{name}, speed {speed}: calls {CALLS} median_ns {median} p99_ns {p99} max_ns {max} median_percent {:.3} p99_percent {:.3} max_percent {:.3}",
                100.0 * median as f64 / block_ns,
                100.0 * p99 as f64 / block_ns,
                100.0 * max as f64 / block_ns,
            );
        }
    }
}
