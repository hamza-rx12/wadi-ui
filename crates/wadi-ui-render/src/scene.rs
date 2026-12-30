//! What the shapes of `wadi-ui-core` look like, for every painter.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

use vello_cpu::Glyph;
use vello_cpu::color::{AlphaColor, Srgb};
use vello_cpu::kurbo::{Affine, BezPath, Rect, RoundedRect, Shape as _, Vec2};
use vello_cpu::peniko::{Blob, Fill, FontData, ImageQuality};
use wadi_ui_core::{
    BoxShape, ClipShape, Color, Command, GlyphRun, PixelRect, Raster, ShadowShape, Shape, TextShape,
};

use crate::damage::Font;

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

/// Glyphs of this many frames count as needed, because several windows can draw in turn.
const RECENT_FRAMES: u64 = 4;

/// How much bolder letters become if their font has no bold ones, on each side and as a part
/// of the font size.
const EMBOLDEN: f64 = 1.0 / 48.0;

/// Without any blur, the edge of a shadow would have steps at round corners.
const SHARPEST: f32 = 0.4;

/// The part of a painter library that the shapes need. All of it works like the function with the same
/// name in `vello_cpu`.
#[allow(missing_docs)]
pub(crate) trait Canvas {
    type Resources;
    fn push_clip_rect(&mut self, rect: &Rect);
    fn push_clip_path(&mut self, path: &BezPath);
    fn pop_clip(&mut self);
    fn push_opacity_layer(&mut self, opacity: f32);
    fn pop_layer(&mut self);
    fn set_transform(&mut self, transform: Affine);
    fn reset_transform(&mut self);
    fn set_fill_rule(&mut self, rule: Fill);
    fn set_color(&mut self, color: AlphaColor<Srgb>);
    fn fill_rect(&mut self, rect: &Rect);
    fn fill_path(&mut self, path: &BezPath);
    /// Fills a path with the shadow of a box.
    fn fill_blurred(&mut self, path: &BezPath, rect: &Rect, radius: f32, deviation: f32);
    fn fill_glyphs(
        &mut self,
        resources: &mut Self::Resources,
        style: &GlyphStyle<'_>,
        glyphs: impl Iterator<Item = Glyph> + Clone,
    );
    /// Fills what follows with a picture that begins at this place, until
    /// [`Canvas::reset_picture`]. Returns whether it knows the format.
    fn set_picture(
        &mut self,
        raster: &Raster,
        start: (f64, f64),
        quality: ImageQuality,
        tint: Option<Color>,
    ) -> bool;
    fn reset_picture(&mut self);
}

/// Everything about glyphs but their places.
pub(crate) struct GlyphStyle<'a> {
    pub(crate) font: &'a FontData,
    pub(crate) size: f32,
    /// By so many pixels on each side.
    pub(crate) bolder: f64,
    pub(crate) variations: &'a [i16],
    pub(crate) has_hints: bool,
    /// Whether some of them are pictures.
    pub(crate) has_pictures: bool,
}

/// The calls that are the same in `vello_cpu` and `vello_gpu`, which have no trait for them.
macro_rules! same_calls {
    // `$has_atlas` says whether glyphs that are pictures have to be in the atlas.
    ($canvas:tt, $has_atlas:literal) => {
        fn push_clip_rect(&mut self, rect: &Rect) {
            self.$canvas.push_clip_rect(rect);
        }
        fn push_clip_path(&mut self, path: &BezPath) {
            self.$canvas.push_clip_path(path);
        }
        fn pop_clip(&mut self) {
            self.$canvas.pop_clip();
        }
        fn push_opacity_layer(&mut self, opacity: f32) {
            self.$canvas.push_opacity_layer(opacity);
        }
        fn pop_layer(&mut self) {
            self.$canvas.pop_layer();
        }
        fn set_transform(&mut self, transform: Affine) {
            self.$canvas.set_transform(transform);
        }
        fn reset_transform(&mut self) {
            self.$canvas.reset_transform();
        }
        fn set_fill_rule(&mut self, rule: Fill) {
            self.$canvas.set_fill_rule(rule);
        }
        fn set_color(&mut self, color: AlphaColor<Srgb>) {
            self.$canvas.set_paint(color);
        }
        fn fill_rect(&mut self, rect: &Rect) {
            self.$canvas.fill_rect(rect);
        }
        fn fill_path(&mut self, path: &BezPath) {
            self.$canvas.fill_path(path);
        }
        fn fill_blurred(&mut self, path: &BezPath, rect: &Rect, radius: f32, deviation: f32) {
            self.$canvas
                .fill_blurred_rounded_rect_in(path, rect, radius, deviation, false);
        }
        fn fill_glyphs(
            &mut self,
            resources: &mut Self::Resources,
            style: &GlyphStyle<'_>,
            glyphs: impl Iterator<Item = Glyph> + Clone,
        ) {
            let bolder = Diagonal2::new(style.bolder, style.bolder);
            let glyph_run = self.$canvas.glyph_run(resources, style.font);
            let _ = glyph_run
                .atlas_cache($has_atlas && style.has_pictures)
                .hint(style.has_hints)
                .font_size(style.size)
                .font_embolden(FontEmbolden::new(bolder))
                .normalized_coords(style.variations)
                .fill_glyphs(glyphs);
        }
        fn reset_picture(&mut self) {
            self.$canvas.reset_paint_transform();
            self.$canvas.reset_tint();
        }
    };
}
pub(crate) use same_calls;

