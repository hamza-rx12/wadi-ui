//! Painters turn the commands of `wadi-ui-core` into pixels.
//!
//! There is one so far, on the CPU, with `vello_cpu`. It does not show in this API, so it can
//! be replaced.

#![forbid(unsafe_code)]

mod damage;

use std::collections::HashMap;
use std::fmt;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;
use std::sync::Arc;

use damage::Font;
use glifo::FontEmbolden;
use vello_cpu::color::{AlphaColor, Srgb};
use vello_cpu::kurbo::{Affine, BezPath, Diagonal2, Rect, RoundedRect, Shape as _, Vec2};
use vello_cpu::peniko::{Blob, Fill, FontData, ImageQuality, ImageSampler};
use vello_cpu::{
    Glyph, HintCacheConfig, Image, ImageSource, Pixmap, PixmapMut, RasterizerSettings,
    RenderContext, RenderSettings, ResetOptions, Resources, TargetInit,
};
use wadi_ui_core::{
    Areas, BoxShape, ClipShape, Color, Command, Frame, GlyphRun, MAX_PIXELS, PixelRect,
    ShadowShape, Shape, TextShape,
};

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

/// Without any blur, the edge of a shadow would have steps at round corners.
const SHARPEST: f32 = 0.4;

/// `vello_cpu` works on tiles of this many pixels on each side.
const TILE: i32 = 4;

/// Extends an area to the left over texts with emoji, and over everything that is scaled or turned.
///
/// Glyphs with colours are pictures or gradients. `vello_cpu` adds up the place in them from the
/// first pixel that it draws, and the sum is rounded. The same happens with stretched pictures, and
/// with edges that are not where pixels meet. So it has to begin at the same pixel always.
fn cover_uneven(frame: &Frame<'_>, mut area: PixelRect) -> PixelRect {
    while let Some(left) = frame
        .commands
        .iter()
        .filter(|c| {
            let has_colors = matches!(&c.shape, Shape::Text(text) if text.glyphs.has_colors);
            has_colors || c.transform.is_some()
        })
        .filter(|c| !c.bounds.intersect(area).is_empty())
        .map(|c| c.bounds.left.max(0) / TILE * TILE)
        .find(|left| *left < area.left)
    {
        area.left = left;
    }
    area
}

/// The bytes of a pixel as they lie in memory. Alpha is multiplied into the colours.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PixelOrder {
    /// Red, green, blue, alpha.
    Rgba,
    /// Blue, green, red, alpha. Wayland calls it `argb8888`, and every compositor takes it.
    Bgra,
}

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

