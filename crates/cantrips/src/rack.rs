//! A rack: up to sixteen effects in a row, with knobs by number, that can be changed while it plays.
//!
//! An effect is anything that implements [`Effect`]: it works on two sides in place and has numbered knobs, which its
//! table of [`Knob`]s describes. Ten are ready in a box, from [`make`]: a delay, a chorus, a filter with a sweep, a
//! drive, a tremolo, an equalizer of three bands, a compressor, a limiter, a reverb and a duck. [`Kind`] says what
//! the knobs of each are. Your own go in beside them.
//!
//! ```
//! use cantrips::rack::{Kind, Rack, make};
//!
//! let mut rack = Rack::new(48_000).unwrap();
//! rack.insert(0, make(Kind::Drive, 48_000).unwrap()).ok().unwrap();
//! rack.insert(1, make(Kind::Delay, 48_000).unwrap()).ok().unwrap();
//! // Knob 0 of the delay is its time in milliseconds.
//! assert_eq!(rack.knobs(1).unwrap()[0].name, "Time");
//! rack.set(1, 0, 250.0);
//!
//! let (mut left, mut right) = ([0.25_f32; 256], [0.25_f32; 256]);
//! rack.process(&mut left, &mut right).unwrap();
//! ```
//!
//! # Nothing clicks
//!
//! Each place in the rack has an amount from 0 to 1 that moves in 10 ms: what leaves the place is the sound before
//! the effect plus that amount of what the effect changed.
//!
//! - **Bypass** moves the amount to 0, and back to 1. A bypassed effect is not run, and it is emptied, so no old echo
//!   comes back with it. (One that delays keeps the sound that is on its way through it: see below.)
//! - **A change of order** is numbered at once and heard 10 ms later. Whatever is moved or removed fades out where it
//!   is. Then the new order holds, and what was moved or inserted fades in. So `set(at, ..)` right after
//!   [`move_to`](Rack::move_to) already means the new place.
//! - **Before the first frame,** and after [`reset`](Rack::reset), everything holds at once. A rendering starts with
//!   the whole chain.
//!
//! # A second input
//!
//! A rack can hear a second sound that it does not change: the **key**. [`Rack::process_with_key`] hands it to every
//! effect, frame for frame with the sound. Most effects do not listen, and give the same bits with a key and
//! without one. The duck listens: it turns its own sound down while the key is loud, as a bass makes room for a
//! kick.
//!
//! ```
//! use cantrips::rack::{Kind, Rack, make};
//!
//! let mut bass_rack = Rack::new(48_000).unwrap();
//! bass_rack.insert(0, make(Kind::Duck, 48_000).unwrap()).ok().unwrap();
//!
//! let kick = [0.9_f32; 256];
//! let (mut left, mut right) = ([0.25_f32; 256], [0.25_f32; 256]);
//! bass_rack.process_with_key(&mut left, &mut right, &kick).unwrap();
//! assert!(left[255] < 0.2);
//! ```
//!
//! There is one key for a rack, with one channel: add the two sides of a stereo source and halve. Which sound it is,
//! the app decides. Take it after the source's own effects and before its fader, so that a kick that is turned down
//! in the mix still makes the same room. The key must be of the same frames as the sound: a key that comes a block
//! late ducks a block late.
//!
//! # Nothing is made or dropped while it plays
//!
//! [`insert`](Rack::insert) takes an effect that is finished, with its memory. A removed effect waits in the rack until
//! [`take_removed`](Rack::take_removed) hands it back: drop it where memory may be given back. [`process`](Rack::process)
//! and the calls that change the chain allocate nothing.
//!
//! The rack has room for sixteen effects in the chain and for sixteen more that were removed: those that still fade
//! out, and those that wait to be handed back. So a full rack can have one removed and another inserted at once, while
//! the old one fades. When there is no room, `insert` answers at once with an error that gives the effect back. It
//! never waits.
//!
//! # How late the sound is
//!
//! [`Rack::latency`] says by how many frames the rack delays the sound: the sum over its effects. Of the ten only the
//! limiter delays, by the 5 ms it looks ahead (the drive is half a sample late and says 0). The figure changes only
//! when an effect that delays is put in or taken out. **Bypass keeps the time:** an effect that delays lets the sound
//! through as late while it is switched off, and while it fades the sound before it is made as late as its own, so the
//! two are mixed in step. When it is switched on again it first runs unheard for as long as it delays, and then fades
//! in. **Putting in, moving or taking out** such an effect while the rack plays also fades over 10 ms between the
//! undelayed sound and the delayed sound, with no silence gap and no jump: when it comes in (or arrives at a new
//! place) it first runs unheard for as long as it delays so its buffers hold the sound of now, and then fades in. An
//! effect of your own that delays has to implement [`Effect::delay`] for this.
//!
//! # What is not done
//!
//! - **An effect of your own that says it delays and does not implement [`Effect::delay`]** is early by that much
//!   while it is switched off, and its fade mixes two sounds that are out of step.
//! - The key has no place of its own in the chain, no knobs and no delay: every effect hears the same one, as it was
//!   given. An effect cannot listen to the sound of another rack by itself, and nothing looks ahead in the key.
//! - Tempo is not known here. Whoever holds the song turns a note value into milliseconds or Hz and sets the knob.

mod effects;

pub use effects::{Kind, make};

use alloc::boxed::Box;
use core::error::Error;
use core::fmt;

use crate::gain::{DEFAULT_GLIDE_MS, Glide};
use crate::math::floorf;

/// The most effects in a rack.
pub const MOST: usize = 16;
/// Places for effects: those in the rack, and as many that were removed and wait to be handed back.
const SLOTS: usize = 2 * MOST;
/// Frames worked on at a time. It does not change the output.
const CHUNK: usize = 64;

/// One knob of an effect: what it is called, and what it can be set to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Knob {
    /// A name for people, such as "Feedback".
    pub name: &'static str,
    /// What its numbers count: "Hz", "ms", "dB", or nothing for a part of the whole from 0 to 1 and for a choice.
    pub unit: &'static str,
    /// The lowest value.
    pub from: f32,
    /// The highest value.
    pub to: f32,
    /// The value a new effect has.
    pub start: f32,
    /// It takes whole numbers only: a choice, such as a shape, or off and on.
    pub whole: bool,
}

impl Knob {
    /// A knob that turns smoothly from `from` to `to`.
    #[must_use]
    pub const fn new(
        name: &'static str,
        unit: &'static str,
        from: f32,
        to: f32,
        start: f32,
    ) -> Self {
        Self {
            name,
            unit,
            from,
            to,
            start,
            whole: false,
        }
    }

    /// A choice of `count` things, numbered from 0.
    #[must_use]
    pub const fn choice(name: &'static str, count: u8, start: u8) -> Self {
        Self {
            name,
            unit: "",
            from: 0.0,
            to: (count - 1) as f32,
            start: start as f32,
            whole: true,
        }
    }

    /// `value` as this knob can hold it: within its range, and a whole number for a choice. `None` for a value that is
    /// not a number.
    #[must_use]
    pub fn held(&self, value: f32) -> Option<f32> {
        if value.is_nan() {
            return None;
        }
        let value = value.clamp(self.from, self.to);
        Some(if self.whole {
            floorf(value + 0.5)
        } else {
            value
        })
    }
}

/// Something that can stand in a [`Rack`].
///
/// It must not allocate, lock or wait in [`process`](Self::process), [`set`](Self::set) and [`reset`](Self::reset), and
/// its output must not depend on how the sound is cut into blocks. Its knobs should move without a click: the rack
/// passes a new value on at once.
pub trait Effect: Send {
    /// Its knobs. Knob `n` of [`set`](Self::set) and [`get`](Self::get) is the `n`th of them.
    fn knobs(&self) -> &'static [Knob];

    /// Sets a knob. A value outside the knob's range is brought into it. A knob that does not exist is ignored.
    fn set(&mut self, knob: usize, value: f32);

    /// What a knob is set to, or 0 for a knob that does not exist.
    fn get(&self, knob: usize) -> f32;

    /// Works on both sides in place. They have the same length.
    fn process(&mut self, left: &mut [f32], right: &mut [f32]);

    /// Works on both sides in place while it hears `key`: another sound, of the same length, with no NaN or
    /// infinity in it. See [`Rack::process_with_key`].
    ///
    /// An effect that does not listen leaves this as it is: then it is [`process`](Self::process). One that
    /// listens must, in `process`, do what it does for a silent key.
    fn process_with_key(&mut self, left: &mut [f32], right: &mut [f32], key: &[f32]) {
        let _ = key;
        self.process(left, right);
    }

    /// Forgets the sound that is still in it. The knobs stay.
    fn reset(&mut self);

    /// By how many frames it delays the sound. Most effects do not. The rack reads it once, when the effect is
    /// put in.
    fn latency(&self) -> usize {
        0
    }

    /// Makes the sound as late as [`process`](Self::process) makes it, and changes nothing else. An effect whose
    /// [`latency`](Self::latency) is not 0 has to do this, with memory of its own for that many frames; the
    /// others leave it as it is here, where it does nothing.
    ///
    /// The rack calls it with the sound that came in: alone while the effect is switched off, so that the time
    /// stays, and right after `process`, for the same frames, while the effect is on, so that a fade mixes two
    /// sounds that are in step. An effect that is switched off is not emptied by the rack as the others are,
    /// because this memory is in use. It can tell that it was passed over from a call of `delay` without one of
    /// `process` before it.
    fn delay(&mut self, left: &mut [f32], right: &mut [f32]) {
        let _ = (left, right);
    }
}

