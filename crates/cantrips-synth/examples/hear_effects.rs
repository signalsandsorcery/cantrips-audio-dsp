//! Hear the rack's five effects: each is written as two sound files, the sound without it and with it.
//!
//! `cargo run --release -p cantrips-synth --example hear_effects -- <folder>`
//!
//! Each effect gets a sound on which it is easy to hear: the delay a pluck, the chorus a pad, the filter a chord,
//! the drive a bass, the tremolo a tone like an electric piano. The sounds, the notes and every setting are
//! numbers of our own, and nobody has judged them by ear yet. No sound device is opened.

use std::error::Error;
use std::fs;
use std::path::Path;

use cantrips::rack::{Kind, Rack, make};
use cantrips_synth::{Envelope, Filter, Instrument, NoteId, Oscillator, Playing, Shape, Voice};

const RATE: u32 = 48_000;
const BLOCK: usize = 128;

/// What a note of a clip sounds like: one oscillator, a low-pass filter and an envelope.
#[derive(Clone, Copy)]
struct Sound {
    shape: Shape,
    /// The filter's cutoff in Hz.
    cutoff: f32,
    /// Attack, decay and release in seconds, and the level that is held in between.
    envelope: [f32; 4],
}

struct Tone {
    sound: Sound,
    osc: Oscillator,
    filter: Filter,
    env: Envelope,
}

impl Voice for Tone {
    fn start(&mut self, _note: &Playing) {
        self.env.gate(true);
    }
    fn release(&mut self) {
        self.env.gate(false);
    }
    fn tick(&mut self, note: &Playing, _controls: &[f32]) -> [f32; 2] {
        self.filter.set(self.sound.cutoff, 1.0);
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
        self.env.reset();
        self.filter.reset();
    }
}

/// A note: when it begins and how long its key is down, in seconds, and its key (60 is middle C).
type Note = (f32, f32, f32);

struct Clip {
    name: &'static str,
    kind: Kind,
    /// The effect's knobs that are not left where they start: number and value.
    knobs: &'static [(usize, f32)],
    sound: Sound,
    velocity: f32,
    notes: &'static [Note],
    seconds: f32,
}

const CLIPS: [Clip; 5] = [
    Clip {
        name: "1-delay-on-a-pluck",
        kind: Kind::Delay,
        // 375 ms, repeats at half the level that get darker, and ping-pong.
        knobs: &[(0, 375.0), (1, 0.5), (2, 0.3), (3, 0.4), (4, 1.0)],
        sound: Sound {
            shape: Shape::Saw,
            cutoff: 2_500.0,
            envelope: [0.002, 0.18, 0.0, 0.1],
        },
        velocity: 0.5,
        notes: &[
            (0.0, 0.15, 57.0),
            (0.5, 0.15, 60.0),
            (1.0, 0.15, 64.0),
            (1.5, 0.15, 69.0),
        ],
        seconds: 5.0,
    },
    Clip {
        name: "2-chorus-on-a-pad",
        kind: Kind::Chorus,
        knobs: &[],
        sound: Sound {
            shape: Shape::Saw,
            cutoff: 1_200.0,
            envelope: [0.4, 0.5, 0.8, 0.9],
        },
        velocity: 0.12,
        notes: &[
            (0.0, 3.5, 48.0),
            (0.0, 3.5, 55.0),
            (0.0, 3.5, 60.0),
            (0.0, 3.5, 64.0),
            (0.0, 3.5, 71.0),
        ],
        seconds: 5.5,
    },
    Clip {
        name: "3-filter-on-a-chord",
        kind: Kind::Filter,
        // A low pass at 900 Hz with a peak, swept two octaves up and down, once in two seconds.
        knobs: &[(1, 900.0), (2, 3.0), (3, 2.0), (4, 0.5)],
        sound: Sound {
            shape: Shape::Saw,
            cutoff: 12_000.0,
            envelope: [0.01, 0.3, 0.9, 0.3],
        },
        velocity: 0.12,
        notes: &[
            (0.0, 4.0, 50.0),
            (0.0, 4.0, 57.0),
            (0.0, 4.0, 62.0),
            (0.0, 4.0, 65.0),
        ],
        seconds: 5.0,
    },
    Clip {
        name: "4-drive-on-a-bass",
        kind: Kind::Drive,
        // 30 dB into the bend, and the level down again so that it is about as loud as before.
        knobs: &[(0, 30.0), (1, 3_000.0), (2, -14.0)],
        sound: Sound {
            shape: Shape::Triangle,
            cutoff: 1_500.0,
            envelope: [0.005, 0.2, 0.7, 0.12],
        },
        velocity: 0.5,
        notes: &[
            (0.0, 0.4, 40.0),
            (0.5, 0.4, 40.0),
            (1.0, 0.4, 43.0),
            (1.5, 0.4, 45.0),
            (2.0, 0.4, 40.0),
            (2.5, 0.9, 38.0),
        ],
        seconds: 4.0,
    },
    Clip {
        name: "5-tremolo-on-an-electric-piano",
        kind: Kind::Tremolo,
        // 5.5 times a second, down to 0.4 of the level, both sides together.
        knobs: &[(0, 5.5), (1, 0.6)],
        sound: Sound {
            shape: Shape::Triangle,
            cutoff: 3_000.0,
            envelope: [0.003, 1.5, 0.3, 0.4],
        },
        velocity: 0.18,
        notes: &[
            (0.0, 2.0, 60.0),
            (0.0, 2.0, 64.0),
            (0.0, 2.0, 67.0),
            (0.0, 2.0, 71.0),
            (2.2, 2.2, 57.0),
            (2.2, 2.2, 60.0),
            (2.2, 2.2, 64.0),
            (2.2, 2.2, 69.0),
        ],
        seconds: 5.5,
    },
];

