//! Menus.

use std::cell::{Cell, OnceCell, RefCell};
use std::fmt;
use std::rc::{Rc, Weak};
use std::time::Duration;

use wadi_ui_core::{
    Align, BoxStyle, Color, Direction, ElementId, Event, Insets, KeyCode, KeyPress, Length,
    Modifiers, Property, Reply, Role, Setting, Signal, TextStyle, Tree, TreeError,
};
use wadi_ui_wayland::Side;

use crate::timers::{Call, run};
use crate::window::WeakWindow;
use crate::{Image, Look, PopupOptions, Theme, Timer, Window};

/// How long the pointer rests on an entry until its submenu opens. Within this time it can also
/// cross other entries on its way to a submenu that is open.
const REST: Duration = Duration::from_millis(200);

/// The space between the side of a menu and its entries.
const EDGE: f32 = 4.0;

/// What a menu offers. [`Theme::open_menu`] shows it.
///
/// ```no_run
/// # use wadi_ui::{App, Menu, Theme, PopupOptions, WindowOptions};
/// # let app = App::new();
/// # let window = app.open(&WindowOptions::default())?;
/// # let size = app.signal(14.0);
/// # let button = window.tree(|tree| tree.root());
/// let (small, large) = (size.clone(), size.clone());
/// let sizes = Menu::new()
///     .item("Small", move || small.set(12.0))
///     .item("Large", move || large.set(18.0));
/// let menu = Menu::new()
///     .submenu("Text size", sizes)
///     .separator()
///     .disabled("Undo")
///     .item("Print", || println!("Hello"));
/// Theme::default().open_menu(&window, PopupOptions::beside(button), menu)?;
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Default)]
pub struct Menu {
    entries: Vec<Entry>,
}

#[derive(Clone)]
enum Entry {
    Item(String, Option<Image>, Call),
    Disabled(String),
    Submenu(String, Menu),
    Separator,
}

impl Menu {
    /// A menu without entries.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds something to choose. All menus are closed when the function runs.
    pub fn item(self, label: &str, run: impl FnMut() + 'static) -> Self {
        self.with(Entry::Item(
            label.to_owned(),
            None,
            Rc::new(RefCell::new(run)),
        ))
    }

    /// Adds an entry with an icon. A tinted image follows the text colour.
    pub fn item_with_icon(self, label: &str, icon: Image, run: impl FnMut() + 'static) -> Self {
        self.with(Entry::Item(
            label.to_owned(),
            Some(icon),
            Rc::new(RefCell::new(run)),
        ))
    }

    /// Adds something that cannot be chosen now.
    pub fn disabled(self, label: &str) -> Self {
        self.with(Entry::Disabled(label.to_owned()))
    }

    /// Adds a menu that opens beside its entry.
    pub fn submenu(self, label: &str, menu: Self) -> Self {
        self.with(Entry::Submenu(label.to_owned(), menu))
    }

    /// Adds a line between the entries before and after it.
    pub fn separator(self) -> Self {
        self.with(Entry::Separator)
    }

    fn with(mut self, entry: Entry) -> Self {
        self.entries.push(entry);
        self
    }
}

impl fmt::Debug for Menu {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(&self.entries).finish()
    }
}

impl fmt::Debug for Entry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Item(label, ..) => write!(f, "{label:?}"),
            Self::Disabled(label) => write!(f, "{label:?} (disabled)"),
            Self::Submenu(label, menu) => write!(f, "{label:?}: {menu:?}"),
            Self::Separator => write!(f, "---"),
        }
    }
}

impl Theme {
    /// Opens a menu that belongs to a window. It always takes the pointer and the keyboard,
    /// whatever the options say.
    ///
    /// The arrow keys, Home and End go through the entries, Enter and the space bar choose one,
    /// and Escape closes the last menu. If the keyboard was used last, the first entry is
    /// highlighted at once, except in a menu at a [`PopupOptions::point`].
    ///
    /// An error means that a value of this look is not possible.
    pub fn open_menu(
        &self,
        window: &Window,
        options: PopupOptions,
        menu: Menu,
    ) -> Result<Window, TreeError> {
        let by_keyboard = options.point.is_none() && window.is_used_by_keyboard();
        open(
            Rc::new(self.with(Look::clone)),
            window,
            options,
            menu,
            None,
            by_keyboard,
        )
    }
}

