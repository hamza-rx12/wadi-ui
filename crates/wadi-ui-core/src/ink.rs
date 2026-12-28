//! How far glyphs reach. Drawing only what changed depends on it.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};

use skrifa::instance::{LocationRef, NormalizedCoord, Size};
use skrifa::outline::DrawSettings;
use skrifa::outline::pen::ControlBoundsPen;
use skrifa::raw::TableProvider;
use skrifa::{FontRef, GlyphId, MetadataProvider};

use crate::text::GlyphRun;

/// More glyphs than an interface shows at once. An entry takes about 40 bytes.
const MAX_GLYPHS: usize = 4096;

/// Painters move strokes to whole pixels and smooth the edges, so ink can reach further than the
/// outline in the font: left, top, right and bottom. Accents of small letters move up the most.
const ROUNDING: [f32; 4] = [1.0, 2.0, 1.0, 1.0];

/// Letters that a painter makes bolder grow by a 48th of their size, and up to four times as much
/// at sharp corners.
const BOLDER: f32 = 4.0 / 48.0;

/// What is known about the glyphs that were used lately.
#[derive(Debug, Default)]
pub(crate) struct Ink {
    /// The key is a hash of the font and its variations, and the number of the glyph.
    glyphs: HashMap<(u64, u32), Extent>,
}

/// How far a glyph reaches from its origin, as parts of the font size: left, top, right, bottom.
#[derive(Clone, Copy, Debug)]
enum Extent {
    /// It has no ink, like a space.
    Empty,
    Outline([f32; 4]),
    /// It has colours of its own, or it is damaged.
    Unknown,
}

impl Ink {
    /// Extends an area so that it holds all glyphs of a run. Returns whether some of them can
    /// have colours of their own.
    pub(crate) fn cover(&mut self, run: &GlyphRun, area: &mut [f32; 4]) -> bool {
        let mut any_colors = false;
        let mut hasher = DefaultHasher::new();
        (run.font.id(), run.font.index(), &run.variations).hash(&mut hasher);
        let kind = hasher.finish();
        if self.glyphs.len() > MAX_GLYPHS {
            self.glyphs.clear();
        }
        let mut font = None;
        let bolder = if run.embolden { BOLDER * run.size } else { 0.0 };
        let around = ROUNDING.map(|side| side + bolder);
        for glyph in &run.glyphs {
            let extent = self.glyphs.entry((kind, glyph.id)).or_insert_with(|| {
                let font = font.get_or_insert_with(|| Outlines::new(run));
                let font = font.as_ref();
                font.map_or(Extent::Unknown, |font| font.extent(glyph.id))
            });
            let reach = match extent {
                Extent::Empty => continue,
                Extent::Outline(reach) => *reach,
                // A picture is about as large as the font. The painter cuts off the rest.
                Extent::Unknown => {
                    any_colors = true;
                    [-1.0, -2.0, 2.5, 1.0]
                }
            };
            let [left, top, right, bottom] = reach.map(|reach| reach * run.size);
            area[0] = area[0].min(glyph.x + left - around[0]);
            area[1] = area[1].min(glyph.y + top - around[1]);
            area[2] = area[2].max(glyph.x + right + around[2]);
            area[3] = area[3].max(glyph.y + bottom + around[3]);
        }
        any_colors
    }
}

struct Outlines<'a> {
    font: FontRef<'a>,
    coords: Vec<NormalizedCoord>,
    units: f32,
}

impl<'a> Outlines<'a> {
    fn new(run: &'a GlyphRun) -> Option<Self> {
        let file = run.font.data().as_ref().as_ref();
        let font = FontRef::from_index(file, run.font.index()).ok()?;
        let units = font.head().ok()?.units_per_em();
        let coords = run.variations.iter().copied();
        (units > 0).then(|| Self {
            font,
            coords: coords.map(NormalizedCoord::from_bits).collect(),
            units: units.into(),
        })
    }

    fn extent(&self, glyph: u32) -> Extent {
        let id = GlyphId::new(glyph);
        let has_picture = self
            .font
            .bitmap_strikes()
            .iter()
            .any(|s| s.get(id).is_some());
        if has_picture || self.font.color_glyphs().get(id).is_some() {
            return Extent::Unknown;
        }
        let Some(outline) = self.font.outline_glyphs().get(id) else {
            return Extent::Empty;
        };
        // The box that is stored in the font is not used, because it can be wrong.
        let settings = DrawSettings::unhinted(Size::unscaled(), LocationRef::new(&self.coords));
        let mut pen = ControlBoundsPen::default();
        if outline.draw(settings, &mut pen).is_err() {
            return Extent::Unknown;
        }
        pen.bounding_box().map_or(Extent::Empty, |reach| {
            let reach = [reach.x_min, -reach.y_max, reach.x_max, -reach.y_min];
            Extent::Outline(reach.map(|reach| reach / self.units))
        })
    }
}
