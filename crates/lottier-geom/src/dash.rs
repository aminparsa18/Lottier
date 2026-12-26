//! Dashing: cutting a path into the dashes of a dash pattern.

use crate::measure::{Kind, Segment, cut};
use crate::{Path, PathMeasure, Point};

/// What [`PathMeasure::dash`] appended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dashing {
    /// The dashes.
    Dashed,
    /// The whole path, undashed: the pattern draws a solid line (empty, all zero, or with a
    /// negative or non-finite entry, as in Canvas and SVG).
    Solid,
    /// The whole path, undashed: the pattern would have made more than `max_dashes` dashes.
    TooManyDashes,
}

impl PathMeasure {
    /// Appends to `out` the dashes of the measured path, to be stroked like the path itself.
    ///
    /// Follows Canvas and SVG, which lottie-web hands its dashes to: `pattern` alternates dash
    /// and gap lengths (Lottie's `d` and `g` entries, in file order) and is repeated twice when
    /// its length is odd; `offset` (Lottie's `o`) is where in the pattern the path starts, so a
    /// positive offset moves the dashes backwards along the path. The pattern starts again at
    /// every sub-path, and each dash is an open sub-path of its own. On a closed sub-path, a dash
    /// that runs through the start is one dash, continued past the start point (with a join
    /// there), as Skia draws it, and so Canvas and SVG in Chrome, which lottie-web runs on. A dash
    /// of zero length is a move and a line to the same point, which the stroker draws as a dot
    /// for round and square caps.
    ///
    /// An unusable pattern (empty, summing to zero, any entry negative or not finite) appends
    /// the whole path, as Canvas does. So does a pattern that would make more than `max_dashes`
    /// dashes, which keeps untrusted input from making the work unbounded.
    pub fn dash(&self, pattern: &[f32], offset: f32, max_dashes: usize, out: &mut Path) -> Dashing {
        if pattern.is_empty() || pattern.iter().any(|v| !v.is_finite() || *v < 0.0) {
            self.extract(0.0, self.length(), out);
            return Dashing::Solid;
        }
        // An odd-length pattern repeats twice, so dashes and gaps alternate.
        let len = if pattern.len() % 2 == 1 {
            pattern.len() * 2
        } else {
            pattern.len()
        };
        let value = |i: usize| f64::from(pattern.get(i % pattern.len()).copied().unwrap_or(0.0));
        let period: f64 = (0..len).map(value).sum();
        if period <= 0.0 || !period.is_finite() {
            self.extract(0.0, self.length(), out);
            return Dashing::Solid;
        }

        // Count the dashes first, so nothing is appended when there would be too many.
        let dashes_per_period = len / 2;
        let mut estimate = 0usize;
        for sub in &self.subpaths {
            let length = self.subpath_length(&sub.segments);
            let periods = (length / period).min(usize::MAX as f64) as usize;
            estimate = estimate
                .saturating_add(periods.saturating_add(2).saturating_mul(dashes_per_period));
        }
        if estimate > max_dashes {
            self.extract(0.0, self.length(), out);
            return Dashing::TooManyDashes;
        }

        // Where the pattern starts: `offset` into it, wrapped into one period.
        let offset = if offset.is_finite() {
            // `rem_euclid` needs std; `%` keeps the sign of the offset, so wrap negatives.
            let r = f64::from(offset) % period;
            if r < 0.0 { r + period } else { r }
        } else {
            0.0
        };
        // Skip the entries the offset passes. Landing exactly on the end of an entry moves on to
        // the next one, except for zero-length entries, so a pattern that starts with a dot at
        // offset 0 still draws it.
        let mut first = 0;
        let mut into = offset;
        while first < len && (into > value(first) || (into == value(first) && value(first) > 0.0)) {
            into -= value(first);
            first += 1;
        }
        if first >= len {
            // Rounding put the offset on a whole period.
            first = 0;
            into = 0.0;
        }
        let first_remaining = value(first) - into;

        for sub in &self.subpaths {
            let Some(segments) = self.segments.get(sub.segments.clone()) else {
                continue;
            };
            let Some(start) = segments.first().map(|s| s.start) else {
                continue;
            };
            let end = start + self.subpath_length(&sub.segments);
            let mut cursor = 0;
            let mut index = first;
            let mut at = start;
            let mut remaining = first_remaining;
            // On a closed sub-path the first dash is held back: if the last dash reaches the
            // end, the first one continues it through the start point (Skia's rule).
            let mut skip_first = sub.closed;
            let mut ended_in_dash = false;
            // Each turn moves at least one pattern entry on, and a period is positive, so this
            // ends; the estimate above bounds how many dashes it emits.
            while at < end {
                let next = at + remaining;
                ended_in_dash = false;
                if index % 2 == 0 && !skip_first {
                    ended_in_dash = true;
                    if remaining > 0.0 {
                        emit(segments, &mut cursor, at, next.min(end), true, out);
                    } else {
                        dot(segments, &mut cursor, at, out);
                    }
                }
                skip_first = false;
                at = next;
                index = (index + 1) % len;
                remaining = value(index);
            }
            if sub.closed && first % 2 == 0 {
                let to = (start + first_remaining).min(end);
                let mut cursor = 0;
                if to > start {
                    emit(segments, &mut cursor, start, to, !ended_in_dash, out);
                } else if !ended_in_dash {
                    dot(segments, &mut cursor, start, out);
                }
            }
        }
        Dashing::Dashed
    }

