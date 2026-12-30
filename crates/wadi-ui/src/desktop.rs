//! What the desktop prefers. Desktops tell this on D-Bus only.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use wadi_ui_core::{Derived, Runtime, Signal};

use crate::bus::{ANSWER, ERROR, Message, SIGNAL, Topic, call, connect};
use crate::{App, Look, Theme};

/// So long the first window waits for an answer. It would show the wrong colours for a moment
/// otherwise. Later answers count too.
const PATIENCE: Duration = Duration::from_millis(100);

const SETTINGS: &str = "org.freedesktop.portal.Settings";
const APPEARANCE: &str = "org.freedesktop.appearance";

/// The settings. What we ask has the number of one of these, plus one of those below.
const NAMES: [&str; 3] = ["color-scheme", "contrast", "reduced-motion"];
const ASK: u32 = 10;
const ASK_OLD: u32 = 20;

/// Whether applications should be light or dark.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Hash)]
pub enum ColorScheme {
    /// Dark text on a light window. Also if the desktop has no preference, or tells none.
    #[default]
    Light,
    /// Light text on a dark window.
    Dark,
}

/// Everything that the desktop tells about how applications should be.
#[derive(Clone)]
pub(crate) struct Preferences {
    scheme: Signal<ColorScheme>,
    contrast: Signal<bool>,
    less_motion: Signal<bool>,
}

/// These ask the desktop with the first call, which takes a few milliseconds, and never more than a tenth of a
/// second. An application that calls none of them has no connection to D-Bus.
///
/// From then on, things also move only if the desktop wants that, unless the application called
/// [`App::reduce_motion`].
impl App {
    /// Whether the desktop prefers light or dark applications now. Bindings that read this follow.
    ///
    /// ```no_run
    /// use wadi_ui::{App, ColorScheme};
    ///
    /// let app = App::new();
    /// let is_dark = app.color_scheme().map(|scheme| *scheme == ColorScheme::Dark);
    /// ```
    pub fn color_scheme(&self) -> Derived<ColorScheme> {
        Derived::from(&self.preferences().scheme)
    }

    /// Whether somebody needs more contrast than usual. [`Theme::light_or_dark`] follows this, and
    /// [`Look::with_more_contrast`] helps with other looks.
    pub fn prefers_contrast(&self) -> Derived<bool> {
        Derived::from(&self.preferences().contrast)
    }

    /// Whether somebody does not like things to move. This is for what the application moves itself.
    pub fn prefers_less_motion(&self) -> Derived<bool> {
        Derived::from(&self.preferences().less_motion)
    }

    fn preferences(&self) -> Preferences {
        let known = self.events().preferences.get().cloned();
        known.unwrap_or_else(|| {
            let new = Preferences {
                scheme: self.signal(ColorScheme::default()),
                contrast: self.signal(false),
                less_motion: self.signal(false),
            };
            let _ = self.events().preferences.set(new.clone());
            if let Some(socket) = connect() {
                let appearance = Appearance::new(self, new.clone());
                self.talk(socket, appearance, PATIENCE);
            }
            new
        })
    }
}

impl Theme {
    /// Looks light or dark, as the desktop prefers, and with more contrast if somebody needs it. See
    /// [`App::color_scheme`].
    pub fn light_or_dark(app: &App, light: Look, dark: Look) -> Self {
        let (scheme, contrast) = (app.color_scheme(), app.prefers_contrast());
        let look = move || {
            let look = match scheme.get() {
                ColorScheme::Light => light.clone(),
                ColorScheme::Dark => dark.clone(),
            };
            match contrast.get() {
                true => look.with_more_contrast(),
                false => look,
            }
        };
        Self::following(app.derived(look))
    }
}

/// The conversation about these preferences.
struct Appearance {
    preferences: Preferences,
    /// Which settings have an answer.
    answered: [bool; NAMES.len()],
    runtime: Runtime,
    /// Whether the application decides itself what moves.
    is_motion_chosen: Rc<Cell<bool>>,
}

impl Appearance {
    fn new(app: &App, preferences: Preferences) -> Self {
        Self {
            preferences,
            answered: Default::default(),
            runtime: app.runtime().clone(),
            is_motion_chosen: Rc::clone(&app.events().is_motion_chosen),
        }
    }

    fn set(&mut self, setting: usize, value: u32) {
        fn change<T: PartialEq + Copy + 'static>(signal: &Signal<T>, new: T) {
            if signal.get() != new {
                signal.set(new);
            }
        }
        // Zero is no preference, and what nobody knows yet is none either.
        let is_one = value == 1;
        match setting {
            0 if is_one => change(&self.preferences.scheme, ColorScheme::Dark),
            0 => change(&self.preferences.scheme, ColorScheme::Light),
            1 => change(&self.preferences.contrast, is_one),
            _ => {
                change(&self.preferences.less_motion, is_one);
                if !self.is_motion_chosen.get() {
                    self.runtime.reduce_motion(is_one);
                }
            }
        }
    }
}

impl Topic for Appearance {
    fn rules(&self) -> Vec<String> {
        let rule = |name| {
            format!(
                "type='signal',sender='org.freedesktop.portal.Desktop',interface='{SETTINGS}',\
                 member='SettingChanged',arg0='{APPEARANCE}',arg1='{name}'"
            )
        };
        NAMES.map(rule).to_vec()
    }

    fn questions(&self) -> Vec<u8> {
        (0..NAMES.len())
            .flat_map(|setting| ask(ASK, setting, "ReadOne"))
            .collect()
    }

    fn is_answered(&self) -> bool {
        self.answered == [true; NAMES.len()]
    }

    fn hear(&mut self, message: &Message<'_>) -> Option<Vec<u8>> {
        let mut body = message.body;
        let nothing = Some(Vec::new());
        let asked = |first: u32| {
            let setting = message.answers?.checked_sub(first)? as usize;
            (setting < NAMES.len()).then_some(setting)
        };
        let (new, old) = (asked(ASK), asked(ASK_OLD));
        let setting = match (message.kind, new, old) {
            // Before 2023, there was only the other function.
            (ERROR, Some(setting), _) => return Some(ask(ASK_OLD, setting, "Read")),
            // Nobody knows the setting. It can still come.
            (ERROR, _, Some(setting)) => {
                self.answered[setting] = true;
                return nothing;
            }
            (ANSWER, Some(setting), _) | (ANSWER, _, Some(setting)) => setting,
            (SIGNAL, ..) if message.member == Some("SettingChanged") => {
                let is_ours = body.text()? == APPEARANCE;
                let name = body.text()?;
                let setting = NAMES.iter().position(|known| *known == name);
                match setting.filter(|_| is_ours) {
                    Some(setting) => setting,
                    None => return nothing,
                }
            }
            _ => return nothing,
        };
        let value = body.number_inside()?;
        self.answered[setting] = true;
        self.set(setting, value);
        nothing
    }
}

fn ask(first: u32, setting: usize, function: &str) -> Vec<u8> {
    let portal = (
        "org.freedesktop.portal.Desktop",
        "/org/freedesktop/portal/desktop",
        SETTINGS,
    );
    let texts = [APPEARANCE, NAMES[setting]];
    call(first + setting as u32, portal, function, &texts)
}

#[cfg(test)]
#[path = "desktop_tests.rs"]
mod tests;
