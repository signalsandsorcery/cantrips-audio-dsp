//! The five effects that are ready for a rack: each of Cantrips' own, with its settings as numbered knobs.

use core::f32::consts::LN_2;

use super::{CHUNK, Effect, Knob, RackError, resting};
use crate::chorus::{Chorus, ChorusConfig};
use crate::delay::{DelayConfig, StereoDelay};
use crate::drive::{Drive, DriveConfig};
use crate::filter::Filter;
use crate::gain::Glide;
use crate::lfo::{Lfo, LfoShape};
use crate::math::{exp2f, lnf};
use crate::tremolo::{Tremolo, TremoloConfig};

/// The effects that [`make`] has ready.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Kind {
    /// An echo. Knobs: Time (1 to 3,000 ms), Feedback (0 to 0.95), Damping (0 to 0.99: darker repeats), Mix,
    /// Ping-pong (0 off, 1 on). See [`StereoDelay`].
    ///
    /// A time that follows a tempo is worked out by whoever holds the song; a note value longer than 3 s is for it
    /// to halve until it fits.
    Delay,
    /// A chorus. Knobs: Rate (Hz), Depth, Width, Mix. See [`Chorus`].
    Chorus,
    /// A filter that can sweep. Knobs: Type (0 low pass, 1 band pass, 2 high pass), Cutoff (20 to 20,000 Hz),
    /// Resonance (0.5 to 20: the gain at the cutoff, 0.707 is flat), Sweep (0 to 4 octaves up and down from the
    /// cutoff), Rate (the sweep's speed in Hz). See [`Filter`].
    Filter,
    /// A drive. Knobs: Drive (0 to 60 dB), Tone (Hz), Level (dB), Mix. See [`Drive`].
    Drive,
    /// A tremolo. Knobs: Rate (Hz), Depth, Shape (0 sine, 1 triangle, 2 square), Pan. See [`Tremolo`].
    Tremolo,
}

impl Kind {
    /// All of them.
    pub const ALL: [Self; 5] = [
        Self::Delay,
        Self::Chorus,
        Self::Filter,
        Self::Drive,
        Self::Tremolo,
    ];

    /// Its name for people.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Delay => "Delay",
            Self::Chorus => "Chorus",
            Self::Filter => "Filter",
            Self::Drive => "Drive",
            Self::Tremolo => "Tremolo",
        }
    }

    /// Its knobs, without making one.
    #[must_use]
    pub fn knobs(self) -> &'static [Knob] {
        match self {
            Self::Delay => &DELAY,
            Self::Chorus => &CHORUS,
            Self::Filter => &FILTER,
            Self::Drive => &DRIVE,
            Self::Tremolo => &TREMOLO,
        }
    }
}

/// Makes one of the ready effects for a sample rate in Hz, with every knob where its table says it starts. All its
/// memory is asked for here: the delay takes 3 s of sound for each side.
///
/// # Errors
///
/// [`RackError::SampleRate`] for a rate that is not within 8000 to 192000 Hz.
pub fn make(kind: Kind, sample_rate: u32) -> Result<Box<dyn Effect>, RackError> {
    if !(8_000..=192_000).contains(&sample_rate) {
        return Err(RackError::SampleRate(sample_rate));
    }
    let refused = RackError::SampleRate(sample_rate);
    let effect: Box<dyn Effect> = match kind {
        Kind::Delay => Box::new(Echo::new(sample_rate)),
        Kind::Chorus => {
            Box::new(Chorus::new(sample_rate, ChorusConfig::DEFAULT).map_err(|_| refused)?)
        }
        Kind::Filter => Box::new(Sweep::new(sample_rate)),
        Kind::Drive => Box::new(Driven::new(sample_rate).ok_or(refused)?),
        Kind::Tremolo => {
            Box::new(Tremolo::new(sample_rate, TremoloConfig::DEFAULT).map_err(|_| refused)?)
        }
    };
    Ok(effect)
}

/// Where each knob of a table starts.
fn starts<const N: usize>(knobs: &[Knob; N]) -> [f32; N] {
    knobs.each_ref().map(|knob| knob.start)
}

/// Takes `value` for knob `knob` of `knobs` into `values`, as the knob can hold it. False if there is no such knob
/// or the value is not a number.
fn take<const N: usize>(knobs: &[Knob; N], values: &mut [f32; N], knob: usize, value: f32) -> bool {
    let held = knobs.get(knob).and_then(|k| k.held(value));
    if let Some(held) = held {
        values[knob] = held;
    }
    held.is_some()
}

