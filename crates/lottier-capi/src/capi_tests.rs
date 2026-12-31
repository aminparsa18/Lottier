//! Every function of the C API, called as C would call it: through raw pointers, with NULL and
//! bad arguments (planning.md M8.3). Rendered pixels are compared with the Rust facade's. Unit
//! tests, since the crate has no `rlib` for integration tests (Cargo.toml).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    unsafe_code
)]
// Every call here is to an `unsafe extern "C"` function, each with valid arguments or the NULL and
// bad ones it must refuse; the SAFETY comment would be the same everywhere.
#![allow(clippy::undocumented_unsafe_blocks)]

use std::ffi::{CStr, CString, c_char, c_void};
use std::mem::MaybeUninit;
use std::path::PathBuf;
use std::ptr;

use crate::*;
use lottier_status::*;

fn fixture(name: &str) -> Vec<u8> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures");
    std::fs::read(dir.join(name)).unwrap()
}

fn text(p: *const c_char) -> String {
    assert!(!p.is_null());
    unsafe { CStr::from_ptr(p) }.to_str().unwrap().to_owned()
}

fn message(e: &lottier_error) -> String {
    text(e.message.as_ptr())
}

/// Loads `bytes`; panics with the message on failure.
fn load(bytes: &[u8]) -> *mut lottier_composition {
    let mut out = ptr::null_mut();
    let mut err = MaybeUninit::<lottier_error>::uninit();
    let s = unsafe {
        lottier_composition_load(
            bytes.as_ptr(),
            bytes.len(),
            ptr::null(),
            ptr::null(),
            &mut out,
            err.as_mut_ptr(),
        )
    };
    if s != LOTTIER_OK {
        panic!("{}", message(unsafe { err.assume_init_ref() }));
    }
    assert!(!out.is_null());
    out
}

/// Loads `bytes`, expecting `want`; returns the error the call wrote, into memory that held
/// garbage before.
fn load_fails(
    bytes: *const u8,
    len: usize,
    options: *const lottier_load_options,
    want: lottier_status,
) -> lottier_error {
    let mut out = ptr::dangling_mut::<lottier_composition>();
    let mut err = MaybeUninit::<lottier_error>::uninit();
    // Garbage, as uninitialized C memory may hold (a valid bit pattern for Miri).
    unsafe {
        ptr::write_bytes(
            err.as_mut_ptr().cast::<u8>(),
            0x5a,
            size_of::<lottier_error>(),
        )
    };
    let s = unsafe {
        lottier_composition_load(bytes, len, options, ptr::null(), &mut out, err.as_mut_ptr())
    };
    assert_eq!(s, want);
    assert!(out.is_null(), "out is NULL on failure");
    let err = unsafe { err.assume_init() };
    assert_eq!(err.status, want);
    err
}

/// Renders `frame` at `w` x `h` through the C API.
fn render_c(p: *mut lottier_player, frame: f32, w: u32, h: u32) -> (Vec<u8>, lottier_rect) {
    let mut px = vec![0u8; (w * h * 4) as usize];
    let mut dirty = lottier_rect::default();
    let s = unsafe {
        lottier_player_render(
            p,
            frame,
            px.as_mut_ptr(),
            w,
            h,
            w as usize * 4,
            LOTTIER_PIXEL_FORMAT_RGBA8_PREMUL,
            &mut dirty,
            ptr::null_mut(),
        )
    };
    assert_eq!(s, LOTTIER_OK);
    (px, dirty)
}

/// The same frame through the Rust facade.
fn render_rust(comp: &facade::Composition, frame: f32, w: u32, h: u32) -> Vec<u8> {
    let mut px = vec![0u8; (w * h * 4) as usize];
    let mut player = facade::Player::new(comp.clone());
    let mut s = facade::Surface::new(
        &mut px,
        w,
        h,
        w as usize * 4,
        facade::PixelFormat::Rgba8Premul,
    )
    .unwrap();
    player.render(frame, &mut s).unwrap();
    px
}

#[test]
fn version() {
    assert_eq!(text(lottier_version()), env!("CARGO_PKG_VERSION"));
}

