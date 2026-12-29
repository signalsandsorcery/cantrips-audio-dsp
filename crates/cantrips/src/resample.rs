//! Standalone streaming arbitrary-ratio multi-channel resampler.
//!
//! [`Resampler`] converts planar `f32` audio streams of `1..=16` channels between any two sample rates in
//! `4,000..=768,000` Hz, or across an arbitrary continuous step ratio `step_in_per_out = input_rate / output_rate`
//! (`0.01..=100.0`).
//!
//! - **Zero real-time allocations.** All history ring buffers and filter scratch space are allocated once in
//!   [`Resampler::new`] or [`Resampler::with_ratio`]. [`Resampler::process`], [`Resampler::set_rates`],
//!   [`Resampler::set_ratio`] and [`Resampler::reset`] never allocate, free, lock or block.
//! - **Anti-aliased across extreme ratios.** Uses a 48-zero-crossing Kaiser-windowed sinc (`β = 8.6`, > 85 dB
//!   stopband attenuation) whose cutoff scales dynamically as `min(1.0, 0.90 / step)` so downsampling ratios
//!   well beyond `4x` (such as `384,000 -> 44,100` Hz or `192,000 -> 16,000` Hz) cleanly low-pass above
//!   `0.45 * output_rate` without aliasing.
//! - **Clickless ASRC & varispeed.** Changes via [`Resampler::set_rates`] and [`Resampler::set_ratio`] glide
//!   exponentially per output sample so hardware clock-drift compensation and game varispeed sweeps never click.
//!
//! ```
//! use cantrips::resample::Resampler;
//!
//! let mut resampler = Resampler::new(2, 44_100, 48_000).unwrap();
//! let left_in = [0.0_f32; 441];
//! let right_in = [0.0_f32; 441];
//! let (mut left_out, mut right_out) = ([0.0_f32; 512], [0.0_f32; 512]);
//! let (consumed, written) = resampler.process(
//!     &[&left_in, &right_in],
//!     &mut [&mut left_out, &mut right_out],
//! );
//! assert_eq!(consumed, 441);
//! assert!(written > 450);
//! ```

use alloc::vec;
use alloc::vec::Vec;
use core::error::Error;
use core::f64::consts::PI;
use core::fmt;

use crate::math::{ceil, exp, floor, ln, sin};

/// Maximum number of channels supported by [`Resampler`].
pub const MAX_CHANNELS: usize = 16;

/// Lowest step ratio (`input_rate / output_rate`) accepted by [`Resampler::with_ratio`] and [`Resampler::set_ratio`].
pub const MIN_RATIO: f64 = 0.01;

/// Highest step ratio (`input_rate / output_rate`) accepted by [`Resampler::with_ratio`] and [`Resampler::set_ratio`].
pub const MAX_RATIO: f64 = 100.0;

/// Sinc zero-crossings per side at unit scale (48 taps total at `cutoff = 1.0`).
const HALF_CROSSINGS: usize = 24;
/// Sub-phases per zero-crossing in the precomputed Kaiser-sinc table.
const TABLE_PHASES: usize = 512;
/// Pre-normalized polyphase rows for `cutoff == 1.0` (`step <= 0.90`).
const POLY_UNIT_PHASES: usize = 512;
/// Number of taps in each `cutoff == 1.0` polyphase row (`2 * HALF_CROSSINGS`).
const POLY_UNIT_TAPS: usize = 2 * HALF_CROSSINGS;
/// Per-instance pre-normalized polyphase cache rows for steady `cutoff < 1.0` ratios.
const POLY_CACHE_PHASES: usize = 512;
/// Stack-allocated weight fast-path capacity (covers `44.1 <-> 48 kHz` and `96 -> 48 kHz`).
const STACK_TAPS: usize = 128;
/// Last index of the Kaiser-sinc half-wing table (`h(HALF_CROSSINGS) = 0`).
const TABLE_EDGE: usize = HALF_CROSSINGS * TABLE_PHASES;
/// Kaiser window shape parameter (`~87 dB` sidelobe rejection).
const KAISER_BETA: f64 = 8.6;
/// Normalized anti-aliasing cutoff relative to Nyquist (`0.90` -> `0.45 * output_rate`).
const CUTOFF_SCALE: f64 = 0.90;
/// Maximum filter half-width in input frames (caps tap count only above ~38x downsampling).
const MAX_WING: usize = 1024;
/// Maximum number of filter taps evaluated for a single output frame.
const MAX_TAPS: usize = 2 * MAX_WING + 4;
/// Power-of-two per-channel ring buffer capacity (`>= 2 * MAX_WING + batch headroom`).
const RING_LEN: usize = 4096;
const RING_MASK: usize = RING_LEN - 1;
/// Initial read cursor offset inside the zeroed ring buffer so `pos - MAX_WING >= 0` from frame 0.
const BASE_POS: u64 = (MAX_WING + 2) as u64;
/// Nominal glide time constant in seconds for dynamic ratio changes (~10 ms).
const GLIDE_TAU_SECONDS: f64 = 0.010;
/// Nominal output rate assumed when constructed via [`Resampler::with_ratio`].
const NOMINAL_RATE_HZ: f64 = 48_000.0;
/// Input samples smaller than this magnitude are flushed to `0.0` to prevent subnormal filter products.
const SUBNORMAL_FLOOR: f32 = 1e-24;

