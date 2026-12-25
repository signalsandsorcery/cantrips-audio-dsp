//! The functions whose last bit can differ between systems. Every unit takes them from here and nowhere else, so one
//! place decides where they come from. All are pure: no state, no allocation, no system call.

#[cfg(any(
    feature = "portable-math",
    not(any(target_os = "macos", target_os = "linux", target_os = "windows"))
))]
#[path = "math/portable.rs"]
mod source;
#[cfg(not(any(
    feature = "portable-math",
    not(any(target_os = "macos", target_os = "linux", target_os = "windows"))
)))]
#[path = "math/system.rs"]
mod source;

/// True when the functions here are the pinned portable ones: with the feature `portable-math`, and always on a
/// platform other than macOS, Linux and Windows. Then they give the same bits wherever the code runs.
pub const PORTABLE: bool = cfg!(any(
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
    /// e to the power `x`.
    expf(x; f32);
    /// The natural logarithm of `x`.
    lnf(x; f32);
    /// The sine of `x` radians.
    sinf(x; f32);
    /// The cosine of `x` radians.
    cosf(x; f32);
    /// `x` to the power `y`.
    powf(x, y; f32);
    /// 2 to the power `x`.
    exp2f(x; f32);
    /// 10 to the power `x`.
    exp10f(x; f32);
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