/// Every limit reads back its `LoadOptions` default, and each constant sets its own field.
#[test]
fn options_cover_every_limit() {
    let d = facade::LoadOptions::default();
    let defaults: [u64; 19] = [
        d.max_input_bytes as u64,
        d.max_decompressed_bytes as u64,
        d.max_archive_entries as u64,
        d.max_image_pixels as u64,
        d.max_layers as u64,
        d.max_shapes as u64,
        d.max_keyframes as u64,
        d.max_path_points as u64,
        d.max_masks as u64,
        d.max_effects as u64,
        d.max_precomp_depth as u64,
        d.max_precomp_instances as u64,
        d.max_nesting_depth as u64,
        u64::from(d.max_canvas_size),
        u64::from(d.max_repeater_copies),
        d.max_dash_segments as u64,
        d.max_gradient_stops as u64,
        u64::from(d.max_polystar_points),
        d.max_dashes as u64,
    ];
    let o = lottier_load_options_new();
    for (limit, &want) in defaults.iter().enumerate() {
        let mut v = 0;
        assert_eq!(
            unsafe { lottier_load_options_get(o, limit as u32, &mut v) },
            LOTTIER_OK
        );
        assert_eq!(v, want, "limit {limit}");
        assert_eq!(
            unsafe { lottier_load_options_set(o, limit as u32, 1000 + limit as u64) },
            LOTTIER_OK
        );
    }
    for limit in 0..19 {
        let mut v = 0;
        unsafe { lottier_load_options_get(o, limit, &mut v) };
        assert_eq!(v, 1000 + u64::from(limit), "each limit is its own field");
    }
    // Unknown limits, values past a 32-bit limit, NULL.
    assert_eq!(
        unsafe { lottier_load_options_set(o, 19, 1) },
        LOTTIER_INVALID_ARGUMENT
    );
    assert_eq!(
        unsafe { lottier_load_options_set(o, LOTTIER_LIMIT_CANVAS_SIZE, 1 << 32) },
        LOTTIER_INVALID_ARGUMENT
    );
    let mut v = 7;
    assert_eq!(
        unsafe { lottier_load_options_get(o, 19, &mut v) },
        LOTTIER_INVALID_ARGUMENT
    );
    assert_eq!(v, 7);
    assert_eq!(
        unsafe { lottier_load_options_get(o, 0, ptr::null_mut()) },
        LOTTIER_NULL_ARGUMENT
    );
    assert_eq!(
        unsafe { lottier_load_options_set(ptr::null_mut(), 0, 1) },
        LOTTIER_NULL_ARGUMENT
    );
    assert_eq!(
        unsafe { lottier_load_options_get(ptr::null(), 0, &mut v) },
        LOTTIER_NULL_ARGUMENT
    );
    unsafe { lottier_load_options_free(o) };
    unsafe { lottier_load_options_free(ptr::null_mut()) };
}

