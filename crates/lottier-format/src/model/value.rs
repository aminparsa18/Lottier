//! Plain values that properties hold: points, colours, bezier paths and gradient stops.

/// A 2D point or vector, in composition units (pixels at 100% scale).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec2 {
    /// Horizontal component.
    pub x: f32,
    /// Vertical component (down is positive, as in Lottie).
    pub y: f32,
}

impl Vec2 {
    /// Makes a vector from its components.
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
}

/// A colour with straight (not premultiplied) alpha, each channel in `0.0..=1.0`.
///
/// Files that store channels as `0..=255` are converted when parsed (see `planning.md` D7).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color {
    /// Red.
    pub r: f32,
    /// Green.
    pub g: f32,
    /// Blue.
    pub b: f32,
    /// Alpha.
    pub a: f32,
}

impl Default for Color {
    fn default() -> Self {
        Self::BLACK
    }
}

impl Color {
    /// Opaque black, the default colour.
    pub const BLACK: Self = Self {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 1.0,
    };

    /// Makes a colour from its channels.
    pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }
}

/// A value with one to four numeric components whose meaning the format does not fix, such as
/// an effect parameter (a slider, a point or a colour) or a 3D orientation.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vector {
    len: u8,
    values: [f32; 4],
}

impl Vector {
    /// Most components a `Vector` keeps. Extra components in the file are ignored.
    pub const CAPACITY: usize = 4;

    /// Makes a vector from up to [`Vector::CAPACITY`] components; extra ones are dropped.
    pub fn from_slice(values: &[f32]) -> Self {
        let mut v = Self::default();
        for &x in values.iter().take(Self::CAPACITY) {
            v.push(x);
        }
        v
    }

    pub(crate) fn push(&mut self, x: f32) {
        if let Some(slot) = self.values.get_mut(usize::from(self.len)) {
            *slot = x;
            self.len += 1;
        }
    }

    /// The components.
    pub fn as_slice(&self) -> &[f32] {
        self.values.get(..usize::from(self.len)).unwrap_or(&[])
    }

    /// Component `i`, or 0 if the vector is shorter.
    pub fn get(&self, i: usize) -> f32 {
        self.as_slice().get(i).copied().unwrap_or(0.0)
    }
}

/// A cubic bezier path stored in [`Composition::points`](crate::Composition::points).
///
/// The path has `len` vertices. Its points occupy `3 * len` entries starting at `start`: first
/// the vertices, then the in-tangents, then the out-tangents. Tangents are relative to their
/// vertex, as in the file. Use [`Composition::bezier`](crate::Composition::bezier) to get the
/// three slices.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Bezier {
    /// Whether the last vertex connects back to the first.
    pub closed: bool,
    /// Index of the first vertex in the shared point buffer.
    pub start: u32,
    /// Number of vertices.
    pub len: u32,
}

/// The three point arrays of a [`Bezier`], borrowed from the composition.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BezierPoints<'a> {
    /// Whether the path is closed.
    pub closed: bool,
    /// Vertex positions.
    pub vertices: &'a [Vec2],
    /// In-tangents, relative to their vertex.
    pub in_tangents: &'a [Vec2],
    /// Out-tangents, relative to their vertex.
    pub out_tangents: &'a [Vec2],
}

/// A range of numbers in [`Composition::gradient_data`](crate::Composition::gradient_data).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DataRange {
    /// Index of the first number.
    pub start: u32,
    /// Number of numbers.
    pub len: u32,
}

impl DataRange {
    pub(crate) fn as_range(self) -> core::ops::Range<usize> {
        let start = self.start as usize;
        start..start.saturating_add(self.len as usize)
    }
}

/// One keyframe's worth of gradient stops, split into colour and opacity stops.
///
/// `colors` holds four numbers per stop (offset, red, green, blue) and `opacities` two (offset,
/// alpha), all in `0.0..=1.0`. Use
/// [`Composition::gradient_stops`](crate::Composition::gradient_stops) to read them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GradientStops {
    /// Colour stops: `[offset, r, g, b]` repeated.
    pub colors: DataRange,
    /// Opacity stops: `[offset, alpha]` repeated; empty when the gradient has none.
    pub opacities: DataRange,
}
