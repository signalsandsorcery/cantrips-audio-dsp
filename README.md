![Cantrips](docs/images/audio-dsp.png)

# Cantrips

**Small audio processors that work on plain buffers: gain, pan, meters, an equaliser, a drive, a compressor, a limiter, a sampler, clips of a recording, and a time-stretch. A second crate is a kit for building a synthesizer.**

Part of [Signals & Sorcery](https://signalsandsorcery.com/), a platform for creating and playing interactive music. Cantrips is one of
the open-source audio components its apps are built from, and it works on its own in your application.

**Status: [Ready to use](https://signalsandsorcery.com/components/#what-the-status-means).** Version 0.8.0 in this repository, tested automatically on macOS, Windows and Linux and in Chrome, and at work in more than 20 of our [example apps](https://signalsandsorcery.com/examples/). The crate includes gain, pan, balance, metering, equalising, drive, compression, limiting, a reverb, a delay, a chorus, a tremolo, a rack of effects, sample playback, clips, joins and a time-stretch. The synth kit, `cantrips-synth` 0.1.0, is a crate of its own.

[Cantrips docs](https://signalsandsorcery.com/components/cantrips-audio-dsp/) · [Grimoire](https://github.com/signalsandsorcery/grimoire-daw-engine) · [Lab](https://github.com/signalsandsorcery/studio) · [All components](https://signalsandsorcery.com/components/) · [For agents](https://signalsandsorcery.com/#for-agents) · [llms.txt](https://signalsandsorcery.com/llms.txt)

## Start

You need [Rust](https://rustup.rs) 1.99.1 or later. On Windows, its installer also offers the C++ build tools that it needs. On a new Linux
machine, also install a C linker (`sudo apt install build-essential` on Ubuntu). Then, in your project's folder (`cargo new my-app` makes one):

```sh
cargo add cantrips
```

That adds the newest version on [crates.io](https://crates.io/crates/cantrips). This page describes the main branch, version 0.8.0, which can be
ahead of it. "From 0.6.0", "from 0.7.0" and "from 0.8.0" mark what older versions do not have: when yours is older, add
`--git https://github.com/signalsandsorcery/cantrips-audio-dsp`.

Each example with a `main` is a whole `src/main.rs`. The others are the lines that matter; put them into a `main` of your own.

## Limit a buffer

```rust
use cantrips::limiter::{Limiter, LimiterConfig};
use std::error::Error;

fn main() -> Result<(), Box<dyn Error>> {
    let mut left = vec![2.0_f32; 480];
    let mut right = vec![-0.5_f32; 480];

    let mut limiter = Limiter::new(48_000, 2, LimiterConfig::SAFETY)?;
    limiter.process(&mut [&mut left[..], &mut right[..]])?;

    let peak = left.iter().fold(0.0_f32, |p, x| p.max(x.abs()));
    println!("peak {peak:.3}, ceiling {:.3}", limiter.ceiling());
    Ok(())
}
```

From a clone, `cargo run -p cantrips --example limit_buffer` limits a tone that suddenly gets very loud.

## What the limiter does

- **A real ceiling.** No output sample is ever above it, from the first sample, whatever the input. While you move the
  ceiling, it slides to the new value over 20 ms.
- **Quiet audio is untouched.** Below the ceiling, finite samples pass bit for bit, unless the limiter is recovering from a
  peak.
- **No added delay,** unless you ask for up to 10 ms of look-ahead, which turns the gain down gradually before a peak.
- **1 to 8 channels** share one gain, so the stereo image stays put.
- **Safe on the audio thread.** `process` does not allocate, lock or make system calls. NaN and infinity become silence.
- **Any block size** gives the same output.

`LimiterConfig::SAFETY` has a -3 dBFS ceiling, a 15 ms hold and a 50 ms release. A limiter that reacts at once can distort
on sudden peaks. The ceiling is for samples, so a converter can still produce slightly higher peaks between them.

## Compress a buffer

```rust
use cantrips::compressor::{Compressor, CompressorConfig};
use std::error::Error;

fn main() -> Result<(), Box<dyn Error>> {
    let mut left = vec![0.8_f32; 4800];
    let mut right = vec![0.8_f32; 4800];

    let mut config = CompressorConfig::new();
    config.threshold_db = -20.0;
    config.ratio = 4.0;
    let mut compressor = Compressor::new(48_000, 2, config)?;
    compressor.process(&mut [&mut left[..], &mut right[..]])?;

    println!("turned down by {:.1} dB", compressor.gain_reduction_db());
    Ok(())
}
```

- **Settings:** threshold, ratio, knee, attack, release, hold, output gain and mix. Changing one while playing makes no click.
- **Side-chain:** another signal can control the gain.
- **Accurate:** on a steady tone, the level above the knee is within 0.1 dB of what the threshold and ratio say. Level means the
  highest sample. The default 10 ms hold covers tones from 50 Hz up.
- **Transparent:** at 1:1 with no output gain, finite samples pass bit for bit.
- **No added delay,** 1 to 8 channels with one shared gain, any block size, and safe on the audio thread like the limiter.

It has no ceiling, so peaks can get through while it reacts. Put the limiter after it if that matters.

## Equalise a buffer (from 0.6.0)

```rust
use cantrips::biquad::{BiquadConfig, BiquadMode};
use cantrips::eq::Equalizer;
use std::error::Error;

fn main() -> Result<(), Box<dyn Error>> {
    let (mut left, mut right) = (vec![0.1_f32; 480], vec![0.1_f32; 480]);

    let peak = |gain_db| BiquadConfig { mode: BiquadMode::Peak { gain_db }, freq_hz: 1_000.0, q: 1.0 };
    let shelf = BiquadConfig { mode: BiquadMode::LowShelf { gain_db: 3.0 }, freq_hz: 120.0, q: 0.7 };
    let mut eq = Equalizer::new(48_000, 2, &[shelf, peak(0.0)])?;
    eq.process(&mut [&mut left[..], &mut right[..]])?;

    eq.set_band(1, peak(-6.0))?; // heard over the next 20 ms
    eq.process(&mut [&mut left[..], &mut right[..]])?;
    Ok(())
}
```

- **1 to 8 bands** in a row: low and high shelf, peak, low, high and band pass. 1 to 8 channels.
- **No clicks.** A new frequency, `Q` or gain is reached in 20 ms, also when it changes again on the way.
- **A band at 0 dB costs almost nothing** and passes finite samples bit for bit.
- **Any block size** gives the same output, and `process` is safe on the audio thread like the limiter.

## Gain, pan and balance

```rust
use cantrips::gain::{Gain, GainConfig, Pan, PanConfig};
use std::error::Error;

fn main() -> Result<(), Box<dyn Error>> {
    let mono = [0.5_f32; 480];
    let (mut left, mut right) = ([0.0_f32; 480], [0.0_f32; 480]);

    let mut pan = Pan::new(48_000, PanConfig::default())?;
    pan.process(&mono, &mut left, &mut right)?;

    let mut gain = Gain::new(48_000, 2, GainConfig::default())?;
    gain.set_level_db(-6.0);
    gain.process(&mut [&mut left[..], &mut right[..]])?;

    println!("left {:.3}, right {:.3}", left[0], right[0]);
    Ok(())
}
```

- **No clicks.** A change glides to its new value in 10 ms, or any time up to a second, and ends exactly on it. At 0 ms it
  switches at once, which can click.
- **`Gain`** takes a level in dB. At 0 dB, finite samples pass bit for bit. At -100 dB or below, it is silent.
- **`Pan`** places a mono sound between two speakers at constant power: -3 dB on each side in the centre.
- **`Balance`** turns down one side of a stereo sound. With the `Linear` law, it also turns the other side up, to at most twice
  its level.

## Meters

```rust
use cantrips::meter::{LoudnessMeter, TruePeakMeter};
use std::error::Error;

fn main() -> Result<(), Box<dyn Error>> {
    let sound = [0.1_f32; 48_000];
    let block = [&sound[..], &sound[..]];

    let mut loudness = LoudnessMeter::new(48_000, 2)?;
    let mut peak = TruePeakMeter::new(48_000, 2)?;
    loudness.process(&block)?;
    peak.process(&block)?;

    println!("{:.1} LUFS, {:.1} dBTP", loudness.integrated_lufs(), peak.max_peak_db(0));
    Ok(())
}
```

- **`LevelMeter`:** sample peak and RMS for each channel.
- **`TruePeakMeter`:** the peak between samples, from ITU-R BS.1770.
- **`LoudnessMeter`:** momentary, short-term and integrated loudness, and loudness range, from ITU-R BS.1770 and EBU Tech 3341
  and 3342. It uses the same small amount of memory for any length.
- **`Ballistics`:** a display meter's motion over each block's peak and mean square: a peak that falls at a set rate, a
  peak hold, a smoothed RMS and a clip count.
- **`peak`, `peak_and_mean_square` and `WholeLevel`:** the raw linear numbers of a block or a whole signal, with no sample replaced.
- **`level_link`** (from 0.7.0): a level's way from the audio thread to the thread that draws it, with no lock. The peak that the
  screen reads is the highest sample since it last looked, however many blocks went by.

The tests include most of the EBU's synthetic test signals. EBU's own recordings have not been run, so this makes no claim of
"EBU Mode" compliance. On eight generated sounds at 44.1 and 48 kHz, loudness, range and true peak were within 0.1 of ffmpeg's
figures.

## Put a sound in a room (from 0.6.0)

**New:** the reverb's sound has not been judged by ear yet, and may still change.

```rust
use cantrips::reverb::{Reverb, ReverbConfig};
use std::error::Error;

fn main() -> Result<(), Box<dyn Error>> {
    let mut left = vec![0.0_f32; 48_000];
    let mut right = vec![0.0_f32; 48_000];
    (left[0], right[0]) = (1.0, 1.0);

    // The room alone, as a send of a mixer wants it.
    let config = ReverbConfig { decay_ms: 2_000.0, mix: 1.0, ..ReverbConfig::DEFAULT };
    let mut room = Reverb::new(48_000, config)?;
    room.process(&mut left, &mut right)?;

    let late = left[24_000..].iter().fold(0.0_f32, |p, x| p.max(x.abs()));
    println!("half a second later it still rings at {late:.5}");
    Ok(())
}
```

- **The decay time is real.** Low tones fall by 60 dB in `decay_ms`, at any sample rate. `damping` lets high tones go sooner.
- **A longer decay is not louder.** Without damping, steady noise comes back as strong as it went in.
- **Settings glide,** so they can change while it sounds. All memory is asked for in `new`.

## Make one sound seem several (from 0.6.0)

**New:** the chorus has not been judged by ear yet, and may still change.

```rust
use cantrips::chorus::{Chorus, ChorusConfig};
use std::error::Error;

fn main() -> Result<(), Box<dyn Error>> {
    // One second of a 220 Hz tone on both sides.
    let tone = |n: usize| (n as f32 * 220.0 / 48_000.0 * std::f32::consts::TAU).sin() * 0.5;
    let mut left: Vec<f32> = (0..48_000).map(tone).collect();
    let mut right = left.clone();

    let config = ChorusConfig { rate_hz: 0.8, depth: 0.5, width: 1.0, mix: 0.5 };
    let mut chorus = Chorus::new(48_000, config)?;
    chorus.process(&mut left, &mut right)?;

    let apart = left.iter().zip(&right).fold(0.0_f32, |most, (l, r)| most.max((l - r).abs()));
    println!("the two sides now differ by up to {apart:.3}");
    Ok(())
}
```

- **Two copies of each side** are read 12 and 17 ms behind the sound. A slow sine moves them up to 4 ms, in opposite
  directions, so one is a little sharp while the other is a little flat.
- **`width`** lets the right side move up to a quarter of a cycle ahead of the left.
- **The sound itself is not delayed,** and a tone comes out no louder than it went in.
- **Settings glide,** so they can change while it sounds. All memory is asked for in `new`.

`cantrips::delay::DelayLine` is the part underneath: a delay line that can be read between two frames, for your own
flanger or vibrato.

## Let the level go down and up (from 0.6.0)

**New:** the tremolo has not been judged by ear yet, and may still change.

```rust
use cantrips::lfo::LfoShape;
use cantrips::tremolo::{Tremolo, TremoloConfig};
use std::error::Error;

fn main() -> Result<(), Box<dyn Error>> {
    let mut left = vec![0.5_f32; 48_000];
    let mut right = vec![0.5_f32; 48_000];

    // Four times a second down to a fifth of the level, the two sides in turn.
    let config = TremoloConfig { rate_hz: 4.0, depth: 0.8, shape: LfoShape::Sine, pan: 1.0 };
    let mut tremolo = Tremolo::new(48_000, config)?;
    tremolo.process(&mut left, &mut right)?;

    // A quarter of a cycle in, the left side is at its top and the right side at its bottom.
    println!("left {:.3}, right {:.3}", left[3_000], right[3_000]);
    Ok(())
}
```

- **`depth`** says how far down the level goes, and `shape` how: a sine is smooth, a triangle goes in straight lines, a
  square chops.
- **`pan`** lets the right side run up to half a cycle ahead, so that the sound swings from side to side.
- **Nothing clicks.** The level takes at least 2 ms for a full swing, whatever the shape and whatever is turned.
- **It is never louder than what comes in,** adds no delay and needs no memory beyond itself.

## Put effects in a row (from 0.6.0)

**New:** nobody has heard the rack yet, and it may still change.

```rust
use cantrips::rack::{Kind, Rack, make};
use std::error::Error;

fn main() -> Result<(), Box<dyn Error>> {
    let mut rack = Rack::new(48_000)?;
    for kind in [Kind::Drive, Kind::Delay] {
        // `insert` gives the effect back if the rack is full. This one is empty.
        rack.insert(rack.len(), make(kind, 48_000)?).ok();
    }
    // What can be turned on the delay, and how far.
    for (number, knob) in rack.knobs(1).unwrap_or_default().iter().enumerate() {
        println!("{number}: {} from {} to {} {}", knob.name, knob.from, knob.to, knob.unit);
    }
    rack.set(1, 0, 250.0); // its time, in milliseconds

    let mut left = vec![0.25_f32; 48_000];
    let mut right = vec![0.25_f32; 48_000];
    rack.process(&mut left[..24_000], &mut right[..24_000])?;
    // While it plays: the delay before the drive, and the drive off. Neither clicks.
    rack.move_to(1, 0);
    rack.set_bypass(1, true);
    rack.process(&mut left[24_000..], &mut right[24_000..])?;
    Ok(())
}
```

- **Up to sixteen effects,** each with knobs by number. `rack::make` has ten ready: a delay, a chorus, a filter with a
  sweep, a drive, a tremolo, an equalizer of three bands, a compressor, a limiter, a reverb and a duck. Your own go in
  beside them: implement `rack::Effect`.
- **The limiter's ceiling holds, and nothing adds gain by itself.** No sample leaves the limiter above its ceiling. A
  sound that stays under the ceiling, or under the compressor's knee, comes out as it went in, bit for bit (from the
  limiter 5 ms later). The compressor has a Gain knob, and it starts at 0 dB.
- **It says how late it is.** The limiter looks 5 ms ahead, so it delays the sound by 5 ms. `Rack::latency` gives the
  sum in frames. Bypass keeps that time, so the figure changes only when such an effect is put in or taken out.
- **A second input** (from 0.8.0): `process_with_key` lets every effect hear one more sound, the key, which is not
  changed. The duck listens to it: it turns its sound down while the key is loud, as a bass makes room for a kick.
  The other nine give the same bits with a key and without one. Which sound the key is, your app decides: take it
  after the source's own effects and before its fader. The duck's Amount is what a key at full level takes: a kick
  that peaks at -6 dBFS takes four fifths of it, and a softer kick less.
- **Nothing clicks.** Each place fades over 10 ms when its effect is switched off or on, put in, moved or taken out. A
  new order is numbered at once and heard after that fade.
- **Nothing is made or dropped while it plays.** `insert` takes a finished effect; one that was removed waits until
  `take_removed` hands it back. Before the first frame every change holds at once, so a rendering starts with the whole
  chain.
- **An effect that goes wrong cannot break the chain.** If one gives a value that is not a number, its place lets the
  sound pass as it came, and `faults()` counts it.

Not done: tempo (turn a note value into milliseconds yourself and set the knob), and making up for an effect that
delays its sound while its place fades. There is one key for a rack, with one channel, and nothing looks ahead in it.
Nobody has heard the duck yet: its numbers are new.

To hear the five, each on a sound of the synth kit, without it and with it:
`cargo run --release -p cantrips-synth --example hear_effects -- <folder>` writes ten WAV files.

## Analyse a recording (from 0.6.0)

`cantrips::analysis` reads a whole recording ahead of time, so that something playing it later knows what is coming.

- **`Activity`:** the spans in which a recording sounds, in frames. Given a song's vocal stem, that is where someone sings.
  Breaths and short gaps stay inside a phrase; clicks, spill and a noise floor are left out.
- **`Energy`:** how strong the music is over time, from 0 to 1, from its loudness (BS.1770). A quiet master and a loud one
  of the same music give the same curve.

They measure level and loudness; they do not find a voice in a finished mix.

Three more are on the main branch and not yet in a published version:

- **`Rhythm`:** the onsets, in frames and with their strength, and the tempo from 60 to 200 BPM. On clicks the onsets are
  within 10 ms. It gives one tempo for the whole recording, and even beats faster than about 170 BPM read at half their speed.
- **`KeyFinder`:** the key, such as `F# minor`, and how well the notes fit it.
- **`Loudness`:** integrated loudness, loudness range and true peak, and the gain that brings a recording to a target such as
  -14 LUFS under a ceiling such as -1 dBTP. If the ceiling stops it first, it says by how much, which is work for a limiter.

```rust
use cantrips::analysis::{KeyFinder, Loudness, OnsetConfig, Rhythm};

let sound: Vec<f32> = (0..144_000).map(|n| 0.1 * (n as f32 * 0.0576).sin()).collect();
let (mut rhythm, mut key) = (Rhythm::new(48_000, 1)?, KeyFinder::new(48_000, 1)?);
let mut loudness = Loudness::new(48_000, 1)?;
for block in sound.chunks(4096) {
    rhythm.process(&[block])?;
    key.process(&[block])?;
    loudness.process(&[block])?;
}
let rhythm = rhythm.finish();
println!("{} onsets, {:?} BPM", rhythm.onsets(&OnsetConfig::default()).len(), rhythm.tempo());
if let Some(key) = key.finish() {
    println!("{key}");
}
println!("turn it up by {} dB", loudness.finish().gain_to(-14.0, -1.0).db);
# Ok::<(), cantrips::meter::MeterError>(())
```

## Slow down, change the pitch (from 0.6.0)

`cantrips::stretch` plays a recording from half to twice its speed, and up to an octave lower or higher, each without the
other.

```rust
use cantrips::stretch::Stretch;

let sound: Vec<f32> = (0..48_000).map(|n| (n as f32 * 0.05).sin()).collect();
let mut stretch = Stretch::new(48_000);
stretch.set_speed(0.7);
stretch.set_pitch(1.5); // a fifth up
stretch.set_loop(Some((12_000, 36_000)));
let (mut left, mut right) = ([0.0; 128], [0.0; 128]);
// In the audio callback:
stretch.process(&sound[..], &mut [&mut left, &mut right]);
```

- **While it plays** the speed and the pitch can change, a passage can repeat, and it can jump with no click.
- **A passage may be cut anywhere:** its end is joined to its beginning, and the rounds never drift.
- **An attack is heard once and at its time.** In a drum loop made for the test, with a bass under it, each of 32 hits is
  there once at the speeds that were tried from 50 to 150 %, within 6 ms of its place. A hit that has silence before it is
  on its exact frame (from 0.7.0). With sound before it, it is up to 4 ms early or late. The bass in that loop is a plain
  tone. Over a saw or a square from 41 Hz up, hits keep their time too (from 0.7.0), and over a pad nearly always: of 116
  clicks one was 108 ms from its time at half the speed, over a pad that held two notes.
- **A fast roll and a very low bass are the exceptions.** A roll with hits closer than about 35 ms, or a saw or pad bass
  note as low as C1 (33 Hz) under the drums, is not slowed down evenly: the sound runs ahead, up to a third of a second at
  half speed, and then stays ahead. No hit is missing. Over such a bass a few are played a second time, at most 3 of 58.
  Sped up to twice the speed, a roll with a hit every 30 ms loses hits: 45 of 325 were missing, and others were up to
  153 ms from their time. With hits 40 ms apart none is missing at any speed from half to twice.
  `cargo run --release -p cantrips --example stretch_place` counts all of this: for each hit, whether it is missing, played
  a second time, or more than 5 ms early or late. It counts with the recording on one side.
- **At its own speed and pitch** it gives the recording's own samples, bit for bit.
- **Fixed memory,** whatever the length of the recording.

It is waveform-similarity overlap-add (WSOLA) that lays its pieces around the attacks.

## Play samples

A pool of sampler voices plays recorded sounds at any pitch, with an envelope, loops, velocity, pan, choke groups and voice
stealing. It reads planar `f32` slices you own, or anything that implements `cantrips::sampler::Source`, such as a shared
sample store's handle wrapped in a type of your own.

```rust
use cantrips::sampler::{Envelope, Note, NoteId, Pool, SamplerConfig};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let rate = 48_000u32;
    // One second of A4 (440 Hz): the "recording".
    let tone: Vec<f32> = (0..rate)
        .map(|i| (i as f32 * 0.057_6).sin() * 0.3)
        .collect();
    let mut pool = Pool::new(rate, 8, SamplerConfig::DEFAULT); // rate, voices, settings
    let envelope = Envelope {
        attack_ms: 2.0,
        release_ms: 200.0,
        ..Envelope::GATE
    };
    let note = Note {
        root_key: 69.0,
        envelope,
        ..Note::DEFAULT
    };
    for (k, key) in [60.0, 64.0, 67.0].into_iter().enumerate() {
        let chord = Note { key, ..note };
        // A refused note hands its borrowed source back. Keep only the error.
        let _ = pool
            .note_on(NoteId(k as u64), &tone[..], &chord, 100 * k)
            .map_err(|r| r.error)?;
    }
    let (mut left, mut right) = (vec![0.0f32; 128], vec![0.0f32; 128]);
    let mut peak = 0.0f32;
    for block in 0..300 {
        if block == 150 {
            pool.all_notes_off(); // all three release, with 200 ms tails
        }
        pool.process(&mut [&mut left[..], &mut right[..]])?; // in place
        peak = left.iter().chain(&right).fold(peak, |p, x| p.max(x.abs()));
    }
    println!(
        "peak {peak:.3}, voices still sounding: {}",
        pool.active_voices()
    );
    Ok(())
}
```

- **Two kinds of interpolation:** `Linear`, which is cheap, and `Sinc`, a Kaiser-windowed sinc, the default. With `Sinc`,
  aliasing and imaging stay below −80 dB for tones below 0.40 of the sound's rate, up to one octave up.
- **Exact when it can be:** at the sound's own rate and pitch, at full level, a voice copies the samples bit for bit.
- **No clicks:** notes start, stop, loop, glide and are stolen with short fades.
- **`velocity` goes from 0 to 1.** Procession's notes count it up to 65,535, so divide: `f32::from(velocity) / 65_535.0`.
- **`pan` turns one side down,** as `Balance` does. In the middle both sides have the full level, where `Pan` has -3 dB.
- **On the audio thread** nothing allocates, locks or frees. A finished sound is kept until you call `collect_finished`
  elsewhere.

## Play it by hand (from 0.6.0)

A quick tap can go down and up in the same block of audio. Its note would end where it begins, and nobody would hear it.
`cantrips::held` keeps the keys and says when each note ends, at least 20 ms after it began:

```rust
use cantrips::held::Held;

let mut held = Held::new(48_000);
// On frame 0 key 60 goes down and up. 7 is what your instrument calls the note.
assert_eq!(held.down(60, 7, 0), None);
held.up(60, 0);
// Ask in every block: from frame 768 on, 256 frames.
for (note, frame) in held.over(768, 256) {
    assert_eq!((note, frame), (7, 192)); // end this note on that frame of the block
}
```

It works with the sampler and with any instrument, and it asks for no memory. The synth kit's `Instrument` has the same
rule built in (from 0.7.0): a note there lasts at least 20 ms without it.

## Cut a recording into clips (from 0.6.0)

`cantrips::clip::Clip` is some frames of a sound, a level, and a fade at each end: what an arranger places on its timeline
and what a wave editor cuts a file into.

```rust
use cantrips::clip::{Clip, Fade};

let sound = vec![1.0f32; 1000];
let mut clip = Clip::whole(&sound);
clip.fade_in = Fade::over(100);

// Cut it in the middle of its fade. The two halves together are still the whole.
let (first, second) = clip.split(50).unwrap();
let (mut whole, mut halves) = (vec![0.0; 1000], vec![0.0; 1000]);
clip.mix(0, &mut [&mut whole[..]]);
first.mix(0, &mut [&mut halves[..]]);
second.mix(-50, &mut [&mut halves[..]]);
assert_eq!(whole, halves);
```

- **It holds no samples,** so cutting, trimming and moving copy nothing and lose nothing.
- **A cut is exact.** A clip can be cut anywhere, also inside a fade, and its parts one after the other are the whole, bit
  for bit. A fade is a straight line or has equal power.
- **`mix` keeps no state** and allocates nothing, so a player can jump into the middle of a fade.
- It converts no sample rate, and nobody has judged its fades by ear yet.

## Join one sound to another (from 0.6.0)

Where a loop comes round, or one recording takes over from another, a plain cut clicks. `cantrips::join` lets the second
sound come in while the first one goes:

```rust
use cantrips::join::Join;

let (goes, comes, cut) = (vec![0.5f32; 1_000], vec![-0.25f32; 1_000], 700);
let join = Join::new(48_000); // 10 ms
let heard: Vec<f32> = (0..1_000)
    .map(|n| join.mix(goes[n], comes[n], cut - n as i64))
    .collect();
assert_eq!(heard[700], -0.25);
```

- **It is over when the cut comes,** so a note that begins there keeps its attack.
- **A sound that is joined to itself does not change,** bit for bit.
- **Two waves that are opposite to each other cancel out** in the middle of it. A held note can dip there for a few
  milliseconds.

## Build your own synth (from `cantrips-synth` 0.1.0)

A second crate in this repository, [`cantrips-synth`](crates/cantrips-synth/README.md), is a kit for that: an
oscillator, noise, a filter, an envelope, an LFO and a glide, and a frame that turns one voice into an instrument
with chords, clean voice stealing, notes on exact frames, smoothed controls and a limiter at the end. You write
what one note sounds like. Its README has a whole synth in one file and a tutorial in five small programs. It is
new, and nobody has judged its sound by ear.

## Try it in a browser

[`crates/cantrips/examples/web`](crates/cantrips/examples/web) is a page that runs the compressor and the limiter in an
AudioWorklet, with sliders and meters. You build it and open it on your own computer.

## Measured

**Limiter distortion** on steady tones 6 dB over the ceiling, at 48 kHz with a 50 ms release and no look-ahead. Reproduce it with
`cargo run --release -p cantrips --example distortion`.

| Tone | No hold | 10 ms hold | 15 ms hold |
|---|---|---|---|
| 40 Hz | 6.5 % | 0.9 % | 0.0 % |
| 60 Hz | 4.7 % | 0.0 % | 0.0 % |
| 100 Hz | 3.0 % | 0.0 % | 0.0 % |

**Limiter speed** for stereo while limiting, in blocks of 128 frames, with no look-ahead:

| Where | Cost |
|---|---|
| Apple M4, macOS 26 | 3.1 to 4.8 ns per frame |
| Intel i7-7700, Linux | 5.0 to 5.3 ns per frame |
| WebAssembly in Node 22, on the same Intel machine | 0.07 % of one core at 48 kHz |

The first two rows come from
`cargo test --release -p cantrips --test limiter_speed -- --ignored --nocapture --test-threads=1`.

**Gain, pan and balance speed** on the same Intel machine: each takes 0.7 to 0.9 ns per stereo frame while still, and 1.7 to
2.5 while moving.

**Meter speed** on the same Intel machine, per stereo frame: 1.1 ns for level, 11 for true peak and 8 for loudness.

**Sampler speed** on the same Intel machine, per voice and frame in stereo, with the pitch moving: `Sinc` 19 to 20 ns up to the
sound's own pitch and 49 ns one octave up; `Linear` 5.8 to 7.3 ns; the exact copy 2 ns. So 64 `Sinc` voices take at most 15 %
of one core at 48 kHz. From `cargo test --release -p cantrips --test sampler_speed -- --ignored --nocapture`.

**Compressor speed** on the same Intel machine: 7.9 ns per stereo frame on noise while compressing, from
`cargo test --release -p cantrips --test compressor speed -- --ignored --nocapture`.

**Resampler speed** (`cantrips::resample::Resampler`, 48-tap Kaiser-windowed sinc `β = 8.6`, >85 dB stopband, stereo `f32`, 128-frame blocks, Apple M4, macOS, `rustc 1.100.1`, `opt-level = 3`, `lto = "thin"`), compared against **`libsamplerate`** (`SRC_SINC_MEDIUM` / `SRC_SINC_FASTEST`):

| Conversion | `cantrips` | `SRC_SINC_MEDIUM` | `SRC_SINC_FASTEST` | vs `MEDIUM` |
|---|---:|---:|---:|---:|
| `48 → 96 kHz` | **14.2 ns/out frame** (`1,468× RT`) | `61.7 ns` | `32.6 ns` | **4.35× faster** |
| `44.1 → 48 kHz` | **30.4 ns/out frame** (`685× RT`) | `61.0 ns` | `33.5 ns` | **2.01× faster** |
| `48 → 44.1 kHz` | **30.9 ns/out frame** (`675× RT`) | `68.9 ns` | `34.7 ns` | **2.23× faster** |
| `96 → 48 kHz` | **51.6 ns/out frame** (`404× RT`) | `134.0 ns` | `50.4 ns` | **2.60× faster** |
| Continuous glide | `94.6 ns/out frame` (`220× RT`) | `61.0–134.0 ns` | `32.6–50.4 ns` | Dynamic per-sample sinc |

Steady ratios use pre-normalized polyphase tables (`POLY_UNIT` at `cutoff == 1.0`, per-instance cache when `cutoff < 1.0` and `taps ≤ 128`) with zero allocations during `process`.

**Time-stretch speed** (`cantrips::stretch::Stretch`, 4 s 48 kHz stereo, 256-frame blocks, Apple M4):

| Speed / pitch | `cantrips` | Real-time factor @ 48 kHz |
|---|---:|---:|
| `0.75×` / `1.0×` | **141.4 ns/out frame** | `147× RT` (`0.68%` core) |
| `1.25×` / `1.0×` | **138.9 ns/out frame** | `150× RT` (`0.67%` core) |
| `0.8×` / `1.5×` | `276.2 ns/out frame` | `75× RT` (`1.33%` core) |
| `0.8×` / `2.0×` | `380.2 ns/out frame` | `55× RT` (`1.82%` core) |

At `0.75×` / `1.0×`, `Stretch` runs **4.02× faster** than a naive clean-room C++17 `-O3` WSOLA baseline (`567.8 ns/frame`) while preserving transient attacks.

**Equalizer and reverb speed** (Apple M4, stereo, 128-frame blocks): 6-band biquad EQ takes **22.4 ns/frame** (`1.21× faster` than a clean-room C++17 `-O3` baseline at `27.2 ns/frame`), and 8-line FDN reverb takes **13.5 ns/frame** (`0.065%` of one core at 48 kHz).

## Platforms

| Platform | State |
|---|---|
| macOS (Apple silicon), Linux and Windows (x86-64) | Tests pass |
| Web (wasm32) | Tests pass in headless Chrome |
| Android, iOS | Builds. Not run yet |

With [Node](https://nodejs.org) and Chrome, `node tools/web-test.mjs --lib --tests --features portable-math` runs the web
tests.

`node tools/rack-cost.mjs` measures what the rack and its effects cost as wasm: the time of a block of 128 frames, in
Node, with no browser. It prints the commit it was built from.

By default, macOS, Linux and Windows use the system's maths library. The `portable-math` feature uses the `libm` crate
instead, so every platform can give the same bits. Other platforms always use it.

## Not planned

Cantrips won't do routing. It has one small dual-oscillator MIDI synth, `cantrips::synth` (from 0.6.0), and the
parts to build your own in `cantrips-synth`; finished larger instruments belong in plug-ins.

## The Signals & Sorcery components

Signals & Sorcery is a platform for creating and playing interactive music
([signalsandsorcery.com](https://signalsandsorcery.com)). An artist writes a song in Lab, the desktop app, or in
[Web Lab](https://signalsandsorceryapi.com/lab/), its edition for the browser. Web Lab exports it as one `.sasplay` file or
publishes it, and a listener chooses a path through it in the Minstrel player. Lab's current installers export linear audio;
their interactive export is in the source and comes with a later release.

The apps are built from the open-source components below. Each one is useful on its own, and together they make a
complete engine for audio applications and DAWs. Components meet at small published interfaces (traits, plain data
types, a wire protocol and documented file formats), never at each other's internals, so any one of them can be
replaced by another crate or by your own code.

| Component | Repository | Role |
|---|---|---|
| [Runecraft](https://signalsandsorcery.com/components/runecraft-audio-core/) | [runecraft-audio-core](https://github.com/signalsandsorcery/runecraft-audio-core) | Shared contracts, realtime safety, process isolation and realtime-safe logging: the floor every other component stands on |
| [Orrery](https://signalsandsorcery.com/components/orrery-musical-time/) | [orrery-musical-time](https://github.com/signalsandsorcery/orrery-musical-time) | Tempo and meter, transports, bar, beat and sample maths, timed MIDI |
| [Summoner](https://signalsandsorcery.com/components/summoner-plugin-host/) | [summoner-plugin-host](https://github.com/signalsandsorcery/summoner-plugin-host) | Out-of-process VST3 and Audio Unit plugin hosting with crash isolation |
| [Aethergate](https://signalsandsorcery.com/components/aethergate-audio-platform/) | [aethergate-audio-platform](https://github.com/signalsandsorcery/aethergate-audio-platform) | Audio devices on macOS, Linux and Windows, and a simulated device for tests |
| [Leyline](https://signalsandsorcery.com/components/leyline-audio-graph/) | [leyline-audio-graph](https://github.com/signalsandsorcery/leyline-audio-graph) | A realtime audio graph with delay compensation, frame-timed events and state that survives changes |
| [Cantrips](https://signalsandsorcery.com/components/cantrips-audio-dsp/) | [cantrips-audio-dsp](https://github.com/signalsandsorcery/cantrips-audio-dsp) | Effects, a sampler, time-stretch, meters and a synth kit, on plain audio buffers |
| [Scriptorium](https://signalsandsorcery.com/components/scriptorium-audio-media/) | [scriptorium-audio-media](https://github.com/signalsandsorcery/scriptorium-audio-media) | WAV, AIFF, FLAC and MIDI files, crash-safe recording, streaming from disk and a sample store |
| [Tapestry](https://signalsandsorcery.com/components/tapestry-session-model/) | [tapestry-session-model](https://github.com/signalsandsorcery/tapestry-session-model) | A crash-safe project store (tracks, clips, scenes and undo planned) |
| [Procession](https://signalsandsorcery.com/components/procession-timeline-engine/) | [procession-timeline-engine](https://github.com/signalsandsorcery/procession-timeline-engine) | What plays in each block: regions, notes, automation, launches |
| [Grimoire](https://signalsandsorcery.com/components/grimoire-daw-engine/) | [grimoire-daw-engine](https://github.com/signalsandsorcery/grimoire-daw-engine) | The assembled engine and its headless JSON-RPC protocol |
| [Familiar](https://signalsandsorcery.com/components/familiar-plugin-sdk/) | [familiar-plugin-sdk](https://github.com/signalsandsorcery/familiar-plugin-sdk) | Extension SDK: processors, instruments and panel permission checks (next: a panel API) |
| [Glyphwork](https://signalsandsorcery.com/components/glyphwork-audio-ui/) | [glyphwork-audio-ui](https://github.com/signalsandsorcery/glyphwork-audio-ui) | Audio widgets for web pages: knobs, faders, meters, piano keys, a piano roll, waveforms |

The interactive side has its own repositories.
[Wayfinder](https://github.com/signalsandsorcery/wayfinder-interactive-music) chooses and times the change from one
part of a song to the next, [Minstrel](https://github.com/signalsandsorcery/minstrel-audio-player) is the player,
a developer preview, and the [`.sasplay` contract](https://github.com/signalsandsorcery/runepact-contract) defines the file
between them.

Dependencies point down, never up. A component may depend on components in the rows below it, never on one above
it, and most need far less than everything below them.

```text
Extend and display   Familiar, Glyphwork
The engine           Grimoire
Musical structure    Tapestry, Procession
Signal flow          Leyline
Sound and devices    Cantrips, Scriptorium, Aethergate, Summoner
The floor            Runecraft, Orrery
```

## Licence

MIT. See [LICENSE](LICENSE).
