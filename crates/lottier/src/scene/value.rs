//! The value of a property at a frame.

use lottier_format::model::Property;

/// The value of `property` at `frame`.
///
/// M4 renders static shapes: a static property gives its value and an animated one its first
/// keyframe's value, whatever the frame. M5 replaces this with keyframe interpolation (and a
/// keyframe cursor kept in the player, planning.md §3.4).
pub(crate) fn sample<T: Copy + Default>(property: &Property<T>, frame: f32) -> T {
    let _ = frame;
    match property {
        Property::Static(v) => *v,
        // A track always has at least two keyframes; the fallback only keeps this panic-free.
        Property::Animated(track) => track.values.first().copied().unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::boxed::Box;
    use alloc::vec;
    use lottier_format::model::{Easing, Track};

    #[test]
    fn static_value_and_first_keyframe() {
        assert_eq!(sample(&Property::Static(3.0f32), 10.0), 3.0);
        let track = Track {
            times: vec![0.0, 10.0],
            values: vec![5.0f32, 7.0],
            easing: vec![Easing::Linear, Easing::Linear],
            axis_easing: vec![],
            spatial: vec![],
        };
        assert_eq!(sample(&Property::Animated(Box::new(track)), 10.0), 5.0);
    }
}
