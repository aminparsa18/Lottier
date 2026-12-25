//! Text layers (`t`), fonts and glyph outlines.

use alloc::string::String;
use alloc::vec::Vec;

use serde::de::MapAccess;

use super::shape::ShapeList;
use super::{Ctx, FromMap, OneOrMany, fields, skip, value};
use crate::model::{
    Color, Font, Glyph, Property, TextAnimator, TextData, TextDocument, TextKeyframe,
    TextPathOptions, TextSelector, TextStyle, Vec2,
};
use crate::report::Feature;

/// The `t` object of a text layer.
#[derive(Default)]
pub(crate) struct RawText {
    documents: Vec<TextKeyframe>,
    path: Option<TextPathOptions>,
    more: Option<MoreOptions>,
    animators: Vec<TextAnimator>,
}

impl RawText {
    pub fn build(self, cx: &mut Ctx) -> TextData {
        if self.path.as_ref().is_some_and(|p| p.mask.is_some()) {
            cx.feature(Feature::TextPath);
        }
        if !self.animators.is_empty() {
            cx.feature(Feature::TextAnimators);
        }
        let more = self.more.unwrap_or_default();
        TextData {
            documents: self.documents,
            path: self.path,
            alignment: more.alignment,
            grouping: more.grouping,
            animators: self.animators,
        }
    }
}

impl FromMap for RawText {
    const EXPECTING: &'static str = "text data";
    fn from_map<'de, A: MapAccess<'de>>(cx: &mut Ctx, mut map: A) -> Result<Self, A::Error> {
        let mut t = Self::default();
        fields(cx, &mut map, |cx, map, key| {
            match key {
                "d" => {
                    t.documents = value::<Option<Documents>, _>(cx, map)?
                        .unwrap_or_default()
                        .0
                }
                "p" => t.path = value(cx, map)?,
                "m" => t.more = value(cx, map)?,
                "a" => t.animators = value(cx, map)?,
                _ => skip(map)?,
            }
            Ok(())
        })?;
        Ok(t)
    }
}

/// `t.d`: `{"k": [{"s": document, "t": time}, ...]}`, or (exporters before 4.4.14) the
/// document itself.
#[derive(Default)]
struct Documents(Vec<TextKeyframe>);

impl FromMap for Documents {
    const EXPECTING: &'static str = "text documents";
    fn from_map<'de, A: MapAccess<'de>>(cx: &mut Ctx, mut map: A) -> Result<Self, A::Error> {
        let mut keyframes = None;
        let mut legacy = TextDocument::default();
        let mut has_legacy = false;
        fields(cx, &mut map, |cx, map, key| {
            match key {
                "k" => keyframes = Some(value::<Vec<TextKeyframe>, _>(cx, map)?),
                "x" | "sid" | "a" => skip(map)?,
                _ => {
                    if document_key(cx, map, key, &mut legacy)? {
                        has_legacy = true;
                    } else {
                        skip(map)?;
                    }
                }
            }
            Ok(())
        })?;
        let mut docs = keyframes.unwrap_or_default();
        if docs.is_empty() && has_legacy {
            docs.push(TextKeyframe {
                time: 0.0,
                document: legacy,
            });
        }
        Ok(Self(docs))
    }
}

impl FromMap for TextKeyframe {
    const EXPECTING: &'static str = "a text keyframe";
    fn from_map<'de, A: MapAccess<'de>>(cx: &mut Ctx, mut map: A) -> Result<Self, A::Error> {
        cx.count(crate::options::Limit::Keyframes, 1)?;
        let mut k = TextKeyframe::default();
        fields(cx, &mut map, |cx, map, key| {
            match key {
                "s" => k.document = value(cx, map)?,
                "t" => k.time = value(cx, map)?,
                _ => skip(map)?,
            }
            Ok(())
        })?;
        Ok(k)
    }
}

impl FromMap for TextDocument {
    const EXPECTING: &'static str = "a text document";
    fn from_map<'de, A: MapAccess<'de>>(cx: &mut Ctx, mut map: A) -> Result<Self, A::Error> {
        let mut d = TextDocument::default();
        fields(cx, &mut map, |cx, map, key| {
            if !document_key(cx, map, key, &mut d)? {
                skip(map)?;
            }
            Ok(())
        })?;
        Ok(d)
    }
}

