//! What the kit costs, to be run by hand on a quiet machine:
//!
//! ```text
//! cargo test --release -p cantrips-synth --test speed -- --ignored --nocapture
//! ```
//!
//! Each figure is the median of 5 runs of one second of sound at 48 kHz in blocks of 128, after a short run to
//! warm up, in nanoseconds per sample. The machine's load is printed with it: a figure taken under load says
//! little. The whole file takes well under a minute.

mod util;

use std::hint::black_box;
use std::time::Instant;

use cantrips_synth::{Envelope, Filter, NoteId, Oscillator, Shape};
use util::{CUTOFF, SHAPE, classic};

const RATE: u32 = 48_000;
const BLOCK: usize = 128;
const BLOCKS: usize = 375; // one second

/// The median over 5 runs of the time `run` takes for one block, in ns per sample.
fn median_ns(mut run: impl FnMut(&mut [f32; BLOCK])) -> f64 {
    let mut block = [0.0f32; BLOCK];
    for _ in 0..40 {
        run(&mut block);
    }
    let mut times: Vec<f64> = (0..5)
        .map(|_| {
            let start = Instant::now();
            for _ in 0..BLOCKS {
                run(&mut block);
                black_box(&mut block);
            }
            start.elapsed().as_nanos() as f64 / (BLOCKS * BLOCK) as f64
        })
        .collect();
    times.sort_by(f64::total_cmp);
    times[2]
}

fn load() -> String {
    std::process::Command::new("uptime")
        .output()
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string())
        .unwrap_or_else(|_| "load unknown".into())
}

#[test]
#[ignore = "a measurement, to be run by hand"]
fn cost() {
    println!("machine: {}", load());

    for shape in Shape::ALL {
        let mut osc = Oscillator::new(RATE, shape);
        let ns = median_ns(|block| osc.process(black_box(440.0), block));
        println!("oscillator, {shape:?}: {ns:.1} ns per sample");
    }
    let mut osc = Oscillator::new(RATE, Shape::Saw);
    let mut hz = 400.0f32;
    let ns = median_ns(|block| {
        for x in block.iter_mut() {
            hz = if hz > 800.0 { 400.0 } else { hz + 0.01 };
            *x = osc.tick(hz);
        }
    });
    println!("oscillator, saw, a new frequency at every sample: {ns:.1} ns per sample");

    let mut filter = Filter::new(RATE);
    let ns = median_ns(|block| {
        for x in block.iter_mut() {
            filter.set(black_box(1_000.0), black_box(2.0));
            *x = filter.tick(*x * 0.5 + 0.01);
        }
    });
    println!("filter, set to the same values at every sample: {ns:.1} ns per sample");
    let mut cutoff = 200.0f32;
    let ns = median_ns(|block| {
        for x in block.iter_mut() {
            cutoff = if cutoff > 8_000.0 {
                200.0
            } else {
                cutoff + 0.37
            };
            filter.set(cutoff, 2.0);
            *x = filter.tick(*x * 0.5 + 0.01);
        }
    });
    println!("filter, a new cutoff at every sample: {ns:.1} ns per sample");

    let mut env = Envelope::new(RATE);
    env.gate(true);
    let ns = median_ns(|block| {
        for x in block.iter_mut() {
            env.set(black_box(0.01), 0.2, 0.5, 0.3);
            *x = env.tick();
        }
    });
    println!("envelope, set to the same values at every sample: {ns:.1} ns per sample");

    for (voices, what) in [(1usize, "one voice"), (16, "16 voices")] {
        let mut synth = classic(RATE, 16);
        for n in 0..voices {
            synth.note_on(NoteId(n as u64), 40.0 + 3.0 * n as f32, 0.2, 0);
        }
        let mut right = [0.0f32; BLOCK];
        let ns = median_ns(|block| synth.process(block, &mut right));
        println!(
            "instrument, {what}, controls at rest: {ns:.1} ns per sample ({:.2} % of one core at 48 kHz)",
            ns * 48_000.0 / 1e7
        );
        let mut position = 0.0f32;
        let ns = median_ns(|block| {
            position = (position + 0.013) % 1.0;
            synth.set_position(CUTOFF, position);
            synth.set_position(SHAPE, position);
            synth.process(block, &mut right);
        });
        println!(
            "instrument, {what}, cutoff and shape always moving: {ns:.1} ns per sample ({:.2} % of one core)",
            ns * 48_000.0 / 1e7
        );
    }
}
