//! Shared checks for the fuzz targets.

mod lottie_gen;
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
    o
}

/// Parses and, on success, checks that every index and range in the model is in bounds.
/// Returns the result, for more checks.
pub fn parse_and_check(data: &[u8]) -> Result<Composition, Error> {
    let result = lottier_format::parse_json(data, &options());
    match &result {
        Ok(c) => check(c),
        Err(e) => {
            // Errors must describe themselves; offsets must be inside the input.
            assert!(!e.to_string().is_empty());
            if let Some(at) = e.offset() {
                assert!(at <= data.len(), "offset {at} beyond input {}", data.len());
            }
            if let Error::LimitExceeded { max, limit, .. } = e {
                assert_eq!(*max, limit.max(&options()));
            }
        }
    }
    result
}

/// [`parse_and_check`], plus the rules for error offsets (planning-parser.md, PD3): a syntax
/// error at the first byte where the input stops being valid JSON (found by an independent
/// grammar checker), any other error where the value its JSON path names starts. Also fails
/// if invalid JSON is accepted.
pub fn parse_and_check_offsets(data: &[u8]) {
    let result = parse_and_check(data);
    if let Err(why) = lottier_format::__test_support::check_offsets(data, &result) {
        panic!("{why}");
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
                assert!(matches!(c.asset(*a).map(|a| &a.kind), Some(AssetKind::Precomp { .. })));
            }
            LayerKind::Image { asset: Some(a) } => {
                assert!(matches!(c.asset(*a).map(|a| &a.kind), Some(AssetKind::Image { .. })));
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
    assert!(p.vertices.iter().all(|v| v.x.is_finite() && v.y.is_finite()));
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
