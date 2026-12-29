//! What the keys of a keyboard mean, and when a held one counts again.

use std::ffi::OsString;
use std::fs::File;
use std::os::fd::OwnedFd;
use std::os::unix::fs::FileExt;
use std::time::{Duration, Instant};

use wadi_ui_core::{Composition, Input, Key, KeyCode, Modifiers};
use xkbcommon::xkb::{self, Keycode, Keymap, Keysym};

/// Wayland counts keys from 0, and keymaps count the same keys from 8.
const OFFSET: u32 = 8;

/// No keymap is this large. The one with every layout that a person could want has 100 KB.
const MAX_KEYMAP: u32 = 16 << 20;

/// The layouts of a keyboard and the modifiers that are held.
pub(crate) struct Layouts {
    keymap: Keymap,
    state: xkb::State,
}

impl Layouts {
    /// Reads the keymap that a compositor sent. `None` if it makes no sense.
    pub(crate) fn read(file: OwnedFd, size: u32) -> Option<Self> {
        if size > MAX_KEYMAP {
            return None;
        }
        let mut text = vec![0; size as usize];
        // The compositor may have shared the file with others, so its position means nothing.
        File::from(file).read_exact_at(&mut text, 0).ok()?;
        while text.last() == Some(&0) {
            text.pop();
        }
        Self::parse(String::from_utf8(text).ok()?)
    }

    pub(crate) fn parse(text: String) -> Option<Self> {
        // The text is complete, so there is no reason to look for files.
        let flags = xkb::CONTEXT_NO_DEFAULT_INCLUDES | xkb::CONTEXT_NO_ENVIRONMENT_NAMES;
        let keymap = Keymap::new_from_string(
            &xkb::Context::new(flags),
            text,
            xkb::KEYMAP_FORMAT_TEXT_V1,
            xkb::KEYMAP_COMPILE_NO_FLAGS,
        )?;
        let state = xkb::State::new(&keymap);
        Some(Self { keymap, state })
    }

    pub(crate) fn update(&mut self, held: u32, latched: u32, locked: u32, layout: u32) {
        self.state.update_mask(held, latched, locked, 0, 0, layout);
    }

    pub(crate) fn modifiers(&self) -> Modifiers {
        let is_held = |name| {
            self.state
                .mod_name_is_active(name, xkb::STATE_MODS_EFFECTIVE)
        };
        Modifiers {
            shift: is_held(xkb::MOD_NAME_SHIFT),
            ctrl: is_held(xkb::MOD_NAME_CTRL),
            alt: is_held(xkb::MOD_NAME_ALT),
            logo: is_held(xkb::MOD_NAME_LOGO),
        }
    }

    /// What a key means now.
    pub(crate) fn key(&self, key: u32) -> Key {
        let key = keycode(key);
        let first = |layout| {
            let symbols = self.keymap.key_get_syms_by_level(key, layout, 0);
            symbols.first().copied().and_then(character)
        };
        let current = self.state.key_get_layout(key);
        let others = 0..self.keymap.num_layouts_for_key(key);
        let mut layouts = std::iter::once(current).chain(others);
        Key {
            code: code(self.state.key_get_one_sym(key)),
            latin: layouts.find_map(|layout| first(layout).filter(char::is_ascii)),
        }
    }

    fn symbol(&self, key: u32) -> Keysym {
        self.state.key_get_one_sym(keycode(key))
    }

    pub(crate) fn repeats(&self, key: u32) -> bool {
        self.keymap.key_repeats(keycode(key))
    }
}

fn keycode(key: u32) -> Keycode {
    Keycode::new(key.saturating_add(OFFSET))
}

fn character(symbol: Keysym) -> Option<char> {
    let character = char::from_u32(xkb::keysym_to_utf32(symbol))?;
    (!character.is_control()).then_some(character)
}

