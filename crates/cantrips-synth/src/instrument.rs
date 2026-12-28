//! The frame: it turns one voice, written by you, into an instrument.
//!
//! You say what one note sounds like by implementing [`Voice`]. [`Instrument`] does the rest:
//!
//! - **Chords.** It makes all voices before the first note and gives each new note one of them.
//! - **Taking a voice away.** When all are in use, the quietest note whose key is up goes, or else the oldest.
//!   It fades for 5 ms while the new note already sounds, so no step is heard.
//! - **Exact frames.** A note starts and ends on the frame you name, wherever that is in a block.
//! - **One-voice playing** with glide, as on a classic solo synth.
//! - **Microtonal tuning & per-note MPE expression.** [`Instrument::set_tuning`] maps all 128 keys to custom
//!   frequencies; [`Instrument::set_note_pitch`] and [`Instrument::set_note_expression`] modulate pitch,
//!   pressure/aftertouch and filter timbre independently per active voice.
//! - **Deterministic reseeding.** [`Instrument::reseed`] resets all voice slots, noise generators and limiter
//!   history for bit-exact game-replay resets.
//! - **Controls.** Every value of your table reaches a new setting in 20 ms.
//! - **A limiter** is last. Whatever a voice does, no sample leaves above the ceiling. An app that adds several
//!   instruments up and limits their sum makes each of them [`without_limiter`](Instrument::without_limiter).

use alloc::boxed::Box;
use alloc::vec;
use alloc::vec::Vec;
use core::error::Error;
use core::f32::consts::TAU;
use core::fmt;

use cantrips::limiter::{Limiter, LimiterConfig};
use cantrips::math::{exp2f, expf, round};
use cantrips::sampler::NoteId;

use crate::glide::Glide;
use crate::param::{Param, Params, SMOOTHING, Unit};
use crate::pitch::{TuningTable, hz};
use crate::{RATES, rate_in_range};

/// Frames worked on at a time. It does not change the output.
const CHUNK: usize = 32;
/// Notes and control changes that can wait for their frame.
const QUEUE: usize = 256;
/// The time a note that is taken away fades for, in seconds.
const FADE: f32 = 0.005;
/// The most notes at once.
const MOST_NOTES: usize = 16;
/// The most keys that one-voice playing remembers as held.
const HELD_KEYS: usize = 8;
/// Reference cutoff in Hz for fallback per-voice timbre filtering when the instrument table has no cutoff param.
const FALLBACK_TIMBRE_HZ: f32 = 2_000.0;
/// Subnormal flush floor for per-voice fallback timbre filter state.
const SUBNORMAL_FLOOR: f32 = 1e-24;

/// Compact per-slot linear smoother sharing the instrument's 20 ms smoothing frame count.
#[derive(Clone, Copy, Debug)]
struct SlotRamp {
    value: f32,
    target: f32,
    step: f32,
    left: u32,
}

impl SlotRamp {
    const fn new(value: f32) -> Self {
        Self {
            value,
            target: value,
            step: 0.0,
            left: 0,
        }
    }

    #[inline]
    fn jump(&mut self, value: f32) {
        self.value = value;
        self.target = value;
        self.step = 0.0;
        self.left = 0;
    }

    #[inline]
    fn retarget(&mut self, target: f32, frames: u32) {
        if target == self.target {
            return;
        }
        self.target = target;
        if frames == 0 {
            self.value = target;
            self.left = 0;
        } else {
            self.left = frames;
            self.step = (target - self.value) / frames as f32;
        }
    }

    #[inline]
    fn is_moving(&self) -> bool {
        self.left > 0
    }

    #[inline]
    fn tick(&mut self) -> f32 {
        if self.left > 0 {
            self.left -= 1;
            self.value = self.target - self.step * self.left as f32;
        }
        self.value
    }
}

/// Finds the primary filter cutoff / colour parameter in `table`, skipping oscillator `"tune"` / `"pitch"` knobs.
fn find_cutoff_param(table: &[Param]) -> Option<usize> {
    let contains_ignore_case = |haystack: &str, needle: &[u8]| {
        let bytes = haystack.as_bytes();
        bytes.len() >= needle.len()
            && bytes
                .windows(needle.len())
                .any(|w| w.eq_ignore_ascii_case(needle))
    };
    // First pass: explicit cutoff/filter/colour/timbre/brightness Hertz parameter.
    for (idx, p) in table.iter().enumerate() {
        if p.unit == Unit::Hertz
            && (contains_ignore_case(p.id, b"cutoff")
                || contains_ignore_case(p.id, b"filter")
                || contains_ignore_case(p.id, b"colour")
                || contains_ignore_case(p.id, b"color")
                || contains_ignore_case(p.id, b"timbre")
                || contains_ignore_case(p.id, b"bright"))
        {
            return Some(idx);
        }
    }
    // Second pass: any Hertz parameter that is not an oscillator tuning knob.
    table.iter().position(|p| {
        p.unit == Unit::Hertz
            && !contains_ignore_case(p.id, b"tune")
            && !contains_ignore_case(p.id, b"pitch")
    })
}

/// What the frame tells a voice about its note, at every sample.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Playing {
    /// The key that is down: 60.0 is middle C, and a fraction is a fraction of a semitone.
    pub key: f32,
    /// The pitch to sound now, in the same measure. It is the key, except while a glide or per-note pitchbend
    /// moves towards it.
    pub pitch: f32,
    /// The same pitch as a frequency in Hz (through the active [`TuningTable`] when set).
    pub hz: f32,
    /// How hard the key was struck, above 0 and up to 1.
    pub velocity: f32,
}