/// Why creating a [`Resampler`] failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ResampleError {
    /// Channel count is outside `1..=16` ([`MAX_CHANNELS`]).
    Channels(usize),
    /// Input or output sample rate is outside `4,000..=768,000` Hz.
    SampleRate(u32),
    /// Step ratio (`input_rate / output_rate`) is non-finite or outside `0.01..=100.0`.
    Ratio,
}

impl fmt::Display for ResampleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Channels(count) => {
                write!(f, "channel count {count} is not within 1 to {MAX_CHANNELS}")
            }
            Self::SampleRate(rate) => {
                write!(f, "sample rate {rate} Hz is not within 4000 to 768000 Hz")
            }
            Self::Ratio => {
                write!(f, "resample step ratio must be within 0.01 to 100.0")
            }
        }
    }
}

impl Error for ResampleError {}

// ------------------------------------------------ const-evaluated Kaiser tables

/// `sin(pi * f)` for `f in [0, 1]` by Taylor series (error `< 1e-16`), deterministic across all platforms.
const fn const_sin_pi(f: f64) -> f64 {
    let g = if f > 0.5 { 1.0 - f } else { f };
    let x = PI * g;
    let x2 = x * x;
    let mut term = x;
    let mut sum = x;
    let mut n = 1u32;
    while n < 13 {
        term = -term * x2 / ((2 * n) * (2 * n + 1)) as f64;
        sum += term;
        n += 1;
    }
    sum
}

/// Square root for `0 <= v <= 1` by Newton's method from above.
const fn const_sqrt01(v: f64) -> f64 {
    if v <= 0.0 {
        return 0.0;
    }
    let mut y = 1.0;
    loop {
        let next = 0.5 * (y + v / y);
        if next >= y {
            return y;
        }
        y = next;
    }
}

/// Modified Bessel function `I0(x)` by its power series.
const fn const_bessel_i0(x: f64) -> f64 {
    let q = x * x / 4.0;
    let mut term = 1.0;
    let mut sum = 1.0;
    let mut k = 1.0;
    while term > sum * 1e-18 {
        term = term * q / (k * k);
        sum += term;
        k += 1.0;
    }
    sum
}

/// Builds `h(u) = sinc(u) * I0(beta * sqrt(1 - (u / HALF_CROSSINGS)^2)) / I0(beta)` for `u = j / TABLE_PHASES`.
const fn build_kaiser_sinc() -> [f32; TABLE_EDGE + 2] {
    let i0b = const_bessel_i0(KAISER_BETA);
    let mut out = [0.0f32; TABLE_EDGE + 2];
    out[0] = 1.0;
    let mut j = 1;
    while j < TABLE_EDGE {
        let r = j as f64 / TABLE_EDGE as f64;
        let w = const_bessel_i0(KAISER_BETA * const_sqrt01(1.0 - r * r)) / i0b;
        let n = j / TABLE_PHASES;
        let s = const_sin_pi((j % TABLE_PHASES) as f64 / TABLE_PHASES as f64);
        let u = j as f64 / TABLE_PHASES as f64;
        let sign = if n.is_multiple_of(2) { 1.0 } else { -1.0 };
        let val = (sign * s / (PI * u) * w) as f32;
        let mag = if val < 0.0 { -val } else { val };
        out[j] = if mag < 1e-9 { 0.0 } else { val };
        j += 1;
    }
    out
}

/// Builds the pure Kaiser half-window `w(r) = I0(beta * sqrt(1 - r^2)) / I0(beta)` for `r in [0, 1]`.
const fn build_kaiser_window() -> [f32; TABLE_PHASES + 2] {
    let i0b = const_bessel_i0(KAISER_BETA);
    let mut out = [0.0f32; TABLE_PHASES + 2];
    out[0] = 1.0;
    let mut j = 1;
    while j < TABLE_PHASES {
        let r = j as f64 / TABLE_PHASES as f64;
        out[j] = (const_bessel_i0(KAISER_BETA * const_sqrt01(1.0 - r * r)) / i0b) as f32;
        j += 1;
    }
    out
}

/// Evaluates `KAISER_SINC` at compile time for `u >= 0` (`0` for `u >= HALF_CROSSINGS`).
const fn const_eval_kaiser_sinc(table: &[f32; TABLE_EDGE + 2], u: f64) -> f64 {
    let scaled = u * TABLE_PHASES as f64;
    let idx = scaled as usize;
    if idx >= TABLE_EDGE {
        return 0.0;
    }
    let frac = scaled - idx as f64;
    let a = table[idx] as f64;
    let b = table[idx + 1] as f64;
    a + frac * (b - a)
}

