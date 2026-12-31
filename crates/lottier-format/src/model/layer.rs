//! Layers, transforms, masks, track mattes and effects.

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;

use super::property::Property;
use super::text::TextData;
use super::value::{Bezier, Color, Vec2, Vector};
use super::{AssetId, LayerId, Name, ShapeRange};

/// A layer of a composition (the root composition or a precomposition asset).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Layer {
    /// `nm`: the name shown in After Effects; also used by key paths.
    pub name: Option<Name>,
    /// `ind`: the number other layers use to refer to this one (parent, `tp`).
    pub index: Option<i64>,
    /// `parent`, resolved. `None` when the layer has no parent or the parent could not be used
    /// (missing, itself, or part of a cycle; each case adds a warning).
    pub parent: Option<LayerId>,
    /// What the layer draws.
    pub kind: LayerKind,
    /// `ks`: the layer transform.
    pub transform: Transform,
    /// `ip`: first frame the layer is visible, in composition frames.
    pub in_point: f32,
    /// `op`: frame the layer stops being visible, in composition frames.
    pub out_point: f32,
    /// `st`: when the layer's local time 0 happens, in composition frames.
    pub start_time: f32,
    /// `sr`: time stretch factor. Never 0: a 0 or missing stretch becomes 1, as in lottie-web.
    pub time_stretch: f32,
    /// `tm`: time remapping, in seconds of the layer's source.
    pub time_remap: Option<Property<f32>>,
    /// `ao`: rotate the layer along its motion path.
    pub auto_orient: bool,
    /// `ddd`: a 3D layer. Only the 2D part of its transform is used.
    pub three_d: bool,
    /// `hd`: hidden; the layer is not drawn (it can still be a parent).
    pub hidden: bool,
    /// `bm`: how the layer blends with what is below it.
    pub blend_mode: BlendMode,
    /// `masksProperties`.
    pub masks: Vec<Mask>,
    /// The track matte applied to this layer, resolved from `tt` and `tp` (or the layer above).
    pub matte: Option<TrackMatte>,
    /// `td`: this layer is used as a track matte by another layer and is not drawn itself.
    pub is_matte_source: bool,
    /// `ef`: effects, parsed generically.
    pub effects: Vec<Effect>,
    /// `sy`: layer styles (drop shadow, stroke…), recorded but not parsed in detail.
    pub styles: Vec<LayerStyle>,
    /// `ct`: collapse transformations (precomposition layers).
    pub collapse_transform: bool,
    /// `mb`: motion blur enabled.
    pub motion_blur: bool,
    /// `cl`: CSS class (lottie-web's SVG renderer).
    pub class: Option<String>,
    /// `ln`: element id (lottie-web's SVG renderer).
    pub element_id: Option<String>,
}

/// What a layer draws, by its `ty`.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum LayerKind {
    /// `ty: 0`: draws a precomposition asset.
    Precomp {
        /// `refId`, resolved. `None` if missing or not a precomposition (with a warning).
        asset: Option<AssetId>,
        /// `w`: width of the precomposition's clip rectangle.
        width: f32,
        /// `h`: height of the precomposition's clip rectangle.
        height: f32,
    },
    /// `ty: 1`: a rectangle of solid colour.
    Solid {
        /// `sc`: the colour.
        color: Color,
        /// `sw`: width.
        width: f32,
        /// `sh`: height.
        height: f32,
    },
    /// `ty: 2`: draws an image asset.
    Image {
        /// `refId`, resolved.
        asset: Option<AssetId>,
    },
    /// `ty: 3`: draws nothing; used as a parent.
    Null,
    /// `ty: 4`: vector shapes.
    Shape {
        /// `shapes`: the top-level shape items.
        shapes: ShapeRange,
    },
    /// `ty: 5`: text.
    Text(Box<TextData>),
    /// `ty: 6`: plays a sound asset (never rendered).
    Audio {
        /// `refId`, resolved.
        asset: Option<AssetId>,
    },
    /// `ty: 13`: a 3D camera.
    Camera {
        /// `pe`: perspective (zoom).
        perspective: Option<Property<f32>>,
    },
    /// `ty: 15`: a data layer (refers to a data source asset).
    Data {
        /// `refId`, resolved.
        asset: Option<AssetId>,
    },
    /// Any other `ty`. Kept with its transform so it can still be a parent.
    Unknown {
        /// The `ty` value, or -1 if the layer had none.
        ty: i64,
    },
}

