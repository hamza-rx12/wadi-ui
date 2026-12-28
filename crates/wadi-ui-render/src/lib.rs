//! Painters turn the commands of `wadi-ui-core` into pixels.
//!
//! There is one so far, on the CPU, with `vello_cpu`. It does not show in this API, so it can
//! be replaced.

#![forbid(unsafe_code)]

mod damage;

use std::collections::HashMap;
use std::fmt;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

use damage::Font;
use glifo::FontEmbolden;
use vello_cpu::color::{AlphaColor, Srgb};
use vello_cpu::kurbo::{BezPath, Diagonal2, Rect, RoundedRect, Shape};
use vello_cpu::peniko::{Blob, Fill, FontData};
use vello_cpu::{
    Glyph, HintCacheConfig, PixmapMut, RenderContext, RenderSettings, ResetOptions, Resources,
};
use wadi_ui_core::{BoxShape, Color, Command, Frame, GlyphRun, MAX_PIXELS, PixelRect, TextShape};

/// Curves may be this far from their exact shape, in pixels. `vello_cpu` then draws them with
/// straight lines that may be 0.25 pixels off. A value of 0.001 here took 12 to 37% longer and
/// made only one of three measured corners better.
const TOLERANCE: f64 = 0.1;

/// The number of glyph outlines to keep, unless more are needed at once.
///
/// `vello_cpu` forgets glyphs that were not drawn for 64 frames, but it has no upper limit. An
/// outline takes 2 KB for Latin and up to 5 KB for Chinese, so this many need at most 5 MB. An
/// interface with 4 styles of Latin text has about 400, and a page of Chinese about 600.
const MAX_GLYPHS: usize = 1024;

/// Hinting needs a few kilobytes for each font, size and weight. `vello_cpu` keeps 16 of them.
/// If a frame needs one more, it makes all of them again.
const MAX_HINTED: usize = 64;

/// Glyphs of this many frames count as needed, because several windows can draw in turn.
const RECENT_FRAMES: u64 = 4;

/// How much bolder letters become if their font has no bold ones, on each side and as a part
/// of the font size.
const EMBOLDEN: f64 = 1.0 / 48.0;

/// Why a frame could not be painted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaintError {
    /// The buffer has the wrong length for the frame.
    BufferSize {
        /// The number of bytes the frame needs.
        needed: usize,
        /// The number of bytes that were given.
        given: usize,
    },
    /// A side of the frame has no pixels, or more than [`MAX_PIXELS`].
    FrameSize,
}

impl fmt::Display for PaintError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BufferSize { needed, given } => {
                write!(f, "the frame needs {needed} bytes, not {given}")
            }
            Self::FrameSize => write!(f, "each side needs 1 to {MAX_PIXELS} pixels"),
        }
    }
}

impl std::error::Error for PaintError {}

/// Draws frames on the CPU, on the calling thread.
///
/// It keeps its working memory, so use one for many frames, also of different views.
pub struct Painter {
    context: RenderContext,
    resources: Resources,
    /// Every glyph that was drawn since `resources` was new: a hash of its font, size and
    /// variations, and its number in the font.
    glyphs: HashMap<(u64, u32), Known>,
    /// Counts the frames.
    frame: u64,
    path: BezPath,
    painted_pixels: u64,
}

/// What is known about a glyph.
struct Known {
    /// Whether it can be drawn.
    is_sound: bool,
    /// Whether it has colours of its own, like emoji.
    has_colors: bool,
    /// The last frame that showed it.
    frame: u64,
}

impl fmt::Debug for Painter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Painter")
            .field("painted_pixels", &self.painted_pixels)
            .finish_non_exhaustive()
    }
}

impl Default for Painter {
    fn default() -> Self {
        Self::new()
    }
}

impl Painter {
    /// A painter that has not drawn anything yet.
    pub fn new() -> Self {
        let settings = RenderSettings {
            num_threads: 0,
            ..RenderSettings::default()
        };
        Self {
            context: RenderContext::new_with(1, 1, settings),
            resources: new_resources(),
            glyphs: HashMap::new(),
            frame: 0,
            path: BezPath::new(),
            painted_pixels: 0,
        }
    }

    /// The number of pixels written into buffers so far.
    pub fn painted_pixels(&self) -> u64 {
        self.painted_pixels
    }

