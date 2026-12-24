//! Step 5: voices. You write one voice, the frame makes it an instrument: chords, and a 17th note that takes
//! the oldest away without a click.
//!
//! `cargo run -p cantrips-synth --example step5_voices`

use cantrips_synth::{
    Envelope, Filter, Instrument, InstrumentError, NoteId, Oscillator, Param, Playing, Shape, Unit,
    Voice,
};

const CUTOFF: usize = 0; // a control's number is its place in the table
const TABLE: [Param; 1] = [Param::log(
    "cutoff",
    "Cutoff",
    40.0,
    16_000.0,
    600.0,
    Unit::Hertz,
)];

/// What one note sounds like: the oscillator, the filter and the envelope of steps 1 to 3.
struct MyVoice {
    osc: Oscillator,
    filter: Filter,
    env: Envelope,
}

impl Voice for MyVoice {
    fn start(&mut self, _note: &Playing) {
        self.env.gate(true);
    }
    fn release(&mut self) {
        self.env.gate(false);
    }
    fn tick(&mut self, note: &Playing, controls: &[f32]) -> [f32; 2] {
        self.filter.set(controls[CUTOFF], 1.0);
        let x = self.filter.tick(self.osc.tick(note.hz)) * self.env.tick() * note.velocity;
        [x, x]
    }
    fn level(&self) -> f32 {
        self.env.level()
    }
    fn is_silent(&self) -> bool {
        self.env.is_idle()
    }
    fn reset(&mut self) {
        // The frame took this voice away in the middle of a note. Without these two lines its next note would
        // begin at the old level, on top of what the filter still held: a click.
        self.env.reset();
        self.filter.reset();
    }
}

pub fn main() -> Result<(), InstrumentError> {
    let rate = 48_000;
    // The instrument checks the sample rate, so the parts of a voice need not: that is the `?`.
    let mut synth = Instrument::new(rate, &TABLE, 16, |_| MyVoice {
        osc: Oscillator::new(rate, Shape::Triangle),
        filter: Filter::new(rate),
        env: Envelope::new(rate),
    })?;

    // Sixteen notes, one every 100 frames, each on its exact frame. Then a seventeenth.
    for n in 0..16 {
        synth.note_on(NoteId(n), 36.0 + 2.0 * n as f32, 0.03, 100 * n as usize);
    }
    synth.note_on(NoteId(16), 80.0, 0.03, 24_000);
    let (mut left, mut right) = (vec![0.0f32; 48_000], vec![0.0f32; 48_000]);
    synth.process(&mut left, &mut right);

    // All voices were in use, so the oldest note, the lowest, was taken away. It faded for 5 ms while the new one
    // already sounded.
    let step = |from: usize, to: usize| {
        left[from..to]
            .windows(2)
            .fold(0.0f32, |most, w| most.max((w[1] - w[0]).abs()))
    };
    println!(
        "sounding after the 17th note: {} of 16 voices",
        synth.sounding()
    );
    println!(
        "the largest step between two samples before it: {:.4}, around it: {:.4}",
        step(20_000, 23_900),
        step(23_900, 24_500)
    );
    assert_eq!(synth.sounding(), 16);
    assert!(
        step(23_900, 24_500) < 1.5 * step(20_000, 23_900),
        "taking a voice away made a click"
    );

    // Let every key go: the notes die away, and the voices are free again.
    synth.all_notes_off();
    synth.process(&mut left, &mut right);
    println!(
        "one second after all keys went up: {} sounding",
        synth.sounding()
    );
    assert_eq!(synth.sounding(), 0);
    Ok(())
}
