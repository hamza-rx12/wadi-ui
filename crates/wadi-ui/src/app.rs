//! What the windows of an application share.

use std::cell::{RefCell, RefMut};
use std::rc::Rc;

use wadi_ui_core::{Derived, FontError, Fonts, Runtime, Signal};
use wadi_ui_render::Painter;

/// An application. Everything that is opened with it shares its fonts, glyphs and state.
///
/// A clone is the same application. It belongs to one thread.
#[derive(Clone, Debug)]
pub struct App {
    shared: Rc<RefCell<Shared>>,
    /// Not in `shared`, because closures of the application use it at any time.
    runtime: Runtime,
}

#[derive(Debug)]
pub(crate) struct Shared {
    pub(crate) fonts: Fonts,
    pub(crate) painter: Painter,
}

impl Default for App {
    fn default() -> Self {
        Self::new()
    }
}

impl App {
    /// An application that uses the fonts of the system. They are loaded with the first text.
    pub fn new() -> Self {
        Self::with(Fonts::with_system())
    }

    /// An application that only uses fonts from [`App::add_font`], so its text looks the same
    /// on every computer. Without any font there is no text.
    pub fn without_system_fonts() -> Self {
        Self::with(Fonts::without_system())
    }

    fn with(fonts: Fonts) -> Self {
        let painter = Painter::new();
        Self {
            shared: Rc::new(RefCell::new(Shared { fonts, painter })),
            runtime: Runtime::new(),
        }
    }

    /// State that can be changed. What reads it in a [`Tree::bind`](crate::Tree::bind) is
    /// updated before the next picture, once for all changes until then.
    ///
    /// ```
    /// use wadi_ui::{App, Headless, Property, TextStyle, Viewport};
    ///
    /// let app = App::new();
    /// let mut ui = Headless::new(&app, Viewport::new(200, 40, 1.0)?);
    /// let clicks = app.signal(0);
    ///
    /// let tree = ui.tree_mut();
    /// let label = tree.add_label(tree.root(), "", TextStyle::default())?;
    /// tree.bind(label, Property::Text, clicks.map(|n| format!("{n} clicks")))?;
    ///
    /// clicks.update(|n| *n += 1);
    /// clicks.update(|n| *n += 1);
    /// ui.draw()?;
    /// assert_eq!(ui.tree().text(label), Ok("2 clicks"));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn signal<T: 'static>(&self, value: T) -> Signal<T> {
        self.runtime.signal(value)
    }

    /// A value that is computed from signals and other derived values. See [`Derived`].
    pub fn derived<T: PartialEq + 'static>(&self, compute: impl Fn() -> T + 'static) -> Derived<T> {
        self.runtime.derived(compute)
    }

    /// Adds the fonts of a file and returns their names.
    ///
    /// They are also used for characters that the font of a label lacks.
    pub fn add_font(&self, file: Vec<u8>) -> Result<Vec<String>, FontError> {
        self.shared().fonts.add(file)
    }

    /// Says in which language the interface is, as a code like `zh-Hans`.
    ///
    /// Chinese and Japanese share characters that look different in each of them. Without this,
    /// the system decides which ones to show.
    pub fn set_language(&self, language: &str) -> Result<(), FontError> {
        self.shared().fonts.set_language(language)
    }

    /// Never held while code of the application runs, so it cannot be borrowed twice.
    pub(crate) fn shared(&self) -> RefMut<'_, Shared> {
        self.shared.borrow_mut()
    }

    pub(crate) fn runtime(&self) -> &Runtime {
        &self.runtime
    }
}