/// What can go wrong when creating or running a [`Rack`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum RackError {
    /// The sample rate is not within 4000 to 768000 Hz.
    SampleRate(u32),
    /// The two sides, or the sides and the key, do not have the same length.
    UnevenLengths,
}

impl fmt::Display for RackError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SampleRate(rate) => {
                write!(f, "sample rate {rate} Hz is not within 4000 to 768000 Hz")
            }
            Self::UnevenLengths => {
                write!(f, "the two sides and the key do not have the same length")
            }
        }
    }
}

impl Error for RackError {}

/// Where an effect is on its way through the rack.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    /// Heard at its place.
    Staying,
    /// Asked for, and not heard yet.
    Coming,
    /// Fading out, to be heard at another place.
    Moving,
    /// Fading out for good.
    Leaving,
    /// Out of the chain, waiting to be handed back.
    Gone,
}

struct Slot {
    effect: Box<dyn Effect>,
    /// How much of what the effect changes is heard, on its way, and where it was at the last frame.
    amount: Glide,
    now: f32,
    /// For an effect that delays: how much of its delayed path is heard over the undelayed sound (0 while it is
    /// entering or leaving, 1 while it stays). For an effect that does not delay this stays at 1 and is unused.
    presence: Glide,
    presence_now: f32,
    bypassed: bool,
    state: State,
    /// By how many frames the effect delays the sound, as it said when it was put in.
    late: usize,
    /// Frames for which the effect still runs unheard before it fades in: as many as it delays, so that what it
    /// holds when its fade begins is of now.
    warm: usize,
}

impl Slot {
    /// Where its amount belongs when nothing moves it.
    fn wanted(&self) -> f32 {
        if self.bypassed { 0.0 } else { 1.0 }
    }

    /// Its amount begins to move to where it belongs. An effect that delays and is not heard now runs unheard
    /// first, for as long as it delays.
    fn turn(&mut self) {
        let silent = self.now == 0.0 && !self.amount.is_moving();
        if self.late > 0 && silent && !self.bypassed {
            self.warm = self.late;
        } else {
            self.warm = 0;
            self.amount.set(self.wanted());
        }
    }
}

/// A glide that rests at `value`, and moves from there to what is set next.
pub(crate) fn resting(sample_rate: u32, value: f32) -> Glide {
    let mut glide = Glide::new(sample_rate, DEFAULT_GLIDE_MS, value);
    // A new glide takes its first value at once. This is that first step.
    glide.step();
    glide
}

/// Up to sixteen effects in a row. The module text says how it keeps from clicking.
pub struct Rack {
    sample_rate: u32,
    slots: [Option<Slot>; SLOTS],
    /// The effects by their numbers: the order that was asked for.
    asked: [usize; MOST],
    asked_len: usize,
    /// The order that is heard.
    heard: [usize; SLOTS],
    heard_len: usize,
    /// The order asked for is not the one heard yet, and for how many frames more.
    pending: bool,
    wait: usize,
    /// The frames of one fade.
    fade: usize,
    /// A frame was processed since the start or the last reset: until then every change holds at once.
    started: bool,
    /// The sound before an effect, for a place that fades.
    dry: [[f32; CHUNK]; 2],
    /// The undelayed sound before an effect that delays, when its presence fades or warms up.
    raw: [[f32; CHUNK]; 2],
    /// The key of the frames that are worked on, with silence for what is no number.
    key: [f32; CHUNK],
    faults: u64,
}

impl fmt::Debug for Rack {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Rack")
            .field("sample_rate", &self.sample_rate)
            .field("effects", &self.asked_len)
            .field("pending", &self.pending)
            .field("faults", &self.faults)
            .finish_non_exhaustive()
    }
}

impl Rack {
    /// An empty rack for a sample rate in Hz.
    ///
    /// # Errors
    ///
    /// [`RackError::SampleRate`] for a rate that is not within 4000 to 768000 Hz.
    pub fn new(sample_rate: u32) -> Result<Self, RackError> {
        if !(crate::MIN_RATE..=crate::MAX_RATE).contains(&sample_rate) {
            return Err(RackError::SampleRate(sample_rate));
        }
        Ok(Self {
            sample_rate,
            slots: core::array::from_fn(|_| None),
            asked: [0; MOST],
            asked_len: 0,
            heard: [0; SLOTS],
            heard_len: 0,
            pending: false,
            wait: 0,
            // As a glide counts its frames.
            fade: (f64::from(DEFAULT_GLIDE_MS) * f64::from(sample_rate) / 1000.0 + 0.5) as usize,
            started: false,
            dry: [[0.0; CHUNK]; 2],
            raw: [[0.0; CHUNK]; 2],
            key: [0.0; CHUNK],
            faults: 0,
        })
    }

    /// How many effects are in the rack. One that was removed no longer counts, also while it still fades.
    #[must_use]
    pub fn len(&self) -> usize {
        self.asked_len
    }

