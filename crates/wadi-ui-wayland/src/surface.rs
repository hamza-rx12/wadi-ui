//! One surface: its size, its scale, and the pictures that it takes turns with.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use smithay_client_toolkit::compositor::{CompositorState, Region, Surface as OwnedSurface};
use smithay_client_toolkit::dispatch2::Dispatch2;
use smithay_client_toolkit::seat::pointer::CursorIcon;
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shell::xdg::XdgSurface as _;
use smithay_client_toolkit::shell::xdg::popup::Popup;
use smithay_client_toolkit::shell::xdg::window::Window;
use smithay_client_toolkit::shm::Shm;
use wadi_ui_core::{Areas, Frame, MAX_PIXELS, Margin, Viewport};
use wayland_client::protocol::wl_callback::{self, WlCallback};
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, QueueHandle};
use wayland_protocols::ext::background_effect::v1::client::ext_background_effect_surface_v1::ExtBackgroundEffectSurfaceV1;
use wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_v1::{
    self, WpFractionalScaleV1,
};
use wayland_protocols::wp::viewporter::client::wp_viewport::WpViewport;
use wayland_protocols::xdg::dialog::v1::client::xdg_dialog_v1::XdgDialogV1;
use wayland_protocols::xdg::shell::client::xdg_surface::XdgSurface;
use wayland_protocols::xdg::shell::client::xdg_toplevel::ResizeEdge;

use crate::buffer::Buffer;
use crate::connection::State;
use crate::{SurfaceId, SurfaceRole, WaylandError, WindowState};

/// A compositor normally reads one picture, and can have the next one waiting. If it holds more,
/// drawing waits for it.
const MAX_BUFFERS: usize = 3;

/// The part of the shadow that changes the size of a window, in logical pixels.
const GRIP: u32 = 8;

/// So far from a corner, both sides follow.
const CORNER: f64 = 16.0;

/// The unit of `wp_fractional_scale_v1`: a scale of 1.
const WHOLE: u32 = 120;

