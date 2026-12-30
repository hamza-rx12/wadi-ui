//! Draws frames on the GPU, into the same memory as the CPU painter.
//!
//! The picture is copied out of the memory of the GPU. That needs no more power than showing it from
//! there, see `docs/roadmap.md`, and both painters can take turns in one window.

use std::collections::HashMap;
use std::fmt;
use std::future::Future;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::pin::pin;
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::task::{Context, Poll, Waker};
use std::time::Duration;

use glifo::FontEmbolden;
use vello_cpu::Pixmap;
use vello_cpu::color::{AlphaColor, Srgb};
use vello_cpu::kurbo::{Affine, BezPath, Diagonal2, Rect};
use vello_cpu::peniko::{Fill, ImageQuality, ImageSampler};
use vello_cpu::{Glyph, Image, ImageSource};
use vello_gpu::{
    HintCacheConfig, MemorySettings, RenderOptions, RenderSettings, RenderTarget,
    RenderTargetConfig, Renderer, ResetOptions, Resources, TextureBindings, TextureId,
    TextureRegion,
};
use wadi_ui_core::{Areas, Color, Command, Frame, PixelRect, Raster, Shape};

use crate::scene::{Canvas, GlyphStyle, Scene, same_calls};
use crate::{MAX_HINTED, PixelOrder, check, mask, swapped};

/// The order in which most windows need it, so that nothing has to be swapped.
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8Unorm;

/// A GPU that needs longer for one picture hangs.
const PATIENCE: Duration = Duration::from_secs(2);

/// Something stays in the memory of the GPU for so many frames without being drawn. Several windows
/// can draw in turn.
const KEPT_FRAMES: u64 = 60;

/// So many windows of different sizes can draw in turn without new memory for each frame. While a
/// window grows, it has another size each time.
const MAX_TARGETS: usize = 3;

/// Only emoji that are pictures are in the atlas. Other glyphs are drawn from their outlines.
const ATLAS: (u16, u16) = (1024, 1024);

/// Larger emoji do not go into the atlas, and neither do those that are turned. `vello_gpu` cannot draw
/// them in another way.
const MAX_EMOJI: f64 = 128.0;

/// The loader of Vulkan crashes in `libGLX_nvidia` when two threads start or end it at once. It is global
/// itself, so its lock has to be too.
static LOADER: Mutex<()> = Mutex::new(());

/// Why the GPU cannot be used. Everything can be drawn with the [`Painter`](crate::Painter) instead.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GpuError(String);

impl fmt::Display for GpuError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl std::error::Error for GpuError {}

fn error(what: &str, why: impl fmt::Display) -> GpuError {
    GpuError(format!("{what}: {why}"))
}

/// Draws frames on the GPU.
///
/// All of its memory on the GPU goes with it. Use one for all windows.
pub struct GpuPainter {
    device: wgpu::Device,
    queue: wgpu::Queue,
    renderer: Renderer,
    scene: Scene<GpuCanvas>,
    /// The last one was used last.
    targets: Vec<Target>,
    /// The first mistake that the device reported by itself.
    failure: Arc<Mutex<Option<String>>>,
    name: String,
    painted_pixels: u64,
}

/// Memory for a picture on the GPU, and to read it from there.
struct Target {
    size: (u32, u32),
    /// The last frame that was drawn here.
    frame: u64,
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    pixels: wgpu::Buffer,
}

struct GpuCanvas {
    scene: vello_gpu::Scene,
    pictures: Pictures,
}

/// The pictures that are in the memory of the GPU.
struct Pictures {
    device: wgpu::Device,
    queue: wgpu::Queue,
    /// By the address of their pixels.
    known: HashMap<usize, Known>,
    bindings: TextureBindings,
    next: u64,
    frame: u64,
}

struct Known {
    /// Keeps the address, but not the pixels, so nobody mistakes another picture for this one.
    pixels: Weak<Pixmap>,
    id: TextureId,
    /// The last frame that showed it.
    frame: u64,
}

impl fmt::Debug for GpuPainter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GpuPainter")
            .field("name", &self.name)
            .field("painted_pixels", &self.painted_pixels)
            .finish_non_exhaustive()
    }
}