/// Draws commands on a canvas, and remembers which glyphs are fine.
pub(crate) struct Scene<C: Canvas> {
    pub(crate) canvas: C,
    pub(crate) resources: C::Resources,
    /// Every glyph that was drawn since the resources were new: a hash of its font, size and
    /// variations, and its number in the font.
    glyphs: HashMap<(u64, u32), Known>,
    /// Counts the frames.
    pub(crate) frame: u64,
    path: BezPath,
}

/// What is known about a glyph.
struct Known {
    /// Whether it can be drawn.
    is_sound: bool,
    /// Whether it has colours of its own, like emoji.
    has_colors: bool,
    /// Whether it is a picture.
    is_picture: bool,
    /// The last frame that showed it.
    frame: u64,
}

impl<C: Canvas> Scene<C> {
    pub(crate) fn new(canvas: C, resources: C::Resources) -> Self {
        Self {
            canvas,
            resources,
            glyphs: HashMap::new(),
            frame: 0,
            path: BezPath::new(),
        }
    }

    /// Draws the commands that reach into an area. The canvas covers the scene.
    pub(crate) fn draw_all(&mut self, commands: &[Command], scene: PixelRect, area: PixelRect) {
        // The size of the scene already ends it at the right and at the bottom. But `vello_cpu` 0.5
        // panics when a round clip and something in it go on behind the right side, unless there
        // is another clip around them.
        let goes_on = |command: &Command| match &command.shape {
            Shape::Outline(..) | Shape::Clip(_) if command.transform.is_some() => true,
            Shape::Outline(area, _) => area.right >= scene.right,
            Shape::Clip(clip) => clip.radius > 0.0 && clip.rect.right >= scene.right,
            _ => false,
        };
        let is_clipped = (scene.left, scene.top) != (0, 0) || commands.iter().any(goes_on);
        if is_clipped {
            self.canvas.push_clip_rect(&rect(scene));
        }
        for command in commands {
            if !command.bounds.intersect(area).is_empty() {
                self.draw(command);
            }
        }
        if is_clipped {
            self.canvas.pop_clip();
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
            self.canvas.push_clip_rect(&rect(command.bounds));
        }
        if let Some(transform) = transform {
            self.canvas.set_transform(transform);
        }
        self.draw_shape(command, transform);
        if transform.is_some() {
            self.canvas.reset_transform();
        }
        if is_cut {
            self.canvas.pop_clip();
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
                let quality = match transform {
                    Some(_) => ImageQuality::Medium,
                    None => ImageQuality::Low,
                };
                let start = (area.x0, area.y0);
                let is_there = raster
                    .as_ref()
                    .is_some_and(|raster| self.canvas.set_picture(raster, start, quality, *tint));
                if is_there {
                    self.canvas.fill_rect(&area);
                    self.canvas.reset_picture();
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
                self.canvas.set_fill_rule(Fill::EvenOdd);
                self.canvas.push_clip_path(&self.path);
                self.canvas.set_fill_rule(Fill::NonZero);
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
            Shape::Fade(opacity) => self.canvas.push_opacity_layer(*opacity),
            Shape::FadeEnd => self.canvas.pop_layer(),
            Shape::Clip(ClipShape { rect: area, radius }) => {
                if *radius > 0.0 {
                    self.path.truncate(0);
                    self.outline(rect(*area), f64::from(*radius));
                    self.canvas.push_clip_path(&self.path);
                } else {
                    self.canvas.push_clip_rect(&rect(*area));
                }
            }
            Shape::ClipEnd => self.canvas.pop_clip(),
        }
    }

    fn draw_glyphs(&mut self, run: &GlyphRun, shape: &TextShape, is_transformed: bool) {
        let (color, left, top) = (shape.color, shape.left as f32, shape.top as f32);
        let (id, index) = (run.font.id(), run.font.index());
        let mut hasher = DefaultHasher::new();
        let kind = (id, index, run.size.to_bits(), run.embolden, &run.variations);
        kind.hash(&mut hasher);
        let kind = hasher.finish();
        let (mut any_sound, mut any_colors, mut any_pictures) = (false, false, false);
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
                    is_picture: font.is_some_and(|font| font.is_picture(glyph.id)),
                    frame: 0,
                }
            });
            known.frame = self.frame;
            any_sound |= known.is_sound;
            any_colors |= known.has_colors;
            any_pictures |= known.is_picture;
        }
        if !any_sound {
            // `glifo` opens the font even for nothing, and panics if it cannot.
            return;
        }

        // Emoji ignore the colour of the text. They need a layer to fade together with it.
        let layer = any_colors && color.a < 255;
        if layer {
            let opacity = f32::from(color.a) / 255.0;
            self.canvas.push_opacity_layer(opacity);
        }
        let opaque = Color { a: 255, ..color };
        self.canvas
            .set_color(paint(if layer { opaque } else { color }));
        let file = Blob::from_raw_parts(Arc::clone(run.font.data()), id);
        let font = FontData::new(file, index);
        let bolder = if run.embolden { EMBOLDEN } else { 0.0 } * f64::from(run.size);
        let known = &self.glyphs;
        let sound = run.glyphs.iter().filter(|g| known[&(kind, g.id)].is_sound);
        // Damaged glyphs are left out, here and above. The rest of the text is still useful.
        let style = GlyphStyle {
            font: &font,
            size: run.size,
            bolder,
            variations: &run.variations,
            // With hints, text that grows would need new outlines for every size on its way.
            has_hints: !is_transformed,
            has_pictures: any_pictures,
        };
        let glyphs = sound.map(|glyph| Glyph {
            id: glyph.id,
            x: left + glyph.x,
            y: top + glyph.y,
        });
        self.canvas.fill_glyphs(&mut self.resources, &style, glyphs);
        if layer {
            self.canvas.pop_layer();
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
        self.canvas.set_color(paint(shape.color));
        self.canvas.set_fill_rule(Fill::EvenOdd);
        let deviation = shape.deviation.max(SHARPEST);
        self.canvas
            .fill_blurred(&self.path, &shadow, shape.radius, deviation);
        self.canvas.set_fill_rule(Fill::NonZero);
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
        self.canvas.set_color(paint(shape.border_color));
        self.canvas.set_fill_rule(Fill::EvenOdd);
        self.canvas.fill_path(&self.path);
        self.canvas.set_fill_rule(Fill::NonZero);
    }

    fn fill(&mut self, rect: Rect, radius: f64, color: Color) {
        if color.a == 0 || rect.width() <= 0.0 || rect.height() <= 0.0 {
            return;
        }
        self.canvas.set_color(paint(color));
        if radius > 0.0 {
            self.path.truncate(0);
            self.outline(rect, radius);
            self.canvas.fill_path(&self.path);
        } else {
            self.canvas.fill_rect(&rect);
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
    /// Forgets all glyphs if there are too many, and returns whether the resources have to go too. Those
    /// that are still needed come back when they are drawn again. That is slow, so it only happens if
    /// most of them were not drawn lately.
    pub(crate) fn limit_glyphs(&mut self) -> bool {
        let count = self.glyphs.len();
        let is_recent = |known: &&Known| self.frame - known.frame < RECENT_FRAMES;
        let is_full =
            count > MAX_GLYPHS && count > 2 * self.glyphs.values().filter(is_recent).count();
        if is_full {
            self.glyphs = HashMap::new();
        }
        is_full
    }
}

pub(crate) fn rect(rect: PixelRect) -> Rect {
    Rect::new(
        rect.left.into(),
        rect.top.into(),
        rect.right.into(),
        rect.bottom.into(),
    )
}

pub(crate) fn paint(color: Color) -> AlphaColor<Srgb> {
    AlphaColor::from_rgba8(color.r, color.g, color.b, color.a)
}