/// Builds pre-normalized `POLY_UNIT_TAPS`-tap rows for `cutoff == 1.0` (`step <= 0.90`).
/// Row `p` corresponds to `frac = p / POLY_UNIT_PHASES` with tap `i` at
/// `t = (i - (HALF_CROSSINGS - 1)) - frac`.
const fn build_poly_unit() -> [[f32; POLY_UNIT_TAPS]; POLY_UNIT_PHASES + 1] {
    let table = build_kaiser_sinc();
    let mut out = [[0.0f32; POLY_UNIT_TAPS]; POLY_UNIT_PHASES + 1];
    let mut p = 0;
    while p <= POLY_UNIT_PHASES {
        let frac = p as f64 / POLY_UNIT_PHASES as f64;
        let mut raw = [0.0f64; POLY_UNIT_TAPS];
        let mut sum = 0.0f64;
        let mut i = 0;
        while i < POLY_UNIT_TAPS {
            let t = (i as f64 - (HALF_CROSSINGS as f64 - 1.0)) - frac;
            let u = if t < 0.0 { -t } else { t };
            let w = const_eval_kaiser_sinc(&table, u);
            raw[i] = w;
            sum += w;
            i += 1;
        }
        let inv = if sum > 1e-12 || sum < -1e-12 {
            1.0 / sum
        } else {
            0.0
        };
        let mut i = 0;
        while i < POLY_UNIT_TAPS {
            out[p][i] = (raw[i] * inv) as f32;
            i += 1;
        }
        p += 1;
    }
    out
}

#[allow(long_running_const_eval)]
#[allow(clippy::large_const_arrays)]
static KAISER_SINC: [f32; TABLE_EDGE + 2] = build_kaiser_sinc();

static KAISER_WINDOW: [f32; TABLE_PHASES + 2] = build_kaiser_window();

#[allow(long_running_const_eval)]
#[allow(clippy::large_const_arrays)]
static POLY_UNIT: [[f32; POLY_UNIT_TAPS]; POLY_UNIT_PHASES + 1] = build_poly_unit();

/// Four-accumulator dot product so LLVM auto-vectorizes across NEON, SSE/AVX, and Wasm SIMD.
#[inline(always)]
fn dot_product(w: &[f32], x: &[f32]) -> f32 {
    let mut s0 = 0.0f32;
    let mut s1 = 0.0f32;
    let mut s2 = 0.0f32;
    let mut s3 = 0.0f32;
    let (wc, wr) = w.as_chunks::<4>();
    let (xc, xr) = x.as_chunks::<4>();
    for (wa, xa) in wc.iter().zip(xc.iter()) {
        s0 += wa[0] * xa[0];
        s1 += wa[1] * xa[1];
        s2 += wa[2] * xa[2];
        s3 += wa[3] * xa[3];
    }
    let mut acc = (s0 + s1) + (s2 + s3);
    for (&wi, &xi) in wr.iter().zip(xr.iter()) {
        acc += wi * xi;
    }
    acc
}

/// Evaluates `KAISER_SINC` at `u >= 0` (`0` for `u >= HALF_CROSSINGS`) by linear interpolation.
#[cfg(test)]
#[inline(always)]
fn eval_kaiser_sinc(u: f64) -> f32 {
    let scaled = u * TABLE_PHASES as f64;
    let idx = scaled as usize;
    if idx >= TABLE_EDGE {
        return 0.0;
    }
    let frac = (scaled - idx as f64) as f32;
    let a = KAISER_SINC[idx];
    let b = KAISER_SINC[idx + 1];
    a + frac * (b - a)
}

/// Evaluates `KAISER_SINC` at a pre-scaled index `scaled = u * TABLE_PHASES >= 0`.
#[inline(always)]
fn eval_kaiser_sinc_scaled(scaled: f64) -> f32 {
    let idx = scaled as usize;
    if idx >= TABLE_EDGE {
        return 0.0;
    }
    let frac = (scaled - idx as f64) as f32;
    let a = KAISER_SINC[idx];
    let b = KAISER_SINC[idx + 1];
    a + frac * (b - a)
}

/// Evaluates `sinc(u) * kaiser_window(r)` for extreme downsampling (`raw_wing > MAX_WING`), where `r in [0, 1)`.
#[inline]
fn eval_capped_sinc(u: f64, r: f64) -> f32 {
    if r >= 1.0 {
        return 0.0;
    }
    let w_scaled = r * TABLE_PHASES as f64;
    let w_idx = w_scaled as usize;
    let w_frac = (w_scaled - w_idx as f64) as f32;
    let w = KAISER_WINDOW[w_idx] + w_frac * (KAISER_WINDOW[w_idx + 1] - KAISER_WINDOW[w_idx]);
    let sinc = if u < 1e-8 {
        1.0
    } else {
        let x = PI * u;
        (sin(x) / x) as f32
    };
    sinc * w
}

