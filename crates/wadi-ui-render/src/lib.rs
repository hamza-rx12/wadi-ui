//! Painters turn the commands of `wadi-ui-core` into pixels.
//!
//! [`Painter`] works on the CPU, with `vello_cpu`. With the feature `gpu`, `GpuPainter` does the same
//! with `vello_gpu`. Neither library shows in this API, so they can be replaced.

#![forbid(unsafe_code)]

mod damage;
#[cfg(feature = "gpu")]
mod gpu;
mod scene;

use std::fmt;
use std::ops::Range;

use glifo::FontEmbolden;
#[cfg(feature = "gpu")]
pub use gpu::{GpuError, GpuPainter};
use scene::{Canvas, GlyphStyle, Scene, paint, same_calls};
use vello_cpu::color::{AlphaColor, Srgb};
use vello_cpu::kurbo::{Affine, BezPath, Diagonal2, Rect};
use vello_cpu::peniko::{Fill, ImageQuality, ImageSampler};
use vello_cpu::{
    Glyph, HintCacheConfig, Image, ImageSource, Pixmap, PixmapMut, RasterizerSettings,
    RenderContext, RenderSettings, ResetOptions, Resources, TargetInit,
};
use wadi_ui_core::{Areas, Color, Frame, MAX_PIXELS, PixelRect, Raster, Shape};

/// Hinting needs a few kilobytes for each font, size and weight. `vello_cpu` keeps 16 of them.
/// If a frame needs one more, it makes all of them again.
const MAX_HINTED: usize = 64;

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
    scene: Scene<CpuCanvas>,
    /// Pixels that are drawn over for a moment.
    kept: Vec<u8>,
    painted_pixels: u64,
}

struct CpuCanvas(RenderContext);

impl Canvas for CpuCanvas {
    type Resources = Resources;

    same_calls!(0, false);

    fn set_picture(
        &mut self,
        raster: &Raster,
        start: (f64, f64),
        quality: ImageQuality,
        tint: Option<Color>,
    ) -> bool {
        let Some(pixmap) = raster.pixels::<Pixmap>() else {
            return false;
        };
        self.0.set_paint_transform(Affine::translate(start));
        self.0.set_tint(tint.map(mask));
        let sampler = ImageSampler {
            quality,
            ..ImageSampler::default()
        };
        self.0.set_paint(Image {
            image: ImageSource::Pixmap(pixmap),
            sampler,
        });
        true
    }
}

/// Fills a picture with a colour, so that only its alpha counts.
fn mask(color: Color) -> vello_cpu::Tint {
    vello_cpu::Tint {
        color: paint(color),
        mode: vello_cpu::TintMode::AlphaMask,
    }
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
            scene: Scene::new(
                CpuCanvas(RenderContext::new_with(1, 1, settings)),
                new_resources(),
            ),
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
        check(frame, buffer)?;
        self.scene.frame += 1;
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
            self.scene.canvas.0.reset();
        }
        if self.scene.limit_glyphs() {
            self.scene.resources = new_resources();
        }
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
        self.scene.canvas.0.reset_with(ResetOptions {
            size: Some((scene.right as u16, scene.bottom as u16)),
            shrink: false,
        });
        self.scene.draw_all(frame.commands, scene, area);
        self.scene.canvas.0.flush();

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
                self.scene
                    .canvas
                    .0
                    .render_with(target, &mut self.scene.resources, settings);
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

/// Copies pixels from one [`PixelOrder`] into the other.
#[cfg(feature = "gpu")]
fn swapped(from: &[u8], to: &mut [u8]) {
    let (from, to) = (from.as_chunks::<4>().0, to.as_chunks_mut::<4>().0);
    for ([a, b, c, d], to) in from.iter().zip(to) {
        *to = [*c, *b, *a, *d];
    }
}

/// Whether a frame can be drawn into this buffer.
fn check(frame: &Frame<'_>, buffer: &[u8]) -> Result<(), PaintError> {
    let sides = 1..=MAX_PIXELS;
    if !sides.contains(&frame.width) || !sides.contains(&frame.height) {
        return Err(PaintError::FrameSize);
    }
    let needed = frame.width as usize * frame.height as usize * 4;
    let given = buffer.len();
    match given == needed {
        true => Ok(()),
        false => Err(PaintError::BufferSize { needed, given }),
    }
}

fn new_resources() -> Resources {
    Resources::with_hint_cache_config(HintCacheConfig {
        max_instances: MAX_HINTED,
    })
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use wadi_ui_core::{BoxShape, Command, Margin, Shape};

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
