//! Lottier: a Lottie animation renderer.
//!
//! Parse a file once into a [`Composition`] (immutable, cheap to clone and share between
//! threads), make a [`Player`] per playback, and render frames into your own pixel buffer
//! through a [`Surface`]:
//!
//! ```
//! use lottier::{Composition, PixelFormat, Player, Surface};
//!
//! let json = br#"{"v":"5.7.4","fr":30,"ip":0,"op":60,"w":64,"h":64,"layers":[]}"#;
//! let comp = Composition::from_slice(json)?;
//! let mut player = Player::new(comp.clone());
//! let mut pixels = vec![0u8; 64 * 64 * 4];
//! let mut surface = Surface::new(&mut pixels, 64, 64, 64 * 4, PixelFormat::Rgba8Premul)?;
//! player.render(0.0, &mut surface)?;
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! This is a first API (milestone M4): it renders shape, solid, null and precomposition layers
//! (with time remapping, stretch and offsets) with groups, transforms, fills, strokes,
//! gradients, opacity, layer masks and track mattes, animated by their keyframes
//! (M5.1-M5.5). Shape modifiers come later in M5; the final API (dynamic properties, dirty
//! rectangles) in M6. See `planning.md`.
//!
//! Scene evaluation lives in this crate for now and moves to its own `lottier-scene` crate once
//! its boundary is clear.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

#[cfg(feature = "std")]
extern crate std;

mod backend;
mod images;
mod math;
mod scene;

use alloc::sync::Arc;
use core::fmt;

#[cfg(feature = "dotlottie")]
pub use lottier_format::DotLottie;
pub use lottier_format::model::Marker;
pub use lottier_format::{FeatureReport, LoadOptions};
pub use lottier_raster::{PixelFormat, Surface, SurfaceError};

use backend::RasterBackend;
use images::Images;
use scene::display::DisplayList;
use scene::{Program, Scratch, Viewport};

/// Everything that can go wrong. Nothing in Lottier panics on bad input.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Error {
    /// The file could not be read: malformed JSON, a value of the wrong type, or a limit of
    /// [`LoadOptions`] exceeded. Carries the byte offset and JSON path.
    Format(lottier_format::Error),
    /// A pixel buffer that does not fit its width, height and stride.
    Surface(SurfaceError),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Format(e) => e.fmt(f),
            Self::Surface(e) => e.fmt(f),
        }
    }
}

impl core::error::Error for Error {
    fn source(&self) -> Option<&(dyn core::error::Error + 'static)> {
        match self {
            Self::Format(e) => Some(e),
            Self::Surface(e) => Some(e),
        }
    }
}

impl From<SurfaceError> for Error {
    fn from(e: SurfaceError) -> Self {
        Self::Surface(e)
    }
}

impl From<lottier_format::Error> for Error {
    fn from(e: lottier_format::Error) -> Self {
        Self::Format(e)
    }
}

#[derive(Debug)]
struct Inner {
    model: lottier_format::Composition,
    options: LoadOptions,
    program: Program,
    /// Decoded image assets (planning.md D39).
    images: Images,
}

/// A parsed animation, compiled for rendering. Immutable; cloning it is cheap (a reference
/// count), and it can be shared between threads, each rendering with its own [`Player`].
#[derive(Clone, Debug)]
pub struct Composition {
    inner: Arc<Inner>,
}

impl Composition {
    /// Parses a Lottie file with the default [`LoadOptions`]: JSON, a Telegram `.tgs` sticker
    /// (feature `gzip`) or a dotLottie archive's initial animation (feature `dotlottie`; see
    /// [`Composition::from_dotlottie`] for the others), told apart by its first bytes.
    pub fn from_slice(bytes: &[u8]) -> Result<Self, Error> {
        Self::from_slice_with(bytes, &LoadOptions::default())
    }

    /// Parses a Lottie file, as [`Composition::from_slice`], with the given limits.
    pub fn from_slice_with(bytes: &[u8], options: &LoadOptions) -> Result<Self, Error> {
        let model = lottier_format::parse(bytes, options)?;
        Self::from_model(model, options, None)
    }

    /// Parses a Lottie file, as [`Composition::from_slice_with`], taking the bytes of external
    /// images (assets whose `p` is a file name, not a `data:` URL) from `image`, called with
    /// the asset's `u` (a directory) and `p`. An image it returns `None` for draws nothing, with
    /// a warning. The callback decides what may be read: Lottier never opens files itself.
    ///
    /// ```no_run
    /// # fn main() -> Result<(), lottier::Error> {
    /// let dir = std::path::Path::new("anim");
    /// let bytes = std::fs::read(dir.join("data.json")).unwrap();
    /// let comp = lottier::Composition::from_slice_with_images(
    ///     &bytes,
    ///     &Default::default(),
    ///     |u, p| std::fs::read(dir.join(u).join(p)).ok(),
    /// )?;
    /// # Ok(()) }
    /// ```
    pub fn from_slice_with_images(
        bytes: &[u8],
        options: &LoadOptions,
        mut image: impl FnMut(&str, &str) -> Option<alloc::vec::Vec<u8>>,
    ) -> Result<Self, Error> {
        let model = lottier_format::parse(bytes, options)?;
        Self::from_model(model, options, Some(&mut image))
    }

