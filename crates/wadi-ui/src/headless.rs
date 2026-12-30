//! A backend without a display.

use std::time::Duration;

use wadi_ui_core::{
    Bounds, Clipboard, Content, Cursor, ElementId, Input, Outline, Request, Tree, TreeError, View,
    Viewport,
};
use wadi_ui_render::{PaintError, PixelOrder};

use crate::App;
use crate::app::MAX_ROUNDS;

/// Draws an interface into memory. Meant for tests, also those of applications.
///
/// Its clock stands still until [`Headless::advance`] moves it.
#[derive(Debug)]
pub struct Headless {
    app: App,
    view: View,
    painted_pixels: u64,
    now: Duration,
    copied: Option<Content>,
    selected: Option<Content>,
    /// What somebody dragged out, and what they let go of here.
    dragged: Option<Content>,
    dropped: Option<Content>,
    width: u32,
    height: u32,
    pixels: Vec<u8>,
    on_gpu: bool,
    gpu_frames: u64,
}

/// Work done so far. It does not vary between runs, so tests can rely on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Counters {
    /// How often layout had something to do.
    pub layouts: u64,
    /// How often the size or the content of an element was worked out. Earlier results that are
    /// used again do not count, but an element can need several sizes at once.
    pub placed: u64,
    /// How many frames were drawn.
    pub frames: u64,
    /// How many of them the GPU drew. Always 0 without the feature `gpu`.
    pub gpu_frames: u64,
    /// How many pixels were written.
    pub painted_pixels: u64,
    /// How often a text was turned into glyphs. A label that ends with an ellipsis needs it
    /// twice, and once more for the width of the ellipsis if its style is new.
    pub shaped: u64,
    /// How often a binding ran, including the first time.
    pub bindings: u64,
    /// How often an element was marked because something about it changed.
    pub marked: u64,
}

impl Counters {
    pub(crate) fn new(view: &View, painted_pixels: u64) -> Self {
        let view = view.counters();
        Self {
            layouts: view.layouts,
            placed: view.placed,
            frames: view.frames,
            gpu_frames: 0,
            painted_pixels,
            shaped: view.shaped,
            bindings: view.bindings,
            marked: view.marked,
        }
    }
}

/// What a [`Headless`] drew last.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Picture<'a> {
    /// Width in physical pixels.
    pub width: u32,
    /// Height in physical pixels.
    pub height: u32,
    /// Rows from top to bottom. Each pixel is red, green, blue and alpha, with alpha
    /// multiplied into the others.
    pub pixels: &'a [u8],
}

impl Picture<'_> {
    /// One pixel, or `None` outside of the picture.
    pub fn pixel(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let at = (y as usize * self.width as usize + x as usize) * 4;
        self.pixels.get(at..at + 4)?.try_into().ok()
    }
}

impl Headless {
    /// An interface with nothing but the root, at time zero.
    pub fn new(app: &App, viewport: Viewport) -> Self {
        Self {
            app: app.clone(),
            view: View::new(viewport, app.runtime()),
            painted_pixels: 0,
            now: Duration::ZERO,
            copied: None,
            selected: None,
            dragged: None,
            dropped: None,
            width: 0,
            height: 0,
            pixels: Vec::new(),
            on_gpu: false,
            gpu_frames: 0,
        }
    }

    /// The elements.
    pub fn tree(&self) -> &Tree {
        self.view.tree()
    }

    /// The elements, to change them.
    pub fn tree_mut(&mut self) -> &mut Tree {
        self.view.tree_mut()
    }

    /// What a screen reader is told about the last picture. A test can look for elements that lack a name:
    ///
    /// ```
    /// # use wadi_ui::{App, Headless, Theme, Viewport};
    /// # let app = App::without_system_fonts();
    /// # let mut page = Headless::new(&app, Viewport::new(300, 200, 1.0)?);
    /// page.build(&Theme::default(), |ui| {
    ///     ui.button("New note");
    /// })?;
    /// page.draw()?;
    /// let outline = page.describe();
    /// assert!(!outline.elements.iter().any(|one| one.lacks_name()), "{outline}");
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn describe(&self) -> Outline {
        self.view.describe()
    }

    /// The current size and scale.
    pub fn viewport(&self) -> Viewport {
        self.view.viewport()
    }

    /// Changes the size or the scale.
    pub fn set_viewport(&mut self, viewport: Viewport) {
        self.view.set_viewport(viewport);
    }

    /// Whether the shadow of the root is in the picture, as it is around a popup. The picture is
    /// larger than the viewport then, and [`Input`] counts from its corner.
    pub fn show_shadow(&mut self, show: bool) {
        self.view.set_room(show);
    }

    /// Colours every area for a moment when it is drawn again. This shows what costs energy.
    pub fn show_changes(&mut self, show: bool) {
        self.view.show_changes(show);
    }

    /// Chooses the painter, and draws everything again with it. An error means that there is no GPU
    /// that works, and then the CPU goes on. A window starts there too.
    ///
    /// The pictures of both look the same, but some pixels differ a little.
    #[cfg(feature = "gpu")]
    pub fn use_gpu(&mut self, use_it: bool) -> Result<(), crate::GpuError> {
        if use_it != self.on_gpu {
            if use_it {
                self.app.shared().painters.gpu.start_now()?;
            }
            self.on_gpu = use_it;
            self.view.redraw();
        }
        Ok(())
    }

