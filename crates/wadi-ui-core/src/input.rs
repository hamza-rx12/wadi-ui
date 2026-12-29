//! What people do with a pointer and a keyboard, in words that no window system has a part in.

use std::sync::Arc;
use std::time::Duration;

use crate::ElementId;

/// Something that happened to a view, in the order in which it happened.
///
/// Backends make these, and tests write them down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Input {
    /// The pointer is here now, in logical pixels from the top left corner of the view. While a
    /// button is held, it can also be outside.
    PointerMove {
        /// From the left side of the picture, with the room for a shadow.
        x: f64,
        /// From the top of the picture.
        y: f64,
    },
    /// The pointer left the view.
    PointerLeave,
    /// A button of the pointer went down, where the pointer is.
    ButtonDown(Button),
    /// A button of the pointer went up.
    ButtonUp(Button),
    /// A wheel turned, or fingers moved on a touchpad.
    Scroll(Scroll),
    /// The fingers that scrolled left the touchpad, at a time on the same clock as [`Scroll::time`].
    ScrollEnd(Duration),
    /// A key went down.
    KeyDown(Key),
    /// A key is held, and counts as pressed again.
    KeyRepeat(Key),
    /// A key went up.
    KeyUp(Key),
    /// These modifiers are held from now on.
    Modifiers(Modifiers),
    /// The view has the keyboard, or lost it.
    Active(bool),
}

/// A button of a pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Button {
    /// The left one, unless somebody swapped them.
    Primary,
    /// The right one.
    Secondary,
    /// The wheel.
    Middle,
    /// Another one, with the number that the system gives it.
    Other(u32),
}

/// How far to scroll. Positive numbers go towards the end, to the right and down.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Scroll {
    /// Logical pixels to the right.
    pub x: f32,
    /// Logical pixels down.
    pub y: f32,
    /// Steps of a wheel to the right. 0 for a touchpad, and parts of 1 for a fine wheel.
    pub steps_x: f32,
    /// Steps of a wheel down.
    pub steps_y: f32,
    /// When it happened, since any fixed moment. How fast fingers are follows from this.
    pub time: Duration,
}

/// The keys that change what others do.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Hash)]
#[allow(missing_docs)]
pub struct Modifiers {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    /// The key with the logo, also called Super.
    pub logo: bool,
}

impl Modifiers {
    /// None of them.
    pub const NONE: Self = Self {
        shift: false,
        ctrl: false,
        alt: false,
        logo: false,
    };
    /// Only Ctrl.
    pub const CTRL: Self = Self {
        ctrl: true,
        ..Self::NONE
    };
    /// Only Shift.
    pub const SHIFT: Self = Self {
        shift: true,
        ..Self::NONE
    };
    /// Only Alt.
    pub const ALT: Self = Self {
        alt: true,
        ..Self::NONE
    };
}

/// A key on a keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Key {
    /// What it means in the current layout, with the modifiers that are held.
    pub code: KeyCode,
    /// The character that the same key has without modifiers in the first layout with Latin
    /// letters. Shortcuts use it, so Ctrl+C works with an Arabic layout too.
    pub latin: Option<char>,
}

/// The meaning of a key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
#[allow(missing_docs)]
pub enum KeyCode {
    /// Writes a character.
    Character(char),
    Enter,
    Tab,
    Escape,
    Backspace,
    Delete,
    Insert,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    /// F1 and so on.
    Function(u8),
    /// Something else, such as a modifier or a key for the volume.
    Other,
}

/// What a function of an element gets, see [`Tree::on_event`](crate::Tree::on_event).
///
/// It goes to the element first, and then to one parent after the other, until one of the
/// functions answers [`Reply::Stop`]. [`Event::Enter`] and [`Event::Leave`] only go to the
/// element itself.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum Event {
    /// The pointer is over the element, or over something inside of it.
    Enter,
    /// The pointer is not there any more.
    Leave,
    /// The pointer moved. While a button is held, this goes to the element on which it went down,
    /// wherever the pointer is.
    Move(Pointer),
    /// A button went down.
    Press(Button, Pointer),
    /// A button went up again. It goes to the element on which the first button went down.
    Release(Button, Pointer),
    /// The last press ended without a release, because the pointer went away or the element was
    /// disabled.
    Cancel,
    /// The element was used: by pressing and releasing the primary button on it, or by Enter or
    /// the space bar while it has the focus.
    Click,
    /// A wheel turned, or fingers moved on a touchpad.
    Scroll(Scroll, Pointer),
    /// A key went down while the element has the focus. If nothing has it, this goes to the root.
    KeyDown(KeyPress),
    /// A key went up.
    KeyUp(KeyPress),
}