    /// Replaces the content of a buffer by the frame.
    ///
    /// The buffer holds rows without padding, from top to bottom. Each pixel is red, green,
    /// blue and alpha, with alpha multiplied into the others.
    pub fn paint(&mut self, frame: &Frame<'_>, buffer: &mut [u8]) -> Result<(), PaintError> {
        let side = |side: u32| match u16::try_from(side) {
            Ok(pixels) if (1..=MAX_PIXELS).contains(&side) => Ok(pixels),
            _ => Err(PaintError::FrameSize),
        };
        let (width, height) = (side(frame.width)?, side(frame.height)?);
        let pixels = usize::from(width) * usize::from(height);
        let given = buffer.len();
        let target = PixmapMut::new(width, height, buffer).ok_or(PaintError::BufferSize {
            needed: pixels * 4,
            given,
        })?;
        self.context.reset_with(ResetOptions {
            size: Some((width, height)),
            shrink: false,
        });
        self.frame += 1;
        for command in frame.commands {
            match command {
                Command::Box(shape) => self.draw_box(shape),
                Command::Text(shape) => self.draw_text(shape),
            }
        }
        self.context.flush();
        self.context.render(target, &mut self.resources);
        self.painted_pixels += pixels as u64;
        self.limit_glyphs();
        Ok(())
    }

    /// Drops all glyphs if there are too many. Those that are still needed come back with the
    /// next frame. That is slow, so it only happens if most of them are not needed.
    fn limit_glyphs(&mut self) {
        let count = self.glyphs.len();
        if count <= MAX_GLYPHS {
            return;
        }
        let is_recent = |known: &&Known| self.frame - known.frame < RECENT_FRAMES;
        if count > 2 * self.glyphs.values().filter(is_recent).count() {
            self.glyphs = HashMap::new();
            self.resources = new_resources();
        }
    }

    fn draw_text(&mut self, shape: &TextShape) {
        for run in &shape.glyphs.runs {
            self.draw_glyphs(run, shape.color, shape.left as f32, shape.top as f32);
        }
    }

    fn draw_glyphs(&mut self, run: &GlyphRun, color: Color, left: f32, top: f32) {
        let (id, index) = (run.font.id(), run.font.index());
        let mut hasher = DefaultHasher::new();
        let kind = (id, index, run.size.to_bits(), run.embolden, &run.variations);
        kind.hash(&mut hasher);
        let kind = hasher.finish();
        let (mut any_sound, mut any_colors) = (false, false);
        let mut font = None;
        for glyph in &run.glyphs {
            let known = self.glyphs.entry((kind, glyph.id)).or_insert_with(|| {
                let file = run.font.data().as_ref().as_ref();
                let font =
                    font.get_or_insert_with(|| Font::new(file, index, run.size, &run.variations));
                let font = font.as_ref();
                Known {
                    is_sound: font.is_some_and(|font| font.can_draw(glyph.id)),
                    has_colors: font.is_some_and(|font| font.has_colors(glyph.id)),
                    frame: 0,
                }
            });
            known.frame = self.frame;
            any_sound |= known.is_sound;
            any_colors |= known.has_colors;
        }
        if !any_sound {
            // `glifo` opens the font even for nothing, and panics if it cannot.
            return;
        }

        // Emoji ignore the colour of the text. They need a layer to fade together with it.
        let layer = any_colors && color.a < 255;
        if layer {
            let opacity = f32::from(color.a) / 255.0;
            self.context.push_opacity_layer(opacity);
        }
        let opaque = Color { a: 255, ..color };
        self.context
            .set_paint(paint(if layer { opaque } else { color }));
        let file = Blob::from_raw_parts(Arc::clone(run.font.data()), id);
        let font = FontData::new(file, index);
        let bolder = if run.embolden { EMBOLDEN } else { 0.0 } * f64::from(run.size);
        let known = &self.glyphs;
        let sound = run.glyphs.iter().filter(|g| known[&(kind, g.id)].is_sound);
        // Damaged glyphs are left out, here and above. The rest of the text is still useful.
        let _ = self
            .context
            .glyph_run(&mut self.resources, &font)
            .font_size(run.size)
            .font_embolden(FontEmbolden::new(Diagonal2::new(bolder, bolder)))
            .normalized_coords(&run.variations)
            .fill_glyphs(sound.map(|glyph| Glyph {
                id: glyph.id,
                x: left + glyph.x,
                y: top + glyph.y,
            }));
        if layer {
            self.context.pop_layer();
        }
    }

    fn draw_box(&mut self, shape: &BoxShape) {
        let outer = rect(shape.rect);
        let radius = f64::from(shape.radius);
        if shape.border == 0 || shape.border_color.a == 0 {
            self.fill(outer, radius, shape.background);
            return;
        }
        let border = f64::from(shape.border);
        let inner = outer.inset(-border);
        let is_open = inner.width() > 0.0 && inner.height() > 0.0;
        if shape.border_color.a == 255 && (shape.background.a == 255 || !is_open) {
            // Nothing shows through, so the inside can simply cover the rest. The background
            // never comes near the outer edge and cannot shine out at round corners.
            self.fill(outer, radius, shape.border_color);
            self.fill(inner, radius - border, shape.background);
            return;
        }
        // A see-through border shows the background. Under an opaque one it ends halfway.
        let hidden = if shape.border_color.a == 255 {
            border / 2.0
        } else {
            0.0
        };
        self.fill(outer.inset(-hidden), radius - hidden, shape.background);
        if !is_open {
            self.fill(outer, radius, shape.border_color);
            return;
        }
        self.path.truncate(0);
        self.outline(outer, radius);
        self.outline(inner, radius - border);
        self.context.set_paint(paint(shape.border_color));
        self.context.set_fill_rule(Fill::EvenOdd);
        self.context.fill_path(&self.path);
        self.context.set_fill_rule(Fill::NonZero);
    }

