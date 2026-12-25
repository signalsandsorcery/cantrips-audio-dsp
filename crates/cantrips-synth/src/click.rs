//! The click of a metronome: two short tones, made once.
//!
//! A metronome needs two sounds, one for the first beat of a bar and one for every other beat. [`Click`] makes both
//! at a sample rate, before audio starts. What plays them is yours: add the samples into the output from the frame
//! of the beat on, or give them to a sampler.
//!
//! Each is a sine that rises in a millisecond and then falls away fast, as a struck piece of wood does. It begins
//! and ends on a sample that is exactly 0, so it cannot click by itself. The higher one is an octave above the
//! lower one and louder.
//!
//! The shape and its numbers are this crate's own. They are new and have not been judged by ear yet.

use crate::{Oscillator, Shape, rate_in_range};

/// The two sounds of a metronome at one sample rate.
///
/// ```
/// use cantrips_synth::Click;
///
/// let click = Click::new(48_000);
/// let (bar, frames) = (4, 24_000); // four beats, half a second each
/// let mut out = vec![0.0f32; bar * frames];
/// for beat in 0..bar {
///     let sound = click.of(beat == 0);
///     for (out, sample) in out[beat * frames..].iter_mut().zip(sound) {
///         *out += sample;
///     }
/// }
/// assert_eq!(click.accent().len(), 1_200); // 25 ms
/// assert!(out[1] != 0.0 && out[2_000] == 0.0);
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct Click {
    accent: Vec<f32>,
    beat: Vec<f32>,
}

impl Click {
    /// How long a click is, in milliseconds.
    pub const MS: u32 = 25;
    /// The pitch of the click on the first beat of a bar, in Hz: the note A6.
    pub const ACCENT_HZ: f32 = 1_760.0;
    /// The pitch of the click on every other beat, in Hz: the note A5, an octave lower.
    pub const BEAT_HZ: f32 = 880.0;
    /// The largest sample of the click on the first beat of a bar: 6 dB below full level.
    pub const ACCENT_LEVEL: f32 = 0.5;
    /// The largest sample of the click on every other beat: 9 dB below full level.
    pub const BEAT_LEVEL: f32 = 0.35;

    /// Both clicks at `rate` Hz, which is brought into 8 000 to 192 000. This allocates: call it before audio
    /// starts.
    #[must_use]
    pub fn new(rate: u32) -> Click {
        Click {
            accent: tone(rate, Click::ACCENT_HZ, Click::ACCENT_LEVEL),
            beat: tone(rate, Click::BEAT_HZ, Click::BEAT_LEVEL),
        }
    }

    /// The click for the first beat of a bar.
    #[must_use]
    pub fn accent(&self) -> &[f32] {
        &self.accent
    }

    /// The click for every other beat.
    #[must_use]
    pub fn beat(&self) -> &[f32] {
        &self.beat
    }

    /// The one or the other: [`accent`](Self::accent) if `accented`.
    #[must_use]
    pub fn of(&self, accented: bool) -> &[f32] {
        if accented { &self.accent } else { &self.beat }
    }
}

/// A sine of `hz` whose largest sample is `level`. It rises in a straight line for a millisecond and falls with the
/// cube of the time that is left, to exactly 0 on the last frame.
fn tone(rate: u32, hz: f32, level: f32) -> Vec<f32> {
    let rate = rate_in_range(rate) as u32;
    let frames = (u64::from(rate) * u64::from(Click::MS) / 1_000) as usize;
    let rise = (rate / 1_000) as usize;
    let last = (frames - 1) as f32;
    let mut wave = Oscillator::new(rate, Shape::Sine);
    let mut out: Vec<f32> = (0..frames)
        .map(|frame| {
            let risen = (frame as f32 / rise as f32).min(1.0);
            let left = (frames - 1 - frame) as f32 / last;
            wave.tick(hz) * risen * left * left * left
        })
        .collect();
    // At 8 000 Hz a click has 200 frames and more than five turns of the lower tone, so the largest is never 0.
    let largest = out.iter().fold(0.0f32, |most, x| most.max(x.abs()));
    for sample in &mut out {
        *sample *= level / largest;
    }
    out
}
