//! What a level's way to another thread costs: the time of each block of 128 frames, two channels, at 48 kHz, for
//! the meter alone and for the meter with [`LevelMeter::write_to`] after every block.
//!
//! ```text
//! cargo run --release -p cantrips --example meter_cost
//! ```
//!
//! `write_to` adds up the RMS window of each channel at every call. This says what that costs. A figure is of the
//! machine it was taken on, and of what else that machine did.
use cantrips::meter::{LevelConfig, LevelMeter, level_link};
use std::time::Instant;

const RATE: u32 = 48_000;
const BLOCK: usize = 128;
const CALLS: usize = 37_500; // a hundred seconds of sound

fn main() {
    let block_ns = BLOCK as f64 / f64::from(RATE) * 1e9;
    let mut noise = 1u32;
    let sound: Vec<f32> = (0..BLOCK * 64)
        .map(|_| {
            noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (noise >> 16) as f32 / 65_536.0 - 0.5
        })
        .collect();
    for (name, written) in [("the meter alone", false), ("the meter and write_to", true)] {
        let mut times = Vec::with_capacity(CALLS);
        // Twice: the first pass warms the machine up and is thrown away.
        for _pass in 0..2 {
            let mut meter =
                LevelMeter::new(RATE, 2, LevelConfig::default()).expect("two channels at 48 kHz");
            let (writer, reader) = level_link();
            let mut seen = 0.0f32;
            times.clear();
            for call in 0..CALLS {
                let block = &sound[(call % 64) * BLOCK..][..BLOCK];
                let before = Instant::now();
                meter.process(&[block, block]).expect("two channels");
                if written {
                    meter.write_to(&writer);
                }
                times.push(before.elapsed().as_nanos() as u64);
                if call % 8 == 0 {
                    seen += reader.take_peak(0) + reader.rms(1);
                }
            }
            assert!(seen.is_finite());
        }
        times.sort_unstable();
        let (median, p99, max) = (times[CALLS / 2], times[CALLS * 99 / 100], times[CALLS - 1]);
        println!(
            "{name}: calls {CALLS} median_ns {median} p99_ns {p99} max_ns {max} median_percent {:.4} p99_percent {:.4} max_percent {:.4}",
            100.0 * median as f64 / block_ns,
            100.0 * p99 as f64 / block_ns,
            100.0 * max as f64 / block_ns,
        );
    }
}