#[inline(always)]
fn clean_sample(x: f32) -> f32 {
    if x.is_finite() && x.abs() >= SUBNORMAL_FLOOR {
        x
    } else {
        0.0
    }
}

#[inline]
fn cutoff_and_wing(step: f64) -> (f64, f64, bool) {
    let cutoff = (CUTOFF_SCALE / step).min(1.0);
    let raw_wing = HALF_CROSSINGS as f64 / cutoff;
    if raw_wing <= MAX_WING as f64 {
        (cutoff, raw_wing, false)
    } else {
        (cutoff, MAX_WING as f64, true)
    }
}

#[inline]
fn glide_alpha_for_rate(output_rate_hz: f64) -> f64 {
    let tau_frames = (GLIDE_TAU_SECONDS * output_rate_hz).max(32.0);
    1.0 - exp(-1.0 / tau_frames)
}

/// Streaming arbitrary-ratio N-channel (`1..=16`) windowed-sinc resampler.
///
/// The step ratio convention throughout this type is **`step_in_per_out = input_rate / output_rate`**
/// (input frames advanced per output frame produced):
/// - `step < 1.0` upsamples (e.g. `44,100 -> 48,000` Hz has `step = 0.91875`),
/// - `step == 1.0` runs at unity rate,
/// - `step > 1.0` downsamples (e.g. `384,000 -> 44,100` Hz has `step ≈ 8.7075`).
#[derive(Clone, Debug)]
pub struct Resampler {
    channels: usize,
    rings: Vec<[f32; RING_LEN]>,
    weights: Vec<f32>,
    /// Pre-normalized polyphase filter rows for steady `cutoff < 1.0` ratios (`tap_count <= STACK_TAPS`).
    poly_cache: Vec<f32>,
    /// `f64::to_bits` of the `step` currently cached in `poly_cache`, or `u64::MAX` when unused.
    poly_cache_step_bits: u64,
    /// Number of taps per row in `poly_cache`, or `0` when unused.
    poly_cache_taps: usize,
    /// Filter half-width `ceil(wing)` matching `poly_cache` row alignment.
    poly_cache_half_w: u64,
    /// Oldest logical input index retained in `rings`.
    oldest: u64,
    /// Next logical input index to be written into `rings`.
    written: u64,
    /// Current read position in logical input-frame coordinates.
    pos: f64,
    /// Instantaneous step (`input_frames / output_frame`).
    current_step: f64,
    /// Target step (`input_frames / output_frame`).
    target_step: f64,
    /// `ln(current_step)` for exponential per-sample ratio glide.
    log_step: f64,
    /// `ln(target_step)`.
    target_log_step: f64,
    /// Per-output-sample exponential smoothing coefficient in log-ratio space.
    glide_alpha: f64,
    /// True once at least one output or input frame has been processed since `new` or `reset`.
    started: bool,
}

impl Resampler {
    /// Creates a streaming resampler for `1..=16` channels between `input_rate` and `output_rate`
    /// (`4,000..=768,000` Hz).
    ///
    /// # Errors
    ///
    /// Returns [`ResampleError::Channels`] if `channels` is not in `1..=16`, or
    /// [`ResampleError::SampleRate`] if either rate is outside `4,000..=768,000` Hz.
    pub fn new(channels: usize, input_rate: u32, output_rate: u32) -> Result<Self, ResampleError> {
        if !(1..=MAX_CHANNELS).contains(&channels) {
            return Err(ResampleError::Channels(channels));
        }
        if !(crate::MIN_RATE..=crate::MAX_RATE).contains(&input_rate) {
            return Err(ResampleError::SampleRate(input_rate));
        }
        if !(crate::MIN_RATE..=crate::MAX_RATE).contains(&output_rate) {
            return Err(ResampleError::SampleRate(output_rate));
        }
        let step = f64::from(input_rate) / f64::from(output_rate);
        Ok(Self::build(
            channels,
            step,
            glide_alpha_for_rate(f64::from(output_rate)),
        ))
    }

    /// Creates a streaming resampler for `1..=16` channels with an explicit step ratio
    /// `step_in_per_out = input_rate / output_rate` in `0.01..=100.0`.
    ///
    /// A ratio below `1.0` upsamples (more output frames than input frames); a ratio above `1.0`
    /// downsamples (fewer output frames than input frames).
    ///
    /// # Errors
    ///
    /// Returns [`ResampleError::Channels`] if `channels` is not in `1..=16`, or
    /// [`ResampleError::Ratio`] if `step_in_per_out` is non-finite or outside `0.01..=100.0`.
    pub fn with_ratio(channels: usize, step_in_per_out: f64) -> Result<Self, ResampleError> {
        if !(1..=MAX_CHANNELS).contains(&channels) {
            return Err(ResampleError::Channels(channels));
        }
        if !step_in_per_out.is_finite() || !(MIN_RATIO..=MAX_RATIO).contains(&step_in_per_out) {
            return Err(ResampleError::Ratio);
        }
        Ok(Self::build(
            channels,
            step_in_per_out,
            glide_alpha_for_rate(NOMINAL_RATE_HZ),
        ))
    }