/// One note's worth of sound. This is the part of a synth that you write.
///
/// A voice usually holds a few parts ([`Oscillator`](crate::Oscillator), [`Filter`](crate::Filter),
/// [`Envelope`](crate::Envelope)) and connects them in [`tick`](Voice::tick). The crate's README has a whole
/// one.
pub trait Voice {
    /// A note begins: open the envelope.
    ///
    /// In [`Mode::Poly`] the voice is silent when this is called: it is new, or it fell silent after a release,
    /// or the frame has called [`reset`](Voice::reset). In [`Mode::Mono`] it may still sound the release of the
    /// note before. So go on from where you are: let the envelope rise from its present level, as
    /// [`Envelope::gate`](crate::Envelope::gate) does, and do not empty a filter here.
    fn start(&mut self, note: &Playing);

    /// The key went up: begin the release. The voice goes on sounding until [`is_silent`](Voice::is_silent).
    fn release(&mut self);

    /// The next sample, left and right.
    ///
    /// `controls` holds the present value of every control of the table, in the table's order, already
    /// smoothed. A value that is not a number silences the voice and frees it.
    fn tick(&mut self, note: &Playing, controls: &[f32]) -> [f32; 2];

    /// How loud the voice is now, usually its envelope's level. When all voices are in use, the frame takes the
    /// one with the lowest level among those whose key is up.
    fn level(&self) -> f32;

    /// True when the voice has nothing more to give after a release, usually when its envelope is idle. The
    /// frame then gives it to the next note.
    fn is_silent(&self) -> bool;

    /// Back to silence at once, as if new: the envelope to zero, the filter emptied. An oscillator may keep
    /// its phase.
    ///
    /// The frame calls it when it has faded a note out to take its voice away. That note never reached the end
    /// of its release, so without this the next note on this voice would begin at the old level and on top of
    /// what the filter still held: a click.
    fn reset(&mut self);

    /// Resets the voice to a deterministic initial state for `seed`, called by [`Instrument::reseed`].
    ///
    /// The default implementation calls [`reset`](Self::reset). Voices that hold a [`Noise`](crate::Noise)
    /// generator or free-running oscillators should override this to reseed their noise and reset oscillator
    /// phases for bit-exact replay.
    fn reseed(&mut self, seed: u32) {
        let _ = seed;
        self.reset();
    }
}

/// How keys become notes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Every key is a note of its own, up to the number of voices.
    Poly,
    /// One voice. A key pressed while another is held changes the pitch, with glide, and starts no new note.
    /// When it goes up again, the pitch returns to the newest key still held. The eight newest held keys are
    /// remembered.
    Mono,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    /// Silent, and ready for a note.
    Free,
    /// Sounding with its key down.
    Held,
    /// Sounding after its key went up.
    Released,
    /// Taken away: fading out over this many more frames.
    Fading(u32),
}

struct Slot<V> {
    voice: V,
    state: State,
    id: NoteId,
    note: Playing,
    /// Counts the notes: a lower number is an older note.
    order: u64,
    /// The frame the note began on, counted from the instrument's first.
    from: u64,
    /// Per-note MPE pitch ramp (used in polyphonic pitch bends and zero-glide mono pitch bends).
    pitch_ramp: SlotRamp,
    /// Per-note MPE pressure / aftertouch gain ramp (`1.0` neutral).
    pressure_ramp: SlotRamp,
    /// Per-note MPE timbre shift in octaves (`0.0` neutral).
    timbre_ramp: SlotRamp,
    /// Fallback 1-pole stereo filter state used only when the instrument table has no cutoff `Param`.
    timbre_lp: [f32; 2],
}

impl<V> Slot<V> {
    fn reset_expression(&mut self, key: f32) {
        self.pitch_ramp.jump(key);
        self.pressure_ramp.jump(1.0);
        self.timbre_ramp.jump(0.0);
        self.timbre_lp = [0.0; 2];
    }
}

/// Something that waits for its frame.
#[derive(Clone, Copy)]
struct Event {
    frame: usize,
    what: What,
}

#[derive(Clone, Copy)]
enum What {
    /// A control gets a new value.
    Set { control: usize, value: f32 },
    /// A key goes down.
    NoteOn { id: NoteId, key: f32, velocity: f32 },
    /// A key goes up.
    NoteOff { id: NoteId },
    /// Per-note MPE pitch target update.
    NotePitch { id: NoteId, key: f32 },
    /// Per-note MPE pressure & timbre expression update.
    NoteExpression {
        id: NoteId,
        pressure: Option<f32>,
        timbre_octaves: Option<f32>,
    },
    /// The note with this number ends: its key went up before the note was as long as the shortest may be.
    End { order: u64 },
}

