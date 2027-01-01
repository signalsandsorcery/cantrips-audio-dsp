//! The Fourier transform, and the spectra of a recording's overlapping frames.

use alloc::vec;
use alloc::vec::Vec;
use core::f64::consts::TAU;
use core::mem::take;

use crate::math::{cos, sin, sqrt};

/// A complex number: real part, imaginary part.
type Complex = (f64, f64);

fn times(a: Complex, b: Complex) -> Complex {
    (a.0 * b.0 - a.1 * b.1, a.0 * b.1 + a.1 * b.0)
}

/// The transform of a fixed length, a power of two (Cooley and Tukey, 1965).
#[derive(Clone, Debug)]
struct Fourier {
    len: usize,
    /// The first half of the unit circle, clockwise, in `len` parts.
    circle: Vec<Complex>,
}

impl Fourier {
    fn new(len: usize) -> Self {
        debug_assert!(len.is_power_of_two());
        let angle = |i: usize| TAU * i as f64 / len as f64;
        Self {
            len,
            circle: (0..len / 2)
                .map(|i| (cos(angle(i)), -sin(angle(i))))
                .collect(),
        }
    }

    /// Transforms `x`, which has this transform's length, in place.
    fn run(&self, x: &mut [Complex]) {
        debug_assert_eq!(x.len(), self.len);
        // The inputs, in the order of their index with its bits turned around.
        let mut j = 0;
        for i in 1..self.len {
            let mut bit = self.len >> 1;
            while j & bit != 0 {
                j ^= bit;
                bit >>= 1;
            }
            j |= bit;
            if i < j {
                x.swap(i, j);
            }
        }
        let mut half = 1;
        while half < self.len {
            let stride = self.len / (2 * half);
            for part in x.chunks_exact_mut(2 * half) {
                let (low, high) = part.split_at_mut(half);
                let turns = self.circle.iter().step_by(stride);
                for ((a, b), &turn) in low.iter_mut().zip(high).zip(turns) {
                    let turned = times(*b, turn);
                    *b = (a.0 - turned.0, a.1 - turned.1);
                    *a = (a.0 + turned.0, a.1 + turned.1);
                }
            }
            half *= 2;
        }
    }
}

/// The magnitude spectrum of each frame of a recording, one frame every `hop`
/// samples, through a Hann window.
///
/// The first frame starts at the first sample. Frames that reach past the end
/// see silence there.
#[derive(Clone, Debug)]
pub(super) struct Spectra {
    hop: usize,
    window: Vec<f64>,
    /// Half as long as a frame: real samples go in two by two.
    fourier: Fourier,
    /// The unit circle in as many parts as a frame has samples.
    circle: Vec<Complex>,
    /// The samples from the start of the next frame on, fewer than a frame.
    pending: Vec<f32>,
    work: Vec<Complex>,
    /// From 0 Hz to half the sample rate.
    magnitudes: Vec<f64>,
}

impl Spectra {
    /// `len` is a power of two, at least 4, and `hop` is 1 to `len`.
    pub(super) fn new(len: usize, hop: usize) -> Self {
        debug_assert!(len.is_power_of_two() && len >= 4 && (1..=len).contains(&hop));
        let angle = |i: usize| TAU * i as f64 / len as f64;
        Self {
            hop,
            window: (0..len).map(|i| 0.5 - 0.5 * cos(angle(i))).collect(),
            fourier: Fourier::new(len / 2),
            circle: (0..len / 2)
                .map(|i| (cos(angle(i)), -sin(angle(i))))
                .collect(),
            pending: Vec::with_capacity(len),
            work: vec![(0.0, 0.0); len / 2],
            magnitudes: vec![0.0; len / 2 + 1],
        }
    }

    /// Adds sound, and hands over the spectrum of each frame it completes.
    pub(super) fn process(&mut self, mut input: &[f32], mut each: impl FnMut(&[f64])) {
        while !input.is_empty() {
            let (now, rest) =
                input.split_at(input.len().min(self.window.len() - self.pending.len()));
            self.pending.extend_from_slice(now);
            input = rest;
            if self.pending.len() == self.window.len() {
                self.measure();
                each(&self.magnitudes);
            }
        }
    }

    /// Hands over the frames that start before the end and reach past it.
    pub(super) fn finish(&mut self, mut each: impl FnMut(&[f64])) {
        while !self.pending.is_empty() {
            self.measure();
            each(&self.magnitudes);
        }
    }

