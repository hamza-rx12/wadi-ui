//! The fonts of an application, and turning text into glyphs.

use std::borrow::Cow;
use std::fmt;
use std::sync::Arc;

use parley::fontique::{Blob, Collection, CollectionOptions, SourceCache};
use parley::{
    BaseDirection, FontContext, FontFamilyName, FontWeight, GenericFamily, Language, Layout,
    LayoutContext, OverflowWrap, StyleProperty,
};

use crate::ink::Ink;
use crate::property::Affects;
use crate::text::{FontFamily, TextStyle};

/// Why a font or a language was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FontError {
    /// There is no usable font in the data.
    NotAFont,
    /// The language is not a code like `en`, `zh-Hans` or `pt-BR`.
    UnknownLanguage,
}

impl fmt::Display for FontError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAFont => write!(f, "there is no usable font in the data"),
            Self::UnknownLanguage => write!(f, "the language is not a code like zh-Hans"),
        }
    }
}

impl std::error::Error for FontError {}

/// Our copy of `fontique` has a function with this name, and Rust prefers that one. An application that does not
/// use our copy gets this one, and only needs more memory. See `vendor/README.md`.
trait ReleaseNothing {
    #[allow(dead_code, reason = "it is not used together with our copy")]
    fn release_system_resources(&mut self) {}
}

impl ReleaseNothing for Collection {}

/// The fonts that views use. Views of one application should share them.
///
/// Finding the fonts of the system takes several milliseconds, so it waits for the first text.
pub struct Fonts {
    fonts: FontContext,
    layouts: LayoutContext<()>,
    /// Whether the fonts of the system are still to be loaded.
    system_waits: bool,
    /// Names of the fonts that the application added.
    added: Vec<String>,
    language: Option<Language>,
    /// Replaced when text can look different from now on.
    pub(crate) version: Arc<()>,
    pub(crate) shaped: u64,
    /// What `shaped` was at the last [`Fonts::release`].
    released: u64,
    /// The last result of [`Fonts::width`]. Labels often share a style.
    measured: Option<(TextStyle, f64, f32)>,
    pub(crate) ink: Ink,
}

impl fmt::Debug for Fonts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Fonts")
            .field("system_waits", &self.system_waits)
            .field("added", &self.added)
            .field("shaped", &self.shaped)
            .finish_non_exhaustive()
    }
}

impl Fonts {
    /// The fonts of the system, and those that are added.
    pub fn with_system() -> Self {
        Self {
            system_waits: true,
            ..Self::without_system()
        }
    }

    /// Only fonts that are added, so text looks the same on every computer.
    pub fn without_system() -> Self {
        let options = CollectionOptions {
            shared: false,
            system_fonts: false,
        };
        Self {
            fonts: FontContext {
                collection: Collection::new(options),
                source_cache: SourceCache::default(),
            },
            layouts: LayoutContext::new(),
            system_waits: false,
            added: Vec::new(),
            language: None,
            version: Arc::new(()),
            shaped: 0,
            released: 0,
            measured: None,
            ink: Ink::default(),
        }
    }

    /// Adds the fonts of a file and returns their names.
    ///
    /// They are also used for characters that the font of a label lacks.
    pub fn add(&mut self, file: Vec<u8>) -> Result<Vec<String>, FontError> {
        let collection = &mut self.fonts.collection;
        let families = collection.register_fonts(Blob::from(file), None);
        let names = families.into_iter().filter_map(|(id, _)| {
            let name = collection.family_name(id)?;
            Some(name.to_owned())
        });
        let names: Vec<_> = names.collect();
        if names.is_empty() {
            return Err(FontError::NotAFont);
        }
        for name in &names {
            if !self.added.contains(name) {
                self.added.push(name.clone());
            }
        }
        self.changed();
        Ok(names)
    }