/// One menu that is open. The functions of its elements own it, so it goes away with them.
struct Level {
    look: Rc<Look>,
    menu: Menu,
    window: WeakWindow,
    /// The menu that this one belongs to, and its entry there.
    parent: Option<(Weak<Level>, usize)>,
    rows: OnceCell<Vec<ElementId>>,
    /// The entry that Enter chooses. The pointer and the keyboard both move it.
    highlighted: Signal<Option<usize>>,
    /// The entry whose submenu was opened last.
    submenu: RefCell<Option<(usize, WeakWindow)>>,
    timer: RefCell<Option<Timer>>,
    /// The menu opened under a pointer that nobody uses. Showing up there is not a movement.
    ignores_pointer: Cell<bool>,
    /// Whether the pointer was used last, and not the keyboard. Only then an entry that comes to it, or
    /// goes away from it, means something.
    is_pointed: Cell<bool>,
}

fn open(
    look: Rc<Look>,
    window: &Window,
    options: PopupOptions,
    menu: Menu,
    parent: Option<(Weak<Level>, usize)>,
    by_keyboard: bool,
) -> Result<Window, TreeError> {
    let popup = window.open_popup(PopupOptions {
        takes_input: true,
        ..options
    });
    let level = Rc::new(Level {
        look,
        menu,
        window: popup.downgrade(),
        parent,
        rows: OnceCell::new(),
        highlighted: popup.app.signal(None),
        submenu: RefCell::default(),
        timer: RefCell::default(),
        ignores_pointer: Cell::new(by_keyboard),
        is_pointed: Cell::new(false),
    });
    if let Err(error) = popup.tree(|tree| level.build(tree)) {
        popup.close();
        return Err(error);
    }
    if by_keyboard {
        level.step(None, false);
    }
    Ok(popup)
}

impl Level {
    fn build(self: &Rc<Self>, tree: &mut Tree) -> Result<(), TreeError> {
        let root = tree.root();
        let sheet = BoxStyle {
            direction: Direction::Column,
            padding: Insets::all(EDGE),
            radius: self.look.radius,
            background: self.look.surface,
            shadow: self.look.shadow,
            ..BoxStyle::default()
        };
        tree.set_style(root, sheet)?;
        // On a screen that is too small for all entries.
        tree.set_scrollable(root, true)?;
        tree.set_role(root, Role::Menu)?;
        let entries = self.menu.entries.iter().enumerate();
        let rows = entries.map(|(at, entry)| self.add(tree, at, entry));
        let rows = rows.collect::<Result<_, _>>()?;
        // It is set only here.
        let _ = self.rows.set(rows);
        let level = Rc::clone(self);
        tree.on_event(root, move |event| level.handle(event))
    }

