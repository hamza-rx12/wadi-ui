//! Memory that the compositor can see.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use smithay_client_toolkit::dispatch2::Dispatch2;
use smithay_client_toolkit::shm::{Shm, raw::RawPool};
use wadi_ui_core::Areas;
use wayland_client::protocol::wl_buffer::{self, WlBuffer};
use wayland_client::protocol::wl_shm::Format;
use wayland_client::{Connection, QueueHandle};

use crate::WaylandError;
use crate::connection::State;

/// One picture of a surface.
///
/// Each has memory of its own, so all of it goes back to the system as soon as it is dropped.
#[derive(Debug)]
pub(crate) struct Buffer {
    memory: RawPool,
    wl: WlBuffer,
    size: (u32, u32),
    /// Everything that changed since this one was drawn.
    pub(crate) lacks: Areas,
    /// Whether the compositor may be reading it. Nobody may write then.
    held: Arc<AtomicBool>,
}

impl Buffer {
    /// Memory for a size in physical pixels, which must be at least 1 and at most
    /// [`MAX_PIXELS`](wadi_ui_core::MAX_PIXELS).
    pub(crate) fn new(
        size: (u32, u32),
        shm: &Shm,
        queue: &QueueHandle<State>,
    ) -> Result<Self, WaylandError> {
        let failed = |why: &dyn std::fmt::Display| WaylandError::Memory(why.to_string());
        let length = size.0 as usize * size.1 as usize * 4;
        // The largest size needs exactly 1 GiB, which fits into the numbers of the protocol.
        let mut memory = RawPool::new(length, shm).map_err(|why| failed(&why))?;
        let held = Arc::new(AtomicBool::new(false));
        let (width, height) = (size.0 as i32, size.1 as i32);
        let released = Released(Arc::clone(&held));
        let format = Format::Argb8888;
        let wl = memory.create_buffer(0, width, height, width * 4, format, released, queue);
        Ok(Self {
            memory,
            wl,
            size,
            lacks: Areas::whole(size.0, size.1),
            held,
        })
    }

    /// Makes this the same picture as another one of the same size. Reading is always allowed.
    pub(crate) fn copy(&mut self, other: &mut Self) {
        self.memory.mmap().copy_from_slice(other.memory.mmap());
        self.lacks.clone_from(&other.lacks);
    }

    pub(crate) fn size(&self) -> (u32, u32) {
        self.size
    }

    pub(crate) fn wl(&self) -> &WlBuffer {
        &self.wl
    }

    pub(crate) fn is_held(&self) -> bool {
        self.held.load(Ordering::Relaxed)
    }

    /// The compositor may read it from now on, until it says that it is done.
    pub(crate) fn hold(&self) {
        self.held.store(true, Ordering::Relaxed);
    }

    /// Brings the picture up to date. Rows have no padding.
    pub(crate) fn paint<E>(
        &mut self,
        paint: impl FnOnce(&Areas, &mut [u8]) -> Result<(), E>,
    ) -> Result<(), E> {
        debug_assert!(!self.is_held(), "the compositor may be reading this");
        paint(&self.lacks, self.memory.mmap())?;
        self.lacks.clear();
        Ok(())
    }
}

impl Drop for Buffer {
    fn drop(&mut self) {
        // The compositor has the memory mapped itself, so it can go on reading.
        self.wl.destroy();
    }
}

struct Released(Arc<AtomicBool>);

impl Dispatch2<WlBuffer, State> for Released {
    fn event(
        &self,
        _: &mut State,
        _: &WlBuffer,
        event: wl_buffer::Event,
        _: &Connection,
        _: &QueueHandle<State>,
    ) {
        if let wl_buffer::Event::Release = event {
            self.0.store(false, Ordering::Relaxed);
        }
    }
}
