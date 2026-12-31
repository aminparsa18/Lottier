//! The C API of Lottier, a Lottie animation renderer (planning.md M8.3, D51-D53).
//!
//! Built as `liblottier` (a shared and a static library) with the header `include/lottier.h`,
//! made from this crate by `cbindgen`. Every function and type is prefixed `lottier_`:
//!
//! ```c
//! lottier_composition *comp = NULL;
//! lottier_error err;
//! if (lottier_composition_load(data, len, NULL, NULL, &comp, &err) != LOTTIER_OK) {
//!     fprintf(stderr, "%s\n", err.message);
//!     return 1;
//! }
//! lottier_player *player = lottier_player_new(comp);
//! lottier_player_render(player, 0.0f, pixels, 512, 512, 512 * 4,
//!                       LOTTIER_PIXEL_FORMAT_RGBA8_PREMUL, NULL, &err);
//! lottier_player_free(player);
//! lottier_composition_free(comp);
//! ```
//!
//! Rules every function follows:
//! - Handles (`lottier_composition`, `lottier_player`, `lottier_dotlottie`,
//!   `lottier_load_options`) are made by Lottier and freed by their `_free` function, which
//!   accepts NULL.
//! - A function that can fail returns a `lottier_status`, and writes the reason into a
//!   `lottier_error` the caller provides (or not: it may be NULL). There is no global error
//!   state.
//! - Input bytes are copied or read during the call; the caller's buffers are not kept.
//! - Strings returned (`const char *`) are UTF-8, NUL-terminated, and owned by the handle they
//!   came from: valid until it is freed.
//! - A `lottier_composition` may be used from several threads at once; a `lottier_player`
//!   from one thread at a time. Nothing panics on bad input, and no call starts a thread.
//!
//! `unsafe` is allowed in this crate's exported functions only (the `ffi` module, D51); the
//! rest is safe code.

#![deny(unsafe_code)]
// The types are named as C callers see them.
#![allow(non_camel_case_types)]

mod ffi;

use std::ffi::{CString, c_char, c_void};

use facade::{Composition, Error, LoadOptions, PixelFormat, Player};

pub use ffi::*;

/// What a call did.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum lottier_status {
    /// It succeeded.
    LOTTIER_OK = 0,
    /// A pointer that must not be NULL was NULL.
    LOTTIER_NULL_ARGUMENT = 1,
    /// An argument is out of range: an unknown limit or pixel format, a value too large for
    /// its limit, a buffer size that overflows, or a string that is not UTF-8.
    LOTTIER_INVALID_ARGUMENT = 2,
    /// The file could not be read: damaged, not a Lottie animation, or over a limit. The
    /// error's message says what and where.
    LOTTIER_FORMAT_ERROR = 3,
    /// The pixel buffer does not fit its width, height and stride.
    LOTTIER_SURFACE_ERROR = 4,
    /// The dotLottie archive has no animation with that id.
    LOTTIER_NOT_FOUND = 5,
}

/// Size of `lottier_error.message`, its terminating NUL included.
pub const LOTTIER_ERROR_MESSAGE_SIZE: usize = 512;

/// Why a call failed, written by the call into the caller's own memory.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct lottier_error {
    /// The status the call returned.
    pub status: lottier_status,
    /// Whether `offset` is known.
    pub has_offset: bool,
    /// The byte offset in the input where the problem was found (for a file in a container:
    /// in the container for a damaged container, else in the JSON taken out of it).
    pub offset: u64,
    /// What went wrong, in English, with the JSON path when there is one; UTF-8, cut to fit,
    /// always NUL-terminated.
    pub message: [c_char; LOTTIER_ERROR_MESSAGE_SIZE],
}

/// A rectangle of whole pixels: columns `x .. x + width`, rows `y .. y + height`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct lottier_rect {
    /// Left column.
    pub x: u32,
    /// Top row.
    pub y: u32,
    /// Width; 0 when empty.
    pub width: u32,
    /// Height; 0 when empty.
    pub height: u32,
}

/// A named segment of an animation.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct lottier_marker {
    /// Its name, owned by the composition.
    pub name: *const c_char,
    /// First frame.
    pub start: f32,
    /// Length in frames.
    pub duration: f32,
}

/// Gives Lottier the bytes of an external image: an image asset whose file is named, not
/// embedded. Called while a composition loads, once per image an image layer uses, with the
/// asset's `u` (a directory, often empty) and `p` (a file name), both NUL-terminated UTF-8.
/// Return true and set `*data` and `*len` to provide the file's bytes (PNG, JPEG or WebP),
/// or false to leave the image out (it then draws nothing, with a warning). The bytes must stay
/// valid until Lottier has copied them, before `resolve` returns to it: then `release`, if not
/// NULL, is called with them. Lottier never opens files: what may be read is the caller's
/// decision.
pub type lottier_resolve_fn = Option<
    unsafe extern "C" fn(
        user: *mut c_void,
        dir: *const c_char,
        name: *const c_char,
        data: *mut *const u8,
        len: *mut usize,
    ) -> bool,
