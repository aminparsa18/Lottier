//! Text layers: documents, path options and animators. Parsed fully; not rendered in v1.

use alloc::string::String;
use alloc::vec::Vec;

use super::Name;
use super::property::Property;
use super::value::{Color, Vec2};

/// The `t` object of a text layer.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct TextData {
    /// `d.k`: the text document at each keyframe. Text documents only change in steps.
    pub documents: Vec<TextKeyframe>,
    /// `p`: text on a path.
    pub path: Option<TextPathOptions>,
    /// `m.a`: alignment of the grouping anchor.
    pub alignment: Option<Property<Vec2>>,
    /// `m.g`: anchor point grouping (1 characters, 2 words, 3 lines, 4 all).
    pub grouping: i64,
    /// `a`: text animators.
    pub animators: Vec<TextAnimator>,
}

/// A text document that applies from `time` until the next keyframe.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextKeyframe {
    /// `t`: time in frames.
    pub time: f32,
    /// `s`: the document.
    pub document: TextDocument,
}

/// The text and its character style (`s` of a text keyframe).
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct TextDocument {
    /// `t`: the text. Lines are separated by `\r` (or `\n`, or U+0003).
    pub text: String,
    /// `f`: font name, matching [`Font::name`].
    pub font: String,
    /// `s`: font size.
    pub size: f32,
    /// `fc`: fill colour.
    pub fill_color: Option<Color>,
    /// `sc`: stroke colour.
    pub stroke_color: Option<Color>,
    /// `sw`: stroke width.
    pub stroke_width: f32,
    /// `of`: stroke drawn over the fill.
    pub stroke_over_fill: bool,
    /// `lh`: line height.
    pub line_height: f32,
    /// `tr`: tracking (letter spacing), in thousandths of an em.
    pub tracking: f32,
    /// `ls`: baseline shift.
    pub baseline_shift: f32,
    /// `j`: 0 left, 1 right, 2 centre, 3–6 justified variants.
    pub justify: i64,
    /// `ca`: 0 regular, 1 all caps, 2 small caps.
    pub caps: i64,
    /// `sz`: size of the text box, for paragraph text.
    pub box_size: Option<Vec2>,
    /// `ps`: position of the text box.
    pub box_position: Option<Vec2>,
}

/// Text on a path (`t.p`).
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct TextPathOptions {
    /// `m`: index of the layer mask used as the path.
    pub mask: Option<i64>,
    /// `f`: first margin.
    pub first_margin: Option<Property<f32>>,
    /// `l`: last margin.
    pub last_margin: Option<Property<f32>>,
    /// `r`: reverse path.
    pub reverse: Option<Property<f32>>,
    /// `a`: force alignment.
    pub force_alignment: Option<Property<f32>>,
    /// `p`: perpendicular to path.
    pub perpendicular: Option<Property<f32>>,
}

/// A text animator (`t.a` item): a selector picks characters, the style changes them.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct TextAnimator {
    /// `nm`.
    pub name: Option<Name>,
    /// `s`: which characters are affected. Usually one selector; some files (and Skottie)
    /// use several, whose effects combine.
    pub selectors: Vec<TextSelector>,
    /// `a`: what changes.
    pub style: TextStyle,
}

/// A range selector (`t.a[].s`).
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct TextSelector {
    /// `s`: start.
    pub start: Option<Property<f32>>,
    /// `e`: end.
    pub end: Option<Property<f32>>,
    /// `o`: offset.
    pub offset: Option<Property<f32>>,
    /// `a`: amount.
    pub amount: Option<Property<f32>>,
    /// `xe`: ease high.
    pub max_ease: Option<Property<f32>>,
    /// `ne`: ease low.
    pub min_ease: Option<Property<f32>>,
    /// `sm`: smoothness.
    pub smoothness: Option<Property<f32>>,
    /// `b`: based on (1 characters, 2 characters excluding spaces, 3 words, 4 lines).
    pub based_on: i64,
    /// `sh`: shape (1 square … 6 smooth).
    pub shape: i64,
    /// `r`: units (1 percent, 2 index).
    pub units: i64,
    /// `rn`: randomize order.
    pub randomize: bool,
}

/// Animated character style (`t.a[].a`). Absent properties are left unchanged.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct TextStyle {
    /// `a`: anchor point.
    pub anchor: Option<Property<Vec2>>,
    /// `p`: position offset.
    pub position: Option<Property<Vec2>>,
    /// `s`: scale.
    pub scale: Option<Property<Vec2>>,
    /// `r`: rotation.
    pub rotation: Option<Property<f32>>,
    /// `sk`: skew.
    pub skew: Option<Property<f32>>,
    /// `sa`: skew axis.
    pub skew_axis: Option<Property<f32>>,
    /// `o`: opacity.
    pub opacity: Option<Property<f32>>,
    /// `fc`: fill colour.
    pub fill_color: Option<Property<Color>>,
    /// `sc`: stroke colour.
    pub stroke_color: Option<Property<Color>>,
    /// `sw`: stroke width.
    pub stroke_width: Option<Property<f32>>,
    /// `fh`: fill hue.
    pub fill_hue: Option<Property<f32>>,
    /// `fs`: fill saturation.
    pub fill_saturation: Option<Property<f32>>,
    /// `fb`: fill brightness.
    pub fill_brightness: Option<Property<f32>>,
    /// `t`: tracking.
    pub tracking: Option<Property<f32>>,
}

/// A font the text layers use (`fonts.list` item). Fonts are never loaded by the parser.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct Font {
    /// `fName`: the name text documents refer to.
    pub name: String,
    /// `fFamily`.
    pub family: String,
    /// `fStyle`.
    pub style: String,
    /// `fPath`: URL or path of the font file.
    pub path: Option<String>,
    /// `fWeight`.
    pub weight: Option<String>,
    /// `ascent`: ascent in percent of the size.
    pub ascent: Option<f32>,
    /// `origin`: 0 system, 1 CSS URL, 2 script URL, 3 font URL.
    pub origin: Option<i64>,
    /// `fClass`.
    pub class: Option<String>,
}

/// A glyph drawn with shapes (`chars` item), for files that embed their glyph outlines.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct Glyph {
    /// `ch`: the character.
    pub character: String,
    /// `fFamily`.
    pub family: String,
    /// `style`.
    pub style: String,
    /// `size`: font size the outline was made at.
    pub size: f32,
    /// `w`: advance width.
    pub width: f32,
    /// `data.shapes`: the outline.
    pub shapes: super::ShapeRange,
}
