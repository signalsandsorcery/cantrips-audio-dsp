//! Helpers shared by the test files: a spectrum, a classic voice to test the frame with, and small measures.

#![allow(dead_code)]

use std::f64::consts::PI;

use cantrips_synth::{
    Envelope, Filter, Instrument, Noise, Oscillator, Param, Playing, Shape, Unit, Voice,
};

/// The sample rates the measurements are made at.
pub const RATES: [u32; 2] = [44_100, 48_000];

/// A small generator that repeats.
pub struct Lcg(pub u64);

impl Lcg {
    pub fn next_u32(&mut self) -> u32 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 32) as u32
    }

    /// From 0 up to 1.
    pub fn unit(&mut self) -> f32 {
        (self.next_u32() >> 8) as f32 / 16_777_216.0
    }

    /// From 0 up to `n`.
    pub fn below(&mut self, n: usize) -> usize {
        (self.next_u32() as usize) % n
    }
}

/// 20 log10(x).
pub fn db(x: f64) -> f64 {
    20.0 * x.max(1e-300).log10()
}

/// The largest |x[n] - x[n-1]|, with x[-1] = `before`, and where it is.
pub fn max_step(before: f32, x: &[f32]) -> (f32, usize) {
    let mut last = before;
    let mut best = (0.0f32, 0usize);
    for (n, &v) in x.iter().enumerate() {
        let d = (v - last).abs();
        if d > best.0 {
            best = (d, n);
        }
        last = v;
    }
    best
}

/// The largest magnitude.
pub fn peak(x: &[f32]) -> f32 {
    x.iter().fold(0.0, |p, v| p.max(v.abs()))
}

