//! Text layers (`t`), fonts and glyph outlines.

use alloc::string::String;
use alloc::vec::Vec;

use super::reader::{Reader, Result};
use super::shape::ShapeList;
use super::{Ctx, OneOrMany, Read, expect_object, fields, read};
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

impl Read for RawText {
    fn read(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        expect_object(r, "expected text data")?;
        let mut t = Self::default();
        fields(cx, r, |cx, r, key| {
            match key {
                "d" => t.documents = read::<Option<Documents>>(cx, r)?.unwrap_or_default().0,
                "p" => t.path = read(cx, r)?,
                "m" => t.more = read(cx, r)?,
                "a" => t.animators = read(cx, r)?,
                _ => r.skip()?,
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

impl Read for Documents {
    fn read(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        expect_object(r, "expected text documents")?;
        let mut keyframes = None;
        let mut legacy = TextDocument::default();
        let mut has_legacy = false;
        fields(cx, r, |cx, r, key| {
            match key {
                "k" => keyframes = Some(read::<Vec<TextKeyframe>>(cx, r)?),
                "x" | "sid" | "a" => r.skip()?,
                _ => {
                    if read_document_key(cx, r, key, &mut legacy)? {
                        has_legacy = true;
                    } else {
                        r.skip()?;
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

impl Read for TextKeyframe {
    fn read(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        expect_object(r, "expected a text keyframe")?;
        cx.count(crate::options::Limit::Keyframes, 1)?;
        let mut k = TextKeyframe::default();
        fields(cx, r, |cx, r, key| {
            match key {
                "s" => k.document = read(cx, r)?,
                "t" => k.time = read(cx, r)?,
                _ => r.skip()?,
            }
            Ok(())
        })?;
        Ok(k)
    }
}

impl Read for TextDocument {
    fn read(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        expect_object(r, "expected a text document")?;
        let mut d = TextDocument::default();
        fields(cx, r, |cx, r, key| {
            if !read_document_key(cx, r, key, &mut d)? {
                r.skip()?;
            }
            Ok(())
        })?;
        Ok(d)
    }
}

/// Reads one text document key; returns false (without reading the value) for other keys.
fn read_document_key(
    cx: &mut Ctx,
    r: &mut Reader<'_>,
    key: &str,
    d: &mut TextDocument,
) -> Result<bool> {
    match key {
        "t" => d.text = read::<Option<String>>(cx, r)?.unwrap_or_default(),
        "f" => d.font = read::<Option<String>>(cx, r)?.unwrap_or_default(),
        "s" => d.size = read(cx, r)?,
        "fc" => d.fill_color = static_color(read(cx, r)?),
        "sc" => d.stroke_color = static_color(read(cx, r)?),
        "sw" => d.stroke_width = read(cx, r)?,
        "of" => d.stroke_over_fill = read(cx, r)?,
        "lh" => d.line_height = read(cx, r)?,
        "tr" => d.tracking = read(cx, r)?,
        "ls" => d.baseline_shift = read(cx, r)?,
        "j" => d.justify = read(cx, r)?,
        "ca" => d.caps = read(cx, r)?,
        "sz" => d.box_size = static_vec2(read(cx, r)?),
        "ps" => d.box_position = static_vec2(read(cx, r)?),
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

impl Read for TextPathOptions {
    fn read(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        expect_object(r, "expected text path options")?;
        let mut p = Self::default();
        fields(cx, r, |cx, r, key| {
            match key {
                "m" => p.mask = read(cx, r)?,
                "f" => p.first_margin = read(cx, r)?,
                "l" => p.last_margin = read(cx, r)?,
                "r" => p.reverse = read(cx, r)?,
                "a" => p.force_alignment = read(cx, r)?,
                "p" => p.perpendicular = read(cx, r)?,
                _ => r.skip()?,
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

impl Read for MoreOptions {
    fn read(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        expect_object(r, "expected text options")?;
        let mut m = Self::default();
        fields(cx, r, |cx, r, key| {
            match key {
                "a" => m.alignment = read(cx, r)?,
                "g" => m.grouping = read::<Option<i64>>(cx, r)?.unwrap_or(0),
                _ => r.skip()?,
            }
            Ok(())
        })?;
        Ok(m)
    }
}

impl Read for TextAnimator {
    fn read(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        expect_object(r, "expected a text animator")?;
        let mut a = Self::default();
        fields(cx, r, |cx, r, key| {
            match key {
                "nm" => a.name = read(cx, r)?,
                "s" => a.selectors = read::<OneOrMany<TextSelector>>(cx, r)?.0,
                "a" => a.style = read::<Option<TextStyle>>(cx, r)?.unwrap_or_default(),
                _ => r.skip()?,
            }
            Ok(())
        })?;
        Ok(a)
    }
}

impl Read for TextSelector {
    fn read(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        expect_object(r, "expected a text selector")?;
        let mut s = Self::default();
        fields(cx, r, |cx, r, key| {
            match key {
                "s" => s.start = read(cx, r)?,
                "e" => s.end = read(cx, r)?,
                "o" => s.offset = read(cx, r)?,
                "a" => s.amount = read(cx, r)?,
                "xe" => s.max_ease = read(cx, r)?,
                "ne" => s.min_ease = read(cx, r)?,
                "sm" => s.smoothness = read(cx, r)?,
                "b" => s.based_on = read::<Option<i64>>(cx, r)?.unwrap_or(1),
                "sh" => s.shape = read::<Option<i64>>(cx, r)?.unwrap_or(1),
                "r" => s.units = read::<Option<i64>>(cx, r)?.unwrap_or(1),
                "rn" => s.randomize = read(cx, r)?,
                "x" => {
                    if read::<Option<String>>(cx, r)?.is_some_and(|x| !x.trim().is_empty()) {
                        cx.expression();
                    }
                }
                _ => r.skip()?,
            }
            Ok(())
        })?;
        Ok(s)
    }
}

impl Read for TextStyle {
    fn read(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        expect_object(r, "expected a text style")?;
        let mut s = Self::default();
        fields(cx, r, |cx, r, key| {
            match key {
                "a" => s.anchor = read(cx, r)?,
                "p" => s.position = read(cx, r)?,
                "s" => s.scale = read(cx, r)?,
                "r" => s.rotation = read(cx, r)?,
                "sk" => s.skew = read(cx, r)?,
                "sa" => s.skew_axis = read(cx, r)?,
                "o" => s.opacity = read(cx, r)?,
                "fc" => s.fill_color = read(cx, r)?,
                "sc" => s.stroke_color = read(cx, r)?,
                "sw" => s.stroke_width = read(cx, r)?,
                "fh" => s.fill_hue = read(cx, r)?,
                "fs" => s.fill_saturation = read(cx, r)?,
                "fb" => s.fill_brightness = read(cx, r)?,
                "t" => s.tracking = read(cx, r)?,
                "rx" | "ry" | "rz" => {
                    cx.feature(Feature::ThreeD);
                    r.skip()?;
                }
                _ => r.skip()?,
            }
            Ok(())
        })?;
        Ok(s)
    }
}

/// `fonts`: `{"list": [...]}`.
pub(crate) struct FontList(pub Vec<Font>);

impl Read for FontList {
    fn read(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        expect_object(r, "expected a font list")?;
        let mut list = Vec::new();
        fields(cx, r, |cx, r, key| {
            match key {
                "list" => list = read(cx, r)?,
                _ => r.skip()?,
            }
            Ok(())
        })?;
        Ok(Self(list))
    }
}

impl Read for Font {
    fn read(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        expect_object(r, "expected a font")?;
        let mut f = Self::default();
        fields(cx, r, |cx, r, key| {
            match key {
                "fName" => f.name = read::<Option<String>>(cx, r)?.unwrap_or_default(),
                "fFamily" => f.family = read::<Option<String>>(cx, r)?.unwrap_or_default(),
                "fStyle" => f.style = read::<Option<String>>(cx, r)?.unwrap_or_default(),
                "fPath" => f.path = read(cx, r)?,
                "fWeight" => f.weight = read(cx, r)?,
                "ascent" => f.ascent = read(cx, r)?,
                "origin" => f.origin = read(cx, r)?,
                "fClass" => f.class = read(cx, r)?,
                _ => r.skip()?,
            }
            Ok(())
        })?;
        Ok(f)
    }
}

impl Read for Glyph {
    fn read(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        expect_object(r, "expected a glyph")?;
        let mut g = Self::default();
        fields(cx, r, |cx, r, key| {
            match key {
                "ch" => g.character = read::<Option<String>>(cx, r)?.unwrap_or_default(),
                "fFamily" => g.family = read::<Option<String>>(cx, r)?.unwrap_or_default(),
                "style" => g.style = read::<Option<String>>(cx, r)?.unwrap_or_default(),
                "size" => g.size = read(cx, r)?,
                "w" => g.width = read(cx, r)?,
                "data" => {
                    if let Some(data) = read::<Option<GlyphData>>(cx, r)? {
                        g.shapes = data.0;
                    }
                }
                _ => r.skip()?,
            }
            Ok(())
        })?;
        Ok(g)
    }
}

/// `chars[].data`: `{"shapes": [...]}`.
struct GlyphData(crate::model::ShapeRange);

impl Read for GlyphData {
    fn read(cx: &mut Ctx, r: &mut Reader<'_>) -> Result<Self> {
        expect_object(r, "expected glyph data")?;
        let mut shapes = crate::model::ShapeRange::default();
        fields(cx, r, |cx, r, key| {
            match key {
                "shapes" => {
                    shapes = read::<Option<ShapeList>>(cx, r)?
                        .map(|l| l.0)
                        .unwrap_or_default();
                }
                _ => r.skip()?,
            }
            Ok(())
        })?;
        Ok(Self(shapes))
    }
}