// ------------------------------------------------------------------ chorus

static CHORUS: [Knob; 4] = [
    Knob::new("Rate", "Hz", 0.01, 20.0, ChorusConfig::DEFAULT.rate_hz),
    Knob::new("Depth", "", 0.0, 1.0, ChorusConfig::DEFAULT.depth),
    Knob::new("Width", "", 0.0, 1.0, ChorusConfig::DEFAULT.width),
    Knob::new("Mix", "", 0.0, 1.0, ChorusConfig::DEFAULT.mix),
];

impl Effect for Chorus {
    fn knobs(&self) -> &'static [Knob] {
        &CHORUS
    }

    fn set(&mut self, knob: usize, value: f32) {
        let c = self.config();
        let mut values = [c.rate_hz, c.depth, c.width, c.mix];
        if take(&CHORUS, &mut values, knob, value) {
            let [rate_hz, depth, width, mix] = values;
            self.set_config(ChorusConfig {
                rate_hz,
                depth,
                width,
                mix,
            });
        }
    }

    fn get(&self, knob: usize) -> f32 {
        let c = self.config();
        [c.rate_hz, c.depth, c.width, c.mix]
            .get(knob)
            .copied()
            .unwrap_or(0.0)
    }

    fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        // The rack gives two sides of one length.
        let _ = Chorus::process(self, left, right);
    }

    fn reset(&mut self) {
        Chorus::reset(self);
    }
}

// ----------------------------------------------------------------- tremolo

static TREMOLO: [Knob; 4] = [
    Knob::new("Rate", "Hz", 0.01, 20.0, TremoloConfig::DEFAULT.rate_hz),
    Knob::new("Depth", "", 0.0, 1.0, TremoloConfig::DEFAULT.depth),
    Knob::choice("Shape", 3, 0),
    Knob::new("Pan", "", 0.0, 1.0, TremoloConfig::DEFAULT.pan),
];

const SHAPES: [LfoShape; 3] = [LfoShape::Sine, LfoShape::Triangle, LfoShape::Square];

/// A tremolo's settings as its four knobs.
fn tremolo_values(config: TremoloConfig) -> [f32; 4] {
    let shape = SHAPES.iter().position(|shape| *shape == config.shape);
    [
        config.rate_hz,
        config.depth,
        shape.unwrap_or(0) as f32,
        config.pan,
    ]
}

impl Effect for Tremolo {
    fn knobs(&self) -> &'static [Knob] {
        &TREMOLO
    }

    fn set(&mut self, knob: usize, value: f32) {
        let mut values = tremolo_values(self.config());
        if take(&TREMOLO, &mut values, knob, value) {
            let [rate_hz, depth, shape, pan] = values;
            self.set_config(TremoloConfig {
                rate_hz,
                depth,
                shape: SHAPES[(shape as usize).min(2)],
                pan,
            });
        }
    }

    fn get(&self, knob: usize) -> f32 {
        tremolo_values(self.config())
            .get(knob)
            .copied()
            .unwrap_or(0.0)
    }

    fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        // The rack gives two sides of one length.
        let _ = Tremolo::process(self, left, right);
    }

    fn reset(&mut self) {
        Tremolo::reset(self);
    }
}

// ------------------------------------------------------------------- delay

/// The longest time of the delay in milliseconds: a half note at 40 beats a minute.
const LONGEST_MS: f32 = 3_000.0;

static DELAY: [Knob; 5] = [
    Knob::new("Time", "ms", 1.0, LONGEST_MS, 375.0),
    Knob::new("Feedback", "", 0.0, 0.95, 0.35),
    Knob::new("Damping", "", 0.0, 0.99, 0.2),
    Knob::new("Mix", "", 0.0, 1.0, 0.3),
    Knob::choice("Ping-pong", 2, 0),
];

/// [`StereoDelay`] with its time in milliseconds.
struct Echo {
    delay: StereoDelay,
    /// Frames in a millisecond.
    per_ms: f32,
    values: [f32; 5],
}

impl Echo {
    fn new(sample_rate: u32) -> Self {
        let per_ms = sample_rate as f32 / 1_000.0;
        let values = starts(&DELAY);
        let longest = (LONGEST_MS * per_ms + 0.5) as usize;
        let mut echo = Self {
            delay: StereoDelay::new(longest, Self::config(per_ms, &values)),
            per_ms,
            values,
        };
        echo.apply();
        echo
    }

