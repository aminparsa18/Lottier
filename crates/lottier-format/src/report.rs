//! What a file uses, what v1 cannot render, and what was wrong but recoverable.

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;

macro_rules! features {
    ($( $(#[$doc:meta])* $name:ident = $label:literal, $supported:literal; )*) => {
        /// A Lottie feature a file can use.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
        #[non_exhaustive]
        #[repr(u8)]
        pub enum Feature {
            $( $(#[$doc])* $name, )*
        }

        impl Feature {
            /// Every feature, in declaration order.
            pub const ALL: &'static [Feature] = &[$(Feature::$name),*];

            /// A short stable name, such as `"precomp-layer"`.
            pub fn name(self) -> &'static str {
                match self { $(Feature::$name => $label,)* }
            }

            /// Whether Lottier v1 renders this feature (`planning.md` §4).
            pub fn supported_in_v1(self) -> bool {
                match self { $(Feature::$name => $supported,)* }
            }
        }
    };
}

features! {
    /// Precomposition layer (`ty: 0`).
    PrecompLayer = "precomp-layer", true;
    /// Solid layer (`ty: 1`).
    SolidLayer = "solid-layer", true;
    /// Image layer (`ty: 2`).
    ImageLayer = "image-layer", true;
    /// Null layer (`ty: 3`).
    NullLayer = "null-layer", true;
    /// Shape layer (`ty: 4`).
    ShapeLayer = "shape-layer", true;
    /// Text layer (`ty: 5`).
    TextLayer = "text-layer", false;
    /// Audio layer (`ty: 6`); sound is never played.
    AudioLayer = "audio-layer", false;
    /// Camera layer (`ty: 13`).
    CameraLayer = "camera-layer", false;
    /// Data layer (`ty: 15`).
    DataLayer = "data-layer", false;
    /// A layer type Lottier does not know.
    UnknownLayer = "unknown-layer", false;
    /// Shape group (`gr`).
    Group = "group", true;
    /// Bezier path (`sh`).
    Path = "path", true;
    /// Rectangle (`rc`).
    Rect = "rect", true;
    /// Ellipse (`el`).
    Ellipse = "ellipse", true;
    /// Star or polygon (`sr`).
    Polystar = "polystar", true;
    /// Solid fill (`fl`).
    Fill = "fill", true;
    /// Solid stroke (`st`).
    Stroke = "stroke", true;
    /// Gradient fill (`gf`).
    GradientFill = "gradient-fill", true;
    /// Gradient stroke (`gs`).
    GradientStroke = "gradient-stroke", true;
    /// Radial gradient (`t: 2`).
    RadialGradient = "radial-gradient", true;
    /// Conic gradient (`t: 3`).
    ConicGradient = "conic-gradient", false;
    /// Dashed stroke (`d`).
    DashedStroke = "dashed-stroke", true;
    /// Trim paths (`tm`).
    Trim = "trim", true;
    /// Round corners (`rd`).
    RoundCorners = "round-corners", true;
    /// Repeater (`rp`).
    Repeater = "repeater", true;
    /// Merge paths (`mm`). Counted as supported because Lottier draws it as lottie-web does:
    /// ignored, the shapes painted as if it were absent (`planning.md` D26).
    MergePaths = "merge-paths", true;
    /// Offset path (`op`).
    OffsetPath = "offset-path", false;
    /// Zig-zag (`zz`).
    ZigZag = "zig-zag", false;
    /// Pucker / bloat (`pb`).
    PuckerBloat = "pucker-bloat", false;
    /// Twist (`tw`).
    Twist = "twist", false;
    /// A shape item type Lottier does not know.
    UnknownShape = "unknown-shape", false;
    /// Layer parenting (`parent`).
    Parenting = "parenting", true;
    /// Layer masks (`masksProperties`).
    Masks = "masks", true;
    /// Mask expansion (`x`).
    MaskExpansion = "mask-expansion", true;
    /// Mask feather (`f`).
    MaskFeather = "mask-feather", false;
    /// Alpha track matte (`tt: 1` or `2`).
    AlphaMatte = "alpha-matte", true;
    /// Luma track matte (`tt: 3` or `4`).
    LumaMatte = "luma-matte", true;
    /// Blend mode multiply or screen.
    BasicBlendMode = "basic-blend-mode", true;
    /// Any other non-normal blend mode.
    OtherBlendMode = "other-blend-mode", false;
    /// Time remapping (`tm`).
    TimeRemap = "time-remap", true;
    /// Time stretch (`sr` other than 1).
    TimeStretch = "time-stretch", true;
    /// Auto-orient along the motion path (`ao`).
    AutoOrient = "auto-orient", true;
    /// 3D layers or 3D transform properties.
    ThreeD = "3d", false;
    /// Layer effects (`ef`).
    Effects = "effects", false;
    /// Layer styles (`sy`).
    LayerStyles = "layer-styles", false;
    /// Motion blur (`mb`).
    MotionBlur = "motion-blur", false;
    /// Expressions (`x` on a property). Detected and reported, never run.
    Expressions = "expressions", false;
    /// Position with separate X and Y (`p.s`).
    SplitPosition = "split-position", true;
    /// Spatial bezier tangents on position keyframes (`ti`, `to`).
    SpatialTangents = "spatial-tangents", true;
    /// Image embedded as a `data:` URL.
    EmbeddedImage = "embedded-image", true;
    /// Image in an external file (never loaded by the parser).
    ExternalImage = "external-image", false;
    /// Sound asset.
    Sound = "sound", false;
    /// Markers (`markers`).
    Markers = "markers", true;
    /// Fonts (`fonts`).
    Fonts = "fonts", false;
    /// Glyph outlines (`chars`).
    Glyphs = "glyphs", false;
    /// Text animators (`t.a`).
    TextAnimators = "text-animators", false;
    /// Text on a path (`t.p`).
    TextPath = "text-path", false;
    /// Slots (`slots`, `sid`).
    Slots = "slots", false;
}

impl fmt::Display for Feature {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// A set of [`Feature`]s.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FeatureSet(u128);

impl FeatureSet {
    /// Adds a feature.
    pub fn insert(&mut self, f: Feature) {
        self.0 |= 1u128 << (f as u8);
    }

    /// Whether the set holds a feature.
    pub fn contains(&self, f: Feature) -> bool {
        self.0 & (1u128 << (f as u8)) != 0
    }

    #[cfg(feature = "dotlottie")]
    pub(crate) fn remove(&mut self, f: Feature) {
        self.0 &= !(1u128 << (f as u8));
    }

    /// Whether the set is empty.
    pub fn is_empty(&self) -> bool {
        self.0 == 0
    }

    /// The features in the set, in declaration order.
    pub fn iter(&self) -> impl Iterator<Item = Feature> + '_ {
        Feature::ALL.iter().copied().filter(|f| self.contains(*f))
    }
}

/// Something wrong in a file that the parser could work around.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum WarningKind {
    /// A layer's `parent` names no layer in its composition; the parent is dropped.
    MissingParent,
    /// A layer is its own parent; the parent is dropped.
    SelfParent,
    /// Parents form a cycle; the link that closes it is dropped.
    ParentCycle,
    /// Two layers of one composition share an `ind`; references use the first.
    DuplicateLayerIndex,
    /// A `refId` names no asset; the layer draws nothing.
    MissingAsset,
    /// A `refId` names an asset of the wrong kind (an image for a precomp layer…).
    WrongAssetKind,
    /// Precompositions include each other in a cycle; the reference that closes it is dropped.
    PrecompCycle,
    /// Two assets share an `id`; references use the first.
    DuplicateAssetId,
    /// A track matte has no matte layer (`tp` names no layer, or nothing is above); the matte
    /// is dropped.
    MissingMatte,
    /// A value names an unknown enum member (blend mode, matte mode, line cap…); the default
    /// is used.
    UnknownEnumValue,
    /// A property or keyframe list is empty; the default value is used.
    EmptyValue,
    /// A keyframe has no value and none can be inherited; a neighbour's value is used.
    MissingKeyframeValue,
    /// Keyframe times go backwards; keyframes are sorted by time.
    UnsortedKeyframes,
    /// A value has fewer components than expected; the missing ones are filled in.
    ShortValue,
    /// A value of a type that cannot be used here was skipped.
    IgnoredValue,
    /// Gradient stop data does not match its colour stop count; it is clamped.
    BadGradient,
    /// A colour string is not `#rrggbb`; black is used.
    BadColor,
    /// A `data:` URL could not be decoded; the asset has no source.
    BadDataUrl,
    /// Bezier tangent arrays are shorter than the vertex array; missing tangents are 0.
    ShortTangents,
    /// A text document names a font that is not in `fonts`.
    MissingFont,
    /// A property names a slot (`sid`) that is not in `slots`.
    MissingSlot,
    /// A layer's time stretch is 0; 1 is used, as in lottie-web.
    ZeroTimeStretch,
    /// A layer has no transform (`ks`); the identity is used.
    MissingTransform,
    /// A layer has no `ty`; it is kept as an unknown layer.
    MissingLayerType,
    /// A shape position is split into X and Y, which only transforms support; 0 is used.
    SplitShapePosition,
    /// The canvas is 0 pixels wide or high.
    EmptyCanvas,
    /// The file is not valid UTF-8; each invalid byte was read as `?`.
    InvalidUtf8,
    /// Bytes follow the container's data (a second gzip member, say); they are ignored.
    TrailingData,
    /// A `.tgs` file breaks Telegram's sticker limits (512x512, 60 fps, at most 3 s, at most
    /// 64 KB compressed); the path names the field, or is empty for the file size. It is
    /// rendered as it is.
    NotStickerProfile,
    /// A dotLottie archive has no `manifest.json`; the `.json` files in its animation folder
    /// are used instead.
    MissingManifest,
    /// A dotLottie manifest's initial animation names no animation; the first is used.
    MissingInitialAnimation,
    /// A dotLottie archive has themes or state machines, which Lottier does not apply yet.
    DotLottieExtras,
    /// An image a dotLottie animation names is not in the archive; it stays external.
    MissingArchiveImage,
    /// A dotLottie archive's offsets are all off by the same amount (its central directory is
    /// not where its end record says, but right before it); they are corrected.
    ShiftedArchive,
    /// An image could not be decoded (unknown format, damaged, or its decoder not built in);
    /// it draws nothing.
    BadImage,
    /// An external image was not provided by the caller; it draws nothing.
    MissingImage,
}

impl WarningKind {
    /// A sentence describing the problem.
    pub fn message(self) -> &'static str {
        match self {
            Self::MissingParent => "parent layer not found; parent dropped",
            Self::SelfParent => "layer is its own parent; parent dropped",
            Self::ParentCycle => "parent layers form a cycle; parent dropped",
            Self::DuplicateLayerIndex => "two layers share an index; the first is used",
            Self::MissingAsset => "referenced asset not found",
            Self::WrongAssetKind => "referenced asset has the wrong kind",
            Self::PrecompCycle => "precompositions include each other; reference dropped",
            Self::DuplicateAssetId => "two assets share an id; the first is used",
            Self::MissingMatte => "track matte layer not found; matte dropped",
            Self::UnknownEnumValue => "unknown enum value; default used",
            Self::EmptyValue => "empty value; default used",
            Self::MissingKeyframeValue => "keyframe without a value; neighbour's value used",
            Self::UnsortedKeyframes => "keyframe times go backwards; keyframes sorted",
            Self::ShortValue => "value has too few components; missing ones filled in",
            Self::IgnoredValue => "value of an unusable type ignored",
            Self::BadGradient => "gradient data does not match its stop count; clamped",
            Self::BadColor => "invalid colour string; black used",
            Self::BadDataUrl => "invalid data URL; asset has no source",
            Self::ShortTangents => "bezier tangents missing; 0 used",
            Self::MissingFont => "font not found in the font list",
            Self::MissingSlot => "slot not found",
            Self::ZeroTimeStretch => "time stretch is 0; 1 used",
            Self::MissingTransform => "layer has no transform; identity used",
            Self::MissingLayerType => "layer has no type; kept as unknown",
            Self::SplitShapePosition => "split position on a shape; 0 used",
            Self::EmptyCanvas => "canvas has zero width or height",
            Self::InvalidUtf8 => "invalid UTF-8; invalid bytes read as '?'",
            Self::TrailingData => "data after the end of the container ignored",
            Self::NotStickerProfile => "outside Telegram's sticker limits",
            Self::MissingManifest => "no manifest.json; animations found by name",
            Self::MissingInitialAnimation => "initial animation not found; the first is used",
            Self::DotLottieExtras => "dotLottie themes or state machines ignored",
            Self::MissingArchiveImage => "image not found in the dotLottie archive",
            Self::ShiftedArchive => "zip offsets shifted; corrected",
            Self::BadImage => "image could not be decoded; not drawn",
            Self::MissingImage => "external image not provided; not drawn",
        }
    }
}

/// A recoverable problem, with where it first happened and how often.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Warning {
    /// What went wrong.
    pub kind: WarningKind,
    /// JSON path of the first occurrence.
    pub path: String,
    /// How many times it happened in the file.
    pub count: u32,
}

