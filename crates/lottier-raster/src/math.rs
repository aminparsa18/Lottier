//! Float functions that `core` does not have: the standard library's in `std` builds, `libm`'s
//! otherwise (planning.md D14, D17).

#[cfg(feature = "std")]
mod imp {
    pub(crate) fn floor(x: f32) -> f32 {
        x.floor()
    }
}

#[cfg(not(feature = "std"))]
mod imp {
    pub(crate) fn floor(x: f32) -> f32 {
        libm::floorf(x)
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
}