    fn config(per_ms: f32, values: &[f32; 5]) -> DelayConfig {
        let [time_ms, feedback, damping, mix, _] = *values;
        DelayConfig {
            delay_samples: (time_ms * per_ms + 0.5) as usize,
            feedback,
            damping,
            mix,
        }
    }

    fn apply(&mut self) {
        self.delay
            .set_config(Self::config(self.per_ms, &self.values));
        self.delay.set_ping_pong(self.values[4] >= 0.5);
    }
}

impl Effect for Echo {
    fn knobs(&self) -> &'static [Knob] {
        &DELAY
    }

    fn set(&mut self, knob: usize, value: f32) {
        if take(&DELAY, &mut self.values, knob, value) {
            self.apply();
        }
    }

    fn get(&self, knob: usize) -> f32 {
        self.values.get(knob).copied().unwrap_or(0.0)
    }

    fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        self.delay.process_block(left, right);
    }

    fn reset(&mut self) {
        self.delay.reset();
    }
}

// ------------------------------------------------------------------- drive

static DRIVE: [Knob; 4] = [
    Knob::new("Drive", "dB", 0.0, 60.0, DriveConfig::DEFAULT.drive_db),
    Knob::new("Tone", "Hz", 200.0, 20_000.0, DriveConfig::DEFAULT.tone_hz),
    Knob::new("Level", "dB", -60.0, 12.0, DriveConfig::DEFAULT.level_db),
    Knob::new("Mix", "", 0.0, 1.0, 1.0),
];

/// [`Drive`] with a mix: how much of the output is the bent sound.
struct Driven {
    drive: Drive,
    sample_rate: u32,
    values: [f32; 4],
    /// The mix on its way, and where it was at the last frame.
    mix: Glide,
    now: f32,
    /// A frame was processed since the start or the last reset: until then the mix holds at once.
    started: bool,
    dry: [[f32; CHUNK]; 2],
}

impl Driven {
    fn new(sample_rate: u32) -> Option<Self> {
        let values = starts(&DRIVE);
        Some(Self {
            drive: Drive::new(sample_rate, 2, Self::config(&values)).ok()?,
            sample_rate,
            values,
            mix: resting(sample_rate, values[3]),
            now: values[3],
            started: false,
            dry: [[0.0; CHUNK]; 2],
        })
    }

    fn config(values: &[f32; 4]) -> DriveConfig {
        DriveConfig {
            drive_db: values[0],
            tone_hz: values[1],
            level_db: values[2],
        }
    }
}

impl Effect for Driven {
    fn knobs(&self) -> &'static [Knob] {
        &DRIVE
    }

    fn set(&mut self, knob: usize, value: f32) {
        if !take(&DRIVE, &mut self.values, knob, value) {
            return;
        }
        self.drive.set_config(Self::config(&self.values));
        if self.started {
            self.mix.set(self.values[3]);
        } else {
            self.mix = resting(self.sample_rate, self.values[3]);
            self.now = self.values[3];
        }
    }

    fn get(&self, knob: usize) -> f32 {
        self.values.get(knob).copied().unwrap_or(0.0)
    }

    fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        self.started = true;
        let Self {
            drive,
            mix,
            now,
            dry,
            ..
        } = self;
        let [dry_left, dry_right] = dry;
        for (left, right) in left.chunks_mut(CHUNK).zip(right.chunks_mut(CHUNK)) {
            if *now == 1.0 && !mix.is_moving() {
                // The bent sound alone: nothing to mix.
                let _ = drive.process(&mut [left, right]);
                continue;
            }
            let frames = left.len();
            let (dry_left, dry_right) = (&mut dry_left[..frames], &mut dry_right[..frames]);
            for (dry, sample) in dry_left.iter_mut().zip(left.iter()) {
                *dry = if sample.is_finite() { *sample } else { 0.0 };
            }
            for (dry, sample) in dry_right.iter_mut().zip(right.iter()) {
                *dry = if sample.is_finite() { *sample } else { 0.0 };
            }
            let _ = drive.process(&mut [&mut *left, &mut *right]);
            let wet = left.iter_mut().zip(right.iter_mut());
            for ((left, right), (dry_left, dry_right)) in
                wet.zip(dry_left.iter().zip(dry_right.iter()))
            {
                *now = mix.step();
                // At 1 the mix changes no bit, so it does not matter on which frame a move to 1 ends.
                if *now != 1.0 {
                    *left = *dry_left + *now * (*left - *dry_left);
                    *right = *dry_right + *now * (*right - *dry_right);
                }
            }
        }
    }

    fn reset(&mut self) {
        self.drive.reset();
        self.mix = resting(self.sample_rate, self.values[3]);
        self.now = self.values[3];
        self.started = false;
    }
}

