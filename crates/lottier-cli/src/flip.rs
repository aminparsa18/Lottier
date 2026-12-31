//! FLIP for LDR images: a perceptual difference between a reference and a test image
//! (Andersson, Nilsson, Akenine-Möller, Oskarsson, Åström and Fairchild, "FLIP: A Difference
//! Evaluator for Alternating Images", HPG 2020). Written from the paper, with no dependency
//! (planning.md D21), and checked against NVIDIA's reference implementation (`flip-evaluator`)
//! on the pairs in `crates/lottier-cli/tests/flip/`. Used by `lottier diff` and by
//! `cargo xtask golden` (planning.md M7.6).
//!
//! Two pipelines, per pixel:
//! - colour: sRGB to the opponent space YCxCz, each channel low-pass filtered by a
//!   contrast-sensitivity function (sums of Gaussians, in degrees of visual angle), back to
//!   linear RGB (clamped), to CIELAB with the Hunt adjustment (`a` and `b` scaled by `L/100`),
//!   then the HyAB distance (`|ΔL| + ‖Δ(a, b)‖`), raised to `qc` and remapped into [0, 1] so that
//!   `pc` of the largest distance (green against blue) maps to `pt`;
//! - features: edges and points (first and second derivatives of a Gaussian) of the
//!   luminance; the larger of their magnitude differences, over √2, raised to `qf`.
//!
//! The error is `colour^(1 − feature)`, in [0, 1]; the mean over the image is the score. All
//! filters are separable and borders repeat the edge pixel.

// Every index is into a buffer this module allocated with the image's size (checked on entry),
// so indexing cannot go out of bounds.
#![allow(clippy::indexing_slicing)]

/// Pixels per degree of visual angle FLIP assumes by default: a 0.7 m wide 3840-pixel monitor
/// seen from 0.7 m.
pub const DEFAULT_PPD: f32 = 67.020_645;

const QC: f32 = 0.7;
const QF: f32 = 0.5;
const PC: f32 = 0.4;
const PT: f32 = 0.95;

/// An sRGB image, channels in [0, 1], row-major.
pub struct Rgb {
    /// Width in pixels.
    pub width: usize,
    /// Height in pixels.
    pub height: usize,
    /// `width * height` pixels, top row first.
    pub pixels: Vec<[f32; 3]>,
}

impl Rgb {
    /// Straight RGBA8 over a grey background `bg` (0 black, 1 white).
    pub fn over_straight(rgba: &[u8], width: usize, height: usize, bg: f32) -> Self {
        let pixels = rgba
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| {
                let a = f32::from(p[3]) / 255.0;
                [p[0], p[1], p[2]].map(|c| f32::from(c) / 255.0 * a + bg * (1.0 - a))
            })
            .collect();
        Self {
            width,
            height,
            pixels,
        }
    }

    /// Premultiplied RGBA8 over a grey background `bg`.
    pub fn over_premul(rgba: &[u8], width: usize, height: usize, bg: f32) -> Self {
        let pixels = rgba
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| {
                let a = f32::from(p[3]) / 255.0;
                [p[0], p[1], p[2]].map(|c| f32::from(c) / 255.0 + bg * (1.0 - a))
            })
            .collect();
        Self {
            width,
            height,
            pixels,
        }
    }
}

/// The FLIP error of every pixel, and their mean.
pub struct FlipResult {
    /// Per pixel, in [0, 1], row-major.
    pub errors: Vec<f32>,
    /// The mean of `errors`: the score.
    pub mean: f32,
}

/// FLIP errors in [0, 1] as an opaque RGBA8 image with the magma colour map FLIP's tools use
/// (a few control points, interpolated).
pub fn magma(errors: &[f32]) -> Vec<u8> {
    const STOPS: [[f32; 3]; 9] = [
        [0.0, 0.0, 4.0],
        [28.0, 16.0, 68.0],
        [79.0, 18.0, 123.0],
        [129.0, 37.0, 129.0],
        [181.0, 54.0, 122.0],
        [229.0, 80.0, 100.0],
        [251.0, 135.0, 97.0],
        [254.0, 194.0, 135.0],
        [252.0, 253.0, 191.0],
    ];
    errors
        .iter()
        .flat_map(|&e| {
            let t = e.clamp(0.0, 1.0) * (STOPS.len() - 1) as f32;
            let i = (t as usize).min(STOPS.len() - 2);
            let f = t - i as f32;
            let (a, b) = (STOPS[i], STOPS[i + 1]);
            let [c0, c1, c2] = core::array::from_fn(|k| (a[k] + (b[k] - a[k]) * f).round() as u8);
            [c0, c1, c2, 255]
        })
        .collect()
}

