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

    pub(crate) fn atan2(y: f32, x: f32) -> f32 {
        y.atan2(x)
    }

    pub(crate) fn tan(x: f32) -> f32 {
        x.tan()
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

    pub(crate) fn atan2(y: f32, x: f32) -> f32 {
        libm::atan2f(y, x)
    }

    pub(crate) fn tan(x: f32) -> f32 {
        libm::tanf(x)
    }
}

pub(crate) use imp::{atan2, floor64, sin_cos, sqrt, tan};