fn code(symbol: Keysym) -> KeyCode {
    match symbol {
        Keysym::Return | Keysym::KP_Enter => KeyCode::Enter,
        // Most layouts have a symbol of its own for Tab together with Shift.
        Keysym::Tab | Keysym::KP_Tab | Keysym::ISO_Left_Tab => KeyCode::Tab,
        Keysym::Escape => KeyCode::Escape,
        Keysym::BackSpace => KeyCode::Backspace,
        Keysym::Delete | Keysym::KP_Delete => KeyCode::Delete,
        Keysym::Insert | Keysym::KP_Insert => KeyCode::Insert,
        Keysym::Left | Keysym::KP_Left => KeyCode::Left,
        Keysym::Right | Keysym::KP_Right => KeyCode::Right,
        Keysym::Up | Keysym::KP_Up => KeyCode::Up,
        Keysym::Down | Keysym::KP_Down => KeyCode::Down,
        Keysym::Home | Keysym::KP_Home => KeyCode::Home,
        Keysym::End | Keysym::KP_End => KeyCode::End,
        Keysym::Page_Up | Keysym::KP_Page_Up => KeyCode::PageUp,
        Keysym::Page_Down | Keysym::KP_Page_Down => KeyCode::PageDown,
        _ => {
            let number = symbol.raw().wrapping_sub(Keysym::F1.raw());
            match u8::try_from(number) {
                Ok(number @ 0..35) => KeyCode::Function(number + 1),
                _ => character(symbol).map_or(KeyCode::Other, KeyCode::Character),
            }
        }
    }
}

/// Several keys that make one character, such as a dead key for an accent and then a letter. Which ones
/// do is a file of the system, or of the person.
#[derive(Default)]
pub(crate) struct Compose {
    /// Only a field knows what to do with it. Elsewhere, such keys would only be late.
    is_used: bool,
    /// Read with the first key that needs it, because most people have none. It is empty if there is
    /// no such file.
    state: Option<Option<xkb::compose::State>>,
}

/// What a key means after the keys before it.
#[derive(Debug, PartialEq)]
enum Meaning {
    /// Only what it says.
    Itself,
    /// Nothing yet, or never.
    Nothing,
    Text(String),
}

impl Compose {
    pub(crate) fn set_use(&mut self, is_used: bool) {
        if !is_used {
            self.stop();
        }
        self.is_used = is_used;
    }

    fn stop(&mut self) {
        if let Some(Some(state)) = &mut self.state {
            state.reset();
        }
    }

    fn feed(&mut self, symbol: Keysym) -> Meaning {
        if !self.is_used || (self.state.is_none() && !begins(symbol)) {
            return Meaning::Itself;
        }
        let Some(state) = self.state.get_or_insert_with(read_table) else {
            return Meaning::Itself;
        };
        let was_composing = state.status() == xkb::compose::Status::Composing;
        if state.feed(symbol) == xkb::compose::FeedResult::Ignored {
            // Shift and the like.
            return Meaning::Itself;
        }
        match state.status() {
            xkb::compose::Status::Nothing => Meaning::Itself,
            xkb::compose::Status::Composing => Meaning::Nothing,
            xkb::compose::Status::Composed => {
                let text = state.utf8().unwrap_or_default();
                state.reset();
                Meaning::Text(text)
            }
            xkb::compose::Status::Cancelled => {
                state.reset();
                // These only take back the accent. A letter that has none is still a letter.
                let takes_back = matches!(symbol, Keysym::BackSpace | Keysym::Escape);
                match was_composing && takes_back {
                    true => Meaning::Nothing,
                    false => Meaning::Itself,
                }
            }
        }
    }
}

/// Whether other keys can follow this one. A file could name any key, but none does.
fn begins(symbol: Keysym) -> bool {
    symbol == Keysym::Multi_key || (0xfe50..=0xfe93).contains(&symbol.raw())
}

