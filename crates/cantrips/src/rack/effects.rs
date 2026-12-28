//! The effects that are ready for a rack: each of Cantrips' own, with its settings as numbered knobs.

use alloc::boxed::Box;
use alloc::vec;
use alloc::vec::Vec;
use core::f32::consts::LN_2;

use super::{CHUNK, Effect, Knob, RackError, resting};
use crate::biquad::{BiquadConfig, BiquadMode};
use crate::chorus::{Chorus, ChorusConfig};
use crate::compressor::{Compressor, CompressorConfig};
use crate::delay::{DelayConfig, StereoDelay};
use crate::drive::{Drive, DriveConfig};
use crate::eq::Equalizer;
use crate::filter::Filter;
use crate::gain::Glide;
use crate::lfo::{Lfo, LfoShape};
use crate::limiter::{Limiter, LimiterConfig};
use crate::math::{exp2f, lnf};
use crate::reverb::{Reverb, ReverbConfig};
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
    /// Three bands of tone: a low shelf, a bell and a high shelf. Knobs: Low, Mid, High (each -24 to 24 dB, 0 at
    /// first: nothing is changed), then Low frequency (120 Hz), Mid frequency (1,000 Hz), Mid Q (0.1 to 20, 1 at
    /// first: how narrow the bell is) and High frequency (6,000 Hz). See [`Equalizer`].
    Equalizer,
    /// A compressor. Knobs: Threshold (-60 to 0 dB), Ratio (1 to 20), Attack (0 to 200 ms), Release (10 to
    /// 1,000 ms), Knee (0 to 24 dB, 12 at first), Gain (-24 to 24 dB, 0 at first). See [`Compressor`].
    ///
    /// The knee is counted as its whole width, with the threshold in its middle: at 12 dB the compressor begins
    /// to take hold 6 dB under the threshold and has its full ratio from 6 dB over it. A knee that is counted
    /// from the threshold upwards, as some count it, is another thing; a value above 24 is held at 24.
    ///
    /// It adds no gain of its own to make up for what it takes: a sound that stays under the knee comes out as it
    /// went in. An attack under 0.05 ms acts as 0.05 ms.
    Compressor,
    /// A limiter: no sample comes out above its ceiling. Knobs: Ceiling (-24 to 0 dB), Release (10 to 1,000 ms).
    /// It looks 5 ms ahead, so it delays the sound by that much ([`Effect::latency`]), also while it is switched
    /// off. A sound that stays under the ceiling comes out as it went in, 5 ms later. See [`Limiter`].
    Limiter,
    /// A room. Knobs: Mix (0 the sound alone, 1 the room alone), Decay (0.1 to 8 s: how long low tones take to
    /// fall by 60 dB). See [`Reverb`].
    Reverb,
    /// A duck: it turns the sound down while the rack's key is loud, as a bass makes room for a kick. It is a
    /// [`Compressor`] that listens to the key and not to its own sound. In a rack that is run without a key it
    /// changes nothing.
    ///
    /// Knobs: Amount (0 to 24 dB: by how much a key at full level turns the sound down), Attack (0.5 to 100 ms:
    /// how fast it goes down) and Release (20 to 1,000 ms: how fast it comes back).
    ///
    /// A key under -30 dBFS does nothing. Above that, each dB of the key takes a thirtieth of Amount: a kick that
    /// peaks at -6 dBFS takes four fifths of it. Attack and Release are the times for 63 % of the way, in dB.
    /// The numbers are new and have not been judged by ear yet.
    Duck,
}

impl Kind {
    /// All of them. More may come: do not count on its length.
    pub const ALL: &'static [Self] = &[
        Self::Delay,
        Self::Chorus,
        Self::Filter,
        Self::Drive,
        Self::Tremolo,
        Self::Equalizer,
        Self::Compressor,
        Self::Limiter,
        Self::Reverb,
        Self::Duck,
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
            Self::Equalizer => "Equalizer",
            Self::Compressor => "Compressor",
            Self::Limiter => "Limiter",
            Self::Reverb => "Reverb",
            Self::Duck => "Duck",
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
            Self::Equalizer => &EQUALIZER,
            Self::Compressor => &COMPRESSOR,
            Self::Limiter => &LIMITER,
            Self::Reverb => &REVERB,
            Self::Duck => &DUCK,
        }
    }
}