/// Reads one text document key; returns false (without reading the value) for other keys.
fn document_key<'de, A: MapAccess<'de>>(
    cx: &mut Ctx,
    map: &mut A,
    key: &str,
    d: &mut TextDocument,
) -> Result<bool, A::Error> {
    match key {
        "t" => d.text = value::<Option<String>, _>(cx, map)?.unwrap_or_default(),
        "f" => d.font = value::<Option<String>, _>(cx, map)?.unwrap_or_default(),
        "s" => d.size = value(cx, map)?,
        "fc" => d.fill_color = static_color(value(cx, map)?),
        "sc" => d.stroke_color = static_color(value(cx, map)?),
        "sw" => d.stroke_width = value(cx, map)?,
        "of" => d.stroke_over_fill = value(cx, map)?,
        "lh" => d.line_height = value(cx, map)?,
        "tr" => d.tracking = value(cx, map)?,
        "ls" => d.baseline_shift = value(cx, map)?,
        "j" => d.justify = value(cx, map)?,
        "ca" => d.caps = value(cx, map)?,
        "sz" => d.box_size = static_vec2(value(cx, map)?),
        "ps" => d.box_position = static_vec2(value(cx, map)?),
        _ => return Ok(false),
    }
    Ok(true)
}

fn static_color(p: Option<Property<Color>>) -> Option<Color> {
    p.map(|p| p.values().first().copied().unwrap_or_default())
}

fn static_vec2(p: Option<Property<Vec2>>) -> Option<Vec2> {
    p.map(|p| p.values().first().copied().unwrap_or_default())
}

impl FromMap for TextPathOptions {
    const EXPECTING: &'static str = "text path options";
    fn from_map<'de, A: MapAccess<'de>>(cx: &mut Ctx, mut map: A) -> Result<Self, A::Error> {
        let mut p = Self::default();
        fields(cx, &mut map, |cx, map, key| {
            match key {
                "m" => p.mask = value(cx, map)?,
                "f" => p.first_margin = value(cx, map)?,
                "l" => p.last_margin = value(cx, map)?,
                "r" => p.reverse = value(cx, map)?,
                "a" => p.force_alignment = value(cx, map)?,
                "p" => p.perpendicular = value(cx, map)?,
                _ => skip(map)?,
            }
            Ok(())
        })?;
        Ok(p)
    }
}

#[derive(Default)]
struct MoreOptions {
    alignment: Option<Property<Vec2>>,
    grouping: i64,
}

impl FromMap for MoreOptions {
    const EXPECTING: &'static str = "text options";
    fn from_map<'de, A: MapAccess<'de>>(cx: &mut Ctx, mut map: A) -> Result<Self, A::Error> {
        let mut m = Self::default();
        fields(cx, &mut map, |cx, map, key| {
            match key {
                "a" => m.alignment = value(cx, map)?,
                "g" => m.grouping = value::<Option<i64>, _>(cx, map)?.unwrap_or(0),
                _ => skip(map)?,
            }
            Ok(())
        })?;
        Ok(m)
    }
}

impl FromMap for TextAnimator {
    const EXPECTING: &'static str = "a text animator";
    fn from_map<'de, A: MapAccess<'de>>(cx: &mut Ctx, mut map: A) -> Result<Self, A::Error> {
        let mut a = Self::default();
        fields(cx, &mut map, |cx, map, key| {
            match key {
                "nm" => a.name = value(cx, map)?,
                "s" => a.selectors = value::<OneOrMany<TextSelector>, _>(cx, map)?.0,
                "a" => a.style = value::<Option<TextStyle>, _>(cx, map)?.unwrap_or_default(),
                _ => skip(map)?,
            }
            Ok(())
        })?;
        Ok(a)
    }
}

impl FromMap for TextSelector {
    const EXPECTING: &'static str = "a text selector";
    fn from_map<'de, A: MapAccess<'de>>(cx: &mut Ctx, mut map: A) -> Result<Self, A::Error> {
        let mut s = Self::default();
        fields(cx, &mut map, |cx, map, key| {
            match key {
                "s" => s.start = value(cx, map)?,
                "e" => s.end = value(cx, map)?,
                "o" => s.offset = value(cx, map)?,
                "a" => s.amount = value(cx, map)?,
                "xe" => s.max_ease = value(cx, map)?,
                "ne" => s.min_ease = value(cx, map)?,
                "sm" => s.smoothness = value(cx, map)?,
                "b" => s.based_on = value::<Option<i64>, _>(cx, map)?.unwrap_or(1),
                "sh" => s.shape = value::<Option<i64>, _>(cx, map)?.unwrap_or(1),
                "r" => s.units = value::<Option<i64>, _>(cx, map)?.unwrap_or(1),
                "rn" => s.randomize = value(cx, map)?,
                "x" => {
                    if value::<Option<String>, _>(cx, map)?.is_some_and(|x| !x.trim().is_empty()) {
                        cx.feature(Feature::Expressions);
                        cx.report.expression_count = cx.report.expression_count.saturating_add(1);
                    }
                }
                _ => skip(map)?,
            }
            Ok(())
        })?;
        Ok(s)
    }
}

