//! Labels: what they say, how they look, and where their glyphs go.

use std::borrow::Cow;
use std::fmt;
use std::sync::Arc;

use parley::layout::Cluster;
use parley::{Alignment, AlignmentOptions, BaseDirection, Layout, PositionedLayoutItem};
use taffy::AvailableSpace;

use crate::fonts::Fonts;
use crate::ink::Ink;
use crate::paragraphs::Paragraphs;
use crate::{Color, TreeError, pixels};

/// The largest font size a style accepts, in logical pixels.
pub const MAX_FONT_SIZE: f32 = 1000.0;

const ELLIPSIS: &str = "…";

/// Widths come out of sums of `f32` values. A line may be longer by this many physical pixels,
/// so text still fits into a box that was made for it.
const SLACK: f32 = 1.0 / 64.0;

/// Which font to use. Characters that it lacks come from other fonts.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Default)]
pub enum FontFamily {
    /// The normal font of the system, without serifs.
    #[default]
    Sans,
    /// The font of the system with serifs.
    Serif,
    /// The font of the system in which all letters have the same width.
    Mono,
    /// A font by its name. If there is none, [`FontFamily::Sans`] is used.
    Named(Arc<str>),
}

impl From<&str> for FontFamily {
    fn from(name: &str) -> Self {
        Self::Named(name.into())
    }
}

/// Where lines go in a label that is wider than they are.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TextAlign {
    /// Where reading starts: left for Latin text and right for Arabic text.
    #[default]
    Start,
    /// In the middle.
    Center,
    /// Where reading ends.
    End,
}

/// The style of a text.
#[derive(Clone, Debug, PartialEq)]
pub struct TextStyle {
    /// Which font to use.
    pub family: FontFamily,
    /// Size of the font in logical pixels, more than 0 and at most [`MAX_FONT_SIZE`].
    pub size: f32,
    /// Weight of the font from 1 to 1000. 400 is normal and 700 is bold.
    pub weight: u16,
    /// Colour of the letters. Emoji have their own colours, but become as transparent.
    pub color: Color,
    /// Where lines go in a label that is wider than they are.
    pub align: TextAlign,
    /// The number of lines at most. Text that needs more ends with an ellipsis. With a limit,
    /// a label can also become narrower than its longest word.
    pub max_lines: Option<u32>,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            family: FontFamily::Sans,
            size: 14.0,
            weight: 400,
            color: Color::rgb(0, 0, 0),
            align: TextAlign::Start,
            max_lines: None,
        }
    }
}

impl TextStyle {
    pub(crate) fn check(&self) -> Result<(), TreeError> {
        let property = if !(self.size > 0.0 && self.size <= MAX_FONT_SIZE) {
            "size"
        } else if !(1..=1000).contains(&self.weight) {
            "weight"
        } else if self.max_lines == Some(0) {
            "max_lines"
        } else {
            return Ok(());
        };
        Err(TreeError::InvalidStyle { property })
    }

    /// Like [`BoxStyle::make_usable`](crate::BoxStyle).
    pub(crate) fn make_usable(&mut self) {
        self.size = self.size.clamp(0.1, MAX_FONT_SIZE);
    }

    fn limit(&self) -> usize {
        self.max_lines.map_or(usize::MAX, |lines| lines as usize)
    }
}

/// The file of a font.
#[derive(Clone)]
pub struct Font {
    data: Arc<dyn AsRef<[u8]> + Send + Sync>,
    id: u64,
    index: u32,
}

impl Font {
    /// The content of the file.
    pub fn data(&self) -> &Arc<dyn AsRef<[u8]> + Send + Sync> {
        &self.data
    }

    /// Tells different files apart, for example in a cache.
    pub fn id(&self) -> u64 {
        self.id
    }

    /// The place of the font in its file, which can hold several.
    pub fn index(&self) -> u32 {
        self.index
    }
}

impl PartialEq for Font {
    fn eq(&self, other: &Self) -> bool {
        (self.id, self.index) == (other.id, other.index)
    }
}

impl fmt::Debug for Font {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { id, index, .. } = self;
        write!(f, "Font({id}, {index})")
    }
}

/// One glyph of a font.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glyph {
    /// The number of the glyph in its font. 0 stands for characters that no font has.
    pub id: u32,
    /// Physical pixels from the left of the text.
    pub x: f32,
    /// Physical pixels from the top of the text to the line the glyph stands on.
    pub y: f32,
}

