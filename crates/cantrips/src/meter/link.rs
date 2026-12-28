//! A level that one thread writes and another reads, with no lock.
//!
//! A meter lives on the audio thread. The screen that shows it lives on another. [`level_link`] makes the two
//! ends of the way between them: a [`LevelWriter`] for the thread that measures, and a [`LevelReader`] for the
//! thread that shows.
//!
//! - **No peak is lost.** The writer keeps the larger one of its peak and the peak that still waits. The reader
//!   takes the peak and starts a new one in one step. So a look gives the highest sample since the look before,
//!   however many blocks went by in between and whichever thread was faster.
//! - **The RMS is the latest one.** It is an average over the last moments already, so an older one is of no use.
//!
//! ```
//! use cantrips::meter::{LevelConfig, LevelMeter, level_link};
//!
//! let (writer, reader) = level_link();
//!
//! // The audio thread, after each block:
//! let mut meter = LevelMeter::new(48_000, 1, LevelConfig::DEFAULT).unwrap();
//! meter.process(&[&[0.0, 0.5, -0.25]]).unwrap();
//! meter.write_to(&writer);
//!
//! // The thread that draws, whenever it draws:
//! assert!((reader.take_peak_db(0) + 6.02).abs() < 0.01);
//! assert_eq!(reader.take_peak_db(0), f32::NEG_INFINITY); // taken: a new peak has begun
//! ```
//!
//! No call locks, waits, allocates or asks the system for anything. Each is one atomic operation for each number.
//!
//! # How
//!
//! A level is kept as the bits of an `f32` that is not negative, in an `AtomicU32`. Such numbers are in the same
//! order as their bits read as a whole number, so "the larger of the two" can be done on the bits. That is said for
//! normal numbers in R. P. Brent and P. Zimmermann, "Modern Computer Arithmetic", Cambridge University Press, 2010,
//! section 3.1.5 "Encoding": "an integer comparison of two words [...] should give the same result as a
//! floating-point comparison". Zero and the numbers below the normal ones follow the same rule, and a test of this
//! crate checks them too.
//!
//! The writer's step is `AtomicU32::fetch_max` ("Finds the maximum of the current value and the argument `val`, and
//! sets the new value to the result"), and the reader's is `AtomicU32::swap` with zero ("Stores a value into the
//! atomic integer, returning the previous value"): the words of the Rust standard library's documentation. Each is
//! one step that nothing can come between. That is why no peak is lost and none is given twice.
//!
//! # Limits
//!
//! - It is made for one thread that writes and one that reads. With two readers each peak goes to one of them.
//! - The peak and the RMS, and the channels, are read one after the other. They can be from two blocks next to each
//!   other.
//! - The two ends share a small piece of memory, and the end that is dropped last frees it. Drop the writer on a
//!   thread that may free memory, or keep the reader until the audio has stopped.
//! - A target without atomic operations on 32 bits cannot build this.
//! - In a browser the tests have one thread: there the test with two threads is left out.

use alloc::sync::Arc;
use core::sync::atomic::{AtomicU32, Ordering};

use super::{LevelMeter, MAX_CHANNELS, amplitude_to_db};
use crate::math::sqrt;

/// What the two ends share: for each channel the peak that waits and the latest RMS, as the bits of floats that
/// are not negative.
#[derive(Debug, Default)]
struct Shared {
    peaks: [AtomicU32; MAX_CHANNELS],
    rms: [AtomicU32; MAX_CHANNELS],
}

/// The two ends of a level's way from the thread that measures to the thread that shows, for up to
/// [`MAX_CHANNELS`] channels. This allocates once: call it before audio starts.
pub fn level_link() -> (LevelWriter, LevelReader) {
    let shared = Arc::new(Shared::default());
    (
        LevelWriter {
            shared: Arc::clone(&shared),
        },
        LevelReader { shared },
    )
}

/// The bits of a level: its size, and infinity as the largest number there is. `None` for what is not a number.
fn bits(level: f32) -> Option<u32> {
    (!level.is_nan()).then(|| level.abs().min(f32::MAX).to_bits())
}

/// The end for the thread that measures. See [`level_link`].
#[derive(Debug)]
pub struct LevelWriter {
    shared: Arc<Shared>,
}

impl LevelWriter {
    /// Offers a peak: the size of a channel's largest sample, where 1 is full level. It is kept if it is larger than
    /// the peak that waits for the reader.
    ///
    /// A negative number counts by its size and infinity as the largest number there is. What is not a number, and
    /// a channel past [`MAX_CHANNELS`], is ignored.
    pub fn peak(&self, channel: usize, peak: f32) {
        if let (Some(waits), Some(peak)) = (self.shared.peaks.get(channel), bits(peak)) {
            waits.fetch_max(peak, Ordering::Relaxed);
        }
    }

    /// Sets a channel's RMS, where 1 is full level. It takes the place of the one before. The same rules as for
    /// [`peak`](Self::peak) hold for odd numbers.
    pub fn rms(&self, channel: usize, rms: f32) {
        if let (Some(latest), Some(rms)) = (self.shared.rms.get(channel), bits(rms)) {
            latest.store(rms, Ordering::Relaxed);
        }
    }
}

/// The end for the thread that shows. See [`level_link`].
#[derive(Debug)]
pub struct LevelReader {
    shared: Arc<Shared>,
}

impl LevelReader {
    /// The channel's highest sample since the last call, where 1 is full level, and 0 if none came. Starts a new
    /// peak. A channel that does not exist reads as 0.
    pub fn take_peak(&self, channel: usize) -> f32 {
        self.shared.peaks.get(channel).map_or(0.0, |waits| {
            f32::from_bits(waits.swap(0, Ordering::Relaxed))
        })
    }

    /// The same in dBFS, as [`LevelMeter::take_peak_db`] says it: no sound reads as negative infinity.
    pub fn take_peak_db(&self, channel: usize) -> f32 {
        amplitude_to_db(f64::from(self.take_peak(channel)))
    }

    /// The channel's latest RMS, where 1 is full level. A channel that does not exist reads as 0.
    pub fn rms(&self, channel: usize) -> f32 {
        self.shared
            .rms
            .get(channel)
            .map_or(0.0, |latest| f32::from_bits(latest.load(Ordering::Relaxed)))
    }

    /// The same in dBFS. It is within 0.00001 dB of [`LevelMeter::rms_db`], and negative infinity where that is.
    pub fn rms_db(&self, channel: usize) -> f32 {
        amplitude_to_db(f64::from(self.rms(channel)))
    }
}

impl LevelMeter {
    /// Hands the reading to another thread: each channel's highest sample since the last call of this or of
    /// [`take_peak_db`](Self::take_peak_db), and its RMS. Starts a new peak, as `take_peak_db` does.
    ///
    /// Call it on the audio thread after [`process`](Self::process). It does not lock, wait or allocate.
    pub fn write_to(&mut self, writer: &LevelWriter) {
        for (number, channel) in self.channels.iter_mut().enumerate() {
            writer.peak(number, core::mem::take(&mut channel.peak));
            writer.rms(number, sqrt(channel.mean_square(&self.steps)) as f32);
        }
    }
}