/// Runs something that is ready at once, as everything of `wgpu` is without a browser.
fn now<T>(future: impl Future<Output = T>) -> Option<T> {
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(value) => Some(value),
        Poll::Pending => None,
    }
}

/// Some mistakes in the libraries below are panics. They must not end the application.
fn guarded<T>(run: impl FnOnce() -> Result<T, GpuError>) -> Result<T, GpuError> {
    catch_unwind(AssertUnwindSafe(run)).unwrap_or_else(|panic| {
        let text = panic.downcast_ref::<String>().map(String::as_str);
        let text = text.or_else(|| panic.downcast_ref::<&str>().copied());
        Err(error("a panic", text.unwrap_or("without a reason")))
    })
}

impl GpuPainter {
    /// Starts the GPU. This takes 50 to 300 ms, so do it on another thread. It prefers the GPU that
    /// needs less power, and refuses one that is only imitated by the processor.
    pub fn open() -> Result<Self, GpuError> {
        let _alone = LOADER.lock().unwrap_or_else(PoisonError::into_inner);
        guarded(|| {
            let mut options = wgpu::InstanceDescriptor::new_without_display_handle();
            options.backends = wgpu::Backends::VULKAN;
            options.flags = wgpu::InstanceFlags::empty();
            let instance = wgpu::Instance::new(options);
            let adapter = now(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::LowPower,
                ..Default::default()
            }));
            let adapter = adapter
                .ok_or_else(|| error("no GPU", "no answer"))?
                .map_err(|why| error("no GPU", why))?;
            let info = adapter.get_info();
            if info.device_type == wgpu::DeviceType::Cpu {
                return Err(error("no GPU", "only the processor"));
            }
            let device = now(adapter.request_device(&wgpu::DeviceDescriptor {
                required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
                memory_hints: wgpu::MemoryHints::MemoryUsage,
                ..Default::default()
            }));
            let (device, queue) = device
                .ok_or_else(|| error(&info.name, "no answer"))?
                .map_err(|why| error(&info.name, why))?;
            Self::new(device, queue, info.name)
        })
    }

    fn new(device: wgpu::Device, queue: wgpu::Queue, name: String) -> Result<Self, GpuError> {
        let failure = Arc::new(Mutex::new(None));
        let report = {
            let failure = Arc::clone(&failure);
            move |why: String| {
                let mut failure = failure.lock().unwrap_or_else(PoisonError::into_inner);
                failure.get_or_insert(why);
            }
        };
        // Without this, `wgpu` panics.
        let on_error = report.clone();
        device.on_uncaptured_error(Arc::new(move |why: wgpu::Error| on_error(why.to_string())));
        device.set_device_lost_callback(move |reason, why| report(format!("{reason:?}, {why}")));
        let mut memory = MemorySettings::default();
        memory.glyph_atlas_config.atlas_size = ATLAS;
        let settings = RenderSettings::default()
            .with_memory_settings(memory)
            .with_hint_cache_config(HintCacheConfig {
                max_instances: MAX_HINTED,
            });
        let config = RenderTargetConfig {
            format: FORMAT,
            width: 1,
            height: 1,
        };
        let (renderer, resources) = Renderer::new_with(&device, &queue, &config, settings);
        let canvas = GpuCanvas {
            scene: vello_gpu::Scene::new(1, 1),
            pictures: Pictures {
                device: device.clone(),
                queue: queue.clone(),
                known: HashMap::new(),
                bindings: TextureBindings::new(),
                next: 0,
                frame: 0,
            },
        };
        let new = Self {
            device,
            queue,
            renderer,
            scene: Scene::new(canvas, resources),
            targets: Vec::new(),
            failure,
            name,
            painted_pixels: 0,
        };
        new.check_failure().map(|()| new)
    }

    /// What the GPU calls itself.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The number of pixels written into buffers so far. The GPU itself draws all pixels each time.
    pub fn painted_pixels(&self) -> u64 {
        self.painted_pixels
    }

    /// Loses the GPU, as after a reset of its driver. Only for tests.
    pub fn lose(&self) {
        self.device.destroy();
    }

    /// Whether it can draw a frame. Very large windows and pictures are for the CPU, and so is text with
    /// emoji that is turned or very large.
    pub fn fits(&self, frame: &Frame<'_>) -> bool {
        let limit = self.device.limits().max_texture_dimension_2d;
        let is_difficult = |command: &Command| {
            if let Shape::Image { raster, .. } = &command.shape {
                let pixels = raster.as_ref().and_then(Raster::pixels::<Pixmap>);
                return pixels.is_some_and(|p| u32::from(p.width().max(p.height())) > limit);
            }
            let Shape::Text(text) = &command.shape else {
                return false;
            };
            let transform = command.transform.as_deref();
            let (scale, turn) = transform.map_or((1.0, 0.0), |t| (t.0[0], t.0[1]));
            let mut sizes = text.glyphs.runs.iter().map(|run| f64::from(run.size));
            let mut is_large = || sizes.any(|size| size * scale.abs() > MAX_EMOJI);
            text.glyphs.has_colors && (turn != 0.0 || is_large())
        };
        frame.width.max(frame.height) <= limit && !frame.commands.iter().any(is_difficult)
    }

    /// Replaces the content of some areas of a buffer by the frame, as
    /// [`Painter::paint`](crate::Painter::paint) does.
    ///
    /// The pixels are almost the same as there, but not exactly. So draw everything when a buffer goes
    /// from one painter to the other. After an error the buffer is as it was, and the GPU is of no use
    /// any more.
    pub fn paint(
        &mut self,
        frame: &Frame<'_>,
        areas: &Areas,
        order: PixelOrder,
        buffer: &mut [u8],
    ) -> Result<(), GpuError> {
        check(frame, buffer).map_err(|why| error("a wrong frame", why))?;
        guarded(|| self.draw(frame, areas, order, buffer))
    }

    fn check_failure(&self) -> Result<(), GpuError> {
        let failure = self.failure.lock().unwrap_or_else(PoisonError::into_inner);
        match &*failure {
            Some(why) => Err(error(&self.name, why)),
            None => Ok(()),
        }
    }

    /// The memory for a picture of this size. The others stay for a while.
    fn take_target(&mut self, size: (u32, u32)) -> Target {
        let now = self.scene.frame;
        self.targets.retain(|t| now - t.frame <= KEPT_FRAMES);
        if let Some(at) = self.targets.iter().position(|t| t.size == size) {
            return self.targets.remove(at);
        }
        let too_many = (self.targets.len() + 1).saturating_sub(MAX_TARGETS);
        self.targets.drain(..too_many);
        Target::new(&self.device, size)
    }

    fn draw(
        &mut self,
        frame: &Frame<'_>,
        areas: &Areas,
        order: PixelOrder,
        buffer: &mut [u8],
    ) -> Result<(), GpuError> {
        let (width, height) = (frame.width, frame.height);
        let whole = PixelRect {
            left: 0,
            top: 0,
            right: width as i32,
            bottom: height as i32,
        };
        // One copy is enough for all areas.
        let parts = areas.as_slice().iter().map(|area| area.intersect(whole));
        let parts: Vec<_> = parts.filter(|area| !area.is_empty()).collect();
        let Some(copied) = parts.iter().copied().reduce(PixelRect::union) else {
            return Ok(());
        };
        self.scene.frame += 1;
        let mut target = self.take_target((width, height));
        target.frame = self.scene.frame;
        let canvas = &mut self.scene.canvas;
        // `check` made sure that it fits.
        canvas.scene.reset_with(ResetOptions {
            size: Some((width as u16, height as u16)),
            shrink: false,
        });
        self.scene.canvas.pictures.begin();
        self.scene.draw_all(frame.commands, whole, whole);

        let mut encoder = self.device.create_command_encoder(&Default::default());
        let view = RenderTarget {
            view: &target.view,
            depth_view: None,
        };
        let drawn = self.renderer.render(
            &self.scene.canvas.scene,
            &mut self.scene.resources,
            &mut encoder,
            view,
            &self.scene.canvas.pictures.bindings,
            RenderOptions::default(),
        );
        drawn.map_err(|why| error(&self.name, why))?;
        let row = target.copy(&mut encoder, copied);
        let work = self.queue.submit([encoder.finish()]);
        let pixels = target.pixels.slice(..);
        // If this fails, the range below cannot be had.
        pixels.map_async(wgpu::MapMode::Read, |_| {});
        let done = self.device.poll(wgpu::PollType::Wait {
            submission_index: Some(work),
            timeout: Some(PATIENCE),
        });
        self.check_failure()?;
        done.map_err(|why| error(&self.name, why))?;
        {
            let mapped = pixels.get_mapped_range();
            let mapped = mapped.map_err(|why| error(&self.name, why))?;
            for part in &parts {
                let length = (part.right - part.left) as usize * 4;
                for y in part.top..part.bottom {
                    let from =
                        (y - copied.top) as usize * row + (part.left - copied.left) as usize * 4;
                    let to = (y as usize * width as usize + part.left as usize) * 4;
                    let (from, to) = (&mapped[from..][..length], &mut buffer[to..][..length]);
                    match order {
                        PixelOrder::Bgra => to.copy_from_slice(from),
                        PixelOrder::Rgba => swapped(from, to),
                    }
                }
                self.painted_pixels += part.pixels();
            }
        }
        target.pixels.unmap();
        self.targets.push(target);
        if self.scene.limit_glyphs() {
            self.renderer.reset_and_shrink(&mut self.scene.resources);
        }
        Ok(())
    }
}