/// Makes one of the ready effects for a sample rate in Hz, with every knob where its table says it starts. All its
/// memory is asked for here: the delay takes 3 s of sound for each side.
///
/// # Errors
///
/// [`RackError::SampleRate`] for a rate that is not within 4000 to 768000 Hz.
pub fn make(kind: Kind, sample_rate: u32) -> Result<Box<dyn Effect>, RackError> {
    if !(crate::MIN_RATE..=crate::MAX_RATE).contains(&sample_rate) {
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
        Kind::Equalizer => Box::new(Bands::new(sample_rate).ok_or(refused)?),
        Kind::Compressor => Box::new(Pressed::new(sample_rate).ok_or(refused)?),
        Kind::Limiter => Box::new(Limited::new(sample_rate).ok_or(refused)?),
        Kind::Reverb => Box::new(Room::new(sample_rate).ok_or(refused)?),
        Kind::Duck => Box::new(Ducker::new(sample_rate).ok_or(refused)?),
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
            delay: StereoDelay::with_sample_rate(
                sample_rate,
                longest,
                Self::config(per_ms, &values),
            ),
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

// --------------------------------------------------------------- equalizer

static EQUALIZER: [Knob; 7] = [
    Knob::new("Low", "dB", -24.0, 24.0, 0.0),
    Knob::new("Mid", "dB", -24.0, 24.0, 0.0),
    Knob::new("High", "dB", -24.0, 24.0, 0.0),
    Knob::new("Low frequency", "Hz", 20.0, 20_000.0, 120.0),
    Knob::new("Mid frequency", "Hz", 20.0, 20_000.0, 1_000.0),
    Knob::new("Mid Q", "", 0.1, 20.0, 1.0),
    Knob::new("High frequency", "Hz", 20.0, 20_000.0, 6_000.0),
];

/// Which band each knob of the equalizer belongs to.
const BAND_OF: [usize; 7] = [0, 1, 2, 0, 1, 1, 2];

/// An [`Equalizer`] of three bands on both sides: a low shelf, a bell and a high shelf. A knob reaches a new value in
/// 20 ms. A frequency above what the sample rate can hold is brought down to 0.49 times the rate.
struct Bands {
    eq: Equalizer,
    values: [f32; 7],
}

impl Bands {
    fn new(sample_rate: u32) -> Option<Self> {
        let values = starts(&EQUALIZER);
        let bands = [0, 1, 2].map(|band| Self::band(&values, band));
        let eq = Equalizer::new(sample_rate, 2, &bands).ok()?;
        Some(Self { eq, values })
    }

    fn band(values: &[f32; 7], band: usize) -> BiquadConfig {
        let [low, mid, high, low_hz, mid_hz, mid_q, high_hz] = values.map(f64::from);
        // A shelf with this Q has half its gain, in dB, at its frequency, and no bump beside it.
        let shelf = core::f64::consts::FRAC_1_SQRT_2;
        let (mode, freq_hz, q) = match band {
            0 => (BiquadMode::LowShelf { gain_db: low }, low_hz, shelf),
            1 => (BiquadMode::Peak { gain_db: mid }, mid_hz, mid_q),
            _ => (BiquadMode::HighShelf { gain_db: high }, high_hz, shelf),
        };
        BiquadConfig { mode, freq_hz, q }
    }
}

impl Effect for Bands {
    fn knobs(&self) -> &'static [Knob] {
        &EQUALIZER
    }

    fn set(&mut self, knob: usize, value: f32) {
        if take(&EQUALIZER, &mut self.values, knob, value) {
            let band = BAND_OF[knob];
            // The band is there and keeps its kind.
            let _ = self.eq.set_band(band, Self::band(&self.values, band));
        }
    }

    fn get(&self, knob: usize) -> f32 {
        self.values.get(knob).copied().unwrap_or(0.0)
    }

    fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        // The rack gives two sides of one length.
        let _ = self.eq.process(&mut [left, right]);
    }

    fn reset(&mut self) {
        self.eq.reset();
    }
}

// -------------------------------------------------------------- compressor

static COMPRESSOR: [Knob; 6] = [
    Knob::new("Threshold", "dB", -60.0, 0.0, -18.0),
    Knob::new("Ratio", "", 1.0, 20.0, 4.0),
    Knob::new("Attack", "ms", 0.0, 200.0, 10.0),
    Knob::new("Release", "ms", 10.0, 1_000.0, 120.0),
    Knob::new("Knee", "dB", 0.0, 24.0, 12.0),
    Knob::new("Gain", "dB", -24.0, 24.0, 0.0),
];

/// A [`Compressor`] for both sides, which are turned down together. Everything it has beyond its six knobs stays
/// where the compressor starts: a hold of 10 ms, the whole sound compressed, its first curve and detector.
struct Pressed {
    compressor: Compressor,
    values: [f32; 6],
}

impl Pressed {
    fn new(sample_rate: u32) -> Option<Self> {
        let values = starts(&COMPRESSOR);
        let compressor = Compressor::new(sample_rate, 2, Self::config(&values)).ok()?;
        Some(Self { compressor, values })
    }

