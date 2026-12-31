//! The exported functions: the only code in Lottier outside `lottier-raster`'s SIMD module that
//! may use `unsafe` (planning.md D51). Each turns the caller's pointers into references under
//! the contract its `# Safety` section states, then calls safe code in `lib.rs` or the facade.

#![allow(unsafe_code)]

use std::ffi::{CStr, c_char};
use std::ptr;

use facade::{Composition, LoadOptions, Player, Surface};

use crate::{
    get_limit, lottier_composition, lottier_dotlottie, lottier_error, lottier_image_resolver,
    lottier_limit, lottier_load_options, lottier_marker, lottier_pixel_format, lottier_player,
    lottier_rect, lottier_status, pixel_format, set_limit,
};

use lottier_status::{
    LOTTIER_INVALID_ARGUMENT, LOTTIER_NOT_FOUND, LOTTIER_NULL_ARGUMENT, LOTTIER_OK,
    LOTTIER_SURFACE_ERROR,
};

/// Writes `e` to `error` when it is not NULL, and returns its status.
///
/// # Safety
/// `error` is NULL or valid for writing one `lottier_error` (which may be uninitialized).
unsafe fn fail(error: *mut lottier_error, e: lottier_error) -> lottier_status {
    if !error.is_null() {
        // SAFETY: the caller's contract; `write` does not read the old value.
        unsafe { error.write(e) };
    }
    e.status
}

/// Fails with `status` and a fixed message.
///
/// # Safety
/// As [`fail`].
unsafe fn fail_with(
    error: *mut lottier_error,
    status: lottier_status,
    msg: &str,
) -> lottier_status {
    // SAFETY: passed on.
    unsafe { fail(error, lottier_error::new(status, msg, None)) }
}

/// `len` bytes at `data`; an empty slice for `len == 0` whatever `data` is, `None` for NULL
/// data of a positive length or a length past `isize::MAX`.
///
/// # Safety
/// For `len > 0`, `data` is NULL or valid for reading `len` bytes for `'a`.
unsafe fn bytes<'a>(data: *const u8, len: usize) -> Option<&'a [u8]> {
    if len == 0 {
        return Some(&[]);
    }
    if data.is_null() || isize::try_from(len).is_err() {
        return None;
    }
    // SAFETY: non-NULL, `len` readable bytes (the caller's contract), within `isize::MAX`.
    Some(unsafe { std::slice::from_raw_parts(data, len) })
}

/// The options behind `options`, or the defaults for NULL.
///
/// # Safety
/// `options` is NULL or a live `lottier_load_options`.
unsafe fn options_or_default(options: *const lottier_load_options) -> LoadOptions {
    // SAFETY: the caller's contract.
    unsafe { options.as_ref() }.map_or_else(LoadOptions::default, |o| o.options)
}

/// Boxes `value` and writes the pointer to `out`.
///
/// # Safety
/// `out` is valid for writing one pointer.
unsafe fn give<T>(out: *mut *mut T, value: T) {
    // SAFETY: the caller's contract.
    unsafe { out.write(Box::into_raw(Box::new(value))) };
}

/// Drops a handle made by [`give`]; NULL does nothing.
///
/// # Safety
/// `p` is NULL or came from `give` and is not used again.
unsafe fn take<T>(p: *mut T) {
    if !p.is_null() {
        // SAFETY: made by `Box::into_raw` and given back once (the caller's contract).
        drop(unsafe { Box::from_raw(p) });
    }
}

/// A string owned by a handle, or NULL past the end of its list.
fn string_at(list: &[std::ffi::CString], index: usize) -> *const c_char {
    list.get(index).map_or(ptr::null(), |s| s.as_ptr())
}

/// The library's version, such as `"0.1.0"`; a static string.
#[unsafe(no_mangle)]
pub extern "C" fn lottier_version() -> *const c_char {
    concat!(env!("CARGO_PKG_VERSION"), "\0").as_ptr().cast()
}