/// Keeps a target-sized picture in the native format of the painter.
/// Takes rows of premultiplied RGBA, with no padding.
pub fn raster(
    (width, height): (u32, u32),
    bytes: Vec<u8>,
) -> Result<wadi_ui_core::Raster, wadi_ui_core::ImageError> {
    if !(1..=MAX_PIXELS).contains(&width)
        || !(1..=MAX_PIXELS).contains(&height)
        || bytes.len() != width as usize * height as usize * 4
        || !bytes.capacity().is_multiple_of(4)
    {
        return Err(wadi_ui_core::ImageError::Invalid);
    }
    let metadata = vello_cpu::PixelMetadata {
        alpha_type: vello_cpu::peniko::ImageAlphaType::AlphaPremultiplied,
        may_have_transparency: true,
    };
    let pixels = Pixmap::from_parts(bytes, width as u16, height as u16, metadata);
    Ok(wadi_ui_core::Raster::new((width, height), pixels))
}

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
    /// Pixels that are drawn over for a moment.
    kept: Vec<u8>,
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
            kept: Vec::new(),
            painted_pixels: 0,
        }
    }

    /// The number of pixels written into buffers so far.
    pub fn painted_pixels(&self) -> u64 {
        self.painted_pixels
    }

    /// Replaces the content of some areas of a buffer by the frame.
    ///
    /// The buffer holds rows without padding, from top to bottom.
    ///
    /// The areas are everything that changed since this buffer was drawn last, see [`Areas`].
    /// The result is the same as if all of it was drawn. Areas outside of the frame are ignored.
    /// An area that touches a text with emoji, or something that is scaled or turned, is extended to the
    /// left side of that.
    pub fn paint(
        &mut self,
        frame: &Frame<'_>,
        areas: &Areas,
        order: PixelOrder,
        buffer: &mut [u8],
    ) -> Result<(), PaintError> {
        let sides = 1..=MAX_PIXELS;
        if !sides.contains(&frame.width) || !sides.contains(&frame.height) {
            return Err(PaintError::FrameSize);
        }
        let needed = frame.width as usize * frame.height as usize * 4;
        let given = buffer.len();
        if given != needed {
            return Err(PaintError::BufferSize { needed, given });
        }
        self.frame += 1;
        let picture = PixelRect {
            left: 0,
            top: 0,
            right: frame.width as i32,
            bottom: frame.height as i32,
        };
        for area in areas.as_slice() {
            let area = area.intersect(picture);
            if !area.is_empty() {
                let area = cover_uneven(frame, area);
                self.paint_area(frame, area, buffer);
                if order == PixelOrder::Bgra {
                    // Nothing old is left in the area, so all of it is in the other order.
                    swap_red_and_blue(buffer, frame.width, area);
                }
                self.painted_pixels += area.pixels();
            }
        }
        // Encoded paints would otherwise keep evicted pictures alive until another frame.
        if frame.commands.iter().any(|c| {
            matches!(
                c.shape,
                Shape::Image {
                    raster: Some(_),
                    ..
                }
            )
        }) {
            self.context.reset();
        }
        self.limit_glyphs();
        Ok(())
    }

    /// Draws one area, which is inside of the picture and has pixels.
    ///
    /// Two things make each pixel the same as in a drawing of the whole picture. Everything is
    /// drawn at the place that it has there, because positions are rounded. And the scene is a
    /// tile larger than the area on every side, also outside of the picture, because `vello_cpu`
    /// treats a tile in which a shape begins or ends as an edge, and rounds colours differently
    /// there.
    fn paint_area(&mut self, frame: &Frame<'_>, area: PixelRect, buffer: &mut [u8]) {
        let start = |side: i32| (side / TILE * TILE - TILE).max(0);
        // `MAX_PIXELS` is far from the largest number.
        let end = |side: i32| (side / TILE + 2) * TILE;
        let scene = PixelRect {
            left: start(area.left),
            top: start(area.top),
            right: end(area.right),
            bottom: end(area.bottom),
        };
        // `MAX_PIXELS` fits into this.
        self.context.reset_with(ResetOptions {
            size: Some((scene.right as u16, scene.bottom as u16)),
            shrink: false,
        });
        // The size of the scene already ends it at the right and at the bottom. But `vello_cpu` 0.5
        // panics when a round clip and something in it go on behind the right side, unless there
        // is another clip around them.
        let goes_on = |command: &Command| match &command.shape {
            Shape::Outline(..) | Shape::Clip(_) if command.transform.is_some() => true,
            Shape::Outline(area, _) => area.right >= scene.right,
            Shape::Clip(clip) => clip.radius > 0.0 && clip.rect.right >= scene.right,
            _ => false,
        };
        let is_clipped = (scene.left, scene.top) != (0, 0) || frame.commands.iter().any(goes_on);
        if is_clipped {
            self.context.push_clip_rect(&rect(scene));
        }
        for command in frame.commands {
            if !command.bounds.intersect(area).is_empty() {
                self.draw(command);
            }
        }
        if is_clipped {
            self.context.pop_clip();
        }
        self.context.flush();

        // The target begins at the first pixel of the area, so nothing before it is touched. Its
        // rows are as long as those of the picture, so each one ends in the next, just before the
        // area. What the scene draws after the area gets its old pixels back.
        let [left, top, right, bottom] =
            [area.left, area.top, area.right, area.bottom].map(|side| side as usize);
        let width = frame.width as usize;
        let at = |x: usize, y: usize| (y * width + x) * 4;
        let end = (scene.right as usize).min(left + width);
        let length = buffer.len();
        let after = |y: usize| at(right, y)..at(end, y).min(length);
        // `vello_cpu` can clear a target only as a whole. That is faster than doing it here.
        let is_wide = right - left == width;
        self.kept.clear();
        if !is_wide {
            for y in top..bottom {
                buffer[at(left, y)..at(right, y)].fill(0);
                self.kept.extend_from_slice(&buffer[after(y)]);
            }
        }
        let mut render = |rows: Range<usize>, width: usize, pixels: &mut [u8]| {
            let settings = RasterizerSettings {
                target_init: match is_wide {
                    true => TargetInit::Clear(paint(Color::TRANSPARENT)),
                    false => TargetInit::SrcOver,
                },
                offset: (-area.left, -(rows.start as i32)),
                ..RasterizerSettings::default()
            };
            if let Some(target) = PixmapMut::new(width as u16, rows.len() as u16, pixels) {
                self.context
                    .render_with(target, &mut self.resources, settings);
            }
        };
        // Nothing follows the last row of the picture, so it is drawn on its own.
        let is_last = bottom == frame.height as usize && left > 0;
        let last = if is_last { bottom - 1 } else { bottom };
        render(top..last, width, &mut buffer[at(left, top)..at(left, last)]);
        if is_last {
            render(last..bottom, width - left, &mut buffer[at(left, last)..]);
        }
        if !is_wide {
            let mut kept = &self.kept[..];
            for y in top..bottom {
                let (row, rest) = kept.split_at(after(y).len());
                buffer[after(y)].copy_from_slice(row);
                kept = rest;
            }
        }
    }

    fn draw(&mut self, command: &Command) {
        let transform = command.transform.as_deref();
        let transform = transform.map(|transform| Affine::new(transform.0));
        // What a shape draws outside of its bounds would stay behind. The bounds do not turn with it.
        // `vello_cpu` 0.5 can draw a faint pixel beside an edge that is almost upright.
        let is_cut = match &command.shape {
            Shape::Text(_) | Shape::Shadow(_) => true,
            Shape::Box(_) | Shape::Image { .. } => transform.is_some(),
            _ => false,
        };
        if is_cut {
            self.context.push_clip_rect(&rect(command.bounds));
        }
        if let Some(transform) = transform {
            self.context.set_transform(transform);
        }
        self.draw_shape(command, transform);
        if transform.is_some() {
            self.context.reset_transform();
        }
        if is_cut {
            self.context.pop_clip();
        }
    }

    fn draw_shape(&mut self, command: &Command, transform: Option<Affine>) {
        match &command.shape {
            Shape::Image {
                rect: area,
                raster,
                tint,
            } => {
                let area = rect(*area);
                if let Some(pixmap) = raster.as_ref().and_then(|r| r.pixels::<Pixmap>()) {
                    self.context
                        .set_paint_transform(Affine::translate((area.x0, area.y0)));
                    self.context.set_tint(tint.map(|color| vello_cpu::Tint {
                        color: paint(color),
                        mode: vello_cpu::TintMode::AlphaMask,
                    }));
                    self.context.set_paint(Image {
                        image: ImageSource::Pixmap(pixmap),
                        sampler: ImageSampler {
                            quality: match transform {
                                Some(_) => ImageQuality::Medium,
                                None => ImageQuality::Low,
                            },
                            ..Default::default()
                        },
                    });
                    self.context.fill_rect(&area);
                    self.context.reset_paint_transform();
                    self.context.reset_tint();
                } else {
                    self.fill(area, 0.0, Color::rgba(128, 128, 128, 48));
                }
            }
            Shape::Outline(area, corners) => {
                let area = rect(*area);
                self.path.truncate(0);
                for (index, &(x, y)) in corners.iter().enumerate() {
                    let p = (
                        area.x0 + area.width() * f64::from(x),
                        area.y0 + area.height() * f64::from(y),
                    );
                    if index == 0 {
                        self.path.move_to(p)
                    } else {
                        self.path.line_to(p)
                    }
                }
                self.path.close_path();
                self.context.set_fill_rule(Fill::EvenOdd);
                self.context.push_clip_path(&self.path);
                self.context.set_fill_rule(Fill::NonZero);
            }
            Shape::Shadow(shape) => self.draw_shadow(shape, command.bounds, transform),
            Shape::Box(shape) => self.draw_box(shape),
            // Nobody knows how far a glyph really reaches: hinting moves its edges, `vello_cpu` can
            // draw spikes when it makes thin letters bolder, and fonts can be damaged. So this one is
            // cut off at its bounds.
            Shape::Text(shape) => {
                for run in &shape.glyphs.runs {
                    self.draw_glyphs(run, shape, transform.is_some());
                }
            }
            Shape::Fade(opacity) => self.context.push_opacity_layer(*opacity),
            Shape::FadeEnd => self.context.pop_layer(),
            Shape::Clip(ClipShape { rect: area, radius }) => {
                if *radius > 0.0 {
                    self.path.truncate(0);
                    self.outline(rect(*area), f64::from(*radius));
                    self.context.push_clip_path(&self.path);
                } else {
                    self.context.push_clip_rect(&rect(*area));
                }
            }
            Shape::ClipEnd => self.context.pop_clip(),
        }
    }

    /// Drops all glyphs if there are too many. Those that are still needed come back when they are
    /// drawn again. That is slow, so it only happens if most of them were not drawn lately.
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

    fn draw_glyphs(&mut self, run: &GlyphRun, shape: &TextShape, is_transformed: bool) {
        let (color, left, top) = (shape.color, shape.left as f32, shape.top as f32);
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
        let glyphs = self.context.glyph_run(&mut self.resources, &font);
        let _ = glyphs
            // With hints, text that grows would need new outlines for every size on its way.
            .hint(!is_transformed)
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

    fn draw_shadow(&mut self, shape: &ShadowShape, bounds: PixelRect, transform: Option<Affine>) {
        let (x, y) = shape.offset;
        let shadow = rect(shape.rect) + Vec2::new(x.into(), y.into());
        self.path.truncate(0);
        // It ends where the bounds do.
        self.outline(rect(bounds), 0.0);
        if let Some(transform) = transform {
            self.path.apply_affine(transform.inverse());
        }
        if !shape.hole.is_empty() {
            self.outline(rect(shape.hole), shape.hole_radius.into());
        }
        self.context.set_paint(paint(shape.color));
        self.context.set_fill_rule(Fill::EvenOdd);
        let deviation = shape.deviation.max(SHARPEST);
        self.context.fill_blurred_rounded_rect_in(
            &self.path,
            &shadow,
            shape.radius,
            deviation,
            false,
        );
        self.context.set_fill_rule(Fill::NonZero);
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

/// Turns the pixels of an area from one [`PixelOrder`] into the other.
fn swap_red_and_blue(buffer: &mut [u8], width: u32, area: PixelRect) {
    let row = width as usize * 4;
    let [left, right] = [area.left, area.right].map(|side| side as usize * 4);
    for line in buffer
        .chunks_exact_mut(row)
        .take(area.bottom as usize)
        .skip(area.top as usize)
    {
        for pixel in line[left..right].as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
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

    use wadi_ui_core::{Margin, Shape};

    use super::*;

    static NOTHING: Areas = Areas::new();

    fn frame(width: u32, height: u32) -> Frame<'static> {
        Frame {
            width,
            height,
            margin: Margin::default(),
            radius: 0.0,
            time: Duration::ZERO,
            commands: &[],
            changed: &NOTHING,
        }
    }

    fn whole(frame: &Frame<'_>) -> Areas {
        Areas::whole(frame.width, frame.height)
    }

    #[test]
    fn a_buffer_or_frame_of_the_wrong_size_is_an_error() {
        let mut painter = Painter::new();
        let wrong = PaintError::BufferSize {
            needed: 24,
            given: 20,
        };
        assert_eq!(
            painter.paint(
                &frame(3, 2),
                &Areas::whole(3, 2),
                PixelOrder::Rgba,
                &mut [0; 20]
            ),
            Err(wrong)
        );
        for (width, height) in [(0, 1), (1, 0), (MAX_PIXELS + 1, 1), (1, u32::MAX)] {
            let refused = painter.paint(&frame(width, height), &NOTHING, PixelOrder::Rgba, &mut []);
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
            commands: &[page, shape].map(|s| Command::new(Shape::Box(s), s.rect)),
            ..frame(40, 40)
        };
        let mut buffer = vec![0; 40 * 40 * 4];
        Painter::new()
            .paint(&frame, &whole(&frame), PixelOrder::Rgba, &mut buffer)
            .unwrap();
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
        assert_eq!(
            painter.paint(
                &frame(3, 2),
                &Areas::whole(3, 2),
                PixelOrder::Rgba,
                &mut buffer
            ),
            Ok(())
        );
        assert_eq!(buffer, [0; 24]);
        assert_eq!(painter.painted_pixels(), 6);
    }
}