/// An instrument made of voices of one kind, the table's controls and a limiter.
///
/// All memory is taken by [`new`](Self::new). After that no call allocates, locks or waits, so every call may
/// be made on the audio thread.
///
/// **Voices.** For `voices` notes at once it makes twice as many voice objects, because a note that is taken
/// away fades on its own object while the new note starts on another. If more than `voices` notes are taken
/// away within 5 ms, the fade that is nearest its end is cut short, which can be heard as a small step.
///
/// **The limiter** is `cantrips::limiter::Limiter` with its safety settings: a ceiling of -3 dBFS. Sound under
/// the ceiling passes bit for bit. [`without_limiter`](Self::without_limiter) leaves it out.
pub struct Instrument<V> {
    rate: u32,
    params: Params,
    /// The controls' values for each frame of a chunk, row after row.
    controls: Box<[f32]>,
    /// Pre-allocated single-row scratch slice for per-voice MPE timbre cutoff modulation.
    voice_controls: Box<[f32]>,
    /// Index of the filter cutoff / colour parameter in `params.table()`, if any.
    cutoff_param: Option<usize>,
    /// How many rows of `controls` hold the values the controls rest at.
    rested: usize,
    slots: Box<[Slot<V>]>,
    /// How many notes may sound at once, not counting those that fade.
    notes: usize,
    queue: Vec<Event>,
    mode: Mode,
    /// Custom microtonal tuning table (`None` uses default 440 Hz 12-TET [`hz`]).
    tuning: Option<TuningTable>,
    /// The pitch of one-voice playing.
    glide: Glide,
    /// Frames of 20 ms per-note MPE expression smoothing.
    smooth_frames: u32,
    /// One-voice playing: the keys that are down, the newest last, and the slot that sounds.
    held: [(NoteId, f32); HELD_KEYS],
    held_count: usize,
    lead: Option<usize>,
    /// `None` for an instrument without one.
    limiter: Option<Limiter>,
    fade_frames: u32,
    order: u64,
    /// The frame that is rendered next, counted from the instrument's first.
    now: u64,
    /// How long a note lasts at least, in frames.
    shortest: u64,
    faults: u64,
    taken_away: u64,
}

/// What can go wrong when making an [`Instrument`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum InstrumentError {
    /// The sample rate is not within 4000 to 768000 Hz.
    SampleRate(u32),
}

impl fmt::Display for InstrumentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SampleRate(rate) => {
                write!(f, "sample rate {rate} Hz is not within 4000 to 768000 Hz")
            }
        }
    }
}

impl Error for InstrumentError {}

impl<V: Voice> Instrument<V> {
    /// An instrument for `voices` notes at once, from 1 to 16.
    ///
    /// - `rate` is the sample rate in Hz, from 4 000 to 768 000. The instrument checks it, once for all its
    ///   parts: the parts of a voice trust the rate they are given, so give them this one.
    /// - `table` lists the controls. A voice finds control `n` at `controls[n]`.
    /// - `make` is called once for each voice object, with its number from 0: use the number as the seed of a
    ///   voice's [`Noise`](crate::Noise), so that voices differ and every run is the same.
    ///
    /// # Errors
    ///
    /// [`InstrumentError::SampleRate`] for a rate out of that range. No voice is made then.
    pub fn new(
        rate: u32,
        table: &[Param],
        voices: usize,
        mut make: impl FnMut(usize) -> V,
    ) -> Result<Self, InstrumentError> {
        if !(RATES.0..=RATES.1).contains(&rate) {
            return Err(InstrumentError::SampleRate(rate));
        }
        let notes = voices.clamp(1, MOST_NOTES);
        let silent = Playing {
            key: 60.0,
            pitch: 60.0,
            hz: hz(60.0),
            velocity: 1.0,
        };
        let slots = (0..2 * notes)
            .map(|number| Slot {
                voice: make(number),
                state: State::Free,
                id: NoteId(0),
                note: silent,
                order: 0,
                from: 0,
                pitch_ramp: SlotRamp::new(60.0),
                pressure_ramp: SlotRamp::new(1.0),
                timbre_ramp: SlotRamp::new(0.0),
                timbre_lp: [0.0; 2],
            })
            .collect();
        let r = rate_in_range(rate);
        Ok(Self {
            rate,
            params: Params::new(rate, table),
            controls: vec![0.0; CHUNK * table.len()].into(),
            voice_controls: vec![0.0; table.len()].into(),
            cutoff_param: find_cutoff_param(table),
            rested: 0,
            slots,
            notes,
            queue: Vec::with_capacity(QUEUE),
            mode: Mode::Poly,
            tuning: None,
            glide: Glide::new(rate, 0.0, 60.0),
            smooth_frames: ((SMOOTHING * r + 0.5) as u32).max(1),
            held: [(NoteId(0), 0.0); HELD_KEYS],
            held_count: 0,
            lead: None,
            limiter: Some(
                Limiter::new(rate, 2, LimiterConfig::SAFETY)
                    .expect("a limiter has 1 to 8 channels"),
            ),
            fade_frames: ((FADE * r) as u32).max(1),
            order: 0,
            now: 0,
            shortest: u64::from(rate) / 50,
            faults: 0,
            taken_away: 0,
        })
    }

    /// The same instrument without its limiter. It is for an app that adds several instruments up and has one
    /// limiter of its own after the sum: there a limiter in each instrument would hold a part down that the sum
    /// has room for.
    ///
    /// Nothing holds a sample under a ceiling then: [`ceiling`](Self::ceiling) gives infinity and
    /// [`set_ceiling_db`](Self::set_ceiling_db) does nothing. Sound that the limiter would have let pass is the
    /// same, bit for bit. A value that is not a number still never leaves: see [`faults`](Self::faults).
    ///
    /// Call it where the instrument is made, as in `Instrument::new(..)?.without_limiter()`. It frees the
    /// limiter's memory, so it is not for the audio thread.
    #[must_use]
    pub fn without_limiter(mut self) -> Self {
        self.limiter = None;
        self
    }