/// Load options with the default limits. Free with `lottier_load_options_free`.
#[unsafe(no_mangle)]
pub extern "C" fn lottier_load_options_new() -> *mut lottier_load_options {
    Box::into_raw(Box::default())
}

/// Frees load options; NULL does nothing.
///
/// # Safety
/// `options` is NULL or from `lottier_load_options_new`, and not used afterwards.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lottier_load_options_free(options: *mut lottier_load_options) {
    // SAFETY: the caller's contract.
    unsafe { take(options) }
}

/// Sets a limit (a `LOTTIER_LIMIT_` value). `LOTTIER_INVALID_ARGUMENT` for an unknown limit
/// or a value larger than the limit can hold.
///
/// # Safety
/// `options` is NULL or a live `lottier_load_options`, not used by another thread meanwhile.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lottier_load_options_set(
    options: *mut lottier_load_options,
    limit: lottier_limit,
    value: u64,
) -> lottier_status {
    // SAFETY: the caller's contract.
    let Some(o) = (unsafe { options.as_mut() }) else {
        return LOTTIER_NULL_ARGUMENT;
    };
    if set_limit(&mut o.options, limit, value) {
        LOTTIER_OK
    } else {
        LOTTIER_INVALID_ARGUMENT
    }
}

/// Reads a limit into `*value`. `LOTTIER_INVALID_ARGUMENT` for an unknown limit.
///
/// # Safety
/// `options` is NULL or a live `lottier_load_options`; `value` is NULL or valid for writing a
/// `uint64_t`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lottier_load_options_get(
    options: *const lottier_load_options,
    limit: lottier_limit,
    value: *mut u64,
) -> lottier_status {
    // SAFETY: the caller's contract.
    let Some(o) = (unsafe { options.as_ref() }) else {
        return LOTTIER_NULL_ARGUMENT;
    };
    if value.is_null() {
        return LOTTIER_NULL_ARGUMENT;
    }
    match get_limit(&o.options, limit) {
        Some(v) => {
            // SAFETY: non-NULL and writable (the caller's contract).
            unsafe { value.write(v) };
            LOTTIER_OK
        }
        None => LOTTIER_INVALID_ARGUMENT,
    }
}

/// Loads a Lottie file from `len` bytes at `data`: JSON, a Telegram `.tgs` sticker, or a
/// dotLottie archive's initial animation, told apart by their first bytes. `options` NULL means
/// the default limits; `images` NULL leaves external images out. On success `*out` is a new
/// composition (free it with `lottier_composition_free`); on failure it is NULL and `error`,
/// if not NULL, says why.
///
/// # Safety
/// `data` is valid for reading `len` bytes (or `len` is 0); `options` is NULL or a live
/// `lottier_load_options`; `images` is NULL or points to a `lottier_image_resolver` whose
/// functions follow its contract; `out` is valid for writing a pointer; `error` is NULL or
/// valid for writing a `lottier_error`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lottier_composition_load(
    data: *const u8,
    len: usize,
    options: *const lottier_load_options,
    images: *const lottier_image_resolver,
    out: *mut *mut lottier_composition,
    error: *mut lottier_error,
) -> lottier_status {
    if out.is_null() {
        // SAFETY: the caller's contract.
        return unsafe { fail_with(error, LOTTIER_NULL_ARGUMENT, "`out` is NULL") };
    }
    // SAFETY: `out` is writable (the caller's contract).
    unsafe { out.write(ptr::null_mut()) };
    // SAFETY: the caller's contract.
    let Some(input) = (unsafe { bytes(data, len) }) else {
        // SAFETY: as above.
        return unsafe { fail_with(error, LOTTIER_NULL_ARGUMENT, "`data` is NULL") };
    };
    // SAFETY: the caller's contract.
    let options = unsafe { options_or_default(options) };
    // SAFETY: the caller's contract; the resolver is copied, its pointers kept as given.
    let resolver = unsafe { images.as_ref() }.copied();
    let loaded = match resolver {
        None => Composition::from_slice_with(input, &options),
        Some(r) => Composition::from_slice_with_images(input, &options, |dir, name| {
            // SAFETY: the resolver's contract, which the caller vouched for.
            unsafe { resolve(&r, dir, name) }
        }),
    };
    match loaded {
        Ok(comp) => {
            // SAFETY: as above.
            unsafe { give(out, lottier_composition::new(comp)) };
            LOTTIER_OK
        }
        // SAFETY: as above.
        Err(e) => unsafe { fail(error, lottier_error::from_facade(&e)) },
    }
}