    /// Reads animation `id` of a dotLottie archive, with the limits the archive was read with.
    ///
    /// ```no_run
    /// # fn main() -> Result<(), lottier::Error> {
    /// let bytes = std::fs::read("anim.lottie").unwrap();
    /// let archive = lottier::DotLottie::read(&bytes, &Default::default())?;
    /// let second = &archive.manifest().animations[1].id;
    /// let comp = lottier::Composition::from_dotlottie(&archive, second)?;
    /// # Ok(()) }
    /// ```
    #[cfg(feature = "dotlottie")]
    pub fn from_dotlottie(archive: &DotLottie<'_>, id: &str) -> Result<Self, Error> {
        let model = archive.composition(id)?;
        Self::from_model(model, archive.options(), None)
    }

    fn from_model(
        mut model: lottier_format::Composition,
        options: &LoadOptions,
        resolver: Option<images::Resolver<'_>>,
    ) -> Result<Self, Error> {
        let images = images::decode(&mut model, options, resolver)?;
        let program = Program::compile_with(&model, &images);
        Ok(Self {
            inner: Arc::new(Inner {
                model,
                options: *options,
                program,
                images,
            }),
        })
    }

    /// Width of the composition, in its own units (pixels at 100%).
    pub fn width(&self) -> u32 {
        self.inner.model.width
    }

    /// Height of the composition.
    pub fn height(&self) -> u32 {
        self.inner.model.height
    }

    /// Frames per second.
    pub fn frame_rate(&self) -> f32 {
        self.inner.model.frame_rate
    }

    /// First frame (`ip`).
    pub fn in_point(&self) -> f32 {
        self.inner.model.in_point
    }

    /// The frame where the animation ends (`op`); the last frame shown is before it.
    pub fn out_point(&self) -> f32 {
        self.inner.model.out_point
    }

    /// Number of frames, `out_point - in_point`.
    pub fn frame_count(&self) -> f32 {
        self.inner.model.frame_count()
    }

    /// The named segments of the animation (`markers`), in file order: each a name (`cm`), a
    /// start frame (`tm`) and a duration in frames (`dr`).
    pub fn markers(&self) -> &[Marker] {
        &self.inner.model.markers
    }

    /// The first marker named `name`.
    pub fn marker(&self, name: &str) -> Option<&Marker> {
        self.markers().iter().find(|m| m.name == name)
    }

    /// Features the file uses, the ones Lottier cannot render, and warnings.
    pub fn feature_report(&self) -> &FeatureReport {
        &self.inner.model.report
    }

    /// The parsed data model.
    pub fn model(&self) -> &lottier_format::Composition {
        &self.inner.model
    }
}

/// One playback of a [`Composition`]: owns every buffer rendering needs, so that rendering
/// frame after frame allocates nothing once warmed up. Not shared between threads; make one
/// per thread or per animation on screen.
#[derive(Debug)]
pub struct Player {
    comp: Composition,
    scratch: Scratch,
    list: DisplayList,
    backend: RasterBackend,
}

impl Player {
    /// A player for `comp`.
    pub fn new(comp: Composition) -> Self {
        Self {
            comp,
            scratch: Scratch::default(),
            list: DisplayList::default(),
            backend: RasterBackend::default(),
        }
    }

    /// The composition this player renders.
    pub fn composition(&self) -> &Composition {
        &self.comp
    }

    /// Renders `frame` (composition frames; fractions allowed) into `surface`, replacing its
    /// pixels. The composition is scaled to fit the surface, keeping its aspect ratio and
    /// centred; the margins stay transparent (as lottie-web's default `xMidYMid meet`).
    pub fn render(&mut self, frame: f32, surface: &mut Surface<'_>) -> Result<(), Error> {
        let inner = &self.comp.inner;
        let viewport = Viewport::fit(
            inner.model.exact_width,
            inner.model.exact_height,
            surface.width(),
            surface.height(),
        );
        match viewport {
            Some(v) => scene::build(
                &inner.model,
                &inner.program,
                &inner.options,
                frame,
                &v,
                &mut self.scratch,
                &mut self.list,
            ),
            None => self.list.clear(lottier_geom::Rect::new(0.0, 0.0, 0.0, 0.0)),
        }
        // `Canvas` takes the surface by value: swap in an empty one while drawing.
        let format = surface.format();
        let empty = Surface::new(&mut [], 0, 0, 0, format)?;
        let taken = core::mem::replace(surface, empty);
        *surface = self.backend.draw(&self.list, &inner.images, taken);
        Ok(())
    }
}