    /// Whether the rack has no effect.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.asked_len == 0
    }

    /// Puts an effect at place `at`, counted from 0; a place beyond the end is the end. Those from there on move one
    /// place on. It fades in.
    ///
    /// # Errors
    ///
    /// Gives the effect back if the rack has [`MOST`] effects already, or if as many removed ones wait for
    /// [`take_removed`](Self::take_removed).
    pub fn insert(&mut self, at: usize, effect: Box<dyn Effect>) -> Result<(), Box<dyn Effect>> {
        let free = self.slots.iter().position(Option::is_none);
        let (Some(free), true) = (free, self.asked_len < MOST) else {
            return Err(effect);
        };
        let at = at.min(self.asked_len);
        let late = effect.latency();
        let (amount, now, presence, presence_now) = if late > 0 {
            // For a delaying effect, `presence` fades the whole delayed path in/out over the undelayed sound,
            // while `amount` controls wet vs bypassed-delayed (both delayed by `late` frames).
            (
                resting(self.sample_rate, 1.0),
                1.0,
                resting(self.sample_rate, 0.0),
                0.0,
            )
        } else {
            (
                resting(self.sample_rate, 0.0),
                0.0,
                resting(self.sample_rate, 1.0),
                1.0,
            )
        };
        self.slots[free] = Some(Slot {
            effect,
            amount,
            now,
            presence,
            presence_now,
            bypassed: false,
            state: State::Coming,
            late,
            warm: 0,
        });
        self.asked.copy_within(at..self.asked_len, at + 1);
        self.asked[at] = free;
        self.asked_len += 1;
        self.changed();
        Ok(())
    }

    /// Takes the effect at place `at` out. It fades out first, and then waits for
    /// [`take_removed`](Self::take_removed). Returns false if there is no such place.
    pub fn remove(&mut self, at: usize) -> bool {
        if at >= self.asked_len {
            return false;
        }
        let index = self.asked[at];
        self.asked.copy_within(at + 1..self.asked_len, at);
        self.asked_len -= 1;
        if let Some(slot) = &mut self.slots[index] {
            if slot.state == State::Coming {
                // It was never heard.
                slot.state = State::Gone;
            } else if slot.late > 0 {
                slot.state = State::Leaving;
                slot.warm = 0;
                slot.presence.set(0.0);
            } else {
                slot.state = State::Leaving;
                slot.warm = 0;
                slot.amount.set(0.0);
            }
        }
        self.changed();
        true
    }

    /// Hands back an effect that was removed and has faded out, or `None` if there is none now. Call it until it
    /// gives `None`, where memory may be given back.
    pub fn take_removed(&mut self) -> Option<Box<dyn Effect>> {
        let gone = |slot: &Option<Slot>| matches!(slot, Some(slot) if slot.state == State::Gone);
        let place = self.slots.iter().position(gone)?;
        self.slots[place].take().map(|slot| slot.effect)
    }

    /// Moves the effect at place `from` to place `to`. Those between move one place towards where it was. Returns
    /// false if one of the two places does not exist.
    pub fn move_to(&mut self, from: usize, to: usize) -> bool {
        if from >= self.asked_len || to >= self.asked_len {
            return false;
        }
        if from == to {
            return true;
        }
        let index = self.asked[from];
        if from < to {
            self.asked.copy_within(from + 1..=to, from);
        } else {
            self.asked.copy_within(to..from, to + 1);
        }
        self.asked[to] = index;
        if let Some(slot) = &mut self.slots[index]
            && slot.state == State::Staying
        {
            slot.state = State::Moving;
            slot.warm = 0;
            if slot.late > 0 {
                slot.presence.set(0.0);
            } else {
                slot.amount.set(0.0);
            }
        }
        self.changed();
        true
    }

    /// Switches the effect at place `at` off (`true`) or on again, with a fade. Returns false if there is no such
    /// place.
    pub fn set_bypass(&mut self, at: usize, bypass: bool) -> bool {
        let (started, sample_rate) = (self.started, self.sample_rate);
        let Some(slot) = self.slot_mut(at) else {
            return false;
        };
        slot.bypassed = bypass;
        if slot.state == State::Staying {
            if started {
                if slot.late > 0 && slot.presence_now == 0.0 && !slot.presence.is_moving() {
                    // Still warming up before entering: record the new target without disturbing `warm`.
                    slot.amount = resting(sample_rate, slot.wanted());
                    slot.now = slot.wanted();
                } else {
                    slot.turn();
                }
            } else {
                slot.amount = resting(sample_rate, slot.wanted());
                slot.now = slot.wanted();
            }
        }
        true
    }

    /// Whether the effect at place `at` is switched off, or `None` if there is no such place.
    #[must_use]
    pub fn bypassed(&self, at: usize) -> Option<bool> {
        self.slot(at).map(|slot| slot.bypassed)
    }

    /// The knobs of the effect at place `at`, or `None` if there is no such place.
    #[must_use]
    pub fn knobs(&self, at: usize) -> Option<&'static [Knob]> {
        self.slot(at).map(|slot| slot.effect.knobs())
    }

    /// Sets a knob of the effect at place `at`. Returns false, and does nothing, if there is no such place or knob, or
    /// if `value` is not a number.
    pub fn set(&mut self, at: usize, knob: usize, value: f32) -> bool {
        let Some(slot) = self.slot_mut(at) else {
            return false;
        };
        if value.is_nan() || knob >= slot.effect.knobs().len() {
            return false;
        }
        slot.effect.set(knob, value);
        true
    }

    /// What a knob of the effect at place `at` is set to, or `None` if there is no such place or knob.
    #[must_use]
    pub fn get(&self, at: usize, knob: usize) -> Option<f32> {
        let slot = self.slot(at)?;
        (knob < slot.effect.knobs().len()).then(|| slot.effect.get(knob))
    }

    /// By how many frames the rack delays the sound: the sum over its effects, also those that are switched off.
    /// So it changes only when an effect is put in or taken out, and bypass keeps the time: an effect that delays
    /// lets the sound through as late while it is off ([`Effect::delay`]).
    #[must_use]
    pub fn latency(&self) -> usize {
        let live = self.asked[..self.asked_len].iter();
        live.filter_map(|index| self.slots[*index].as_ref())
            .map(|slot| slot.late)
            .sum()
    }

    /// How often an effect gave a value that is not a number. Its place then lets the sound pass as it came, for up
    /// to 64 frames, and the effect is emptied.
    #[must_use]
    pub fn faults(&self) -> u64 {
        self.faults
    }

    /// Processes both sides in place. NaN and infinity that come in count as silence.
    ///
    /// # Errors
    ///
    /// [`RackError::UnevenLengths`] if the two sides differ in length. Nothing has changed then.
    pub fn process(&mut self, left: &mut [f32], right: &mut [f32]) -> Result<(), RackError> {
        self.run(left, right, None)
    }

    /// Processes both sides in place while every effect hears `key`: another sound, one channel, frame for frame
    /// with the two sides. It is not changed. NaN and infinity in it count as silence. The module text says what
    /// a key is for.
    ///
    /// An effect that listens hears silence in a call of [`process`](Self::process).
    ///
    /// # Errors
    ///
    /// [`RackError::UnevenLengths`] if the two sides and the key do not all have the same length. Nothing has
    /// changed then.
    pub fn process_with_key(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        key: &[f32],
    ) -> Result<(), RackError> {
        if key.len() != left.len() {
            return Err(RackError::UnevenLengths);
        }
        self.run(left, right, Some(key))
    }

    fn run(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        key: Option<&[f32]>,
    ) -> Result<(), RackError> {
        if left.len() != right.len() {
            return Err(RackError::UnevenLengths);
        }
        let mut done = 0;
        while done < left.len() {
            if self.pending && self.wait == 0 {
                self.settle();
            }
            self.started = true;
            let mut frames = CHUNK.min(left.len() - done);
            if self.pending {
                // The new order begins on its exact frame, however the sound is cut into blocks.
                frames = frames.min(self.wait);
                self.wait -= frames;
            }
            let to = done + frames;
            let key = key.map(|key| &key[done..to]);
            self.chunk(&mut left[done..to], &mut right[done..to], key);
            done = to;
        }
        if self.pending && self.wait == 0 {
            // The fades have ended with this block: what was removed can be handed back now.
            self.settle();
        }
        Ok(())
    }

    /// Empties every effect and lets every change that is on its way hold at once. The effects and their knobs stay.
    pub fn reset(&mut self) {
        self.started = false;
        self.settle();
        for slot in self.slots.iter_mut().flatten() {
            slot.effect.reset();
        }
    }

    fn slot(&self, at: usize) -> Option<&Slot> {
        let index = *self.asked[..self.asked_len].get(at)?;
        self.slots[index].as_ref()
    }

    fn slot_mut(&mut self, at: usize) -> Option<&mut Slot> {
        let index = *self.asked[..self.asked_len].get(at)?;
        self.slots[index].as_mut()
    }

    /// The order was changed: what must fade out gets the time of a fade.
    fn changed(&mut self) {
        if self.started {
            self.pending = true;
            self.wait = self.fade;
        } else {
            // Nothing was heard yet, so nothing has to fade.
            self.settle();
        }
    }

    /// The order asked for becomes the order heard. What left is gone, and what moved or came begins to fade in.
    fn settle(&mut self) {
        for slot in self.slots.iter_mut().flatten() {
            match slot.state {
                State::Leaving => {
                    slot.state = State::Gone;
                    if slot.late > 0 {
                        // The others were emptied when their fade ended. This one held the sound on its way.
                        slot.effect.reset();
                    }
                }
                State::Moving => {
                    slot.state = State::Staying;
                    if slot.late > 0 {
                        slot.effect.reset();
                        slot.warm = slot.late;
                        slot.presence = resting(self.sample_rate, 0.0);
                        slot.presence_now = 0.0;
                        slot.amount = resting(self.sample_rate, slot.wanted());
                        slot.now = slot.wanted();
                    } else {
                        slot.turn();
                    }
                }
                State::Coming => {
                    slot.state = State::Staying;
                    if slot.late > 0 {
                        slot.warm = slot.late;
                        slot.presence = resting(self.sample_rate, 0.0);
                        slot.presence_now = 0.0;
                        slot.amount = resting(self.sample_rate, slot.wanted());
                        slot.now = slot.wanted();
                    } else {
                        slot.turn();
                    }
                }
                State::Staying | State::Gone => {}
            }
            if !self.started && slot.state == State::Staying {
                slot.amount = resting(self.sample_rate, slot.wanted());
                slot.now = slot.wanted();
                slot.presence = resting(self.sample_rate, 1.0);
                slot.presence_now = 1.0;
                slot.warm = 0;
            }
        }
        self.heard[..self.asked_len].copy_from_slice(&self.asked[..self.asked_len]);
        self.heard_len = self.asked_len;
        self.pending = false;
        self.wait = 0;
    }

    /// Up to [`CHUNK`] frames through the effects in the order that is heard.
    fn chunk(&mut self, left: &mut [f32], right: &mut [f32], key: Option<&[f32]>) {
        for sample in left.iter_mut().chain(right.iter_mut()) {
            if !sample.is_finite() {
                *sample = 0.0;
            }
        }
        let frames = left.len();
        let Self {
            slots,
            heard,
            heard_len,
            dry,
            raw,
            key: heard_key,
            faults,
            ..
        } = self;
        // The key as the effects hear it: a copy, in which what is no number is silence.
        let key = key.map(|key| {
            for (heard, sample) in heard_key.iter_mut().zip(key) {
                *heard = if sample.is_finite() { *sample } else { 0.0 };
            }
            &heard_key[..frames]
        });
        let [dry_left, dry_right] = dry;
        let (dry_left, dry_right) = (&mut dry_left[..frames], &mut dry_right[..frames]);
        let [raw_left, raw_right] = raw;
        let (raw_left, raw_right) = (&mut raw_left[..frames], &mut raw_right[..frames]);
        for index in &heard[..*heard_len] {
            let Some(slot) = &mut slots[*index] else {
                continue;
            };
            let (mut left, mut right, mut key) = (&mut left[..], &mut right[..], key);
            if slot.warm > 0 {
                // It hears the sound before it is heard itself. What it makes of it is thrown away.
                let run = slot.warm.min(frames);
                let (now_left, rest_left) = core::mem::take(&mut left).split_at_mut(run);
                let (now_right, rest_right) = core::mem::take(&mut right).split_at_mut(run);
                let (now_key, rest_key) = match key {
                    Some(k) => (Some(&k[..run]), Some(&k[run..])),
                    None => (None, None),
                };
                let entering = slot.presence_now == 0.0 && !slot.presence.is_moving();
                if entering {
                    // Coming in or arriving at a new place: prime both the effect and its delay buffer, while
                    // passing the undelayed sound through untouched until warmup ends.
                    if !slot.bypassed {
                        let (unheard_left, unheard_right) =
                            (&mut dry_left[..run], &mut dry_right[..run]);
                        unheard_left.copy_from_slice(now_left);
                        unheard_right.copy_from_slice(now_right);
                        match now_key {
                            Some(k) => {
                                slot.effect.process_with_key(unheard_left, unheard_right, k);
                            }
                            None => slot.effect.process(unheard_left, unheard_right),
                        }
                    }
                    let (primed_left, primed_right) = (&mut raw_left[..run], &mut raw_right[..run]);
                    primed_left.copy_from_slice(now_left);
                    primed_right.copy_from_slice(now_right);
                    slot.effect.delay(primed_left, primed_right);
                    slot.warm -= run;
                    if slot.warm == 0 {
                        slot.presence.set(1.0);
                    }
                } else {
                    let (unheard_left, unheard_right) =
                        (&mut dry_left[..run], &mut dry_right[..run]);
                    unheard_left.copy_from_slice(now_left);
                    unheard_right.copy_from_slice(now_right);
                    match now_key {
                        Some(k) => {
                            slot.effect.process_with_key(unheard_left, unheard_right, k);
                        }
                        None => slot.effect.process(unheard_left, unheard_right),
                    }
                    slot.effect.delay(now_left, now_right);
                    slot.warm -= run;
                    if slot.warm == 0 {
                        slot.amount.set(slot.wanted());
                    }
                }
                (left, right, key) = (rest_left, rest_right, rest_key);
            }
            let frames = left.len();
            if frames == 0 {
                continue;
            }
            let presence_moving = slot.late > 0 && slot.presence.is_moving();
            if slot.late > 0 && slot.presence_now == 0.0 && !presence_moving {
                // Removed during entry warmup: leave the undelayed sound untouched.
                continue;
            }
            let mut presences = [slot.presence_now; CHUNK];
            if presence_moving {
                raw_left[..frames].copy_from_slice(left);
                raw_right[..frames].copy_from_slice(right);
                for presence in &mut presences[..frames] {
                    *presence = slot.presence.step();
                    slot.presence_now = *presence;
                }
            }
            let moving = slot.amount.is_moving();
            if slot.now == 0.0 && !moving {
                if slot.late > 0 {
                    slot.effect.delay(left, right);
                }
            } else {
                // The amount at each frame, and for how many frames the effect is heard at all: it runs for those and
                // no longer, so a fade that ends within these frames ends there, however the sound is cut into blocks.
                let mut amounts = [slot.now; CHUNK];
                let mut run = frames;
                if moving {
                    run = 0;
                    for (frame, amount) in amounts[..frames].iter_mut().enumerate() {
                        *amount = slot.amount.step();
                        slot.now = *amount;
                        if *amount != 0.0 {
                            run = frame + 1;
                        }
                    }
                }
                let (left, after_left) = left.split_at_mut(run);
                let (right, after_right) = right.split_at_mut(run);
                let (dry_left, dry_right) = (&mut dry_left[..run], &mut dry_right[..run]);
                dry_left.copy_from_slice(left);
                dry_right.copy_from_slice(right);
                match key {
                    Some(key) => slot.effect.process_with_key(left, right, &key[..run]),
                    None => slot.effect.process(left, right),
                }
                if slot.late > 0 {
                    // The sound that came in, as late as the effect's own: for the fade, and for when it is switched off.
                    slot.effect.delay(dry_left, dry_right);
                    if !after_left.is_empty() {
                        slot.effect.delay(after_left, after_right);
                    }
                }
                if left.iter().chain(right.iter()).any(|x| !x.is_finite()) {
                    left.copy_from_slice(dry_left);
                    right.copy_from_slice(dry_right);
                    slot.effect.reset();
                    *faults += 1;
                } else if moving {
                    let wet = left.iter_mut().zip(right.iter_mut());
                    let dry = dry_left.iter().zip(dry_right.iter());
                    for (((left, right), (dry_left, dry_right)), amount) in
                        wet.zip(dry).zip(amounts)
                    {
                        // At 1 the amount changes no bit, so the frame on which a fade in ends is not heard. A fade out
                        // ends before the frame at 0: the effect is not run for that one.
                        if amount != 1.0 {
                            *left = *dry_left + amount * (*left - *dry_left);
                            *right = *dry_right + amount * (*right - *dry_right);
                        }
                    }
                }
                if slot.now == 0.0 && !slot.amount.is_moving() && slot.late == 0 {
                    // Switched off or on its way out: no old sound waits in it. One that delays holds the sound that
                    // is on its way and is left as it is.
                    slot.effect.reset();
                }
            }
            if presence_moving {
                let delayed = left.iter_mut().zip(right.iter_mut());
                let raw = raw_left[..frames].iter().zip(raw_right[..frames].iter());
                for (((left, right), (raw_left, raw_right)), presence) in
                    delayed.zip(raw).zip(presences)
                {
                    if presence != 1.0 {
                        *left = *raw_left + presence * (*left - *raw_left);
                        *right = *raw_right + presence * (*right - *raw_right);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::*;
    use std::vec;

    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use crate::chorus::{Chorus, ChorusConfig};
    use crate::drive::{Drive, DriveConfig};

    static ONE: [Knob; 1] = [Knob::new("Value", "", -100.0, 100.0, 0.0)];

    #[derive(Clone, Copy, PartialEq)]
    enum What {
        /// Multiplies by its knob.
        Times,
        /// Adds its knob.
        Plus,
        /// Delays by three frames and then multiplies by its knob.
        Late,
        /// Gives no number while its knob is above 0.
        Bad,
    }

    /// What was done to a probe.
    #[derive(Default)]
    struct Seen {
        frames: AtomicUsize,
        resets: AtomicUsize,
    }

    struct Probe {
        what: What,
        value: f32,
        seen: Arc<Seen>,
        /// For the one that delays: the last three frames of each side, for `process` and for `delay`, and where
        /// the oldest of them is.
        held: [[[f32; 3]; 2]; 2],
        oldest: [usize; 2],
    }

    impl Probe {
        /// Makes the sound three frames late with memory `which`.
        fn late(&mut self, which: usize, left: &mut [f32], right: &mut [f32]) {
            let (held, oldest) = (&mut self.held[which], &mut self.oldest[which]);
            for (left, right) in left.iter_mut().zip(right.iter_mut()) {
                std::mem::swap(left, &mut held[0][*oldest]);
                std::mem::swap(right, &mut held[1][*oldest]);
                *oldest = (*oldest + 1) % 3;
            }
        }
    }

    impl Effect for Probe {
        fn knobs(&self) -> &'static [Knob] {
            &ONE
        }

        fn set(&mut self, knob: usize, value: f32) {
            if knob == 0 {
                self.value = value;
            }
        }

        fn get(&self, knob: usize) -> f32 {
            if knob == 0 { self.value } else { 0.0 }
        }

        fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
            self.seen.frames.fetch_add(left.len(), Ordering::Relaxed);
            if self.what == What::Late {
                self.late(0, left, right);
            }
            for sample in left.iter_mut().chain(right.iter_mut()) {
                *sample = match self.what {
                    What::Times | What::Late => *sample * self.value,
                    What::Plus => *sample + self.value,
                    What::Bad if self.value > 0.0 => f32::NAN,
                    What::Bad => *sample,
                };
            }
        }

        fn reset(&mut self) {
            self.seen.resets.fetch_add(1, Ordering::Relaxed);
            self.held = [[[0.0; 3]; 2]; 2];
        }

        fn latency(&self) -> usize {
            if self.what == What::Late { 3 } else { 0 }
        }

        fn delay(&mut self, left: &mut [f32], right: &mut [f32]) {
            if self.what == What::Late {
                self.late(1, left, right);
            }
        }
    }

    fn probe(what: What, value: f32) -> (Box<dyn Effect>, Arc<Seen>) {
        let seen = Arc::new(Seen::default());
        let probe = Probe {
            what,
            value,
            seen: Arc::clone(&seen),
            held: [[[0.0; 3]; 2]; 2],
            oldest: [0; 2],
        };
        (Box::new(probe), seen)
    }

    fn times(value: f32) -> Box<dyn Effect> {
        probe(What::Times, value).0
    }

    fn plus(value: f32) -> Box<dyn Effect> {
        probe(What::Plus, value).0
    }

    /// A rack at 48 kHz with these effects, in this order.
    fn rack(effects: Vec<Box<dyn Effect>>) -> Rack {
        let mut rack = Rack::new(48_000).unwrap();
        for effect in effects {
            assert!(rack.insert(usize::MAX, effect).is_ok());
        }
        rack
    }

    /// What a steady `input` on both sides comes out as over `frames` frames.
    fn run(rack: &mut Rack, input: f32, frames: usize) -> Vec<f32> {
        let (mut left, mut right) = (vec![input; frames], vec![input; frames]);
        for (l, r) in left.chunks_mut(100).zip(right.chunks_mut(100)) {
            rack.process(l, r).unwrap();
        }
        assert_eq!(left, right);
        left
    }

    /// The largest step between two samples.
    fn step(samples: &[f32]) -> f32 {
        samples
            .windows(2)
            .fold(0.0, |most, w| most.max((w[1] - w[0]).abs()))
    }

    /// Noise between -1 and 1, made with whole numbers.
    fn noises(seed: u64, frames: usize) -> Vec<f32> {
        let mut seed = seed;
        let mut next = || {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (seed >> 40) as f32 / 8_388_608.0 - 1.0
        };
        (0..frames).map(|_| next()).collect()
    }

    fn bits(samples: &[f32]) -> Vec<u32> {
        samples.iter().map(|x| x.to_bits()).collect()
    }

    /// A fade of the 10 ms takes 480 frames, and the level moves by no more than this from one frame to the next.
    const FADE: usize = 480;
    const SMOOTH: f32 = 1.5 / FADE as f32 + 1e-5;

    #[test]
    fn an_empty_rack_lets_the_sound_pass_as_it_is() {
        let mut rack = rack(vec![]);
        assert!(rack.is_empty());
        let mut left = [0.5, -0.25, f32::NAN, f32::INFINITY];
        let mut right = [1.0, f32::NEG_INFINITY, 0.125, 0.0];
        rack.process(&mut left, &mut right).unwrap();
        assert_eq!(
            (left, right),
            ([0.5, -0.25, 0.0, 0.0], [1.0, 0.0, 0.125, 0.0])
        );
        assert_eq!((rack.latency(), rack.faults(), rack.len()), (0, 0, 0));
        assert!(rack.take_removed().is_none());
    }

    #[test]
    fn before_the_first_frame_the_whole_chain_holds_at_once() {
        // Twice the sound, then one more: the order can be told from the number that comes out.
        let mut rack = rack(vec![times(2.0), plus(1.0)]);
        assert_eq!(run(&mut rack, 1.0, 4), [3.0; 4]);
        // After a reset every change holds at once again.
        rack.reset();
        assert!(rack.move_to(0, 1));
        assert_eq!(run(&mut rack, 1.0, 4), [4.0; 4]);
        rack.reset();
        assert!(rack.set_bypass(0, true));
        assert_eq!(run(&mut rack, 1.0, 4), [2.0; 4]);
        rack.reset();
        assert!(rack.remove(1));
        assert!(
            rack.take_removed().is_some(),
            "handed back at once: nothing has to fade"
        );
        assert_eq!(run(&mut rack, 1.0, 4), [1.0; 4]);
        rack.reset();
        assert!(rack.set_bypass(0, false));
        assert!(rack.insert(0, times(5.0)).is_ok());
        assert_eq!(run(&mut rack, 1.0, 4), [6.0; 4]);
    }

    #[test]
    fn an_effect_put_in_while_it_plays_fades_in() {
        let mut rack = rack(vec![]);
        run(&mut rack, 0.0, 10);
        assert!(rack.insert(0, plus(1.0)).is_ok());
        assert_eq!(rack.len(), 1);
        // One more than silence: what comes out is how much of the effect is heard.
        let heard = run(&mut rack, 0.0, 3 * FADE);
        assert_eq!(
            heard[..FADE],
            [0.0; FADE],
            "the new order holds 10 ms later"
        );
        assert!(heard[FADE] > 0.0 && heard[FADE] < 0.001);
        assert!(heard.windows(2).all(|w| w[0] <= w[1]));
        assert!(heard[2 * FADE - 2] < 1.0);
        assert_eq!(heard[2 * FADE - 1..], [1.0; FADE + 1]);
        assert!(step(&heard) < SMOOTH, "{}", step(&heard));
    }

    #[test]
    fn an_effect_taken_out_fades_out_and_is_handed_back_afterwards() {
        let (effect, seen) = probe(What::Plus, 1.0);
        let mut rack = rack(vec![effect]);
        assert_eq!(run(&mut rack, 0.0, 10), [1.0; 10]);
        assert!(rack.remove(0));
        assert!(!rack.remove(0), "it is not numbered any more");
        assert_eq!(rack.len(), 0);
        let mut heard = vec![1.0];
        heard.extend(run(&mut rack, 0.0, FADE - 1));
        assert!(rack.take_removed().is_none(), "it still fades");
        heard.extend(run(&mut rack, 0.0, FADE));
        assert!(heard[1] < 1.0 && heard[1] > 0.999);
        assert!(heard.windows(2).all(|w| w[0] >= w[1]));
        assert!(heard[FADE - 1] > 0.0);
        assert_eq!(heard[FADE..], [0.0; FADE]);
        assert!(step(&heard) < SMOOTH, "{}", step(&heard));
        // It ran while it was heard and no longer. The fade's last frame is the sound before it already.
        assert_eq!(seen.frames.load(Ordering::Relaxed), 10 + FADE - 1);
        assert!(rack.take_removed().is_some());
        assert!(rack.take_removed().is_none());
    }

    #[test]
    fn a_new_order_is_numbered_at_once_and_heard_after_a_fade() {
        let mut rack = rack(vec![times(2.0), plus(1.0)]);
        let mut heard = run(&mut rack, 1.0, 10);
        assert!(rack.move_to(0, 1));
        // The numbers mean the new order already.
        assert_eq!((rack.get(0, 0), rack.get(1, 0)), (Some(1.0), Some(2.0)));
        heard.extend(run(&mut rack, 1.0, 3 * FADE));
        // Twice and one more is 3. The doubling fades out where it was, down to 2; then one more and twice fades
        // in, up to 4. The one more is heard all the time.
        assert_eq!(heard[..10], [3.0; 10]);
        assert!(heard[10] < 3.0 && heard[10] > 2.999);
        assert_eq!(heard[10 + FADE - 1], 2.0);
        assert!(heard[10 + FADE] > 2.0 && heard[10 + FADE] < 2.001);
        assert_eq!(heard[10 + 2 * FADE - 1..], [4.0; FADE + 1]);
        assert!(heard[10..10 + FADE].windows(2).all(|w| w[0] >= w[1]));
        assert!(heard[10 + FADE..].windows(2).all(|w| w[0] <= w[1]));
        assert!(step(&heard) < 2.5 * SMOOTH, "{}", step(&heard));
        // A knob set by the new number goes to the effect that is there now.
        assert!(rack.set(1, 0, 3.0));
        assert_eq!(run(&mut rack, 1.0, 2), [6.0; 2]);
        assert!(!rack.move_to(0, 2) && !rack.move_to(2, 0) && rack.move_to(1, 1));
    }

    #[test]
    fn bypass_fades_where_it_is_and_then_costs_nothing() {
        let (effect, seen) = probe(What::Plus, 1.0);
        let mut rack = rack(vec![effect]);
        run(&mut rack, 0.0, 10);
        let resets = seen.resets.load(Ordering::Relaxed);
        assert_eq!(rack.bypassed(0), Some(false));
        assert!(rack.set_bypass(0, true));
        assert_eq!(rack.bypassed(0), Some(true));
        let mut heard = vec![1.0];
        heard.extend(run(&mut rack, 0.0, FADE));
        assert!(heard[1] < 1.0, "it begins at once");
        assert_eq!(heard[FADE], 0.0);
        assert!(heard.windows(2).all(|w| w[0] >= w[1]) && step(&heard) < SMOOTH);
        // Switched off it is not run, and it was emptied. It ran while it was heard and not one frame more: the
        // fade's last frame is the sound before it already.
        let ran = seen.frames.load(Ordering::Relaxed);
        assert_eq!(ran, 10 + FADE - 1);
        assert_eq!(run(&mut rack, 0.0, 1_000), [0.0; 1_000]);
        assert_eq!(seen.frames.load(Ordering::Relaxed), ran);
        assert_eq!(seen.resets.load(Ordering::Relaxed), resets + 1);
        // And on again.
        assert!(rack.set_bypass(0, false));
        let mut heard = vec![0.0];
        heard.extend(run(&mut rack, 0.0, FADE + 5));
        assert!(heard[1] > 0.0);
        assert_eq!(heard[FADE..], [1.0; 6]);
        assert!(heard.windows(2).all(|w| w[0] <= w[1]) && step(&heard) < SMOOTH);
        assert!(!rack.set_bypass(1, true));
        assert_eq!(rack.bypassed(1), None);
    }

    #[test]
    fn a_fade_ends_on_its_frame_wherever_the_blocks_are_cut() {
        for first in [1, 7, 33, 64, 100] {
            let (effect, seen) = probe(What::Plus, 1.0);
            let mut rack = rack(vec![effect]);
            let (mut left, mut right) = ([0.0_f32; 2_000], [0.0_f32; 2_000]);
            rack.process(&mut left[..first], &mut right[..first])
                .unwrap();
            assert!(rack.set_bypass(0, true));
            // One block in which the fade ends somewhere.
            rack.process(&mut left[first..], &mut right[first..])
                .unwrap();
            assert_eq!(
                seen.frames.load(Ordering::Relaxed),
                first + FADE - 1,
                "{first}"
            );
            assert_eq!(seen.resets.load(Ordering::Relaxed), 1, "{first}");
            assert!(
                left[first + FADE - 2] > 0.0 && left[first + FADE - 1] == 0.0,
                "{first}"
            );
            assert_eq!(
                left[first + FADE..],
                [0.0; 2_000][first + FADE..],
                "{first}"
            );
        }
    }

    #[test]
    fn knobs_are_set_by_place_and_number() {
        let mut rack = rack(vec![times(2.0), plus(1.0)]);
        assert_eq!(rack.knobs(1), Some(&ONE[..]));
        assert_eq!(rack.knobs(2), None);
        assert!(rack.set(0, 0, 7.0));
        assert_eq!((rack.get(0, 0), rack.get(1, 0)), (Some(7.0), Some(1.0)));
        assert_eq!(run(&mut rack, 1.0, 2), [8.0; 2]);
        // No such place, no such knob, no number: nothing happens.
        assert!(!rack.set(2, 0, 1.0) && !rack.set(0, 1, 1.0) && !rack.set(0, 0, f32::NAN));
        assert_eq!((rack.get(2, 0), rack.get(0, 1)), (None, None));
        assert_eq!(run(&mut rack, 1.0, 2), [8.0; 2]);

        let turn = Knob::new("Time", "ms", 1.0, 3_000.0, 375.0);
        assert_eq!(turn.held(0.0), Some(1.0));
        assert_eq!(turn.held(250.5), Some(250.5));
        assert_eq!(turn.held(f32::INFINITY), Some(3_000.0));
        assert_eq!(turn.held(f32::NAN), None);
        let choice = Knob::choice("Shape", 3, 1);
        assert_eq!(
            (choice.from, choice.to, choice.start, choice.whole),
            (0.0, 2.0, 1.0, true)
        );
        assert_eq!(
            [-1.0, 0.4, 0.5, 1.49, 7.0].map(|v| choice.held(v)),
            [0.0, 0.0, 1.0, 1.0, 2.0].map(Some)
        );
    }

    #[test]
    fn an_effect_that_gives_no_number_is_passed_by_and_counted() {
        let (bad, seen) = probe(What::Bad, 0.0);
        let mut rack = rack(vec![times(2.0), bad, plus(1.0)]);
        assert_eq!(run(&mut rack, 1.0, 100), [3.0; 100]);
        assert!(rack.set(1, 0, 1.0));
        // The sound before it goes on to the next effect.
        assert_eq!(run(&mut rack, 1.0, 300), [3.0; 300]);
        // Counted once for each stretch of up to 64 frames: two in a block of 100.
        assert_eq!(rack.faults(), 6);
        assert_eq!(seen.resets.load(Ordering::Relaxed), 6);
        // Also while its place fades.
        assert!(rack.set_bypass(1, true));
        assert_eq!(run(&mut rack, 1.0, 2 * FADE), [3.0; 2 * FADE]);
        assert!(rack.set(1, 0, 0.0));
        assert!(rack.set_bypass(1, false));
        assert_eq!(run(&mut rack, 1.0, 2 * FADE), [3.0; 2 * FADE]);
    }

    #[test]
    fn it_has_room_for_sixteen_and_for_sixteen_that_were_removed() {
        let mut rack = rack((0..MOST).map(|_| plus(1.0)).collect());
        assert_eq!(rack.len(), MOST);
        assert!(
            rack.insert(0, plus(1.0)).is_err(),
            "a seventeenth is given back"
        );
        run(&mut rack, 0.0, 1);
        // One out and another in at once, while the old one fades.
        assert!(rack.remove(0) && rack.insert(3, times(1.0)).is_ok());
        assert_eq!(rack.len(), MOST);
        // All sixteen out: the one that just came was never heard and is gone at once, sixteen fade. Seventeen
        // places are taken by what was removed, so fifteen more have room, and not one more.
        assert!((0..MOST).all(|_| rack.remove(0)));
        assert!((0..MOST - 1).all(|_| rack.insert(0, plus(1.0)).is_ok()));
        assert_eq!(rack.len(), MOST - 1);
        assert!(
            rack.insert(0, plus(1.0)).is_err(),
            "no room: an answer at once"
        );
        assert!(
            rack.take_removed().is_some(),
            "the one that was never heard"
        );
        assert!(rack.take_removed().is_none(), "the others still fade");
        run(&mut rack, 0.0, FADE);
        assert_eq!(
            (0..40).filter(|_| rack.take_removed().is_some()).count(),
            MOST
        );
        assert!(rack.insert(0, plus(1.0)).is_ok());
        assert_eq!(rack.len(), MOST);
    }

    #[test]
    fn what_cannot_be_is_refused() {
        for rate in [0, 3_999, 768_001, u32::MAX] {
            assert_eq!(Rack::new(rate).err(), Some(RackError::SampleRate(rate)));
            for &kind in Kind::ALL {
                assert_eq!(make(kind, rate).err(), Some(RackError::SampleRate(rate)));
            }
        }
        assert!(Rack::new(4_000).is_ok() && Rack::new(768_000).is_ok());
        let mut rack = rack(vec![times(2.0)]);
        let (mut left, mut right) = ([0.5f32; 8], [0.5f32; 7]);
        assert_eq!(
            rack.process(&mut left, &mut right),
            Err(RackError::UnevenLengths)
        );
        assert_eq!((left, right), ([0.5; 8], [0.5; 7]));
        assert!(!rack.remove(1));
        assert_eq!(
            RackError::SampleRate(7).to_string(),
            "sample rate 7 Hz is not within 4000 to 768000 Hz"
        );
    }

    fn late(value: f32) -> Box<dyn Effect> {
        probe(What::Late, value).0
    }

    #[test]
    fn its_delay_is_the_sum_over_its_effects_also_those_switched_off() {
        let mut rack = rack(vec![late(1.0), times(1.0), late(1.0)]);
        assert_eq!(rack.latency(), 6);
        rack.set_bypass(2, true);
        assert_eq!(rack.latency(), 6, "bypass keeps the time");
        rack.remove(0);
        assert_eq!(rack.latency(), 3);
        rack.remove(1);
        assert_eq!(rack.latency(), 0);
    }

    /// A sound that rises by one with every frame, played through `rack` from frame `from` on, in blocks of `block`.
    fn rising(rack: &mut Rack, from: usize, frames: usize, block: usize) -> Vec<f32> {
        let mut left: Vec<f32> = (from..from + frames).map(|n| 1.0 + n as f32).collect();
        let mut right = left.clone();
        for (l, r) in left.chunks_mut(block).zip(right.chunks_mut(block)) {
            rack.process(l, r).unwrap();
        }
        assert_eq!(left, right);
        left
    }

    /// What `rising` held three frames before frame `n`.
    fn before(n: usize) -> f32 {
        if n < 3 { 0.0 } else { (n - 2) as f32 }
    }

    #[test]
    fn an_effect_that_delays_keeps_the_time_while_it_fades_and_while_it_is_off() {
        // It doubles the sound, three frames late. Off at frame 1,000 and on again at 2,500.
        let (off, on) = (1_000, 2_500);
        let whole = |block: usize| {
            let mut rack = rack(vec![late(2.0)]);
            let mut heard = rising(&mut rack, 0, off, block);
            assert!(rack.set_bypass(0, true));
            heard.extend(rising(&mut rack, off, on - off, block));
            assert!(rack.set_bypass(0, false));
            heard.extend(rising(&mut rack, on, 1_500, block));
            heard
        };
        let heard = whole(100);
        // How much of the doubling is heard: 2 with the effect, 1 with the sound that came in, both three frames late.
        let part: Vec<f32> = (3..heard.len()).map(|n| heard[n] / before(n)).collect();
        let part = |n: usize| part[n - 3];
        assert_eq!(heard[..3], [0.0; 3]);
        assert!((3..off).all(|n| heard[n] == 2.0 * before(n)));
        // The fade out: the two sounds are in step, so their mix lies between them and falls from frame to frame.
        assert!(
            (off..off + FADE).all(|n| (1.0..=2.0).contains(&part(n)) && part(n) <= part(n - 1))
        );
        assert!(part(off) < 2.0 && part(off + FADE - 2) > 1.0);
        // Off: the sound that came in, as late as with the effect.
        assert!((off + FADE - 1..on + 3).all(|n| heard[n] == before(n)));
        // On again: it runs unheard for its three frames, and then fades in.
        let on = on + 3;
        assert!((on..on + FADE).all(|n| (1.0..=2.0).contains(&part(n)) && part(n) >= part(n - 1)));
        assert!(part(on) > 1.0 && part(on + FADE - 2) < 2.0);
        assert!((on + FADE - 1..heard.len()).all(|n| heard[n] == 2.0 * before(n)));
        for block in [1, 7, 64, 333] {
            assert!(bits(&whole(block)) == bits(&heard), "blocks of {block}");
        }
    }

    #[test]
    fn an_effect_that_delays_is_emptied_when_it_has_left_and_the_sound_is_on_time_again() {
        let (effect, seen) = probe(What::Late, 2.0);
        let mut rack = rack(vec![effect]);
        rising(&mut rack, 0, 100, 100);
        assert!(rack.remove(0));
        assert_eq!(rack.latency(), 0);
        let heard = rising(&mut rack, 100, FADE + 50, 100);
        // It fades smoothly to the undelayed sound, reaching it on the fade's last frame with no jump.
        assert_eq!(heard[FADE - 1], (1 + 100 + FADE - 1) as f32);
        assert!((FADE..FADE + 50).all(|n| heard[n] == (1 + 100 + n) as f32));
        assert_eq!(seen.resets.load(Ordering::Relaxed), 1);
        let mut back = rack.take_removed().unwrap();
        let (mut left, mut right) = ([0.0_f32; 3], [0.0_f32; 3]);
        back.delay(&mut left, &mut right);
        assert_eq!(
            (left, right),
            ([0.0; 3], [0.0; 3]),
            "nothing of the old sound is in it"
        );
    }

    #[test]
    fn an_effect_that_delays_runs_unheard_for_that_long_before_it_fades_in() {
        let (effect, seen) = probe(What::Late, 2.0);
        let mut rack = rack(vec![effect]);
        assert!(rack.set_bypass(0, true));
        let heard = rising(&mut rack, 0, 500, 100);
        assert!((0..500).all(|n| heard[n] == before(n)), "off, and as late");
        assert_eq!(seen.frames.load(Ordering::Relaxed), 0);
        assert_eq!(
            seen.resets.load(Ordering::Relaxed),
            0,
            "what it holds is the sound on its way"
        );
        assert!(rack.set_bypass(0, false));
        let heard = rising(&mut rack, 500, 3, 100);
        assert_eq!(heard, [before(500), before(501), before(502)]);
        assert_eq!(seen.frames.load(Ordering::Relaxed), 3);
        let heard = rising(&mut rack, 503, 2, 100);
        assert!(
            heard[0] > before(503) && heard[1] > before(504),
            "it fades in"
        );
        // Switched off and on while it is heard: it goes on as it is, with no second run-in.
        assert!(rack.set_bypass(0, true) && rack.set_bypass(0, false));
        assert!(rising(&mut rack, 505, 1, 100)[0] > before(505));
    }

    #[test]
    fn each_ready_effect_has_its_knobs_where_its_table_says() {
        for rate in [44_100, 48_000] {
            for &kind in Kind::ALL {
                let mut effect = make(kind, rate).ok().unwrap();
                let knobs = effect.knobs();
                assert_eq!(knobs, kind.knobs(), "{}", kind.name());
                // The limiter looks 5 ms ahead.
                let late = match (kind, rate) {
                    (Kind::Limiter, 48_000) => 240,
                    (Kind::Limiter, _) => 221,
                    _ => 0,
                };
                assert_eq!(effect.latency(), late, "{}", kind.name());
                for (number, knob) in knobs.iter().enumerate() {
                    assert_eq!(
                        effect.get(number),
                        knob.start,
                        "{} {}",
                        kind.name(),
                        knob.name
                    );
                    assert!(knob.from <= knob.start && knob.start <= knob.to);
                    effect.set(number, 1e9);
                    assert_eq!(effect.get(number), knob.to, "{} {}", kind.name(), knob.name);
                    effect.set(number, -1e9);
                    assert_eq!(
                        effect.get(number),
                        knob.from,
                        "{} {}",
                        kind.name(),
                        knob.name
                    );
                    effect.set(number, f32::NAN);
                    assert_eq!(
                        effect.get(number),
                        knob.from,
                        "a value that is no number is not taken"
                    );
                    effect.set(number, knob.start);
                }
                effect.set(knobs.len(), 1.0);
                assert_eq!(effect.get(knobs.len()), 0.0);

                // It does something to noise, and gives numbers whatever comes in. The equalizer changes nothing
                // where its knobs start.
                if kind == Kind::Equalizer {
                    effect.set(0, 6.0);
                }
                let (mut left, mut right) = (noises(1, 5_000), noises(2, 5_000));
                right[7] = f32::NAN;
                left[9] = f32::INFINITY;
                let before = left.clone();
                effect.process(&mut left, &mut right);
                assert!(
                    left.iter().chain(&right).all(|x| x.is_finite()),
                    "{}",
                    kind.name()
                );
                assert!(left != before, "{}", kind.name());
            }
        }
    }

    #[test]
    fn the_delay_has_the_time_its_knob_says_up_to_three_seconds() {
        assert_eq!(Kind::Delay.knobs()[0].to, 3_000.0);
        for (time_ms, frames) in [
            (3_000.0, 144_000),
            (9_999.0, 144_000),
            (250.5, 12_024),
            (10.02, 481),
            (0.0, 48),
        ] {
            let mut delay = make(Kind::Delay, 48_000).ok().unwrap();
            // No repeats, and the echo alone.
            delay.set(0, time_ms);
            delay.set(1, 0.0);
            delay.set(3, 1.0);
            let (mut left, mut right) = (vec![0.0_f32; 150_000], vec![0.0_f32; 150_000]);
            (left[0], right[0]) = (1.0, -1.0);
            delay.process(&mut left, &mut right);
            assert_eq!(
                left.iter().position(|x| *x != 0.0),
                Some(frames),
                "{time_ms} ms"
            );
            assert_eq!((left[frames], right[frames]), (1.0, -1.0), "{time_ms} ms");
        }
    }

    #[test]
    fn after_its_fade_in_an_effect_is_heard_bit_for_bit() {
        let mut rack = rack(vec![]);
        run(&mut rack, 0.0, 1);
        assert!(rack.insert(0, times(0.3)).is_ok());
        let (mut left, mut right) = (noises(9, 2_000), noises(10, 2_000));
        let wanted: Vec<f32> = left.iter().map(|x| x * 0.3).collect();
        rack.process(&mut left, &mut right).unwrap();
        // It waits for a fade and fades in for another. On the last frame of that it is there.
        assert!(
            bits(&left[2 * FADE - 2..2 * FADE - 1]) != bits(&wanted[2 * FADE - 2..2 * FADE - 1])
        );
        assert_eq!(bits(&left[2 * FADE - 1..]), bits(&wanted[2 * FADE - 1..]));
    }

    #[test]
    fn a_reset_empties_every_effect_and_ends_what_is_on_its_way() {
        let (first, seen_first) = probe(What::Plus, 1.0);
        let (second, seen_second) = probe(What::Times, 3.0);
        let mut rack = rack(vec![first, second]);
        assert_eq!(run(&mut rack, 1.0, 10), [6.0; 10]);
        // A fade begins, and the reset ends it.
        assert!(rack.set_bypass(1, true));
        rack.reset();
        let resets = |seen: &Seen| seen.resets.load(Ordering::Relaxed);
        assert_eq!((resets(&seen_first), resets(&seen_second)), (1, 1));
        assert_eq!((rack.get(0, 0), rack.get(1, 0)), (Some(1.0), Some(3.0)));
        assert_eq!(rack.bypassed(1), Some(true));
        assert_eq!(run(&mut rack, 1.0, 4), [2.0; 4]);
    }

    #[test]
    fn an_effect_moves_to_a_lower_place_and_to_a_higher_one() {
        let mut rack = rack(vec![times(2.0), plus(1.0), times(3.0), plus(4.0)]);
        let order = |rack: &Rack| [0, 1, 2, 3].map(|at| rack.get(at, 0).unwrap());
        assert_eq!(run(&mut rack, 1.0, 2), [13.0; 2]);
        rack.reset();
        // Down: those between move one place up.
        assert!(rack.move_to(3, 1));
        assert_eq!(order(&rack), [2.0, 4.0, 1.0, 3.0]);
        assert_eq!(run(&mut rack, 1.0, 2), [21.0; 2]);
        rack.reset();
        // Up: those between move one place down.
        assert!(rack.move_to(0, 2));
        assert_eq!(order(&rack), [4.0, 1.0, 2.0, 3.0]);
        assert_eq!(run(&mut rack, 1.0, 2), [36.0; 2]);
        rack.reset();
        assert!(rack.move_to(3, 0) && rack.move_to(1, 3));
        assert_eq!(order(&rack), [3.0, 1.0, 2.0, 4.0]);
        assert_eq!((rack.len(), run(&mut rack, 1.0, 2)), (4, vec![12.0; 2]));
    }

    #[test]
    fn the_delay_box_sends_its_repeats_from_side_to_side_with_ping_pong() {
        let through = |ping_pong: f32| {
            let mut delay = make(Kind::Delay, 48_000).ok().unwrap();
            // 10 ms, repeats at half the level that stay as bright, and the echo alone.
            for (knob, value) in [10.0, 0.5, 0.0, 1.0, ping_pong].into_iter().enumerate() {
                delay.set(knob, value);
            }
            let (mut left, mut right) = (vec![0.0_f32; 2_000], vec![0.0_f32; 2_000]);
            (left[0], right[0]) = (1.0, 1.0);
            delay.process(&mut left, &mut right);
            [480, 960, 1_440].map(|frame| (left[frame], right[frame]))
        };
        assert_eq!(through(0.0), [(1.0, 1.0), (0.5, 0.5), (0.25, 0.25)]);
        // The first repeat on the left, the next on the right, and so on.
        assert_eq!(through(1.0), [(1.0, 0.0), (0.0, 0.5), (0.25, 0.0)]);
    }

    #[test]
    fn the_drive_box_mixes_the_bent_sound_with_the_sound_that_came() {
        let (left, right) = (noises(7, 3_000), noises(8, 3_000));
        let (mut bent_left, mut bent_right) = (left.clone(), right.clone());
        let mut drive = Drive::new(48_000, 2, DriveConfig::DEFAULT).unwrap();
        drive
            .process(&mut [&mut bent_left[..], &mut bent_right[..]])
            .unwrap();
        let through = |mix: f32| {
            let mut drive = make(Kind::Drive, 48_000).ok().unwrap();
            drive.set(3, mix);
            let (mut left, mut right) = (left.clone(), right.clone());
            drive.process(&mut left, &mut right);
            (left, right)
        };
        // All of it is the drive itself, bit for bit. None of it is the sound that came.
        let all = through(1.0);
        assert_eq!(
            (bits(&all.0), bits(&all.1)),
            (bits(&bent_left), bits(&bent_right))
        );
        assert_eq!(through(0.0), (left.clone(), right.clone()));
        let half = through(0.5);
        for n in 0..3_000 {
            assert_eq!(half.0[n], left[n] + 0.5 * (bent_left[n] - left[n]), "{n}");
            assert_eq!(
                half.1[n],
                right[n] + 0.5 * (bent_right[n] - right[n]),
                "{n}"
            );
        }
        // While it plays the mix takes 10 ms, and arrives.
        let mut drive = make(Kind::Drive, 48_000).ok().unwrap();
        let (mut out, mut other) = (left.clone(), right.clone());
        drive.process(&mut out[..1_000], &mut other[..1_000]);
        drive.set(3, 0.0);
        drive.process(&mut out[1_000..], &mut other[1_000..]);
        assert_eq!(bits(&out[..1_000]), bits(&bent_left[..1_000]));
        let between = |n: usize| (out[n] - left[n]) / (bent_left[n] - left[n]);
        assert!(
            between(1_000) > 0.999 && between(1_000) < 1.0,
            "{}",
            between(1_000)
        );
        assert!((between(1_239) - 0.5).abs() < 0.01, "{}", between(1_239));
        assert_eq!(out[1_480..], left[1_480..]);
        assert_eq!(other[1_480..], right[1_480..]);
    }

    /// A sine of `hz` at full level, a second of it.
    fn sine(hz: f32) -> Vec<f32> {
        let step = f64::from(hz) / 48_000.0 * core::f64::consts::TAU;
        (0..48_000)
            .map(|n| (step * f64::from(n)).sin() as f32)
            .collect()
    }

    fn peak(samples: &[f32]) -> f32 {
        samples.iter().fold(0.0, |most, x| most.max(x.abs()))
    }

    #[test]
    fn the_filter_box_takes_its_type_sweeps_and_glides() {
        let through = |knobs: &[(usize, f32)], hz: f32| {
            let mut filter = make(Kind::Filter, 48_000).ok().unwrap();
            for (knob, value) in knobs {
                filter.set(*knob, *value);
            }
            let (mut left, mut right) = (sine(hz), sine(hz));
            filter.process(&mut left, &mut right);
            assert_eq!(left, right);
            left
        };
        // At 1 kHz: a low pass lets 100 Hz through and holds 10 kHz back, a high pass the other way round, and a
        // band pass holds both back.
        let late = |knobs: &[(usize, f32)], hz: f32| peak(&through(knobs, hz)[24_000..]);
        assert!(late(&[(0, 0.0)], 100.0) > 0.9 && late(&[(0, 0.0)], 10_000.0) < 0.02);
        assert!(late(&[(0, 2.0)], 100.0) < 0.02 && late(&[(0, 2.0)], 10_000.0) > 0.9);
        assert!(late(&[(0, 1.0)], 100.0) < 0.25 && late(&[(0, 1.0)], 10_000.0) < 0.25);
        assert!(late(&[(0, 1.0)], 1_000.0) > 0.5);

        // Swept two octaves up and down, twice a second, a tone at the cutoff is let through and held back in turn.
        let levels = |knobs: &[(usize, f32)]| {
            let out = through(knobs, 1_000.0);
            let windows = out[24_000..].chunks(1_200).map(peak);
            windows.fold((1.0_f32, 0.0_f32), |(least, most), x| {
                (least.min(x), most.max(x))
            })
        };
        let (least, most) = levels(&[(3, 2.0), (4, 2.0)]);
        assert!(least < 0.15 && most > 0.9, "{least} {most}");
        let (least, most) = levels(&[]);
        assert!(least > 0.6 && most < 0.8, "{least} {most}");

        // A new cutoff while it plays is reached in 10 ms: slowly at first.
        let mut filter = make(Kind::Filter, 48_000).ok().unwrap();
        filter.set(1, 200.0);
        let (mut left, mut right) = (sine(2_000.0), sine(2_000.0));
        filter.process(&mut left[..1_000], &mut right[..1_000]);
        filter.set(1, 20_000.0);
        filter.process(&mut left[1_000..], &mut right[1_000..]);
        let (before, begun, there) = (
            peak(&left[500..1_000]),
            peak(&left[1_000..1_048]),
            peak(&left[1_600..3_000]),
        );
        assert!(
            before < 0.03 && begun < 0.1 && there > 0.9,
            "{before} {begun} {there}"
        );
        assert_eq!(filter.get(1), 20_000.0);
    }

    #[test]
    fn a_rack_of_one_effect_is_that_effect_bit_for_bit() {
        let (left, right) = (noises(3, 6_000), noises(4, 6_000));
        let mut alone = Chorus::new(48_000, ChorusConfig::DEFAULT).unwrap();
        let (mut wanted_left, mut wanted_right) = (left.clone(), right.clone());
        alone.process(&mut wanted_left, &mut wanted_right).unwrap();

        let mut rack = rack(vec![make(Kind::Chorus, 48_000).ok().unwrap()]);
        let (mut left, mut right) = (left, right);
        for (l, r) in left.chunks_mut(100).zip(right.chunks_mut(100)) {
            rack.process(l, r).unwrap();
        }
        assert_eq!(bits(&left), bits(&wanted_left));
        assert_eq!(bits(&right), bits(&wanted_right));
    }

    fn tone(frames: usize) -> Vec<f32> {
        let step = core::f32::consts::TAU * 220.0 / 48_000.0;
        (0..frames).map(|n| (n as f32 * step).sin() * 0.8).collect()
    }

    #[test]
    fn inserting_a_limiter_while_playing_fades_without_a_click() {
        let mut rack = rack(vec![]);
        let mut limiter = make(Kind::Limiter, 48_000).ok().unwrap();
        limiter.set(0, -6.0);
        let late = limiter.latency();
        assert!(late > 0);
        let (mut left, mut right) = (tone(4_000), tone(4_000));
        rack.process(&mut left[..1_000], &mut right[..1_000])
            .unwrap();
        assert!(rack.insert(0, limiter).is_ok());
        assert_eq!(rack.latency(), late);
        rack.process(&mut left[1_000..], &mut right[1_000..])
            .unwrap();
        // No click or 5 ms silence hole anywhere across the insert, warmup, and fade-in.
        assert!(step(&left) < 0.03, "max step {}", step(&left));
        assert!(peak(&left[1_000..1_000 + FADE + late]) > 0.75);
        // Once settled, the ceiling holds.
        let ceiling = 10.0_f32.powf(-6.0 / 20.0);
        assert!(
            peak(&left[3_000..]) <= ceiling + 1e-5,
            "peak {} > {ceiling}",
            peak(&left[3_000..])
        );
    }

    #[test]
    fn removing_a_limiter_while_playing_fades_without_a_click() {
        for bypassed in [false, true] {
            let mut limiter = make(Kind::Limiter, 48_000).ok().unwrap();
            limiter.set(0, -6.0);
            let mut rack = rack(vec![limiter]);
            if bypassed {
                assert!(rack.set_bypass(0, true));
            }
            let (mut left, mut right) = (tone(4_000), tone(4_000));
            rack.process(&mut left[..1_500], &mut right[..1_500])
                .unwrap();
            assert!(rack.remove(0));
            assert_eq!(rack.latency(), 0);
            rack.process(&mut left[1_500..], &mut right[1_500..])
                .unwrap();
            assert!(
                step(&left[500..]) < 0.03,
                "bypassed={bypassed}, max step {}",
                step(&left[500..])
            );
            assert!(rack.take_removed().is_some());
            assert!(rack.take_removed().is_none());
            // Back to the full undelayed tone after the fade out.
            assert!(peak(&left[3_000..]) > 0.79);
        }
    }

    #[test]
    fn moving_a_limiter_while_playing_fades_without_a_click() {
        let mut limiter = make(Kind::Limiter, 48_000).ok().unwrap();
        limiter.set(0, -6.0);
        let mut rack = rack(vec![times(1.0), limiter]);
        let (mut left, mut right) = (tone(5_000), tone(5_000));
        rack.process(&mut left[..1_000], &mut right[..1_000])
            .unwrap();
        assert!(rack.move_to(1, 0));
        rack.process(&mut left[1_000..], &mut right[1_000..])
            .unwrap();
        assert!(step(&left[500..]) < 0.03, "max step {}", step(&left[500..]));
        let ceiling = 10.0_f32.powf(-6.0 / 20.0);
        assert!(peak(&left[4_000..]) <= ceiling + 1e-5);
    }

    #[test]
    fn removing_a_limiter_mid_warmup_and_mid_fade_in_does_not_click() {
        for remove_at in [1_000 + FADE + 60, 1_000 + FADE + 240 + 120] {
            let mut rack = rack(vec![]);
            let mut limiter = make(Kind::Limiter, 48_000).ok().unwrap();
            limiter.set(0, -6.0);
            let (mut left, mut right) = (tone(4_500), tone(4_500));
            rack.process(&mut left[..1_000], &mut right[..1_000])
                .unwrap();
            assert!(rack.insert(0, limiter).is_ok());
            rack.process(&mut left[1_000..remove_at], &mut right[1_000..remove_at])
                .unwrap();
            assert!(rack.remove(0));
            rack.process(&mut left[remove_at..], &mut right[remove_at..])
                .unwrap();
            assert!(
                step(&left) < 0.03,
                "remove_at={remove_at}, max step {}",
                step(&left)
            );
            assert!(rack.take_removed().is_some());
            assert!(peak(&left[3_800..]) > 0.79);
        }
    }

    /// A piece with every ready effect in which everything is changed on a set frame, played in blocks of `block`.
    fn piece(block: usize) -> Vec<u32> {
        let effects = Kind::ALL
            .iter()
            .map(|kind| make(*kind, 48_000).ok().unwrap());
        let mut rack = rack(effects.collect());
        assert_eq!(Kind::ALL[7], Kind::Limiter);
        let (mut left, mut right) = (noises(5, 7_600), noises(6, 7_600));
        let mut at = 0;
        let mut play = |rack: &mut Rack, frames: usize| {
            let (l, r) = (&mut left[at..at + frames], &mut right[at..at + frames]);
            for (l, r) in l.chunks_mut(block).zip(r.chunks_mut(block)) {
                rack.process(l, r).unwrap();
            }
            at += frames;
        };
        play(&mut rack, 1_000);
        // The delay's time, the filter's sweep, the drive's mix.
        assert!(rack.set(0, 0, 20.0) && rack.set(2, 3, 2.0) && rack.set(3, 3, 0.5));
        // The limiter, which delays, is switched off, and the equalizer and the reverb are turned.
        assert!(rack.set_bypass(7, true) && rack.set(5, 1, 9.0) && rack.set(8, 1, 0.4));
        play(&mut rack, 700);
        assert!(rack.move_to(0, 3));
        play(&mut rack, 300);
        assert!(rack.set_bypass(1, true));
        play(&mut rack, 900);
        assert!(rack.remove(2));
        assert!(
            rack.insert(0, make(Kind::Tremolo, 48_000).ok().unwrap())
                .is_ok()
        );
        assert!(rack.set_bypass(7, false) && rack.set(7, 0, -9.0));
        play(&mut rack, 1_500);
        assert!(rack.move_to(7, 2));
        assert!(rack.set_bypass(2, false) && rack.set(1, 0, 3.0));
        play(&mut rack, 1_600);
        assert!(rack.remove(2));
        assert!(
            rack.insert(1, make(Kind::Limiter, 48_000).ok().unwrap())
                .is_ok()
        );
        play(&mut rack, 1_600);
        assert_eq!((at, rack.faults()), (7_600, 0));
        let mut all = bits(&left);
        all.extend(bits(&right));
        all
    }

    #[test]
    fn the_block_size_changes_no_bit() {
        let whole = piece(7_600);
        for block in [1, 7, 64, 100, 128, 1_000] {
            assert!(piece(block) == whole, "blocks of {block}");
        }
    }
}