/// Asks `r` for image `dir`/`name` and copies what it gives.
///
/// # Safety
/// `r`'s functions follow `lottier_resolve_fn`'s contract.
unsafe fn resolve(r: &lottier_image_resolver, dir: &str, name: &str) -> Option<Vec<u8>> {
    let f = r.resolve?;
    let (dir, name) = (crate::c_string(dir), crate::c_string(name));
    let mut data: *const u8 = ptr::null();
    let mut len = 0_usize;
    // SAFETY: the resolver's contract; the strings live until it returns.
    let given = unsafe { f(r.user, dir.as_ptr(), name.as_ptr(), &mut data, &mut len) };
    if !given {
        return None;
    }
    // SAFETY: `resolve` promised `len` readable bytes at `data`.
    let copy = unsafe { bytes(data, len) }.map(<[u8]>::to_vec);
    if let Some(release) = r.release {
        // SAFETY: the resolver's contract: given back once, after copying.
        unsafe { release(r.user, data, len) };
    }
    copy
}

/// Frees a composition; NULL does nothing. Players made from it keep working.
///
/// # Safety
/// `comp` is NULL or from Lottier, and not used afterwards.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lottier_composition_free(comp: *mut lottier_composition) {
    // SAFETY: the caller's contract.
    unsafe { take(comp) }
}

/// The composition behind `comp`, `None` for NULL.
///
/// # Safety
/// `comp` is NULL or a live composition.
unsafe fn comp<'a>(comp: *const lottier_composition) -> Option<&'a lottier_composition> {
    // SAFETY: the caller's contract.
    unsafe { comp.as_ref() }
}

/// Width of the composition in its own units (pixels at 100%); 0 for NULL.
///
/// # Safety
/// `c` is NULL or a live composition.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lottier_composition_width(c: *const lottier_composition) -> u32 {
    // SAFETY: the caller's contract.
    unsafe { comp(c) }.map_or(0, |c| c.comp.width())
}

/// Height of the composition; 0 for NULL.
///
/// # Safety
/// `c` is NULL or a live composition.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lottier_composition_height(c: *const lottier_composition) -> u32 {
    // SAFETY: the caller's contract.
    unsafe { comp(c) }.map_or(0, |c| c.comp.height())
}

/// Frames per second; 0 for NULL.
///
/// # Safety
/// `c` is NULL or a live composition.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lottier_composition_frame_rate(c: *const lottier_composition) -> f32 {
    // SAFETY: the caller's contract.
    unsafe { comp(c) }.map_or(0.0, |c| c.comp.frame_rate())
}

/// The first frame (`ip`); 0 for NULL.
///
/// # Safety
/// `c` is NULL or a live composition.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lottier_composition_in_point(c: *const lottier_composition) -> f32 {
    // SAFETY: the caller's contract.
    unsafe { comp(c) }.map_or(0.0, |c| c.comp.in_point())
}

/// The frame where the animation ends (`op`); the last frame shown is before it. 0 for NULL.
///
/// # Safety
/// `c` is NULL or a live composition.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lottier_composition_out_point(c: *const lottier_composition) -> f32 {
    // SAFETY: the caller's contract.
    unsafe { comp(c) }.map_or(0.0, |c| c.comp.out_point())
}

/// Number of frames, out point minus in point; 0 for NULL.
///
/// # Safety
/// `c` is NULL or a live composition.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lottier_composition_frame_count(c: *const lottier_composition) -> f32 {
    // SAFETY: the caller's contract.
    unsafe { comp(c) }.map_or(0.0, |c| c.comp.frame_count())
}