    fn config(values: &[f32; 6]) -> CompressorConfig {
        let [
            threshold_db,
            ratio,
            attack_ms,
            release_ms,
            knee_db,
            output_gain_db,
        ] = *values;
        CompressorConfig {
            threshold_db,
            ratio,
            attack_ms,
            release_ms,
            knee_db,
            output_gain_db,
            ..CompressorConfig::new()
        }
    }
}

impl Effect for Pressed {
    fn knobs(&self) -> &'static [Knob] {
        &COMPRESSOR
    }

    fn set(&mut self, knob: usize, value: f32) {
        if !take(&COMPRESSOR, &mut self.values, knob, value) {
            return;
        }
        let value = self.values[knob];
        match knob {
            0 => self.compressor.set_threshold_db(value),
            1 => self.compressor.set_ratio(value),
            2 => self.compressor.set_attack_ms(value),
            3 => self.compressor.set_release_ms(value),
            4 => self.compressor.set_knee_db(value),
            _ => self.compressor.set_output_gain_db(value),
        }
    }

    fn get(&self, knob: usize) -> f32 {
        self.values.get(knob).copied().unwrap_or(0.0)
    }

    fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        // The rack gives two sides of one length.
        let _ = self.compressor.process(&mut [left, right]);
    }

    fn reset(&mut self) {
        self.compressor.reset();
    }
}

// -------------------------------------------------------------------- duck

/// The key's level, in dBFS, under which the duck does nothing.
const DUCK_FLOOR_DB: f32 = -30.0;

static DUCK: [Knob; 3] = [
    Knob::new("Amount", "dB", 0.0, 24.0, 12.0),
    Knob::new("Attack", "ms", 0.5, 100.0, 5.0),
    Knob::new("Release", "ms", 20.0, 1_000.0, 120.0),
];

/// A [`Compressor`] that listens to the rack's key.
struct Ducker {
    compressor: Compressor,
    values: [f32; 3],
}

impl Ducker {
    fn new(sample_rate: u32) -> Option<Self> {
        let values = starts(&DUCK);
        let mut config = CompressorConfig::new();
        config.threshold_db = DUCK_FLOOR_DB;
        config.ratio = Self::ratio(values[0]);
        config.knee_db = 0.0;
        config.attack_ms = values[1];
        config.release_ms = values[2];
        config.hold_ms = 0.0;
        Some(Self {
            compressor: Compressor::new(sample_rate, 2, config).ok()?,
            values,
        })
    }

    /// The ratio with which a key at full level, which is as far above the floor as the floor is deep, is turned
    /// down by `amount` dB. At 0 it is 1: nothing is turned down.
    fn ratio(amount: f32) -> f32 {
        -DUCK_FLOOR_DB / (-DUCK_FLOOR_DB - amount)
    }
}

impl Effect for Ducker {
    fn knobs(&self) -> &'static [Knob] {
        &DUCK
    }

    fn set(&mut self, knob: usize, value: f32) {
        if !take(&DUCK, &mut self.values, knob, value) {
            return;
        }
        match knob {
            0 => self.compressor.set_ratio(Self::ratio(self.values[0])),
            1 => self.compressor.set_attack_ms(self.values[1]),
            _ => self.compressor.set_release_ms(self.values[2]),
        }
    }

    fn get(&self, knob: usize) -> f32 {
        self.values.get(knob).copied().unwrap_or(0.0)
    }

    /// Without a key it hears silence: it lets go of the sound, and then leaves it as it is.
    fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        const SILENCE: [f32; CHUNK] = [0.0; CHUNK];
        for (left, right) in left.chunks_mut(CHUNK).zip(right.chunks_mut(CHUNK)) {
            let key = &SILENCE[..left.len()];
            let _ = self
                .compressor
                .process_with_sidechain(&mut [left, right], &[key]);
        }
    }

    fn process_with_key(&mut self, left: &mut [f32], right: &mut [f32], key: &[f32]) {
        // The lengths are the same, as the rack hands them over. If they are not, nothing is changed.
        let _ = self
            .compressor
            .process_with_sidechain(&mut [left, right], &[key]);
    }

    fn reset(&mut self) {
        self.compressor.reset();
    }
}

// ----------------------------------------------------------------- limiter

static LIMITER: [Knob; 2] = [
    Knob::new("Ceiling", "dB", -24.0, 0.0, -1.0),
    Knob::new("Release", "ms", 10.0, 1_000.0, 60.0),
];

/// How far the limiter of the rack looks ahead, in milliseconds: the time its gain has to come down before a peak.
/// The number is this crate's own choice and was not judged by ear.
const LOOK_AHEAD_MS: f32 = 5.0;