    fn build(channels: usize, step: f64, glide_alpha: f64) -> Self {
        let log_step = ln(step);
        let (_, wing, _) = cutoff_and_wing(step);
        let lead = (ceil(wing) as u64).max(1);
        let mut r = Self {
            channels,
            rings: vec![[0.0f32; RING_LEN]; channels],
            weights: vec![0.0f32; MAX_TAPS],
            poly_cache: vec![0.0f32; (POLY_CACHE_PHASES + 1) * STACK_TAPS],
            poly_cache_step_bits: u64::MAX,
            poly_cache_taps: 0,
            poly_cache_half_w: 0,
            oldest: 0,
            written: BASE_POS + lead - 1,
            pos: BASE_POS as f64,
            current_step: step,
            target_step: step,
            log_step,
            target_log_step: log_step,
            glide_alpha,
            started: false,
        };
        r.refresh_poly_cache(step);
        r
    }

    /// Rebuilds the pre-normalized per-instance polyphase table for steady `cutoff < 1.0` ratios
    /// without allocating. Leaves `poly_cache_taps = 0` when `POLY_UNIT` or the general loop applies.
    fn refresh_poly_cache(&mut self, step: f64) {
        let bits = step.to_bits();
        if self.poly_cache_step_bits == bits {
            return;
        }
        self.poly_cache_step_bits = bits;
        let (cutoff, wing, capped) = cutoff_and_wing(step);
        if cutoff >= 1.0 || capped {
            self.poly_cache_taps = 0;
            self.poly_cache_half_w = 0;
            return;
        }
        let half_w = ceil(wing) as usize;
        let taps = 2 * half_w + 1;
        if taps > STACK_TAPS {
            self.poly_cache_taps = 0;
            self.poly_cache_half_w = 0;
            return;
        }
        let phase_scale = cutoff * TABLE_PHASES as f64;
        for p in 0..=POLY_CACHE_PHASES {
            let frac = p as f64 / POLY_CACHE_PHASES as f64;
            let row = &mut self.poly_cache[p * taps..(p + 1) * taps];
            let mut sum = 0.0f32;
            let mut u_scaled = (half_w as f64 + frac) * phase_scale;
            for slot in &mut row[..=half_w] {
                let w = eval_kaiser_sinc_scaled(u_scaled.max(0.0));
                *slot = w;
                sum += w;
                u_scaled -= phase_scale;
            }
            let mut u_right = (1.0 - frac) * phase_scale;
            for slot in &mut row[half_w + 1..taps] {
                let w = eval_kaiser_sinc_scaled(u_right.max(0.0));
                *slot = w;
                sum += w;
                u_right += phase_scale;
            }
            let inv = if sum.abs() > 1e-12 { 1.0 / sum } else { 0.0 };
            for slot in row {
                *slot *= inv;
            }
        }
        self.poly_cache_taps = taps;
        self.poly_cache_half_w = half_w as u64;
    }

    /// Dynamically updates the input and output sample rates (clamped to `4,000..=768,000` Hz).
    ///
    /// Before the first processed frame after creation or [`reset`](Self::reset), the new ratio holds
    /// at once. During streaming playback, the step ratio glides exponentially per output sample for
    /// clickless asynchronous clock-drift tracking and rate changes.
    pub fn set_rates(&mut self, input_rate: u32, output_rate: u32) {
        let in_r = input_rate.clamp(crate::MIN_RATE, crate::MAX_RATE);
        let out_r = output_rate.clamp(crate::MIN_RATE, crate::MAX_RATE);
        self.glide_alpha = glide_alpha_for_rate(f64::from(out_r));
        self.apply_target_step(f64::from(in_r) / f64::from(out_r));
    }

    /// Dynamically updates the step ratio `step_in_per_out = input_rate / output_rate`
    /// (clamped to `0.01..=100.0`; `NaN` is ignored).
    ///
    /// Before the first processed frame after creation or [`reset`](Self::reset), the new ratio holds
    /// at once. During streaming playback, the step ratio glides exponentially per output sample for
    /// clickless ASRC and varispeed pitch modulation.
    pub fn set_ratio(&mut self, step_in_per_out: f64) {
        if step_in_per_out.is_nan() {
            return;
        }
        let clamped = step_in_per_out.clamp(MIN_RATIO, MAX_RATIO);
        self.apply_target_step(clamped);
    }

    fn apply_target_step(&mut self, step: f64) {
        self.target_step = step;
        self.target_log_step = ln(step);
        if !self.started {
            self.current_step = step;
            self.log_step = self.target_log_step;
            let (_, wing, _) = cutoff_and_wing(step);
            let lead = (ceil(wing) as u64).max(1);
            self.oldest = 0;
            self.pos = BASE_POS as f64;
            self.written = BASE_POS + lead - 1;
            self.refresh_poly_cache(step);
        }
    }

