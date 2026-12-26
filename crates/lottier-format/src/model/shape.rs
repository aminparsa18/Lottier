//! Shape items: geometry, styles, groups and modifiers.

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;

use super::layer::{BlendMode, Transform};
use super::property::Property;
use super::value::{Bezier, Color, GradientStops, Vec2};
use super::{Name, ShapeRange};

/// A shape item of a shape layer or group.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Shape {
    /// `nm`.
    pub name: Option<Name>,
    /// `mn`: After Effects match name.
    pub match_name: Option<Name>,
    /// `hd`: hidden; the item has no effect.
    pub hidden: bool,
    /// `bm`: blend mode of a style item.
    pub blend_mode: BlendMode,
    /// What the item is.
    pub kind: ShapeKind,
}

/// The kinds of shape item, by `ty`.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum ShapeKind {
    /// `gr`: a group. Its transform is the `tr` item among its children.
    Group {
        /// `it`: the children, in file order.
        items: ShapeRange,
    },
    /// `sh`: a bezier path.
    Path {
        /// `ks`: the path.
        path: Property<Bezier>,
        /// `d`.
        direction: Direction,
    },
    /// `rc`: a rectangle.
    Rect {
        /// `p`: centre.
        position: Property<Vec2>,
        /// `s`: size.
        size: Property<Vec2>,
        /// `r`: corner radius.
        roundness: Property<f32>,
        /// `d`.
        direction: Direction,
    },
    /// `el`: an ellipse.
    Ellipse {
        /// `p`: centre.
        position: Property<Vec2>,
        /// `s`: size.
        size: Property<Vec2>,
        /// `d`.
        direction: Direction,
    },
    /// `sr`: a star or polygon.
    Polystar(Polystar),
    /// `fl`: a solid fill.
    Fill(Fill),
    /// `st`: a solid stroke.
    Stroke(Stroke),
    /// `gf`: a gradient fill.
    GradientFill(GradientFill),
    /// `gs`: a gradient stroke.
    GradientStroke(Box<GradientStroke>),
    /// `tr`: the transform of the enclosing group.
    Transform(Transform),
    /// `tm`: trim paths.
    Trim(Trim),
    /// `rd`: round corners.
    RoundCorners {
        /// `r`: radius.
        radius: Property<f32>,
    },
    /// `rp`: repeater.
    Repeater(Box<Repeater>),
    /// `mm`: merge paths.
    MergePaths {
        /// `mm`: the merge mode.
        mode: MergeMode,
    },
    /// `op`: offset path.
    OffsetPath {
        /// `a`: offset amount.
        amount: Property<f32>,
        /// `lj`: line join.
        join: LineJoin,
        /// `ml`: miter limit.
        miter_limit: Property<f32>,
    },
    /// `zz`: zig-zag.
    ZigZag {
        /// `r`: ridges per segment.
        frequency: Property<f32>,
        /// `s`: amplitude.
        amplitude: Property<f32>,
        /// `pt`: 1 corner points, 2 smooth points.
        point_type: Property<f32>,
    },
    /// `pb`: pucker / bloat.
    PuckerBloat {
        /// `a`: amount in percent.
        amount: Property<f32>,
    },
    /// `tw`: twist.
    Twist {
        /// `a`: angle.
        angle: Property<f32>,
        /// `c`: centre.
        center: Property<Vec2>,
    },
    /// `no`: no style (a placeholder some exporters write).
    NoStyle,
    /// Any other `ty`; ignored when drawing.
    Unknown {
        /// The `ty` value (empty if the item had none).
        ty: String,
    },
}

impl ShapeKind {
    /// The `ty` code of the item (`"gr"`, `"sh"`…), or the unknown value.
    pub fn code(&self) -> &str {
        match self {
            Self::Group { .. } => "gr",
            Self::Path { .. } => "sh",
            Self::Rect { .. } => "rc",
            Self::Ellipse { .. } => "el",
            Self::Polystar(_) => "sr",
            Self::Fill(_) => "fl",
            Self::Stroke(_) => "st",
            Self::GradientFill(_) => "gf",
            Self::GradientStroke(_) => "gs",
            Self::Transform(_) => "tr",
            Self::Trim(_) => "tm",
            Self::RoundCorners { .. } => "rd",
            Self::Repeater(_) => "rp",
            Self::MergePaths { .. } => "mm",
            Self::OffsetPath { .. } => "op",
            Self::ZigZag { .. } => "zz",
            Self::PuckerBloat { .. } => "pb",
            Self::Twist { .. } => "tw",
            Self::NoStyle => "no",
            Self::Unknown { ty } => ty,
        }
    }
}

/// Path direction (`d`), as written in the file: it changes where trim paths and dashes run.
///
/// The model does not decide what the value means, because lottie-web reads it differently per
/// shape (planning.md D15): use [`Direction::reversed_rect`] for rectangles and
/// [`Direction::reversed`] for ellipses and stars. lottie-web ignores `d` on bezier paths (`sh`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Direction {
    /// No `d` in the file.
    #[default]
    Missing,
    /// 1: clockwise.
    Clockwise,
    /// 2: not in the spec, written by some exporters.
    Two,
    /// 3: counter-clockwise.
    CounterClockwise,
    /// Any other number (including fractions).
    Other,
}

impl Direction {
    /// Whether a rectangle (`rc`) with this `d` runs counter-clockwise, as lottie-web draws it:
    /// clockwise only for 1 and 2, so a missing `d` is reversed.
    pub fn reversed_rect(self) -> bool {
        !matches!(self, Self::Clockwise | Self::Two)
    }