/// Glyphs that follow each other and share a font.
#[derive(Clone, Debug, PartialEq)]
pub struct GlyphRun {
    /// The font.
    pub font: Font,
    /// Its size in physical pixels.
    pub size: f32,
    /// Whether the font has no bold letters, so the painter has to make these bolder.
    pub embolden: bool,
    /// The settings of a variable font, such as its weight.
    pub variations: Box<[i16]>,
    /// The glyphs.
    pub glyphs: Box<[Glyph]>,
}

/// A text that is ready to be drawn.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Glyphs {
    /// Parts with different fonts, from left to right and from top to bottom.
    pub runs: Vec<GlyphRun>,
    /// Whether some glyphs can have colours of their own, like emoji.
    pub has_colors: bool,
    /// Left, top, right and bottom of an area that holds all ink.
    pub(crate) bounds: [f32; 4],
}

/// Sizes of a text in physical pixels. Layout asks for them often, and they answer most of its
/// questions without shaping again.
#[derive(Clone, Copy, Debug)]
struct Natural {
    /// Width and height if lines can be as long as they want.
    widest: (f32, f32),
    /// Width and height if they are as short as possible.
    narrowest: (f32, f32),
}

#[derive(Debug)]
struct Placed {
    /// The width its lines were made for.
    width: f32,
    /// Whether it reads from right to left.
    is_rtl: bool,
    /// Where the letters of the first line stand.
    baseline: f32,
    glyphs: Arc<Glyphs>,
}

/// The text of an element.
pub(crate) struct Label {
    pub(crate) text: Box<str>,
    pub(crate) style: TextStyle,
    natural: Option<Natural>,
    /// The result of shaping. It takes about 4 KB, more than everything else about an element,
    /// so it is dropped as soon as layout is done.
    layout: Option<Box<Layout<()>>>,
    placed: Option<Placed>,
    /// Physical pixels between the corner of the content and the text, because of its alignment. In a
    /// field also because of what does not fit, and because all fonts stand on the same line.
    shift: (f32, f32),
}

impl fmt::Debug for Label {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Label")
            .field("text", &self.text)
            .field("style", &self.style)
            .finish_non_exhaustive()
    }
}

impl Label {
    pub(crate) fn new(text: &str, style: TextStyle) -> Self {
        Self {
            text: text.into(),
            style,
            natural: None,
            layout: None,
            placed: None,
            shift: (0.0, 0.0),
        }
    }

    /// Forgets everything that came out of shaping.
    pub(crate) fn forget(&mut self) {
        self.natural = None;
        self.layout = None;
        self.placed = None;
    }

    /// The glyphs, and how far they are from the corner of the content.
    pub(crate) fn glyphs(&self) -> Option<(&Arc<Glyphs>, (f32, f32))> {
        self.placed.as_ref().map(|p| (&p.glyphs, self.shift))
    }

    /// The size the text wants in the space that it can have.
    pub(crate) fn measure(
        &mut self,
        fonts: &mut Fonts,
        scale: f64,
        available: AvailableSpace,
    ) -> (f32, f32) {
        let natural = self.natural(fonts, scale);
        match available {
            AvailableSpace::MaxContent => natural.widest,
            AvailableSpace::MinContent => natural.narrowest,
            AvailableSpace::Definite(width) if width + SLACK >= natural.widest.0 => natural.widest,
            AvailableSpace::Definite(width) => {
                let (width, limit) = (width.max(0.0), self.style.limit());
                (width, height(self.layout(fonts, scale), width, limit))
            }
        }
    }

    /// Makes the glyphs for the width that layout decided on.
    pub(crate) fn place(&mut self, fonts: &mut Fonts, scale: f64, content: f32) {
        let natural = self.natural(fonts, scale);
        let width = natural.widest.0.min(content.max(0.0));
        if self.placed.as_ref().is_none_or(|p| p.width != width) {
            let (limit, align) = (self.style.limit(), self.style.align);
            let layout = self.layout(fonts, scale);
            break_lines(layout, align, width);
            let shorter = (layout.len() > limit).then(|| self.shorten(fonts, scale, width));
            let layout = shorter.as_ref().or(self.layout.as_deref());
            self.placed = layout.map(|layout| Placed::new(layout, width, limit, &mut fonts.ink));
        }
        self.layout = None;
        self.shift = ((content - width).max(0.0) * self.share(), 0.0);
    }

    /// How much of the space that is left goes before the text.
    pub(crate) fn share(&self) -> f32 {
        share(self.style.align, self.is_rtl())
    }

    pub(crate) fn is_rtl(&self) -> bool {
        self.placed.as_ref().is_some_and(|p| p.is_rtl)
    }

