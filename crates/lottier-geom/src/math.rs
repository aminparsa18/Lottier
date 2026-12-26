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
}

#[cfg(not(feature = "std"))]
mod imp {
    pub(crate) fn sqrt(x: f32) -> f32 {
        libm::sqrtf(x)
    }

    pub(crate) fn sin_cos(x: f32) -> (f32, f32) {
        libm::sincosf(x)
    }
}

pub(crate) use imp::{sin_cos, sqrt};
