//! Float functions that `core` does not have: the standard library's in `std` builds, `libm`'s
//! otherwise (planning.md D28, as `lottier-geom` does, D14).
//!
//! `f32::atan2` and the like compile in tests (which link std) but not in the `no_std` build, so
//! scene code calls these instead.

#[cfg(feature = "std")]
mod imp {
    pub(crate) fn atan2(y: f32, x: f32) -> f32 {
        y.atan2(x)
    }

    pub(crate) fn abs64(x: f64) -> f64 {
        x.abs()
    }

    pub(crate) fn sqrt64(x: f64) -> f64 {
        x.sqrt()
    }
}

#[cfg(not(feature = "std"))]
mod imp {
    pub(crate) fn atan2(y: f32, x: f32) -> f32 {
        libm::atan2f(y, x)
    }

    pub(crate) fn abs64(x: f64) -> f64 {
        libm::fabs(x)
    }

    pub(crate) fn sqrt64(x: f64) -> f64 {
        libm::sqrt(x)
    }
}

pub(crate) use imp::{abs64, atan2, sqrt64};