impl Target {
    fn new(device: &wgpu::Device, size: (u32, u32)) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: extent(size),
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let pixels = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(row_length(size.0)) * u64::from(size.1),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            size,
            frame: 0,
            view: texture.create_view(&Default::default()),
            texture,
            pixels,
        }
    }

    /// Copies an area to where it can be read, and returns the length of its rows there.
    fn copy(&self, encoder: &mut wgpu::CommandEncoder, area: PixelRect) -> usize {
        let [left, top, right, bottom] =
            [area.left, area.top, area.right, area.bottom].map(|side| side as u32);
        let row = row_length(right - left);
        let mut from = self.texture.as_image_copy();
        from.origin = wgpu::Origin3d {
            x: left,
            y: top,
            z: 0,
        };
        let to = wgpu::TexelCopyBufferInfo {
            buffer: &self.pixels,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: None,
            },
        };
        encoder.copy_texture_to_buffer(from, to, extent((right - left, bottom - top)));
        row as usize
    }
}

/// Rows in a buffer have to begin at such a multiple.
fn row_length(width: u32) -> u32 {
    (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
}

fn extent((width, height): (u32, u32)) -> wgpu::Extent3d {
    wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    }
}

impl Pictures {
    /// Drops what nobody has shown for some time, or what does not exist any more.
    fn begin(&mut self) {
        self.frame += 1;
        let Self {
            known, bindings, ..
        } = self;
        known.retain(|_, picture| {
            let stays =
                picture.pixels.strong_count() > 0 && self.frame - picture.frame <= KEPT_FRAMES;
            if !stays {
                bindings.remove(picture.id);
            }
            stays
        });
    }

