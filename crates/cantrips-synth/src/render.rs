//! One note of a voice as samples, made before audio starts.
//!
//! A drum machine, a metronome or a demo song often wants no voice that runs while audio plays. It wants the
//! sound once, as samples, to play from memory. [`render`] plays one note of any [`Voice`] into a buffer for
//! each side.
//!
//! The samples are those that an [`Instrument`](crate::Instrument) without its limiter gives for that note, in
//! [`Mode::Poly`](crate::Mode::Poly) and with its controls at rest. Two things differ: an instrument holds a
//! note for at least 20 ms unless it is told otherwise and this does not, and here the sound can be cut at a
//! length.
//!
//! The buffer always ends on a sample that is exactly 0, so that it can be played and left without a click:
//!
//! - a voice that falls silent by itself gets one sample of silence after its last one;
//! - a voice that still sounds after `most` seconds is faded out over the last 5 ms of the buffer, along the
//!   curve that the instrument uses when it takes a note away.

use alloc::vec::Vec;

use crate::pitch::hz;
use crate::{Playing, Voice, rate_in_range};

/// The longest buffer [`render`] makes, in seconds.
pub const LONGEST: f32 = 60.0;
/// The time over which a sound that is cut fades, in seconds. The instrument's own is as long.
const FADE: f32 = 0.005;

/// The note that [`render`] plays.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Note {
    /// The key: 60.0 is middle C, and a fraction is a fraction of a semitone. It is brought into 0 to 127.
    pub key: f32,
    /// How hard it is struck, above 0 and up to 1.
    pub velocity: f32,
    /// How long the key is down, in seconds. Give 0 for a drum: it rings out by itself.
    pub held: f32,
    /// The most seconds of sound, counted from the key going down and brought into 0 to [`LONGEST`]. A sound
    /// that is longer is faded out there.
    pub most: f32,
}

/// Plays one `note` of `voice` at `rate` Hz and gives its samples, left and right.
///
/// - `voice` is put back to silence first with [`Voice::reset`]. A new voice gives the same samples every time.
///   A used one may not: an oscillator keeps its phase and a noise goes on.
/// - `rate` is brought into 4 000 to 768 000. Make the voice with the same rate.
/// - `controls` is one value for every control of the voice's table, in the table's order. The crate's drums
///   take a missing one as its default.
/// - The result is empty if the key or the velocity is not a number, or the velocity is 0 or less. A time that
///   is not a number counts as 0.
/// - If the voice gives a sample that is not a number, the sound ends before it.
///
/// This allocates. It is for the time before audio starts, not for the audio thread.
///
/// ```
/// use cantrips_synth::{Hat, Note, render};
///
/// let mut hat = Hat::new(44_100, 0);
/// let note = Note { key: 42.0, velocity: 1.0, held: 0.0, most: 1.0 };
/// let [left, right] = render(&mut hat, 44_100, note, &[]);
/// assert_eq!(left.len(), right.len());
/// assert_eq!(left.last(), Some(&0.0));
/// ```
pub fn render<V: Voice>(voice: &mut V, rate: u32, note: Note, controls: &[f32]) -> [Vec<f32>; 2] {
    let rate = rate_in_range(rate);
    let (mut left, mut right) = (Vec::new(), Vec::new());
    if !note.key.is_finite() || note.velocity.is_nan() || note.velocity <= 0.0 {
        return [left, right];
    }
    let key = note.key.clamp(0.0, 127.0);
    let playing = Playing {
        key,
        pitch: key,
        hz: hz(key),
        velocity: note.velocity.min(1.0),
    };
    let frames = |seconds: f32| {
        if seconds.is_nan() {
            0
        } else {
            (seconds.clamp(0.0, LONGEST) * rate + 0.5) as usize
        }
    };
    let (held, most) = (frames(note.held), frames(note.most));

    voice.reset();
    voice.start(&playing);
    let mut ended = false;
    while left.len() < most && !ended {
        if left.len() == held {
            voice.release();
        }
        let [l, r] = voice.tick(&playing, controls);
        if !(l.is_finite() && r.is_finite()) {
            voice.reset();
            break;
        }
        left.push(l);
        right.push(r);
        ended = left.len() > held && voice.is_silent();
    }
    if left.len() < most {
        // The voice is silent from here on.
        left.push(0.0);
        right.push(0.0);
    } else {
        let fade = ((FADE * rate) as usize).clamp(1, left.len().max(1));
        let from = left.len() - fade.min(left.len());
        for side in [&mut left, &mut right] {
            for (n, sample) in side[from..].iter_mut().enumerate() {
                // From 1 down to 0 along a curve that is flat at both ends. The last sample gets 0.
                let t = (fade - 1 - n) as f32 / fade as f32;
                *sample *= t * t * (3.0 - 2.0 * t);
            }
        }
    }
    [left, right]
}