/// Number of markers (named segments); 0 for NULL.
///
/// # Safety
/// `c` is NULL or a live composition.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lottier_composition_marker_count(c: *const lottier_composition) -> usize {
    // SAFETY: the caller's contract.
    unsafe { comp(c) }.map_or(0, |c| c.markers.len())
}

/// Writes marker `index` (in file order) to `*out`; false when there is none or an argument is
/// NULL. Its name lives as long as the composition.
///
/// # Safety
/// `c` is NULL or a live composition; `out` is NULL or valid for writing a `lottier_marker`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lottier_composition_marker(
    c: *const lottier_composition,
    index: usize,
    out: *mut lottier_marker,
) -> bool {
    // SAFETY: the caller's contract.
    let Some(c) = (unsafe { comp(c) }) else {
        return false;
    };
    let (Some(m), Some(name)) = (c.comp.markers().get(index), c.markers.get(index)) else {
        return false;
    };
    if out.is_null() {
        return false;
    }
    let marker = lottier_marker {
        name: name.as_ptr(),
        start: m.time,
        duration: m.duration,
    };
    // SAFETY: non-NULL and writable (the caller's contract).
    unsafe { out.write(marker) };
    true
}

/// Number of features the file uses that Lottier cannot render; 0 for NULL.
///
/// # Safety
/// `c` is NULL or a live composition.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lottier_composition_unsupported_count(
    c: *const lottier_composition,
) -> usize {
    // SAFETY: the caller's contract.
    unsafe { comp(c) }.map_or(0, |c| c.unsupported.len())
}

/// The name of unsupported feature `index`, such as `"text-layer"`; NULL past the end.
///
/// # Safety
/// `c` is NULL or a live composition.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lottier_composition_unsupported(
    c: *const lottier_composition,
    index: usize,
) -> *const c_char {
    // SAFETY: the caller's contract.
    unsafe { comp(c) }.map_or(ptr::null(), |c| string_at(&c.unsupported, index))
}

/// Number of warnings (recoverable problems in the file); 0 for NULL.
///
/// # Safety
/// `c` is NULL or a live composition.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lottier_composition_warning_count(c: *const lottier_composition) -> usize {
    // SAFETY: the caller's contract.
    unsafe { comp(c) }.map_or(0, |c| c.warnings.len())
}

/// Warning `index` in English, with the JSON path of its first occurrence; NULL past the end.
///
/// # Safety
/// `c` is NULL or a live composition.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lottier_composition_warning(
    c: *const lottier_composition,
    index: usize,
) -> *const c_char {
    // SAFETY: the caller's contract.
    unsafe { comp(c) }.map_or(ptr::null(), |c| string_at(&c.warnings, index))
}

/// Reads a dotLottie archive from `len` bytes at `data`, keeping a copy of them. On success
/// `*out` is a new handle (free it with `lottier_dotlottie_free`); on failure it is NULL and
/// `error`, if not NULL, says why.
///
/// # Safety
/// As `lottier_composition_load`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lottier_dotlottie_read(
    data: *const u8,
    len: usize,
    options: *const lottier_load_options,
    out: *mut *mut lottier_dotlottie,
    error: *mut lottier_error,
) -> lottier_status {
    if out.is_null() {
        // SAFETY: the caller's contract.
        return unsafe { fail_with(error, LOTTIER_NULL_ARGUMENT, "`out` is NULL") };
    }
    // SAFETY: `out` is writable (the caller's contract).
    unsafe { out.write(ptr::null_mut()) };
    // SAFETY: the caller's contract.
    let Some(input) = (unsafe { bytes(data, len) }) else {
        // SAFETY: as above.
        return unsafe { fail_with(error, LOTTIER_NULL_ARGUMENT, "`data` is NULL") };
    };
    // SAFETY: the caller's contract.
    let options = unsafe { options_or_default(options) };
    match lottier_dotlottie::read(input, &options) {
        Ok(d) => {
            // SAFETY: as above.
            unsafe { give(out, d) };
            LOTTIER_OK
        }
        // SAFETY: as above.
        Err(e) => unsafe { fail(error, lottier_error::from_facade(&e)) },
    }
}