// ------------------------------------------------------------------ filter

static FILTER: [Knob; 5] = [
    Knob::choice("Type", 3, 0),
    Knob::new("Cutoff", "Hz", 20.0, 20_000.0, 1_000.0),
    Knob::new("Resonance", "", 0.5, 20.0, core::f32::consts::FRAC_1_SQRT_2),
    Knob::new("Sweep", "octaves", 0.0, 4.0, 0.0),
    Knob::new("Rate", "Hz", 0.01, 20.0, 1.0),
];

/// The state variable [`Filter`] on both sides, with a sine that sweeps its cutoff up and down.
///
/// The type, the cutoff, the resonance and the sweep's width reach a new value in 10 ms. The type goes through a mix
/// of the two kinds, and the cutoff moves by pitch, so equal steps of the knob are equal steps for the ear.
struct Sweep {
    filters: [Filter; 2],
    lfo: Lfo,
    sample_rate: u32,
    values: [f32; 5],
    /// Type, the cutoff as a pitch (the logarithm to base 2 of its Hz), resonance and sweep, on their way.
    glides: [Glide; 4],
    now: [f32; 4],
    gliding: bool,
    /// The cutoff of the last frame in Hz.
    cutoff: f32,
    /// A frame was processed since the start or the last reset: until then a knob holds at once.
    started: bool,
}

impl Sweep {
    fn new(sample_rate: u32) -> Self {
        let values = starts(&FILTER);
        let now = Self::wanted(&values);
        Self {
            filters: [Filter::new(sample_rate), Filter::new(sample_rate)],
            lfo: Lfo::new(sample_rate, LfoShape::Sine),
            sample_rate,
            values,
            glides: now.map(|value| resting(sample_rate, value)),
            now,
            // The first frame sets the filters.
            gliding: true,
            cutoff: values[1],
            started: false,
        }
    }

    /// What the four glides move to.
    fn wanted(values: &[f32; 5]) -> [f32; 4] {
        [values[0], lnf(values[1]) / LN_2, values[2], values[3]]
    }
}

impl Effect for Sweep {
    fn knobs(&self) -> &'static [Knob] {
        &FILTER
    }

    fn set(&mut self, knob: usize, value: f32) {
        if !take(&FILTER, &mut self.values, knob, value) {
            return;
        }
        let wanted = Self::wanted(&self.values);
        if self.started {
            for (glide, value) in self.glides.iter_mut().zip(wanted) {
                glide.set(value);
            }
        } else {
            self.glides = wanted.map(|value| resting(self.sample_rate, value));
            self.now = wanted;
        }
        self.gliding = true;
    }

    fn get(&self, knob: usize) -> f32 {
        self.values.get(knob).copied().unwrap_or(0.0)
    }

    fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        self.started = true;
        let rate_hz = self.values[4];
        for (left, right) in left.iter_mut().zip(right.iter_mut()) {
            let moved = self.gliding;
            if moved {
                self.now = self.glides.each_mut().map(Glide::step);
                self.gliding = self.glides.iter().any(Glide::is_moving);
                for filter in &mut self.filters {
                    filter.set_blend(self.now[0]);
                }
            }
            let [_, pitch, resonance, octaves] = self.now;
            if octaves != 0.0 {
                self.cutoff = exp2f(pitch + octaves * self.lfo.tick(rate_hz));
            } else if moved {
                self.cutoff = exp2f(pitch);
            }
            for filter in &mut self.filters {
                // With the values of the frame before this only compares them.
                filter.set(self.cutoff, resonance);
            }
            *left = self.filters[0].tick(*left);
            *right = self.filters[1].tick(*right);
        }
    }

    fn reset(&mut self) {
        self.filters.iter_mut().for_each(Filter::reset);
        self.lfo.reset();
        self.now = Self::wanted(&self.values);
        self.glides = self.now.map(|value| resting(self.sample_rate, value));
        self.gliding = true;
        self.started = false;
    }
}
