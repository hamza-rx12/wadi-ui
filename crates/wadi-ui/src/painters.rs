//! Which painter draws a window.

use wadi_ui_core::{Areas, Frame};
use wadi_ui_render::{PaintError, Painter, PixelOrder};

#[cfg(feature = "gpu")]
use crate::gpu::Gpu;

/// The painters that all windows share.
#[derive(Debug, Default)]
pub(crate) struct Painters {
    cpu: Painter,
    #[cfg(feature = "gpu")]
    pub(crate) gpu: Gpu,
}

impl Painters {
    /// The number of pixels written so far.
    pub(crate) fn painted_pixels(&self) -> u64 {
        #[cfg(feature = "gpu")]
        return self.cpu.painted_pixels() + self.gpu.painted_pixels();
        #[cfg(not(feature = "gpu"))]
        self.cpu.painted_pixels()
    }

    /// Brings some areas of a buffer up to date. If the GPU fails, the CPU does it at once. What is
    /// around the areas then still comes from the GPU, which looks the same.
    pub(crate) fn paint(
        &mut self,
        on_gpu: bool,
        frame: &Frame<'_>,
        areas: &Areas,
        order: PixelOrder,
        pixels: &mut [u8],
    ) -> Result<(), PaintError> {
        #[cfg(feature = "gpu")]
        if on_gpu && self.gpu.paint(frame, areas, order, pixels) {
            return Ok(());
        }
        #[cfg(not(feature = "gpu"))]
        debug_assert!(!on_gpu, "there is only one painter");
        self.cpu.paint(frame, areas, order, pixels)
    }
}