    /// Measures the next frame and moves on by a hop.
    fn measure(&mut self) {
        let at = |i: usize| {
            let x = self.pending.get(i).copied().unwrap_or(0.0);
            f64::from(x) * self.window[i]
        };
        for (i, pair) in self.work.iter_mut().enumerate() {
            *pair = (at(2 * i), at(2 * i + 1));
        }
        self.fourier.run(&mut self.work);
        // Takes the even and the odd samples apart again, and joins them.
        let half = self.work.len();
        for (i, magnitude) in self.magnitudes[..half].iter_mut().enumerate() {
            let (a, b) = (self.work[i], self.work[(half - i) % half]);
            let even = (0.5 * (a.0 + b.0), 0.5 * (a.1 - b.1));
            let odd = (0.5 * (a.1 + b.1), 0.5 * (b.0 - a.0));
            let odd = times(odd, self.circle[i]);
            let (re, im) = (even.0 + odd.0, even.1 + odd.1);
            *magnitude = sqrt(re * re + im * im);
        }
        let first = self.work[0];
        self.magnitudes[half] = (first.0 - first.1).abs();
        let hop = self.hop.min(self.pending.len());
        self.pending.drain(..hop);
    }
}

/// How much `x` is like itself `lag` values later, for every lag below its
/// length: the sum of the products.
pub(super) fn autocorrelation(x: &[f64]) -> Vec<f64> {
    if x.is_empty() {
        return Vec::new();
    }
    // Twice the length, so that the end does not meet the beginning.
    let len = (2 * x.len()).next_power_of_two();
    let fourier = Fourier::new(len);
    let mut work = vec![(0.0, 0.0); len];
    for (to, &x) in work.iter_mut().zip(x) {
        to.0 = x;
    }
    fourier.run(&mut work);
    for c in &mut work {
        let (re, im) = take(c);
        c.0 = re * re + im * im;
    }
    // A power spectrum is the same in both directions, so this is the way back.
    fourier.run(&mut work);
    work[..x.len()].iter().map(|c| c.0 / len as f64).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noise(len: usize) -> Vec<f32> {
        let mut state = 1_u32;
        (0..len)
            .map(|_| {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (state >> 8) as f32 / 8_388_608.0 - 1.0
            })
            .collect()
    }

    /// The same spectra from the definition, one sum for every frequency.
    fn slowly(sound: &[f32], len: usize, hop: usize) -> Vec<Vec<f64>> {
        (0..sound.len())
            .step_by(hop)
            .map(|start| {
                (0..=len / 2)
                    .map(|k| {
                        let (mut re, mut im) = (0.0, 0.0);
                        for i in 0..len {
                            let turn = TAU * i as f64 / len as f64;
                            let x = f64::from(sound.get(start + i).copied().unwrap_or(0.0))
                                * (0.5 - 0.5 * cos(turn));
                            let turn = TAU * (i * k % len) as f64 / len as f64;
                            re += x * cos(turn);
                            im -= x * sin(turn);
                        }
                        sqrt(re * re + im * im)
                    })
                    .collect()
            })
            .collect()
    }

    #[test]
    fn spectra_are_those_of_the_definition_for_any_block_size() {
        let sound = noise(1000);
        for (len, hop) in [(4, 1), (64, 16), (64, 64), (128, 37)] {
            for end in [1000, 990, 7, 1, 0] {
                let sound = &sound[..end];
                for block in [1, 13, 1000] {
                    let mut got = Vec::new();
                    let mut spectra = Spectra::new(len, hop);
                    for block in sound.chunks(block) {
                        spectra.process(block, |m| got.push(m.to_vec()));
                    }
                    spectra.finish(|m| got.push(m.to_vec()));
                    let want = slowly(sound, len, hop);
                    assert_eq!(got.len(), want.len(), "{len} {hop} {end} {block}");
                    for (got, want) in got.iter().flatten().zip(want.iter().flatten()) {
                        assert!(
                            (got - want).abs() < 1e-10,
                            "{len} {hop} {end}: {got} {want}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn autocorrelation_is_the_sum_of_products() {
        for len in [0, 1, 2, 100, 129] {
            let x: Vec<f64> = noise(len).into_iter().map(f64::from).collect();
            let got = autocorrelation(&x);
            assert_eq!(got.len(), len);
            for (lag, got) in got.iter().enumerate() {
                let want: f64 = x.iter().zip(&x[lag..]).map(|(a, b)| a * b).sum();
                assert!((got - want).abs() < 1e-10, "{len} at {lag}: {got} {want}");
            }
        }
    }
}