/// FLIP between `reference` and `test`; `None` unless both have the same size and hold
/// `width * height` pixels.
pub fn flip(reference: &Rgb, test: &Rgb, ppd: f32) -> Option<FlipResult> {
    let (w, h) = (reference.width, reference.height);
    let n = w.checked_mul(h)?;
    if (w, h) != (test.width, test.height) || reference.pixels.len() != n || test.pixels.len() != n
    {
        return None;
    }
    if n == 0 {
        return Some(FlipResult {
            errors: Vec::new(),
            mean: 0.0,
        });
    }

    let colour_ref = colour_pipeline(reference, ppd);
    let colour_test = colour_pipeline(test, ppd);
    let features_ref = features(reference, ppd);
    let features_test = features(test, ppd);

    let cmax = hyab(hunt(lab(GREEN)), hunt(lab(BLUE))).powf(QC);
    let mut errors = Vec::with_capacity(n);
    for i in 0..n {
        let de = hyab(colour_ref[i], colour_test[i]).powf(QC);
        let dc = redistribute(de, cmax);
        let (er, pr) = features_ref[i];
        let (et, pt) = features_test[i];
        let df = ((er - et).abs().max((pr - pt).abs()) / std::f32::consts::SQRT_2).powf(QF);
        errors.push(dc.powf(1.0 - df));
    }
    let mean = (errors.iter().map(|&e| f64::from(e)).sum::<f64>() / n as f64) as f32;
    Some(FlipResult { errors, mean })
}

const GREEN: [f32; 3] = [0.0, 1.0, 0.0];
const BLUE: [f32; 3] = [0.0, 0.0, 1.0];

/// Maps a colour distance into [0, 1]: linearly up to `pc · cmax` (reaching `pt`), then the
/// rest of the range compressed into [`pt`, 1].
fn redistribute(de: f32, cmax: f32) -> f32 {
    let knee = PC * cmax;
    if de < knee {
        PT / knee * de
    } else {
        PT + (de - knee) / (cmax - knee) * (1.0 - PT)
    }
}

/// Filtered, Hunt-adjusted CIELAB of every pixel.
fn colour_pipeline(img: &Rgb, ppd: f32) -> Vec<[f32; 3]> {
    let (w, h) = (img.width, img.height);
    let mut planes = [vec![0.0; w * h], vec![0.0; w * h], vec![0.0; w * h]];
    for (i, p) in img.pixels.iter().enumerate() {
        let o = ycxcz(xyz(linear(*p)));
        for c in 0..3 {
            planes[c][i] = o[c];
        }
    }
    let filters = spatial_filters(ppd);
    let filtered: Vec<Vec<f32>> = planes
        .iter()
        .zip(filters.iter())
        .map(|(plane, terms)| {
            let mut out = vec![0.0; w * h];
            for (weight, kernel) in terms {
                let blurred = convolve_separable(plane, w, h, kernel, kernel);
                for (o, b) in out.iter_mut().zip(blurred) {
                    *o += weight * b;
                }
            }
            out
        })
        .collect();
    (0..w * h)
        .map(|i| {
            let o = [filtered[0][i], filtered[1][i], filtered[2][i]];
            let rgb = rgb_from_xyz(xyz_from_ycxcz(o)).map(|c| c.clamp(0.0, 1.0));
            hunt(lab(rgb))
        })
        .collect()
}

/// For each opponent channel (Y, Cx, Cz), the contrast sensitivity filter as a sum of
/// separable Gaussian terms: (weight, 1D kernel), normalized so the 2D filter sums to 1.
fn spatial_filters(ppd: f32) -> [Vec<(f32, Vec<f32>)>; 3] {
    // (a1, b1, a2, b2) per channel, from the paper.
    const PARAMS: [[f32; 4]; 3] = [
        [1.0, 0.0047, 0.0, 1e-5],
        [1.0, 0.0053, 0.0, 1e-5],
        [34.1, 0.04, 13.5, 0.025],
    ];
    let max_b = 0.04_f32;
    let pi = std::f32::consts::PI;
    let radius = (3.0 * (max_b / (2.0 * pi * pi)).sqrt() * ppd).ceil() as i32;
    let dx = 1.0 / ppd;
    PARAMS.map(|[a1, b1, a2, b2]| {
        let mut terms = Vec::new();
        let mut total = 0.0;
        for (a, b) in [(a1, b1), (a2, b2)] {
            if a == 0.0 {
                continue;
            }
            let k: Vec<f32> = (-radius..=radius)
                .map(|x| {
                    let x = x as f32 * dx;
                    (-pi * pi * x * x / b).exp()
                })
                .collect();
            let weight = a * (pi / b).sqrt();
            let s: f32 = k.iter().sum();
            total += weight * s * s;
            terms.push((weight, k));
        }
        for (weight, _) in &mut terms {
            *weight /= total;
        }
        terms
    })
}