    /// Number of channels configured at creation.
    #[must_use]
    pub fn channels(&self) -> usize {
        self.channels
    }

    /// Current instantaneous step ratio (`input_frames / output_frame`).
    #[must_use]
    pub fn ratio(&self) -> f64 {
        self.current_step
    }

    /// Target step ratio (`input_frames / output_frame`) that the resampler rests at or is gliding toward.
    #[must_use]
    pub fn target_ratio(&self) -> f64 {
        self.target_step
    }

    /// Algorithmic pipeline latency from input to output, in **output frames**.
    #[must_use]
    pub fn latency_frames(&self) -> f64 {
        ((self.written as f64 - self.pos) / self.current_step).max(0.0)
    }

    /// Clears all internal filter history to silence and completes any ratio glide in progress.
    /// Does not allocate.
    pub fn reset(&mut self) {
        for ring in &mut self.rings {
            ring.fill(0.0);
        }
        self.current_step = self.target_step;
        self.log_step = self.target_log_step;
        let (_, wing, _) = cutoff_and_wing(self.current_step);
        let lead = (ceil(wing) as u64).max(1);
        self.oldest = 0;
        self.pos = BASE_POS as f64;
        self.written = BASE_POS + lead - 1;
        self.started = false;
        self.refresh_poly_cache(self.current_step);
    }

    /// Computes what the next output sample's `(step, log_step)` will be without mutating state.
    #[inline]
    fn peek_next_step(&self) -> (f64, f64) {
        if self.log_step == self.target_log_step {
            return (self.current_step, self.log_step);
        }
        let diff = self.target_log_step - self.log_step;
        if diff.abs() < 1e-12 {
            (self.target_step, self.target_log_step)
        } else {
            let next_log = self.log_step + self.glide_alpha * diff;
            (exp(next_log), next_log)
        }
    }