    /// The number of a picture, which is in the memory of the GPU from now on.
    fn get(&mut self, pixmap: &Arc<Pixmap>) -> TextureId {
        let address = Arc::as_ptr(pixmap).addr();
        if let Some(known) = self.known.get_mut(&address) {
            known.frame = self.frame;
            return known.id;
        }
        let size = extent((pixmap.width().into(), pixmap.height().into()));
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let layout = wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(size.width * 4),
            rows_per_image: None,
        };
        let pixels = pixmap.data_as_u8_slice();
        self.queue
            .write_texture(texture.as_image_copy(), pixels, layout, size);
        let id = TextureId(self.next);
        self.next += 1;
        self.bindings
            .insert(id, texture.create_view(&Default::default()));
        let known = Known {
            pixels: Arc::downgrade(pixmap),
            id,
            frame: self.frame,
        };
        self.known.insert(address, known);
        id
    }
}

impl Canvas for GpuCanvas {
    type Resources = Resources;

    same_calls!(scene, true);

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
        let id = self.pictures.get(&pixmap);
        self.scene.set_paint_transform(Affine::translate(start));
        self.scene.set_tint(tint.map(mask));
        let sampler = ImageSampler {
            quality,
            ..ImageSampler::default()
        };
        self.scene.set_paint(Image {
            image: ImageSource::external_texture(id, TextureRegion::Full, true),
            sampler,
        });
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wadi_ui_core::{BoxShape, Margin};

