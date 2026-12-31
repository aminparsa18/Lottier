//! WebAssembly bindings for Lottier (planning.md M8.4, D54): the npm package `lottier`.
//!
//! wasm-bindgen classes around the facade. The ESM wrapper in `js/lottier.js` is what
//! applications use; it fetches external images before loading (a load cannot wait for the
//! network) and turns rendered frames into `ImageData`.
//!
//! - [`LoadOptions`]: the limits of `lottier::LoadOptions`, set by name.
//! - [`external_images`] lists the image files a document names; the wrapper fetches them
//!   into an [`ImageSet`] and passes it to [`Composition::load`].
//! - [`Composition`]: an animation, its size, frames, markers, unsupported features and warnings.
//! - [`DotLottie`]: an archive's animations, loaded by id.
//! - [`Player`]: renders frames into a buffer it keeps, which JS reads in place through
//!   [`Player::pixels_ptr`] and [`Player::pixels_len`] (no copy, no allocation per frame).
//!
//! No `unsafe`: wasm-bindgen's generated code compiles under `forbid(unsafe_code)`, and the
//! pixels reach JS as an address into the module's memory, which JS views.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;

use lottier::format::model::{AssetKind, AssetSource};
use wasm_bindgen::prelude::*;

/// The library's version.
#[wasm_bindgen]
pub fn version() -> String {
    env!("CARGO_PKG_VERSION").to_owned()
}

/// Limits for loading untrusted files, each defaulting to `lottier::LoadOptions`'.
#[wasm_bindgen]
#[derive(Clone, Copy, Debug, Default)]
pub struct LoadOptions {
    inner: lottier::LoadOptions,
}

/// The names [`LoadOptions::set`] takes, in camel case as JS writes them.
pub const LIMITS: [&str; 19] = [
    "inputBytes",
    "decompressedBytes",
    "archiveEntries",
    "imagePixels",
    "layers",
    "shapes",
    "keyframes",
    "pathPoints",
    "masks",
    "effects",
    "precompDepth",
    "precompInstances",
    "nestingDepth",
    "canvasSize",
    "repeaterCopies",
    "dashSegments",
    "gradientStops",
    "polystarPoints",
    "dashes",
];

/// One field of `lottier::LoadOptions`.
enum Field<'a> {
    Size(&'a mut usize),
    Count(&'a mut u32),
}

fn field<'a>(o: &'a mut lottier::LoadOptions, name: &str) -> Option<Field<'a>> {
    use Field::{Count, Size};
    Some(match name {
        "inputBytes" => Size(&mut o.max_input_bytes),
        "decompressedBytes" => Size(&mut o.max_decompressed_bytes),
        "archiveEntries" => Size(&mut o.max_archive_entries),
        "imagePixels" => Size(&mut o.max_image_pixels),
        "layers" => Size(&mut o.max_layers),
        "shapes" => Size(&mut o.max_shapes),
        "keyframes" => Size(&mut o.max_keyframes),
        "pathPoints" => Size(&mut o.max_path_points),
        "masks" => Size(&mut o.max_masks),
        "effects" => Size(&mut o.max_effects),
        "precompDepth" => Size(&mut o.max_precomp_depth),
        "precompInstances" => Size(&mut o.max_precomp_instances),
        "nestingDepth" => Size(&mut o.max_nesting_depth),
        "canvasSize" => Count(&mut o.max_canvas_size),
        "repeaterCopies" => Count(&mut o.max_repeater_copies),
        "dashSegments" => Size(&mut o.max_dash_segments),
        "gradientStops" => Size(&mut o.max_gradient_stops),
        "polystarPoints" => Count(&mut o.max_polystar_points),
        "dashes" => Size(&mut o.max_dashes),
        _ => return None,
    })
}

/// A number from JS that is a whole, non-negative value within `max`.
fn whole(value: f64, max: u64) -> Option<u64> {
    let ok = value.is_finite() && value >= 0.0 && value.fract() == 0.0 && value <= max as f64;
    // `as` is exact here: a whole number within `max`, which is at most 2^53 in practice.
    ok.then_some(value as u64)
}

