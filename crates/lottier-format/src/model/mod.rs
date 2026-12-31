//! The immutable, index-based model of a Lottie animation.
//!
//! Every layer, shape item and asset lives in one `Vec` of the [`Composition`] and refers to
//! others by typed index ([`LayerId`], [`AssetId`]) or by contiguous range ([`LayerRange`],
//! [`ShapeRange`]). There are no `Rc`/`Arc` pointers and no cycles: the model is cheap to share
//! between threads. Bezier points and gradient stops are stored once in shared buffers that
//! property values point into.

mod asset;
mod layer;
mod manifest;
mod property;
mod shape;
mod text;
mod value;

use alloc::string::String;
use alloc::vec::Vec;
use core::num::NonZeroU32;

pub use asset::{Asset, AssetKind, AssetSource};
pub use layer::{
    BlendMode, Effect, EffectValue, Layer, LayerKind, LayerStyle, Mask, MaskMode, MatteMode,
    Position, TrackMatte, Transform,
};
pub use manifest::{Loop, Manifest, ManifestAnimation};
pub use property::{CubicEase, Easing, Property, SpatialTangents, Track};
pub use shape::{
    Dash, DashKind, Direction, Fill, FillRule, Gradient, GradientFill, GradientKind,
    GradientStroke, LineCap, LineJoin, MergeMode, Polystar, Repeater, RepeaterComposite, Shape,
    ShapeKind, StarType, Stroke, StrokeLine, Trim, TrimMode,
};
pub use text::{
    Font, Glyph, TextAnimator, TextData, TextDocument, TextKeyframe, TextPathOptions, TextSelector,
    TextStyle,
};
pub use value::{Bezier, BezierPoints, Color, DataRange, GradientStops, Vec2, Vector};

use crate::report::FeatureReport;

/// Index of a layer in [`Composition::layers`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LayerId(pub u32);

/// Index of an asset in [`Composition::assets`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AssetId(pub u32);

/// Index of a shape item in [`Composition::shapes`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ShapeId(pub u32);

/// A contiguous run of layers in [`Composition::layers`]: one composition's layer list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LayerRange {
    /// First layer.
    pub start: u32,
    /// Number of layers.
    pub len: u32,
}

/// A contiguous run of shape items in [`Composition::shapes`]: one shape list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShapeRange {
    /// First item.
    pub start: u32,
    /// Number of items.
    pub len: u32,
}

impl LayerRange {
    /// The ids in the range, top layer first.
    pub fn ids(self) -> impl DoubleEndedIterator<Item = LayerId> + ExactSizeIterator {
        (self.start..self.start.saturating_add(self.len)).map(LayerId)
    }

    pub(crate) fn as_range(self) -> core::ops::Range<usize> {
        let start = self.start as usize;
        start..start.saturating_add(self.len as usize)
    }
}

impl ShapeRange {
    /// The ids in the range, in file order.
    pub fn ids(self) -> impl DoubleEndedIterator<Item = ShapeId> + ExactSizeIterator {
        (self.start..self.start.saturating_add(self.len)).map(ShapeId)
    }

    pub(crate) fn as_range(self) -> core::ops::Range<usize> {
        let start = self.start as usize;
        start..start.saturating_add(self.len as usize)
    }
}

/// What a [`Composition`]'s JSON came in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Container {
    /// Plain JSON.
    #[default]
    Json,
    /// gzip: a Telegram `.tgs` sticker.
    Gzip,
    /// A dotLottie (`.lottie`) zip archive.
    DotLottie,
}

impl Container {
    /// A short name: `json`, `tgs` or `dotlottie`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Json => "json",
            Self::Gzip => "tgs",
            Self::DotLottie => "dotlottie",
        }
    }
}

/// A parsed and validated Lottie animation. Immutable once built.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Composition {
    /// `v`: the exporter's format version, such as `"5.7.4"`.
    pub version: Option<String>,
    /// `nm`.
    pub name: Option<String>,
    /// `w`, rounded down to a whole number.
    pub width: u32,
    /// `h`, rounded down to a whole number.
    pub height: u32,
    /// `w` as written. The spec makes it an integer, but some files hold a fraction (a height
    /// of 58.84, say), which lottie-web uses as it is: rendering fits this size to the
    /// surface (planning.md D37). Equal to `width` for a whole number.
    pub exact_width: f32,
    /// `h` as written; see [`Composition::exact_width`].
    pub exact_height: f32,
    /// `fr`: frames per second; always finite and positive.
    pub frame_rate: f32,
    /// `ip`: first frame.
    pub in_point: f32,
    /// `op`: frame where the animation ends; never before `in_point`.
    pub out_point: f32,
    /// `ddd`: the composition uses 3D layers.
    pub three_d: bool,
    /// `tgs`: the file says it is a Telegram sticker.
    pub tgs: bool,
    /// What the JSON came in.
    pub container: Container,
    /// The root composition's layers (`layers`).
    pub root: LayerRange,
    /// Every layer: the root's and every precomposition's.
    pub layers: Vec<Layer>,
    /// Every shape item, of every layer, group and glyph.
    pub shapes: Vec<Shape>,
    /// `assets`.
    pub assets: Vec<Asset>,
    /// `markers`.
    pub markers: Vec<Marker>,
    /// `fonts.list`.
    pub fonts: Vec<Font>,
    /// `chars`.
    pub glyphs: Vec<Glyph>,
    /// `slots`.
    pub slots: Vec<Slot>,
    /// Properties that name a slot with `sid`.
    pub slot_refs: Vec<SlotRef>,
    /// `meta`.
    pub metadata: Metadata,
    /// Bezier points: see [`Bezier`].
    pub points: Vec<Vec2>,
    /// The text of every [`Name`], one after another: see [`Composition::name_text`].
    pub names: String,
    /// Gradient stop numbers: see [`GradientStops`].
    pub gradient_data: Vec<f32>,
    /// Features used, features v1 cannot render, and warnings.
    pub report: FeatureReport,
}