/// Frees a dotLottie handle; NULL does nothing. Compositions loaded from it keep working.
///
/// # Safety
/// `d` is NULL or from Lottier, and not used afterwards.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lottier_dotlottie_free(d: *mut lottier_dotlottie) {
    // SAFETY: the caller's contract.
    unsafe { take(d) }
}

/// Number of animations in the archive's manifest; 0 for NULL.
///
/// # Safety
/// `d` is NULL or a live dotLottie handle.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lottier_dotlottie_animation_count(d: *const lottier_dotlottie) -> usize {
    // SAFETY: the caller's contract.
    unsafe { d.as_ref() }.map_or(0, |d| d.ids.len())
}

/// The id of animation `index`, in manifest order; NULL past the end.
///
/// # Safety
/// `d` is NULL or a live dotLottie handle.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lottier_dotlottie_animation_id(
    d: *const lottier_dotlottie,
    index: usize,
) -> *const c_char {
    // SAFETY: the caller's contract.
    unsafe { d.as_ref() }.map_or(ptr::null(), |d| string_at(&d.ids, index))
}

/// The id of the animation to show first (the manifest's choice, else the first); NULL for a
/// NULL handle.
///
/// # Safety
/// `d` is NULL or a live dotLottie handle.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lottier_dotlottie_initial_id(
    d: *const lottier_dotlottie,
) -> *const c_char {
    // SAFETY: the caller's contract.
    unsafe { d.as_ref() }.map_or(ptr::null(), |d| d.initial.as_ptr())
}

/// Loads animation `id` of the archive, with the limits it was read with. `LOTTIER_NOT_FOUND`
/// when the archive has no such animation.
///
/// # Safety
/// `d` is NULL or a live dotLottie handle; `id` is NULL or a NUL-terminated string; `out` and
/// `error` as for `lottier_composition_load`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lottier_dotlottie_load(
    d: *const lottier_dotlottie,
    id: *const c_char,
    out: *mut *mut lottier_composition,
    error: *mut lottier_error,
) -> lottier_status {
    if out.is_null() {
        // SAFETY: the caller's contract.
        return unsafe { fail_with(error, LOTTIER_NULL_ARGUMENT, "`out` is NULL") };
    }
    // SAFETY: `out` is writable (the caller's contract).
    unsafe { out.write(ptr::null_mut()) };
    // SAFETY: the caller's contract.
    let (Some(d), false) = (unsafe { d.as_ref() }, id.is_null()) else {
        // SAFETY: as above.
        return unsafe { fail_with(error, LOTTIER_NULL_ARGUMENT, "the archive or `id` is NULL") };
    };
    // SAFETY: non-NULL and NUL-terminated (the caller's contract).
    let Ok(id) = unsafe { CStr::from_ptr(id) }.to_str() else {
        // SAFETY: as above.
        return unsafe { fail_with(error, LOTTIER_INVALID_ARGUMENT, "`id` is not UTF-8") };
    };
    match d.load(id) {
        Ok(Some(comp)) => {
            // SAFETY: as above.
            unsafe { give(out, lottier_composition::new(comp)) };
            LOTTIER_OK
        }
        Ok(None) => {
            let msg = format!("animation `{id}` is not in the dotLottie archive");
            // SAFETY: as above.
            unsafe { fail_with(error, LOTTIER_NOT_FOUND, &msg) }
        }
        // SAFETY: as above.
        Err(e) => unsafe { fail(error, lottier_error::from_facade(&e)) },
    }
}

/// A player for `comp`, or NULL when `comp` is NULL. It holds its own reference: `comp` may be
/// freed first. Free it with `lottier_player_free`.
///
/// # Safety
/// `comp` is NULL or a live composition.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lottier_player_new(
    comp: *const lottier_composition,
) -> *mut lottier_player {
    // SAFETY: the caller's contract.
    match unsafe { comp.as_ref() } {
        Some(c) => Box::into_raw(Box::new(lottier_player {
            player: Player::new(c.comp.clone()),
        })),
        None => ptr::null_mut(),
    }
}