/// A composition's properties, markers, unsupported features and warnings, as the facade
/// reports them.
#[test]
fn composition_properties() {
    let bytes = fixture("markers.json");
    let c = load(&bytes);
    let rust = facade::Composition::from_slice(&bytes).unwrap();
    unsafe {
        assert_eq!(lottier_composition_width(c), rust.width());
        assert_eq!(lottier_composition_height(c), rust.height());
        assert_eq!(lottier_composition_frame_rate(c), rust.frame_rate());
        assert_eq!(lottier_composition_in_point(c), rust.in_point());
        assert_eq!(lottier_composition_out_point(c), rust.out_point());
        assert_eq!(lottier_composition_frame_count(c), rust.frame_count());
        assert_eq!(lottier_composition_marker_count(c), 2);
        let mut m = MaybeUninit::<lottier_marker>::uninit();
        assert!(lottier_composition_marker(c, 1, m.as_mut_ptr()));
        let m = m.assume_init();
        assert_eq!(
            (text(m.name).as_str(), m.start, m.duration),
            ("loop", 30.0, 30.0)
        );
        let mut m = MaybeUninit::<lottier_marker>::uninit();
        assert!(!lottier_composition_marker(c, 2, m.as_mut_ptr()));
        assert!(!lottier_composition_marker(c, 0, ptr::null_mut()));
        lottier_composition_free(c);
    }

    let bytes = fixture("layer-text.json");
    let c = load(&bytes);
    let rust = facade::Composition::from_slice(&bytes).unwrap();
    let want: Vec<&str> = rust
        .feature_report()
        .unsupported()
        .map(|f| f.name())
        .collect();
    assert!(!want.is_empty());
    unsafe {
        let n = lottier_composition_unsupported_count(c);
        let got: Vec<String> = (0..n)
            .map(|i| text(lottier_composition_unsupported(c, i)))
            .collect();
        assert_eq!(got, want);
        assert!(lottier_composition_unsupported(c, n).is_null());
        lottier_composition_free(c);
    }

    // External images with no resolver: a warning.
    let bytes = fixture("layer-image-external.json");
    let c = load(&bytes);
    let rust = facade::Composition::from_slice(&bytes).unwrap();
    let want: Vec<String> = rust
        .feature_report()
        .warnings
        .iter()
        .map(|w| w.to_string())
        .collect();
    assert!(!want.is_empty());
    unsafe {
        let n = lottier_composition_warning_count(c);
        let got: Vec<String> = (0..n)
            .map(|i| text(lottier_composition_warning(c, i)))
            .collect();
        assert_eq!(got, want);
        assert!(lottier_composition_warning(c, n).is_null());
        lottier_composition_free(c);
    }

    // A NULL composition.
    unsafe {
        let n = ptr::null();
        assert_eq!(lottier_composition_width(n), 0);
        assert_eq!(lottier_composition_height(n), 0);
        assert_eq!(lottier_composition_frame_rate(n), 0.0);
        assert_eq!(lottier_composition_in_point(n), 0.0);
        assert_eq!(lottier_composition_out_point(n), 0.0);
        assert_eq!(lottier_composition_frame_count(n), 0.0);
        assert_eq!(lottier_composition_marker_count(n), 0);
        assert_eq!(lottier_composition_unsupported_count(n), 0);
        assert_eq!(lottier_composition_warning_count(n), 0);
        assert!(lottier_composition_unsupported(n, 0).is_null());
        assert!(lottier_composition_warning(n, 0).is_null());
        let mut m = MaybeUninit::<lottier_marker>::uninit();
        assert!(!lottier_composition_marker(n, 0, m.as_mut_ptr()));
        lottier_composition_free(ptr::null_mut());
    }
}

/// Load errors: status, offset and message as the facade gives them; NULL arguments.
#[test]
fn load_errors() {
    let bad = br#"{"v":"5.7.4","fr":30,"ip":0,"op":60,"w":64,"h":64,"layers":[}"#;
    let err = load_fails(bad.as_ptr(), bad.len(), ptr::null(), LOTTIER_FORMAT_ERROR);
    let rust = facade::Composition::from_slice(bad).unwrap_err();
    assert_eq!(message(&err), rust.to_string());
    let facade::Error::Format(f) = &rust else {
        panic!()
    };
    assert!(err.has_offset);
    assert_eq!(Some(err.offset as usize), f.offset());

    // A limit set through the options.
    let json = fixture("scene-basic.json");
    let o = lottier_load_options_new();
    unsafe { lottier_load_options_set(o, LOTTIER_LIMIT_LAYERS, 0) };
    let err = load_fails(json.as_ptr(), json.len(), o, LOTTIER_FORMAT_ERROR);
    assert!(message(&err).contains("layers"), "{}", message(&err));
    unsafe { lottier_load_options_free(o) };

    // Empty input is a format error; NULL data is one only with a length.
    load_fails(ptr::null(), 0, ptr::null(), LOTTIER_FORMAT_ERROR);
    load_fails(ptr::null(), 10, ptr::null(), LOTTIER_NULL_ARGUMENT);
    // NULL `out`, with and without an error to write.
    let mut err = MaybeUninit::<lottier_error>::uninit();
    let s = unsafe {
        lottier_composition_load(
            json.as_ptr(),
            json.len(),
            ptr::null(),
            ptr::null(),
            ptr::null_mut(),
            err.as_mut_ptr(),
        )
    };
    assert_eq!(s, LOTTIER_NULL_ARGUMENT);
    assert_eq!(unsafe { err.assume_init() }.status, LOTTIER_NULL_ARGUMENT);
    let mut out = ptr::null_mut();
    let s = unsafe {
        lottier_composition_load(
            bad.as_ptr(),
            bad.len(),
            ptr::null(),
            ptr::null(),
            &mut out,
            ptr::null_mut(),
        )
    };
    assert_eq!(s, LOTTIER_FORMAT_ERROR);
}