    /// `None` if this computer has no GPU.
    fn gpu() -> Option<GpuPainter> {
        let painter = GpuPainter::open();
        painter.map_err(|why| eprintln!("not tested: {why}")).ok()
    }

    fn frame<'a>(size: (u32, u32), commands: &'a [Command], changed: &'a Areas) -> Frame<'a> {
        Frame {
            width: size.0,
            height: size.1,
            margin: Margin::default(),
            radius: 0.0,
            time: Duration::ZERO,
            commands,
            changed,
        }
    }

    fn page(size: (u32, u32), color: Color) -> Command {
        let rect = PixelRect {
            left: 0,
            top: 0,
            right: size.0 as i32,
            bottom: size.1 as i32,
        };
        let page = BoxShape {
            rect,
            radius: 0.0,
            background: color,
            border: 0,
            border_color: color,
        };
        Command::new(Shape::Box(page), rect)
    }

    #[test]
    fn several_threads_can_start_and_end_it_at_once() {
        if gpu().is_none() {
            return;
        }
        std::thread::scope(|scope| {
            for _ in 0..6 {
                scope.spawn(|| (0..2).for_each(|_| drop(gpu().unwrap())));
            }
        });
    }

    #[test]
    fn only_the_areas_are_written() {
        let Some(mut gpu) = gpu() else { return };
        // Rows of this width need padding on the GPU.
        let size = (75, 40);
        // The right part is black, so it matters which pixels come from where.
        let mut black = page(size, Color::rgb(0, 0, 0));
        black.bounds.left = 68;
        let Shape::Box(shape) = &mut black.shape else {
            unreachable!()
        };
        shape.rect.left = 68;
        let commands = [page(size, Color::rgb(250, 100, 50)), black];
        for (order, color) in [
            (PixelOrder::Bgra, [50, 100, 250, 255]),
            (PixelOrder::Rgba, [250, 100, 50, 255]),
        ] {
            let area = PixelRect {
                left: 3,
                top: 5,
                right: 70,
                bottom: 21,
            };
            // The second one reaches out of the picture.
            let other = PixelRect {
                left: 60,
                top: 35,
                right: 90,
                bottom: 50,
            };
            let mut areas = Areas::default();
            areas.add(area);
            areas.add(other);
            let mut buffer = vec![7; 75 * 40 * 4];
            gpu.paint(&frame(size, &commands, &areas), &areas, order, &mut buffer)
                .unwrap();
            for (index, pixel) in buffer.as_chunks::<4>().0.iter().enumerate() {
                let (x, y) = (index as i32 % 75, index as i32 / 75);
                let is_in = |a: PixelRect| x >= a.left && x < a.right && y >= a.top && y < a.bottom;
                let expected = match is_in(area) || is_in(other) {
                    true if x >= 68 => [0, 0, 0, 255],
                    true => color,
                    false => [7; 4],
                };
                assert_eq!(*pixel, expected, "at {x}, {y}");
            }
        }
        assert_eq!(gpu.painted_pixels(), 2 * (67 * 16 + 15 * 5));
    }

    #[test]
    fn a_lost_gpu_is_an_error_and_leaves_the_buffer_alone() {
        let Some(mut gpu) = gpu() else { return };
        let size = (64, 32);
        let commands = [page(size, Color::rgb(1, 2, 3))];
        let all = Areas::whole(64, 32);
        let mut buffer = vec![0; 64 * 32 * 4];
        let frame = frame(size, &commands, &all);
        gpu.paint(&frame, &all, PixelOrder::Bgra, &mut buffer)
            .unwrap();
        assert_eq!(buffer[..4], [3, 2, 1, 255]);
        gpu.lose();
        buffer.fill(9);
        for _ in 0..2 {
            let result = gpu.paint(&frame, &all, PixelOrder::Bgra, &mut buffer);
            assert!(result.is_err());
            assert!(buffer.iter().all(|byte| *byte == 9));
        }
    }