fn read_table() -> Option<xkb::compose::State> {
    let is_set = |name| std::env::var_os(name).filter(|value| !value.is_empty());
    let mut names = ["LC_ALL", "LC_CTYPE", "LANG"].into_iter();
    let locale = names.find_map(is_set).unwrap_or(OsString::from("C"));
    let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
    let flags = xkb::compose::COMPILE_NO_FLAGS;
    let table = xkb::compose::Table::new_from_locale(&context, &locale, flags).ok()?;
    Some(xkb::compose::State::new(
        &table,
        xkb::compose::STATE_NO_FLAGS,
    ))
}

/// When a held key counts as pressed again. It never looks at a clock.
#[derive(Debug, Default)]
pub(crate) struct Repeat {
    /// The time until the first repetition, and between two of them. `None` for never.
    times: Option<(Duration, Duration)>,
    held: Option<(u32, Instant)>,
}

impl Repeat {
    /// The rate is in keys per second, and the delay in milliseconds.
    pub(crate) fn set(&mut self, rate: i32, delay: i32) {
        let rate = u32::try_from(rate).ok().filter(|rate| *rate > 0);
        let delay = u64::try_from(delay).unwrap_or(0);
        self.times = rate.map(|rate| (Duration::from_millis(delay), Duration::from_secs(1) / rate));
        if self.times.is_none() {
            self.held = None;
        }
    }

    pub(crate) fn press(&mut self, key: u32, now: Instant) {
        self.held = self.times.map(|(delay, _)| (key, now + delay));
    }

    /// Another key may go up without an end to this.
    pub(crate) fn release(&mut self, key: u32) {
        self.held = self.held.filter(|(held, _)| *held != key);
    }

    pub(crate) fn stop(&mut self) {
        self.held = None;
    }

    pub(crate) fn due(&self) -> Option<Instant> {
        self.held.map(|(_, due)| due)
    }

    /// The key that counts again now. After a long pause it does only once, because nobody
    /// wants the rest in one go.
    pub(crate) fn take(&mut self, now: Instant) -> Option<u32> {
        let (_, interval) = self.times?;
        let (key, due) = self.held.filter(|(_, due)| *due <= now)?;
        // The usual small delay does not add up.
        let next = (due + interval).max(now);
        self.held = Some((key, next));
        Some(key)
    }
}

/// A keyboard without its connection.
#[derive(Default)]
pub(crate) struct Keys {
    pub(crate) layouts: Option<Layouts>,
    pub(crate) repeat: Repeat,
    pub(crate) compose: Compose,
    /// The keys that went down while one of our surfaces had the keyboard. Others go up without
    /// anybody hearing of it.
    down: Vec<u32>,
}

impl Keys {
    fn key(&self, key: u32) -> Key {
        let nothing = Key {
            code: KeyCode::Other,
            latin: None,
        };
        self.layouts
            .as_ref()
            .map_or(nothing, |layouts| layouts.key(key))
    }

    pub(crate) fn press(&mut self, key: u32, now: Instant) -> Option<Input> {
        if self.down.contains(&key) {
            return None;
        }
        self.down.push(key);
        if self.layouts.as_ref().is_some_and(|all| all.repeats(key)) {
            self.repeat.press(key, now);
        }
        Some(self.typed(key))
    }

    /// What a key that went down means together with the ones before it.
    fn typed(&mut self, key: u32) -> Input {
        let plain = self.key(key);
        let layouts = self.layouts.as_ref();
        let is_text = |layouts: &&Layouts| {
            let Modifiers {
                ctrl, alt, logo, ..
            } = layouts.modifiers();
            !(ctrl || alt || logo)
        };
        let Some(symbol) = layouts.filter(is_text).map(|all| all.symbol(key)) else {
            return Input::KeyDown(plain);
        };
        let text = match self.compose.feed(symbol) {
            Meaning::Itself => return Input::KeyDown(plain),
            Meaning::Nothing => String::new(),
            Meaning::Text(text) => text,
        };
        let mut letters = text.chars();
        let code = match (letters.next(), letters.next()) {
            (None, _) => KeyCode::Other,
            (Some(letter), None) => KeyCode::Character(letter),
            _ => {
                return Input::Compose(Composition {
                    enter: text,
                    ..Composition::default()
                });
            }
        };
        let latin = plain.latin.filter(|_| code != KeyCode::Other);
        Input::KeyDown(Key { code, latin })
    }