    /// Streams planar input slices into planar output slices without allocating.
    ///
    /// Returns `(input_frames_consumed, output_frames_written)`. If `inputs` or `outputs` does not
    /// have [`channels`](Self::channels) slices, returns `(0, 0)` without modifying state. Non-finite
    /// and subnormal (`|x| < 1e-24`) input samples are treated as `0.0`.
    pub fn process(&mut self, inputs: &[&[f32]], outputs: &mut [&mut [f32]]) -> (usize, usize) {
        if inputs.len() != self.channels || outputs.len() != self.channels {
            return (0, 0);
        }
        let in_total = inputs.iter().map(|c| c.len()).min().unwrap_or(0);
        let out_total = outputs.iter().map(|c| c.len()).min().unwrap_or(0);
        if in_total == 0 && out_total == 0 {
            return (0, 0);
        }

        self.started = true;
        let mut in_consumed = 0usize;
        let mut out_written = 0usize;

        loop {
            // Retire history frames further back than `MAX_WING + 2` behind `pos`.
            let keep_from = (floor(self.pos) as u64).saturating_sub(BASE_POS);
            if keep_from > self.oldest {
                self.oldest = keep_from.min(self.written);
            }

            // Ingest only as many input frames as needed to satisfy the remaining output buffer
            // (and fit in the ring buffer), so latency stays minimal when pulling small output blocks
            // from a large input slice while still consuming entire blocks in push-oriented loops.
            let mut progressed = false;
            if in_consumed < in_total && out_written < out_total {
                let rem_out = out_total - out_written;
                let step_hi = self.current_step.max(self.target_step);
                let (_, wing_cur, _) = cutoff_and_wing(self.current_step);
                let (_, wing_tgt, _) = cutoff_and_wing(self.target_step);
                let wing_hi = wing_cur.max(wing_tgt);
                let target_written =
                    ceil(self.pos + (rem_out.saturating_sub(1) as f64) * step_hi + wing_hi) as u64;
                let needed_for_out = target_written.saturating_sub(self.written) as usize;
                let used = (self.written - self.oldest) as usize;
                let room = RING_LEN.saturating_sub(used);
                let take = (in_total - in_consumed).min(room).min(needed_for_out);
                if take > 0 {
                    let write_start = self.written as usize;
                    for (ring, src) in self.rings.iter_mut().zip(inputs.iter()) {
                        let slice = &src[in_consumed..in_consumed + take];
                        let first_slot = write_start & RING_MASK;
                        let first_len = take.min(RING_LEN - first_slot);
                        for (dst, &x) in ring[first_slot..first_slot + first_len]
                            .iter_mut()
                            .zip(&slice[..first_len])
                        {
                            *dst = clean_sample(x);
                        }
                        if first_len < take {
                            let rem = take - first_len;
                            for (dst, &x) in ring[..rem].iter_mut().zip(&slice[first_len..]) {
                                *dst = clean_sample(x);
                            }
                        }
                    }
                    self.written += take as u64;
                    in_consumed += take;
                    progressed = true;
                }
            }

            // Produce output frames while lookahead is available and output space remains.
            let steady = self.log_step == self.target_log_step;
            if steady && self.poly_cache_step_bits != self.current_step.to_bits() {
                self.refresh_poly_cache(self.current_step);
            }
            let (steady_cutoff, steady_wing, steady_capped) = cutoff_and_wing(self.current_step);
            let steady_phase_scale = steady_cutoff * TABLE_PHASES as f64;
            let mut stack_weights = [0.0f32; STACK_TAPS];

            while out_written < out_total {
                let (step, next_log_step, cutoff, wing, capped, phase_scale) = if steady {
                    (
                        self.current_step,
                        self.log_step,
                        steady_cutoff,
                        steady_wing,
                        steady_capped,
                        steady_phase_scale,
                    )
                } else {
                    let (s, nl) = self.peek_next_step();
                    let (c, w, cap) = cutoff_and_wing(s);
                    (s, nl, c, w, cap, c * TABLE_PHASES as f64)
                };
                let right_needed = ceil(self.pos + wing) as u64;
                if right_needed > self.written {
                    break;
                }

                // Commit the per-sample exponential ratio glide step.
                self.current_step = step;
                self.log_step = next_log_step;

                // Fast pre-normalized polyphase path for cutoff == 1.0 (step <= 0.90).
                if cutoff == 1.0 {
                    let pos_floor = floor(self.pos);
                    let base_k = pos_floor as u64;
                    let start_k = base_k.saturating_sub((HALF_CROSSINGS - 1) as u64);
                    if start_k >= self.oldest
                        && right_needed >= start_k
                        && base_k >= (HALF_CROSSINGS - 1) as u64
                    {
                        let active_taps = ((right_needed - start_k) as usize).min(POLY_UNIT_TAPS);
                        let frac = self.pos - pos_floor;
                        let p_scaled = frac * POLY_UNIT_PHASES as f64;
                        let p_idx = (p_scaled as usize).min(POLY_UNIT_PHASES - 1);
                        let alpha = (p_scaled - p_idx as f64) as f32;
                        let r0 = &POLY_UNIT[p_idx];
                        let r1 = &POLY_UNIT[p_idx + 1];
                        let w = &mut stack_weights[..active_taps];
                        for i in 0..active_taps {
                            w[i] = r0[i] + alpha * (r1[i] - r0[i]);
                        }
                        let ring_start = (start_k as usize) & RING_MASK;
                        let first_span = active_taps.min(RING_LEN - ring_start);
                        let second_span = active_taps - first_span;
                        let (w1, w2) = w.split_at(first_span);
                        for (ring, out_ch) in self.rings.iter().zip(outputs.iter_mut()) {
                            let mut acc =
                                dot_product(w1, &ring[ring_start..ring_start + first_span]);
                            if second_span > 0 {
                                acc += dot_product(w2, &ring[..second_span]);
                            }
                            out_ch[out_written] = if acc.is_finite() && acc.abs() >= SUBNORMAL_FLOOR
                            {
                                acc
                            } else {
                                0.0
                            };
                        }
                        self.pos += step;
                        out_written += 1;
                        progressed = true;
                        continue;
                    }
                } else if steady && self.poly_cache_taps > 0 {
                    let pos_floor = floor(self.pos);
                    let base_k = pos_floor as u64;
                    let half_w = self.poly_cache_half_w;
                    let taps = self.poly_cache_taps;
                    let start_k = base_k.saturating_sub(half_w);
                    if base_k >= half_w && start_k >= self.oldest && right_needed >= start_k {
                        let active_taps = ((right_needed - start_k) as usize).min(taps);
                        let frac = self.pos - pos_floor;
                        let p_scaled = frac * POLY_CACHE_PHASES as f64;
                        let p_idx = (p_scaled as usize).min(POLY_CACHE_PHASES - 1);
                        let alpha = (p_scaled - p_idx as f64) as f32;
                        let r0 = &self.poly_cache[p_idx * taps..(p_idx + 1) * taps];
                        let r1 = &self.poly_cache[(p_idx + 1) * taps..(p_idx + 2) * taps];
                        let w = &mut stack_weights[..active_taps];
                        for i in 0..active_taps {
                            w[i] = r0[i] + alpha * (r1[i] - r0[i]);
                        }
                        let ring_start = (start_k as usize) & RING_MASK;
                        let first_span = active_taps.min(RING_LEN - ring_start);
                        let second_span = active_taps - first_span;
                        let (w1, w2) = w.split_at(first_span);
                        for (ring, out_ch) in self.rings.iter().zip(outputs.iter_mut()) {
                            let mut acc =
                                dot_product(w1, &ring[ring_start..ring_start + first_span]);
                            if second_span > 0 {
                                acc += dot_product(w2, &ring[..second_span]);
                            }
                            out_ch[out_written] = if acc.is_finite() && acc.abs() >= SUBNORMAL_FLOOR
                            {
                                acc
                            } else {
                                0.0
                            };
                        }
                        self.pos += step;
                        out_written += 1;
                        progressed = true;
                        continue;
                    }
                }

                let first_k = (floor(self.pos - wing) as u64).max(self.oldest);
                let last_k_excl = right_needed;
                let tap_count = (last_k_excl - first_k) as usize;

                // Evaluate unnormalized filter weights once across all channels and defer scaling
                // to the final scalar output per channel (eliminates an entire pass over weights).
                let weights: &mut [f32] = if tap_count <= STACK_TAPS {
                    &mut stack_weights[..tap_count]
                } else {
                    &mut self.weights[..tap_count]
                };
                let mut weight_sum = 0.0f32;
                if !capped {
                    let pos_floor = floor(self.pos);
                    let mid_k = (pos_floor as u64).clamp(first_k, last_k_excl.saturating_sub(1));
                    let left_count = (mid_k - first_k + 1) as usize;
                    let mut u_scaled = (self.pos - first_k as f64) * phase_scale;
                    for w_slot in &mut weights[..left_count] {
                        let w = eval_kaiser_sinc_scaled(u_scaled.max(0.0));
                        *w_slot = w;
                        weight_sum += w;
                        u_scaled -= phase_scale;
                    }
                    let mut u_right = ((mid_k + 1) as f64 - self.pos) * phase_scale;
                    for w_slot in &mut weights[left_count..] {
                        let w = eval_kaiser_sinc_scaled(u_right.max(0.0));
                        *w_slot = w;
                        weight_sum += w;
                        u_right += phase_scale;
                    }
                } else {
                    let inv_wing = 1.0 / wing;
                    for (i, w_slot) in weights.iter_mut().enumerate() {
                        let t = (first_k + i as u64) as f64 - self.pos;
                        let a = t.abs();
                        let w = eval_capped_sinc(a * cutoff, a * inv_wing);
                        *w_slot = w;
                        weight_sum += w;
                    }
                }

                let norm = if weight_sum.abs() > 1e-12 {
                    1.0 / weight_sum
                } else {
                    0.0
                };

                // Convolve each channel using at most two contiguous ring segments (no inner-loop masking).
                let ring_start = (first_k as usize) & RING_MASK;
                let first_span = tap_count.min(RING_LEN - ring_start);
                let second_span = tap_count - first_span;
                let (w1, w2) = weights.split_at(first_span);

                for (ring, out_ch) in self.rings.iter().zip(outputs.iter_mut()) {
                    let mut acc = dot_product(w1, &ring[ring_start..ring_start + first_span]);
                    if second_span > 0 {
                        acc += dot_product(w2, &ring[..second_span]);
                    }
                    acc *= norm;
                    out_ch[out_written] = if acc.is_finite() && acc.abs() >= SUBNORMAL_FLOOR {
                        acc
                    } else {
                        0.0
                    };
                }

                self.pos += step;
                out_written += 1;
                progressed = true;
            }

            if !progressed || (in_consumed >= in_total && out_written >= out_total) {
                break;
            }
            if out_written >= out_total && in_consumed < in_total {
                // Output buffer is full; leave remaining input for the caller's next call.
                break;
            }
            if in_consumed >= in_total {
                // All provided input has been ingested and all available output frames emitted.
                break;
            }
        }

        (in_consumed, out_written)
    }
}