/// Edge and point feature magnitudes of every pixel's luminance.
fn features(img: &Rgb, ppd: f32) -> Vec<(f32, f32)> {
    let (w, h) = (img.width, img.height);
    // Luminance normalized to [0, 1]: (Y' + 16) / 116 = Y / Yn.
    let y: Vec<f32> = img
        .pixels
        .iter()
        .map(|p| (ycxcz(xyz(linear(*p)))[0] + 16.0) / 116.0)
        .collect();
    let sd = 0.5 * 0.082 * ppd;
    let radius = (3.0 * sd).ceil() as i32;
    let xs: Vec<f32> = (-radius..=radius).map(|x| x as f32).collect();
    let gauss: Vec<f32> = xs
        .iter()
        .map(|x| (-x * x / (2.0 * sd * sd)).exp())
        .collect();
    let g_sum: f32 = gauss.iter().sum();
    let g: Vec<f32> = gauss.iter().map(|v| v / g_sum).collect();
    // The 2D kernels f(x)·gauss(y) have the sign of f, so normalizing their positive and
    // negative weights separately (to 1 and -1) is normalizing f's and gauss's.
    let edge = normalize_signed(xs.iter().zip(&gauss).map(|(x, e)| -x * e).collect());
    let point = normalize_signed(
        xs.iter()
            .zip(&gauss)
            .map(|(x, e)| (x * x / (sd * sd) - 1.0) * e)
            .collect(),
    );
    let ex = convolve_separable(&y, w, h, &edge, &g);
    let ey = convolve_separable(&y, w, h, &g, &edge);
    let px = convolve_separable(&y, w, h, &point, &g);
    let py = convolve_separable(&y, w, h, &g, &point);
    (0..w * h)
        .map(|i| {
            (
                (ex[i] * ex[i] + ey[i] * ey[i]).sqrt(),
                (px[i] * px[i] + py[i] * py[i]).sqrt(),
            )
        })
        .collect()
}

/// Scales positive weights to sum to 1 and negative ones to -1.
fn normalize_signed(mut k: Vec<f32>) -> Vec<f32> {
    let pos: f32 = k.iter().filter(|v| **v > 0.0).sum();
    let neg: f32 = -k.iter().filter(|v| **v < 0.0).sum::<f32>();
    for v in &mut k {
        if *v > 0.0 {
            *v /= pos;
        } else if *v < 0.0 {
            *v /= neg;
        }
    }
    k
}

/// Convolves `src` with `kx` along rows, then `ky` along columns; borders repeat the edge.
fn convolve_separable(src: &[f32], w: usize, h: usize, kx: &[f32], ky: &[f32]) -> Vec<f32> {
    let rx = (kx.len() / 2) as isize;
    let ry = (ky.len() / 2) as isize;
    let clamp = |v: isize, n: usize| v.clamp(0, n as isize - 1) as usize;
    let mut tmp = vec![0.0; w * h];
    for y in 0..h {
        let row = &src[y * w..][..w];
        for x in 0..w {
            let mut s = 0.0;
            for (i, k) in kx.iter().enumerate() {
                s += k * row[clamp(x as isize + i as isize - rx, w)];
            }
            tmp[y * w + x] = s;
        }
    }
    let mut out = vec![0.0; w * h];
    for y in 0..h {
        for x in 0..w {
            let mut s = 0.0;
            for (i, k) in ky.iter().enumerate() {
                s += k * tmp[clamp(y as isize + i as isize - ry, h) * w + x];
            }
            out[y * w + x] = s;
        }
    }
    out
}

fn linear(c: [f32; 3]) -> [f32; 3] {
    c.map(|v| {
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    })
}

/// Linear sRGB to XYZ (D65), with the exact fractions of FLIP's reference code.
fn xyz(c: [f32; 3]) -> [f32; 3] {
    const M: [[f64; 3]; 3] = [
        [
            10135552.0 / 24577794.0,
            8788810.0 / 24577794.0,
            4435075.0 / 24577794.0,
        ],
        [
            2613072.0 / 12288897.0,
            8788810.0 / 12288897.0,
            887015.0 / 12288897.0,
        ],
        [
            1425312.0 / 73733382.0,
            8788810.0 / 73733382.0,
            70074185.0 / 73733382.0,
        ],
    ];
    mul(&M, c)
}

fn rgb_from_xyz(c: [f32; 3]) -> [f32; 3] {
    const M: [[f64; 3]; 3] = [
        [3.241003275, -1.537398934, -0.498615861],
        [-0.969224334, 1.875930071, 0.041554224],
        [0.055639423, -0.204011202, 1.057148933],
    ];
    mul(&M, c)
}