    fn natural(&mut self, fonts: &mut Fonts, scale: f64) -> Natural {
        if let Some(natural) = self.natural {
            return natural;
        }
        let size = pixels::scaled(self.style.size, scale);
        let limit = self.style.limit();
        let layout = self.layout(fonts, scale);
        layout.break_all_lines(None);
        let widest = (layout.width(), layout.height());
        let mut least = layout.calculate_content_widths().min.min(widest.0);
        if limit < usize::MAX {
            // Words can be cut. About one letter should stay.
            least = least.min(size);
        }
        let natural = Natural {
            widest,
            narrowest: (least, height(layout, least, limit)),
        };
        self.natural = Some(natural);
        natural
    }

    fn layout(&mut self, fonts: &mut Fonts, scale: f64) -> &mut Layout<()> {
        self.layout.get_or_insert_with(|| {
            let text = shown(&self.text, self.style.limit());
            Box::new(fonts.shape(&text, &self.style, scale, BaseDirection::Auto))
        })
    }

    /// Cuts the text so that it ends with an ellipsis on the last line that is allowed.
    ///
    /// The cut follows the order of reading and the direction stays the same, so the ellipsis
    /// is on the left of Arabic text.
    fn shorten(&self, fonts: &mut Fonts, scale: f64, width: f32) -> Layout<()> {
        let style = &self.style;
        let limit = style.limit();
        let text = shown(&self.text, limit);
        let room = width - fonts.width(ELLIPSIS, style, scale);
        let mut ends = Vec::new();
        let mut direction = BaseDirection::Auto;
        if let Some(layout) = &self.layout {
            direction = match layout.is_rtl() {
                true => BaseDirection::Rtl,
                false => BaseDirection::Ltr,
            };
            let start = layout.get(limit - 1).map_or(0, |l| l.text_range().start);
            ends.push(start);
            let mut used = 0.0;
            let mut next = Cluster::from_byte_index(layout, start);
            while let Some(cluster) = next.filter(|c| !c.is_hard_line_break()) {
                used += cluster.advance();
                if used > room {
                    break;
                }
                ends.push(cluster.text_range().end);
                next = cluster.next_logical();
            }
        }
        loop {
            let end = ends.pop().unwrap_or(0);
            let kept = text.get(..end).unwrap_or_default().trim_end();
            let shorter = format!("{kept}{ELLIPSIS}");
            let mut layout = fonts.shape(&shorter, style, scale, direction);
            break_lines(&mut layout, style.align, width);
            // Letters can become wider next to the ellipsis. Then one more has to go.
            if layout.len() <= limit || ends.is_empty() {
                return layout;
            }
        }
    }
}

/// For fields, which shape their line themselves.
impl Label {
    pub(crate) fn is_placed(&self) -> bool {
        self.placed.is_some()
    }

    /// Makes the glyphs.
    pub(crate) fn place_paragraphs(&mut self, text: &Paragraphs, fonts: &mut Fonts) {
        let first = text.layouts().next();
        let baseline = first.and_then(|(layout, _)| layout.first_baseline());
        self.placed = Some(Placed {
            width: text.width(),
            is_rtl: text.is_rtl(),
            baseline: baseline.unwrap_or_default(),
            glyphs: Arc::new(collect(text.layouts(), usize::MAX, &mut fonts.ink)),
        });
    }

    pub(crate) fn placed_width(&self) -> f32 {
        self.placed.as_ref().map_or(0.0, |p| p.width)
    }

    /// Moves the text so that its letters stand on this line, whatever their font is.
    pub(crate) fn stand_on(&mut self, stand: f32) {
        let baseline = self.placed.as_ref().map_or(stand, |p| p.baseline);
        self.shift.1 = stand - baseline;
    }

    pub(crate) fn shift_to(&mut self, x: f32) {
        self.shift.0 = x;
    }
}

impl Placed {
    fn new(layout: &Layout<()>, width: f32, limit: usize, ink: &mut Ink) -> Self {
        Self {
            width,
            is_rtl: layout.is_rtl(),
            baseline: layout.first_baseline().unwrap_or_default(),
            glyphs: Arc::new(collect([(layout, 0.0)].into_iter(), limit, ink)),
        }
    }
}

/// How much of the space beside a text goes before it.
pub(crate) fn share(align: TextAlign, is_rtl: bool) -> f32 {
    match (align, is_rtl) {
        (TextAlign::Center, _) => 0.5,
        (TextAlign::Start, false) | (TextAlign::End, true) => 0.0,
        (TextAlign::Start, true) | (TextAlign::End, false) => 1.0,
    }
}

/// Breaks the text into lines and returns the height of those that are shown.
fn height(layout: &mut Layout<()>, width: f32, limit: usize) -> f32 {
    layout.break_all_lines(Some(width + SLACK));
    let last = layout.lines().take(limit).next_back();
    last.map_or(0.0, |line| line.metrics().block_max_coord)
}