#[cfg(test)]
mod poly_tests {
    use super::*;

    #[test]
    fn poly_unit_matches_kaiser_sinc_weights() {
        for &frac in &[0.0f64, 0.0007, 0.1234, 0.5, 0.8765, 0.9991] {
            let p_scaled = frac * POLY_UNIT_PHASES as f64;
            let p_idx = (p_scaled as usize).min(POLY_UNIT_PHASES - 1);
            let alpha = (p_scaled - p_idx as f64) as f32;
            let r0 = &POLY_UNIT[p_idx];
            let r1 = &POLY_UNIT[p_idx + 1];

            let mut ref_w = [0.0f32; POLY_UNIT_TAPS];
            let mut sum = 0.0f32;
            for (i, slot) in ref_w.iter_mut().enumerate() {
                let t = (i as f64 - (HALF_CROSSINGS as f64 - 1.0)) - frac;
                let w = eval_kaiser_sinc(t.abs());
                *slot = w;
                sum += w;
            }
            let mut max_err = 0.0f32;
            for i in 0..POLY_UNIT_TAPS {
                let got = r0[i] + alpha * (r1[i] - r0[i]);
                let want = ref_w[i] / sum;
                let err = (got - want).abs();
                if err > max_err {
                    max_err = err;
                }
            }
            assert!(
                max_err < 2e-5,
                "poly_unit drift at frac={frac}: max_err={max_err}"
            );
        }
    }
}
