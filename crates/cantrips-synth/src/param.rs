//! The table of a synth's controls, and the values that glide to what was set.
//!
//! A synth has one table: a row per control with its name, range, unit, curve and first value. A page's knobs,
//! a test that moves every control, and a voice that reads a value all use this one table, so they cannot
//! disagree. A control's number is its place in the table.

use alloc::boxed::Box;

use cantrips::math::{expf, lnf, roundf};

use crate::glide::Glide;

/// How long a control takes to reach a new value, in seconds.
pub(crate) const SMOOTHING: f32 = 0.02;

/// What a control's value is measured in. It changes nothing in the sound: it is for whoever shows the value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    /// A plain number.
    None,
    /// A frequency in Hz.
    Hertz,
    /// A time in seconds.
    Seconds,
    /// A distance in pitch: 12 are an octave.
    Semitones,
    /// A part of a whole, from 0 to 1 in the table and shown as 0 to 100 %.
    Percent,
    /// A level in decibels.
    Decibels,
}

/// How a knob's way, from 0 to 1, is spread over the range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Curve {
    /// Equal parts of the way add equal amounts.
    Linear,
    /// Equal parts of the way multiply by equal factors, as the ear hears frequencies and times. The range must
    /// not contain 0.
    Log,
    /// Whole numbers only: a choice.
    Steps,
}

/// One control of a synth: a row of its table.
///
/// ```
/// use cantrips_synth::{Param, Unit};
/// let cutoff = Param::log("cutoff", "Cutoff", 20.0, 20_000.0, 2_000.0, Unit::Hertz);
/// assert!((cutoff.value_at(0.5) - 632.5).abs() < 0.1); // half way is the middle in octaves
/// assert_eq!(cutoff.position_of(20_000.0), 1.0);
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Param {
    /// A short name that never changes once people use it: saved values and pages find the control by it.
    pub id: &'static str,
    /// The name a person reads.
    pub name: &'static str,
    /// The lowest value.
    pub min: f32,
    /// The highest value.
    pub max: f32,
    /// The value before anything was set.
    pub default: f32,
    /// What the value is measured in.
    pub unit: Unit,
    /// How a knob's way is spread over the range.
    pub curve: Curve,
    /// The names of a choice's values, the first for 0. Empty for every other control.
    pub choices: &'static [&'static str],
}

impl Param {
    /// A control whose knob adds equal amounts for equal parts of its way.
    #[must_use]
    pub const fn linear(
        id: &'static str,
        name: &'static str,
        min: f32,
        max: f32,
        default: f32,
        unit: Unit,
    ) -> Self {
        Self {
            id,
            name,
            min,
            max,
            default,
            unit,
            curve: Curve::Linear,
            choices: &[],
        }
    }

    /// A control whose knob multiplies by equal factors for equal parts of its way: the right one for a
    /// frequency or a time. `min` must be above 0.
    #[must_use]
    pub const fn log(
        id: &'static str,
        name: &'static str,
        min: f32,
        max: f32,
        default: f32,
        unit: Unit,
    ) -> Self {
        Self {
            curve: Curve::Log,
            ..Self::linear(id, name, min, max, default, unit)
        }
    }

    /// A choice between named values. Its value is the number of the chosen one, counted from 0. On its way
    /// from one to another it passes the numbers between, which
    /// [`Oscillator::set_blend`](crate::Oscillator::set_blend) and
    /// [`Filter::set_blend`](crate::Filter::set_blend) turn into a mix.
    #[must_use]
    pub const fn choice(
        id: &'static str,
        name: &'static str,
        choices: &'static [&'static str],
        default: usize,
    ) -> Self {
        Self {
            curve: Curve::Steps,
            choices,
            ..Self::linear(
                id,
                name,
                0.0,
                choices.len().saturating_sub(1) as f32,
                default as f32,
                Unit::None,
            )
        }
    }

    /// The value at a knob position from 0 to 1. A position that is not a number counts as 0.
    #[must_use]
    pub fn value_at(&self, position: f32) -> f32 {
        let position = if position.is_nan() {
            0.0
        } else {
            position.clamp(0.0, 1.0)
        };
        let value = match self.curve {
            Curve::Log if self.min > 0.0 && self.max > 0.0 => {
                self.min * expf(position * lnf(self.max / self.min))
            }
            Curve::Steps => roundf(self.min + position * (self.max - self.min)),
            _ => self.min + position * (self.max - self.min),
        };
        // The ends are exact, whatever the last bit of the maths says.
        if position == 0.0 {
            self.min
        } else if position == 1.0 {
            self.max
        } else {
            self.in_range(value)
        }
    }

    /// The knob position, from 0 to 1, at which the control has `value`. The opposite of
    /// [`value_at`](Self::value_at).
    #[must_use]
    pub fn position_of(&self, value: f32) -> f32 {
        let value = self.in_range(value);
        if self.max == self.min {
            return 0.0;
        }
        let position = match self.curve {
            Curve::Log if self.min > 0.0 && self.max > 0.0 => {
                lnf(value / self.min) / lnf(self.max / self.min)
            }
            _ => (value - self.min) / (self.max - self.min),
        };
        position.clamp(0.0, 1.0)
    }

    /// `value` brought into the range, and to a whole number for a choice. A value that is not a number gives
    /// the default.
    #[must_use]
    pub fn in_range(&self, value: f32) -> f32 {
        if value.is_nan() {
            return self.default;
        }
        let (low, high) = (self.min.min(self.max), self.min.max(self.max));
        let value = value.clamp(low, high);
        if self.curve == Curve::Steps {
            roundf(value)
        } else {
            value
        }
    }
}