#[wasm_bindgen]
impl LoadOptions {
    /// The default limits.
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets limit `name` (one of `inputBytes`, `decompressedBytes`, `archiveEntries`,
    /// `imagePixels`, `layers`, `shapes`, `keyframes`, `pathPoints`, `masks`, `effects`,
    /// `precompDepth`, `precompInstances`, `nestingDepth`, `canvasSize`, `repeaterCopies`,
    /// `dashSegments`, `gradientStops`, `polystarPoints`, `dashes`). Throws on an unknown name
    /// or a value that is not a whole number the limit can hold.
    pub fn set(&mut self, name: &str, value: f64) -> Result<(), JsError> {
        let ok = match field(&mut self.inner, name) {
            Some(Field::Size(f)) => whole(value, usize::MAX as u64)
                .and_then(|v| usize::try_from(v).ok())
                .map(|v| *f = v)
                .is_some(),
            Some(Field::Count(f)) => whole(value, u64::from(u32::MAX))
                .and_then(|v| u32::try_from(v).ok())
                .map(|v| *f = v)
                .is_some(),
            None => return Err(JsError::new(&format!("unknown limit `{name}`"))),
        };
        if ok {
            Ok(())
        } else {
            Err(JsError::new(&format!(
                "`{value}` is not a valid value for `{name}`"
            )))
        }
    }

    /// Limit `name`'s value; throws on an unknown name.
    pub fn get(&self, name: &str) -> Result<f64, JsError> {
        let mut o = self.inner;
        match field(&mut o, name) {
            Some(Field::Size(f)) => Ok(*f as f64),
            Some(Field::Count(f)) => Ok(f64::from(*f)),
            None => Err(JsError::new(&format!("unknown limit `{name}`"))),
        }
    }
}

/// An external image a document names: the asset's `u` (a directory, often empty) and `p` (a
/// file name).
#[wasm_bindgen]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageRef {
    dir: String,
    name: String,
}

#[wasm_bindgen]
impl ImageRef {
    /// The asset's directory (`u`).
    #[wasm_bindgen(getter)]
    pub fn dir(&self) -> String {
        self.dir.clone()
    }

    /// The asset's file name (`p`).
    #[wasm_bindgen(getter)]
    pub fn name(&self) -> String {
        self.name.clone()
    }
}

/// The external images `bytes` names (JSON, `.tgs`, or a dotLottie archive's initial
/// animation, whose images are usually inside it), each once, in asset order. Throws if the
/// file cannot be read.
#[wasm_bindgen(js_name = externalImages)]
pub fn external_images(bytes: &[u8], options: &LoadOptions) -> Result<Vec<ImageRef>, JsError> {
    let options = options.inner;
    let model =
        lottier::format::parse(bytes, &options).map_err(|e| JsError::new(&e.to_string()))?;
    let mut out: Vec<ImageRef> = Vec::new();
    for asset in &model.assets {
        if let AssetKind::Image {
            source: AssetSource::External { dir, file },
            ..
        } = &asset.kind
        {
            let r = ImageRef {
                dir: dir.clone(),
                name: file.clone(),
            };
            if !out.contains(&r) {
                out.push(r);
            }
        }
    }
    Ok(out)
}

/// External images fetched by JS, by directory and file name.
#[wasm_bindgen]
#[derive(Clone, Debug, Default)]
pub struct ImageSet {
    files: BTreeMap<(String, String), Vec<u8>>,
}

#[wasm_bindgen]
impl ImageSet {
    /// An empty set.
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds the bytes (PNG, JPEG or WebP) of image `dir` + `name`, copying them.
    pub fn add(&mut self, dir: &str, name: &str, bytes: &[u8]) {
        self.files
            .insert((dir.to_owned(), name.to_owned()), bytes.to_vec());
    }

    /// Number of images held.
    #[wasm_bindgen(getter)]
    pub fn size(&self) -> usize {
        self.files.len()
    }
}

/// A named segment of an animation.
#[wasm_bindgen]
#[derive(Clone, Debug)]
pub struct Marker {
    name: String,
    start: f32,
    duration: f32,
}

#[wasm_bindgen]
impl Marker {
    /// Its name.
    #[wasm_bindgen(getter)]
    pub fn name(&self) -> String {
        self.name.clone()
    }

    /// First frame.
    #[wasm_bindgen(getter)]
    pub fn start(&self) -> f32 {
        self.start
    }

    /// Length in frames.
    #[wasm_bindgen(getter)]
    pub fn duration(&self) -> f32 {
        self.duration
    }
}

/// A parsed animation, compiled for rendering. Any number of players may share it.
#[wasm_bindgen]
#[derive(Clone, Debug)]
pub struct Composition {
    inner: lottier::Composition,
}

fn js_error(e: &lottier::Error) -> JsError {
    JsError::new(&e.to_string())
}

#[wasm_bindgen]
impl Composition {
    /// Loads a Lottie file: JSON, a Telegram `.tgs` sticker or a dotLottie archive's initial
    /// animation, within `options`' limits. External images come from `images` (see
    /// `externalImages`; an empty set for none); one it lacks draws nothing, with a warning. Throws, with the byte offset and JSON path, if the file
    /// cannot be read.
    pub fn load(
        bytes: &[u8],
        images: &ImageSet,
        options: &LoadOptions,
    ) -> Result<Composition, JsError> {
        let options = options.inner;
        let inner = if images.files.is_empty() {
            lottier::Composition::from_slice_with(bytes, &options)
        } else {
            lottier::Composition::from_slice_with_images(bytes, &options, |dir, name| {
                images
                    .files
                    .get(&(dir.to_owned(), name.to_owned()))
                    .cloned()
            })
        }
        .map_err(|e| js_error(&e))?;
        Ok(Self { inner })
    }