    /// Installs a custom microtonal [`TuningTable`] mapping MIDI keys `0..=127` (and fractional pitches) to Hz.
    ///
    /// Active notes update their target frequency immediately without allocating.
    pub fn set_tuning(&mut self, tuning: TuningTable) {
        self.tuning = Some(tuning);
        for slot in &mut self.slots {
            if slot.state != State::Free {
                slot.note.hz = tuning.hz(slot.note.pitch);
            }
        }
    }

    /// Smoothly retargets the pitch of active note `id` to `key` (in MIDI key units, clamped to `0.0..=127.0`)
    /// over 20 ms for MPE per-note pitchbend, without affecting other sounding notes.
    ///
    /// Non-finite `key` values and unknown note IDs are ignored. Does not allocate.
    pub fn set_note_pitch(&mut self, id: NoteId, key: f32) {
        if !key.is_finite() {
            return;
        }
        let key = key.clamp(0.0, 127.0);
        if !self.wait(0, What::NotePitch { id, key }) {
            self.apply_note_pitch(id, key);
        }
    }

    /// Smoothly modulates per-note MPE expression for active note `id` over 20 ms:
    ///
    /// - `pressure` (`0.0..=4.0`, where `1.0` is neutral unity gain) scales the voice's output level / aftertouch.
    /// - `timbre_octaves` (`-6.0..=6.0`, where `0.0` is neutral) shifts the voice's filter cutoff in octaves
    ///   (`2^timbre_octaves`), independently of every other active voice.
    ///
    /// Non-finite arguments are ignored. Does not allocate.
    pub fn set_note_expression(&mut self, id: NoteId, pressure: f32, timbre_octaves: f32) {
        let p = pressure.is_finite().then(|| pressure.clamp(0.0, 4.0));
        let t = timbre_octaves
            .is_finite()
            .then(|| timbre_octaves.clamp(-6.0, 6.0));
        if p.is_none() && t.is_none() {
            return;
        }
        let event = What::NoteExpression {
            id,
            pressure: p,
            timbre_octaves: t,
        };
        if !self.wait(0, event) {
            self.apply_note_expression(id, p, t);
        }
    }

    /// Resets the entire instrument—all voices, their internal noise PRNGs, pending events, glides and the
    /// output limiter—to a 100% deterministic initial state seeded from `seed`.
    ///
    /// Calling `reseed(seed)` before replaying the same sequence of events and controls produces bit-identical
    /// audio output every time, with zero heap allocations.
    pub fn reseed(&mut self, seed: u32) {
        self.queue.clear();
        self.held = [(NoteId(0), 0.0); HELD_KEYS];
        self.held_count = 0;
        self.lead = None;
        self.glide.jump(60.0);
        self.params.snap();
        self.rested = 0;
        self.order = 0;
        self.now = 0;
        self.faults = 0;
        self.taken_away = 0;
        if let Some(limiter) = &mut self.limiter {
            limiter.reset();
        }
        let default_hz = match &self.tuning {
            Some(tuning) => tuning.hz(60.0),
            None => hz(60.0),
        };
        let silent = Playing {
            key: 60.0,
            pitch: 60.0,
            hz: default_hz,
            velocity: 1.0,
        };
        for (index, slot) in self.slots.iter_mut().enumerate() {
            slot.voice.reseed(seed.wrapping_add(index as u32));
            slot.state = State::Free;
            slot.id = NoteId(0);
            slot.note = silent;
            slot.order = 0;
            slot.from = 0;
            slot.reset_expression(60.0);
        }
    }

    #[inline]
    fn key_to_hz(&self, pitch: f32) -> f32 {
        match &self.tuning {
            Some(tuning) => tuning.hz(pitch),
            None => hz(pitch),
        }
    }

    /// Starts a note `frame` frames into the next block, or later if `frame` is beyond that block.
    ///
    /// - `id` names the note for [`note_off`](Self::note_off). A MIDI key number will do. A note that is still
    ///   held under the same id is released first.
    /// - `key` is the pitch: 60.0 is middle C, and a fraction is a fraction of a semitone. It is brought into
    ///   0 to 127.
    /// - `velocity` is how hard the key was struck, up to 1.
    ///
    /// Returns false, and does nothing, if `key` or `velocity` is not a number, if `velocity` is 0 or less, or
    /// if 256 notes and control changes are waiting already.
    pub fn note_on(&mut self, id: NoteId, key: f32, velocity: f32, frame: usize) -> bool {
        if !key.is_finite() || velocity.is_nan() || velocity <= 0.0 {
            return false;
        }
        let (key, velocity) = (key.clamp(0.0, 127.0), velocity.min(1.0));
        self.wait(frame, What::NoteOn { id, key, velocity })
    }

    /// Lets the key of note `id` go up `frame` frames into the next block. A note that is not held then is left
    /// alone. Returns false, and does nothing, if 256 notes and control changes are waiting already.
    ///
    /// A note lasts at least 20 ms: if its key goes up sooner, as with a tap on a phone, where down and up can
    /// arrive on the same frame, the note ends when it is that old. [`set_shortest_note`](Self::set_shortest_note)
    /// changes the time.
    pub fn note_off(&mut self, id: NoteId, frame: usize) -> bool {
        self.wait(frame, What::NoteOff { id })
    }

    /// Sets how long a note lasts at least, from 0 to 1 second. It is 0.02 at first: a tap whose key goes down
    /// and up on the same frame would otherwise end before its voice has made a sound. With 0 every note ends
    /// on the frame its key goes up, which is what a tune from a sequencer wants if it has notes shorter than
    /// 20 ms. A value that is not a number is ignored.
    ///
    /// This is for instruments made with this kit. The sampler's `Pool` and an instrument of your own get the same
    /// from `cantrips::held::Held`.
    pub fn set_shortest_note(&mut self, seconds: f32) {
        if !seconds.is_nan() {
            self.shortest = round(f64::from(seconds.clamp(0.0, 1.0)) * f64::from(self.rate)) as u64;
        }
    }

