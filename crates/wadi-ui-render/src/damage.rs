//! Looks at glyphs before they are drawn first, because `glifo` panics on some kinds of damage.

use skrifa::color::{Brush, ColorPainter, ColorStop, CompositeMode, Transform};
use skrifa::instance::{LocationRef, NormalizedCoord, Size};
use skrifa::outline::pen::NullPen;
use skrifa::outline::{
    DrawSettings, Engine, HintingInstance, HintingOptions, OutlineGlyphCollection, SmoothMode,
    Target,
};
use skrifa::raw::TableProvider;
use skrifa::raw::types::BoundingBox;
use skrifa::{FontRef, GlyphId, MetadataProvider};

/// How `glifo` moves horizontal strokes to whole pixels. It does not hand these options on.
const HINTING: HintingOptions = HintingOptions {
    engine: Engine::AutoFallback,
    target: Target::Smooth {
        mode: SmoothMode::Lcd,
        symmetric_rendering: false,
        preserve_linear_metrics: true,
    },
};

/// A font that is sound as a whole, at one size and one point of its variations.
pub(crate) struct Font<'a> {
    font: FontRef<'a>,
    outlines: OutlineGlyphCollection<'a>,
    size: Size,
    coords: Vec<NormalizedCoord>,
    hinting: Option<HintingInstance>,
}

impl<'a> Font<'a> {
    /// `None` if nothing of this font can be drawn.
    pub(crate) fn new(file: &'a [u8], index: u32, size: f32, coords: &[i16]) -> Option<Self> {
        let font = FontRef::from_index(file, index).ok()?;
        if font.head().ok()?.units_per_em() == 0 {
            return None;
        }
        let coords: Vec<_> = coords
            .iter()
            .copied()
            .map(NormalizedCoord::from_bits)
            .collect();
        let size = Size::new(size);
        let outlines = font.outline_glyphs();
        let hinting = HintingInstance::new(&outlines, size, &coords[..], HINTING);
        Some(Self {
            font,
            outlines,
            size,
            coords,
            hinting: hinting.ok(),
        })
    }

    pub(crate) fn can_draw(&self, glyph: u32) -> bool {
        let glyph = GlyphId::new(glyph);
        let Some(color_glyph) = self.font.color_glyphs().get(glyph) else {
            let hinted = self.hinting.as_ref();
            let hinted = hinted.map(|hinting| DrawSettings::hinted(hinting, false));
            return self.has_sound_outline(glyph, hinted.unwrap_or(self.unhinted()));
        };
        let colors = self.font.cpal().ok().and_then(|palettes| {
            let colors = palettes.color_records_array()?.ok()?;
            Some(colors.len())
        });
        let mut parts = Parts {
            font: self,
            colors,
            are_sound: true,
        };
        // `glifo` draws what comes before an error.
        let _ = color_glyph.paint(LocationRef::new(&self.coords), &mut parts);
        parts.are_sound
    }

    /// Whether a glyph is a picture. Coloured shapes come first if it has both.
    pub(crate) fn is_picture(&self, glyph: u32) -> bool {
        let glyph = GlyphId::new(glyph);
        let pictures = self.font.bitmap_strikes();
        self.font.color_glyphs().get(glyph).is_none()
            && pictures.glyph_for_size(self.size, glyph).is_some()
    }

    /// Whether a glyph brings its own colours, as a picture or as coloured shapes.
    pub(crate) fn has_colors(&self, glyph: u32) -> bool {
        let glyph = GlyphId::new(glyph);
        let pictures = self.font.bitmap_strikes();
        self.font.color_glyphs().get(glyph).is_some()
            || pictures.glyph_for_size(self.size, glyph).is_some()
    }

    fn unhinted(&self) -> DrawSettings<'_> {
        DrawSettings::unhinted(Size::unscaled(), LocationRef::new(&self.coords))
    }

    /// Whether an outline can be read. A glyph without one, such as a bitmap, is fine too.
    fn has_sound_outline(&self, glyph: GlyphId, settings: DrawSettings<'_>) -> bool {
        let outline = self.outlines.get(glyph);
        outline.is_none_or(|outline| outline.draw(settings, &mut NullPen).is_ok())
    }
}

/// Visits everything that a colour glyph is made of.
struct Parts<'a> {
    font: &'a Font<'a>,
    /// The number of colours in the font. Without any, `glifo` uses black.
    colors: Option<usize>,
    are_sound: bool,
}

impl Parts<'_> {
    fn has_color(&self, index: u16) -> bool {
        // The last number means the colour of the text.
        index == u16::MAX || self.colors.is_none_or(|colors| usize::from(index) < colors)
    }

    fn has_colors(&self, stops: &[ColorStop]) -> bool {
        !stops.is_empty() && stops.iter().all(|stop| self.has_color(stop.palette_index))
    }
}

impl ColorPainter for Parts<'_> {
    fn push_clip_glyph(&mut self, glyph: GlyphId) {
        self.are_sound &= self.font.has_sound_outline(glyph, self.font.unhinted());
    }

    fn fill(&mut self, brush: Brush<'_>) {
        self.are_sound &= match brush {
            Brush::Solid { palette_index, .. } => self.has_color(palette_index),
            Brush::LinearGradient { color_stops, .. }
            | Brush::RadialGradient { color_stops, .. }
            | Brush::SweepGradient { color_stops, .. } => self.has_colors(color_stops),
        };
    }

    fn push_transform(&mut self, _: Transform) {}
    fn pop_transform(&mut self) {}
    fn push_clip_box(&mut self, _: BoundingBox<f32>) {}
    fn pop_clip(&mut self) {}
    fn push_layer(&mut self, _: CompositeMode) {}
}
