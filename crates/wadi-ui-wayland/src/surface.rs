//! One surface: its size, its scale, and the pictures that it takes turns with.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use smithay_client_toolkit::compositor::{CompositorState, Region, Surface as OwnedSurface};
use smithay_client_toolkit::dispatch2::Dispatch2;
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shell::xdg::window::Window;
use smithay_client_toolkit::shm::Shm;
use wadi_ui_core::{Areas, Frame, MAX_PIXELS, Viewport};
use wayland_client::protocol::wl_callback::{self, WlCallback};
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, QueueHandle};
use wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_v1::{
    self, WpFractionalScaleV1,
};
use wayland_protocols::wp::viewporter::client::wp_viewport::WpViewport;

use crate::buffer::Buffer;
use crate::connection::State;
use crate::{SurfaceRole, WaylandError};

/// A compositor normally reads one picture, and can have the next one waiting. If it holds more,
/// drawing waits for it.
const MAX_BUFFERS: usize = 3;

/// The unit of `wp_fractional_scale_v1`: a scale of 1.
const WHOLE: u32 = 120;

/// What gives the surface its meaning. Dropping it destroys the protocol object, which has to
/// happen before the surface goes.
pub(crate) enum Role {
    Window(Window),
    Other(Box<dyn SurfaceRole>, OwnedSurface),
}

/// The two objects for a scale like 1.6. The compositor says the scale, and the surface has a
/// size of its own that does not follow from its picture.
pub(crate) struct Scaling {
    pub(crate) scale: WpFractionalScaleV1,
    pub(crate) viewport: WpViewport,
}

pub(crate) struct Surface {
    pub(crate) role: Role,
    scaling: Option<Scaling>,
    /// The scale of `scaling`, in units of 1/120.
    exact_scale: Arc<AtomicU32>,
    /// The scale of compositors that only know whole ones.
    pub(crate) whole_scale: u32,
    /// The size in logical pixels, as the compositor or the application wants it.
    pub(crate) size: (u32, u32),
    /// The size to go back to when the compositor has no wish.
    pub(crate) own_size: (u32, u32),
    /// The last valid combination of size and scale.
    viewport: Viewport,
    pub(crate) is_fullscreen: bool,
    /// Nothing may be shown before the first size arrived.
    pub(crate) is_configured: bool,
    /// The compositor waits for an answer to a new size, even if nothing looks different.
    pub(crate) owes_commit: bool,
    /// The last picture was not shown yet. A surface that nobody can see stays in this state.
    waits: Arc<AtomicBool>,
    /// The last one is the picture that was handed over last.
    buffers: Vec<Buffer>,
    is_opaque: bool,
}

impl Surface {
    pub(crate) fn new(role: Role, size: (u32, u32), exact_scale: Arc<AtomicU32>) -> Self {
        let size = (size.0.clamp(1, MAX_PIXELS), size.1.clamp(1, MAX_PIXELS));
        let viewport = Viewport::new(size.0, size.1, 1.0).expect("the size was limited above");
        Self {
            role,
            scaling: None,
            exact_scale,
            whole_scale: 1,
            size,
            own_size: size,
            viewport,
            is_fullscreen: false,
            is_configured: false,
            owes_commit: false,
            waits: Arc::new(AtomicBool::new(false)),
            buffers: Vec::new(),
            is_opaque: false,
        }
    }

    pub(crate) fn set_scaling(&mut self, scaling: Scaling) {
        self.scaling = Some(scaling);
    }

    pub(crate) fn wl(&self) -> &WlSurface {
        match &self.role {
            Role::Window(window) => window.wl_surface(),
            Role::Other(_, surface) => surface.wl_surface(),
        }
    }

    /// The size and scale to draw with.
    pub(crate) fn viewport(&mut self) -> Viewport {
        let scale = match &self.scaling {
            Some(_) => f64::from(self.exact_scale.load(Ordering::Relaxed)) / f64::from(WHOLE),
            None => f64::from(self.whole_scale),
        };
        // A compositor can ask for anything. If that is not possible, the window keeps what it had.
        if let Ok(viewport) = Viewport::new(self.size.0, self.size.1, scale) {
            self.viewport = viewport;
        }
        self.viewport
    }

