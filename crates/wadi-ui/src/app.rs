//! What the windows of an application share.

use std::cell::{RefCell, RefMut};
use std::rc::Rc;

use wadi_ui_core::{FontError, Fonts};
use wadi_ui_render::Painter;

/// An application. Everything that is opened with it shares its fonts and glyphs.
///
/// A clone is the same application. It belongs to one thread.
#[derive(Clone, Debug)]
pub struct App(Rc<RefCell<Shared>>);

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
        Self(Rc::new(RefCell::new(Shared { fonts, painter })))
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
        self.0.borrow_mut()
    }
}
