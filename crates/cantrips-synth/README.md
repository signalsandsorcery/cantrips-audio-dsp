# cantrips-synth

**A kit for building a synthesizer. You write one voice. The kit makes it an instrument.**

Making a tone is easy. What stops people is everything around it: chords without clicks, a note that is taken
away cleanly when all voices are in use, knobs that do not zip, notes that start on the exact sample. The kit
does that part. You write the part that is fun: what one note sounds like.

Part of [Cantrips](../../README.md), the audio processors of [Signals & Sorcery](https://signalsandsorcery.com/).
It depends on `cantrips` and on nothing else.

**Status** · New (0.1.0). Until 1.0 a release may change the interface.

## A whole synth

This is a complete `src/main.rs`: a synth with a saw oscillator, a filter and an envelope, three controls and
sixteen voices. It plays a chord into two buffers that are ready for a WAV file.

```rust
use cantrips_synth::{
    Envelope, Filter, Instrument, InstrumentError, NoteId, Oscillator, Param, Playing, Shape, Unit, Voice,
};

const CUTOFF: usize = 0; // a control's number is its place in the table
const RESONANCE: usize = 1;
const RELEASE: usize = 2;
const TABLE: [Param; 3] = [
    Param::log("cutoff", "Cutoff", 40.0, 16_000.0, 1_200.0, Unit::Hertz),
    Param::log("resonance", "Resonance", 0.5, 20.0, 2.0, Unit::None),
    Param::log("release", "Release", 0.005, 5.0, 0.4, Unit::Seconds),
];

struct MyVoice {
    osc: Oscillator,
    filter: Filter,
    env: Envelope,
}

impl Voice for MyVoice {
    fn start(&mut self, _note: &Playing) {
        self.env.gate(true); // key down
    }
    fn release(&mut self) {
        self.env.gate(false); // key up
    }
    fn tick(&mut self, note: &Playing, controls: &[f32]) -> [f32; 2] {
        self.env.set(0.005, 0.2, 0.6, controls[RELEASE]); // attack, decay, sustain, release
        self.filter.set(controls[CUTOFF], controls[RESONANCE]);
        let x = self.filter.tick(self.osc.tick(note.hz)) * self.env.tick() * note.velocity * 0.25;
        [x, x] // left, right
    }
    fn level(&self) -> f32 {
        self.env.level()
    }
    fn is_silent(&self) -> bool {
        self.env.is_idle()
    }
    fn reset(&mut self) {
        self.env.reset(); // silent at once: the frame took this voice for another note
        self.filter.reset();
    }
}

fn main() -> Result<(), InstrumentError> {
    let rate = 48_000;
    let mut synth = Instrument::new(rate, &TABLE, 16, |_| MyVoice {
        osc: Oscillator::new(rate, Shape::Saw),
        filter: Filter::new(rate),
        env: Envelope::new(rate),
    })?; // the instrument checks the sample rate, once for all its parts
    for (n, key) in [60.0, 64.0, 67.0].into_iter().enumerate() {
        synth.note_on(NoteId(n as u64), key, 0.8, n * 4_800); // key 60.0 is middle C; then the frame it starts on
        synth.note_off(NoteId(n as u64), 48_000);
    }
    let (mut left, mut right) = (vec![0.0f32; 96_000], vec![0.0f32; 96_000]);
    synth.process(&mut left[..24_000], &mut right[..24_000]);
    synth.set(CUTOFF, 4_000.0); // the filter opens: it glides there in 20 ms
    synth.process(&mut left[24_000..], &mut right[24_000..]);
    let peak = left.iter().fold(0.0f32, |p, x| p.max(x.abs()));
    println!("peak {peak:.3}, ceiling {:.3}, still sounding: {}", synth.ceiling(), synth.sounding());
    Ok(())
}
```

## The parts

Every part has `tick`, which gives one sample, and `process`, which fills a block. Both give the same bits, so
write your voice with `tick` and read it like the idea: `filter.tick(osc.tick(note.hz)) * env.tick()`.

| Part | What it is | You set |
| --- | --- | --- |
| `Oscillator` | Sine, triangle, saw and pulse, or a mix of two neighbours. No false tones to speak of (see below). | shape or `set_blend(0.0..=3.0)`, pulse width |
| `Noise` | White noise, the same from the same seed. | the seed |
| `Filter` | One filter with three outputs: low, band, high, or a mix of two neighbours. Two poles, 12 dB per octave. | cutoff in Hz, resonance from 0.1 to 20 |
| `Envelope` | Attack, decay, sustain, release. | two times, a level, a time |
| `Lfo` | A slow sine, triangle or square from -1 to 1, for vibrato and sweeps. | its speed in Hz, at every `tick` |
| `Glide` | A value that moves to its target in a set time. | the time |
| `hz(key)`, `ratio(semitones)` | A key number as a frequency, a number of semitones as a factor. | |
| `Param`, `Params` | A table of controls (id, name, range, unit, curve, default) and their smoothed values. | |
| `Click` | The three sounds of a metronome, 25 ms each: for the first beat of a bar, for the first beat of a group in it, and for the others. Made once at a sample rate, the same bits on every platform; you add them into your output on the beat. New, and not judged by ear yet. | the sample rate |
| `Kick`, `Snare`, `Hat` | Three voices that are written already, each a drum: a bass drum (a sine whose pitch falls, and the beater's knock), a snare (the two tones of its skins, and noise for the wires) and a hi-hat (noise, or six squares out of tune, from a high band). At their defaults and full velocity each has its largest sample at about half of full level. New, and not judged by ear yet. | each has a table of its own: `Kick::TABLE` and so on |
| `render` | One note of any voice as samples, made before audio starts, for a sound that is then played from memory. They are the samples an instrument gives for that note, and the last one is always exactly 0. | a `Note`: key, velocity, how long it is held, and the most seconds |

A setter that gets the values it already has returns after a comparison, so a voice may call `filter.set` and
`env.set` at every sample.

A drum is a voice like yours: give it to an `Instrument` with its table, or make one hit of it before audio starts.

```rust
use cantrips_synth::{Kick, Note, render};

let mut kick = Kick::new(48_000);
let note = Note { key: 36.0, velocity: 1.0, held: 0.0, most: 2.0 }; // not held: a drum rings out by itself
let [left, _right] = render(&mut kick, 48_000, note, &[]); // no values: every control at its default
assert_eq!(left.last(), Some(&0.0));
```

## The frame

`Instrument` is given your table, a number of voices and a function that makes one voice.

- **Chords.** All voices are made in `new`: twice the number you ask for, so that a note which is taken away can
  fade while its successor already sounds. The most is 16 notes.
- **Taking a voice away.** When every voice is in use, the note with the lowest `level()` among those whose key
  is up goes. If all keys are down, the oldest goes. It fades for 5 ms. Then the frame calls `reset` on the
  voice, so that its next note begins from silence. `taken_away()` counts these notes: while it grows, more keys
  are played at once than there are voices.
- **Exact frames.** `note_on(id, key, velocity, frame)` and `note_off(id, frame)` name a frame of the next
  `process` call. `set_at(control, value, frame)` does the same for a control, so a tune can turn a knob exactly
  on a beat. Up to 256 notes and control changes can wait; one more is refused with `false`.
- **A tap is heard.** A note lasts at least 20 ms. On a phone a key can go down and up on the same frame; the
  note then ends when it is 20 ms old. `set_shortest_note(seconds)` changes the time, and 0 ends every note on
  the frame its key goes up.
- **One voice with glide.** `set_mode(Mode::Mono)` and `set_glide(seconds)`. A key pressed while another is held
  changes the pitch and does not start the envelope again. When it is let go, the pitch returns to the newest of
  the keys still held (it remembers 8).
- **Controls.** `set(control, value)` or `set_position(control, 0.0..=1.0)`. The voice sees every control move to
  its new value in 20 ms, in a straight line. Before the first sample a value holds at once.
- **A limiter is last**, with its ceiling at -3 dBFS. Sound under the ceiling passes bit for bit. If your app adds
  several instruments up and limits the sum, make each with `Instrument::new(..)?.without_limiter()`: it sounds the
  same, bit for bit, where the limiter had nothing to do, and nothing holds it down where it had.
- **Bad numbers.** A voice that gives a value that is not a number is silenced alone, and `faults()` counts it.

The output does not depend on the block size, and nothing allocates, locks or asks the system for anything in
`process`, `note_on`, `note_off` or `set`.

A piano roll or a keyboard on a page needs three calls from it: `note_on`, `note_off` and `process`.

## A tutorial in five programs

Each program stands alone, prints what it found, and checks its own claims. The tests run all five.

```sh
cargo run -p cantrips-synth --example step1_oscillator
```

| Step | Program | What it shows |
| --- | --- | --- |
| 1 | [`step1_oscillator`](examples/step1_oscillator.rs) | A tone, and why a plain saw sounds wrong on high notes. |
| 2 | [`step2_envelope`](examples/step2_envelope.rs) | A note with a beginning and an end. |
| 3 | [`step3_filter`](examples/step3_filter.rs) | Cutoff and resonance: dark, bright, singing. |
| 4 | [`step4_modulation`](examples/step4_modulation.rs) | An envelope opens the filter. An LFO makes vibrato. |
| 5 | [`step5_voices`](examples/step5_voices.rs) | One voice becomes an instrument: chords, and a 17th note. |

Two more programs write sound files to listen to. They open no sound device.

```sh
cargo run --release -p cantrips-synth --example hear_drums -- <folder>
cargo run --release -p cantrips-synth --example hear_effects -- <folder>
```

[`hear_drums`](examples/hear_drums.rs) writes each drum alone, each of its controls at both ends, and a beat of all
three. [`hear_effects`](examples/hear_effects.rs) writes a sound without and with each of the five effects of
`cantrips::rack`.

## What was measured

The parts and the instrument are tested at 44.1 and 48 kHz, the drums and `render` at 96 kHz as well, and the click
from 8 to 192 kHz. "Measured" means that a test computes it at every run.

**False tones.** A saw has harmonics without end. Those above half the sample rate cannot be stored and come back
as tones that are no part of the note. The table gives the loudest of them at 48 kHz, in dB under the note's
strongest harmonic: below 10 kHz, where the ear is sharpest, and anywhere. "Plain saw" is a ramp with no
correction. "2 samples" is the common correction that rounds one sample on each side of the jump. The kit rounds
two on each side.

| Key | Plain saw | Saw, 2 samples | Kit: saw | Kit: square | Kit: pulse 20 % | Kit: triangle |
| --- | --- | --- | --- | --- | --- | --- |
| 24 (33 Hz) | -64 / -59 | -88 / -67 | -112 / -75 | -113 / -75 | -108 / -71 | -136 / -132 |
| 36 (67 Hz) | -57 / -53 | -81 / -61 | -106 / -69 | -106 / -69 | -103 / -65 | -133 / -120 |
| 48 (133 Hz) | -49 / -45 | -74 / -54 | -99 / -62 | -99 / -62 | -95 / -58 | -136 / -107 |
| 60 (266 Hz) | -43 / -39 | -68 / -48 | -93 / -56 | -93 / -56 | -88 / -52 | -135 / -95 |
| 72 (533 Hz) | -37 / -33 | -63 / -42 | -88 / -50 | -90 / -50 | -84 / -46 | -127 / -84 |
| 84 (1 065 Hz) | -31 / -27 | -57 / -36 | -82 / -44 | -86 / -44 | -82 / -40 | -117 / -71 |
| 96 (2 131 Hz) | -25 / -22 | -50 / -31 | -76 / -39 | -85 / -44 | -71 / -35 | -111 / -66 |
| 108 (4 262 Hz) | -19 / -16 | -44 / -24 | -69 / -33 | -69 / -42 | -69 / -33 | -88 / -59 |

The keys are tuned 31 cents sharp, so that no false tone hides under a harmonic. At 44.1 kHz the low keys are 4
to 7 dB worse and the top two keys about as good or better. The "anywhere" figures are tones above 10 kHz, close
to half the sample rate. Whether they can be heard under the note has not been judged by ear.

The price of the rounding is a softer top: a harmonic at a quarter of the sample rate is 3.6 dB low, one at 0.4
of it is 9.7 dB low (measured on the saw, to within 0.1 dB).

**Filter.** Its curve is the curve of theory to within 0.05 dB, for the three outputs, at cutoffs from 200 Hz to
12 kHz and resonances from 0.5 to 12, measured with sines down to -80 dB. The theory is the analog two-pole
filter with its frequency axis bent so that infinity lands on half the sample rate; the cutoff itself stays
where it is set. Its samples agree with `cantrips::biquad`, which is built another way, to within 0.0002. With
the cutoff jumping between 20 Hz and 19 kHz at every sample, resonance 20 and full-level noise, the output stays
bounded (the most measured is 61) and dies away when the noise stops. A ringing filter that is left alone falls
at its own speed until it is under 1e-20, and is exact silence from then on.

**Envelope.** The attack is a straight line that takes the set time, to the sample. Decay and release are
curves that fall by 60 dB in the set time (within 0.5 %), then land on exact zero. So `release` is the time
from the sustain level to 60 dB under it.

**No steps.** The largest step between two samples stays within 10 % of what the sound's own slope and the fade
explain when a voice is taken away (at 40 moments), and when a note ends. A control that jumps across its whole
range changes the sound by at most 2 % of its level per sample. A voice that was taken away plays its next note
sample for sample like a new instrument.

**The limiter.** In six runs of random sounds played at random and as loud as the controls allow, no sample is
above the ceiling. A chord of six notes sounds the same with and without the limiter, bit for bit, while it stays
under the ceiling; twice as loud, the one without is the quiet one times two, far above the ceiling.

**The drums.** Each is silent until it is hit, comes up within a millisecond and ends by itself. `Decay` is the
time in which the level falls by 60 dB. The kick's pitch begins high and falls to its tune in the time that is
set. The snare's two tones die in half the time of its wires. The hat lies above its `Colour`. A hit on a drum
that still rings makes no step. At their defaults each has its largest sample at about half of full level. Blocks
of any size give the same samples, and a test holds the samples that were written down. None of this says that
they sound like drums: nobody has listened yet.

**The click.** Each of the three sounds is 25 ms long, begins and ends on a sample that is exactly 0, rises for a
millisecond and falls with no step. From 22 kHz up its energy is the same at every rate, to 3 %, and a test holds
the samples that were written down.

**`render`.** It gives the samples that an `Instrument` gives for the same note. A sound that is cut at a length
is faded to exact silence over its last 5 ms, and the longest sound is a minute.

## Memory and cost

An `Instrument` allocates once, in `new`. For 16 notes it holds 32 voices; with the voice of the tests (an
oscillator, a noise source, a filter and an envelope: 144 bytes) the whole instrument is about 17 kB on a
64-bit machine. A test keeps it under 24 kB.

The cost of one voice has not been measured on a quiet machine yet. `tests/speed.rs` measures it.

## What is not done, and not proven

- No ear has judged any of it. Every figure above is a measurement of numbers.
- The parts and the instrument are tested at 44.1 and 48 kHz only, the drums and `render` at 96 kHz too, and the
  click from 8 to 192 kHz. Rates from 8 to 192 kHz are accepted; the instrument refuses others. A part used alone
  trusts its rate and brings another into that range.
- The filter's cutoff is exact, but near half the sample rate its curve is squeezed, as with every filter of this
  kind. It does not distort, and a resonance of 20 does not make it sing by itself.
- The oscillator has no hard sync, no frequency modulation at audio speed and no wavetables. A pitch that changes
  fast (a deep, fast vibrato) is corrected as if it stood still for each sample.
- No oversampling anywhere. A voice that distorts makes its own false tones.
- One-voice playing takes the newest key. There is no "lowest key" or "highest key" rule.
- The controls move in a straight line in their own unit, so a cutoff that glides from 100 Hz to 10 kHz moves
  fastest, in octaves, at its start.
- Its tests also run as wasm32 in headless Chrome, with the rest of the repository's. Nothing here plays it through
  a browser's audio.

## Where the methods come from

Everything here was written for this crate from published papers and books. Each module's text names its
sources: the rounding of jumps and corners in the oscillator (Välimäki and Huovilainen 2007; Välimäki, Pekonen and
Nam 2012; Esqueda, Välimäki and Bilbao 2016), the filter (Zavalishin 2012; Simper 2013; Wishnick 2014), the
noise (Marsaglia 2003) and the drums (Reid's articles on drum synthesis in Sound On Sound, 2002; Werner, Abel and
Smith 2014). The drums' recipes and numbers, and the click, are this crate's own.

## Licence

MIT. See [LICENSE](../../LICENSE).
