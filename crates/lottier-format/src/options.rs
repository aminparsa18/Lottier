//! Limits for untrusted input (`planning.md` §3.8).

use core::fmt;

/// Limits applied while loading a file. Every quantity that can grow with the input is bounded,
/// so a hostile file cannot use unbounded memory or time.
///
/// Counts are checked while parsing, as each item is read, so a file is rejected before it can
/// allocate much past a limit. Limits that need the whole file (precomposition depth and
/// instances, compounded repeater copies) are checked right after parsing, before any
/// rendering-specific work.
///
/// The defaults are far above what real animations use. Start from [`LoadOptions::default`]
/// and change fields:
///
/// ```
/// let mut options = lottier_format::LoadOptions::default();
/// options.max_layers = 500;
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct LoadOptions {
    /// Largest input accepted, in bytes. Default 64 MiB.
    pub max_input_bytes: usize,
    /// Most bytes a container (`.tgs`, dotLottie) may decompress to. Checked while
    /// decompressing, so a compression bomb stops at this size. Default 64 MiB.
    pub max_decompressed_bytes: usize,
    /// Most entries in a dotLottie archive's directory. Default 10 000.
    pub max_archive_entries: usize,
    /// Most image pixels decoded for one composition, over all its images (`lottier`'s
    /// `images` feature; 4 bytes each). Checked against each image's header before it is
    /// decoded. Default 32 Mi (128 MiB of pixels).
    pub max_image_pixels: usize,
    /// Most layers, counting every precomposition's layers. Default 10 000.
    pub max_layers: usize,
    /// Most shape items, counting every group's children and glyph outlines. Default 200 000.
    pub max_shapes: usize,
    /// Most keyframes over all properties. Default 1 000 000.
    pub max_keyframes: usize,
    /// Most bezier vertices over all paths, masks and keyframes. Default 2 000 000.
    pub max_path_points: usize,
    /// Most masks over all layers. Default 10 000.
    pub max_masks: usize,
    /// Most effects and effect parameters over all layers. Default 50 000.
    pub max_effects: usize,
    /// Deepest chain of precompositions inside precompositions. Default 32.
    pub max_precomp_depth: usize,
    /// Most layer instances once every precomposition is expanded (a precomposition used twice
    /// counts twice). Bounds the work of a file that reuses assets in a fan. Default 200 000.
    pub max_precomp_instances: usize,
    /// Deepest nesting of shape groups (and of effect parameter groups). Default 64. JSON
    /// nesting beyond 128 levels is rejected by the JSON reader whatever this value is.
    pub max_nesting_depth: usize,
    /// Largest canvas width or height (`w`, `h`). Default 16 384.
    pub max_canvas_size: u32,
    /// Most repeater copies, compounded: nested and stacked repeaters multiply. Default 10 000.
    pub max_repeater_copies: u32,
    /// Most entries in one stroke's dash pattern. Default 64.
    pub max_dash_segments: usize,
    /// Most stops in one gradient value; a value may hold at most 4 numbers per stop.
    /// Default 1 024.
    pub max_gradient_stops: usize,
    /// Most points of one star or polygon (`sr` `pt`). Default 10 000.
    pub max_polystar_points: u32,
    /// Most dashes one stroke draws at render time. A dash pattern that would cut a path into
    /// more is drawn as a solid line instead, as Skia gives up on huge dash counts (planning.md
    /// D22). Not checked while loading: the count depends on the path's length at each frame.
    /// Default 100 000.
    pub max_dashes: usize,
}

impl Default for LoadOptions {
    fn default() -> Self {
        Self {
            max_input_bytes: 64 << 20,
            max_decompressed_bytes: 64 << 20,
            max_archive_entries: 10_000,
            max_image_pixels: 32 << 20,
            max_layers: 10_000,
            max_shapes: 200_000,
            max_keyframes: 1_000_000,
            max_path_points: 2_000_000,
            max_masks: 10_000,
            max_effects: 50_000,
            max_precomp_depth: 32,
            max_precomp_instances: 200_000,
            max_nesting_depth: 64,
            max_canvas_size: 16_384,
            max_repeater_copies: 10_000,
            max_dash_segments: 64,
            max_gradient_stops: 1_024,
            max_polystar_points: 10_000,
            max_dashes: 100_000,
        }
    }
}