    fn subpath_length(&self, range: &core::ops::Range<usize>) -> f64 {
        match self.segments.get(range.clone()) {
            Some([first, .., last]) => last.end() - first.start,
            Some([only]) => only.length,
            _ => 0.0,
        }
    }
}

/// Appends the part of the sub-path `segments` between absolute distances `from` and `to`: as a
/// new open sub-path with `move_first`, else continuing `out`'s current sub-path. `cursor` is
/// the index of the first segment that can still be reached; dashes come in order along the
/// path, so the search never goes back.
fn emit(
    segments: &[Segment],
    cursor: &mut usize,
    from: f64,
    to: f64,
    move_first: bool,
    out: &mut Path,
) {
    // Skip segments that end before the dash starts.
    while let Some(seg) = segments.get(*cursor) {
        if seg.end() > from || *cursor + 1 == segments.len() {
            break;
        }
        *cursor += 1;
    }
    let mut started = false;
    let mut i = *cursor;
    while let Some(seg) = segments.get(i) {
        if seg.start >= to && seg.length > 0.0 {
            break;
        }
        let full = from <= seg.start && to >= seg.end();
        let piece = if full {
            seg.kind
        } else {
            cut(seg, from - seg.start, to - seg.start)
        };
        if !started {
            if move_first {
                out.move_to(start_of(&piece));
            }
            started = true;
        }
        match piece {
            Kind::Line(_, b) => out.line_to(b),
            Kind::Cubic(c) => out.cubic_to(c.p1, c.p2, c.p3),
        }
        if seg.end() >= to {
            break;
        }
        i += 1;
    }
}

/// Appends a zero-length dash at absolute distance `at`: a move and a line to the same point.
fn dot(segments: &[Segment], cursor: &mut usize, at: f64, out: &mut Path) {
    while let Some(seg) = segments.get(*cursor) {
        if seg.end() >= at || *cursor + 1 == segments.len() {
            break;
        }
        *cursor += 1;
    }
    if let Some(seg) = segments.get(*cursor) {
        let p = start_of(&cut(seg, at - seg.start, at - seg.start));
        out.move_to(p);
        out.line_to(p);
    }
}