>;

/// Called after Lottier has copied bytes that `resolve` provided.
pub type lottier_release_fn =
    Option<unsafe extern "C" fn(user: *mut c_void, data: *const u8, len: usize)>;

/// Where external images come from (see `lottier_resolve_fn`).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct lottier_image_resolver {
    /// Passed back to both functions.
    pub user: *mut c_void,
    /// Provides an image's bytes; NULL leaves every external image out.
    pub resolve: lottier_resolve_fn,
    /// Releases what `resolve` provided; may be NULL.
    pub release: lottier_release_fn,
}

/// How a pixel buffer stores its pixels: one of the `LOTTIER_PIXEL_FORMAT_` values.
pub type lottier_pixel_format = u32;
/// 4 bytes per pixel, R, G, B, A, colour premultiplied by alpha.
pub const LOTTIER_PIXEL_FORMAT_RGBA8_PREMUL: lottier_pixel_format = 0;
/// 4 bytes per pixel, B, G, R, A, colour premultiplied by alpha (rlottie's and Windows'
/// layout on little-endian machines).
pub const LOTTIER_PIXEL_FORMAT_BGRA8_PREMUL: lottier_pixel_format = 1;

/// A limit on what a file may hold: one of the `LOTTIER_LIMIT_` values, each a field of
/// Rust's `LoadOptions` with the same default.
pub type lottier_limit = u32;
/// Largest input accepted, in bytes. Default 64 MiB.
pub const LOTTIER_LIMIT_INPUT_BYTES: lottier_limit = 0;
/// Most bytes a container (`.tgs`, dotLottie) may decompress to, checked while
/// decompressing. Default 64 MiB.
pub const LOTTIER_LIMIT_DECOMPRESSED_BYTES: lottier_limit = 1;
/// Most entries in a dotLottie archive's directory. Default 10 000.
pub const LOTTIER_LIMIT_ARCHIVE_ENTRIES: lottier_limit = 2;
/// Most image pixels decoded for one composition, over all its images, checked against
/// each header before decoding. Default 32 Mi (128 MiB of pixels).
pub const LOTTIER_LIMIT_IMAGE_PIXELS: lottier_limit = 3;
/// Most layers, counting every precomposition's layers. Default 10 000.
pub const LOTTIER_LIMIT_LAYERS: lottier_limit = 4;
/// Most shape items, counting every group's children and glyph outlines. Default 200 000.
pub const LOTTIER_LIMIT_SHAPES: lottier_limit = 5;
/// Most keyframes over all properties. Default 1 000 000.
pub const LOTTIER_LIMIT_KEYFRAMES: lottier_limit = 6;
/// Most bezier vertices over all paths, masks and keyframes. Default 2 000 000.
pub const LOTTIER_LIMIT_PATH_POINTS: lottier_limit = 7;
/// Most masks over all layers. Default 10 000.
pub const LOTTIER_LIMIT_MASKS: lottier_limit = 8;
/// Most effects and effect parameters over all layers. Default 50 000.
pub const LOTTIER_LIMIT_EFFECTS: lottier_limit = 9;
/// Deepest chain of precompositions inside precompositions. Default 32.
pub const LOTTIER_LIMIT_PRECOMP_DEPTH: lottier_limit = 10;
/// Most layer instances once every precomposition is expanded (one used twice counts
/// twice). Default 200 000.
pub const LOTTIER_LIMIT_PRECOMP_INSTANCES: lottier_limit = 11;
/// Deepest nesting of shape groups (and effect parameter groups). Default 64; JSON nested
/// beyond 128 levels is rejected whatever this is.
pub const LOTTIER_LIMIT_NESTING_DEPTH: lottier_limit = 12;
/// Largest canvas width or height. Default 16 384.
pub const LOTTIER_LIMIT_CANVAS_SIZE: lottier_limit = 13;
/// Most repeater copies, compounded through nested and stacked repeaters. Default 10 000.
pub const LOTTIER_LIMIT_REPEATER_COPIES: lottier_limit = 14;
/// Most entries in one stroke's dash pattern. Default 64.
pub const LOTTIER_LIMIT_DASH_SEGMENTS: lottier_limit = 15;
/// Most stops in one gradient value. Default 1 024.
pub const LOTTIER_LIMIT_GRADIENT_STOPS: lottier_limit = 16;
/// Most points of one star or polygon. Default 10 000.
pub const LOTTIER_LIMIT_POLYSTAR_POINTS: lottier_limit = 17;
/// Most dashes one stroke draws in a frame; a pattern that would make more is drawn as a
/// solid line. Checked while rendering, not loading. Default 100 000.
pub const LOTTIER_LIMIT_DASHES: lottier_limit = 18;

