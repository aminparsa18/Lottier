//! Shared checks for the fuzz targets.

mod container_gen;
mod lottie_gen;
pub use container_gen::container;
pub use lottie_gen::lottie;

use lottier_format::model::{AssetKind, Composition, LayerKind, ShapeKind};
use lottier_format::{Error, LoadOptions};

/// Limits small enough that the fuzzer explores them instead of spending time on huge inputs.
pub fn options() -> LoadOptions {
    let mut o = LoadOptions::default();
    o.max_layers = 2_000;
    o.max_shapes = 20_000;
    o.max_keyframes = 50_000;
    o.max_path_points = 100_000;
    o.max_decompressed_bytes = 4 << 20;
    o
}

/// The input is gzip (a `.tgs` file): offsets in its errors count decompressed JSON, except
/// container errors (planning.md M7.1).
fn is_container(data: &[u8]) -> bool {
    data.starts_with(&[0x1F, 0x8B]) || data.starts_with(b"PK\x03\x04")
}

/// Parses and, on success, checks that every index and range in the model is in bounds.
/// Returns the result, for more checks.
pub fn parse_and_check(data: &[u8]) -> Result<Composition, Error> {
    let result = lottier_format::parse(data, &options());
    match &result {
        Ok(c) => check(c),
        Err(e) => {
            // Errors must describe themselves; offsets must be inside the input.
            assert!(!e.to_string().is_empty());
            if let Some(at) = e.offset()
                && (!is_container(data) || matches!(e, Error::Container { .. }))
            {
                assert!(at <= data.len(), "offset {at} beyond input {}", data.len());
            }
            if let Error::LimitExceeded { max, limit, .. } = e {
                assert_eq!(*max, limit.max(&options()));
            }
        }
    }
    result
}

/// [`parse_and_check`] on a container, then every animation of a dotLottie archive read and
/// checked.
pub fn check_container(data: &[u8]) {
    let _ = parse_and_check(data);
    if let Ok(archive) = lottier_format::DotLottie::read(data, &options()) {
        assert!(!archive.manifest().animations.is_empty());
        for a in &archive.manifest().animations {
            if let Ok(c) = archive.composition(&a.id) {
                check(&c);
            }
        }
    }
}

/// [`parse_and_check`], plus the rules for error offsets (planning-parser.md, PD3): a syntax
/// error at the first byte where the input stops being valid JSON (found by an independent
/// grammar checker), any other error where the value its JSON path names starts. Also fails
/// if invalid JSON is accepted.
pub fn parse_and_check_offsets(data: &[u8]) {
    let result = parse_and_check(data);
    if is_container(data) {
        return;
    }
    if let Err(why) = lottier_format::__test_support::check_offsets(data, &result) {
        panic!("{why}");
    }
}

/// Surface size for [`render_and_check`]: small, and not square, so the viewport fit (D23)
/// leaves margins.
const RENDER_W: u32 = 40;
const RENDER_H: u32 = 32;

/// Limits for rendering: [`options`], with the render-time quantities (repeater copies,
/// precomposition instances, dashes, star points) lowered so one input renders in milliseconds.
pub fn render_options() -> LoadOptions {
    let mut o = options();
    o.max_precomp_instances = 5_000;
    o.max_repeater_copies = 500;
    o.max_polystar_points = 1_000;
    o.max_dashes = 5_000;
    o
}

/// Parses with [`render_options`] and renders a few frames: the in-point, the middle, 3/4 of the
/// way (D27's frames), a fraction before the in-point and one past the end, into a small
/// surface. Checks that every pixel is valid premultiplied colour (no channel above alpha) and
/// that rendering the first frame again, after the others, gives the same bytes: a player's
/// buffers carry nothing from one frame into the next.
pub fn render_and_check(data: &[u8]) {
    let Ok(comp) = lottier::Composition::from_slice_with(data, &render_options()) else {
        return;
    };
    render_composition(comp);
}

