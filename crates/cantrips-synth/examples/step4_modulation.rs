//! Step 4: modulation. A second envelope opens the filter with each note, and an LFO makes vibrato.
//!
//! `cargo run -p cantrips-synth --example step4_modulation`

use cantrips_synth::{Envelope, Filter, Lfo, LfoShape, Oscillator, Shape, hz, ratio};

pub fn main() {
    let rate = 48_000;
    let mut osc = Oscillator::new(rate, Shape::Saw);
    let mut filter = Filter::new(rate);
    let mut level = Envelope::new(rate); // how loud
    let mut sweep = Envelope::new(rate); // how open the filter is
    let mut lfo = Lfo::new(rate, LfoShape::Sine);
    level.set(0.005, 0.2, 0.8, 0.3);
    sweep.set(0.005, 0.5, 0.0, 0.3); // it falls back to 0: the filter closes again while the key is held

    let note = hz(45.0);
    let (mut highest, mut lowest) = (0.0f32, f32::MAX);
    let mut cutoffs = Vec::new();
    level.gate(true);
    sweep.gate(true);
    let sound: Vec<f32> = (0..rate)
        .map(|n| {
            // Vibrato: the LFO moves the pitch up and down by a third of a semitone, six times a second.
            let pitch = note * ratio(0.33 * lfo.tick(6.0));
            (highest, lowest) = (highest.max(pitch), lowest.min(pitch));
            // The sweep: from 300 Hz, the envelope opens the filter by up to four octaves (48 semitones).
            let cutoff = 300.0 * ratio(48.0 * sweep.tick());
            if [0, 240, 2_400, 9_600, 24_000, 47_999].contains(&n) {
                cutoffs.push(cutoff as u32);
            }
            filter.set(cutoff, 2.0);
            filter.tick(osc.tick(pitch)) * level.tick()
        })
        .collect();

    println!("the pitch moves between {lowest:.1} and {highest:.1} Hz around {note:.1} Hz");
    println!("the cutoff after 0, 5, 50, 200, 500 and 1 000 ms, in Hz: {cutoffs:?}");
    assert!(
        (highest / note - ratio(0.33)).abs() < 1e-3 && (note / lowest - ratio(0.33)).abs() < 1e-3
    );
    assert!(
        cutoffs[0] < 400 && cutoffs[1] > 4_000 && cutoffs[5] < 310,
        "it opens with the note and closes again"
    );
    assert!(sound.iter().all(|x| x.abs() < 3.0));
}