    /// Width in the composition's own units (pixels at 100%).
    #[wasm_bindgen(getter)]
    pub fn width(&self) -> u32 {
        self.inner.width()
    }

    /// Height.
    #[wasm_bindgen(getter)]
    pub fn height(&self) -> u32 {
        self.inner.height()
    }

    /// Frames per second.
    #[wasm_bindgen(getter, js_name = frameRate)]
    pub fn frame_rate(&self) -> f32 {
        self.inner.frame_rate()
    }

    /// The first frame.
    #[wasm_bindgen(getter, js_name = inPoint)]
    pub fn in_point(&self) -> f32 {
        self.inner.in_point()
    }

    /// The frame where the animation ends; the last frame shown is before it.
    #[wasm_bindgen(getter, js_name = outPoint)]
    pub fn out_point(&self) -> f32 {
        self.inner.out_point()
    }

    /// Number of frames.
    #[wasm_bindgen(getter, js_name = frameCount)]
    pub fn frame_count(&self) -> f32 {
        self.inner.frame_count()
    }

    /// The named segments, in file order.
    pub fn markers(&self) -> Vec<Marker> {
        self.inner
            .markers()
            .iter()
            .map(|m| Marker {
                name: m.name.clone(),
                start: m.time,
                duration: m.duration,
            })
            .collect()
    }

    /// Features the file uses that Lottier cannot render, such as `"text-layer"`.
    pub fn unsupported(&self) -> Vec<String> {
        self.inner
            .feature_report()
            .unsupported()
            .map(|f| f.name().to_owned())
            .collect()
    }

    /// Recoverable problems in the file, in English, each with the JSON path of its first
    /// occurrence.
    pub fn warnings(&self) -> Vec<String> {
        self.inner
            .feature_report()
            .warnings
            .iter()
            .map(|w| w.to_string())
            .collect()
    }
}

/// A dotLottie archive, read and checked, with a copy of its bytes.
#[wasm_bindgen]
#[derive(Clone, Debug)]
pub struct DotLottie {
    bytes: Vec<u8>,
    options: lottier::LoadOptions,
    ids: Vec<String>,
    initial: String,
}

#[wasm_bindgen]
impl DotLottie {
    /// Reads an archive. Throws if it is damaged or not a dotLottie archive.
    pub fn read(bytes: &[u8], options: &LoadOptions) -> Result<DotLottie, JsError> {
        let options = options.inner;
        let archive =
            lottier::DotLottie::read(bytes, &options).map_err(|e| JsError::new(&e.to_string()))?;
        let ids = archive
            .manifest()
            .animations
            .iter()
            .map(|a| a.id.clone())
            .collect();
        let initial = archive.initial_id().to_owned();
        Ok(Self {
            bytes: bytes.to_vec(),
            options,
            ids,
            initial,
        })
    }

    /// The animations' ids, in manifest order.
    #[wasm_bindgen(js_name = animationIds)]
    pub fn animation_ids(&self) -> Vec<String> {
        self.ids.clone()
    }

    /// The id of the animation to show first.
    #[wasm_bindgen(getter, js_name = initialId)]
    pub fn initial_id(&self) -> String {
        self.initial.clone()
    }

    /// Loads animation `id`. Throws if the archive has none by that name.
    pub fn load(&self, id: &str) -> Result<Composition, JsError> {
        if !self.ids.iter().any(|i| i == id) {
            return Err(JsError::new(&format!(
                "animation `{id}` is not in the dotLottie archive"
            )));
        }
        let archive = lottier::DotLottie::read(&self.bytes, &self.options)
            .map_err(|e| JsError::new(&e.to_string()))?;
        let inner = lottier::Composition::from_dotlottie(&archive, id).map_err(|e| js_error(&e))?;
        Ok(Composition { inner })
    }
}

/// One playback of a composition: renders frames into a buffer it keeps.
#[wasm_bindgen]
#[derive(Debug)]
pub struct Player {
    player: lottier::Player,
    pixels: Vec<u8>,
    /// The size and alpha mode of the last frame rendered.
    last: Option<(u32, u32, bool)>,
}

#[wasm_bindgen]
impl Player {
    /// A player for `comp`.
    #[wasm_bindgen(constructor)]
    pub fn new(comp: &Composition) -> Self {
        Self {
            player: lottier::Player::new(comp.inner.clone()),
            pixels: Vec::new(),
            last: None,
        }
    }