    /// Whether a new picture would be shown, and there is memory to draw it.
    pub(crate) fn can_draw(&self) -> bool {
        let is_time = !self.waits.load(Ordering::Relaxed) || self.owes_commit;
        let has_buffer =
            self.buffers.len() < MAX_BUFFERS || self.buffers.iter().any(|buffer| !buffer.is_held());
        self.is_configured && is_time && has_buffer
    }

    /// Lends the memory for a frame together with what has to be drawn in it, and hands it over.
    pub(crate) fn draw<E: From<WaylandError>>(
        &mut self,
        frame: &Frame<'_>,
        shm: &Shm,
        compositor: &CompositorState,
        queue: &QueueHandle<State>,
        paint: impl FnOnce(&Areas, &mut [u8]) -> Result<(), E>,
    ) -> Result<(), E> {
        let size = (frame.width, frame.height);
        self.buffers.retain(|buffer| buffer.size() == size);
        for buffer in &mut self.buffers {
            buffer.lacks.add_all(frame.changed);
        }
        // The one that was used last lacks the least.
        let free = self.buffers.iter().rposition(|buffer| !buffer.is_held());
        let mut buffer = match free {
            Some(at) => self.buffers.remove(at),
            None => {
                let mut new = Buffer::new(size, shm, queue)?;
                if let Some(last) = self.buffers.last_mut() {
                    new.copy(last);
                }
                new
            }
        };
        // If this fails, nobody knows what is in the buffer, and it is dropped.
        buffer.paint(paint)?;

        let wl = self.wl();
        wl.attach(Some(buffer.wl()), 0, 0);
        for area in frame.changed.as_slice() {
            let (width, height) = (area.right - area.left, area.bottom - area.top);
            wl.damage_buffer(area.left, area.top, width, height);
        }
        if !self.waits.swap(true, Ordering::Relaxed) {
            wl.frame(queue, Shown(Arc::clone(&self.waits)));
        }
        self.set_opaque(frame.is_opaque(), compositor);
        buffer.hold();
        self.buffers.push(buffer);
        self.commit();
        Ok(())
    }

    /// Tells the compositor that it need not draw what is behind this surface.
    fn set_opaque(&mut self, is_opaque: bool, compositor: &CompositorState) {
        if is_opaque == self.is_opaque {
            return;
        }
        // What reaches over the surface is ignored, so this holds for every size.
        let all = is_opaque.then(|| Region::new(compositor).ok()).flatten();
        if let Some(region) = &all {
            region.add(0, 0, i32::MAX, i32::MAX);
        }
        let region = all.as_ref().map(Region::wl_region);
        self.wl().set_opaque_region(region);
        self.is_opaque = all.is_some();
    }

    /// Makes everything effective that was asked for, together with the size.
    pub(crate) fn commit(&mut self) {
        self.owes_commit = false;
        let (width, height) = self.viewport.logical_size();
        match &self.scaling {
            Some(scaling) => scaling
                .viewport
                .set_destination(width as i32, height as i32),
            None => self.wl().set_buffer_scale(self.viewport.scale() as i32),
        }
        self.wl().commit();
    }

    /// Whether there is memory that is only of use if something changes again soon.
    pub(crate) fn has_spare(&self) -> bool {
        let others = self.buffers.iter().rev().skip(1);
        others.into_iter().any(|buffer| !buffer.is_held())
    }

    pub(crate) fn drop_spare(&mut self) {
        let last = self.buffers.pop();
        self.buffers.retain(Buffer::is_held);
        self.buffers.extend(last);
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        // These have to go before the surface. The role and the surface follow in this order.
        if let Some(scaling) = &self.scaling {
            scaling.viewport.destroy();
            scaling.scale.destroy();
        }
    }
}

/// Waits for the moment at which the next picture is useful.
struct Shown(Arc<AtomicBool>);

impl Dispatch2<WlCallback, State> for Shown {
    fn event(
        &self,
        _: &mut State,
        _: &WlCallback,
        _: wl_callback::Event,
        _: &Connection,
        _: &QueueHandle<State>,
    ) {
        self.0.store(false, Ordering::Relaxed);
    }
}

/// Learns the scale of a surface.
pub(crate) struct Scaled(pub(crate) Arc<AtomicU32>);

impl Dispatch2<WpFractionalScaleV1, State> for Scaled {
    fn event(
        &self,
        _: &mut State,
        _: &WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        _: &Connection,
        _: &QueueHandle<State>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event {
            self.0.store(scale, Ordering::Relaxed);
        }
    }
}