fn mul(m: &[[f64; 3]; 3], c: [f32; 3]) -> [f32; 3] {
    m.map(|row| {
        (row[0] * f64::from(c[0]) + row[1] * f64::from(c[1]) + row[2] * f64::from(c[2])) as f32
    })
}

/// The D65 white in XYZ: linear sRGB (1, 1, 1).
fn white() -> [f32; 3] {
    xyz([1.0, 1.0, 1.0])
}

fn ycxcz(c: [f32; 3]) -> [f32; 3] {
    let [xn, yn, zn] = white();
    let (x, y, z) = (c[0] / xn, c[1] / yn, c[2] / zn);
    [116.0 * y - 16.0, 500.0 * (x - y), 200.0 * (y - z)]
}

fn xyz_from_ycxcz(c: [f32; 3]) -> [f32; 3] {
    let [xn, yn, zn] = white();
    let y = (c[0] + 16.0) / 116.0;
    [xn * (c[1] / 500.0 + y), yn * y, zn * (y - c[2] / 200.0)]
}

/// Linear sRGB to CIELAB (D65).
fn lab(rgb: [f32; 3]) -> [f32; 3] {
    let [xn, yn, zn] = white();
    let c = xyz(rgb);
    let delta = 6.0_f32 / 29.0;
    let f = |t: f32| {
        if t > delta * delta * delta {
            t.cbrt()
        } else {
            t / (3.0 * delta * delta) + 4.0 / 29.0
        }
    };
    let (fx, fy, fz) = (f(c[0] / xn), f(c[1] / yn), f(c[2] / zn));
    [116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz)]
}

fn hunt(c: [f32; 3]) -> [f32; 3] {
    [c[0], 0.01 * c[0] * c[1], 0.01 * c[0] * c[2]]
}

fn hyab(a: [f32; 3], b: [f32; 3]) -> f32 {
    let (dl, da, db) = (a[0] - b[0], a[1] - b[1], a[2] - b[2]);
    dl.abs() + (da * da + db * db).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn load(path: &Path) -> Rgb {
        let bytes = std::fs::read(path).unwrap();
        let mut reader = png::Decoder::new(std::io::Cursor::new(bytes))
            .read_info()
            .unwrap();
        let mut buf = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut buf).unwrap();
        let channels = info.color_type.samples();
        buf.truncate(info.buffer_size());
        Rgb {
            width: info.width as usize,
            height: info.height as usize,
            pixels: buf
                .chunks_exact(channels)
                .map(|p| [p[0], p[1], p[2]].map(|c| f32::from(c) / 255.0))
                .collect(),
        }
    }

    /// Means from NVIDIA's `flip-evaluator` 1.x (LDR, 67.02 ppd) on the pairs that
    /// `tests/flip/make_pairs.py` writes.
    const REFERENCE: [(&str, f32); 7] = [
        ("same", 0.0),
        ("solid", 0.169_133_98),
        ("colour", 0.951_952_6),
        ("shifted-disc", 0.062_014_867),
        ("softer-edge", 0.042_355_064),
        ("gradient-noise", 0.073_207_3),
        ("checker", 0.493_065_6),
    ];

    #[test]
    fn matches_nvidias_reference_implementation() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/flip");
        let mut report = String::new();
        let mut worst: f32 = 0.0;
        for (name, want) in REFERENCE {
            let r = load(&dir.join(format!("{name}-ref.png")));
            let t = load(&dir.join(format!("{name}-test.png")));
            let got = flip(&r, &t, DEFAULT_PPD).unwrap().mean;
            worst = worst.max((got - want).abs());
            report += &format!("{name}: ours {got:.6}, NVIDIA {want:.6}\n");
        }
        assert!(worst <= 1e-4, "{report}");
    }

    #[test]
    fn identical_images_score_zero_and_errors_stay_in_range() {
        let img = Rgb {
            width: 3,
            height: 2,
            pixels: vec![[0.2, 0.4, 0.6]; 6],
        };
        let r = flip(&img, &img, DEFAULT_PPD).unwrap();
        assert_eq!(r.mean, 0.0);
        let other = Rgb {
            width: 3,
            height: 2,
            pixels: vec![
                [1.0, 0.0, 0.0],
                [0.0; 3],
                [1.0; 3],
                [0.5; 3],
                [0.0, 1.0, 0.0],
                [0.0, 0.0, 1.0],
            ],
        };
        let r = flip(&img, &other, DEFAULT_PPD).unwrap();
        assert!(
            flip(
                &img,
                &Rgb {
                    width: 2,
                    height: 3,
                    pixels: vec![[0.0; 3]; 6]
                },
                DEFAULT_PPD
            )
            .is_none()
        );
        assert!(
            r.errors.iter().all(|e| (0.0..=1.0).contains(e)),
            "{:?}",
            r.errors
        );
    }
}
