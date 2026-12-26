//! Float functions that `core` does not have: the standard library's in `std` builds, `libm`'s
//! otherwise (planning.md D14).

#[cfg(feature = "std")]
mod imp {
    pub(crate) fn sqrt(x: f32) -> f32 {
        x.sqrt()
    }

    pub(crate) fn sin_cos(x: f32) -> (f32, f32) {
        x.sin_cos()
    }

    pub(crate) fn floor64(x: f64) -> f64 {
        x.floor()
    }
}

#[cfg(not(feature = "std"))]
mod imp {
    pub(crate) fn sqrt(x: f32) -> f32 {
        libm::sqrtf(x)
    }

    pub(crate) fn sin_cos(x: f32) -> (f32, f32) {
        libm::sincosf(x)
    }

    pub(crate) fn floor64(x: f64) -> f64 {
        libm::floor(x)
    }
}

pub(crate) use imp::{floor64, sin_cos, sqrt};
