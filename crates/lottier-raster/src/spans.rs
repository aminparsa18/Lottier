//! Sparse coverage: sorted runs of equal coverage per row.

use alloc::vec::Vec;

/// A run of pixels on one row with the same coverage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    /// The first pixel's column.
    pub x: u32,
    /// The number of pixels, at least 1.
    pub len: u32,
    /// Coverage, 0 (none) to 255 (full); never 0 in a [`Spans`].
    pub coverage: u8,
}

/// The coverage of a shape as spans, row by row, for the rows from [`Spans::y_start`] to
/// [`Spans::y_end`].
///
/// On each row the spans are sorted by column, do not overlap, have non-zero coverage, and two
/// adjacent spans never have the same coverage (they are merged). Pixels outside every span have
/// no coverage. `clear` keeps the buffers, so a `Spans` reused for each fill stops allocating
/// once it is large enough.
#[derive(Clone, Debug, Default)]
pub struct Spans {
    y_start: u32,
    /// Index into `spans` where each row starts, plus one entry for the end of the last row:
    /// `rows.len()` is the number of rows plus one, or 0 when there are none.
    rows: Vec<u32>,
    spans: Vec<Span>,
}

impl Spans {
    /// An empty set of spans.
    pub fn new() -> Self {
        Self::default()
    }

    /// Removes every span, keeping the buffers.
    pub fn clear(&mut self) {
        self.y_start = 0;
        self.rows.clear();
        self.spans.clear();
    }

    /// Makes `self` a copy of `other`, reusing `self`'s buffers: once they are large enough,
    /// copying allocates nothing (`clone_from` would allocate every time).
    pub fn copy_from(&mut self, other: &Spans) {
        self.y_start = other.y_start;
        self.rows.clear();
        self.rows.extend_from_slice(&other.rows);
        self.spans.clear();
        self.spans.extend_from_slice(&other.spans);
    }

    /// True when no pixel has coverage.
    pub fn is_empty(&self) -> bool {
        self.spans.is_empty()
    }

    /// The first row that may have spans.
    pub fn y_start(&self) -> u32 {
        self.y_start
    }

    /// One past the last row that may have spans (equal to `y_start` when there are none).
    pub fn y_end(&self) -> u32 {
        let rows = u32::try_from(self.rows.len().saturating_sub(1)).unwrap_or(u32::MAX);
        self.y_start.saturating_add(rows)
    }

    /// The spans of row `y`, empty outside `y_start..y_end`.
    pub fn row(&self, y: u32) -> &[Span] {
        let Some(i) = y.checked_sub(self.y_start) else {
            return &[];
        };
        let i = i as usize;
        match (self.rows.get(i), self.rows.get(i + 1)) {
            (Some(&a), Some(&b)) => self.spans.get(a as usize..b as usize).unwrap_or(&[]),
            _ => &[],
        }
    }

    /// Each row from `y_start` to `y_end` with its spans (possibly none).
    pub fn rows(&self) -> impl Iterator<Item = (u32, &[Span])> + '_ {
        (self.y_start..self.y_end()).map(move |y| (y, self.row(y)))
    }

    /// The number of spans over all rows.
    pub fn span_count(&self) -> usize {
        self.spans.len()
    }

    /// Starts filling: rows will be pushed from `y_start` on.
    pub(crate) fn begin(&mut self, y_start: u32) {
        self.clear();
        self.y_start = y_start;
        self.rows.push(0);
    }

    /// Adds a run to the row being built, merging it with the previous run when they touch and
    /// have the same coverage. Zero coverage and zero length are ignored.
    pub(crate) fn push(&mut self, x: u32, len: u32, coverage: u8) {
        if coverage == 0 || len == 0 {
            return;
        }
        let row_start = self.rows.last().copied().unwrap_or(0) as usize;
        if self.spans.len() > row_start
            && let Some(last) = self.spans.last_mut()
            && last.coverage == coverage
            && last.x.saturating_add(last.len) == x
        {
            last.len = last.len.saturating_add(len);
            return;
        }
        self.spans.push(Span { x, len, coverage });
    }

    /// Ends the row being built.
    pub(crate) fn end_row(&mut self) {
        let end = u32::try_from(self.spans.len()).unwrap_or(u32::MAX);
        self.rows.push(end);
    }

    /// Drops empty rows at the end (and makes the whole set empty if no row has spans).
    pub(crate) fn finish(&mut self) {
        if self.spans.is_empty() {
            self.clear();
            return;
        }
        while self.rows.len() >= 2 {
            let n = self.rows.len();
            match (self.rows.get(n - 2), self.rows.get(n - 1)) {
                (Some(a), Some(b)) if a == b => {
                    self.rows.pop();
                }
                _ => break,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_from_makes_an_equal_copy() {
        let mut a = Spans::new();
        a.begin(5);
        a.push(1, 2, 10);
        a.end_row();
        a.push(4, 3, 255);
        a.end_row();
        a.finish();
        let mut b = Spans::new();
        b.begin(0);
        b.push(0, 9, 7);
        b.end_row();
        b.finish();
        b.copy_from(&a);
        assert_eq!((b.y_start(), b.y_end()), (a.y_start(), a.y_end()));
        for y in 0..10 {
            assert_eq!(b.row(y), a.row(y));
        }
    }

    #[test]
    fn push_merges_touching_equal_runs() {
        let mut s = Spans::new();
        s.begin(3);
        s.push(1, 2, 10);
        s.push(3, 4, 10); // touches, same coverage: merged
        s.push(7, 1, 20);
        s.push(9, 1, 20); // gap: kept apart
        s.push(10, 0, 20); // empty: ignored
        s.push(10, 5, 0); // no coverage: ignored
        s.end_row();
        s.push(0, 1, 10); // a new row never merges with the previous one
        s.end_row();
        s.end_row();
        s.finish();
        assert_eq!(s.y_start(), 3);
        assert_eq!(s.y_end(), 5);
        assert_eq!(
            s.row(3),
            &[
                Span {
                    x: 1,
                    len: 6,
                    coverage: 10
                },
                Span {
                    x: 7,
                    len: 1,
                    coverage: 20
                },
                Span {
                    x: 9,
                    len: 1,
                    coverage: 20
                },
            ]
        );
        assert_eq!(
            s.row(4),
            &[Span {
                x: 0,
                len: 1,
                coverage: 10
            }]
        );
        assert!(s.row(2).is_empty());
        assert!(s.row(5).is_empty());
        assert_eq!(s.rows().count(), 2);
    }

    #[test]
    fn no_spans_is_empty() {
        let mut s = Spans::new();
        s.begin(7);
        s.end_row();
        s.end_row();
        s.finish();
        assert!(s.is_empty());
        assert_eq!(s.y_start(), s.y_end());
        assert_eq!(s.rows().count(), 0);
    }
}
