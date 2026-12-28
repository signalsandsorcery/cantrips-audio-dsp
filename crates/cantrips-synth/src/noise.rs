//! White noise from a small generator that repeats from its seed.
//!
//! The generator is the 32-bit xorshift: three shifts and three exclusive-ors per number, with a period of
//! 2^32 - 1. It is from G. Marsaglia, "Xorshift RNGs", Journal of Statistical Software 8(14), pp. 1-6, 2003,
//! with the shifts 13, 17 and 5 of that paper's own example.

/// White noise between -1 and 1. Two generators with the same seed give the same samples.
///
/// ```
/// use cantrips_synth::Noise;
/// let (mut a, mut b) = (Noise::new(7), Noise::new(7));
/// assert_eq!(a.tick(), b.tick());
/// ```
#[derive(Clone, Debug)]
pub struct Noise {
    state: u32,
}

impl Noise {
    /// A generator that starts from `seed`. Give each voice its own seed, or all voices make the same noise.
    #[must_use]
    pub fn new(seed: u32) -> Self {
        let mut noise = Self { state: 1 };
        noise.reseed(seed);
        noise
    }

    /// Resets the generator back to `seed`, producing the exact same sample stream as [`Noise::new(seed)`](Self::new).
    pub fn reseed(&mut self, seed: u32) {
        // The generator never leaves 0, so no seed may lead there. Mixing the seed first also keeps the first
        // samples of seeds 1, 2, 3 apart.
        let mixed = seed.wrapping_mul(0x9E37_79B9) ^ 0x5F35_6495;
        self.state = if mixed == 0 { 0x5F35_6495 } else { mixed };
    }

    /// The next sample, from -1 up to but not including 1.
    #[inline]
    pub fn tick(&mut self) -> f32 {
        let mut x = self.state;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.state = x;
        // The top 24 bits fit a float exactly.
        (x >> 8) as f32 / 8_388_608.0 - 1.0
    }

    /// Fills `out` with the next samples.
    pub fn process(&mut self, out: &mut [f32]) {
        for sample in out {
            *sample = self.tick();
        }
    }
}