impl FromMap for TextStyle {
    const EXPECTING: &'static str = "a text style";
    fn from_map<'de, A: MapAccess<'de>>(cx: &mut Ctx, mut map: A) -> Result<Self, A::Error> {
        let mut s = Self::default();
        fields(cx, &mut map, |cx, map, key| {
            match key {
                "a" => s.anchor = value(cx, map)?,
                "p" => s.position = value(cx, map)?,
                "s" => s.scale = value(cx, map)?,
                "r" => s.rotation = value(cx, map)?,
                "sk" => s.skew = value(cx, map)?,
                "sa" => s.skew_axis = value(cx, map)?,
                "o" => s.opacity = value(cx, map)?,
                "fc" => s.fill_color = value(cx, map)?,
                "sc" => s.stroke_color = value(cx, map)?,
                "sw" => s.stroke_width = value(cx, map)?,
                "fh" => s.fill_hue = value(cx, map)?,
                "fs" => s.fill_saturation = value(cx, map)?,
                "fb" => s.fill_brightness = value(cx, map)?,
                "t" => s.tracking = value(cx, map)?,
                "rx" | "ry" | "rz" => {
                    cx.feature(Feature::ThreeD);
                    skip(map)?;
                }
                _ => skip(map)?,
            }
            Ok(())
        })?;
        Ok(s)
    }
}

/// `fonts`: `{"list": [...]}`.
pub(crate) struct FontList(pub Vec<Font>);

impl FromMap for FontList {
    const EXPECTING: &'static str = "a font list";
    fn from_map<'de, A: MapAccess<'de>>(cx: &mut Ctx, mut map: A) -> Result<Self, A::Error> {
        let mut list = Vec::new();
        fields(cx, &mut map, |cx, map, key| {
            match key {
                "list" => list = value(cx, map)?,
                _ => skip(map)?,
            }
            Ok(())
        })?;
        Ok(Self(list))
    }
}

impl FromMap for Font {
    const EXPECTING: &'static str = "a font";
    fn from_map<'de, A: MapAccess<'de>>(cx: &mut Ctx, mut map: A) -> Result<Self, A::Error> {
        let mut f = Self::default();
        fields(cx, &mut map, |cx, map, key| {
            match key {
                "fName" => f.name = value::<Option<String>, _>(cx, map)?.unwrap_or_default(),
                "fFamily" => f.family = value::<Option<String>, _>(cx, map)?.unwrap_or_default(),
                "fStyle" => f.style = value::<Option<String>, _>(cx, map)?.unwrap_or_default(),
                "fPath" => f.path = value(cx, map)?,
                "fWeight" => f.weight = value(cx, map)?,
                "ascent" => f.ascent = value(cx, map)?,
                "origin" => f.origin = value(cx, map)?,
                "fClass" => f.class = value(cx, map)?,
                _ => skip(map)?,
            }
            Ok(())
        })?;
        Ok(f)
    }
}

impl FromMap for Glyph {
    const EXPECTING: &'static str = "a glyph";
    fn from_map<'de, A: MapAccess<'de>>(cx: &mut Ctx, mut map: A) -> Result<Self, A::Error> {
        let mut g = Self::default();
        fields(cx, &mut map, |cx, map, key| {
            match key {
                "ch" => g.character = value::<Option<String>, _>(cx, map)?.unwrap_or_default(),
                "fFamily" => g.family = value::<Option<String>, _>(cx, map)?.unwrap_or_default(),
                "style" => g.style = value::<Option<String>, _>(cx, map)?.unwrap_or_default(),
                "size" => g.size = value(cx, map)?,
                "w" => g.width = value(cx, map)?,
                "data" => {
                    if let Some(data) = value::<Option<GlyphData>, _>(cx, map)? {
                        g.shapes = data.0;
                    }
                }
                _ => skip(map)?,
            }
            Ok(())
        })?;
        Ok(g)
    }
}

/// `chars[].data`: `{"shapes": [...]}`.
struct GlyphData(crate::model::ShapeRange);

impl FromMap for GlyphData {
    const EXPECTING: &'static str = "glyph data";
    fn from_map<'de, A: MapAccess<'de>>(cx: &mut Ctx, mut map: A) -> Result<Self, A::Error> {
        let mut shapes = crate::model::ShapeRange::default();
        fields(cx, &mut map, |cx, map, key| {
            match key {
                "shapes" => {
                    shapes = value::<Option<ShapeList>, _>(cx, map)?
                        .map(|l| l.0)
                        .unwrap_or_default();
                }
                _ => skip(map)?,
            }
            Ok(())
        })?;
        Ok(Self(shapes))
    }
}

super::parse_map!(
    RawText,
    Documents,
    TextKeyframe,
    TextDocument,
    TextPathOptions,
    MoreOptions,
    TextAnimator,
    TextSelector,
    TextStyle,
    FontList,
    Font,
    Glyph,
    GlyphData,
);

#[cfg(feature = "bench-internals")]
#[path = "proto_text.rs"]
mod rd;