/// The values of a table, each gliding to what was set last. [`Instrument`](crate::Instrument) owns one; it
/// also works alone.
///
/// A value set before the first [`tick`](Self::tick) holds at once. After that a new value is reached in
/// 20 ms, in a straight line.
///
/// ```
/// use cantrips_synth::{Param, Params, Unit};
/// let table = [Param::linear("volume", "Volume", 0.0, 1.0, 0.8, Unit::Percent)];
/// let mut controls = Params::new(48_000, &table);
/// assert_eq!(controls.tick()[0], 0.8);
/// controls.set(0, 0.2);
/// assert!(controls.tick()[0] < 0.8); // on its way
/// assert_eq!(controls.get(0), 0.2); // what was set
/// ```
#[derive(Clone, Debug)]
pub struct Params {
    table: Box<[Param]>,
    /// What was set.
    targets: Box<[f32]>,
    glides: Box<[Glide]>,
    /// The values of the last frame.
    values: Box<[f32]>,
    /// How many values are on their way.
    moving: usize,
    started: bool,
}

impl Params {
    /// Every control at its default. `rate` is the sample rate in Hz, brought into 4 000 to 768 000.
    #[must_use]
    pub fn new(rate: u32, table: &[Param]) -> Self {
        let defaults: Box<[f32]> = table
            .iter()
            .map(|param| param.in_range(param.default))
            .collect();
        Self {
            table: table.into(),
            glides: defaults
                .iter()
                .map(|&value| Glide::new(rate, SMOOTHING, value))
                .collect(),
            values: defaults.clone(),
            targets: defaults,
            moving: 0,
            started: false,
        }
    }

    /// The table.
    #[must_use]
    pub fn table(&self) -> &[Param] {
        &self.table
    }

    /// The number of the control with this id, if the table has one.
    #[must_use]
    pub fn index(&self, id: &str) -> Option<usize> {
        self.table.iter().position(|param| param.id == id)
    }

    /// Sets a control by its number. The value is brought into the control's range. Returns false, and changes
    /// nothing, if there is no such control or the value is not a number.
    pub fn set(&mut self, index: usize, value: f32) -> bool {
        let Some(param) = self.table.get(index) else {
            return false;
        };
        if value.is_nan() {
            return false;
        }
        let value = param.in_range(value);
        if !self.started {
            self.glides[index].jump(value);
            self.values[index] = value;
        } else if value != self.targets[index] {
            // Every value is looked at once more, at the next frame.
            self.moving = self.table.len();
        }
        self.targets[index] = value;
        true
    }

    /// Sets a control by a knob position from 0 to 1. See [`set`](Self::set).
    pub fn set_position(&mut self, index: usize, position: f32) -> bool {
        match self.table.get(index) {
            Some(param) if !position.is_nan() => {
                let value = param.value_at(position);
                self.set(index, value)
            }
            _ => false,
        }
    }

    /// What a control was set to, or its default. 0 if there is no such control.
    #[must_use]
    pub fn get(&self, index: usize) -> f32 {
        self.targets.get(index).copied().unwrap_or(0.0)
    }

    /// The knob position of what a control was set to. 0 if there is no such control.
    #[must_use]
    pub fn position(&self, index: usize) -> f32 {
        self.table
            .get(index)
            .map_or(0.0, |param| param.position_of(self.targets[index]))
    }

    /// True while a value is on its way.
    #[must_use]
    pub fn is_moving(&self) -> bool {
        self.moving > 0
    }

    /// The values of the next frame, in the order of the table. While nothing moves this costs nothing.
    #[inline]
    pub fn tick(&mut self) -> &[f32] {
        self.started = true;
        if self.moving > 0 {
            self.moving = 0;
            for ((value, glide), target) in self
                .values
                .iter_mut()
                .zip(self.glides.iter_mut())
                .zip(self.targets.iter())
            {
                *value = glide.tick(*target);
                self.moving += usize::from(glide.is_moving());
            }
        }
        &self.values
    }

    /// Snaps every control to its target and clears the started state so changes before the next frame hold at once.
    pub(crate) fn snap(&mut self) {
        for ((value, glide), &target) in self
            .values
            .iter_mut()
            .zip(self.glides.iter_mut())
            .zip(self.targets.iter())
        {
            glide.jump(target);
            *value = target;
        }
        self.moving = 0;
        self.started = false;
    }
}