impl fmt::Display for Warning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.kind.message())?;
        if !self.path.is_empty() {
            write!(f, " ({})", self.path)?;
        }
        if self.count > 1 {
            write!(f, " [{} times]", self.count)?;
        }
        Ok(())
    }
}

/// What a file uses, what Lottier v1 cannot render, and recoverable problems.
///
/// Warnings are grouped by kind: each kind appears once, with the path of its first occurrence
/// and a count, so a hostile file cannot flood the report.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct FeatureReport {
    /// Every feature the file uses.
    pub used: FeatureSet,
    /// Number of properties with an expression.
    pub expression_count: u32,
    /// Recoverable problems, in the order first seen.
    pub warnings: Vec<Warning>,
}

impl FeatureReport {
    /// Features the file uses that v1 cannot render.
    pub fn unsupported(&self) -> impl Iterator<Item = Feature> + '_ {
        self.used.iter().filter(|f| !f.supported_in_v1())
    }

    /// Whether the file uses a feature.
    pub fn uses(&self, f: Feature) -> bool {
        self.used.contains(f)
    }

    /// The warning of a kind, if it happened.
    pub fn warning(&self, kind: WarningKind) -> Option<&Warning> {
        self.warnings.iter().find(|w| w.kind == kind)
    }

    /// Records a warning found after parsing, such as by a renderer decoding the file's images.
    /// Counted with the warnings of its kind; `path` is kept if it is the first.
    pub fn add_warning(&mut self, kind: WarningKind, path: &str) {
        self.warn(kind, || String::from(path));
    }

    pub(crate) fn warn(&mut self, kind: WarningKind, path: impl FnOnce() -> String) {
        if let Some(w) = self.warnings.iter_mut().find(|w| w.kind == kind) {
            w.count = w.count.saturating_add(1);
        } else {
            self.warnings.push(Warning {
                kind,
                path: path(),
                count: 1,
            });
        }
    }
}