/// Limits for loading files, made by `lottier_load_options_new` with the defaults.
#[derive(Debug, Default)]
pub struct lottier_load_options {
    options: LoadOptions,
}

/// A parsed animation, compiled for rendering. Immutable: any number of players and threads
/// may use it at once.
#[derive(Debug)]
pub struct lottier_composition {
    comp: Composition,
    markers: Vec<CString>,
    unsupported: Vec<CString>,
    warnings: Vec<CString>,
}

/// One playback of a composition, with every buffer rendering needs. Use it from one thread at
/// a time.
#[derive(Debug)]
pub struct lottier_player {
    player: Player,
}

/// A dotLottie archive, read and checked, with a copy of its bytes.
#[derive(Debug)]
pub struct lottier_dotlottie {
    bytes: Vec<u8>,
    options: LoadOptions,
    ids: Vec<CString>,
    initial: CString,
}

/// One field of `LoadOptions`.
enum Field<'a> {
    Size(&'a mut usize),
    Count(&'a mut u32),
}

/// The field `limit` names, `None` for an unknown limit.
fn field(o: &mut LoadOptions, limit: lottier_limit) -> Option<Field<'_>> {
    use Field::{Count, Size};
    Some(match limit {
        LOTTIER_LIMIT_INPUT_BYTES => Size(&mut o.max_input_bytes),
        LOTTIER_LIMIT_DECOMPRESSED_BYTES => Size(&mut o.max_decompressed_bytes),
        LOTTIER_LIMIT_ARCHIVE_ENTRIES => Size(&mut o.max_archive_entries),
        LOTTIER_LIMIT_IMAGE_PIXELS => Size(&mut o.max_image_pixels),
        LOTTIER_LIMIT_LAYERS => Size(&mut o.max_layers),
        LOTTIER_LIMIT_SHAPES => Size(&mut o.max_shapes),
        LOTTIER_LIMIT_KEYFRAMES => Size(&mut o.max_keyframes),
        LOTTIER_LIMIT_PATH_POINTS => Size(&mut o.max_path_points),
        LOTTIER_LIMIT_MASKS => Size(&mut o.max_masks),
        LOTTIER_LIMIT_EFFECTS => Size(&mut o.max_effects),
        LOTTIER_LIMIT_PRECOMP_DEPTH => Size(&mut o.max_precomp_depth),
        LOTTIER_LIMIT_PRECOMP_INSTANCES => Size(&mut o.max_precomp_instances),
        LOTTIER_LIMIT_NESTING_DEPTH => Size(&mut o.max_nesting_depth),
        LOTTIER_LIMIT_CANVAS_SIZE => Count(&mut o.max_canvas_size),
        LOTTIER_LIMIT_REPEATER_COPIES => Count(&mut o.max_repeater_copies),
        LOTTIER_LIMIT_DASH_SEGMENTS => Size(&mut o.max_dash_segments),
        LOTTIER_LIMIT_GRADIENT_STOPS => Size(&mut o.max_gradient_stops),
        LOTTIER_LIMIT_POLYSTAR_POINTS => Count(&mut o.max_polystar_points),
        LOTTIER_LIMIT_DASHES => Size(&mut o.max_dashes),
        _ => return None,
    })
}

/// Sets a limit; false when the limit is unknown or `value` does not fit it.
fn set_limit(o: &mut LoadOptions, limit: lottier_limit, value: u64) -> bool {
    match field(o, limit) {
        Some(Field::Size(f)) => usize::try_from(value).map(|v| *f = v).is_ok(),
        Some(Field::Count(f)) => u32::try_from(value).map(|v| *f = v).is_ok(),
        None => false,
    }
}

/// A limit's value, `None` when the limit is unknown.
fn get_limit(o: &LoadOptions, limit: lottier_limit) -> Option<u64> {
    let mut o = *o;
    match field(&mut o, limit)? {
        Field::Size(f) => u64::try_from(*f).ok(),
        Field::Count(f) => Some(u64::from(*f)),
    }
}

fn pixel_format(f: lottier_pixel_format) -> Option<PixelFormat> {
    match f {
        LOTTIER_PIXEL_FORMAT_RGBA8_PREMUL => Some(PixelFormat::Rgba8Premul),
        LOTTIER_PIXEL_FORMAT_BGRA8_PREMUL => Some(PixelFormat::Bgra8Premul),
        _ => None,
    }
}