/// Frees a player; NULL does nothing.
///
/// # Safety
/// `player` is NULL or from Lottier, and not used afterwards.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lottier_player_free(player: *mut lottier_player) {
    // SAFETY: the caller's contract.
    unsafe { take(player) }
}

/// Renders `frame` (composition frames; fractions allowed) into the caller's pixels, replacing
/// them: `height` rows of `width` pixels, each row starting `stride` bytes after the one
/// before, in `format` (a `LOTTIER_PIXEL_FORMAT_` value). The composition is fitted to the
/// buffer, keeping its aspect ratio and centred; the margins are transparent.
///
/// `dirty`, if not NULL, receives the rectangle outside which every pixel is as this player's
/// previous frame left it (the whole buffer for a first frame, or after the size or format
/// changes), so a caller that keeps the last frame need update only that part. Once a player
/// has rendered a frame, rendering another allocates no memory.
///
/// # Safety
/// `player` is NULL or a live player used by no other thread meanwhile; `pixels` is valid for
/// reading and writing `stride * height` bytes, used by nothing else during the call; `dirty`
/// is NULL or valid for writing a `lottier_rect`; `error` is NULL or valid for writing a
/// `lottier_error`.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn lottier_player_render(
    player: *mut lottier_player,
    frame: f32,
    pixels: *mut u8,
    width: u32,
    height: u32,
    stride: usize,
    format: lottier_pixel_format,
    dirty: *mut lottier_rect,
    error: *mut lottier_error,
) -> lottier_status {
    // SAFETY: the caller's contract.
    let Some(p) = (unsafe { player.as_mut() }) else {
        // SAFETY: as above.
        return unsafe { fail_with(error, LOTTIER_NULL_ARGUMENT, "`player` is NULL") };
    };
    let Some(format) = pixel_format(format) else {
        // SAFETY: as above.
        return unsafe { fail_with(error, LOTTIER_INVALID_ARGUMENT, "unknown pixel format") };
    };
    let Some(len) = usize::try_from(height)
        .ok()
        .and_then(|h| stride.checked_mul(h))
    else {
        // SAFETY: as above.
        return unsafe {
            fail_with(
                error,
                LOTTIER_INVALID_ARGUMENT,
                "`stride * height` overflows",
            )
        };
    };
    if pixels.is_null() && len > 0 {
        // SAFETY: as above.
        return unsafe { fail_with(error, LOTTIER_NULL_ARGUMENT, "`pixels` is NULL") };
    }
    if isize::try_from(len).is_err() {
        // SAFETY: as above.
        return unsafe {
            fail_with(
                error,
                LOTTIER_INVALID_ARGUMENT,
                "`stride * height` is too large",
            )
        };
    }
    let buf: &mut [u8] = if len == 0 {
        &mut []
    } else {
        // SAFETY: non-NULL, `len` bytes readable and writable and not aliased during the call
        // (the caller's contract), within `isize::MAX`.
        unsafe { std::slice::from_raw_parts_mut(pixels, len) }
    };
    let mut surface = match Surface::new(buf, width, height, stride, format) {
        Ok(s) => s,
        Err(e) => {
            let e = lottier_error::new(LOTTIER_SURFACE_ERROR, &e.to_string(), None);
            // SAFETY: as above.
            return unsafe { fail(error, e) };
        }
    };
    match p.player.render(frame, &mut surface) {
        Ok(r) => {
            if !dirty.is_null() {
                let rect = lottier_rect {
                    x: r.x,
                    y: r.y,
                    width: r.width,
                    height: r.height,
                };
                // SAFETY: non-NULL and writable (the caller's contract).
                unsafe { dirty.write(rect) };
            }
            LOTTIER_OK
        }
        // SAFETY: as above.
        Err(e) => unsafe { fail(error, lottier_error::from_facade(&e)) },
    }
}