/// Renders a loaded composition and checks it as [`render_and_check`] does.
pub fn render_composition(comp: lottier::Composition) {
    let (ip, n) = (comp.in_point(), comp.frame_count());
    let frames = [ip, ip + n / 2.0, ip + n * 0.75, ip - 0.5, ip + n + 1.25];
    let mut player = lottier::Player::new(comp);
    let len = (RENDER_W * RENDER_H * 4) as usize;
    let mut first = vec![0u8; len];
    let mut pixels = vec![0u8; len];
    for (i, &frame) in frames.iter().enumerate() {
        let buf = if i == 0 { &mut first } else { &mut pixels };
        render(&mut player, frame, buf);
        check_premultiplied(buf, frame);
    }
    render(&mut player, frames[0], &mut pixels);
    assert!(
        first == pixels,
        "frame {} differs when rendered again",
        frames[0]
    );
}

fn render(player: &mut lottier::Player, frame: f32, buf: &mut [u8]) {
    let format = lottier::PixelFormat::Rgba8Premul;
    // The surface fits its buffer by construction.
    let mut surface = lottier::Surface::new(buf, RENDER_W, RENDER_H, RENDER_W as usize * 4, format)
        .expect("surface fits its buffer");
    player
        .render(frame, &mut surface)
        .expect("render of a loaded composition");
}

fn check_premultiplied(buf: &[u8], frame: f32) {
    for (i, px) in buf.chunks_exact(4).enumerate() {
        let a = px[3];
        assert!(
            px[0] <= a && px[1] <= a && px[2] <= a,
            "frame {frame}: pixel {i} {px:?} has a channel above its alpha"
        );
    }
}

fn check(c: &Composition) {
    let n_layers = c.layers.len();
    let n_shapes = c.shapes.len() as u64;
    assert!(c.frame_rate.is_finite() && c.frame_rate > 0.0);
    assert!(c.out_point >= c.in_point);
    assert!(u64::from(c.root.start) + u64::from(c.root.len) <= n_layers as u64);
    for l in &c.layers {
        if let Some(p) = l.parent {
            assert!((p.0 as usize) < n_layers);
        }
        if let Some(m) = l.matte {
            assert!((m.source.0 as usize) < n_layers);
        }
        assert!(l.time_stretch != 0.0 && l.time_stretch.is_finite());
        match &l.kind {
            LayerKind::Precomp { asset: Some(a), .. } => {
                assert!(matches!(
                    c.asset(*a).map(|a| &a.kind),
                    Some(AssetKind::Precomp { .. })
                ));
            }
            LayerKind::Image { asset: Some(a) } => {
                assert!(matches!(
                    c.asset(*a).map(|a| &a.kind),
                    Some(AssetKind::Image { .. })
                ));
            }
            LayerKind::Shape { shapes } => {
                assert!(u64::from(shapes.start) + u64::from(shapes.len) <= n_shapes);
            }
            _ => {}
        }
        for m in &l.masks {
            for b in m.path.values() {
                bezier(c, b);
            }
        }
    }
    for a in &c.assets {
        if let AssetKind::Precomp { layers, .. } = a.kind {
            assert!(u64::from(layers.start) + u64::from(layers.len) <= n_layers as u64);
        }
    }
    for s in &c.shapes {
        match &s.kind {
            ShapeKind::Group { items } => {
                assert!(u64::from(items.start) + u64::from(items.len) <= n_shapes);
            }
            ShapeKind::Path { path, .. } => {
                for b in path.values() {
                    bezier(c, b);
                }
            }
            ShapeKind::GradientFill(g) => gradient(c, &g.gradient),
            ShapeKind::GradientStroke(g) => gradient(c, &g.gradient),
            _ => {}
        }
    }
}

fn bezier(c: &Composition, b: &lottier_format::model::Bezier) {
    let p = c.bezier(b);
    let n = b.len as usize;
    assert_eq!(p.vertices.len(), n);
    assert_eq!(p.in_tangents.len(), n);
    assert_eq!(p.out_tangents.len(), n);
    assert!(
        p.vertices
            .iter()
            .all(|v| v.x.is_finite() && v.y.is_finite())
    );
}

fn gradient(c: &Composition, g: &lottier_format::model::Gradient) {
    for s in g.stops.values() {
        let (colors, opacities) = c.gradient_stops(s);
        assert_eq!(colors.len(), s.colors.len as usize);
        assert_eq!(opacities.len(), s.opacities.len as usize);
        assert_eq!(colors.len() % 4, 0);
        assert_eq!(opacities.len() % 2, 0);
    }
}
