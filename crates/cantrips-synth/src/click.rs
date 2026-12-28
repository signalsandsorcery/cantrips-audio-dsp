//! The click of a metronome: three short tones, made once.
//!
//! A metronome says three things: here the bar begins, here a group of beats begins, and here is a beat. In 4/4 the
//! first two are enough. In 7/8 counted as 2 + 2 + 3, or in 6/8 counted as 3 + 3, the middle one tells the ear where
//! it is. [`Click`] makes a sound for each at a sample rate, before audio starts. What plays them is yours: add the
//! samples into the output from the frame of the beat on, or give them to a sampler.
//!
//! Each is a sine that rises in a millisecond and then falls away fast, as a struck piece of wood does. It begins
//! and ends on a sample that is exactly 0, so it cannot click by itself. The one for the bar is the highest and the
//! loudest, the one for a group is a fifth above the plain beat, and the bar's is an octave above it.
//!
//! The samples are the same bits on every platform, with or without the feature `portable-math`: they are made once,
//! so the click always takes the slower sine that is the same everywhere.
//!
//! The shape and its numbers are this crate's own. They are new and have not been judged by ear yet.

use alloc::vec::Vec;

use cantrips::math::{fract, sinf_everywhere};

use crate::rate_in_range;

/// Which of the three sounds of a [`Click`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Stress {
    /// The first beat of a bar.
    Bar,
    /// The first beat of a group inside a bar: the fourth eighth of a 6/8 bar.
    Group,
    /// Every other beat.
    Beat,
}

/// The three sounds of a metronome at one sample rate.
///
/// ```
/// use cantrips_synth::{Click, Stress};
///
/// let click = Click::new(48_000);
/// let (bar, frames) = (4, 24_000); // four beats, half a second each
/// let mut out = vec![0.0f32; bar * frames];
/// for beat in 0..bar {
///     let sound = click.of(if beat == 0 { Stress::Bar } else { Stress::Beat });
///     for (out, sample) in out[beat * frames..].iter_mut().zip(sound) {
///         *out += sample;
///     }
/// }
/// assert_eq!(click.bar().len(), 1_200); // 25 ms
/// assert!(out[1] != 0.0 && out[2_000] == 0.0);
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct Click {
    bar: Vec<f32>,
    group: Vec<f32>,
    beat: Vec<f32>,
}

impl Click {
    /// How long a click is, in milliseconds.
    pub const MS: u32 = 25;
    /// The pitches of the three sounds in Hz, for a bar, a group and a beat: the notes A6, E6 and A5.
    pub const HZ: [f32; 3] = [1_760.0, 1_320.0, 880.0];
    /// The largest sample of each: 6, 7.5 and 9 dB below full level.
    pub const LEVELS: [f32; 3] = [0.5, 0.42, 0.35];

    /// The three sounds at `rate` Hz, which is brought into 4 000 to 768 000. This allocates: call it before audio
    /// starts.
    #[must_use]
    pub fn new(rate: u32) -> Click {
        let [bar, group, beat] = [0, 1, 2].map(|n| tone(rate, Click::HZ[n], Click::LEVELS[n]));
        Click { bar, group, beat }
    }

    /// The click for the first beat of a bar.
    #[must_use]
    pub fn bar(&self) -> &[f32] {
        &self.bar
    }

    /// The click for the first beat of a group inside a bar.
    #[must_use]
    pub fn group(&self) -> &[f32] {
        &self.group
    }

    /// The click for every other beat.
    #[must_use]
    pub fn beat(&self) -> &[f32] {
        &self.beat
    }

    /// The sound for a beat with this stress.
    #[must_use]
    pub fn of(&self, stress: Stress) -> &[f32] {
        match stress {
            Stress::Bar => &self.bar,
            Stress::Group => &self.group,
            Stress::Beat => &self.beat,
        }
    }
}

/// A sine of `hz` whose largest sample is `level`. It rises in a straight line for a millisecond and falls with the
/// cube of the time that is left, to exactly 0 on the last frame.
fn tone(rate: u32, hz: f32, level: f32) -> Vec<f32> {
    let rate = rate_in_range(rate) as u32;
    let frames = (u64::from(rate) * u64::from(Click::MS) / 1_000) as usize;
    let rise = (rate / 1_000) as usize;
    let last = (frames - 1) as f32;
    let turn = f64::from(hz) / f64::from(rate);
    let mut out: Vec<f32> = (0..frames)
        .map(|frame| {
            // How far the wave has turned, counted anew for each frame, so that nothing adds up.
            let phase = fract(frame as f64 * turn) as f32;
            let risen = (frame as f32 / rise as f32).min(1.0);
            let left = (frames - 1 - frame) as f32 / last;
            sinf_everywhere(core::f32::consts::TAU * phase) * risen * left * left * left
        })
        .collect();
    // At 4 000 Hz a click has 100 frames and more than twenty turns of the lowest tone, so the largest is never 0.
    let largest = out.iter().fold(0.0f32, |most, x| most.max(x.abs()));
    for sample in &mut out {
        *sample *= level / largest;
    }
    out
}