/// `s` as a C string, cut at its first NUL (JSON strings may hold `\u0000`).
fn c_string(s: &str) -> CString {
    let s = s.split('\0').next().unwrap_or_default();
    CString::new(s).unwrap_or_default()
}

impl lottier_error {
    fn new(status: lottier_status, message: &str, offset: Option<usize>) -> Self {
        let mut buf = [0 as c_char; LOTTIER_ERROR_MESSAGE_SIZE];
        // Cut at a character boundary, leaving room for the NUL.
        let mut n = message.len().min(LOTTIER_ERROR_MESSAGE_SIZE - 1);
        while !message.is_char_boundary(n) {
            n -= 1;
        }
        let bytes = message.as_bytes().get(..n).unwrap_or_default();
        for (d, &b) in buf.iter_mut().zip(bytes) {
            // A NUL inside would cut the message short.
            *d = if b == 0 { b'?' } else { b } as c_char;
        }
        Self {
            status,
            has_offset: offset.is_some(),
            offset: offset.and_then(|o| u64::try_from(o).ok()).unwrap_or(0),
            message: buf,
        }
    }

    fn from_facade(e: &Error) -> Self {
        match e {
            Error::Format(f) => Self::new(
                lottier_status::LOTTIER_FORMAT_ERROR,
                &e.to_string(),
                f.offset(),
            ),
            Error::Surface(_) => {
                Self::new(lottier_status::LOTTIER_SURFACE_ERROR, &e.to_string(), None)
            }
            _ => Self::new(lottier_status::LOTTIER_FORMAT_ERROR, &e.to_string(), None),
        }
    }
}

impl lottier_composition {
    fn new(comp: Composition) -> Self {
        let markers = comp.markers().iter().map(|m| c_string(&m.name)).collect();
        let report = comp.feature_report();
        let unsupported = report.unsupported().map(|f| c_string(f.name())).collect();
        let warnings = report
            .warnings
            .iter()
            .map(|w| c_string(&w.to_string()))
            .collect();
        Self {
            comp,
            markers,
            unsupported,
            warnings,
        }
    }
}

impl lottier_dotlottie {
    /// Reads `bytes` as an archive, keeping a copy.
    fn read(bytes: &[u8], options: &LoadOptions) -> Result<Self, Error> {
        let archive = facade::DotLottie::read(bytes, options)?;
        let ids = archive
            .manifest()
            .animations
            .iter()
            .map(|a| c_string(&a.id))
            .collect();
        let initial = c_string(archive.initial_id());
        Ok(Self {
            bytes: bytes.to_vec(),
            options: *options,
            ids,
            initial,
        })
    }

    /// Animation `id`; `Ok(None)` when the archive has none by that name.
    fn load(&self, id: &str) -> Result<Option<Composition>, Error> {
        let archive = facade::DotLottie::read(&self.bytes, &self.options)?;
        if !archive.manifest().animations.iter().any(|a| a.id == id) {
            return Ok(None);
        }
        Composition::from_dotlottie(&archive, id).map(Some)
    }
}

/// Every function called as C calls it (planning.md M8.3).
#[cfg(test)]
mod capi_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn text(e: &lottier_error) -> String {
        let bytes: Vec<u8> = e
            .message
            .iter()
            .take_while(|&&c| c != 0)
            .map(|&c| c as u8)
            .collect();
        String::from_utf8(bytes).unwrap_or_default()
    }

    #[test]
    fn messages_are_cut_at_a_character_and_terminated() {
        let e = lottier_error::new(lottier_status::LOTTIER_FORMAT_ERROR, "short", Some(3));
        assert_eq!(
            (text(&e).as_str(), e.has_offset, e.offset),
            ("short", true, 3)
        );
        // 255 two-byte characters fill 510 bytes; one more would not leave room for the NUL.
        let long = "é".repeat(300);
        let e = lottier_error::new(lottier_status::LOTTIER_FORMAT_ERROR, &long, None);
        assert_eq!(text(&e), "é".repeat(255));
        assert_eq!(e.message.last(), Some(&0));
        assert!(!e.has_offset);
        let e = lottier_error::new(lottier_status::LOTTIER_FORMAT_ERROR, "a\0b", None);
        assert_eq!(text(&e), "a?b");
    }

    #[test]
    fn strings_stop_at_a_nul() {
        assert_eq!(c_string("ab\0cd").to_str(), Ok("ab"));
        assert_eq!(c_string("").to_str(), Ok(""));
    }
}