    /// Lets every key go up at the start of the next block, and forgets the notes that were waiting. Control
    /// changes that wait stay.
    pub fn all_notes_off(&mut self) {
        self.forget_notes();
        self.lift_all();
    }

    /// Fades everything out over 5 ms from the start of the next block, and forgets the notes that were
    /// waiting. Control changes that wait stay.
    pub fn all_sound_off(&mut self) {
        self.forget_notes();
        self.held_count = 0;
        self.lead = None;
        for slot in &mut self.slots {
            if matches!(slot.state, State::Held | State::Released) {
                slot.state = State::Fading(self.fade_frames);
            }
        }
    }

    /// Chooses chords or one-voice playing. A change lets every key go up.
    pub fn set_mode(&mut self, mode: Mode) {
        if mode != self.mode {
            self.lift_all();
            self.lead = None;
            self.mode = mode;
        }
    }

    /// Sets the time the pitch takes from one key to the next in [`Mode::Mono`], from 0 to 60 seconds. A value
    /// that is not a number is ignored.
    pub fn set_glide(&mut self, seconds: f32) {
        self.glide.set_time(seconds);
    }

    /// The number of the control with this id, if the table has one. A page speaks to controls by id.
    #[must_use]
    pub fn index(&self, id: &str) -> Option<usize> {
        self.params.index(id)
    }

    /// The table of controls.
    #[must_use]
    pub fn table(&self) -> &[Param] {
        self.params.table()
    }

    /// Sets control number `control`. The value is brought into the control's range, is heard from the next
    /// block, and is reached in 20 ms. Before the first block it holds at once. Returns false, and changes
    /// nothing, if there is no such control or the value is not a number.
    ///
    /// The same as [`set_at`](Self::set_at) with frame 0.
    pub fn set(&mut self, control: usize, value: f32) -> bool {
        self.params.set(control, value)
    }

    /// Sets a control `frame` frames into the next block, or later if `frame` is beyond that block. Its way to
    /// the new value begins on that frame and takes 20 ms, so a tune can turn a knob exactly on a beat.
    ///
    /// A control change comes before the notes of its frame: a note that starts there starts with the new
    /// setting on its way. Until its frame has come, [`get`](Self::get) gives the old value.
    ///
    /// Returns false, and changes nothing, if there is no such control, if the value is not a number, or if
    /// 256 notes and control changes are waiting already.
    pub fn set_at(&mut self, control: usize, value: f32, frame: usize) -> bool {
        if frame == 0 {
            return self.set(control, value);
        }
        control < self.params.table().len()
            && !value.is_nan()
            && self.wait(frame, What::Set { control, value })
    }

    /// Sets a control by a knob position from 0 to 1. See [`set`](Self::set).
    pub fn set_position(&mut self, control: usize, position: f32) -> bool {
        self.params.set_position(control, position)
    }

    /// What a control was set to. 0 if there is no such control.
    #[must_use]
    pub fn get(&self, control: usize) -> f32 {
        self.params.get(control)
    }

    /// The knob position, from 0 to 1, of what a control was set to. 0 if there is no such control.
    #[must_use]
    pub fn position(&self, control: usize) -> f32 {
        self.params.position(control)
    }

    /// The sample rate in Hz.
    #[must_use]
    pub fn rate(&self) -> u32 {
        self.rate
    }

    /// How many voices sound now, with those that are in their release or fade.
    #[must_use]
    pub fn sounding(&self) -> usize {
        self.slots
            .iter()
            .filter(|slot| slot.state != State::Free)
            .count()
    }

    /// The highest level a sample can leave with, as a factor: 0.708 for -3 dBFS. Infinity for an instrument
    /// [`without_limiter`](Self::without_limiter).
    #[must_use]
    pub fn ceiling(&self) -> f32 {
        self.limiter
            .as_ref()
            .map_or(f32::INFINITY, Limiter::ceiling)
    }

    /// Moves the ceiling, from -24 to 0 dBFS. It slides there in 20 ms. A value that is not a number is ignored.
    /// An instrument [`without_limiter`](Self::without_limiter) has no ceiling to move.
    pub fn set_ceiling_db(&mut self, db: f32) {
        if let Some(limiter) = &mut self.limiter {
            limiter.set_ceiling_db(db);
        }
    }

    /// How often a voice gave a value that is not a number and was silenced for it. It should stay 0: a higher
    /// count points at a mistake in the voice.
    ///
    /// [`without_limiter`](Self::without_limiter) it also counts each sample at which the voices, each with a
    /// number, added up to none. That sample is silence.
    #[must_use]
    pub fn faults(&self) -> u64 {
        self.faults
    }

    /// How many notes were taken away to make room for a new one, since the instrument was made. While it
    /// grows, more keys are played at once than the instrument has voices, and an app can say so.
    #[must_use]
    pub fn taken_away(&self) -> u64 {
        self.taken_away
    }