pub(crate) fn break_lines(layout: &mut Layout<()>, align: TextAlign, width: f32) {
    let align = match align {
        TextAlign::Start => Alignment::Start,
        TextAlign::Center => Alignment::Center,
        TextAlign::End => Alignment::End,
    };
    layout.set_alignment(align, AlignmentOptions::default());
    layout.break_all_lines(Some(width + SLACK));
}

/// The text as it is shaped: without control characters, for which fonts have no glyphs, and
/// without paragraphs that are over the limit.
fn shown(text: &str, limit: usize) -> Cow<'_, str> {
    let mut lines = 1;
    let mut end = None;
    let mut previous = ' ';
    for (at, letter) in text.char_indices() {
        // The same characters at which `parley` starts a new line.
        let is_break = matches!(letter, '\n' | '\r' | '\u{2028}' | '\u{2029}');
        if is_break && !(previous == '\r' && letter == '\n') {
            if lines == limit {
                end = Some(at);
                break;
            }
            lines += 1;
        }
        previous = letter;
    }
    let kept = &text[..end.unwrap_or(text.len())];
    let is_control = |letter: char| letter.is_control() && !matches!(letter, '\n' | '\r');
    let mut result = Cow::Borrowed(kept);
    if kept.contains(is_control) {
        result = Cow::Owned(kept.replace(is_control, " "));
    }
    if end.is_some_and(|end| !text[end..].trim().is_empty()) {
        result = Cow::Owned(format!("{}{ELLIPSIS}", result.trim_end()));
    }
    result
}

/// Copies what a painter needs, for at most `limit` lines. The parts are below each other, and each one has
/// its own top.
fn collect<'a>(
    parts: impl Iterator<Item = (&'a Layout<()>, f32)>,
    limit: usize,
    ink: &mut Ink,
) -> Glyphs {
    let mut runs = Vec::new();
    let mut has_colors = false;
    let mut bounds = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    let lines = parts.flat_map(|(part, top)| part.lines().map(move |line| (line, top)));
    for (line, top) in lines.take(limit) {
        for item in line.items() {
            let PositionedLayoutItem::GlyphRun(part) = item else {
                continue;
            };
            let run = part.run();
            let (data, id) = run.font().data.clone().into_raw_parts();
            let glyphs = part.positioned_glyphs().map(|glyph| Glyph {
                id: glyph.id,
                x: glyph.x,
                y: top + glyph.y,
            });
            let run = GlyphRun {
                font: Font {
                    data,
                    id,
                    index: run.font().index,
                },
                size: run.font_size(),
                embolden: run.synthesis().embolden(),
                variations: run
                    .normalized_coords()
                    .iter()
                    .map(|c| c.to_bits())
                    .collect(),
                glyphs: glyphs.collect(),
            };
            has_colors |= ink.cover(&run, &mut bounds);
            runs.push(run);
        }
    }
    if bounds[0] > bounds[2] {
        // Nothing but spaces.
        bounds = [0.0; 4];
    }
    Glyphs {
        runs,
        has_colors,
        bounds,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unusable_text_styles_are_refused_by_name() {
        let refused = |style: TextStyle| match style.check() {
            Err(TreeError::InvalidStyle { property }) => property,
            other => panic!("{other:?}"),
        };
        let normal = TextStyle::default();
        assert_eq!(normal.check(), Ok(()));
        for size in [0.0, -1.0, f32::NAN, f32::INFINITY, MAX_FONT_SIZE * 2.0] {
            let style = TextStyle {
                size,
                ..normal.clone()
            };
            assert_eq!(refused(style), "size");
        }
        for weight in [0, 1001] {
            let style = TextStyle {
                weight,
                ..normal.clone()
            };
            assert_eq!(refused(style), "weight");
        }
        let style = TextStyle {
            max_lines: Some(0),
            ..normal
        };
        assert_eq!(refused(style), "max_lines");
    }

    #[test]
    fn paragraphs_over_the_limit_become_an_ellipsis() {
        assert_eq!(shown("one\ntwo\nthree", usize::MAX), "one\ntwo\nthree");
        assert_eq!(shown("one\ntwo\nthree", 3), "one\ntwo\nthree");
        assert_eq!(shown("one\ntwo\nthree", 2), "one\ntwo…");
        assert_eq!(shown("one \r\ntwo", 1), "one…");
        assert_eq!(shown("one\r\ntwo", 2), "one\r\ntwo");
        assert_eq!(shown("one\u{2028}two", 1), "one…");
        // Nothing is missing here.
        assert_eq!(shown("one\n \n", 1), "one");
        assert_eq!(shown("one\ttwo\0\n", 9), "one two \n");
    }
}