/// A [`Limiter`] for both sides that looks ahead, with the sound that came in kept beside it, as late as its own:
/// that is what the rack mixes with while the limiter fades, and lets through while it is switched off.
struct Limited {
    limiter: Limiter,
    /// The last frames that came in, as many as the limiter delays, for each side, and where the oldest is.
    late: [Vec<f32>; 2],
    oldest: usize,
    values: [f32; 2],
    /// A frame was processed since the start or the last reset: until then the ceiling holds at once.
    started: bool,
    /// `process` was called since the last `delay`.
    fed: bool,
    /// It was passed over: before it runs again it is emptied, so that it starts from the sound of then.
    idle: bool,
}

impl Limited {
    fn new(sample_rate: u32) -> Option<Self> {
        let values = starts(&LIMITER);
        let config = LimiterConfig {
            ceiling_db: values[0],
            release_ms: values[1],
            look_ahead_ms: LOOK_AHEAD_MS,
            ..LimiterConfig::SAFETY
        };
        let limiter = Limiter::new(sample_rate, 2, config).ok()?;
        let frames = limiter.latency_frames();
        Some(Self {
            limiter,
            late: [vec![0.0; frames], vec![0.0; frames]],
            oldest: 0,
            values,
            started: false,
            fed: false,
            idle: false,
        })
    }
}

impl Effect for Limited {
    fn knobs(&self) -> &'static [Knob] {
        &LIMITER
    }

    fn set(&mut self, knob: usize, value: f32) {
        if !take(&LIMITER, &mut self.values, knob, value) {
            return;
        }
        if knob == 0 {
            self.limiter.set_ceiling_db(self.values[0]);
            if !self.started {
                // The limiter moves to a new ceiling in 20 ms. A reset ends that move.
                self.limiter.reset();
            }
        } else {
            self.limiter.set_release_ms(self.values[1]);
        }
    }

    fn get(&self, knob: usize) -> f32 {
        self.values.get(knob).copied().unwrap_or(0.0)
    }

    fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        if self.idle {
            self.limiter.reset();
            self.idle = false;
        }
        self.fed = true;
        self.started = true;
        // The rack gives two sides of one length.
        let _ = self.limiter.process(&mut [left, right]);
    }

    fn reset(&mut self) {
        self.limiter.reset();
        for side in &mut self.late {
            side.fill(0.0);
        }
        self.oldest = 0;
        self.started = false;
        self.fed = false;
        self.idle = false;
    }

    fn latency(&self) -> usize {
        self.limiter.latency_frames()
    }

    fn delay(&mut self, left: &mut [f32], right: &mut [f32]) {
        // Without `process` before it: the limiter is switched off.
        self.idle |= !self.fed;
        self.fed = false;
        let Self { late, oldest, .. } = self;
        let [late_left, late_right] = late;
        for (left, right) in left.iter_mut().zip(right.iter_mut()) {
            core::mem::swap(left, &mut late_left[*oldest]);
            core::mem::swap(right, &mut late_right[*oldest]);
            *oldest += 1;
            if *oldest == late_left.len() {
                *oldest = 0;
            }
        }
    }
}

// ------------------------------------------------------------------ reverb

static REVERB: [Knob; 2] = [
    Knob::new("Mix", "", 0.0, 1.0, 0.15),
    Knob::new("Decay", "s", 0.1, 8.0, 1.4),
];

/// A [`Reverb`] with its decay in seconds. Its damping and the time before it answers stay where the reverb starts.
struct Room {
    reverb: Reverb,
    values: [f32; 2],
}

impl Room {
    fn new(sample_rate: u32) -> Option<Self> {
        let values = starts(&REVERB);
        let reverb = Reverb::new(sample_rate, Self::config(&values)).ok()?;
        Some(Self { reverb, values })
    }

    fn config(values: &[f32; 2]) -> ReverbConfig {
        ReverbConfig {
            decay_ms: values[1] * 1_000.0,
            mix: values[0],
            ..ReverbConfig::DEFAULT
        }
    }
}

impl Effect for Room {
    fn knobs(&self) -> &'static [Knob] {
        &REVERB
    }

    fn set(&mut self, knob: usize, value: f32) {
        if take(&REVERB, &mut self.values, knob, value) {
            self.reverb.set_config(Self::config(&self.values));
        }
    }

    fn get(&self, knob: usize) -> f32 {
        self.values.get(knob).copied().unwrap_or(0.0)
    }

    fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        // The rack gives two sides of one length.
        let _ = self.reverb.process(left, right);
    }

    fn reset(&mut self) {
        self.reverb.reset();
    }
}
