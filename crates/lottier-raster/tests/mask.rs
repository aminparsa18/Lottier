//! Span mask operations (planning.md M3 step R4, D19).
//!
//! On rasterized shapes, `Spans::combine` must equal the per-pixel formula applied to the two
//! coverages as stored (8-bit), exactly, for every mode, opacity and inversion; and against the
//! exact coverage of the two shapes (D17) it stays within the bound measured below.

// Test helpers may panic and index: a panic is how a test fails.
#![allow(clippy::panic, clippy::indexing_slicing, clippy::unwrap_used)]

mod common;

use common::{Exact, dense, p, polygon};
use lottier_geom::{Affine, Direction, Path};
use lottier_raster::{FillRule, MaskMode, MaskOp, Rasterizer, Spans};
use proptest::prelude::*;

const W: usize = 32;
const H: usize = 28;

const MODES: [MaskMode; 6] = [
    MaskMode::Add,
    MaskMode::Subtract,
    MaskMode::Intersect,
    MaskMode::Lighten,
    MaskMode::Darken,
    MaskMode::Difference,
];

fn spans_of(path: &Path) -> Spans {
    let mut s = Spans::new();
    Rasterizer::new().fill(
        path,
        &Affine::IDENTITY,
        FillRule::NonZero,
        W as u32,
        H as u32,
        &mut s,
    );
    s
}

/// The formula on real coverages in [0, 1].
fn formula(mode: MaskMode, a: f64, m: f64) -> f64 {
    match mode {
        MaskMode::Add => a + m - a * m,
        MaskMode::Subtract => a * (1.0 - m),
        MaskMode::Intersect => a * m,
        MaskMode::Lighten => a.max(m),
        MaskMode::Darken => a.min(m),
        MaskMode::Difference => (a - m).abs(),
    }
}

/// M' as stored: inverted, then scaled by the opacity, rounded once.
fn stored_mask(op: MaskOp, m: u8) -> u8 {
    let v = if op.inverted { 255 - m } else { m };
    (op.opacity.clamp(0.0, 1.0) * v as f32 + 0.5) as u8
}

fn combined(a: &Spans, m: &Spans, op: MaskOp) -> Vec<u8> {
    let mut out = Spans::new();
    a.combine(m, op, W as u32, H as u32, &mut out);
    dense(&out, W, H)
}

/// Asserts `combine` equals the formula on the stored coverages, pixel by pixel.
fn check_exact(a: &Spans, m: &Spans, op: MaskOp) -> Result<(), String> {
    let (da, dm) = (dense(a, W, H), dense(m, W, H));
    let got = combined(a, m, op);
    for i in 0..W * H {
        let mm = stored_mask(op, dm[i]);
        let want =
            (formula(op.mode, da[i] as f64 / 255.0, mm as f64 / 255.0) * 255.0).round() as u8;
        if got[i] != want {
            return Err(format!(
                "{op:?} pixel ({}, {}): a {} m {} -> {} want {}",
                i % W,
                i / W,
                da[i],
                dm[i],
                got[i],
                want
            ));
        }
    }
    Ok(())
}

fn shapes() -> (Path, Path) {
    let a = polygon(&[(3.3, 2.1), (27.6, 6.4), (18.2, 25.7), (2.5, 19.0)]);
    let mut m = Path::new();
    m.push_ellipse(p(20.4, 15.3), p(19.0, 14.0), Direction::Clockwise);
    (a, m)
}

#[test]
fn every_mode_opacity_and_inversion_is_exact() {
    let (a, m) = shapes();
    let (a, m) = (spans_of(&a), spans_of(&m));
    for mode in MODES {
        for opacity in [1.0, 0.6, 0.0] {
            for inverted in [false, true] {
                check_exact(
                    &a,
                    &m,
                    MaskOp {
                        mode,
                        opacity,
                        inverted,
                    },
                )
                .unwrap();
            }
        }
    }
}

#[test]
fn identities() {
    let (a, m) = shapes();
    let (a, m) = (spans_of(&a), spans_of(&m));
    let empty = Spans::new();
    let full = spans_of(&polygon(&[
        (-1.0, -1.0),
        (40.0, -1.0),
        (40.0, 40.0),
        (-1.0, 40.0),
    ]));
    let da = dense(&a, W, H);
    let op = MaskOp::new;
    // Adding, subtracting or differencing nothing changes nothing; intersecting with all too.
    assert_eq!(combined(&a, &empty, op(MaskMode::Add)), da);
    assert_eq!(combined(&a, &empty, op(MaskMode::Subtract)), da);
    assert_eq!(combined(&a, &empty, op(MaskMode::Difference)), da);
    assert_eq!(combined(&a, &empty, op(MaskMode::Lighten)), da);
    assert_eq!(combined(&a, &full, op(MaskMode::Intersect)), da);
    assert_eq!(combined(&a, &full, op(MaskMode::Darken)), da);
    // Intersecting with nothing, or subtracting everything, leaves nothing.
    assert!(
        combined(&a, &empty, op(MaskMode::Intersect))
            .iter()
            .all(|&v| v == 0)
    );
    assert!(
        combined(&a, &full, op(MaskMode::Subtract))
            .iter()
            .all(|&v| v == 0)
    );
    // Adding everything covers everything.
    assert!(
        combined(&a, &full, op(MaskMode::Add))
            .iter()
            .all(|&v| v == 255)
    );
    // An inverted empty mask is the whole surface: intersecting with it changes nothing,
    // and nothing plus it is everything.
    let inv = |mode| MaskOp {
        mode,
        opacity: 1.0,
        inverted: true,
    };
    assert_eq!(combined(&a, &empty, inv(MaskMode::Intersect)), da);
    assert!(
        combined(&empty, &empty, inv(MaskMode::Add))
            .iter()
            .all(|&v| v == 255)
    );
    // Subtracting a mask equals intersecting with the inverted mask.
    assert_eq!(
        combined(&a, &m, op(MaskMode::Subtract)),
        combined(&a, &m, inv(MaskMode::Intersect))
    );
    // A zero-opacity mask is no mask.
    let zero = MaskOp {
        mode: MaskMode::Add,
        opacity: 0.0,
        inverted: false,
    };
    assert_eq!(combined(&a, &m, zero), da);
    let nan = MaskOp {
        mode: MaskMode::Subtract,
        opacity: f32::NAN,
        inverted: false,
    };
    assert_eq!(combined(&a, &m, nan), da);
}