    fn add(
        self: &Rc<Self>,
        tree: &mut Tree,
        at: usize,
        entry: &Entry,
    ) -> Result<ElementId, TreeError> {
        let look = &self.look;
        let root = tree.root();
        let (label, is_disabled) = match entry {
            Entry::Item(label, ..) | Entry::Submenu(label, _) => (label, false),
            Entry::Disabled(label) => (label, true),
            Entry::Separator => {
                let space = BoxStyle {
                    padding: Insets::symmetric(EDGE, EDGE),
                    shrink: 0.0,
                    direction: Direction::Column,
                    ..BoxStyle::default()
                };
                let space = tree.add(root, space)?;
                let line = BoxStyle {
                    height: Length::Px(1.0),
                    background: look.track,
                    ..BoxStyle::default()
                };
                tree.add(space, line)?;
                return Ok(space);
            }
        };
        let row = BoxStyle {
            align: Align::Center,
            padding: Insets::symmetric(10.0, 6.0),
            gap: 16.0,
            shrink: 0.0,
            radius: (look.radius - EDGE).max(0.0),
            opacity: if is_disabled { 0.45 } else { 1.0 },
            ..BoxStyle::default()
        };
        let row = tree.add(root, row)?;
        tree.set_role(row, Role::MenuItem)?;
        tree.set_name(row, Some(label))?;
        tree.set_disabled(row, is_disabled)?;
        let setting = self
            .highlighted
            .map(move |now| Setting::Chosen(*now == Some(at)));
        tree.bind(row, Property::Setting, setting)?;
        let choose = |yes: Color, no: Color| {
            self.highlighted
                .map(move |now| if *now == Some(at) { yes } else { no })
        };
        tree.bind(
            row,
            Property::Background,
            choose(look.accent, Color::TRANSPARENT),
        )?;
        let text = TextStyle {
            weight: 400,
            ..look.text.clone()
        };
        let style = BoxStyle {
            width: Length::Px(text.size),
            height: Length::Px(text.size),
            shrink: 0.0,
            ..Default::default()
        };
        let icon = |tree: &mut Tree, image: Image| -> Result<(), TreeError> {
            let id = tree.add_image(row, image.clone(), style)?;
            if image.tint.is_some() {
                let (yes, no) = (look.on_accent, look.on_surface);
                let tinted = self.highlighted.map(move |now| {
                    let mut image = image.clone();
                    image.tint = Some(if *now == Some(at) { yes } else { no });
                    image
                });
                tree.bind(id, Property::Image, tinted)?;
            }
            Ok(())
        };
        if let Entry::Item(_, Some(picture), _) = entry {
            icon(tree, picture.clone())?;
        } else if self
            .menu
            .entries
            .iter()
            .any(|e| matches!(e, Entry::Item(_, Some(_), _)))
        {
            tree.add(row, style)?;
        }
        let words = tree.add_label(row, label, text)?;
        tree.set(words, Property::Grow, 1.0)?;
        tree.bind(
            words,
            Property::TextColor,
            choose(look.on_accent, look.on_surface),
        )?;
        if matches!(entry, Entry::Submenu(..)) {
            let arrow = r#"<svg viewBox="0 0 16 16"><path d="M6 3L11 8L6 13" fill="none" stroke="currentColor" stroke-width="2" stroke-linejoin="round"/></svg>"#;
            icon(tree, Image::svg(arrow, look.on_surface))?;
        }
        let level = Rc::clone(self);
        tree.on_event(row, move |event| {
            match event {
                Event::Move(_) => level.point_at(Some(at)),
                Event::Enter if level.is_pointed.get() => level.point_at(Some(at)),
                Event::Leave if level.is_pointed.get() => level.point_at(None),
                Event::Click => level.choose(at, false),
                _ => {}
            }
            Reply::Pass
        })?;
        Ok(row)
    }

    /// What the whole menu does, wherever the pointer is.
    fn handle(self: &Rc<Self>, event: &Event) -> Reply {
        match event {
            Event::Move(_) => {
                // The pointer arrived here, so the entries that it crossed do not matter.
                if let Some((parent, at)) = self.parent() {
                    parent.point_at(Some(at));
                }
                Reply::Pass
            }
            Event::Scroll(..) => {
                self.is_pointed.set(true);
                Reply::Pass
            }
            Event::KeyDown(press) if press.modifiers == Modifiers::NONE => self.press(press),
            _ => Reply::Pass,
        }
    }

    fn press(self: &Rc<Self>, press: &KeyPress) -> Reply {
        let now = self.highlighted.get();
        match press.key.code {
            KeyCode::Down => self.step(now, false),
            KeyCode::Up => self.step(now, true),
            KeyCode::Home => self.step(None, false),
            KeyCode::End => self.step(None, true),
            // The key that opened the menu can still be held.
            _ if press.is_repeat => {}
            KeyCode::Enter | KeyCode::Character(' ') => {
                if let Some(at) = now {
                    self.choose(at, true);
                }
            }
            KeyCode::Right => match now {
                Some(at) if self.is_submenu(at) => self.choose(at, true),
                Some(_) => {}
                None => self.step(None, false),
            },
            KeyCode::Left if self.parent.is_some() => {
                if let Some(window) = self.window.upgrade() {
                    window.close();
                }
            }
            _ => return Reply::Pass,
        }
        Reply::Stop
    }