impl LayerKind {
    /// A short name for the kind, for reports.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Precomp { .. } => "precomp",
            Self::Solid { .. } => "solid",
            Self::Image { .. } => "image",
            Self::Null => "null",
            Self::Shape { .. } => "shape",
            Self::Text(_) => "text",
            Self::Audio { .. } => "audio",
            Self::Camera { .. } => "camera",
            Self::Data { .. } => "data",
            Self::Unknown { .. } => "unknown",
        }
    }
}

/// A transform, for a layer (`ks`) or a shape group (`ty: "tr"`).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Transform {
    /// `a`: anchor point.
    pub anchor: Property<Vec2>,
    /// `p`: position, possibly with separate X and Y.
    pub position: Position,
    /// `s`: scale, in percent (100 = unscaled).
    pub scale: Property<Vec2>,
    /// Rotation in degrees, clockwise: `r`, or on a 3D transform (one with `rx`) `rz`, as
    /// lottie-web reads them. `rz` without `rx` is ignored.
    pub rotation: Property<f32>,
    /// `o`: opacity, 0 to 100.
    pub opacity: Property<f32>,
    /// `sk`: skew in degrees.
    pub skew: Property<f32>,
    /// `sa`: skew axis in degrees.
    pub skew_axis: Property<f32>,
    /// `rx`: rotation around X (3D only, not rendered).
    pub rotation_x: Option<Box<Property<f32>>>,
    /// `ry`: rotation around Y (3D only, not rendered).
    pub rotation_y: Option<Box<Property<f32>>>,
    /// `or`: 3D orientation (not rendered).
    pub orientation: Option<Box<Property<Vector>>>,
}

impl Default for Transform {
    fn default() -> Self {
        Self {
            anchor: Property::Static(Vec2::default()),
            position: Position::Combined(Property::Static(Vec2::default())),
            scale: Property::Static(Vec2::new(100.0, 100.0)),
            rotation: Property::Static(0.0),
            opacity: Property::Static(100.0),
            skew: Property::Static(0.0),
            skew_axis: Property::Static(0.0),
            rotation_x: None,
            rotation_y: None,
            orientation: None,
        }
    }
}

/// A position, either one 2D property or separate X and Y properties (`p.s: true`).
#[derive(Clone, Debug, PartialEq)]
pub enum Position {
    /// One property for both coordinates.
    Combined(Property<Vec2>),
    /// Separate coordinates (`"s": true` with `x` and `y`).
    Split {
        /// X coordinate.
        x: Property<f32>,
        /// Y coordinate.
        y: Property<f32>,
    },
}

impl Position {
    /// Whether either coordinate is animated.
    pub fn is_animated(&self) -> bool {
        match self {
            Self::Combined(p) => p.is_animated(),
            Self::Split { x, y } => x.is_animated() || y.is_animated(),
        }
    }
}

/// How a layer blends with the layers below it (`bm`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum BlendMode {
    /// 0.
    #[default]
    Normal,
    /// 1.
    Multiply,
    /// 2.
    Screen,
    /// 3.
    Overlay,
    /// 4.
    Darken,
    /// 5.
    Lighten,
    /// 6.
    ColorDodge,
    /// 7.
    ColorBurn,
    /// 8.
    HardLight,
    /// 9.
    SoftLight,
    /// 10.
    Difference,
    /// 11.
    Exclusion,
    /// 12.
    Hue,
    /// 13.
    Saturation,
    /// 14.
    Color,
    /// 15.
    Luminosity,
    /// 16.
    Add,
    /// 17.
    HardMix,
}

