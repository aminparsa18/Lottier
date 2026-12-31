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

    pub(crate) fn floor(x: f32) -> f32 {
        x.floor()
    }

    pub(crate) fn ceil(x: f32) -> f32 {
        x.ceil()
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

    pub(crate) fn floor(x: f32) -> f32 {
        libm::floorf(x)
    }

    pub(crate) fn ceil(x: f32) -> f32 {
        libm::ceilf(x)
    }
}

pub(crate) use imp::{abs64, atan2, ceil, floor, sqrt64};

/// `x` to the power `n`, by repeated squaring (`f32::powi` needs std).
pub(crate) fn powi(x: f32, n: u32) -> f32 {
    let (mut base, mut n, mut acc) = (x, n, 1.0f32);
    while n > 0 {
        if n & 1 == 1 {
            acc *= base;
        }
        base *= base;
        n >>= 1;
    }
    acc
}

#[cfg(test)]
mod tests {
    #[test]
    fn powi_multiplies_n_times() {
        assert_eq!(super::powi(2.0, 0), 1.0);
        assert_eq!(super::powi(2.0, 10), 1024.0);
        assert_eq!(super::powi(0.5, 3), 0.125);
        assert_eq!(super::powi(-3.0, 3), -27.0);
        assert_eq!(super::powi(0.0, 0), 1.0);
    }
}