    /// Highlights the next entry that can be chosen. After the last one comes the first one.
    fn step(&self, from: Option<usize>, back: bool) {
        let entries = &self.menu.entries;
        let count = entries.len();
        let from = from.unwrap_or(if back { 0 } else { count.saturating_sub(1) });
        let steps = 1..=count;
        let mut others = steps.map(|n| (if back { from + count - n } else { from + n }) % count);
        let can_choose = |at: &usize| matches!(entries[*at], Entry::Item(..) | Entry::Submenu(..));
        self.stop_timer();
        self.is_pointed.set(false);
        let next = others.find(can_choose);
        self.highlighted.set(next);
        let row = self
            .rows
            .get()
            .zip(next)
            .and_then(|(rows, at)| rows.get(at));
        if let (Some(row), Some(window)) = (row, self.window.upgrade()) {
            // It exists as long as the menu does.
            let _ = window.tree(|tree| tree.scroll_into_view(*row));
        }
    }

    /// The pointer moved over an entry, or left it.
    fn point_at(self: &Rc<Self>, at: Option<usize>) {
        if at.is_some() && self.ignores_pointer.take() {
            return;
        }
        self.is_pointed.set(true);
        let open = self.open_entry();
        // Beside the entries, the one of the submenu that is open stays highlighted.
        let at = at.or(open);
        let will_change =
            at != open && (open.is_some() || at.is_some_and(|at| self.is_submenu(at)));
        let is_waiting = self.timer.borrow().is_some();
        if self.highlighted.get() == at && will_change == is_waiting {
            return;
        }
        self.stop_timer();
        self.highlighted.set(at);
        if !will_change {
            return;
        }
        if let Some(window) = self.window.upgrade() {
            let level = Rc::downgrade(self);
            let rest = move || {
                if let Some(level) = level.upgrade() {
                    level.rest();
                }
            };
            *self.timer.borrow_mut() = Some(window.app.after(REST, rest));
        }
    }

    /// The pointer stayed on an entry for a while.
    fn rest(self: &Rc<Self>) {
        self.timer.take();
        match self.highlighted.get() {
            Some(at) if self.is_submenu(at) => self.open_submenu(at, false),
            _ => {
                let submenu = self.submenu.take();
                if let Some(window) = submenu.and_then(|(_, window)| window.upgrade()) {
                    window.close();
                }
            }
        }
    }

    fn choose(self: &Rc<Self>, at: usize, by_keyboard: bool) {
        match &self.menu.entries[at] {
            Entry::Item(_, _, call) => {
                let mut first = Rc::clone(self);
                while let Some((parent, _)) = first.parent() {
                    first = parent;
                }
                if let Some(window) = first.window.upgrade() {
                    window.close();
                }
                run(call);
            }
            Entry::Submenu(..) => self.open_submenu(at, by_keyboard),
            Entry::Disabled(_) | Entry::Separator => {}
        }
    }

    fn open_submenu(self: &Rc<Self>, at: usize, by_keyboard: bool) {
        self.stop_timer();
        let entry = self.menu.entries.get(at);
        let row = self.rows.get().and_then(|rows| rows.get(at));
        let (Some(Entry::Submenu(_, menu)), Some(row)) = (entry, row) else {
            return;
        };
        let Some(window) = self.window.upgrade() else {
            return;
        };
        if self.open_entry() == Some(at) {
            return;
        }
        self.highlighted.set(Some(at));
        let options = PopupOptions {
            side: Side::Right,
            ..PopupOptions::beside(*row)
        };
        let (look, parent) = (Rc::clone(&self.look), Some((Rc::downgrade(self), at)));
        match open(look, &window, options, menu.clone(), parent, by_keyboard) {
            Ok(popup) => *self.submenu.borrow_mut() = Some((at, popup.downgrade())),
            Err(error) => eprintln!("wadi-ui: cannot open a menu: {error}"),
        }
    }

    fn is_submenu(&self, at: usize) -> bool {
        matches!(self.menu.entries.get(at), Some(Entry::Submenu(..)))
    }

    /// The entry whose submenu is open.
    fn open_entry(&self) -> Option<usize> {
        let submenu = self.submenu.borrow();
        let (at, window) = submenu.as_ref()?;
        window.upgrade()?.is_open().then_some(*at)
    }

    fn parent(&self) -> Option<(Rc<Self>, usize)> {
        let (parent, at) = self.parent.as_ref()?;
        Some((parent.upgrade()?, *at))
    }

    fn stop_timer(&self) {
        if let Some(timer) = self.timer.take() {
            timer.stop();
        }
    }
}

impl Drop for Level {
    fn drop(&mut self) {
        self.stop_timer();
    }
}
