//! The display list: what one frame draws, in drawing order, independent of the backend.
//!
//! The scene resolves everything Lottie-specific (which paths a paint covers, transforms,
//! opacities, dashes, colour rounding); a backend only fills and strokes paths with paints and
//! composites layers. Paths are kept in the list and their buffers reused from frame to frame.

use alloc::vec::Vec;

use lottier_format::model::{BlendMode, Color, FillRule, MatteMode};
use lottier_geom::{Affine, Path, Point, Rect, StrokeStyle};

/// A range of [`DisplayList::stops`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct StopRange {
    /// First number.
    pub(crate) start: u32,
    /// Count of numbers.
    pub(crate) len: u32,
}

/// The stops of a gradient: colour stops `[offset, r, g, b]` and opacity stops
/// `[offset, alpha]`, as stored in the file (D18: interpolated unrounded, in straight values).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct GradientStops {
    /// Colour stops.
    pub(crate) colors: StopRange,
    /// Opacity stops; empty when the gradient has none.
    pub(crate) opacities: StopRange,
}

/// How a path is painted. Points are in the same space as the path.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Paint {
    /// One colour; alpha is always 1 (Lottie colours carry their opacity separately).
    Solid(Color),
    /// A linear gradient from `start` to `end`.
    Linear {
        /// `s`.
        start: Point,
        /// `e`.
        end: Point,
        /// The stops.
        stops: GradientStops,
    },
    /// A radial gradient centred on `start`, through `end`, with lottie-web's highlight
    /// (D18; `RadialGradient::lottie_focal` in `lottier-raster`).
    Radial {
        /// `s`: the centre.
        start: Point,
        /// `e`: a point on the circle.
        end: Point,
        /// `h`: highlight length, in percent.
        highlight_length: f32,
        /// `a`: highlight angle, in degrees.
        highlight_angle: f32,
        /// The stops.
        stops: GradientStops,
    },
    /// The decoded image of asset `asset` (planning.md M7.4), placed in path space by
    /// `placement` (from image pixels).
    Image {
        /// Index of the asset.
        asset: u32,
        /// Image pixels to path space.
        placement: Affine,
        /// The part of the image that may be sampled (the rest is cut off by the fill).
        source: Rect,
    },
}

/// How a mask combines with the coverage of the masks before it (planning.md D19, D31).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MaskMode {
    /// `A + M − A·M`: Lottie's add, and lighten, darken and difference (drawn as add, as
    /// lottie-web does).
    Add,
    /// `A·(1 − M)`.
    Subtract,
    /// `A·M`.
    Intersect,
}

/// One mask of a layer: a path whose coverage combines with the masks before it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Mask {
    /// Index in [`DisplayList::paths`]; an empty path has no coverage.
    pub(crate) path: u32,
    /// Path space to surface pixels.
    pub(crate) transform: Affine,
    /// How it combines.
    pub(crate) mode: MaskMode,
    /// In [0, 1].
    pub(crate) opacity: f32,
    /// Whether it covers the outside of its path: `opacity·(1 − M)` everywhere.
    pub(crate) inverted: bool,
    /// lottie-web's expansion, in path units (0 for none): positive adds a stroke of twice
    /// the amount at full opacity; negative erodes the path (D31; `backend::expansion`).
    pub(crate) expansion: f32,
}

/// The masks of a layer: a range of [`DisplayList::masks`], combined in order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct LayerMask {
    /// First mask.
    pub(crate) start: u32,
    /// Count of masks, at least 1.
    pub(crate) len: u32,
    /// Whether the coverage starts full (the first mask subtracts or intersects) instead of
    /// empty.
    pub(crate) full: bool,
}

/// One drawing command.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Command {
    /// Fill [`DisplayList::paths`]`[path]`, mapped to surface pixels by `transform`.
    Fill {
        /// Index in [`DisplayList::paths`].
        path: u32,
        /// Path space to surface pixels.
        transform: Affine,
        /// Fill rule.
        rule: FillRule,
        /// The paint, in path space.
        paint: Paint,
        /// In (0, 1].
        opacity: f32,
    },
    /// Stroke a path: its outline is made in path space (so the transform shapes the stroke, as
    /// SVG strokes in the element's user space), then mapped by `transform`. Dashes are already
    /// cut.
    Stroke {
        /// Index in [`DisplayList::paths`].
        path: u32,
        /// Path space to surface pixels.
        transform: Affine,
        /// Width, caps, joins and miter limit, in path units.
        style: StrokeStyle,
        /// The paint, in path space.
        paint: Paint,
        /// In (0, 1].
        opacity: f32,
    },
    /// Start a layer: what follows up to the matching [`Command::PopLayer`] is drawn
    /// offscreen, then composited with `opacity` and `blend`, through `mask` when it has one.
    /// Only pushed when needed: opacity over more than one drawing, a blend mode other than
    /// normal, or a mask.
    PushLayer {
        /// In (0, 1].
        opacity: f32,
        /// How the layer blends with what is under it.
        blend: BlendMode,
        /// The layer's masks, in the surface's pixels.
        mask: Option<LayerMask>,
    },
    /// End the innermost layer.
    PopLayer,
    /// Clip what follows, up to the matching [`Command::PopClip`], to the inside of a path
    /// (non-zero), mapped to surface pixels by `transform`; clips nest by intersection. A
    /// precomposition layer's `w` x `h` rectangle (planning.md M5.3).
    PushClip {
        /// Index in [`DisplayList::paths`].
        path: u32,
        /// Path space to surface pixels.
        transform: Affine,
    },
    /// End the innermost clip.
    PopClip,
    /// Start a track matte for the layer being drawn (the innermost open
    /// [`Command::PushLayer`]): what follows up to the matching [`Command::PopMatte`] is the
    /// matte source, drawn offscreen (planning.md D20, D32). Its drawings only ever take away
    /// from the layer.
    PushMatte,
    /// End the matte: scale the layer under it by the matte's alpha or luma, by `mode`.
    PopMatte {
        /// `tt`.
        mode: MatteMode,
    },
}

