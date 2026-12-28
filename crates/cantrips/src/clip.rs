//! A piece of a recording: which frames of it, how loud, and how it fades in and out.
//!
//! A [`Clip`] is what an arranger places on its timeline and what a wave editor cuts a file into. It holds no samples of
//! its own, so a cut copies nothing, and cutting, trimming and moving never lose anything. [`Clip::mix`] adds any stretch
//! of it to a buffer. It needs no state, so a player can jump into the middle of a fade.
//!
//! ```
//! use cantrips::clip::{Clip, Fade};
//!
//! let sound = vec![1.0f32; 1000];
//! let mut clip = Clip::whole(&sound);
//! clip.fade_in = Fade::over(100);
//!
//! // Cut it in the middle of its fade. The two halves together are still the whole.
//! let (first, second) = clip.split(50).unwrap();
//! let (mut whole, mut halves) = (vec![0.0; 1000], vec![0.0; 1000]);
//! clip.mix(0, &mut [&mut whole[..]]);
//! first.mix(0, &mut [&mut halves[..]]);
//! second.mix(-50, &mut [&mut halves[..]]);
//! assert_eq!(whole, halves);
//! ```
//!
//! # Limits
//!
//! - It converts no sample rate: the sound is read frame by frame.
//! - A fade is a straight line or has equal power, see [`Curve`].

use core::ops::Range;

use crate::math::sinf;
use crate::sampler::Source;

/// How a fade rises.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Curve {
    /// A straight line. Where one clip falls while another rises over the same frames, the two levels add up to one: right
    /// for two takes or two parts of the same sound, which then do not change at all.
    #[default]
    Straight,
    /// A quarter of a sine. The squares of the two levels add up to one: right for two different sounds, which would be
    /// 3 dB too quiet in the middle of a straight fade.
    EqualPower,
}

/// A fade at an end of a [`Clip`].
///
/// It is counted in whole frames, so every frame of a clip keeps exactly its level when the clip is cut.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Fade {
    /// The frames from silence to full level. 0 is no fade.
    pub length: usize,
    /// How many of them, counted from the silent end, lie outside of the clip because it was cut there. 0 for a fade that
    /// begins with the clip.
    pub beyond: usize,
    /// How it rises.
    pub curve: Curve,
}

impl Fade {
    /// No fade.
    pub const NONE: Fade = Fade {
        length: 0,
        beyond: 0,
        curve: Curve::Straight,
    };

    /// A straight fade over this many frames, from the very end of the clip.
    pub const fn over(length: usize) -> Fade {
        Fade {
            length,
            ..Fade::NONE
        }
    }

    /// The same with equal power.
    pub const fn equal_power(length: usize) -> Fade {
        Fade {
            curve: Curve::EqualPower,
            ..Fade::over(length)
        }
    }

    /// How many frames of it lie in the clip, if the clip is long enough.
    pub const fn inside(self) -> usize {
        self.length.saturating_sub(self.beyond)
    }

    /// The level `at` frames from the clip's end: from just above 0 to 1.
    pub fn level(self, at: usize) -> f32 {
        let step = at.saturating_add(self.beyond);
        if step >= self.length {
            return 1.0;
        }
        // The middle of the step. For a fade of less than 2^23 frames this is exact before the division.
        let line = (step as f32 + 0.5) / self.length as f32;
        match self.curve {
            Curve::Straight => line,
            Curve::EqualPower => sinf(line * core::f32::consts::FRAC_PI_2),
        }
    }

    /// The same fade after `frames` were cut away at its end of the clip.
    const fn cut(self, frames: usize) -> Fade {
        let beyond = self.beyond.saturating_add(frames);
        if beyond >= self.length {
            // Nothing of it is left.
            Fade::NONE
        } else {
            Fade { beyond, ..self }
        }
    }
}