/// A number that changes if any bit of `x` does (FNV-1a over the bytes).
pub fn fingerprint(x: &[f32]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for v in x {
        for byte in v.to_bits().to_le_bytes() {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    hash
}

// ---------------------------------------------------------------- spectrum

/// The modified Bessel function of the first kind, order 0, by its power series.
fn bessel_i0(x: f64) -> f64 {
    let (mut sum, mut term) = (1.0, 1.0);
    for k in 1..200 {
        term *= (x / (2.0 * k as f64)).powi(2);
        sum += term;
        if term < 1e-18 * sum {
            break;
        }
    }
    sum
}

/// The Kaiser window's shape number used here: side lobes under -115 dB, and a main lobe of 6 bins to each side.
const BETA: f64 = 16.0;
/// Bins to each side of a tone that belong to it.
pub const LOBE: usize = 7;

/// An in-place FFT of a power-of-two length.
fn fft(re: &mut [f64], im: &mut [f64]) {
    let n = re.len();
    assert!(n.is_power_of_two());
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let angle = -2.0 * PI / len as f64;
        for start in (0..n).step_by(len) {
            for k in 0..len / 2 {
                let (s, c) = (angle * k as f64).sin_cos();
                let (a, b) = (start + k, start + k + len / 2);
                let (tr, ti) = (re[b] * c - im[b] * s, re[b] * s + im[b] * c);
                re[b] = re[a] - tr;
                im[b] = im[a] - ti;
                re[a] += tr;
                im[a] += ti;
            }
        }
        len <<= 1;
    }
}

fn window(n: usize) -> Vec<f64> {
    let i0 = bessel_i0(BETA);
    (0..n)
        .map(|i| {
            let t = 2.0 * i as f64 / (n - 1) as f64 - 1.0;
            bessel_i0(BETA * (1.0 - t * t).max(0.0).sqrt()) / i0
        })
        .collect()
}

/// The magnitude of each bin from 0 to half the rate, of a windowed power-of-two stretch of sound. A steady
/// sine of amplitude 1 reads 1 if it is exactly on a bin, and a little less between two.
pub fn spectrum(x: &[f32]) -> Vec<f64> {
    let n = x.len();
    let window = window(n);
    let gain: f64 = window.iter().sum::<f64>() / 2.0;
    let mut re: Vec<f64> = x
        .iter()
        .zip(&window)
        .map(|(v, w)| f64::from(*v) * w)
        .collect();
    let mut im = vec![0.0; n];
    fft(&mut re, &mut im);
    (0..=n / 2)
        .map(|k| (re[k] * re[k] + im[k] * im[k]).sqrt() / gain)
        .collect()
}

/// What a tone of `hz` with harmonics holds that is not a harmonic.
pub struct FalseTones {
    /// The strongest harmonic, as an amplitude.
    pub loudest_harmonic: f64,
    /// The strongest thing that is no harmonic, in dB under the strongest harmonic, anywhere in the band.
    pub anywhere_db: f64,
    /// The same, looking only below 10 kHz.
    pub below_10k_db: f64,
}

/// Measures the false tones in a steady tone of `hz`. `x` has a power-of-two length.
pub fn false_tones(x: &[f32], hz: f64, rate: u32) -> FalseTones {
    let bins = spectrum(x);
    let per_bin = f64::from(rate) / x.len() as f64;
    let mut harmonic = vec![false; bins.len()];
    let mut k = 1.0;
    while k * hz < f64::from(rate) / 2.0 + per_bin * LOBE as f64 {
        let centre = (k * hz / per_bin).round() as usize;
        let around = centre.saturating_sub(LOBE)..=(centre + LOBE).min(bins.len() - 1);
        harmonic[around].fill(true);
        k += 1.0;
    }
    // Bin 0 and its neighbours hold a shape's offset, which is no tone.
    for flag in harmonic.iter_mut().take(LOBE + 1) {
        *flag = true;
    }
    let loudest_harmonic = bins
        .iter()
        .zip(&harmonic)
        .filter(|(_, h)| **h)
        .skip(LOBE + 1)
        .fold(0.0f64, |p, (v, _)| p.max(*v));
    let worst = |limit_hz: f64| {
        let top = ((limit_hz / per_bin) as usize).min(bins.len());
        let level = bins[..top]
            .iter()
            .zip(&harmonic)
            .filter(|(_, h)| !**h)
            .fold(0.0f64, |p, (v, _)| p.max(*v));
        db(level / loudest_harmonic)
    };
    FalseTones {
        loudest_harmonic,
        anywhere_db: worst(f64::from(rate)),
        below_10k_db: worst(10_000.0),
    }
}

/// The amplitude of the tone of `hz` in `x`: the energy of its bins, which does not depend on where between
/// two bins the tone lies.
pub fn level_at(x: &[f32], hz: f64, rate: u32) -> f64 {
    let bins = spectrum(x);
    let window = window(x.len());
    // How many bins wide the window is, as a measure of energy.
    let width = x.len() as f64 * window.iter().map(|w| w * w).sum::<f64>()
        / window.iter().sum::<f64>().powi(2);
    let centre = (hz * x.len() as f64 / f64::from(rate)).round() as usize;
    let around = centre.saturating_sub(LOBE)..=(centre + LOBE).min(bins.len() - 1);
    (bins[around].iter().map(|v| v * v).sum::<f64>() / width).sqrt()
}

// ------------------------------------------------------------- a classic voice

/// The controls of the test voice, by their place in [`TABLE`].
pub const SHAPE: usize = 0;
pub const WIDTH: usize = 1;
pub const NOISE: usize = 2;
pub const KIND: usize = 3;
pub const CUTOFF: usize = 4;
pub const RESONANCE: usize = 5;
pub const ATTACK: usize = 6;
pub const DECAY: usize = 7;
pub const SUSTAIN: usize = 8;
pub const RELEASE: usize = 9;
pub const VOLUME: usize = 10;

pub const TABLE: [Param; 11] = [
    Param::choice("shape", "Shape", &["Sine", "Triangle", "Saw", "Pulse"], 2),
    Param::linear("width", "Pulse width", 0.05, 0.95, 0.5, Unit::Percent),
    Param::linear("noise", "Noise", 0.0, 1.0, 0.0, Unit::Percent),
    Param::choice("kind", "Filter", &["Low", "Band", "High"], 0),
    Param::log("cutoff", "Cutoff", 20.0, 20_000.0, 2_000.0, Unit::Hertz),
    Param::log("resonance", "Resonance", 0.5, 20.0, 0.707, Unit::None),
    Param::log("attack", "Attack", 0.001, 5.0, 0.005, Unit::Seconds),
    Param::log("decay", "Decay", 0.005, 5.0, 0.2, Unit::Seconds),
    Param::linear("sustain", "Sustain", 0.0, 1.0, 0.7, Unit::Percent),
    Param::log("release", "Release", 0.005, 5.0, 0.2, Unit::Seconds),
    Param::linear("volume", "Volume", 0.0, 1.0, 0.5, Unit::Percent),
];

/// A voice with one of everything, to test the frame with.
pub struct Classic {
    pub osc: Oscillator,
    pub noise: Noise,
    pub filter: Filter,
    pub env: Envelope,
    /// How often `start` was called.
    pub starts: usize,
}

impl Classic {
    pub fn new(rate: u32, number: usize) -> Self {
        Self {
            osc: Oscillator::new(rate, Shape::Saw),
            noise: Noise::new(number as u32),
            filter: Filter::new(rate),
            env: Envelope::new(rate),
            starts: 0,
        }
    }
}

impl Voice for Classic {
    fn start(&mut self, _note: &Playing) {
        self.starts += 1;
        self.env.gate(true);
    }

    fn release(&mut self) {
        self.env.gate(false);
    }

    fn tick(&mut self, note: &Playing, c: &[f32]) -> [f32; 2] {
        self.osc.set_blend(c[SHAPE]);
        self.osc.set_width(c[WIDTH]);
        self.filter.set_blend(c[KIND]);
        self.filter.set(c[CUTOFF], c[RESONANCE]);
        self.env.set(c[ATTACK], c[DECAY], c[SUSTAIN], c[RELEASE]);
        let source = self.osc.tick(note.hz) + c[NOISE] * self.noise.tick();
        let x = self.filter.tick(source) * self.env.tick() * note.velocity * c[VOLUME];
        [x, x]
    }

    fn level(&self) -> f32 {
        self.env.level()
    }

    fn is_silent(&self) -> bool {
        self.env.is_idle()
    }

    fn reset(&mut self) {
        self.env.reset();
        self.filter.reset();
        self.osc.reset(); // not needed for the sound, but a test compares this voice with a new one
    }

    fn reseed(&mut self, seed: u32) {
        self.reset();
        self.noise.reseed(seed);
    }
}

/// An instrument of [`Classic`] voices.
pub fn classic(rate: u32, voices: usize) -> Instrument<Classic> {
    Instrument::new(rate, &TABLE, voices, |number| Classic::new(rate, number))
        .expect("the tests' rates are in range")
}

/// Renders `frames` frames in blocks of `block`.
pub fn render<V: Voice>(
    synth: &mut Instrument<V>,
    frames: usize,
    block: usize,
) -> (Vec<f32>, Vec<f32>) {
    let (mut left, mut right) = (vec![0.0f32; frames], vec![0.0f32; frames]);
    for (l, r) in left
        .chunks_mut(block.max(1))
        .zip(right.chunks_mut(block.max(1)))
    {
        synth.process(l, r);
    }
    (left, right)
}
