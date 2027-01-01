//! A summary card for a `bench-compare` run: `summary.svg`, next to `report.md`.
//!
//! Grouped horizontal bars, lower is better. Bars and ratios are relative to one reference engine
//! (rlottie in the three-way run, the old commit in `--ab`), which always gets the same bar
//! length, so every other bar reads as "this much of the reference". Light and dark colours
//! follow `prefers-color-scheme`; every bar has a hover title, and the whole card a text
//! description for screen readers.

use std::fmt::Write as _;

use crate::live::{self, Memory, State, Summary};

const WIDTH: f64 = 800.0;
const LEFT: f64 = 28.0;
const RIGHT: f64 = 772.0;
/// Where bars start.
const ORIGIN: f64 = 224.0;
/// The reference engine's bar length, unless a longer bar would not fit.
const REF_LEN: f64 = 130.0;
/// The longest any bar may be, leaving room for its value and ratio.
const MAX_LEN: f64 = 380.0;
const BAR: f64 = 14.0;
const BAR_GAP: f64 = 2.0;

const STYLE: &str = r#"<style>
  svg { --surface:#fcfcfb; --border:#e4e3df; --ink:#0b0b0b; --ink-2:#52514e; --ink-3:#6f6e69; --grid:#d9d8d3; --s1:#2a78d6; --s2:#eb6834; --s3:#12866a; }
  @media (prefers-color-scheme: dark) { svg { --surface:#1a1a19; --border:#33332f; --ink:#f0efec; --ink-2:#c3c2b7; --ink-3:#9c9b92; --grid:#3a3a36; --s1:#3987e5; --s2:#d95926; --s3:#21a07f; } }
  text { font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Helvetica, Arial, sans-serif; fill: var(--ink); }
  .card { fill: var(--surface); stroke: var(--border); }
  .title { font-size: 20px; font-weight: 650; }
  .sub { font-size: 13px; fill: var(--ink-2); }
  .legend { font-size: 13px; fill: var(--ink-2); }
  .section { font-size: 14px; font-weight: 600; }
  .label { font-size: 13.5px; font-weight: 500; }
  .detail { font-size: 11.5px; fill: var(--ink-3); }
  .value { font-size: 12.5px; fill: var(--ink-2); font-variant-numeric: tabular-nums; }
  .ratio { font-weight: 600; fill: var(--ink); }
  .ratio2 { font-weight: 500; }
  .foot { font-size: 11px; fill: var(--ink-3); }
  .rule { stroke: var(--grid); stroke-width: 1; }
  .axis { stroke: var(--ink-3); stroke-width: 1; }
  .s1 { fill: var(--s1); }
  .s2 { fill: var(--s2); }
  .s3 { fill: var(--s3); }
</style>
"#;

/// What the run timed. The card's sections follow it: parsing has single files by size and memory,
/// rendering has the per-file ratio line and feature buckets whose ratios are per-file medians.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Parse,
    Render,
}

/// The card's words: a title, a subtitle, an optional note above the footer, and the footer.
pub struct Text<'a> {
    pub title: &'a str,
    pub subtitle: &'a str,
    pub note: &'a str,
    pub footer: &'a str,
}

/// One bar group: a label, a detail line, and a value per series (`None`: not loaded).
struct Group {
    label: String,
    detail: String,
    unit: Unit,
    values: Vec<Option<f64>>,
    /// Text after each series' value in place of its ratio to the reference (`None`: that ratio).
    ratio_text: Option<Vec<String>>,
}

impl Group {
    fn new(label: String, detail: String, unit: Unit, values: Vec<Option<f64>>) -> Group {
        Group {
            label,
            detail,
            unit,
            values,
            ratio_text: None,
        }
    }
}

struct Section {
    title: String,
    /// Lines of text under the title, before the groups.
    lines: Vec<Line>,
    groups: Vec<Group>,
}

/// A line of text: a bold part, then the rest.
struct Line {
    head: String,
    rest: String,
}

#[derive(Clone, Copy)]
enum Unit {
    /// Nanoseconds, shown as µs or ms.
    Time,
    /// Bytes, shown as KB or MB.
    Bytes,
    /// A plain number.
    Count,
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// `1,234`
fn thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// Formats `v` in the unit that suits `scale` (the group's largest value), so one group never
/// mixes µs and ms.
fn format_value(v: f64, scale: f64, unit: Unit) -> String {
    match unit {
        Unit::Time => {
            let us = v / 1e3;
            if scale / 1e3 >= 10_000.0 {
                format!("{:.1} ms", us / 1e3)
            } else if us < 10.0 {
                format!("{us:.1} µs")
            } else {
                format!("{} µs", thousands(us.round() as u64))
            }
        }
        Unit::Bytes if scale >= 10e6 => format!("{:.1} MB", v / 1e6),
        Unit::Bytes if scale >= 1e6 => format!("{:.2} MB", v / 1e6),
        Unit::Bytes => format!("{:.1} KB", v / 1e3),
        Unit::Count => thousands(v.round() as u64),
    }
}

/// Shortens `s` to `max` characters, ending in `…`.
fn ellipsize(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let head: String = s.chars().take(max.saturating_sub(1)).collect();
        format!("{head}…")
    }
}

/// "2.3× faster", "6% slower", "same" (ratio = this / reference); "fewer" and "more" for counts,
/// "less" and "more" for bytes.
fn format_ratio(r: f64, unit: Unit) -> String {
    let (below, above) = match unit {
        Unit::Time => ("faster", "slower"),
        Unit::Bytes => ("less", "more"),
        Unit::Count => ("fewer", "more"),
    };
    if !r.is_finite() || r <= 0.0 {
        return String::new();
    }
    if (r - 1.0).abs() < 0.005 {
        return "same".into();
    }
    if r < 1.0 {
        let factor = 1.0 / r;
        if factor >= 1.1 {
            format!("{factor:.1}× {below}")
        } else {
            format!("{:.0}% {below}", (1.0 - r) * 100.0)
        }
    } else if r >= 1.1 {
        format!("{r:.1}× {above}")
    } else {
        format!("{:.0}% {above}", (r - 1.0) * 100.0)
    }
}

/// A bar with a rounded right end.
fn bar_path(x: f64, y: f64, len: f64) -> String {
    let len = len.max(1.0);
    let r = 4.0_f64.min(len / 2.0);
    let x2 = x + len;
    format!(
        "M{x},{y}H{:.1}Q{x2:.1},{y} {x2:.1},{:.1}V{:.1}Q{x2:.1},{:.1} {:.1},{:.1}H{x}Z",
        x2 - r,
        y + r,
        y + BAR - r,
        y + BAR,
        x2 - r,
        y + BAR
    )
}

fn median_of(mut v: Vec<f64>) -> Option<f64> {
    v.sort_by(f64::total_cmp);
    live::median(&v)
}

/// An engine's name as the card writes it in sentences: "Lottier" for the subject's label.
fn engine_name(name: &str) -> String {
    if name == "lottier" {
        "Lottier".into()
    } else {
        name.into()
    }
}

/// "Lottier / rlottie: median 0.878 (95% interval 0.790-0.965), total 0.574; Lottier slower on 93
/// of 271 files", as docs/benchmarks.md writes the render summary.
fn versus_line(subject: &str, other: &str, v: &live::Versus) -> Line {
    let interval =
        v.ci.map(|(m, _)| format!(" (95% interval {:.3}-{:.3})", m.lo, m.hi))
            .unwrap_or_default();
    Line {
        head: format!("{subject} / {other}: median {:.3}", v.median),
        rest: format!(
            "{interval}, total {:.3}; {subject} slower on {} of {} files",
            v.total, v.slower, v.n
        ),
    }
}

/// Builds the card. `order` lists columns top to bottom; the last is the reference.
pub fn summary(state: &State, s: &Summary, mode: Mode, text: &Text) -> Option<String> {
    let n = state.columns.len();
    if n < 2 || s.common.is_empty() {
        return None;
    }
    let reference = if state.columns.iter().any(|c| c == "rlottie") {
        state.columns.iter().position(|c| c == "rlottie")?
    } else if let Some(old) = state.columns.iter().position(|c| c == "old") {
        old
    } else {
        (0..n).rev().find(|&c| c != state.subject)?
    };
    let mut order = vec![state.subject];
    order.extend((0..n).filter(|&c| c != state.subject && c != reference));
    order.push(reference);
    let class_of = |i: usize| match i {
        0 => "s1",
        _ if i + 1 == order.len() => "s2",
        _ => "s3",
    };
    let col_name = |c: usize| engine_name(state.columns.get(c).map_or("", String::as_str));

    let ns = |c: usize, p: &str| -> Option<f64> {
        let x = state.best.get(c)?.get(p)?;
        x.ok.then_some(x.ns as f64)
    };
    let mut sections = Vec::new();

    let rendering = mode == Mode::Render;
    // Rendering: the per-file ratio, the figure docs/benchmarks.md leads with. Against the
    // reference first, then the others.
    if rendering {
        let mut lines = Vec::new();
        for &c in order.iter().skip(1).rev() {
            if let Some(v) = s.versus.iter().find(|v| v.col == c) {
                lines.push(versus_line(&col_name(state.subject), &col_name(c), v));
            }
        }
        if !lines.is_empty() {
            sections.push(Section {
                title: format!(
                    "Per file, steady frame (below 1: {} is faster)",
                    col_name(state.subject)
                ),
                lines,
                groups: Vec::new(),
            });
        }
    }

    // Total.
    let mut totals = vec![Group::new(
        format!("{} files", thousands(s.common.len() as u64)),
        if rendering {
            "steady frame, sum over files".to_string()
        } else {
            format!("all load, {:.1} MB", s.common_bytes as f64 / 1e6)
        },
        Unit::Time,
        order
            .iter()
            .map(|&c| s.totals.get(c).copied().flatten().map(|t| t as f64))
            .collect(),
    )];
    if rendering {
        totals.push(Group::new(
            format!("{} files", thousands(s.common.len() as u64)),
            "first frame, sum over files".to_string(),
            Unit::Time,
            order
                .iter()
                .map(|&c| live::first_total(state, c, &s.common).map(|t| t as f64))
                .collect(),
        ));
    }
    sections.push(Section {
        title: if rendering {
            "Total render time"
        } else {
            "Total parse time"
        }
        .into(),
        lines: Vec::new(),
        groups: totals,
    });

    // By size (parsing) or feature (rendering): median file time per engine. The ratios: of
    // those medians (parsing); the median of the subject's per-file ratio to the reference, on
    // the subject's bar only (rendering, as docs/benchmarks.md's feature table).
    let size = |p: &str| {
        state
            .best
            .get(state.subject)
            .and_then(|b| b.get(p))
            .map_or(0, |x| x.bytes)
    };
    let ref_versus = s.versus.iter().find(|v| v.col == reference);
    let mut groups = Vec::new();
    for (b, name) in state.buckets.iter().enumerate() {
        let files: Vec<&String> = s
            .common
            .iter()
            .filter(|p| state.in_bucket(b, p, size(p)))
            .collect();
        if files.is_empty() {
            continue;
        }
        let values = order
            .iter()
            .map(|&c| median_of(files.iter().filter_map(|p| ns(c, p)).collect()))
            .collect();
        let mut group = Group::new(
            name.to_string(),
            format!(
                "{} files, median {}",
                files.len(),
                if rendering {
                    "steady frame"
                } else {
                    "file time"
                }
            ),
            Unit::Time,
            values,
        );
        if rendering {
            let per_file = ref_versus
                .and_then(|v| v.buckets.get(b))
                .and_then(|&(_, m)| m)
                .map(|m| format!("median ratio {m:.3}"))
                .unwrap_or_default();
            let mut texts = vec![String::new(); order.len()];
            if let Some(t) = texts.first_mut() {
                *t = per_file;
            }
            group.ratio_text = Some(texts);
        }
        groups.push(group);
    }
    sections.push(Section {
        title: if rendering {
            format!(
                "Typical file, by feature (ratio: {} / {} per file, median)",
                col_name(state.subject),
                col_name(reference)
            )
        } else {
            "Typical file, by size".into()
        },
        lines: Vec::new(),
        groups,
    });

    // Single files, parsing only: smallest, median size, largest of the common files. (For
    // rendering a single file's ratio says little: the per-file line above stands for them.)
    if !rendering {
        let mut by_size: Vec<&String> = s.common.iter().collect();
        by_size.sort_by_key(|p| size(p));
        let picks = [
            ("Smallest", by_size.first()),
            ("Median size", by_size.get(by_size.len() / 2)),
            ("Largest", by_size.last()),
        ];
        let mut groups = Vec::new();
        for (label, p) in picks {
            let Some(p) = p else { continue };
            let short = state.short(p);
            let name = short.rsplit('/').next().unwrap_or(short);
            groups.push(Group::new(
                label.to_string(),
                format!("{}, {:.1} KB", ellipsize(name, 22), size(p) as f64 / 1e3),
                Unit::Time,
                order.iter().map(|&c| ns(c, p)).collect(),
            ));
        }
        sections.push(Section {
            title: "Single files".into(),
            lines: Vec::new(),
            groups,
        });
    }

    // Heap use of one parse per file, when it was counted.
    if state.memory.iter().any(|m| !m.is_empty()) {
        let median = |f: fn(&Memory) -> u64| {
            order
                .iter()
                .map(|&c| live::memory_median(state, c, &s.common, f))
                .collect()
        };
        sections.push(Section {
            title: "Memory while parsing".into(),
            lines: Vec::new(),
            groups: vec![
                Group::new(
                    "Allocations".into(),
                    format!("{} files, total", thousands(s.common.len() as u64)),
                    Unit::Count,
                    order
                        .iter()
                        .map(|&c| {
                            live::memory_total(state, c, &s.common, |m| m.calls).map(|n| n as f64)
                        })
                        .collect(),
                ),
                Group::new(
                    "Allocations".into(),
                    "median file".into(),
                    Unit::Count,
                    median(|m| m.calls),
                ),
                Group::new(
                    "Peak heap memory".into(),
                    "median file".into(),
                    Unit::Bytes,
                    median(|m| m.peak),
                ),
            ],
        });
    }

    Some(render(&state.columns, &order, class_of, &sections, text))
}

/// A size card (`cargo xtask size-compare`): one bar group per platform, in bytes, lower is
/// better. `columns` top to bottom, the last the reference the ratios are to; `groups` are
/// (label, detail, one value per column).
pub fn sizes(
    columns: &[String],
    groups: &[(String, String, Vec<Option<f64>>)],
    text: &Text,
) -> String {
    let order: Vec<usize> = (0..columns.len()).collect();
    let n = order.len();
    let class_of = move |i: usize| match i {
        0 => "s1",
        _ if i + 1 == n => "s2",
        _ => "s3",
    };
    let sections = [Section {
        title: "Library size".into(),
        lines: Vec::new(),
        groups: groups
            .iter()
            .map(|(label, detail, values)| {
                Group::new(label.clone(), detail.clone(), Unit::Bytes, values.clone())
            })
            .collect(),
    }];
    render(columns, &order, class_of, &sections, text)
}

fn render(
    columns: &[String],
    order: &[usize],
    class_of: impl Fn(usize) -> &'static str,
    sections: &[Section],
    text: &Text,
) -> String {
    let Text {
        title,
        subtitle,
        note,
        footer,
    } = text;
    let name = |c: usize| columns.get(c).map_or("", String::as_str);
    let group_h = order.len() as f64 * (BAR + BAR_GAP) + 22.0;
    let mut body = String::new();
    let mut desc = Vec::new();
    let mut y = 130.0;
    for section in sections {
        let _ = writeln!(
            body,
            "<line class=\"rule\" x1=\"{LEFT}\" x2=\"{RIGHT}\" y1=\"{y}\" y2=\"{y}\"/>"
        );
        let _ = writeln!(
            body,
            "<text class=\"section\" x=\"{LEFT}\" y=\"{}\">{}</text>",
            y + 24.0,
            esc(&section.title)
        );
        for (k, line) in section.lines.iter().enumerate() {
            let _ = writeln!(
                body,
                "<text class=\"value\" x=\"{LEFT}\" y=\"{}\"><tspan class=\"ratio\">{}</tspan>{}</text>",
                y + 48.0 + k as f64 * 20.0,
                esc(&line.head),
                esc(&line.rest)
            );
            desc.push(format!("{}{}", line.head, line.rest));
        }
        let lines_h = section.lines.len() as f64 * 20.0;
        if section.groups.is_empty() {
            y += 42.0 + lines_h;
            continue;
        }
        let top = y + 42.0 + lines_h;
        let mut gy = top;
        for g in &section.groups {
            let refv = g.values.last().copied().flatten();
            let max = g.values.iter().flatten().copied().fold(0.0, f64::max);
            // The reference gets REF_LEN unless that would push the longest bar past MAX_LEN.
            let scale = match refv {
                Some(r) if r > 0.0 => (REF_LEN / r).min(MAX_LEN / max.max(1.0)),
                _ => MAX_LEN / max.max(1.0),
            };
            let _ = writeln!(
                body,
                "<text class=\"label\" x=\"{LEFT}\" y=\"{}\">{}</text><text class=\"detail\" x=\"{LEFT}\" y=\"{}\">{}</text>",
                gy + 12.0,
                esc(&g.label),
                gy + 29.0,
                esc(&g.detail)
            );
            let mut parts = Vec::new();
            for (i, &c) in order.iter().enumerate() {
                let by = gy + i as f64 * (BAR + BAR_GAP);
                let is_ref = i + 1 == order.len();
                let Some(v) = g.values.get(i).copied().flatten() else {
                    let _ = writeln!(
                        body,
                        "<text class=\"value\" x=\"{}\" y=\"{}\">{}: not loaded</text>",
                        ORIGIN + 8.0,
                        by + 11.5,
                        esc(name(c))
                    );
                    continue;
                };
                let value = format_value(v, max, g.unit);
                let ratio = refv.filter(|&r| r > 0.0).map(|r| v / r);
                let ratio_text = if let Some(texts) = &g.ratio_text {
                    texts.get(i).cloned().unwrap_or_default()
                } else if is_ref {
                    String::new()
                } else {
                    ratio.map(|r| format_ratio(r, g.unit)).unwrap_or_default()
                };
                let len = v * scale;
                let tspan = if ratio_text.is_empty() {
                    String::new()
                } else {
                    let cls = if i == 0 { "ratio" } else { "ratio2" };
                    format!(
                        "<tspan class=\"{cls}\" dx=\"8\">{}</tspan>",
                        esc(&ratio_text)
                    )
                };
                let _ = writeln!(
                    body,
                    "<g><title>{}, {}: {value}</title><path class=\"{}\" d=\"{}\"/><text class=\"value\" x=\"{:.1}\" y=\"{}\">{value}{tspan}</text></g>",
                    esc(&g.label),
                    esc(name(c)),
                    class_of(i),
                    bar_path(ORIGIN, by, len),
                    ORIGIN + len + 8.0,
                    by + 11.5
                );
                parts.push(format!("{} {value}", name(c)));
            }
            desc.push(format!("{}: {}", g.label, parts.join(", ")));
            gy += group_h;
        }
        let _ = writeln!(
            body,
            "<line class=\"axis\" x1=\"{ORIGIN}\" x2=\"{ORIGIN}\" y1=\"{}\" y2=\"{}\"/>",
            top - 5.0,
            gy - group_h + order.len() as f64 * (BAR + BAR_GAP) + 3.0
        );
        y = gy - 12.0;
    }
    let _ = writeln!(
        body,
        "<line class=\"rule\" x1=\"{LEFT}\" x2=\"{RIGHT}\" y1=\"{y}\" y2=\"{y}\"/>"
    );
    if !note.is_empty() {
        y += 18.0;
        let _ = writeln!(
            body,
            "<text class=\"foot\" x=\"{LEFT}\" y=\"{}\">{}</text>",
            y + 4.0,
            esc(note)
        );
    }
    let _ = writeln!(
        body,
        "<text class=\"foot\" x=\"{LEFT}\" y=\"{}\">{}</text>",
        y + 22.0,
        esc(footer)
    );
    let height = y + 44.0;

    let mut svg = String::new();
    let _ = writeln!(
        svg,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{WIDTH}\" height=\"{height}\" viewBox=\"0 0 {WIDTH} {height}\" role=\"img\" aria-labelledby=\"t d\">"
    );
    let _ = writeln!(svg, "<title id=\"t\">{}</title>", esc(title));
    let _ = writeln!(svg, "<desc id=\"d\">{}</desc>", esc(&desc.join("; ")));
    svg.push_str(STYLE);
    let _ = writeln!(
        svg,
        "<rect class=\"card\" x=\"0.5\" y=\"0.5\" width=\"{}\" height=\"{}\" rx=\"12\"/>",
        WIDTH - 1.0,
        height - 1.0
    );
    let _ = writeln!(
        svg,
        "<text class=\"title\" x=\"{LEFT}\" y=\"46\">{}</text>",
        esc(title)
    );
    let _ = writeln!(
        svg,
        "<text class=\"sub\" x=\"{LEFT}\" y=\"68\">{}</text>",
        esc(subtitle)
    );
    // Legend, top to bottom order.
    let mut x = LEFT;
    for (i, &c) in order.iter().enumerate() {
        let label = name(c);
        let _ = writeln!(
            svg,
            "<rect class=\"{}\" x=\"{x:.1}\" y=\"84\" width=\"12\" height=\"12\" rx=\"3\"/><text class=\"legend\" x=\"{:.1}\" y=\"94\">{}</text>",
            class_of(i),
            x + 18.0,
            esc(label)
        );
        // About 7.4 px per character at 13 px.
        x += 18.0 + label.chars().count() as f64 * 7.4 + 28.0;
    }
    svg.push_str(&body);
    svg.push_str("</svg>\n");
    svg
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ratio_wording() {
        assert_eq!(format_ratio(0.5, Unit::Time), "2.0× faster");
        assert_eq!(format_ratio(0.95, Unit::Time), "5% faster");
        assert_eq!(format_ratio(1.0, Unit::Time), "same");
        assert_eq!(format_ratio(1.06, Unit::Time), "6% slower");
        assert_eq!(format_ratio(1.62, Unit::Time), "1.6× slower");
        assert_eq!(format_ratio(0.5, Unit::Count), "2.0× fewer");
        assert_eq!(format_ratio(0.95, Unit::Bytes), "5% less");
        assert_eq!(format_ratio(1.62, Unit::Bytes), "1.6× more");
    }

    /// Two engines, three files; Lottier twice as fast on two, slower on the third.
    fn sample_state(render: bool) -> State {
        let mut state = State::new(
            "three-way".into(),
            vec!["lottier".into(), "rlottie".into()],
            0,
            1,
        );
        let files = ["a.json", "b.json", "c.json"];
        state.files = files.iter().map(|f| f.to_string()).collect();
        if render {
            state.what = "render";
            state.buckets = vec!["plain shapes".into(), "masks".into()];
            state.bucket_of = files.iter().map(|f| (f.to_string(), 1)).collect();
        }
        for (f, (l, r)) in files.iter().zip([(100, 200), (300, 600), (900, 600)]) {
            for (col, ns) in [(0, l), (1, r)] {
                let s = live::Sample {
                    bytes: 1_000,
                    ok: true,
                    ns: ns * 1_000,
                    median_ns: ns * 1_000,
                    round_worst: ns * 1_000,
                };
                state.best[col].insert(f.to_string(), s);
                state.first[col].insert(f.to_string(), s);
            }
        }
        state
    }

    fn card_text(mode: Mode) -> String {
        let state = sample_state(mode == Mode::Render);
        let s = live::summarize(&state, false);
        let text = Text {
            title: "t",
            subtitle: "s",
            note: "",
            footer: "f",
        };
        summary(&state, &s, mode, &text).unwrap_or_default()
    }

    #[test]
    fn render_card_text() {
        let svg = card_text(Mode::Render);
        // The per-file ratio line: median of 0.5, 0.5, 1.5.
        assert!(svg.contains(
            "<tspan class=\"ratio\">Lottier / rlottie: median 0.500</tspan>, total 0.929; \
             Lottier slower on 1 of 3 files"
        ));
        assert!(svg.contains("Per file, steady frame (below 1: Lottier is faster)"));
        // Feature buckets: the per-file median ratio on Lottier's bar only, not 300/600.
        assert!(
            svg.contains("Typical file, by feature (ratio: Lottier / rlottie per file, median)")
        );
        assert!(svg.contains("median ratio 0.500"));
        assert!(!svg.contains("2.0× faster"));
        assert!(!svg.contains("Single files") && !svg.contains("Median size"));
    }

    #[test]
    fn parse_card_text() {
        let svg = card_text(Mode::Parse);
        assert!(svg.contains("Single files") && svg.contains("Median size"));
        assert!(svg.contains("Typical file, by size"));
        // Ratio of the medians, as before.
        assert!(svg.contains("2.0× faster"));
        assert!(!svg.contains("Per file") && !svg.contains("median ratio"));
    }

    #[test]
    fn size_card_text() {
        let columns = ["lottier", "tlottie", "rlottie"].map(String::from);
        let groups = [(
            "Android arm64-v8a".to_string(),
            "stripped .so".to_string(),
            vec![Some(1_000_000.0), Some(800_000.0), Some(500_000.0)],
        )];
        let text = Text {
            title: "t",
            subtitle: "s",
            note: "n",
            footer: "f",
        };
        let svg = sizes(&columns, &groups, &text);
        // Ratios to the last column, rlottie; none on its own bar.
        assert!(svg.contains("1.00 MB<tspan class=\"ratio\" dx=\"8\">2.0× more</tspan>"));
        assert!(svg.contains("0.80 MB<tspan class=\"ratio2\" dx=\"8\">1.6× more</tspan>"));
        assert!(svg.contains("0.50 MB</text>"));
        assert!(
            svg.contains("Android arm64-v8a: lottier 1.00 MB, tlottie 0.80 MB, rlottie 0.50 MB")
        );
    }

    #[test]
    fn values() {
        assert_eq!(format_value(139_103.0, 139_103.0, Unit::Count), "139,103");
        assert_eq!(format_value(51_200.0, 90_000.0, Unit::Bytes), "51.2 KB");
        assert_eq!(format_value(9e6, 12e6, Unit::Bytes), "9.0 MB");
        // Between 1 and 10 MB: two decimals, not "1029.3 KB".
        assert_eq!(
            format_value(1_029_328.0, 1_029_328.0, Unit::Bytes),
            "1.03 MB"
        );
        assert_eq!(format_value(730_576.0, 1_029_328.0, Unit::Bytes), "0.73 MB");
        assert_eq!(format_value(3_040.0, 3_040.0, Unit::Time), "3.0 µs");
        assert_eq!(
            format_value(1_437_000.0, 1_437_000.0, Unit::Time),
            "1,437 µs"
        );
        assert_eq!(
            format_value(157_700_000.0, 157_700_000.0, Unit::Time),
            "157.7 ms"
        );
        // One unit per group: the largest value decides.
        assert_eq!(
            format_value(8_355_000.0, 38_600_000.0, Unit::Time),
            "8.4 ms"
        );
        assert_eq!(
            ellipsize("E Interpolation_All_01_1920x1080.json", 22),
            "E Interpolation_All_0…"
        );
        assert_eq!(esc("a<b&\"c\""), "a&lt;b&amp;&quot;c&quot;");
    }
}
