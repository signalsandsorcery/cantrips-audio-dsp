//! The system's maths library, through the standard library where it has the function.

pub fn sqrtf(x: f32) -> f32 {
    x.sqrt()
}

pub fn floorf(x: f32) -> f32 {
    x.floor()
}

pub fn ceilf(x: f32) -> f32 {
    x.ceil()
}

pub fn roundf(x: f32) -> f32 {
    x.round()
}

pub fn truncf(x: f32) -> f32 {
    x.trunc()
}

pub fn fractf(x: f32) -> f32 {
    x.fract()
}

pub fn fmaf(a: f32, b: f32, c: f32) -> f32 {
    a.mul_add(b, c)
}

pub fn expf(x: f32) -> f32 {
    x.exp()
}

pub fn lnf(x: f32) -> f32 {
    x.ln()
}

pub fn log2f(x: f32) -> f32 {
    x.log2()
}

pub fn log10f(x: f32) -> f32 {
    x.log10()
}

pub fn sinf(x: f32) -> f32 {
    x.sin()
}

pub fn cosf(x: f32) -> f32 {
    x.cos()
}

pub fn tanf(x: f32) -> f32 {
    x.tan()
}

pub fn powf(x: f32, y: f32) -> f32 {
    x.powf(y)
}

pub fn exp2f(x: f32) -> f32 {
    x.exp2()
}

pub fn sqrt(x: f64) -> f64 {
    x.sqrt()
}

pub fn floor(x: f64) -> f64 {
    x.floor()
}

pub fn ceil(x: f64) -> f64 {
    x.ceil()
}

pub fn round(x: f64) -> f64 {
    x.round()
}

pub fn trunc(x: f64) -> f64 {
    x.trunc()
}

pub fn fract(x: f64) -> f64 {
    x.fract()
}

pub fn ln(x: f64) -> f64 {
    x.ln()
}

pub fn sin(x: f64) -> f64 {
    x.sin()
}

pub fn cos(x: f64) -> f64 {
    x.cos()
}

pub fn exp(x: f64) -> f64 {
    x.exp()
}

pub fn pow(x: f64, y: f64) -> f64 {
    x.powf(y)
}

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
mod ten {
    // The system's own power of ten: its last bit can differ from a general power's.
    unsafe extern "C" {
        safe fn __exp10f(x: f32) -> f32;
        safe fn __exp10(x: f64) -> f64;
    }

    pub fn exp10f(x: f32) -> f32 {
        __exp10f(x)
    }

    pub fn exp10(x: f64) -> f64 {
        __exp10(x)
    }
}

#[cfg(not(target_os = "macos"))]
mod ten {
    pub fn exp10f(x: f32) -> f32 {
        10f32.powf(x)
    }

    pub fn exp10(x: f64) -> f64 {
        10f64.powf(x)
    }
}

pub use ten::{exp10, exp10f};