/// A name (`nm`) or match name (`mn`) of an object in the file, as a range of
/// [`Composition::names`]; read it with [`Composition::name_text`]. Files hold thousands of names
/// that rendering never looks at, so they share one buffer instead of allocating each.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Name {
    /// One more than the byte offset, so that `Option<Name>` takes no extra space.
    start: NonZeroU32,
    len: u32,
}

impl Name {
    /// Appends `text` to `names`. A name past 4 GB of names cannot be addressed and reads as empty.
    pub(crate) fn store(names: &mut String, text: &str) -> Self {
        let start = u32::try_from(names.len())
            .ok()
            .and_then(|n| NonZeroU32::MIN.checked_add(n));
        match (start, u32::try_from(text.len())) {
            (Some(start), Ok(len)) => {
                names.push_str(text);
                Self { start, len }
            }
            _ => Self {
                start: NonZeroU32::MIN,
                len: 0,
            },
        }
    }
}

impl Composition {
    /// Duration in frames (`op - ip`).
    pub fn frame_count(&self) -> f32 {
        self.out_point - self.in_point
    }

    /// Duration in seconds.
    pub fn duration_seconds(&self) -> f32 {
        self.frame_count() / self.frame_rate
    }

    /// The text of a layer's, shape's, effect's, mask's or asset's name.
    pub fn name_text(&self, name: Name) -> &str {
        let start = name.start.get() as usize - 1;
        self.names
            .get(start..start.saturating_add(name.len as usize))
            .unwrap_or("")
    }

    /// A layer by id.
    pub fn layer(&self, id: LayerId) -> Option<&Layer> {
        self.layers.get(id.0 as usize)
    }

    /// A shape item by id.
    pub fn shape(&self, id: ShapeId) -> Option<&Shape> {
        self.shapes.get(id.0 as usize)
    }

    /// An asset by id.
    pub fn asset(&self, id: AssetId) -> Option<&Asset> {
        self.assets.get(id.0 as usize)
    }

    /// The layers of a range, top first.
    pub fn layer_slice(&self, range: LayerRange) -> &[Layer] {
        self.layers.get(range.as_range()).unwrap_or(&[])
    }

    /// The shape items of a range, in file order.
    pub fn shape_slice(&self, range: ShapeRange) -> &[Shape] {
        self.shapes.get(range.as_range()).unwrap_or(&[])
    }

    /// The vertex and tangent arrays of a bezier path value.
    pub fn bezier(&self, b: &Bezier) -> BezierPoints<'_> {
        let n = b.len as usize;
        let start = b.start as usize;
        let part = |i: usize| {
            let s = start.saturating_add(i.saturating_mul(n));
            self.points.get(s..s.saturating_add(n)).unwrap_or(&[])
        };
        BezierPoints {
            closed: b.closed,
            vertices: part(0),
            in_tangents: part(1),
            out_tangents: part(2),
        }
    }

    /// The colour stops (`[offset, r, g, b]` repeated) and opacity stops (`[offset, alpha]`
    /// repeated) of a gradient value.
    pub fn gradient_stops(&self, g: &GradientStops) -> (&[f32], &[f32]) {
        let get = |r: DataRange| self.gradient_data.get(r.as_range()).unwrap_or(&[]);
        (get(g.colors), get(g.opacities))
    }
}

/// A named time range (`markers` item).
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct Marker {
    /// `cm`: the marker's name or comment.
    pub name: String,
    /// `tm`: start, in frames.
    pub time: f32,
    /// `dr`: duration, in frames.
    pub duration: f32,
}

/// A slot (`slots` entry): a value that callers or themes may replace.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct Slot {
    /// The slot id (the key in `slots`).
    pub id: String,
    /// `p`: the default value, kept as JSON text until slots are supported (M9).
    pub value_json: String,
}

/// A property that names a slot with `sid`.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct SlotRef {
    /// The slot id.
    pub sid: String,
    /// JSON path of the property, such as `layers[0].shapes[1].c`.
    pub path: String,
}

/// `meta`: information about how the file was made. Kept minimal.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct Metadata {
    /// `g`: generator.
    pub generator: Option<String>,
    /// `a`: author.
    pub author: Option<String>,
    /// `d`: description.
    pub description: Option<String>,
}