/// What gives the surface its meaning. Dropping it destroys the protocol object, which has to
/// happen before the surface goes.
pub(crate) enum Role {
    Window(Window),
    Popup(Popup),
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
    pub(crate) exact_scale: Arc<AtomicU32>,
    /// The scale of compositors that only know whole ones.
    pub(crate) whole_scale: u32,
    /// The size in logical pixels, as the compositor or the application wants it.
    pub(crate) size: (u32, u32),
    /// The size to go back to when the compositor has no wish.
    pub(crate) own_size: (u32, u32),
    /// The last valid combination of size and scale.
    viewport: Viewport,
    /// What the compositor said about a window.
    pub(crate) state: WindowState,
    /// The application draws the frame, and a shadow around it.
    pub(crate) has_own_frame: bool,
    /// The application wants to do this even if the compositor offers a frame.
    pub(crate) wants_own_frame: bool,
    /// Somebody can choose another size at the edges.
    pub(crate) is_resizable: bool,
    /// Whether it was ever said which part of the picture is the window. It has to go on then.
    has_geometry: bool,
    /// Marks a window as one that has to be answered before the one below it.
    pub(crate) dialog: Option<XdgDialogV1>,
    /// Without this, the pointer goes through.
    pub(crate) takes_input: bool,
    /// The window that a popup belongs to, also over other popups.
    pub(crate) window: Option<SurfaceId>,
    /// The popup has the keyboard until it closes.
    pub(crate) has_grab: bool,
    pub(crate) blur: Option<ExtBackgroundEffectSurfaceV1>,
    /// The window in the last picture, and what the compositor knows of it.
    outline: Outline,
    told: Option<Outline>,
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

/// The window in a picture that can be larger, in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
struct Outline {
    margin: Margin,
    size: (u32, u32),
    radius: f32,
}

impl Outline {
    /// Its area as boxes, because the protocol knows nothing else. They stay inside of the round
    /// corners.
    fn rows(&self) -> Vec<[i32; 4]> {
        let (left, top) = (self.margin.left as i32, self.margin.top as i32);
        let (width, height) = (self.size.0 as i32, self.size.1 as i32);
        let radius = self.radius.min(width.min(height) as f32 / 2.0).max(0.0);
        // Rows of one pixel at the top and at the bottom, and one box between them.
        let round = (radius.ceil() as i32).min(height / 2 + height % 2);
        let mut rows = vec![[left, top + round, width, height - 2 * round]];
        for row in 0..round {
            // Its outer edge is the one that has less room.
            let up = radius - row as f32;
            let inset = (radius - (radius * radius - up * up).max(0.0).sqrt()).ceil() as i32;
            let width = width - 2 * inset;
            rows.push([left + inset, top + row, width, 1]);
            if row != height - 1 - row {
                rows.push([left + inset, top + height - 1 - row, width, 1]);
            }
        }
        rows.retain(|[_, _, width, height]| *width > 0 && *height > 0);
        rows
    }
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
            state: WindowState::default(),
            has_own_frame: false,
            wants_own_frame: false,
            is_resizable: false,
            has_geometry: false,
            dialog: None,
            takes_input: true,
            window: None,
            has_grab: false,
            blur: None,
            outline: Outline::default(),
            told: None,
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
            Role::Popup(popup) => popup.wl_surface(),
            Role::Other(_, surface) => surface.wl_surface(),
        }
    }

    /// What popups of the protocol for windows can have as a parent.
    pub(crate) fn xdg_surface(&self) -> Option<&XdgSurface> {
        match &self.role {
            Role::Window(window) => Some(window.xdg_surface()),
            Role::Popup(popup) => Some(popup.xdg_surface()),
            Role::Other(..) => None,
        }
    }

    pub(crate) fn has_picture(&self) -> bool {
        !self.buffers.is_empty()
    }

    /// The size in logical pixels that the compositor knows. The next picture can have another
    /// one.
    pub(crate) fn shown_size(&self) -> (u32, u32) {
        self.outline.size
    }

    /// The compositor chose the size alone, because the window fills some part of the screen.
    pub(crate) fn is_forced(&self) -> bool {
        let state = self.state;
        state.fullscreen || state.maximized || state.tiled
    }

    /// How far the edges that change the size reach out of the window: left, top, right, bottom.
    fn grips(&self) -> [u32; 4] {
        // The old picture with its shadow can still be there after the window was maximized.
        let has_any = self.has_own_frame && self.is_resizable && !self.is_forced();
        let margin = self.outline.margin;
        let sides = [margin.left, margin.top, margin.right, margin.bottom];
        sides.map(|side| if has_any { side.min(GRIP) } else { 0 })
    }

    /// Which edge is at a place next to the window, and the shape of the pointer there.
    pub(crate) fn edge_at(&self, (x, y): (f64, f64)) -> Option<(ResizeEdge, CursorIcon)> {
        if self.grips() == [0; 4] {
            return None;
        }
        let Outline { margin, size, .. } = self.outline;
        let (x, y) = (x - f64::from(margin.left), y - f64::from(margin.top));
        let (width, height) = (f64::from(size.0), f64::from(size.1));
        let is_inside = x >= 0.0 && y >= 0.0 && x < width && y < height;
        if is_inside {
            return None;
        }
        // In a very small window, each corner gets half of the side.
        let near = |at: f64, length: f64| {
            let corner = CORNER.min(length / 2.0);
            (at < corner, at >= length - corner)
        };
        let ((is_left, is_right), (is_top, is_bottom)) = (near(x, width), near(y, height));
        Some(match (is_left, is_right, is_top, is_bottom) {
            (true, _, true, _) => (ResizeEdge::TopLeft, CursorIcon::NwResize),
            (true, _, _, true) => (ResizeEdge::BottomLeft, CursorIcon::SwResize),
            (_, true, true, _) => (ResizeEdge::TopRight, CursorIcon::NeResize),
            (_, true, _, true) => (ResizeEdge::BottomRight, CursorIcon::SeResize),
            _ if x < 0.0 => (ResizeEdge::Left, CursorIcon::WResize),
            _ if x >= width => (ResizeEdge::Right, CursorIcon::EResize),
            _ if y < 0.0 => (ResizeEdge::Top, CursorIcon::NResize),
            _ => (ResizeEdge::Bottom, CursorIcon::SResize),
        })
    }

    /// Takes effect with the next commit, which it asks for.
    pub(crate) fn replace_blur(&mut self, new: Option<ExtBackgroundEffectSurfaceV1>) {
        if let Some(old) = std::mem::replace(&mut self.blur, new) {
            old.destroy();
        }
        self.told = None;
        self.owes_commit = true;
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
        self.ask(queue);
        self.set_opaque(frame.is_opaque(), compositor);
        buffer.hold();
        self.buffers.push(buffer);
        self.outline = Outline {
            margin: frame.margin,
            size: self.viewport.logical_size(),
            radius: frame.radius,
        };
        self.commit(compositor);
        Ok(())
    }

    /// Asks for the next moment at which a picture is useful, without a new one. Something is on its
    /// way, but did not get as far as another pixel.
    pub(crate) fn wait(&mut self, compositor: &CompositorState, queue: &QueueHandle<State>) {
        self.ask(queue);
        self.commit(compositor);
    }

    /// Asks to be told when what is committed next was shown.
    fn ask(&self, queue: &QueueHandle<State>) {
        if !self.waits.swap(true, Ordering::Relaxed) {
            self.wl().frame(queue, Shown(Arc::clone(&self.waits)));
        }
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
    pub(crate) fn commit(&mut self, compositor: &CompositorState) {
        self.owes_commit = false;
        self.tell_outline(compositor);
        let Margin {
            left,
            top,
            right,
            bottom,
        } = self.outline.margin;
        let (width, height) = self.viewport.logical_size();
        let (width, height) = (width + left + right, height + top + bottom);
        match &self.scaling {
            Some(scaling) => scaling
                .viewport
                .set_destination(width as i32, height as i32),
            None => self.wl().set_buffer_scale(self.viewport.scale() as i32),
        }
        self.wl().commit();
    }

    /// Says which part of the picture is the window. The rest is only its shadow.
    fn tell_outline(&mut self, compositor: &CompositorState) {
        if self.told == Some(self.outline) || !self.has_picture() {
            return;
        }
        let Outline { margin, size, .. } = self.outline;
        let (left, top) = (margin.left as i32, margin.top as i32);
        let (width, height) = (size.0 as i32, size.1 as i32);
        self.has_geometry |= self.has_own_frame;
        if self.has_geometry
            && let Some(xdg) = self.xdg_surface()
        {
            xdg.set_window_geometry(left, top, width, height);
        }
        // Without a region, everything takes input.
        let region = (!self.takes_input || margin != Margin::default())
            .then(|| Region::new(compositor).ok())
            .flatten();
        if let Some(region) = region.as_ref().filter(|_| self.takes_input) {
            let [w, n, e, s] = self.grips().map(|grip| grip as i32);
            region.add(left - w, top - n, width + w + e, height + n + s);
        }
        self.wl()
            .set_input_region(region.as_ref().map(Region::wl_region));
        if let Some(blur) = &self.blur
            && let Ok(region) = Region::new(compositor)
        {
            for [x, y, width, height] in self.outline.rows() {
                region.add(x, y, width, height);
            }
            blur.set_blur_region(Some(region.wl_region()));
        }
        self.told = Some(self.outline);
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
        if let Some(blur) = &self.blur {
            blur.destroy();
        }
        if let Some(dialog) = &self.dialog {
            dialog.destroy();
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blur_stays_inside_of_round_corners() {
        for (size, radius) in [
            ((40, 30), 8.0),
            ((40, 30), 7.5),
            ((9, 9), 99.0),
            ((200, 1), 6.0),
            ((3, 50), 0.4),
            ((60, 20), 0.0),
        ] {
            let margin = Margin {
                left: 5,
                top: 3,
                ..Margin::default()
            };
            let outline = Outline {
                margin,
                size,
                radius,
            };
            let mut area = 0;
            for [x, y, width, height] in outline.rows() {
                area += width * height;
                let (left, top) = ((x - 5) as f32, (y - 3) as f32);
                let (right, bottom) = (left + width as f32, top + height as f32);
                let (all_right, all_bottom) = (size.0 as f32, size.1 as f32);
                assert!(left >= 0.0 && top >= 0.0 && right <= all_right && bottom <= all_bottom);
                let radius = radius.min(all_right / 2.0).min(all_bottom / 2.0);
                for (x, y) in [(left, top), (right, top), (left, bottom), (right, bottom)] {
                    // How far a corner of the box is outside of the middle of the round one.
                    let over = |at: f32, end: f32| (radius - at).max(at - end + radius).max(0.0);
                    let away = over(x, all_right).hypot(over(y, all_bottom));
                    assert!(away <= radius + 0.01, "{size:?} {radius}: {x}, {y}");
                }
            }
            let whole = (size.0 * size.1) as i32;
            let lost = 4.0 * (radius + 1.0) * (radius + 1.0);
            assert!(area <= whole && area as f32 >= whole as f32 - lost);
        }
    }
}