    /// Whether an ellipse (`el`) or star (`sr`) with this `d` runs counter-clockwise, as
    /// lottie-web draws it: only for 3.
    pub fn reversed(self) -> bool {
        self == Self::CounterClockwise
    }
}

/// A star or polygon (`sr`).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Polystar {
    /// `p`: centre.
    pub position: Property<Vec2>,
    /// `or`: outer radius.
    pub outer_radius: Property<f32>,
    /// `os`: outer roundness in percent.
    pub outer_roundness: Property<f32>,
    /// `ir`: inner radius (stars only).
    pub inner_radius: Property<f32>,
    /// `is`: inner roundness in percent (stars only).
    pub inner_roundness: Property<f32>,
    /// `r`: rotation in degrees.
    pub rotation: Property<f32>,
    /// `pt`: number of points.
    pub points: Property<f32>,
    /// `sy`.
    pub star_type: StarType,
    /// `d`.
    pub direction: Direction,
}

/// Star or polygon (`sy`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StarType {
    /// 1.
    #[default]
    Star,
    /// 2.
    Polygon,
}

/// A solid fill (`fl`).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Fill {
    /// `c`.
    pub color: Property<Color>,
    /// `o`: 0 to 100.
    pub opacity: Property<f32>,
    /// `r`.
    pub rule: FillRule,
}

/// Fill rule (`r`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FillRule {
    /// 1.
    #[default]
    NonZero,
    /// 2.
    EvenOdd,
}

/// A solid stroke (`st`).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Stroke {
    /// `c`.
    pub color: Property<Color>,
    /// `o`: 0 to 100.
    pub opacity: Property<f32>,
    /// Width, caps, joins and dashes.
    pub line: StrokeLine,
}

/// The line settings strokes and gradient strokes share.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct StrokeLine {
    /// `w`.
    pub width: Property<f32>,
    /// `lc`.
    pub cap: LineCap,
    /// `lj`.
    pub join: LineJoin,
    /// `ml` (or animated `ml2`).
    pub miter_limit: Property<f32>,
    /// `d`: dash pattern, in file order.
    pub dashes: Vec<Dash>,
}

/// Line cap (`lc`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LineCap {
    /// 1.
    Butt,
    /// 2.
    #[default]
    Round,
    /// 3.
    Square,
}

/// Line join (`lj`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LineJoin {
    /// 1.
    Miter,
    /// 2.
    #[default]
    Round,
    /// 3.
    Bevel,
}

/// One entry of a dash pattern (`d` item).
#[derive(Clone, Debug, PartialEq)]
pub struct Dash {
    /// `n`.
    pub kind: DashKind,
    /// `v`: length (or offset).
    pub length: Property<f32>,
}

/// Dash entry kind (`n`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DashKind {
    /// `d`.
    #[default]
    Dash,
    /// `g`.
    Gap,
    /// `o`: offset of the whole pattern.
    Offset,
}

/// A gradient: geometry and stops, shared by gradient fills and strokes.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Gradient {
    /// `t`.
    pub kind: GradientKind,
    /// `s`: start point.
    pub start: Property<Vec2>,
    /// `e`: end point.
    pub end: Property<Vec2>,
    /// `h`: highlight length in percent (radial).
    pub highlight_length: Property<f32>,
    /// `a`: highlight angle in degrees (radial).
    pub highlight_angle: Property<f32>,
    /// `g.p`: number of colour stops, as written in the file.
    pub color_stop_count: u32,
    /// `g.k`: the stops.
    pub stops: Property<GradientStops>,
}

/// Gradient kind (`t`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GradientKind {
    /// 1.
    #[default]
    Linear,
    /// 2.
    Radial,
    /// 3 (spec only; not rendered in v1).
    Conic,
}

/// A gradient fill (`gf`).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct GradientFill {
    /// The gradient.
    pub gradient: Gradient,
    /// `o`.
    pub opacity: Property<f32>,
    /// `r`.
    pub rule: FillRule,
}

/// A gradient stroke (`gs`).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct GradientStroke {
    /// The gradient.
    pub gradient: Gradient,
    /// `o`.
    pub opacity: Property<f32>,
    /// Width, caps, joins and dashes.
    pub line: StrokeLine,
}

/// Trim paths (`tm`).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Trim {
    /// `s`: start, in percent.
    pub start: Property<f32>,
    /// `e`: end, in percent.
    pub end: Property<f32>,
    /// `o`: offset, in degrees.
    pub offset: Property<f32>,
    /// `m`.
    pub mode: TrimMode,
}

/// How trim paths treats several paths (`m`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TrimMode {
    /// 1: trim each path separately.
    #[default]
    Simultaneous,
    /// 2: trim the paths as one long path.
    Individually,
}

/// Repeater (`rp`).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Repeater {
    /// `c`: number of copies.
    pub copies: Property<f32>,
    /// `o`: offset (in copies).
    pub offset: Property<f32>,
    /// `m`.
    pub composite: RepeaterComposite,
    /// `tr`: transform applied once per copy.
    pub transform: Transform,
    /// `tr.so`: opacity of the first copy, in percent.
    pub start_opacity: Property<f32>,
    /// `tr.eo`: opacity of the last copy, in percent.
    pub end_opacity: Property<f32>,
}

/// Stacking order of repeater copies (`m`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RepeaterComposite {
    /// 1: each copy above the previous one.
    #[default]
    Above,
    /// 2: each copy below the previous one.
    Below,
}

/// Merge paths mode (`mm`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MergeMode {
    /// 1.
    #[default]
    Normal,
    /// 2.
    Add,
    /// 3.
    Subtract,
    /// 4.
    Intersect,
    /// 5.
    ExcludeIntersections,
}
