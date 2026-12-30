//! Popups: small windows beside an element, such as menus and hints.

use std::cell::Cell;
use std::rc::Rc;

use wadi_ui_core::{Align, ElementId, Input, KeyCode, Modifiers, Shortcut, View, Viewport};
use wadi_ui_wayland::{PopupPlace, Side, SurfaceId, Wayland};

use crate::window::Shown;
use crate::{App, WaylandError, Window};

/// Where a popup goes, and what it is like.
///
/// ```no_run
/// # use wadi_ui::{Align, App, PopupOptions, Side, WindowOptions};
/// # let app = App::new();
/// # let window = app.open(&WindowOptions::default())?;
/// # let button = window.tree(|tree| tree.root());
/// let popup = window.open_popup(PopupOptions {
///     align: Align::End,
///     gap: 4,
///     ..PopupOptions::beside(button)
/// });
/// popup.tree(|tree| tree.add_label(tree.root(), "It is as large as this.", Default::default()))?;
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PopupOptions {
    /// The element of the window that it belongs to. It follows this element, and closes when
    /// the element is removed.
    pub at: ElementId,
    /// A point in this element, from its corner. The popup is beside the point then, and not
    /// beside the whole element. This is for what opens under the pointer.
    pub point: Option<(f32, f32)>,
    /// On which side it is. If there is no room, it goes to the other side. If there is none
    /// either, it moves, and at last gets smaller.
    pub side: Side,
    /// Where it is along this side. [`Align::Stretch`] makes it at least as long as the element.
    pub align: Align,
    /// The space between both, in logical pixels.
    pub gap: u32,
    /// Texts wrap at this width. The root can also have a width of its own.
    pub max_width: Option<u32>,
    /// Whether it gets the pointer and the keyboard, like a menu does. It then closes when
    /// somebody presses Escape or a button beside of it, and only one can be open, together with
    /// those that belong to it.
    ///
    /// Otherwise the pointer goes through, which is right for a hint.
    pub takes_input: bool,
}

impl PopupOptions {
    /// Below an element, at its start.
    pub fn beside(at: ElementId) -> Self {
        Self {
            at,
            point: None,
            side: Side::Below,
            align: Align::Start,
            gap: 0,
            max_width: None,
            takes_input: true,
        }
    }
}

/// What a window knows if it is a popup.
pub(crate) struct Popup {
    pub(crate) parent: Rc<Shown>,
    options: PopupOptions,
    /// What the compositor was told. Nothing, as long as the popup waits for the first picture
    /// of the window below.
    place: Cell<Option<PopupPlace>>,
}

impl Shown {
    pub(crate) fn takes_input(&self) -> bool {
        let popup = self.popup.as_ref();
        popup.is_some_and(|popup| popup.options.takes_input)
    }

    /// Whether this is `other`, or a popup of it, or of one of its popups.
    pub(crate) fn belongs_to(&self, other: &Self) -> bool {
        self.id == other.id
            || self
                .popup
                .as_ref()
                .is_some_and(|popup| popup.parent.belongs_to(other))
    }
}

impl Window {
    /// Opens a popup that belongs to this window. A clone of it is the same popup, and it stays
    /// open if nobody keeps it.
    ///
    /// It is as large as its content likes to be, and follows it. It shows up in [`App::run`]
    /// once this window has shown a picture. The shadow of its root lies around it.
    ///
    /// The compositor can close it at any time, and it closes with this window. If this one is
    /// closed already, the popup is too. See [`Window::on_closed`].
    pub fn open_popup(&self, options: PopupOptions) -> Self {
        let app = &self.app;
        if options.takes_input {
            app.close_popups_beside(&self.shown);
        }
        let id = app.with_backend(Wayland::reserve);
        let popup = Popup {
            parent: Rc::clone(&self.shown),
            options,
            place: Cell::new(None),
        };
        // It gets its size and scale when it is placed.
        let window = Self::new(
            app,
            id.unwrap_or(self.shown.id),
            (1, 1),
            "",
            Some(popup),
            None,
        );
        if id.is_none() || !self.is_open() {
            window.shown.is_open.set(false);
            return window;
        }
        if options.takes_input {
            let escape = Shortcut {
                modifiers: Modifiers::NONE,
                key: KeyCode::Escape,
            };
            let weak = window.downgrade();
            let close = move || {
                if let Some(popup) = weak.upgrade() {
                    popup.close();
                }
            };
            window.tree(|tree| tree.on_shortcut(escape, close));
        }
        app.add_window(&window);
        window
    }

    /// Whether a menu is open that this window does not belong to.
    pub(crate) fn is_behind_menu(&self) -> bool {
        let top = self.app.top_popup();
        top.is_some_and(|top| !self.shown.belongs_to(&top))
    }
}

impl App {
    /// The popup that has the keyboard. It is the last one of a chain.
    fn top_popup(&self) -> Option<Rc<Shown>> {
        let windows = self.windows();
        let mut last = windows.iter().rev();
        last.find(|window| window.takes_input()).cloned()
    }

    /// The window that somebody uses with the keyboard now. If it has a menu, that one.
    #[cfg(feature = "accessibility")]
    pub(crate) fn heard_window(&self) -> Option<Rc<Shown>> {
        let windows = self.windows();
        let active = windows.iter().find(|window| window.is_active.get())?;
        let top = self.top_popup().filter(|top| top.belongs_to(active));
        Some(top.unwrap_or_else(|| Rc::clone(active)))
    }

    /// Closes every menu that `window` is not a part of, before it opens another one.
    fn close_popups_beside(&self, window: &Rc<Shown>) {
        while let Some(popup) = self.top_popup() {
            if window.belongs_to(&popup) {
                return;
            }
            self.close(&popup);
        }
    }