    pub(crate) fn release(&mut self, key: u32) -> Option<Input> {
        self.repeat.release(key);
        let at = self.down.iter().position(|down| *down == key)?;
        self.down.remove(at);
        Some(Input::KeyUp(self.key(key)))
    }

    /// The compositor repeats keys itself.
    pub(crate) fn repeated(&self, key: u32) -> Option<Input> {
        let is_down = self.down.contains(&key);
        is_down.then(|| Input::KeyRepeat(self.key(key)))
    }

    pub(crate) fn take_repeat(&mut self, now: Instant) -> Option<Input> {
        let key = self.repeat.take(now)?;
        Some(Input::KeyRepeat(self.key(key)))
    }

    /// The surface lost the keyboard.
    pub(crate) fn leave(&mut self) {
        self.repeat.stop();
        self.compose.set_use(false);
        self.down.clear();
    }
}

#[cfg(test)]
#[path = "../../../tests/support/keymap.rs"]
mod keymap;

#[cfg(test)]
mod tests {
    use super::*;

    fn character(code: char, latin: char) -> Key {
        Key {
            code: KeyCode::Character(code),
            latin: Some(latin),
        }
    }

    #[test]
    fn keys_mean_what_the_layout_says() {
        let mut layouts = Layouts::parse(keymap::KEYMAP.to_owned()).unwrap();
        assert_eq!(layouts.key(keymap::N), character('n', 'n'));
        assert_eq!(layouts.key(keymap::ONE), character('1', '1'));
        assert_eq!(layouts.key(keymap::TAB).code, KeyCode::Tab);
        assert_eq!(layouts.key(keymap::SPACE).code, KeyCode::Character(' '));
        assert_eq!(layouts.key(keymap::F2).code, KeyCode::Function(2));
        assert_eq!(layouts.key(keymap::SHIFT).code, KeyCode::Other);
        assert_eq!(layouts.key(9999).code, KeyCode::Other);
        assert_eq!(layouts.key(u32::MAX).code, KeyCode::Other);
        layouts.update(keymap::SHIFT_MASK, 0, 0, 0);
        assert_eq!(layouts.modifiers(), Modifiers::SHIFT);
        assert_eq!(layouts.key(keymap::N), character('N', 'n'));
        assert_eq!(layouts.key(keymap::ONE), character('!', '1'));
        assert_eq!(layouts.key(keymap::TAB).code, KeyCode::Tab);
        // Ctrl does not turn letters into control characters.
        layouts.update(keymap::CTRL_MASK, 0, 0, 0);
        assert_eq!(layouts.modifiers(), Modifiers::CTRL);
        assert_eq!(layouts.key(keymap::N), character('n', 'n'));
        // The second layout is Arabic.
        layouts.update(0, 0, 0, 1);
        assert_eq!(layouts.key(keymap::N), character('ى', 'n'));
        assert_eq!(layouts.key(keymap::ENTER).code, KeyCode::Enter);
        // On a French keyboard, A is where others have Q. What is printed on the key counts.
        layouts.update(0, 0, 0, 2);
        assert_eq!(layouts.key(keymap::N), character('b', 'b'));
        assert!(layouts.repeats(keymap::N) && !layouts.repeats(keymap::SHIFT));
    }