/// Where the pointer is, in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pointer {
    /// From the left side of the element whose function is called.
    pub x: f32,
    /// From its top.
    pub y: f32,
    /// The width of that element.
    pub width: f32,
    /// Its height.
    pub height: f32,
    /// The modifiers that are held.
    pub modifiers: Modifiers,
}

/// A key and what is held with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyPress {
    /// The key.
    pub key: Key,
    /// The modifiers that are held.
    pub modifiers: Modifiers,
    /// Whether the key is held, and this is not the first time.
    pub is_repeat: bool,
}

/// What a function did with an event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reply {
    /// Others may use it too: the parents, and then the view itself, which moves the focus with
    /// Tab, looks for shortcuts, and scrolls.
    Pass,
    /// It was meant for this element, and nobody else gets it.
    Stop,
}

/// Keys that do something wherever the focus is, see
/// [`Tree::on_shortcut`](crate::Tree::on_shortcut).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Shortcut {
    /// The modifiers that have to be held, and no others.
    pub modifiers: Modifiers,
    /// The key.
    pub key: KeyCode,
}

impl Shortcut {
    /// A character with some modifiers, such as Ctrl and `n`.
    pub fn new(modifiers: Modifiers, character: char) -> Self {
        Self {
            modifiers,
            key: KeyCode::Character(character),
        }
    }

    pub(crate) fn matches(self, press: &KeyPress) -> bool {
        let KeyCode::Character(wanted) = self.key else {
            return self.key == press.key.code && self.modifiers == press.modifiers;
        };
        let is_latin = press
            .key
            .latin
            .is_some_and(|latin| latin.eq_ignore_ascii_case(&wanted));
        if is_latin {
            return self.modifiers == press.modifiers;
        }
        // Some characters need Shift in one layout and not in another, such as `+` and `?`.
        let shift = press.modifiers.shift;
        press.key.code == self.key
            && Modifiers {
                shift,
                ..self.modifiers
            } == press.modifiers
    }
}

/// How an element looks right now because of the pointer and the keyboard. See
/// [`Tree::states`](crate::Tree::states).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct States {
    /// The pointer is over it, or over something inside of it.
    pub hovered: bool,
    /// The primary button went down on it, and is still down.
    pub pressed: bool,
    /// It has the focus, and the window has the keyboard.
    pub focused: bool,
    /// It has the focus, and somebody uses the keyboard. The view draws a ring around it then,
    /// see [`Tree::set_focus_ring`](crate::Tree::set_focus_ring).
    pub ring: bool,
    /// It is disabled, or something around it is.
    pub disabled: bool,
}

/// The shape of the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Hash)]
#[non_exhaustive]
pub enum Cursor {
    /// An arrow.
    #[default]
    Default,
    /// A hand, over something to press.
    Pointer,
    /// A line between two letters.
    Text,
    /// An open hand, over something to drag.
    Grab,
    /// A closed hand, while dragging.
    Grabbing,
    /// Something that is not possible here.
    NotAllowed,
    /// For moving something to the left or right.
    ResizeHorizontal,
    /// For moving something up or down.
    ResizeVertical,
}

/// Where an element is, in logical pixels from the top left corner of the view.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
#[allow(missing_docs)]
pub struct Bounds {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// Which elements the pointer and the keyboard are used on. It belongs to a tree.
#[derive(Debug, Default)]
pub(crate) struct Attention {
    /// The view that all of this is about.
    pub(crate) view: Option<Arc<()>>,
    /// The element under the pointer and those around it, from the inside out.
    pub(crate) hovered: Vec<ElementId>,
    /// While a button is held: the element on which it went down, and those around it.
    pub(crate) held: Vec<ElementId>,
    /// The one that looks pressed.
    pub(crate) pressed: Option<ElementId>,
    pub(crate) focused: Option<ElementId>,
    /// Whether the window has the keyboard.
    pub(crate) is_active: bool,
    /// Whether the keyboard was used last, and not the pointer.
    pub(crate) by_keyboard: bool,
}