    /// Says in which language the interface is, as a code like `zh-Hans`.
    ///
    /// Chinese and Japanese share characters that look different in each of them.
    pub fn set_language(&mut self, language: &str) -> Result<(), FontError> {
        let language = Language::parse(language).map_err(|_| FontError::UnknownLanguage)?;
        if self.language != Some(language) {
            self.language = Some(language);
            self.changed();
        }
        Ok(())
    }

    fn changed(&mut self) {
        self.version = Arc::new(());
        self.measured = None;
    }

    /// Gives back what was only needed to find fonts of the system, so that drawing can use that memory.
    /// Looking for another font loads it again, which takes about 4 ms.
    pub(crate) fn release(&mut self) {
        if std::mem::replace(&mut self.released, self.shaped) != self.shaped {
            self.fonts.collection.release_system_resources();
        }
    }

    /// Finds glyphs for a text. The lines are not broken yet.
    pub(crate) fn shape(
        &mut self,
        text: &str,
        style: &TextStyle,
        scale: f64,
        direction: BaseDirection,
    ) -> Layout<()> {
        if std::mem::take(&mut self.system_waits) {
            self.fonts.collection.load_system_fonts();
        }
        self.shaped += 1;
        let sans = FontFamilyName::Generic(GenericFamily::SansSerif);
        let first = match &style.family {
            FontFamily::Sans => sans.clone(),
            FontFamily::Serif => FontFamilyName::Generic(GenericFamily::Serif),
            FontFamily::Mono => FontFamilyName::Generic(GenericFamily::Monospace),
            FontFamily::Named(name) => FontFamilyName::named(name),
        };
        let added = self.added.iter().map(|name| FontFamilyName::named(name));
        let families: Vec<_> = [first, sans].into_iter().chain(added).collect();
        // The last argument puts the lines on whole pixels.
        let scale = scale as f32;
        let mut builder = self
            .layouts
            .ranged_builder(&mut self.fonts, text, scale, true);
        builder.set_base_direction(direction);
        let families = parley::FontFamily::List(Cow::Borrowed(&families));
        builder.push_default(StyleProperty::FontFamily(families));
        builder.push_default(StyleProperty::FontSize(style.size));
        let weight = FontWeight::new(f32::from(style.weight));
        builder.push_default(StyleProperty::FontWeight(weight));
        builder.push_default(StyleProperty::Locale(self.language));
        // A word that is longer than a whole line is broken anywhere.
        builder.push_default(StyleProperty::OverflowWrap(OverflowWrap::BreakWord));
        builder.build(text)
    }

    /// The width of a short text on one line.
    pub(crate) fn width(&mut self, text: &str, style: &TextStyle, scale: f64) -> f32 {
        if let Some((known, at, width)) = &self.measured
            && *at == scale
            && known.change(style) != Some(Affects::Text)
        {
            return *width;
        }
        let mut layout = self.shape(text, style, scale, BaseDirection::Auto);
        layout.break_all_lines(None);
        let width = layout.width();
        self.measured = Some((style.clone(), scale, width));
        width
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::Runtime;
    use crate::{BoxStyle, Color, View, Viewport};

    #[test]
    fn a_window_without_text_does_not_load_the_fonts_of_the_system() {
        let mut fonts = Fonts::with_system();
        let mut view = View::new(Viewport::new(100, 40, 1.0).unwrap(), &Runtime::new());
        let tree = view.tree_mut();
        let style = BoxStyle {
            background: Color::rgb(1, 2, 3),
            ..BoxStyle::default()
        };
        tree.set_style(tree.root(), style).unwrap();
        assert!(view.frame(Duration::ZERO, &mut fonts).is_some());
        assert!(fonts.system_waits && fonts.shaped == 0);
        let tree = view.tree_mut();
        tree.add_label(tree.root(), "a", TextStyle::default())
            .unwrap();
        view.frame(Duration::ZERO, &mut fonts);
        assert!(!fonts.system_waits && fonts.shaped > 0);
    }
}