/// The clip's notes as the instrument plays them, both sides.
fn played(clip: &Clip) -> Result<[Vec<f32>; 2], Box<dyn Error>> {
    let mut synth = Instrument::new(RATE, &[], 16, |_| {
        let mut env = Envelope::new(RATE);
        let [attack, decay, sustain, release] = clip.sound.envelope;
        env.set(attack, decay, sustain, release);
        Tone {
            sound: clip.sound,
            osc: Oscillator::new(RATE, clip.sound.shape),
            filter: Filter::new(RATE),
            env,
        }
    })?;
    let frames = (clip.seconds * RATE as f32) as usize;
    let frame = |seconds: f32| (seconds * RATE as f32) as usize;
    let (mut left, mut right) = (vec![0.0f32; frames], vec![0.0f32; frames]);
    let blocks = left.chunks_mut(BLOCK).zip(right.chunks_mut(BLOCK));
    for (block, (left, right)) in blocks.enumerate() {
        // Each note begins and ends on its own frame within the block.
        let here = block * BLOCK..block * BLOCK + left.len();
        for (number, (begin, length, key)) in clip.notes.iter().enumerate() {
            let (on, off) = (frame(*begin), frame(begin + length));
            if here.contains(&on) {
                synth.note_on(NoteId(number as u64), *key, clip.velocity, on - here.start);
            }
            if here.contains(&off) {
                synth.note_off(NoteId(number as u64), off - here.start);
            }
        }
        synth.process(left, right);
    }
    Ok([left, right])
}

/// Two sides as a WAV file of 16 bits. What is louder than the file holds is cut off there.
fn write(path: &Path, [left, right]: &[Vec<f32>; 2]) -> std::io::Result<()> {
    let bytes = (left.len() * 4) as u32;
    let mut file = Vec::with_capacity(44 + bytes as usize);
    file.extend(b"RIFF");
    file.extend((36 + bytes).to_le_bytes());
    file.extend(b"WAVEfmt ");
    // 16 bytes that say: whole numbers, two sides, the rate, bytes a second, bytes a frame, bits a sample.
    file.extend(16u32.to_le_bytes());
    file.extend(1u16.to_le_bytes());
    file.extend(2u16.to_le_bytes());
    file.extend(RATE.to_le_bytes());
    file.extend((RATE * 4).to_le_bytes());
    file.extend(4u16.to_le_bytes());
    file.extend(16u16.to_le_bytes());
    file.extend(b"data");
    file.extend(bytes.to_le_bytes());
    for (l, r) in left.iter().zip(right) {
        for sample in [l, r] {
            file.extend(((sample.clamp(-1.0, 1.0) * 32_767.0).round() as i16).to_le_bytes());
        }
    }
    fs::write(path, file)
}

fn loudest([left, right]: &[Vec<f32>; 2]) -> f32 {
    left.iter()
        .chain(right)
        .fold(0.0, |most, x| most.max(x.abs()))
}

fn main() -> Result<(), Box<dyn Error>> {
    let folder = std::env::args()
        .nth(1)
        .ok_or("give a folder for the sound files")?;
    fs::create_dir_all(&folder)?;
    for clip in &CLIPS {
        let dry = played(clip)?;
        let mut wet = dry.clone();
        let mut rack = Rack::new(RATE)?;
        let mut effect = make(clip.kind, RATE)?;
        for (knob, value) in clip.knobs {
            effect.set(*knob, *value);
        }
        // `insert` gives the effect back if the rack is full. This one is empty.
        rack.insert(0, effect).ok();
        let [left, right] = &mut wet;
        for (left, right) in left.chunks_mut(BLOCK).zip(right.chunks_mut(BLOCK)) {
            rack.process(left, right)?;
        }
        for (sides, word) in [(&dry, "dry"), (&wet, "wet")] {
            let name = format!("{}-{word}.wav", clip.name);
            write(&Path::new(&folder).join(&name), sides)?;
            println!(
                "{name}: {:.1} s, loudest sample {:.3}",
                clip.seconds,
                loudest(sides)
            );
        }
        let knobs = clip.kind.knobs().iter().enumerate();
        let set: Vec<String> = knobs
            .map(|(number, knob)| {
                let value = rack.get(0, number).unwrap_or(knob.start);
                format!("{} {value} {}", knob.name, knob.unit)
                    .trim_end()
                    .to_string()
            })
            .collect();
        println!("  {}: {}", clip.kind.name(), set.join(", "));
    }
    Ok(())
}