/// Frames rendered through the C API equal the facade's, with the same dirty rectangles; the
/// player outlives its composition; bad buffers are refused.
#[test]
fn render() {
    let bytes = fixture("scene-anim-shapes.json");
    let rust = facade::Composition::from_slice(&bytes).unwrap();
    let c = load(&bytes);
    let p = unsafe { lottier_player_new(c) };
    assert!(!p.is_null());
    unsafe { lottier_composition_free(c) };
    let (px, dirty) = render_c(p, 0.0, 64, 48);
    assert_eq!(px, render_rust(&rust, 0.0, 64, 48));
    assert_eq!(
        dirty,
        lottier_rect {
            x: 0,
            y: 0,
            width: 64,
            height: 48
        }
    );
    let (px, dirty) = render_c(p, 10.0, 64, 48);
    assert_eq!(px, render_rust(&rust, 10.0, 64, 48));
    let mut player = facade::Player::new(rust.clone());
    let mut buf = vec![0u8; 64 * 48 * 4];
    let mut s =
        facade::Surface::new(&mut buf, 64, 48, 256, facade::PixelFormat::Rgba8Premul).unwrap();
    player.render(0.0, &mut s).unwrap();
    let r = player.render(10.0, &mut s).unwrap();
    assert_eq!(
        (dirty.x, dirty.y, dirty.width, dirty.height),
        (r.x, r.y, r.width, r.height)
    );

    // BGRA is RGBA with red and blue swapped.
    let mut bgra = vec![0u8; 64 * 48 * 4];
    let s = unsafe {
        lottier_player_render(
            p,
            10.0,
            bgra.as_mut_ptr(),
            64,
            48,
            256,
            LOTTIER_PIXEL_FORMAT_BGRA8_PREMUL,
            ptr::null_mut(),
            ptr::null_mut(),
        )
    };
    assert_eq!(s, LOTTIER_OK);
    for (a, b) in px.chunks(4).zip(bgra.chunks(4)) {
        assert_eq!([a[2], a[1], a[0], a[3]], b);
    }

    // Refusals: each writes its status, and the buffer is left alone.
    let mut buf = vec![7u8; 64 * 48 * 4];
    let cases: [(u32, u32, usize, u32, bool, lottier_status); 5] = [
        (64, 48, 256, 9, false, LOTTIER_INVALID_ARGUMENT),
        (64, 48, 100, 0, false, LOTTIER_SURFACE_ERROR),
        (64, 48, 256, 0, true, LOTTIER_NULL_ARGUMENT),
        (
            64,
            u32::MAX,
            usize::MAX / 2,
            0,
            false,
            LOTTIER_INVALID_ARGUMENT,
        ),
        (
            64,
            3,
            isize::MAX as usize,
            0,
            false,
            LOTTIER_INVALID_ARGUMENT,
        ),
    ];
    for (w, h, stride, format, null, want) in cases {
        let pixels = if null {
            ptr::null_mut()
        } else {
            buf.as_mut_ptr()
        };
        let mut err = MaybeUninit::<lottier_error>::uninit();
        let s = unsafe {
            lottier_player_render(
                p,
                0.0,
                pixels,
                w,
                h,
                stride,
                format,
                ptr::null_mut(),
                err.as_mut_ptr(),
            )
        };
        assert_eq!(s, want, "{w}x{h} stride {stride} format {format}");
        let err = unsafe { err.assume_init() };
        assert_eq!(err.status, want);
        assert!(!message(&err).is_empty());
    }
    assert!(buf.iter().all(|&b| b == 7));
    let s = unsafe {
        lottier_player_render(
            ptr::null_mut(),
            0.0,
            buf.as_mut_ptr(),
            64,
            48,
            256,
            0,
            ptr::null_mut(),
            ptr::null_mut(),
        )
    };
    assert_eq!(s, LOTTIER_NULL_ARGUMENT);
    assert!(unsafe { lottier_player_new(ptr::null()) }.is_null());
    unsafe { lottier_player_free(p) };
    unsafe { lottier_player_free(ptr::null_mut()) };
}

