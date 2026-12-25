//! Hear the three drums: each alone, each of its controls at both ends, and a beat of all three.
//!
//! `cargo run --release -p cantrips-synth --example hear_drums -- <folder>`
//!
//! Every sound is made with [`render`] and then played from memory, as a drum machine would do it: the beat is
//! those buffers added up on their beats. Every number is our own, and nobody has judged them by ear yet. No
//! sound device is opened.

use std::error::Error;
use std::fs;
use std::path::Path;

use cantrips_synth::{Hat, Kick, Note, Param, Snare, Voice, render};

const RATE: u32 = 48_000;

/// One hit, rung out.
fn hit<V: Voice>(drum: &mut V, velocity: f32, controls: &[f32]) -> Vec<f32> {
    let note = Note {
        key: 60.0,
        velocity,
        held: 0.0,
        most: 5.0,
    };
    let [left, _right] = render(drum, RATE, note, controls);
    left
}

/// Adds `sound` into `out` from `seconds` on. `out` grows if it has to.
fn add(out: &mut Vec<f32>, seconds: f32, sound: &[f32]) {
    let at = (seconds * RATE as f32) as usize;
    if out.len() < at + sound.len() {
        out.resize(at + sound.len(), 0.0);
    }
    for (out, sample) in out[at..].iter_mut().zip(sound) {
        *out += sample;
    }
}

/// Writes one channel as a 16-bit WAV file and says how long and how high it is.
fn write(folder: &Path, name: &str, sound: &[f32]) -> std::io::Result<()> {
    let bytes = (sound.len() * 2) as u32;
    let mut file = Vec::with_capacity(44 + sound.len() * 2);
    file.extend(b"RIFF");
    file.extend((36 + bytes).to_le_bytes());
    file.extend(b"WAVEfmt ");
    file.extend(16u32.to_le_bytes());
    file.extend(1u16.to_le_bytes()); // whole numbers
    file.extend(1u16.to_le_bytes()); // one channel
    file.extend(RATE.to_le_bytes());
    file.extend((RATE * 2).to_le_bytes());
    file.extend(2u16.to_le_bytes());
    file.extend(16u16.to_le_bytes());
    file.extend(b"data");
    file.extend(bytes.to_le_bytes());
    for sample in sound {
        file.extend(((sample.clamp(-1.0, 1.0) * 32_767.0).round() as i16).to_le_bytes());
    }
    fs::write(folder.join(name), file)?;
    let highest = sound.iter().fold(0.0f32, |most, x| most.max(x.abs()));
    println!(
        "{name}: {:.2} s, largest sample {highest:.3}",
        sound.len() as f32 / RATE as f32
    );
    Ok(())
}

/// A drum alone, hit hard, less hard and softly. Then each control at its lowest, as it comes, and at its
/// highest, with the others as they come.
fn alone<V: Voice, const N: usize>(
    folder: &Path,
    number: usize,
    name: &str,
    make: impl Fn() -> V,
    table: [Param; N],
) -> std::io::Result<()> {
    let usual = table.map(|control| control.default);
    let mut drum = make();
    let mut out = Vec::new();
    for (n, velocity) in [1.0, 0.7, 0.4, 1.0].into_iter().enumerate() {
        add(&mut out, 0.6 * n as f32, &hit(&mut drum, velocity, &usual));
    }
    write(folder, &format!("{number}-{name}.wav"), &out)?;
    for (n, control) in table.iter().enumerate() {
        let mut out = Vec::new();
        for (place, value) in [control.min, control.default, control.max]
            .into_iter()
            .enumerate()
        {
            let mut controls = usual;
            controls[n] = value;
            add(
                &mut out,
                0.9 * place as f32,
                &hit(&mut drum, 1.0, &controls),
            );
        }
        let file = format!(
            "{number}-{name}-{}-at-{}-{}-{}.wav",
            control.id, control.min, control.default, control.max
        );
        write(folder, &file, &out)?;
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    let folder = std::env::args()
        .nth(1)
        .ok_or("give a folder for the sound files")?;
    let folder = Path::new(&folder);
    fs::create_dir_all(folder)?;

    alone(folder, 1, "kick", || Kick::new(RATE), Kick::TABLE)?;
    alone(folder, 2, "snare", || Snare::new(RATE, 1), Snare::TABLE)?;
    alone(folder, 3, "hat", || Hat::new(RATE, 2), Hat::TABLE)?;

    // A beat at 100 beats a minute: four bars of eighths. The kick on 1 and 3 and before 3, the snare on 2 and
    // 4, a closed hat on every eighth but the last of a bar, which is an open one. Each sound is made once.
    let kick = hit(&mut Kick::new(RATE), 1.0, &[]);
    let snare = hit(&mut Snare::new(RATE, 1), 0.8, &[]);
    let mut hat = Hat::new(RATE, 2);
    let (closed, soft) = (hit(&mut hat, 0.5, &[]), hit(&mut hat, 0.3, &[]));
    let mut open_hat = Hat::TABLE.map(|control| control.default);
    open_hat[Hat::DECAY] = 0.3;
    let open = hit(&mut hat, 0.5, &open_hat);
    let eighth = 0.3;
    let mut beat = Vec::new();
    for bar in 0..4 {
        for step in 0..8 {
            let at = eighth * (8 * bar + step) as f32;
            if matches!(step, 0 | 3 | 4) {
                add(&mut beat, at, &kick);
            }
            if matches!(step, 2 | 6) {
                add(&mut beat, at, &snare);
            }
            let hat = match step {
                7 => &open,
                1 | 3 | 5 => &soft,
                _ => &closed,
            };
            add(&mut beat, at, hat);
        }
    }
    write(folder, "4-a-beat-of-all-three.wav", &beat)?;
    Ok(())
}