#[test]
fn results_stay_sparse() {
    // Two small shapes far apart: a union holds only their spans, an intersection nothing.
    let a = spans_of(&polygon(&[(1.0, 1.0), (5.0, 1.0), (3.0, 4.0)]));
    let m = spans_of(&polygon(&[(25.0, 20.0), (30.0, 21.0), (27.0, 26.0)]));
    let mut out = Spans::new();
    a.combine(&m, MaskOp::new(MaskMode::Add), W as u32, H as u32, &mut out);
    assert_eq!(out.span_count(), a.span_count() + m.span_count());
    a.combine(
        &m,
        MaskOp::new(MaskMode::Intersect),
        W as u32,
        H as u32,
        &mut out,
    );
    assert!(out.is_empty());
    // Inverted and added: one full-width span on each row without either shape.
    let inv = MaskOp {
        mode: MaskMode::Add,
        opacity: 1.0,
        inverted: true,
    };
    Spans::new().combine(&Spans::new(), inv, W as u32, H as u32, &mut out);
    assert_eq!(
        (out.y_start(), out.y_end(), out.span_count()),
        (0, H as u32, H)
    );
}

#[test]
fn surface_size_cuts_the_result() {
    let big = polygon(&[(-5.0, -5.0), (90.0, -5.0), (90.0, 90.0), (-5.0, 90.0)]);
    let mut a = Spans::new();
    Rasterizer::new().fill(&big, &Affine::IDENTITY, FillRule::NonZero, 100, 100, &mut a);
    let mut out = Spans::new();
    a.combine(&Spans::new(), MaskOp::new(MaskMode::Add), 10, 6, &mut out);
    assert_eq!(dense(&out, 10, 6), vec![255; 60]);
}

/// Against the exact coverage of both shapes (D17), every mode and inversion, opacity 1:
/// within 1/255 (measured on 2026-12-26; each input coverage is within 1/255 of exact itself).
#[test]
fn against_exact_coverage() {
    let (pa, pm) = shapes();
    let (a, m) = (spans_of(&pa), spans_of(&pm));
    let ea = Exact::new(&pa, &Affine::IDENTITY, 0.25, FillRule::NonZero, W, H);
    let em = Exact::new(&pm, &Affine::IDENTITY, 0.25, FillRule::NonZero, W, H);
    let mut worst = 0;
    for mode in MODES {
        for inverted in [false, true] {
            let op = MaskOp {
                mode,
                opacity: 1.0,
                inverted,
            };
            let got = combined(&a, &m, op);
            for i in 0..W * H {
                let mm = if inverted {
                    1.0 - em.coverage[i]
                } else {
                    em.coverage[i]
                };
                let want = (formula(mode, ea.coverage[i], mm) * 255.0).round() as i32;
                let e = (got[i] as i32 - want).unsigned_abs();
                worst = worst.max(e);
                assert!(e <= 1, "{op:?} pixel {i}: {} want {want}", got[i]);
            }
        }
    }
    println!("worst error against exact: {worst}/255");
}

fn small_polygon() -> impl Strategy<Value = Path> {
    prop::collection::vec((-6.0_f32..38.0, -6.0_f32..34.0), 3..7).prop_map(|pts| polygon(&pts))
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// Random shapes (self-intersecting ones included), any mode, opacity and inversion:
    /// `combine` equals the formula on the stored coverages, and its spans are well formed
    /// (`dense` checks they are sorted, merged and inside the surface).
    #[test]
    fn combine_equals_formula(
        a in small_polygon(),
        m in small_polygon(),
        mode in prop::sample::select(MODES.to_vec()),
        opacity in 0.0_f32..=1.0,
        inverted in any::<bool>(),
    ) {
        let op = MaskOp { mode, opacity, inverted };
        let r = check_exact(&spans_of(&a), &spans_of(&m), op);
        prop_assert!(r.is_ok(), "{}", r.unwrap_err());
    }
}