/// What the image callback was asked and gave back.
#[derive(Default)]
struct Images {
    asked: Vec<(String, String)>,
    released: Vec<(usize, usize)>,
    file: Vec<u8>,
    give: bool,
}

unsafe extern "C" fn resolve(
    user: *mut c_void,
    dir: *const c_char,
    name: *const c_char,
    data: *mut *const u8,
    len: *mut usize,
) -> bool {
    let me = unsafe { &mut *user.cast::<Images>() };
    me.asked.push((text(dir), text(name)));
    if me.give {
        unsafe {
            *data = me.file.as_ptr();
            *len = me.file.len();
        }
    }
    me.give
}

unsafe extern "C" fn release(user: *mut c_void, data: *const u8, len: usize) {
    let me = unsafe { &mut *user.cast::<Images>() };
    me.released.push((data as usize, len));
}

/// External images come from the callback, which is told the asset's `u` and `p` and gets its
/// bytes back through `release`; refusing leaves the image out, as the facade does.
#[test]
fn external_images() {
    let json = fixture("layer-image-external.json");
    let png = fixture("images/checker.png");
    for give in [true, false] {
        let mut images = Images {
            file: png.clone(),
            give,
            ..Images::default()
        };
        let r = lottier_image_resolver {
            user: (&raw mut images).cast(),
            resolve: Some(resolve),
            release: Some(release),
        };
        let mut c = ptr::null_mut();
        let s = unsafe {
            lottier_composition_load(
                json.as_ptr(),
                json.len(),
                ptr::null(),
                &r,
                &mut c,
                ptr::null_mut(),
            )
        };
        assert_eq!(s, LOTTIER_OK);
        assert_eq!(
            images.asked,
            [("images/".to_owned(), "img_0.png".to_owned())]
        );
        let want: &[(usize, usize)] = if give {
            &[(images.file.as_ptr() as usize, png.len())]
        } else {
            &[]
        };
        assert_eq!(
            images.released, want,
            "released once, after copying, only what was given"
        );
        let rust =
            facade::Composition::from_slice_with_images(&json, &Default::default(), |_, _| {
                give.then(|| png.clone())
            })
            .unwrap();
        let p = unsafe { lottier_player_new(c) };
        assert_eq!(render_c(p, 0.0, 50, 50).0, render_rust(&rust, 0.0, 50, 50));
        assert_eq!(
            unsafe { lottier_composition_warning_count(c) },
            rust.feature_report().warnings.len()
        );
        unsafe {
            lottier_player_free(p);
            lottier_composition_free(c);
        }
    }
    // A resolver without functions is no resolver.
    let r = lottier_image_resolver {
        user: ptr::null_mut(),
        resolve: None,
        release: None,
    };
    let mut c = ptr::null_mut();
    let s = unsafe {
        lottier_composition_load(
            json.as_ptr(),
            json.len(),
            ptr::null(),
            &r,
            &mut c,
            ptr::null_mut(),
        )
    };
    assert_eq!(s, LOTTIER_OK);
    unsafe { lottier_composition_free(c) };
}