    /// Renders `frame` (fractions allowed) at `width` x `height` into the player's buffer, as
    /// RGBA, the composition fitted and centred. With `straight`, colours are divided by alpha
    /// as `ImageData` wants; otherwise they stay premultiplied (WebGL with
    /// `premultipliedAlpha`). Returns the dirty rectangle `[x, y, width, height]`: outside it,
    /// every pixel is as the previous frame left it (the whole buffer for the first frame, a
    /// new size or a change of `straight`). Read the pixels with `pixelsPtr` and `pixelsLen`.
    /// Allocates only when the size grows.
    pub fn render(
        &mut self,
        frame: f32,
        width: u32,
        height: u32,
        straight: bool,
    ) -> Result<Vec<u32>, JsError> {
        let stride = usize::try_from(width)
            .ok()
            .and_then(|w| w.checked_mul(4))
            .ok_or_else(|| JsError::new("width too large"))?;
        let len = usize::try_from(height)
            .ok()
            .and_then(|h| h.checked_mul(stride))
            .ok_or_else(|| JsError::new("size too large"))?;
        self.pixels.resize(len, 0);
        let mut surface = lottier::Surface::new(
            &mut self.pixels,
            width,
            height,
            stride,
            lottier::PixelFormat::Rgba8Premul,
        )
        .map_err(|e| JsError::new(&e.to_string()))?;
        let mut dirty = self
            .player
            .render(frame, &mut surface)
            .map_err(|e| js_error(&e))?;
        // The player compares premultiplied frames; straight ones match wherever those do, as
        // long as every frame is converted the same way.
        let now = (width, height, straight);
        if self.last.replace(now) != Some(now) {
            dirty = lottier::PixelRect::new(0, 0, width, height);
        }
        if straight {
            unpremultiply(&mut self.pixels);
        }
        Ok(vec![dirty.x, dirty.y, dirty.width, dirty.height])
    }

    /// Address of the pixel buffer in the module's memory; view it as
    /// `new Uint8ClampedArray(memory.buffer, pixelsPtr(), pixelsLen())` after each render (the
    /// view goes stale when the memory grows).
    #[wasm_bindgen(js_name = pixelsPtr)]
    pub fn pixels_ptr(&self) -> usize {
        self.pixels.as_ptr() as usize
    }

    /// Length of the pixel buffer in bytes: `width * height * 4` of the last render.
    #[wasm_bindgen(js_name = pixelsLen)]
    pub fn pixels_len(&self) -> usize {
        self.pixels.len()
    }

    /// A copy of the pixels, for callers that would rather not view the module's memory.
    #[wasm_bindgen(js_name = pixelsCopy)]
    pub fn pixels_copy(&self) -> Vec<u8> {
        self.pixels.clone()
    }
}

/// Premultiplied RGBA to straight RGBA, in place, rounded to nearest.
pub fn unpremultiply(pixels: &mut [u8]) {
    for [r, g, b, a] in pixels.as_chunks_mut::<4>().0 {
        let alpha = u32::from(*a);
        if alpha == 0 || alpha == 255 {
            continue;
        }
        for c in [r, g, b] {
            let v = (u32::from(*c) * 255 + alpha / 2) / alpha;
            *c = u8::try_from(v).unwrap_or(u8::MAX);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_limit_name_is_its_own_field() {
        let mut o = LoadOptions::new();
        for (i, name) in LIMITS.iter().enumerate() {
            assert!(o.set(name, 1000.0 + i as f64).is_ok(), "{name}");
        }
        for (i, name) in LIMITS.iter().enumerate() {
            assert_eq!(o.get(name).ok(), Some(1000.0 + i as f64), "{name}");
        }
        let d = lottier::LoadOptions::default();
        assert_eq!(
            LoadOptions::new().get("imagePixels").ok(),
            Some(d.max_image_pixels as f64)
        );
    }

    #[test]
    fn values_must_be_whole_and_fit() {
        assert_eq!(whole(3.0, 10), Some(3));
        assert_eq!(whole(3.5, 10), None);
        assert_eq!(whole(-1.0, 10), None);
        assert_eq!(whole(11.0, 10), None);
        assert_eq!(whole(f64::NAN, 10), None);
        assert_eq!(whole(f64::INFINITY, 10), None);
    }

    #[test]
    fn unpremultiplies_rounded() {
        let mut px = [128, 64, 0, 128, 10, 20, 30, 255, 0, 0, 0, 0, 1, 0, 0, 2];
        unpremultiply(&mut px);
        assert_eq!(
            px,
            [255, 128, 0, 128, 10, 20, 30, 255, 0, 0, 0, 0, 128, 0, 0, 2]
        );
    }
}