impl Command {
    /// Whether the command draws (fills or strokes).
    pub(crate) fn is_draw(&self) -> bool {
        matches!(self, Self::Fill { .. } | Self::Stroke { .. })
    }

    /// Multiplies a draw's opacity by `o`; other commands are unchanged.
    pub(crate) fn fade(&mut self, o: f32) {
        if let Self::Fill { opacity, .. } | Self::Stroke { opacity, .. } = self {
            *opacity *= o;
        }
    }
}

/// One frame's drawing.
#[derive(Clone, Debug, Default)]
pub(crate) struct DisplayList {
    /// Commands in drawing order (bottom first).
    pub(crate) commands: Vec<Command>,
    /// Paths that commands refer to.
    pub(crate) paths: Vec<Path>,
    /// Gradient stop numbers that paints refer to.
    pub(crate) stops: Vec<f32>,
    /// Masks that layers refer to.
    pub(crate) masks: Vec<Mask>,
    /// Nothing is drawn outside this rectangle, in surface pixels (the viewport's clip).
    pub(crate) clip: Rect,
    /// Paths of earlier frames, emptied and kept for their buffers.
    free: Vec<Path>,
}

impl DisplayList {
    /// Empties the list, keeping every buffer.
    pub(crate) fn clear(&mut self, clip: Rect) {
        self.commands.clear();
        self.stops.clear();
        self.masks.clear();
        self.clip = clip;
        // In reverse, so that `take_path` (which pops) hands each path the buffer it had last
        // frame and a steady state never grows one.
        for mut p in self.paths.drain(..).rev() {
            p.clear();
            self.free.push(p);
        }
    }

    /// An empty path, reusing an old buffer when there is one.
    pub(crate) fn take_path(&mut self) -> Path {
        self.free.pop().unwrap_or_default()
    }

    /// Gives back a path that was not used.
    pub(crate) fn give_back(&mut self, mut path: Path) {
        path.clear();
        self.free.push(path);
        self.reserve_free();
    }

    /// Stores `path` and returns its index.
    pub(crate) fn push_path(&mut self, path: Path) -> u32 {
        self.paths.push(path);
        self.reserve_free();
        (self.paths.len() - 1) as u32
    }

    /// Makes room now for every path to come back to the free list at the next `clear`, so the
    /// free list grows while this frame is built, not while the next one starts. After every
    /// `push_path` and `give_back`: a path given back after the frame's last `push_path` once
    /// made a `clear` grow the list, in a second pass of an animation (a frame order not seen
    /// before).
    fn reserve_free(&mut self) {
        let needed = self.paths.len() + self.free.len();
        if self.free.capacity() < needed {
            self.free.reserve(needed - self.free.len());
        }
    }

    /// Copies `numbers` into [`DisplayList::stops`].
    pub(crate) fn push_stops(&mut self, numbers: &[f32]) -> StopRange {
        let start = self.stops.len() as u32;
        self.stops.extend_from_slice(numbers);
        StopRange {
            start,
            len: numbers.len() as u32,
        }
    }

    /// Copies the numbers `numbers` yields into [`DisplayList::stops`].
    pub(crate) fn push_stops_with(&mut self, numbers: impl Iterator<Item = f32>) -> StopRange {
        let start = self.stops.len() as u32;
        self.stops.extend(numbers);
        StopRange {
            start,
            len: self.stops.len() as u32 - start,
        }
    }

    /// The numbers of a stop range.
    pub(crate) fn stop_numbers(&self, r: StopRange) -> &[f32] {
        let start = r.start as usize;
        self.stops
            .get(start..start.saturating_add(r.len as usize))
            .unwrap_or(&[])
    }

    /// The masks of a layer.
    pub(crate) fn layer_masks(&self, m: LayerMask) -> &[Mask] {
        let start = m.start as usize;
        self.masks
            .get(start..start.saturating_add(m.len as usize))
            .unwrap_or(&[])
    }

    /// The path a command refers to.
    pub(crate) fn path(&self, index: u32) -> Option<&Path> {
        self.paths.get(index as usize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clear_never_grows_the_free_list() {
        let clip = Rect::new(0.0, 0.0, 10.0, 10.0);
        let mut list = DisplayList::default();
        // Frames that take paths, store some and give back others, the last ones after the
        // frame's last `push_path`, in counts that change from frame to frame.
        for frame in 0..40_usize {
            list.clear(clip);
            let kept = 1 + frame * 7 % 5;
            let unused = frame * 3 % 4;
            let taken: Vec<Path> = (0..kept + unused).map(|_| list.take_path()).collect();
            let mut taken = taken.into_iter();
            for p in taken.by_ref().take(kept) {
                list.push_path(p);
            }
            for p in taken {
                list.give_back(p);
            }
            let capacity = list.free.capacity();
            list.clear(clip);
            assert_eq!(list.free.capacity(), capacity, "frame {frame}");
        }
    }
}
