//! Joins one sound to another at an exact frame, with no click.
//!
//! A cut between two sounds is a jump. A [`Join`] lets the second sound come in over a few milliseconds **before** the cut,
//! while the first one goes. On the cut itself the change is over, so a note that begins there keeps the whole of its attack.
//! It is used where a loop comes round and where one recording takes over from another.
//!
//! ```
//! use cantrips::join::Join;
//!
//! let (goes, comes) = (vec![0.5f32; 1_000], vec![-0.25f32; 1_000]);
//! let (join, cut) = (Join::new(48_000), 700);
//! let heard: Vec<f32> = (0..1_000)
//!     .map(|n| join.mix(goes[n], comes[n], cut - n as i64))
//!     .collect();
//! assert_eq!(heard[700 - 481], 0.5); // more than 10 ms before the cut, nothing of the second sound
//! assert_eq!(heard[700], -0.25); // from the cut on, nothing of the first
//! ```
//!
//! A sound that is joined to itself does not change, bit for bit.
//!
//! # Limits
//!
//! - The two gains add up to 1. That is right for two parts of the same sound. Two sounds whose waves are opposite to each
//!   other cancel out in the middle: two equal tones are then below half their level for a third of the join.
//! - It holds no samples. Whoever plays needs both sounds during the join, and keeps numbers that are none away from it.

/// The way from one sound to another, in the frames before a cut.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Join {
    frames: usize,
}

impl Join {
    /// How long [`Join::new`] is, in milliseconds.
    pub const MS: u32 = 10;

    /// A join of 10 ms at this sample rate.
    pub const fn new(sample_rate: u32) -> Join {
        let frames = (sample_rate as u64 * Join::MS as u64 + 500) / 1_000;
        Join::over(frames as usize)
    }

    /// A join over this many frames. 0 is a plain cut.
    pub const fn over(frames: usize) -> Join {
        Join { frames }
    }

    /// The same join where only `room` frames are left for it, as in a loop that is shorter than the join.
    pub const fn within(self, room: usize) -> Join {
        Join::over(if self.frames < room {
            self.frames
        } else {
            room
        })
    }

    /// How many frames before the cut the second sound begins to come in.
    pub const fn frames(self) -> usize {
        self.frames
    }

    /// The gain of the second sound, `before` frames before the cut: 0 before the join, 1 on the cut and after it. The first
    /// sound's gain is what is left of 1.
    ///
    /// It starts and ends flat, and only `+`, `−`, `×` and `÷` make it, so it is the same number on every platform.
    #[inline]
    pub fn gain(self, before: i64) -> f32 {
        if before <= 0 {
            return 1.0;
        }
        match usize::try_from(before) {
            Ok(before) if before <= self.frames => {
                smooth(((self.frames - before) as f32 + 0.5) / self.frames as f32)
            }
            _ => 0.0,
        }
    }

    /// One frame of the two together, `before` frames before the cut. Outside of the join it is the one sound or the other as
    /// it is, and inside it a frame that both have alike stays as it is. A sample that is no number is passed on.
    #[inline]
    pub fn mix(self, goes: f32, comes: f32, before: i64) -> f32 {
        if before <= 0 {
            return comes;
        }
        if before > self.frames as i64 {
            return goes;
        }
        goes + self.gain(before) * (comes - goes)
    }
}

/// How far a sound has come in, from 0 to 1, when `x` of the way is over. It starts and ends flat, and with the sound that
/// goes it adds up to 1.
pub(crate) fn smooth(x: f32) -> f32 {
    x * x * (3.0 - 2.0 * x)
}
