//! The pinned `libm` crate: the same bits on every platform.

pub use libm::{
    ceil, ceilf, cos, cosf, exp, exp2f, expf, floor, floorf, fmaf, log as ln, log2f, log10f,
    logf as lnf, pow, powf, round, roundf, sin, sinf, sqrt, sqrtf, tanf, trunc, truncf,
};

pub fn fractf(x: f32) -> f32 {
    x - libm::truncf(x)
}

pub fn fract(x: f64) -> f64 {
    x - libm::trunc(x)
}

// Through the general power: `libm`'s own power of ten is up to 4 representable values off the desktop systems'.
pub fn exp10f(x: f32) -> f32 {
    libm::powf(10.0, x)
}

pub fn exp10(x: f64) -> f64 {
    libm::pow(10.0, x)
}