/// Some frames of a sound, how loud, and how they fade in and out.
///
/// The fields can be set freely. Frames that the sound does not have are silent.
///
/// A fade is at the clip's end, not at the sound's. So do not make a clip longer than its sound if the sound should
/// fall: the fall would lie on the silence after it, and the sound would stop at full level, which is a click.
///
/// ```
/// use cantrips::clip::{Clip, Fade};
///
/// let sound = vec![1.0f32; 100];
/// let mut clip = Clip::whole(&sound);
/// clip.fade_out = Fade::over(10);
/// // The sound's last frame is nearly silent.
/// assert!(clip.level(99) < 0.2);
/// // In a clip that is longer than the sound it is at full level, and after it comes nothing.
/// clip.frames = 200;
/// assert_eq!(clip.level(99), 1.0);
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Clip<S> {
    /// The sound.
    pub source: S,
    /// The first frame of the sound that is in the clip, also if it plays backwards.
    pub from: usize,
    /// How many frames of the sound are in the clip.
    pub frames: usize,
    /// Whether the last of them is heard first.
    pub backwards: bool,
    /// How loud: 1 is the sound's own level.
    pub gain: f32,
    /// The fade at the beginning that is heard.
    pub fade_in: Fade,
    /// The fade at the end that is heard.
    pub fade_out: Fade,
}

impl<S: Source> Clip<S> {
    /// A whole sound as it is.
    pub fn whole(source: S) -> Clip<S> {
        Clip {
            from: 0,
            frames: source.frames(),
            source,
            backwards: false,
            gain: 1.0,
            fade_in: Fade::NONE,
            fade_out: Fade::NONE,
        }
    }

    /// The level at a frame of the clip.
    pub fn level(&self, at: usize) -> f32 {
        if at >= self.frames {
            return 0.0;
        }
        self.gain * self.fade_in.level(at) * self.fade_out.level(self.frames - 1 - at)
    }

    /// Adds the clip to buffers, one for each side. The first frame of the buffers is frame `at` of the clip. It may lie
    /// before the clip's beginning, which is negative, or after its end: nothing is added where there is no clip.
    ///
    /// Of a sound with more than two channels, the first two are heard. A sound with one channel goes to both sides, and
    /// a single buffer gets the first channel. A sample that is not a number is silent. It allocates nothing.
    pub fn mix(&self, at: isize, outs: &mut [&mut [f32]]) {
        // The clip's frames that the buffer covers, and where in the buffer they begin.
        let skip = at.min(0).unsigned_abs();
        let first = at.max(0).unsigned_abs();
        if first >= self.frames {
            return;
        }
        for (side, out) in outs.iter_mut().enumerate() {
            let channel = self.source.channel(side.min(1));
            let samples = channel
                .or_else(|| self.source.channel(0))
                .unwrap_or_default();
            let Some(out) = out.get_mut(skip..) else {
                continue;
            };
            let count = out.len().min(self.frames - first);
            for (n, x) in out[..count].iter_mut().enumerate() {
                let at = first + n;
                let frame = if self.backwards {
                    self.from.checked_add(self.frames - 1 - at)
                } else {
                    self.from.checked_add(at)
                };
                let sample = frame.and_then(|frame| samples.get(frame));
                if let Some(sample) = sample.filter(|x| x.is_finite()) {
                    *x += sample * self.level(at);
                }
            }
        }
    }
}

impl<S: Clone> Clip<S> {
    /// The frames `range` of the clip as a clip. Each of them keeps its level: a fade that is cut goes on in it as if
    /// nothing had been cut away. `None` if the range is empty or not in the clip.
    pub fn part(&self, range: Range<usize>) -> Option<Clip<S>> {
        if range.is_empty() || range.end > self.frames {
            return None;
        }
        let behind = self.frames - range.end;
        Some(Clip {
            // A clip whose frames the sound does not have is silent, wherever it begins.
            from: self
                .from
                .saturating_add(if self.backwards { behind } else { range.start }),
            frames: range.end - range.start,
            fade_in: self.fade_in.cut(range.start),
            fade_out: self.fade_out.cut(behind),
            ..self.clone()
        })
    }

    /// Cuts it before frame `at`. One after the other, the two parts sound exactly like the whole. `None` if `at` is not
    /// inside the clip.
    pub fn split(&self, at: usize) -> Option<(Clip<S>, Clip<S>)> {
        Some((self.part(0..at)?, self.part(at..self.frames)?))
    }
}