    /// When the picture changes by itself, if nothing else happens until then. `None` means
    /// never. While something moves, it is due at once: a window would draw it as soon as the last
    /// picture was shown.
    pub fn next_frame(&self) -> Option<Duration> {
        self.view.next_frame()
    }

    /// The time on the clock of this interface.
    pub fn now(&self) -> Duration {
        self.now
    }

    /// Moves the clock forward.
    pub fn advance(&mut self, by: Duration) {
        self.now = self.now.saturating_add(by);
    }

    /// Does what a person would do, and runs the functions of the elements for it. They see the
    /// elements where the last [`Headless::draw`] put them.
    pub fn input(&mut self, input: Input) {
        self.view.input(input);
        self.deliver();
    }

    /// What somebody can paste. It has nothing to do with the clipboard of the computer.
    pub fn clipboard(&self, clipboard: Clipboard) -> Option<&Content> {
        match clipboard {
            Clipboard::Copied => self.copied.as_ref(),
            Clipboard::Selected => self.selected.as_ref(),
        }
    }

    /// Copies something, as another application would.
    pub fn set_clipboard(&mut self, clipboard: Clipboard, content: impl Into<Content>) {
        let place = match clipboard {
            Clipboard::Copied => &mut self.copied,
            Clipboard::Selected => &mut self.selected,
        };
        *place = Some(content.into());
    }

    /// Drags something from another application to a point, and lets go of it there.
    pub fn drop_at(&mut self, (x, y): (f64, f64), content: impl Into<Content>) {
        let content = content.into();
        let offers = content.offers();
        self.dropped = Some(content);
        self.input(Input::DragMove { x, y, offers });
        self.input(Input::Drop);
    }

    /// What somebody dragged out of this interface last. It is told only once.
    pub fn take_dragged(&mut self) -> Option<Content> {
        self.dragged.take()
    }

    fn deliver(&mut self) {
        loop {
            self.view.catch_up();
            // The fonts are free again before a function runs.
            let call = self.view.next_call(true, &mut self.app.shared().fonts);
            if let Some(call) = call {
                let answer = call.run();
                self.view.answer(answer);
                continue;
            }
            let requests = self.view.take_requests();
            if requests.is_empty() {
                return;
            }
            for request in requests {
                let (content, element, kinds) = match request {
                    Request::Copy(clipboard, content) => {
                        self.set_clipboard(clipboard, content);
                        continue;
                    }
                    Request::Paste(clipboard, element, kinds) => {
                        (self.clipboard(clipboard).cloned(), element, kinds)
                    }
                    Request::Drop(Some((element, kinds))) => (self.dropped.take(), element, kinds),
                    Request::Drag(content) => {
                        self.dragged = Some(content);
                        continue;
                    }
                    Request::Accept(_) | Request::Drop(None) => continue,
                };
                if let Some(content) = content.and_then(|content| content.into_one_of(kinds)) {
                    self.view.input(Input::Receive(element, content));
                }
            }
        }
    }

    /// Where the last [`Headless::draw`] put an element.
    pub fn bounds(&self, element: ElementId) -> Result<Bounds, TreeError> {
        self.view.bounds(element)
    }

    /// The shape of the pointer where it is now.
    pub fn cursor(&self) -> Cursor {
        self.view.cursor()
    }

    /// Updates what depends on state, and draws what looks different. Returns whether there was
    /// anything. A binding that fails does not stop it, see [`Tree::take_errors`].
    pub fn draw(&mut self) -> Result<bool, PaintError> {
        for _ in 0..MAX_ROUNDS {
            self.app.arrange(self.now, &mut self.view);
            // Something else can be under the pointer now.
            if !self.view.has_input() {
                break;
            }
            self.deliver();
        }
        let mut shared = self.app.shared();
        let shared = &mut *shared;
        let Some(frame) = shared
            .images
            .frame(&mut self.view, self.now, &mut shared.fonts, || {
                self.app.image_waker()
            })
        else {
            return Ok(false);
        };
        let pixels = frame.width as usize * frame.height as usize;
        self.pixels.resize(pixels * 4, 0);
        let painters = &mut shared.painters;
        let before = painters.painted_pixels();
        let (areas, order) = (frame.changed, PixelOrder::Rgba);
        painters.paint(self.on_gpu, &frame, areas, order, &mut self.pixels)?;
        self.painted_pixels += painters.painted_pixels() - before;
        #[cfg(feature = "gpu")]
        if self.on_gpu {
            // After a failure the CPU did it, and it goes on.
            self.on_gpu = painters.gpu.is_ready();
            self.gpu_frames += u64::from(self.on_gpu);
        }
        (self.width, self.height) = (frame.width, frame.height);
        Ok(true)
    }

    /// The last picture. Empty before the first [`Headless::draw`].
    pub fn picture(&self) -> Picture<'_> {
        Picture {
            width: self.width,
            height: self.height,
            pixels: &self.pixels,
        }
    }

    /// Work done so far.
    pub fn counters(&self) -> Counters {
        Counters {
            gpu_frames: self.gpu_frames,
            ..Counters::new(&self.view, self.painted_pixels)
        }
    }
}