    /// Writes the next block into `left` and `right`, in place of what they held. Any length. If one is longer,
    /// its rest is silence.
    pub fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        let frames = left.len().min(right.len());
        left.fill(0.0);
        right.fill(0.0);
        let (left, right) = (&mut left[..frames], &mut right[..frames]);
        let (mut done, mut next) = (0, 0);
        while done < frames {
            // The notes whose frame has come.
            while next < self.queue.len() && self.queue[next].frame <= done {
                let event = self.queue[next];
                next += 1;
                self.apply(event, done);
            }
            // Up to the next note, the end of the block or a chunk, whichever comes first.
            let mut until = frames.min(done + CHUNK);
            if let Some(event) = self.queue.get(next) {
                until = until.min(event.frame);
            }
            self.render(&mut left[done..until], &mut right[done..until]);
            done = until;
        }
        self.queue.drain(..next);
        for event in &mut self.queue {
            event.frame = event.frame.saturating_sub(frames);
        }
        self.now += frames as u64;
        match &mut self.limiter {
            Some(limiter) => {
                // It fails only for a wrong number of channels or unequal lengths.
                let limited = limiter.process(&mut [left, right]);
                debug_assert!(limited.is_ok());
            }
            None => {
                // Every voice gave numbers, but very large ones can add up to none.
                for sample in left.iter_mut().chain(right.iter_mut()) {
                    if !sample.is_finite() {
                        *sample = 0.0;
                        self.faults += 1;
                    }
                }
            }
        }
    }

    /// Puts an event into the queue: a control change behind the control changes of its frame and before that
    /// frame's notes, a note behind everything of its frame.
    fn wait(&mut self, frame: usize, what: What) -> bool {
        if self.queue.len() == QUEUE {
            return false;
        }
        let is_set = |what: &What| matches!(what, What::Set { .. });
        let first = is_set(&what);
        let at = self.queue.partition_point(|waiting| {
            waiting.frame < frame || (waiting.frame == frame && (!first || is_set(&waiting.what)))
        });
        self.queue.insert(at, Event { frame, what });
        true
    }

    /// Takes the notes out of the queue. Control changes stay.
    fn forget_notes(&mut self) {
        self.queue
            .retain(|event| matches!(event.what, What::Set { .. }));
    }

    /// Takes an event in, `done` frames into the block.
    fn apply(&mut self, event: Event, done: usize) {
        let now = self.now + done as u64;
        match (event.what, self.mode) {
            (What::Set { control, value }, _) => {
                self.params.set(control, value);
            }
            (What::NoteOn { id, key, velocity }, Mode::Poly) => {
                self.poly_on(id, key, velocity, now)
            }
            (What::NoteOn { id, key, velocity }, Mode::Mono) => {
                self.mono_on(id, key, velocity, now)
            }
            (What::NoteOff { id }, Mode::Poly) => {
                if let Some(index) = self.held_index(id) {
                    self.end(index, done);
                }
            }
            (What::NoteOff { id }, Mode::Mono) => self.mono_off(id, done),
            (What::NotePitch { id, key }, _) => self.apply_note_pitch(id, key),
            (
                What::NoteExpression {
                    id,
                    pressure,
                    timbre_octaves,
                },
                _,
            ) => self.apply_note_expression(id, pressure, timbre_octaves),
            (What::End { order }, _) => {
                // A note that began in the meantime has another number, also in the same voice.
                let slot = self.slots.iter_mut().find(|slot| slot.order == order);
                if let Some(slot) = slot.filter(|slot| slot.state == State::Held) {
                    slot.voice.release();
                    slot.state = State::Released;
                }
            }
        }
    }

    fn active_slot_for(&mut self, id: NoteId) -> Option<&mut Slot<V>> {
        // Prefer a currently held note with `id`, falling back to a released note with `id`.
        if let Some(idx) = self
            .slots
            .iter()
            .position(|slot| slot.state == State::Held && slot.id == id)
        {
            return Some(&mut self.slots[idx]);
        }
        self.slots
            .iter_mut()
            .filter(|slot| slot.state == State::Released && slot.id == id)
            .max_by_key(|slot| slot.order)
    }

    fn apply_note_pitch(&mut self, id: NoteId, key: f32) {
        let smooth = self.smooth_frames;
        match self.mode {
            Mode::Poly => {
                if let Some(slot) = self.active_slot_for(id) {
                    slot.note.key = key;
                    slot.pitch_ramp.retarget(key, smooth);
                }
            }
            Mode::Mono => {
                for (held_id, held_key) in &mut self.held[..self.held_count] {
                    if *held_id == id {
                        *held_key = key;
                    }
                }
                let is_active_mono = (self.held_count > 0
                    && self.held[self.held_count - 1].0 == id)
                    || (self.held_count == 0
                        && self.lead.is_some_and(|idx| self.slots[idx].id == id));
                if is_active_mono && let Some(idx) = self.lead {
                    let slot = &mut self.slots[idx];
                    if matches!(slot.state, State::Held | State::Released) {
                        slot.note.key = key;
                        slot.pitch_ramp.retarget(key, smooth);
                    }
                }
            }
        }
    }

    fn apply_note_expression(
        &mut self,
        id: NoteId,
        pressure: Option<f32>,
        timbre_octaves: Option<f32>,
    ) {
        let smooth = self.smooth_frames;
        let slot = match self.mode {
            Mode::Poly => self.active_slot_for(id),
            Mode::Mono => {
                let matches_mono = self.held[..self.held_count]
                    .iter()
                    .any(|(held_id, _)| *held_id == id)
                    || self.lead.is_some_and(|idx| self.slots[idx].id == id);
                if matches_mono {
                    self.lead.and_then(|idx| {
                        let s = &mut self.slots[idx];
                        matches!(s.state, State::Held | State::Released).then_some(s)
                    })
                } else {
                    None
                }
            }
        };
        if let Some(slot) = slot {
            if let Some(p) = pressure {
                slot.pressure_ramp.retarget(p, smooth);
            }
            if let Some(t) = timbre_octaves {
                slot.timbre_ramp.retarget(t, smooth);
            }
        }
    }

    /// The key of the note in this slot went up, `done` frames into the block. The note ends now, or when it is as
    /// long as the shortest may be.
    fn end(&mut self, index: usize, done: usize) {
        let (order, until) = (
            self.slots[index].order,
            self.slots[index].from + self.shortest,
        );
        let wait = until.saturating_sub(self.now) as usize;
        // With no room to wait in, it ends now.
        if wait <= done || !self.wait(wait, What::End { order }) {
            let slot = &mut self.slots[index];
            slot.voice.release();
            slot.state = State::Released;
        }
    }

    fn held_index(&self, id: NoteId) -> Option<usize> {
        self.slots
            .iter()
            .position(|slot| slot.state == State::Held && slot.id == id)
    }

    fn held_slot(&mut self, id: NoteId) -> Option<&mut Slot<V>> {
        self.slots
            .iter_mut()
            .find(|slot| slot.state == State::Held && slot.id == id)
    }

    fn poly_on(&mut self, id: NoteId, key: f32, velocity: f32, now: u64) {
        if let Some(slot) = self.held_slot(id) {
            slot.voice.release();
            slot.state = State::Released;
        }
        let index = self.free_slot();
        let note = Playing {
            key,
            pitch: key,
            hz: self.key_to_hz(key),
            velocity,
        };
        self.start(index, id, note, now);
    }

    /// One-voice playing, key down.
    fn mono_on(&mut self, id: NoteId, key: f32, velocity: f32, now: u64) {
        // With no key down, a note that still counts as held only waits for its shortest time to pass.
        let none_down = self.held_count == 0;
        self.forget(id);
        if self.held_count == HELD_KEYS {
            self.held.copy_within(1.., 0);
            self.held_count -= 1;
        }
        self.held[self.held_count] = (id, key);
        self.held_count += 1;

        match self.lead.map(|index| (index, self.slots[index].state)) {
            // A key is held already: only the pitch changes, and the glide takes it there.
            Some((index, State::Held)) if !none_down => {
                self.slots[index].note.key = key;
                self.slots[index].pitch_ramp.jump(key);
            }
            other => {
                // A new note. If the last one still rings, it goes on in the same voice and glides from there.
                let index = match other {
                    Some((index, State::Released | State::Held)) => index,
                    _ => {
                        self.glide.jump(key);
                        self.free_slot()
                    }
                };
                let pitch = self.glide.value();
                let note = Playing {
                    key,
                    pitch,
                    hz: self.key_to_hz(pitch),
                    velocity,
                };
                self.start(index, id, note, now);
                self.lead = Some(index);
            }
        }
    }

    /// One-voice playing, key up.
    fn mono_off(&mut self, id: NoteId, done: usize) {
        let was_newest = self.held_count > 0 && self.held[self.held_count - 1].0 == id;
        if !self.forget(id) || !was_newest {
            return;
        }
        let Some(index) = self.lead else {
            return;
        };
        let slot = &mut self.slots[index];
        if slot.state != State::Held {
            return;
        }
        if self.held_count > 0 {
            // Back to the newest key that is still down.
            let back_key = self.held[self.held_count - 1].1;
            slot.note.key = back_key;
            slot.pitch_ramp.jump(back_key);
        } else {
            self.end(index, done);
        }
    }

    /// Takes a key out of the list of held keys. False if it was not there.
    fn forget(&mut self, id: NoteId) -> bool {
        let held = &mut self.held[..self.held_count];
        match held.iter().position(|(held_id, _)| *held_id == id) {
            Some(at) => {
                held.copy_within(at + 1.., at);
                self.held_count -= 1;
                true
            }
            None => false,
        }
    }

    /// Lets every key go up.
    fn lift_all(&mut self) {
        self.held_count = 0;
        for slot in &mut self.slots {
            if slot.state == State::Held {
                slot.voice.release();
                slot.state = State::Released;
            }
        }
    }

    fn start(&mut self, index: usize, id: NoteId, note: Playing, now: u64) {
        self.order += 1;
        let slot = &mut self.slots[index];
        slot.reset_expression(note.pitch);
        slot.voice.start(&note);
        slot.state = State::Held;
        slot.id = id;
        slot.note = note;
        slot.order = self.order;
        slot.from = now;
    }

    /// A slot for a new note. If as many notes sound as there may be, one of them is taken away first.
    fn free_slot(&mut self) -> usize {
        let sounding = |slot: &&Slot<V>| matches!(slot.state, State::Held | State::Released);
        if self.slots.iter().filter(sounding).count() >= self.notes {
            let slots = || self.slots.iter().enumerate();
            // The quietest whose key is up, or else the oldest.
            let quietest = slots()
                .filter(|(_, slot)| slot.state == State::Released)
                .min_by(|(_, a), (_, b)| {
                    (a.voice.level() * a.pressure_ramp.value)
                        .total_cmp(&(b.voice.level() * b.pressure_ramp.value))
                });
            let oldest = || {
                slots()
                    .filter(|(_, slot)| slot.state == State::Held)
                    .min_by_key(|(_, slot)| slot.order)
            };
            let goes = quietest.or_else(oldest).map(|(index, _)| index);
            if let Some(index) = goes {
                self.slots[index].state = State::Fading(self.fade_frames);
                self.taken_away += 1;
            }
        }
        if let Some(free) = self.slots.iter().position(|slot| slot.state == State::Free) {
            return free;
        }
        // Every object is busy with a fade: the one nearest its end is cut short.
        let left = |slot: &Slot<V>| match slot.state {
            State::Fading(left) => left,
            _ => u32::MAX,
        };
        let nearest = self
            .slots
            .iter()
            .enumerate()
            .min_by_key(|(_, slot)| left(slot));
        let index = nearest.map_or(0, |(index, _)| index);
        self.slots[index].voice.reset();
        index
    }

    /// Adds the next frames of every sounding voice to `left` and `right`, at most [`CHUNK`] of them.
    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        let frames = left.len();
        let width = self.params.table().len();

        // The controls' values for each frame. While they rest, the rows written before still hold.
        let moving = self.params.is_moving();
        if moving || self.rested < frames {
            for row in self.controls.chunks_exact_mut(width.max(1)).take(frames) {
                row[..width].copy_from_slice(self.params.tick());
            }
            self.rested = if moving { 0 } else { frames.max(self.rested) };
        }

        let fade_frames = self.fade_frames as f32;
        let rate_f = rate_in_range(self.rate);
        let cutoff_param = self.cutoff_param;
        let cutoff_meta = cutoff_param.map(|idx| self.params.table()[idx]);
        let tuning = self.tuning;

        for (index, slot) in self.slots.iter_mut().enumerate() {
            if slot.state == State::Free {
                continue;
            }
            let mono_lead = self.mode == Mode::Mono && self.lead == Some(index);
            for frame in 0..frames {
                if mono_lead {
                    let pitch = if slot.pitch_ramp.is_moving() && !self.glide.is_moving() {
                        let p = slot.pitch_ramp.tick();
                        self.glide.jump(p);
                        p
                    } else {
                        self.glide.tick(slot.note.key)
                    };
                    if pitch != slot.note.pitch {
                        slot.note.pitch = pitch;
                        slot.note.hz = match &tuning {
                            Some(t) => t.hz(pitch),
                            None => hz(pitch),
                        };
                    }
                } else if slot.pitch_ramp.is_moving() || slot.note.pitch != slot.note.key {
                    let pitch = slot.pitch_ramp.tick();
                    if pitch != slot.note.pitch {
                        slot.note.pitch = pitch;
                        slot.note.hz = match &tuning {
                            Some(t) => t.hz(pitch),
                            None => hz(pitch),
                        };
                    }
                }

                let pressure = slot.pressure_ramp.tick();
                let timbre = slot.timbre_ramp.tick();

                let base_controls = &self.controls[frame * width..(frame + 1) * width];
                let [mut l, mut r] = if timbre != 0.0
                    && let (Some(c_idx), Some(meta)) = (cutoff_param, cutoff_meta)
                {
                    self.voice_controls.copy_from_slice(base_controls);
                    self.voice_controls[c_idx] =
                        meta.in_range(base_controls[c_idx] * exp2f(timbre));
                    slot.voice.tick(&slot.note, &self.voice_controls)
                } else {
                    slot.voice.tick(&slot.note, base_controls)
                };

                if !(l.is_finite() && r.is_finite()) {
                    self.faults += 1;
                    slot.voice.reset();
                    slot.state = State::Free;
                    break;
                }

                // Fallback per-voice timbre filter when the instrument table has no cutoff parameter.
                if timbre != 0.0 && cutoff_param.is_none() {
                    let fc = (FALLBACK_TIMBRE_HZ * exp2f(timbre)).clamp(20.0, 0.45 * rate_f);
                    let pole = expf(-TAU * fc / rate_f);
                    let one_minus_p = 1.0 - pole;
                    let mut lp0 = one_minus_p * l + pole * slot.timbre_lp[0];
                    let mut lp1 = one_minus_p * r + pole * slot.timbre_lp[1];
                    if lp0.abs() < SUBNORMAL_FLOOR {
                        lp0 = 0.0;
                    }
                    if lp1.abs() < SUBNORMAL_FLOOR {
                        lp1 = 0.0;
                    }
                    slot.timbre_lp = [lp0, lp1];
                    if timbre < 0.0 {
                        let mix = (-timbre).min(1.0);
                        l += mix * (lp0 - l);
                        r += mix * (lp1 - r);
                    } else {
                        let boost = exp2f(timbre.min(3.0)) - 1.0;
                        l += boost * (l - lp0);
                        r += boost * (r - lp1);
                    }
                }

                if pressure != 1.0 {
                    l *= pressure;
                    r *= pressure;
                }

                match slot.state {
                    State::Fading(remaining) => {
                        // From 1 down to 0 along a curve that is flat at both ends.
                        let t = (remaining - 1) as f32 / fade_frames;
                        let gain = t * t * (3.0 - 2.0 * t);
                        left[frame] += l * gain;
                        right[frame] += r * gain;
                        if remaining == 1 {
                            // It never reached the end of its release: make it silent for its next note.
                            slot.voice.reset();
                            slot.state = State::Free;
                            break;
                        }
                        slot.state = State::Fading(remaining - 1);
                    }
                    state => {
                        left[frame] += l;
                        right[frame] += r;
                        if state == State::Released && slot.voice.is_silent() {
                            slot.state = State::Free;
                            break;
                        }
                    }
                }
            }
        }
    }
}
