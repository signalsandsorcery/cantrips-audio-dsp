//! The functions whose last bit can differ between systems. Every unit takes them from here and nowhere else, so one
//! place decides where they come from. All are pure: no state, no allocation, no system call.

#[cfg(any(
    not(feature = "std"),
    feature = "portable-math",
    not(any(target_os = "macos", target_os = "linux", target_os = "windows"))
))]
#[path = "math/portable.rs"]
mod source;
#[cfg(all(
    feature = "std",
    not(feature = "portable-math"),
    any(target_os = "macos", target_os = "linux", target_os = "windows")
))]
#[path = "math/system.rs"]
mod source;

/// True when the functions here are the pinned portable ones: without `std`, with the feature `portable-math`, and
/// always on a platform other than macOS, Linux and Windows. Then they give the same bits wherever the code runs.
pub const PORTABLE: bool = cfg!(any(
    not(feature = "std"),
    feature = "portable-math",
    not(any(
        target_os = "macos",
        target_os = "linux",
        target_os = "windows"
    ))
));

macro_rules! functions {
    ($($(#[$doc:meta])* $name:ident($($x:ident),+; $t:ty);)+) => {$(
        $(#[$doc])*
        #[inline]
        #[must_use]
        pub fn $name($($x: $t),+) -> $t {
            source::$name($($x),+)
        }
    )+};
}

functions! {
    /// Square root of `x`.
    sqrtf(x; f32);
    /// Largest integer less than or equal to `x`.
    floorf(x; f32);
    /// Smallest integer greater than or equal to `x`.
    ceilf(x; f32);
    /// Nearest integer to `x`, rounding half-way cases away from `0.0`.
    roundf(x; f32);
    /// Integer part of `x`.
    truncf(x; f32);
    /// Fractional part of `x` (`x - truncf(x)`).
    fractf(x; f32);
    /// Fused multiply-add `(a * b) + c` with a single rounding.
    fmaf(a, b, c; f32);
    /// e to the power `x`.
    expf(x; f32);
    /// The natural logarithm of `x`.
    lnf(x; f32);
    /// Base-2 logarithm of `x`.
    log2f(x; f32);
    /// Base-10 logarithm of `x`.
    log10f(x; f32);
    /// The sine of `x` radians.
    sinf(x; f32);
    /// The cosine of `x` radians.
    cosf(x; f32);
    /// The tangent of `x` radians.
    tanf(x; f32);
    /// `x` to the power `y`.
    powf(x, y; f32);
    /// 2 to the power `x`.
    exp2f(x; f32);
    /// 10 to the power `x`.
    exp10f(x; f32);
    /// Square root of `x`, in double precision.
    sqrt(x; f64);
    /// Largest integer less than or equal to `x`, in double precision.
    floor(x; f64);
    /// Smallest integer greater than or equal to `x`, in double precision.
    ceil(x; f64);
    /// Nearest integer to `x`, rounding half-way cases away from `0.0`, in double precision.
    round(x; f64);
    /// Integer part of `x`, in double precision.
    trunc(x; f64);
    /// Fractional part of `x` (`x - trunc(x)`), in double precision.
    fract(x; f64);
    /// Natural logarithm of `x`, in double precision.
    ln(x; f64);
    /// The sine of `x` radians, in double precision.
    sin(x; f64);
    /// The cosine of `x` radians, in double precision.
    cos(x; f64);
    /// 10 to the power `x`, in double precision.
    exp10(x; f64);
    /// e to the power `x`, in double precision.
    exp(x; f64);
    /// `x` to the power `y`, in double precision.
    pow(x, y; f64);
}

/// The sine of `x` radians from the pinned `libm`, whatever the feature `portable-math` says: the same bits on every
/// platform. It is for what is made once, before audio starts, and must be the same everywhere. While audio runs,
/// [`sinf`] is the one to take: it may be the system's, which is faster.
#[inline]
#[must_use]
pub fn sinf_everywhere(x: f32) -> f32 {
    libm::sinf(x)
}