/// Which [`LoadOptions`] limit a file exceeded.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Limit {
    /// [`LoadOptions::max_input_bytes`].
    InputBytes,
    /// [`LoadOptions::max_decompressed_bytes`].
    DecompressedBytes,
    /// [`LoadOptions::max_archive_entries`].
    ArchiveEntries,
    /// [`LoadOptions::max_image_pixels`].
    ImagePixels,
    /// [`LoadOptions::max_layers`].
    Layers,
    /// [`LoadOptions::max_shapes`].
    Shapes,
    /// [`LoadOptions::max_keyframes`].
    Keyframes,
    /// [`LoadOptions::max_path_points`].
    PathPoints,
    /// [`LoadOptions::max_masks`].
    Masks,
    /// [`LoadOptions::max_effects`].
    Effects,
    /// [`LoadOptions::max_precomp_depth`].
    PrecompDepth,
    /// [`LoadOptions::max_precomp_instances`].
    PrecompInstances,
    /// [`LoadOptions::max_nesting_depth`].
    NestingDepth,
    /// [`LoadOptions::max_canvas_size`].
    CanvasSize,
    /// [`LoadOptions::max_repeater_copies`].
    RepeaterCopies,
    /// [`LoadOptions::max_dash_segments`].
    DashSegments,
    /// [`LoadOptions::max_gradient_stops`].
    GradientStops,
    /// [`LoadOptions::max_polystar_points`].
    PolystarPoints,
}

impl Limit {
    /// The configured maximum for this limit.
    pub fn max(self, o: &LoadOptions) -> u64 {
        let v = match self {
            Self::InputBytes => o.max_input_bytes,
            Self::DecompressedBytes => o.max_decompressed_bytes,
            Self::ArchiveEntries => o.max_archive_entries,
            Self::ImagePixels => o.max_image_pixels,
            Self::Layers => o.max_layers,
            Self::Shapes => o.max_shapes,
            Self::Keyframes => o.max_keyframes,
            Self::PathPoints => o.max_path_points,
            Self::Masks => o.max_masks,
            Self::Effects => o.max_effects,
            Self::PrecompDepth => o.max_precomp_depth,
            Self::PrecompInstances => o.max_precomp_instances,
            Self::NestingDepth => o.max_nesting_depth,
            Self::CanvasSize => o.max_canvas_size as usize,
            Self::RepeaterCopies => o.max_repeater_copies as usize,
            Self::DashSegments => o.max_dash_segments,
            Self::GradientStops => o.max_gradient_stops,
            Self::PolystarPoints => o.max_polystar_points as usize,
        };
        v as u64
    }

    fn what(self) -> &'static str {
        match self {
            Self::InputBytes => "input bytes",
            Self::DecompressedBytes => "decompressed bytes",
            Self::ArchiveEntries => "archive entries",
            Self::ImagePixels => "image pixels",
            Self::Layers => "layers",
            Self::Shapes => "shape items",
            Self::Keyframes => "keyframes",
            Self::PathPoints => "path points",
            Self::Masks => "masks",
            Self::Effects => "effects",
            Self::PrecompDepth => "precomposition depth",
            Self::PrecompInstances => "precomposition layer instances",
            Self::NestingDepth => "nesting depth",
            Self::CanvasSize => "canvas width or height",
            Self::RepeaterCopies => "repeater copies",
            Self::DashSegments => "dash segments",
            Self::GradientStops => "gradient stops",
            Self::PolystarPoints => "star points",
        }
    }
}

impl fmt::Display for Limit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.what())
    }
}