impl BlendMode {
    /// The mode for a `bm` value; unknown values give `None`.
    pub fn from_index(i: i64) -> Option<Self> {
        Some(match i {
            0 => Self::Normal,
            1 => Self::Multiply,
            2 => Self::Screen,
            3 => Self::Overlay,
            4 => Self::Darken,
            5 => Self::Lighten,
            6 => Self::ColorDodge,
            7 => Self::ColorBurn,
            8 => Self::HardLight,
            9 => Self::SoftLight,
            10 => Self::Difference,
            11 => Self::Exclusion,
            12 => Self::Hue,
            13 => Self::Saturation,
            14 => Self::Color,
            15 => Self::Luminosity,
            16 => Self::Add,
            17 => Self::HardMix,
            _ => return None,
        })
    }
}

/// A layer mask (`masksProperties` item).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Mask {
    /// `nm`.
    pub name: Option<Name>,
    /// `mode`.
    pub mode: MaskMode,
    /// `inv`: use the outside of the path.
    pub inverted: bool,
    /// `pt`: the mask path.
    pub path: Property<Bezier>,
    /// `o`: opacity, 0 to 100.
    pub opacity: Property<f32>,
    /// `x`: expansion in pixels (grows or shrinks the path).
    pub expansion: Property<f32>,
    /// `f`: feather (not rendered in v1).
    pub feather: Option<Property<Vec2>>,
}

/// How a mask combines with the masks before it (`mode`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MaskMode {
    /// `n`: the mask does nothing.
    None,
    /// `a`.
    Add,
    /// `s`.
    Subtract,
    /// `i` (the spec's default).
    #[default]
    Intersect,
    /// `l`.
    Lighten,
    /// `d`.
    Darken,
    /// `f`.
    Difference,
}

/// A resolved track matte: `source` is the layer whose alpha or luma masks this layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrackMatte {
    /// `tt`.
    pub mode: MatteMode,
    /// The matte layer: the one with `ind == tp`, or else the layer just above.
    pub source: LayerId,
}

/// Track matte mode (`tt`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MatteMode {
    /// 1: the matte's alpha.
    Alpha,
    /// 2: the inverse of the matte's alpha.
    AlphaInverted,
    /// 3: the matte's luminance.
    Luma,
    /// 4: the inverse of the matte's luminance.
    LumaInverted,
}

/// An effect on a layer (`ef` item), parsed generically.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Effect {
    /// `ty`: the effect type number (for example 21 fill, 20 tint, 25 drop shadow, 29 blur).
    pub ty: i64,
    /// `nm`.
    pub name: Option<Name>,
    /// `mn`: After Effects match name.
    pub match_name: Option<Name>,
    /// `en`: enabled. Disabled effects are kept but should not be drawn.
    pub enabled: bool,
    /// `ef`: the parameters.
    pub values: Vec<EffectValue>,
}

/// One parameter of an effect (`ef` item inside an effect).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct EffectValue {
    /// `ty`: 0 slider, 1 angle, 2 colour, 3 point, 4 checkbox, 6 none, 7 dropdown, 10 layer.
    pub ty: i64,
    /// `nm`.
    pub name: Option<Name>,
    /// `mn`.
    pub match_name: Option<Name>,
    /// `v`: the value, with as many components as the parameter needs. `None` when the
    /// parameter has no numeric value.
    pub value: Option<Property<Vector>>,
    /// `ef`: nested parameters (parameter groups).
    pub values: Vec<EffectValue>,
}

/// A layer style (`sy` item): recorded so the report can list it, not parsed further.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct LayerStyle {
    /// `ty`: 0 stroke, 1 drop shadow, 2 inner shadow, 3 outer glow, 4 inner glow, 5 bevel and
    /// emboss, 6 satin, 7 colour overlay, 8 gradient overlay.
    pub ty: i64,
    /// `nm`.
    pub name: Option<Name>,
}