    fn fill(&mut self, rect: Rect, radius: f64, color: Color) {
        if color.a == 0 || rect.width() <= 0.0 || rect.height() <= 0.0 {
            return;
        }
        self.context.set_paint(paint(color));
        if radius > 0.0 {
            self.path.truncate(0);
            self.outline(rect, radius);
            self.context.fill_path(&self.path);
        } else {
            self.context.fill_rect(&rect);
        }
    }

    /// Adds a shape to the path. Uses at most half of the shorter side as radius.
    fn outline(&mut self, rect: Rect, radius: f64) {
        if radius > 0.0 {
            let shape = RoundedRect::from_rect(rect, radius);
            self.path.extend(shape.path_elements(TOLERANCE));
        } else {
            self.path.extend(rect.path_elements(TOLERANCE));
        }
    }
}

fn new_resources() -> Resources {
    Resources::with_hint_cache_config(HintCacheConfig {
        max_instances: MAX_HINTED,
    })
}

fn rect(rect: PixelRect) -> Rect {
    Rect::new(
        rect.left.into(),
        rect.top.into(),
        rect.right.into(),
        rect.bottom.into(),
    )
}

fn paint(color: Color) -> AlphaColor<Srgb> {
    AlphaColor::from_rgba8(color.r, color.g, color.b, color.a)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn frame(width: u32, height: u32) -> Frame<'static> {
        Frame {
            width,
            height,
            time: Duration::ZERO,
            commands: &[],
        }
    }

    #[test]
    fn a_buffer_or_frame_of_the_wrong_size_is_an_error() {
        let mut painter = Painter::new();
        let wrong = PaintError::BufferSize {
            needed: 24,
            given: 20,
        };
        assert_eq!(painter.paint(&frame(3, 2), &mut [0; 20]), Err(wrong));
        for (width, height) in [(0, 1), (1, 0), (MAX_PIXELS + 1, 1), (1, u32::MAX)] {
            let refused = painter.paint(&frame(width, height), &mut []);
            assert_eq!(refused, Err(PaintError::FrameSize));
        }
        assert_eq!(painter.painted_pixels(), 0);
    }

    /// Draws one shape on black, 40 pixels wide and high.
    fn on_black(shape: BoxShape) -> Vec<u8> {
        let page = BoxShape {
            rect: PixelRect {
                left: 0,
                top: 0,
                right: 40,
                bottom: 40,
            },
            radius: 0.0,
            background: Color::rgb(0, 0, 0),
            border: 0,
            border_color: Color::TRANSPARENT,
        };
        let frame = Frame {
            commands: &[Command::Box(page), Command::Box(shape)],
            ..frame(40, 40)
        };
        let mut buffer = vec![0; 40 * 40 * 4];
        Painter::new().paint(&frame, &mut buffer).unwrap();
        buffer
    }

    #[test]
    fn the_background_does_not_shine_out_around_an_opaque_border() {
        for (border, radius) in [(1, 0.0), (1, 8.0), (2, 8.0), (3, 12.0), (5, 3.0)] {
            let card = BoxShape {
                rect: PixelRect {
                    left: 6,
                    top: 6,
                    right: 34,
                    bottom: 34,
                },
                radius,
                background: Color::rgb(255, 255, 255),
                border,
                border_color: Color::rgb(0, 0, 0),
            };
            // A black border on black cannot be seen, so only the inside may show.
            let inside = BoxShape {
                rect: PixelRect {
                    left: 6 + border,
                    top: 6 + border,
                    right: 34 - border,
                    bottom: 34 - border,
                },
                radius: radius - border as f32,
                border: 0,
                ..card
            };
            let pairs = on_black(card).into_iter().zip(on_black(inside));
            let worst = pairs.map(|(a, b)| a.abs_diff(b)).max();
            assert_eq!(worst, Some(0), "border {border}, radius {radius}");
        }
    }

    #[test]
    fn old_pixels_are_replaced() {
        let mut painter = Painter::new();
        let mut buffer = [200; 24];
        assert_eq!(painter.paint(&frame(3, 2), &mut buffer), Ok(()));
        assert_eq!(buffer, [0; 24]);
        assert_eq!(painter.painted_pixels(), 6);
    }
}