    /// A keyboard on which somebody writes, with a few accents instead of those of the system.
    fn writing() -> Keys {
        let table = r#"
            <dead_acute> <e> : "é" eacute
            <dead_acute> <dead_acute> : "´" acute
            <dead_acute> <space> : "'" apostrophe
            <dead_acute> <a> <n> : "a\314\201n"
        "#;
        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let table = xkb::compose::Table::new_from_buffer(
            &context,
            table,
            "C",
            xkb::compose::FORMAT_TEXT_V1,
            xkb::compose::COMPILE_NO_FLAGS,
        );
        let state = xkb::compose::State::new(&table.unwrap(), xkb::compose::STATE_NO_FLAGS);
        Keys {
            layouts: Layouts::parse(keymap::KEYMAP.to_owned()),
            compose: Compose {
                is_used: true,
                state: Some(Some(state)),
            },
            ..Keys::default()
        }
    }

    #[test]
    fn an_accent_waits_for_its_letter() {
        use keymap::{A, ACUTE, BACKSPACE, E, LEFT, N, SHIFT, SPACE, V};
        let nothing = Key {
            code: KeyCode::Other,
            latin: None,
        };
        let key = |code| Key { code, latin: None };
        let mut keys = writing();
        let now = Instant::now();
        let mut press = |key| {
            let input = keys.press(key, now);
            keys.release(key);
            match input {
                Some(Input::KeyDown(key)) => key,
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(press(E), character('e', 'e'));
        assert_eq!(press(ACUTE), nothing);
        assert_eq!(press(E), character('é', 'e'));
        assert_eq!(press(E), character('e', 'e'));
        // Shift does not end it.
        assert_eq!(press(ACUTE), nothing);
        assert_eq!(press(SHIFT), nothing);
        assert_eq!(press(E), character('é', 'e'));
        assert_eq!(press(ACUTE), nothing);
        assert_eq!(press(ACUTE).code, KeyCode::Character('´'));
        assert_eq!(press(ACUTE), nothing);
        assert_eq!(press(SPACE).code, KeyCode::Character('\''));
        // There is no such letter, but nobody wants to type it twice.
        assert_eq!(press(ACUTE), nothing);
        assert_eq!(press(V), character('v', 'v'));
        assert_eq!(press(ACUTE), nothing);
        assert_eq!(press(LEFT), key(KeyCode::Left));
        // This only takes back the accent.
        assert_eq!(press(ACUTE), nothing);
        assert_eq!(press(BACKSPACE), nothing);
        assert_eq!(press(BACKSPACE), key(KeyCode::Backspace));
        assert_eq!(press(E), character('e', 'e'));

        // One key for a letter that no code point has.
        let mut keys = writing();
        keys.press(ACUTE, now);
        keys.press(A, now);
        let input = keys.press(N, now);
        let enter = "a\u{301}n".to_owned();
        let what = Composition {
            enter,
            ..Composition::default()
        };
        assert_eq!(input, Some(Input::Compose(what)));
    }

    #[test]
    fn accents_only_wait_in_a_field() {
        use keymap::{ACUTE, E};
        let now = Instant::now();
        let e = Some(Input::KeyDown(character('e', 'e')));
        for act in [
            (|keys| keys.compose.set_use(false)) as fn(&mut Keys),
            |keys| {
                // Somebody types elsewhere, and comes back.
                keys.leave();
                keys.compose.set_use(true);
            },
        ] {
            let mut keys = writing();
            keys.press(ACUTE, now);
            act(&mut keys);
            assert_eq!(keys.press(E, now), e);
        }
        // Shortcuts neither wait nor end anything.
        let mut keys = writing();
        keys.press(ACUTE, now);
        let update = |keys: &mut Keys, mask| {
            let layouts = keys.layouts.as_mut().unwrap();
            layouts.update(mask, 0, 0, 0);
        };
        update(&mut keys, keymap::CTRL_MASK);
        assert_eq!(keys.press(E, now), e);
        keys.release(E);
        update(&mut keys, 0);
        let accent = Some(Input::KeyDown(character('é', 'e')));
        assert_eq!(keys.press(E, now), accent);
        // Most people have no such key, so nothing is read for them.
        let mut keys = writing();
        keys.compose.state = None;
        assert_eq!(keys.press(E, now), e);
        assert!(keys.compose.state.is_none());
    }

    #[test]
    fn a_damaged_keymap_is_no_keymap() {
        assert!(Layouts::parse("xkb_keymap {".to_owned()).is_none());
        assert!(Layouts::parse(String::new()).is_none());
        let empty = || OwnedFd::from(File::open("/dev/null").unwrap());
        assert!(Layouts::read(empty(), 100).is_none());
        assert!(Layouts::read(empty(), 0).is_none());
        assert!(Layouts::read(empty(), u32::MAX).is_none());
        // Keys still work then, but mean nothing.
        let mut keys = Keys::default();
        let now = Instant::now();
        let nothing = Key {
            code: KeyCode::Other,
            latin: None,
        };
        assert_eq!(keys.press(keymap::N, now), Some(Input::KeyDown(nothing)));
        assert_eq!(keys.repeat.due(), None);
    }

    #[test]
    fn a_held_key_repeats_until_it_goes_up() {
        let start = Instant::now();
        let at = |time| start + Duration::from_millis(time);
        let mut keys = Keys {
            layouts: Layouts::parse(keymap::KEYMAP.to_owned()),
            ..Keys::default()
        };
        keys.repeat.set(20, 300);
        let n = character('n', 'n');
        assert_eq!(keys.press(keymap::N, at(0)), Some(Input::KeyDown(n)));
        assert_eq!(keys.repeat.due(), Some(at(300)));
        assert_eq!(keys.take_repeat(at(299)), None);
        assert_eq!(keys.take_repeat(at(301)), Some(Input::KeyRepeat(n)));
        assert_eq!(keys.repeat.due(), Some(at(350)));
        // The application was busy for a second.
        assert!(keys.take_repeat(at(1350)).is_some());
        assert_eq!(keys.repeat.due(), Some(at(1350)));
        assert!(keys.take_repeat(at(1350)).is_some());
        assert_eq!(keys.repeat.due(), Some(at(1400)));

        // A modifier changes what repeats, and does not repeat itself.
        assert!(keys.press(keymap::SHIFT, at(1360)).is_some());
        let layouts = keys.layouts.as_mut().unwrap();
        layouts.update(keymap::SHIFT_MASK, 0, 0, 0);
        let large = character('N', 'n');
        assert_eq!(keys.take_repeat(at(1400)), Some(Input::KeyRepeat(large)));
        assert!(keys.release(keymap::SHIFT).is_some());
        assert!(keys.repeat.due().is_some());
        assert_eq!(keys.release(keymap::N), Some(Input::KeyUp(large)));
        assert_eq!(keys.repeat.due(), None);
        assert_eq!(keys.take_repeat(at(5000)), None);

        // The last key that went down is the one that repeats.
        keys.press(keymap::N, at(6000));
        keys.press(keymap::ONE, at(6100));
        assert_eq!(keys.repeat.due(), Some(at(6400)));
        keys.release(keymap::N);
        assert_eq!(keys.repeat.due(), Some(at(6400)));
        keys.leave();
        assert_eq!(keys.repeat.due(), None);
        // It went up somewhere else.
        assert_eq!(keys.release(keymap::ONE), None);
        // A rate of 0 turns it off.
        keys.press(keymap::N, at(7000));
        keys.repeat.set(0, 300);
        assert_eq!(keys.repeat.due(), None);
        keys.release(keymap::N);
        keys.press(keymap::N, at(8000));
        assert_eq!(keys.repeat.due(), None);
        assert!(keys.repeated(keymap::N).is_some());
        assert_eq!(keys.repeated(keymap::ONE), None);
    }
}
