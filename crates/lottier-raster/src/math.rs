//! Float functions that `core` does not have: the standard library's in `std` builds, `libm`'s
//! otherwise (planning.md D14, D17).

#[cfg(feature = "std")]
mod imp {
    pub(crate) fn floor(x: f32) -> f32 {
        x.floor()
    }

    pub(crate) fn sqrt(x: f32) -> f32 {
        x.sqrt()
    }

    pub(crate) fn sin_cos(x: f32) -> (f32, f32) {
        x.sin_cos()
    }

    pub(crate) fn atan2(y: f32, x: f32) -> f32 {
        y.atan2(x)
    }
}

#[cfg(not(feature = "std"))]
mod imp {
    pub(crate) fn floor(x: f32) -> f32 {
        libm::floorf(x)
    }

    pub(crate) fn sqrt(x: f32) -> f32 {
        libm::sqrtf(x)
    }

    pub(crate) fn sin_cos(x: f32) -> (f32, f32) {
        libm::sincosf(x)
    }

    pub(crate) fn atan2(y: f32, x: f32) -> f32 {
        libm::atan2f(y, x)
    }
}

pub(crate) use imp::*;

#[cfg(test)]
mod tests {
    #[test]
    fn floor_rounds_down() {
        assert_eq!(super::floor(1.5), 1.0);
        assert_eq!(super::floor(-0.5), -1.0);
        assert_eq!(super::floor(3.0), 3.0);
    }

    #[test]
    fn sqrt_trig() {
        assert_eq!(super::sqrt(9.0), 3.0);
        let (s, c) = super::sin_cos(0.0);
        assert_eq!((s, c), (0.0, 1.0));
        assert!((super::atan2(1.0, 1.0) - core::f32::consts::FRAC_PI_4).abs() < 1e-6);
    }
}