fn start_of(piece: &Kind) -> Point {
    match piece {
        Kind::Line(a, _) => *a,
        Kind::Cubic(c) => c.p0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PathEl;
    use alloc::vec::Vec;
    use proptest::prelude::*;

    fn p(x: f32, y: f32) -> Point {
        Point::new(x, y)
    }

    fn els(path: &Path) -> Vec<PathEl> {
        path.elements().collect()
    }

    fn measure(path: &Path) -> PathMeasure {
        let mut m = PathMeasure::new();
        m.set_path(path);
        m
    }

    fn line(len: f32) -> Path {
        let mut path = Path::new();
        path.move_to(p(0.0, 0.0));
        path.line_to(p(len, 0.0));
        path
    }

    fn dash(path: &Path, pattern: &[f32], offset: f32) -> (Dashing, Path) {
        let mut out = Path::new();
        let r = measure(path).dash(pattern, offset, 10_000, &mut out);
        (r, out)
    }

    /// Each dash as (start x, end x) on a horizontal line.
    fn spans(path: &Path) -> Vec<(f32, f32)> {
        let mut v = Vec::new();
        for el in path.elements() {
            match el {
                PathEl::MoveTo(q) => v.push((q.x, q.x)),
                PathEl::LineTo(q) => v.last_mut().unwrap().1 = q.x,
                _ => panic!("{el:?}"),
            }
        }
        v
    }

    #[test]
    fn dashes_and_gaps() {
        let (r, out) = dash(&line(10.0), &[2.0, 1.0], 0.0);
        assert_eq!(r, Dashing::Dashed);
        assert_eq!(
            spans(&out),
            [(0.0, 2.0), (3.0, 5.0), (6.0, 8.0), (9.0, 10.0)]
        );
    }

    #[test]
    fn odd_patterns_repeat_twice() {
        // [2] is [2, 2]; [1, 2, 3] is [1, 2, 3, 1, 2, 3]: dash 1, gap 2, dash 3, gap 1, ...
        let (_, out) = dash(&line(10.0), &[2.0], 0.0);
        assert_eq!(spans(&out), [(0.0, 2.0), (4.0, 6.0), (8.0, 10.0)]);
        let (_, out) = dash(&line(14.0), &[1.0, 2.0, 3.0], 0.0);
        assert_eq!(
            spans(&out),
            [(0.0, 1.0), (3.0, 6.0), (7.0, 9.0), (12.0, 13.0)]
        );
    }

    #[test]
    fn offset_moves_the_pattern_back() {
        // Starting 1 into [2, 1]: dash of 1, gap 1, dash 2...
        let (_, out) = dash(&line(10.0), &[2.0, 1.0], 1.0);
        assert_eq!(
            spans(&out),
            [(0.0, 1.0), (2.0, 4.0), (5.0, 7.0), (8.0, 10.0)]
        );
        // Negative offsets and whole periods wrap.
        let (_, a) = dash(&line(10.0), &[2.0, 1.0], -2.0);
        let (_, b) = dash(&line(10.0), &[2.0, 1.0], 1.0);
        assert_eq!(els(&a), els(&b));
        let (_, c) = dash(&line(10.0), &[2.0, 1.0], 30.0);
        let (_, d) = dash(&line(10.0), &[2.0, 1.0], 0.0);
        assert_eq!(els(&c), els(&d));
        // Starting inside a gap.
        let (_, out) = dash(&line(10.0), &[2.0, 1.0], 2.5);
        assert_eq!(
            spans(&out),
            [(0.5, 2.5), (3.5, 5.5), (6.5, 8.5), (9.5, 10.0)]
        );
    }

    #[test]
    fn an_offset_at_the_end_of_a_dash_starts_in_the_gap() {
        // Offset 2 into [2, 1] is the end of the first dash: no dot at the start.
        let (_, out) = dash(&line(10.0), &[2.0, 1.0], 2.0);
        assert_eq!(spans(&out), [(1.0, 3.0), (4.0, 6.0), (7.0, 9.0)]);
    }

    #[test]
    fn unusable_patterns_are_solid() {
        for pattern in [
            &[][..],
            &[0.0, 0.0],
            &[2.0, -1.0],
            &[f32::NAN, 1.0],
            &[f32::INFINITY],
        ] {
            let (r, out) = dash(&line(10.0), pattern, 0.0);
            assert_eq!(r, Dashing::Solid, "{pattern:?}");
            assert_eq!(els(&out), els(&line(10.0)));
        }
    }

    #[test]
    fn too_many_dashes_are_solid() {
        let mut out = Path::new();
        let r = measure(&line(1000.0)).dash(&[0.01, 0.01], 0.0, 1000, &mut out);
        assert_eq!(r, Dashing::TooManyDashes);
        assert_eq!(els(&out), els(&line(1000.0)));
    }

    #[test]
    fn zero_length_dashes_are_dots() {
        let (_, out) = dash(&line(10.0), &[0.0, 4.0], 0.0);
        assert_eq!(spans(&out), [(0.0, 0.0), (4.0, 4.0), (8.0, 8.0)]);
        assert_eq!(out.len(), 6);
    }

    #[test]
    fn dashes_keep_corners_and_restart_per_sub_path() {
        let mut path = Path::new();
        path.move_to(p(0.0, 0.0));
        path.line_to(p(4.0, 0.0));
        path.line_to(p(4.0, 4.0));
        path.move_to(p(10.0, 0.0));
        path.line_to(p(20.0, 0.0));
        let (_, out) = dash(&path, &[6.0, 1.0], 0.0);
        assert_eq!(
            els(&out),
            [
                // The first dash turns the corner.
                PathEl::MoveTo(p(0.0, 0.0)),
                PathEl::LineTo(p(4.0, 0.0)),
                PathEl::LineTo(p(4.0, 2.0)),
                PathEl::MoveTo(p(4.0, 3.0)),
                PathEl::LineTo(p(4.0, 4.0)),
                // The pattern starts again on the second sub-path.
                PathEl::MoveTo(p(10.0, 0.0)),
                PathEl::LineTo(p(16.0, 0.0)),
                PathEl::MoveTo(p(17.0, 0.0)),
                PathEl::LineTo(p(20.0, 0.0)),
            ]
        );
    }

    #[test]
    fn a_dash_through_the_start_of_a_closed_path_is_one_dash() {
        let mut path = Path::new();
        path.push_rect(p(5.0, 5.0), p(10.0, 10.0), 0.0, crate::Direction::Clockwise);
        // Perimeter 40: dash 0-35, gap 35-37, dash 37-40 which runs on through the start
        // (10, 0) into the first dash, so the corner there gets a join.
        let (_, out) = dash(&path, &[35.0, 2.0], 0.0);
        assert_eq!(
            els(&out),
            [
                PathEl::MoveTo(p(7.0, 0.0)),
                PathEl::LineTo(p(10.0, 0.0)),
                PathEl::LineTo(p(10.0, 10.0)),
                PathEl::LineTo(p(0.0, 10.0)),
                PathEl::LineTo(p(0.0, 0.0)),
                PathEl::LineTo(p(5.0, 0.0)),
            ]
        );
        // Ending in a gap: the held-back first dash is drawn on its own.
        let (_, out) = dash(&path, &[15.0, 5.0], 0.0);
        assert_eq!(
            els(&out),
            [
                PathEl::MoveTo(p(0.0, 10.0)),
                PathEl::LineTo(p(0.0, 0.0)),
                PathEl::LineTo(p(5.0, 0.0)),
                PathEl::MoveTo(p(10.0, 0.0)),
                PathEl::LineTo(p(10.0, 10.0)),
                PathEl::LineTo(p(5.0, 10.0)),
            ]
        );
        // Starting in a gap (offset into it): nothing is held back.
        let (_, out) = dash(&path, &[15.0, 5.0], 17.0);
        assert_eq!(out.elements().next(), Some(PathEl::MoveTo(p(10.0, 3.0))));
    }

    #[test]
    fn curves_are_cut_exactly() {
        let mut path = Path::new();
        path.push_ellipse(p(0.0, 0.0), p(100.0, 100.0), crate::Direction::Clockwise);
        let m = measure(&path);
        let mut out = Path::new();
        assert_eq!(m.dash(&[10.0, 5.0], 0.0, 10_000, &mut out), Dashing::Dashed);
        // Every point stays on the circle (within the kappa error).
        for q in out.points() {
            assert!((q.length() - 50.0).abs() < 0.2, "{q:?}");
        }
        // Each full dash is 10 long.
        let mut dashes = Vec::new();
        let mut current = Path::new();
        for el in out.elements() {
            if matches!(el, PathEl::MoveTo(_)) && !current.is_empty() {
                dashes.push(core::mem::take(&mut current));
            }
            match el {
                PathEl::MoveTo(q) => current.move_to(q),
                PathEl::LineTo(q) => current.line_to(q),
                PathEl::CubicTo(a, b, c) => current.cubic_to(a, b, c),
                PathEl::Close => current.close(),
            }
        }
        for d in &dashes[..dashes.len() - 1] {
            let len = measure(d).length();
            assert!((len - 10.0).abs() < 0.02, "{len}");
        }
    }

    fn pattern() -> impl Strategy<Value = Vec<f32>> {
        prop::collection::vec(0.0f32..20.0, 1..6)
    }

    proptest! {
        /// The dashes cover exactly the pattern's share of the path.
        #[test]
        fn dashed_length_follows_the_pattern(
            len in 1.0f32..500.0,
            pat in pattern(),
            offset in -100.0f32..100.0,
        ) {
            prop_assume!(pat.iter().sum::<f32>() > 0.1);
            let (r, out) = dash(&line(len), &pat, offset);
            prop_assume!(r == Dashing::Dashed);
            // Expected: walk the pattern along [0, len].
            let full: Vec<f32> = if pat.len() % 2 == 1 { pat.iter().chain(pat.iter()).copied().collect() } else { pat.clone() };
            let period: f64 = full.iter().map(|&v| f64::from(v)).sum();
            let mut pos = -(f64::from(offset).rem_euclid(period));
            let mut i = 0;
            let mut on = 0.0f64;
            while pos < f64::from(len) {
                let next = pos + f64::from(full[i % full.len()]);
                if i % 2 == 0 {
                    on += (next.min(f64::from(len)) - pos.max(0.0)).max(0.0);
                }
                pos = next;
                i += 1;
            }
            let got: f64 = spans(&out).iter().map(|(a, b)| f64::from(b - a)).sum();
            prop_assert!((got - on).abs() < 1e-2, "{} vs {}", got, on);
            // Dashes are in order and inside the line.
            let s = spans(&out);
            for w in s.windows(2) {
                prop_assert!(w[0].1 <= w[1].0 + 1e-4);
            }
            prop_assert!(s.iter().all(|&(a, b)| a >= -1e-4 && b <= len + 1e-3 && a <= b + 1e-4));
        }
    }
}
