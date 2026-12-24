//! Static and animated properties, keyframe tracks and easing.

use alloc::boxed::Box;
use alloc::vec::Vec;

use super::value::Vec2;

/// A value that is either fixed for the whole animation or animated by keyframes.
///
/// Most properties in real files are static; that case costs one branch and no lookup.
#[derive(Clone, Debug, PartialEq)]
pub enum Property<T> {
    /// The same value at every frame.
    Static(T),
    /// A keyframe track with at least two keyframes.
    Animated(Box<Track<T>>),
}

impl<T: Default> Default for Property<T> {
    fn default() -> Self {
        Self::Static(T::default())
    }
}

impl<T> Property<T> {
    /// Whether the value changes over time.
    pub fn is_animated(&self) -> bool {
        matches!(self, Self::Animated(_))
    }

    /// The value, if the property is static.
    pub fn static_value(&self) -> Option<&T> {
        match self {
            Self::Static(v) => Some(v),
            Self::Animated(_) => None,
        }
    }

    /// The keyframe track, if the property is animated.
    pub fn track(&self) -> Option<&Track<T>> {
        match self {
            Self::Static(_) => None,
            Self::Animated(t) => Some(t),
        }
    }

    /// Every value the property can take at a keyframe (one value when static).
    pub fn values(&self) -> &[T] {
        match self {
            Self::Static(v) => core::slice::from_ref(v),
            Self::Animated(t) => &t.values,
        }
    }

    /// Number of keyframes (0 when static).
    pub fn keyframe_count(&self) -> usize {
        self.track().map_or(0, |t| t.times.len())
    }

    pub(crate) fn map<U>(self, mut f: impl FnMut(T) -> U) -> Property<U> {
        match self {
            Self::Static(v) => Property::Static(f(v)),
            Self::Animated(t) => {
                let t = *t;
                Property::Animated(Box::new(Track {
                    times: t.times,
                    values: t.values.into_iter().map(f).collect(),
                    easing: t.easing,
                    axis_easing: t.axis_easing,
                    spatial: t.spatial,
                }))
            }
        }
    }

    pub(crate) fn values_mut(&mut self) -> &mut [T] {
        match self {
            Self::Static(v) => core::slice::from_mut(v),
            Self::Animated(t) => &mut t.values,
        }
    }
}

/// Keyframes stored as a structure of arrays: entry `k` of each array describes keyframe `k`.
///
/// `times` is sorted (non-decreasing). The segment from keyframe `k` to `k + 1` goes from
/// `values[k]` to `values[k + 1]`, eased by `easing[k]`. The last keyframe's easing is unused.
#[derive(Clone, Debug, PartialEq)]
pub struct Track<T> {
    /// Keyframe times, in frames of the layer's local time.
    pub times: Vec<f32>,
    /// The value at each keyframe.
    pub values: Vec<T>,
    /// How each segment is eased.
    pub easing: Vec<Easing>,
    /// Per-axis easing curves referred to by [`Easing::PerAxis`].
    pub axis_easing: Vec<CubicEase>,
    /// Spatial (motion path) tangents per keyframe, for position-like properties; empty when the
    /// file has none.
    pub spatial: Vec<SpatialTangents>,
}

/// How a segment between two keyframes is eased.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Easing {
    /// Straight interpolation.
    Linear,
    /// Keep the start value until the next keyframe.
    Hold,
    /// One cubic easing curve for every component.
    Bezier(CubicEase),
    /// One curve per component: `Track::axis_easing[start..start + len]`.
    PerAxis {
        /// Index of the first curve.
        start: u32,
        /// Number of curves (components).
        len: u32,
    },
}

/// A cubic-bezier timing curve from `(0, 0)` to `(1, 1)`, as in CSS `cubic-bezier()`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CubicEase {
    /// First control point (the keyframe's `o`).
    pub out_tangent: Vec2,
    /// Second control point (the keyframe's `i`).
    pub in_tangent: Vec2,
}

/// Spatial tangents of a keyframe: the motion path leaves this keyframe along `out_tangent`
/// and arrives at it along `in_tangent`, both relative to the keyframe's value.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SpatialTangents {
    /// `to`: tangent leaving this keyframe.
    pub out_tangent: Vec2,
    /// `ti`: tangent arriving at the next keyframe (Lottie stores it on this keyframe).
    pub in_tangent: Vec2,
}