/// A dotLottie archive: its ids, its initial animation, each animation as the facade renders it.
#[test]
fn dotlottie() {
    let bytes = fixture("containers/v1.lottie");
    let mut d = ptr::null_mut();
    let s = unsafe {
        lottier_dotlottie_read(
            bytes.as_ptr(),
            bytes.len(),
            ptr::null(),
            &mut d,
            ptr::null_mut(),
        )
    };
    assert_eq!(s, LOTTIER_OK);
    let archive = facade::DotLottie::read(&bytes, &Default::default()).unwrap();
    unsafe {
        assert_eq!(lottier_dotlottie_animation_count(d), 2);
        assert_eq!(text(lottier_dotlottie_animation_id(d, 0)), "basic");
        assert_eq!(text(lottier_dotlottie_animation_id(d, 1)), "photo");
        assert!(lottier_dotlottie_animation_id(d, 2).is_null());
        assert_eq!(text(lottier_dotlottie_initial_id(d)), "photo");
    }
    for id in ["basic", "photo"] {
        let cid = CString::new(id).unwrap();
        let mut c = ptr::null_mut();
        assert_eq!(
            unsafe { lottier_dotlottie_load(d, cid.as_ptr(), &mut c, ptr::null_mut()) },
            LOTTIER_OK
        );
        let rust = facade::Composition::from_dotlottie(&archive, id).unwrap();
        let p = unsafe { lottier_player_new(c) };
        assert_eq!(
            render_c(p, 5.0, 40, 40).0,
            render_rust(&rust, 5.0, 40, 40),
            "{id}"
        );
        unsafe {
            lottier_player_free(p);
            lottier_composition_free(c);
        }
    }
    // The archive through `lottier_composition_load`: its initial animation.
    let c = load(&bytes);
    let rust = archive.initial().unwrap();
    assert_eq!(unsafe { lottier_composition_width(c) }, rust.width);
    unsafe { lottier_composition_free(c) };

    // Refusals.
    let mut c = ptr::dangling_mut::<lottier_composition>();
    let mut err = MaybeUninit::<lottier_error>::uninit();
    let s = unsafe { lottier_dotlottie_load(d, c"none".as_ptr(), &mut c, err.as_mut_ptr()) };
    assert_eq!(s, LOTTIER_NOT_FOUND);
    assert!(c.is_null());
    assert!(message(unsafe { err.assume_init_ref() }).contains("none"));
    let s = unsafe { lottier_dotlottie_load(d, c"\xff".as_ptr(), &mut c, ptr::null_mut()) };
    assert_eq!(s, LOTTIER_INVALID_ARGUMENT);
    let s = unsafe { lottier_dotlottie_load(d, ptr::null(), &mut c, ptr::null_mut()) };
    assert_eq!(s, LOTTIER_NULL_ARGUMENT);
    let s =
        unsafe { lottier_dotlottie_load(ptr::null(), c"basic".as_ptr(), &mut c, ptr::null_mut()) };
    assert_eq!(s, LOTTIER_NULL_ARGUMENT);
    let s =
        unsafe { lottier_dotlottie_load(d, c"basic".as_ptr(), ptr::null_mut(), ptr::null_mut()) };
    assert_eq!(s, LOTTIER_NULL_ARGUMENT);
    unsafe { lottier_dotlottie_free(d) };

    // A damaged archive, NULL arguments.
    let cut = &bytes[..bytes.len() - 30];
    let mut d = ptr::dangling_mut::<lottier_dotlottie>();
    let mut err = MaybeUninit::<lottier_error>::uninit();
    let s = unsafe {
        lottier_dotlottie_read(
            cut.as_ptr(),
            cut.len(),
            ptr::null(),
            &mut d,
            err.as_mut_ptr(),
        )
    };
    assert_eq!(s, LOTTIER_FORMAT_ERROR);
    assert!(d.is_null());
    assert!(unsafe { err.assume_init() }.has_offset);
    let s = unsafe { lottier_dotlottie_read(ptr::null(), 5, ptr::null(), &mut d, ptr::null_mut()) };
    assert_eq!(s, LOTTIER_NULL_ARGUMENT);
    let s = unsafe {
        lottier_dotlottie_read(
            bytes.as_ptr(),
            bytes.len(),
            ptr::null(),
            ptr::null_mut(),
            ptr::null_mut(),
        )
    };
    assert_eq!(s, LOTTIER_NULL_ARGUMENT);
    unsafe {
        assert_eq!(lottier_dotlottie_animation_count(ptr::null()), 0);
        assert!(lottier_dotlottie_animation_id(ptr::null(), 0).is_null());
        assert!(lottier_dotlottie_initial_id(ptr::null()).is_null());
        lottier_dotlottie_free(ptr::null_mut());
    }
}