    /// Finds out for which window an input is while menus or dialogs are open. `None` means for nobody.
    pub(crate) fn meant_for(&self, window: Rc<Shown>, input: &Input) -> Option<Rc<Shown>> {
        if let Some(dialog) = self.dialog_of(&window) {
            return match input {
                // Something that began before must be able to end.
                Input::PointerLeave
                | Input::ButtonUp(_)
                | Input::KeyUp(_)
                | Input::Modifiers(_)
                | Input::Active(_)
                | Input::Drop
                | Input::Receive(..) => Some(window),
                Input::ButtonDown(..) => {
                    self.with_backend(|wayland| wayland.activate(dialog.id));
                    None
                }
                _ => None,
            };
        }
        let Some(top) = self.top_popup() else {
            return Some(window);
        };
        let is_in_menu = window.takes_input() && top.belongs_to(&window);
        match input {
            // Somebody wants to get rid of the menu. If this also pressed the button that opened
            // it, the menu would open again.
            Input::ButtonDown(..) if !is_in_menu => {
                while let Some(popup) = self.top_popup() {
                    self.close(&popup);
                }
                None
            }
            // Some compositors leave the keyboard where it was.
            Input::KeyDown(_) | Input::KeyRepeat(_) | Input::KeyUp(_) | Input::Modifiers(_)
                if top.belongs_to(&window) =>
            {
                Some(top)
            }
            _ => Some(window),
        }
    }

    /// A window lost the keyboard. If the compositor does not know about its menus, they close.
    pub(crate) fn lost_keyboard(&self, window: &Rc<Shown>) {
        while let Some(top) = self.top_popup() {
            // The last ones may still wait for a picture of the one before.
            let mut chain = std::iter::successors(Some(&top), |window| {
                window.popup.as_ref().map(|popup| &popup.parent)
            });
            let has_grab = |window: &Rc<Shown>| {
                let has_grab = self.with_backend(|wayland| wayland.has_grab(window.id));
                has_grab == Some(true)
            };
            if chain.any(has_grab) || !top.belongs_to(window) {
                return;
            }
            self.close(&top);
        }
    }

    /// Opens a popup in the compositor, or moves it, so that it is beside its element and has
    /// room for its content.
    pub(crate) fn place(&self, window: &Rc<Shown>) {
        let Some(popup) = &window.popup else {
            return;
        };
        // What it just got from the keyboard can have closed it.
        if !window.is_open.get() {
            return;
        }
        let options = &popup.options;
        let (parent, id) = (popup.parent.id, window.id);
        // If the elements of a window are in use, the function that uses them will be back.
        let Ok(above) = popup.parent.view.try_borrow() else {
            return;
        };
        let element = above.bounds(options.at);
        let scale = above.viewport().scale();
        drop(above);
        let Ok(element) = element else {
            self.close(window);
            return;
        };
        let known = popup.place.get();
        let viewport = self.with_backend(|wayland| match known {
            Some(_) => wayland.time_to_draw(id),
            None => {
                let is_time = wayland.has_picture(parent);
                is_time.then(|| Viewport::new(1, 1, scale).ok()).flatten()
            }
        });
        let Some(viewport) = viewport.flatten() else {
            return;
        };
        let Ok(mut view) = window.view.try_borrow_mut() else {
            return;
        };
        let mut size = self.natural_size(&mut view, viewport, options.max_width);
        drop(view);
        let place = |length: f32| length.round() as i32;
        let side = |length: f32| length.round().max(0.0) as u32;
        let beside = match options.point {
            Some((x, y)) => (place(element.x + x), place(element.y + y), 0, 0),
            None => (
                place(element.x),
                place(element.y),
                side(element.width),
                side(element.height),
            ),
        };
        if options.align == Align::Stretch {
            match options.side {
                Side::Above | Side::Below => size.0 = size.0.max(beside.2),
                Side::Left | Side::Right => size.1 = size.1.max(beside.3),
            }
        }
        let place = PopupPlace {
            beside,
            side: options.side,
            align: options.align,
            gap: options.gap,
            size,
        };
        if known == Some(place) {
            return;
        }
        popup.place.set(Some(place));
        let opened = self.with_backend(|wayland| {
            if known.is_some() {
                wayland.place_popup(id, parent, &place);
                return Ok(());
            }
            wayland.open_popup(id, parent, &place, options.takes_input)?;
            wayland.set_blur(id, window.has_blur.get());
            if options.takes_input && !wayland.has_grab(id) {
                // Nobody will say that it has the keyboard. It gets the keys of its window.
                let is_active = Input::Active(popup.parent.is_active.get());
                window.inputs.borrow_mut().push(is_active);
            }
            Ok::<_, WaylandError>(())
        });
        if let Some(Err(why)) = opened {
            eprintln!("wadi-ui: cannot open a popup: {why}");
            self.close(window);
        }
    }

    fn natural_size(&self, view: &mut View, at: Viewport, max_width: Option<u32>) -> (u32, u32) {
        // Bindings can use the fonts too.
        view.tree_mut().update();
        if view.viewport().scale() != at.scale() {
            view.set_viewport(at);
        }
        view.natural_size(&mut self.shared().fonts, max_width)
    }

    /// The popups of a window, the last one first.
    pub(crate) fn popups_of(&self, id: SurfaceId) -> Option<Rc<Shown>> {
        let windows = self.windows();
        let mut last = windows.iter().rev();
        let is_child = |window: &&Rc<Shown>| {
            let popup = window.popup.as_ref();
            popup.is_some_and(|popup| popup.parent.id == id)
        };
        last.find(is_child).cloned()
    }
}