    #[test]
    fn windows_of_several_sizes_keep_their_memory_for_a_while() {
        let Some(mut gpu) = gpu() else { return };
        let mut draw = |width: u32| {
            let size = (width, 20);
            let commands = [page(size, Color::rgb(9, 8, 7))];
            let all = Areas::whole(size.0, size.1);
            let mut buffer = vec![0; width as usize * 20 * 4];
            let frame = frame(size, &commands, &all);
            gpu.paint(&frame, &all, PixelOrder::Rgba, &mut buffer)
                .unwrap();
            assert!(
                buffer
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .all(|p| *p == [9, 8, 7, 255])
            );
            let sizes = gpu.targets.iter().map(|target| target.size.0);
            sizes.collect::<Vec<_>>()
        };
        assert_eq!(draw(10), [10]);
        assert_eq!(draw(20), [10, 20]);
        assert_eq!(draw(10), [20, 10]);
        // The oldest go first.
        assert_eq!(draw(30), [20, 10, 30]);
        assert_eq!(draw(40), [10, 30, 40]);
        for _ in 0..KEPT_FRAMES + 1 {
            draw(40);
        }
        assert_eq!(draw(40), [40]);
    }

    #[test]
    fn what_is_too_large_or_too_difficult_is_for_the_cpu() {
        let Some(gpu) = gpu() else { return };
        let limit = gpu.device.limits().max_texture_dimension_2d;
        let all = Areas::default();
        assert!(gpu.fits(&frame((limit, 9), &[], &all)));
        assert!(!gpu.fits(&frame((9, limit + 1), &[], &all)));
        let picture = |width: u32| {
            let rect = PixelRect {
                left: 0,
                top: 0,
                right: 9,
                bottom: 9,
            };
            let raster = crate::raster((width, 1), vec![255; width as usize * 4]);
            let shape = Shape::Image {
                rect,
                raster: Some(raster.unwrap()),
                tint: None,
            };
            [Command::new(shape, rect)]
        };
        assert!(gpu.fits(&frame((9, 9), &picture(limit), &all)));
        if limit < wadi_ui_core::MAX_PIXELS {
            assert!(!gpu.fits(&frame((9, 9), &picture(limit + 1), &all)));
        }
    }

    #[test]
    fn a_mistake_that_only_the_device_notices_is_an_error() {
        let Some(mut gpu) = gpu() else { return };
        let size = (64, 32);
        let commands = [page(size, Color::rgb(1, 2, 3))];
        let all = Areas::whole(64, 32);
        // Nothing can be mapped for reading and writing at once.
        let _ = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 4,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::MAP_WRITE,
            mapped_at_creation: false,
        });
        let mut buffer = vec![9; 64 * 32 * 4];
        let frame = frame(size, &commands, &all);
        let result = gpu.paint(&frame, &all, PixelOrder::Bgra, &mut buffer);
        assert!(result.is_err());
        assert!(buffer.iter().all(|byte| *byte == 9));
    }

    #[test]
    fn pictures_leave_the_gpu_with_the_application_or_after_some_frames() {
        let Some(mut gpu) = gpu() else { return };
        let pictures = &mut gpu.scene.canvas.pictures;
        let new = || Arc::new(Pixmap::new(4, 4));
        let (kept, dropped) = (new(), new());
        pictures.begin();
        let id = pictures.get(&kept);
        assert_ne!(pictures.get(&dropped), id);
        assert_eq!(pictures.get(&kept), id);
        drop(dropped);
        pictures.begin();
        assert_eq!(pictures.known.len(), 1);
        for _ in 0..KEPT_FRAMES - 1 {
            pictures.begin();
        }
        assert_eq!(pictures.known.len(), 1);
        pictures.begin();
        assert_eq!(pictures.known.len(), 0);
        assert_ne!(pictures.get(&kept), id);
    }
}
