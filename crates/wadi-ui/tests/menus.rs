//! Menus and tooltips, on a compositor that lives in the test.

#![allow(missing_docs)]

#[path = "../../../tests/support/compositor.rs"]
mod compositor;
#[path = "../../../tests/support/fonts.rs"]
mod fonts;
#[path = "../../../tests/support/session.rs"]
mod session;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use compositor::EVERYTHING;
use compositor::keymap::{CTRL_MASK, DOWN, END, ENTER, ESCAPE, HOME, LEFT, RIGHT, SPACE, TAB, UP};
use session::{Session, options};
use wadi_ui::{
    Align, BoxStyle, Color, ElementId, Insets, Look, Menu, PopupOptions, Role, Theme, Tree,
    TreeError, Window, WindowOptions,
};

/// Where the entries of the menus start.
const COPY: usize = 4;
const PASTE: usize = 32;
const SIZES: usize = 69;
const NOTHING: usize = 125;
const REMOVE: usize = 153;
const SMALL: usize = 32;
const OTHER: usize = 60;
const DEEPER: usize = 32;

/// A window with a button that opens a menu, and what somebody chose.
struct Desk {
    session: Session,
    window: Window,
    button: ElementId,
    chosen: Rc<RefCell<Vec<&'static str>>>,
}

type Chosen = Rc<RefCell<Vec<&'static str>>>;

fn pick(chosen: &Chosen, name: &'static str) -> impl FnMut() + 'static {
    let chosen = Rc::clone(chosen);
    move || chosen.borrow_mut().push(name)
}

fn menu(chosen: &Chosen) -> Menu {
    let deep = Menu::new()
        .item("Deep", pick(chosen, "deep"))
        .item("Deeper", pick(chosen, "deeper"));
    let sizes = Menu::new()
        .disabled("Huge")
        .item("Small", pick(chosen, "small"))
        .submenu("Other", deep);
    Menu::new()
        .item("Copy", pick(chosen, "copy"))
        .disabled("Paste")
        .separator()
        .submenu("Text size", sizes)
        .disabled("Undo")
        .submenu("Nothing", Menu::new())
        .item("Remove", pick(chosen, "remove"))
}

impl Desk {
    fn new() -> Self {
        let mut session = Session::new(EVERYTHING);
        let window = session.open(&options(300, 200));
        let chosen = Chosen::default();
        let button = window.tree(|tree| {
            let page = BoxStyle {
                align: Align::Start,
                padding: Insets::all(10.0),
                background: Color::rgb(244, 241, 234),
                ..BoxStyle::default()
            };
            tree.set_style(tree.root(), page).unwrap();
            let button = Theme::default().button(tree, tree.root(), "More").unwrap();
            let (window, chosen) = (window.clone(), Rc::clone(&chosen));
            let open = move || {
                let options = PopupOptions::beside(button);
                Theme::default()
                    .open_menu(&window, options, menu(&chosen))
                    .unwrap();
            };
            tree.on_click(button, open).unwrap();
            button
        });
        session.settle();
        session.compositor.desk.type_into(0, &[]);
        session.settle();
        Self {
            session,
            window,
            button,
            chosen,
        }
    }

    fn open_by_pointer(&mut self) {
        self.point_at(0, 20.0, 20.0);
        self.click();
        assert_eq!(self.open().len(), 1);
    }

    fn open_by_keyboard(&mut self) {
        self.press(TAB);
        self.press(ENTER);
        assert_eq!(self.open().len(), 1);
    }

    /// The menus that are open, the last one first.
    fn open(&self) -> Vec<usize> {
        self.session.compositor.desk.popups()
    }

    fn point_at(&mut self, surface: usize, x: f64, y: f64) {
        self.session.compositor.desk.point_at(surface, x, y);
        self.session.settle();
    }

    /// Points at an entry. The shadow is 20 pixels wide, and 16 at the top.
    fn point_at_entry(&mut self, surface: usize, entry: usize) {
        self.point_at(surface, 40.0, (16 + entry + 10) as f64);
    }

    fn click(&mut self) {
        self.session.compositor.desk.button(true);
        self.session.compositor.desk.button(false);
        self.session.settle();
    }

    fn press(&mut self, key: u32) {
        self.session.compositor.desk.key(key, true);
        self.session.compositor.desk.key(key, false);
        self.session.settle();
    }

    fn wait(&mut self, time: u64) {
        let end = Instant::now() + Duration::from_millis(time);
        while let Some(left) = end.checked_duration_since(Instant::now()) {
            self.session.app.turn(Some(left)).unwrap();
            self.session.settle();
        }
    }

    /// Where the entry with the accent of the look starts.
    fn highlighted(&self, surface: usize) -> Option<usize> {
        let sheet = &self.session.compositor.desk.surfaces[surface];
        let [_, _, _, height] = sheet.geometry.unwrap();
        let width = sheet.screen.len() / 4 / (height as usize + 40);
        let Color { r, g, b, .. } = Look::default().accent;
        let pixels = sheet.screen.as_chunks::<4>().0;
        let column = pixels.iter().skip(28).step_by(width);
        let first = column.clone().position(|pixel| *pixel == [b, g, r, 255])?;
        Some(first - 16)
    }

    fn chosen(&self) -> Vec<&'static str> {
        self.chosen.take()
    }

    /// Nothing is open, nothing waits, and the application sleeps.
    fn is_at_rest(&mut self) {
        assert_eq!(self.open(), [0; 0]);
        let wakeups = self.session.app.wakeups();
        let end = Instant::now() + Duration::from_millis(600);
        self.session
            .app
            .turn(end.checked_duration_since(Instant::now()))
            .unwrap();
        assert_eq!(self.session.app.wakeups(), wakeups + 1);
        assert!(Instant::now() >= end, "a timer was left");
    }
}

#[test]
fn a_menu_works_with_the_pointer() {
    let mut desk = Desk::new();
    desk.open_by_pointer();
    let menu = desk.open()[0];
    assert_eq!(desk.highlighted(menu), None);
    desk.point_at_entry(menu, COPY);
    assert_eq!(desk.highlighted(menu), Some(COPY));
    // What cannot be chosen does not react, and the menu stays.
    for y in [PASTE, 60 - 10] {
        desk.point_at_entry(menu, y);
        assert_eq!(desk.highlighted(menu), None);
        desk.click();
        assert_eq!(desk.open(), [menu]);
    }
    desk.point_at_entry(menu, REMOVE);
    assert_eq!(desk.highlighted(menu), Some(REMOVE));
    assert_eq!(desk.chosen(), [""; 0]);
    desk.click();
    assert_eq!(desk.chosen(), ["remove"]);
    desk.is_at_rest();
}

#[test]
fn a_menu_works_with_the_keyboard() {
    let mut desk = Desk::new();
    desk.open_by_keyboard();
    let menu = desk.open()[0];
    assert_eq!(desk.highlighted(menu), Some(COPY));
    for (key, entry) in [
        (DOWN, SIZES),
        (DOWN, NOTHING),
        (DOWN, REMOVE),
        (DOWN, COPY),
        (UP, REMOVE),
        (UP, NOTHING),
        (HOME, COPY),
        (END, REMOVE),
        (LEFT, REMOVE),
        (RIGHT, REMOVE),
    ] {
        desk.press(key);
        assert_eq!(desk.highlighted(menu), Some(entry), "{key}");
    }
    assert_eq!(desk.chosen(), [""; 0]);
    desk.press(SPACE);
    assert_eq!(desk.chosen(), ["remove"]);
    desk.is_at_rest();

    desk.press(ENTER);
    assert_eq!(desk.open().len(), 1);
    desk.press(ESCAPE);
    assert_eq!(desk.chosen(), [""; 0]);
    desk.is_at_rest();
}

/// Somebody presses Enter on the button a little too long.
#[test]
fn a_key_that_is_held_chooses_nothing() {
    let mut desk = Desk::new();
    desk.press(TAB);
    desk.session.compositor.desk.key(ENTER, true);
    desk.session.settle();
    desk.wait(700);
    assert_eq!((desk.open().len(), desk.chosen()), (1, vec![]));
    desk.session.compositor.desk.key(ENTER, false);
    desk.session.settle();
    desk.press(ENTER);
    assert_eq!(desk.chosen(), ["copy"]);
}

/// Without a press, the menu does not take the keyboard. So a key goes on in the next menu.
#[test]
fn a_key_that_is_held_opens_only_one_menu() {
    let mut desk = Desk::new();
    let options = PopupOptions::beside(desk.button);
    let entries = menu(&desk.chosen);
    let theme = Theme::default();
    theme.open_menu(&desk.window, options, entries).unwrap();
    desk.session.settle();
    let menu = desk.open()[0];
    assert!(!desk.session.compositor.desk.surfaces[menu].has_grab);
    // With a modifier, a key means something else.
    desk.session.compositor.desk.modifiers(CTRL_MASK, 0);
    desk.press(DOWN);
    assert_eq!(desk.highlighted(menu), None);
    desk.session.compositor.desk.modifiers(0, 0);
    desk.press(DOWN);
    desk.press(DOWN);
    assert_eq!(desk.highlighted(menu), Some(SIZES));
    desk.session.compositor.desk.key(ENTER, true);
    desk.session.settle();
    desk.wait(700);
    desk.session.compositor.desk.key(ENTER, false);
    desk.session.settle();
    assert_eq!((desk.open().len(), desk.chosen()), (2, vec![]));
}

#[test]
fn submenus_open_and_close_with_the_keyboard() {
    let mut desk = Desk::new();
    desk.open_by_keyboard();
    desk.press(DOWN);
    desk.press(RIGHT);
    let [sizes, menu] = desk.open()[..] else {
        panic!("no submenu");
    };
    assert_eq!(desk.highlighted(menu), Some(SIZES));
    assert_eq!(desk.highlighted(sizes), Some(SMALL));
    desk.press(DOWN);
    assert_eq!(desk.highlighted(sizes), Some(OTHER));
    desk.press(ENTER);
    assert_eq!(desk.open().len(), 3);
    // One step back at a time, and the way is still highlighted.
    desk.press(LEFT);
    assert_eq!(desk.open(), [sizes, menu]);
    assert_eq!(desk.highlighted(sizes), Some(OTHER));
    desk.press(ESCAPE);
    assert_eq!(desk.open(), [menu]);
    assert_eq!(desk.highlighted(menu), Some(SIZES));
    for key in [RIGHT, UP, ENTER, END] {
        desk.press(key);
    }
    assert_eq!(desk.highlighted(desk.open()[0]), Some(DEEPER));
    desk.press(SPACE);
    assert_eq!(desk.chosen(), ["deeper"]);
    desk.is_at_rest();

    // A menu without entries has nothing to go to.
    desk.open_by_pointer();
    for key in [UP, UP, RIGHT, DOWN, UP, HOME, END, ENTER, RIGHT] {
        desk.press(key);
    }
    assert_eq!(desk.open().len(), 2);
    desk.press(LEFT);
    desk.press(ESCAPE);
    assert_eq!(desk.chosen(), [""; 0]);
    desk.is_at_rest();
}

#[test]
fn a_submenu_waits_for_the_pointer_to_rest() {
    let mut desk = Desk::new();
    desk.open_by_pointer();
    let menu = desk.open()[0];
    // On the way to somewhere else.
    desk.point_at_entry(menu, SIZES);
    desk.point_at_entry(menu, REMOVE);
    desk.wait(300);
    assert_eq!(desk.open(), [menu]);
    desk.point_at_entry(menu, SIZES);
    assert_eq!(desk.open(), [menu]);
    desk.wait(300);
    let sizes = desk.open()[0];
    assert_eq!(desk.open(), [sizes, menu]);
    assert_eq!(desk.highlighted(sizes), None);
    assert_eq!(desk.highlighted(menu), Some(SIZES));

    // The way to it leads over another entry.
    desk.point_at_entry(menu, NOTHING);
    assert_eq!(desk.highlighted(menu), Some(NOTHING));
    desk.point_at_entry(sizes, SMALL);
    assert_eq!(desk.highlighted(menu), Some(SIZES));
    desk.wait(300);
    assert_eq!(desk.open(), [sizes, menu]);
    // And beside of all entries.
    desk.point_at_entry(menu, SIZES);
    desk.session.compositor.desk.point_away(menu);
    desk.session.settle();
    desk.wait(300);
    assert_eq!(desk.open(), [sizes, menu]);
    assert_eq!(desk.highlighted(menu), Some(SIZES));
    desk.point_at_entry(sizes, SMALL);
    desk.session.compositor.desk.point_away(sizes);
    desk.session.settle();
    desk.wait(300);
    assert_eq!(desk.open(), [sizes, menu]);
    assert_eq!(desk.highlighted(menu), Some(SIZES));

    // Whoever stays on another entry does not want it any more.
    desk.point_at_entry(menu, COPY);
    desk.wait(300);
    assert_eq!(desk.open(), [menu]);
    assert_eq!(desk.highlighted(menu), Some(COPY));

    // Nobody has to wait who presses the button.
    desk.point_at_entry(menu, SIZES);
    desk.click();
    let sizes = desk.open()[0];
    assert_eq!(desk.open().len(), 2);
    desk.click();
    assert_eq!(desk.open(), [sizes, menu]);
    desk.point_at_entry(sizes, SMALL);
    desk.click();
    assert_eq!(desk.chosen(), ["small"]);
    desk.is_at_rest();

    // Somebody goes on with the keyboard before the submenu opens.
    desk.open_by_pointer();
    let menu = desk.open()[0];
    desk.point_at_entry(menu, SIZES);
    desk.press(DOWN);
    desk.wait(300);
    assert_eq!(desk.open(), [menu]);
    assert_eq!(desk.highlighted(menu), Some(NOTHING));
    desk.press(ESCAPE);

    // A menu can close while a timer runs.
    desk.open_by_pointer();
    let menu = desk.open()[0];
    desk.point_at_entry(menu, SIZES);
    desk.press(ESCAPE);
    desk.is_at_rest();
}

/// The menu shows up under it, and somebody goes on with the keyboard.
#[test]
fn a_pointer_that_nobody_uses_does_not_choose() {
    let mut desk = Desk::new();
    desk.open_by_keyboard();
    let menu = desk.open()[0];
    desk.point_at_entry(menu, REMOVE);
    assert_eq!(desk.highlighted(menu), Some(COPY));
    desk.press(DOWN);
    assert_eq!(desk.highlighted(menu), Some(SIZES));
    let y = (16 + REMOVE + 12) as f64;
    desk.session.compositor.desk.move_to(41.0, y);
    desk.session.compositor.desk.pointer().frame();
    desk.session.settle();
    assert_eq!(desk.highlighted(menu), Some(REMOVE));
}

#[test]
fn what_was_chosen_can_do_everything() {
    let mut desk = Desk::new();
    // It opens another menu, and closes the window.
    let (window, button) = (desk.window.clone(), desk.button);
    let chosen = Rc::clone(&desk.chosen);
    let again = move || {
        assert!(window.is_open());
        let next = window.clone();
        let menu = Menu::new().item("Close", move || next.close());
        let options = PopupOptions::beside(button);
        Theme::default().open_menu(&window, options, menu).unwrap();
        chosen.borrow_mut().push("again");
    };
    let options = PopupOptions {
        point: Some((5.0, 5.0)),
        takes_input: false,
        ..PopupOptions::beside(desk.button)
    };
    let menu = Menu::new().item("Again", again);
    let theme = Theme::default();
    theme.open_menu(&desk.window, options, menu).unwrap();
    desk.session.settle();
    for _ in 0..2 {
        let menu = desk.open()[0];
        // It is a menu, whatever the options say.
        let input = &desk.session.compositor.desk.surfaces[menu].input;
        assert_ne!(input.as_deref(), Some(&[][..]));
        desk.point_at_entry(menu, 4);
        desk.click();
    }
    assert_eq!(desk.chosen(), ["again"]);
    assert!(!desk.window.is_open());
    assert_eq!(Rc::strong_count(&desk.chosen), 1);
    assert_eq!(desk.open(), [0; 0]);
}

#[test]
fn a_look_that_is_not_possible_leaves_nothing() {
    let mut desk = Desk::new();
    let theme = Theme::new(Look {
        radius: f32::NAN,
        ..Look::default()
    });
    let options = PopupOptions::beside(desk.button);
    let menu = menu(&desk.chosen);
    let result = theme.open_menu(&desk.window, options, menu);
    assert!(result.is_err(), "{result:?}");
    desk.session.settle();
    assert_eq!(Rc::strong_count(&desk.chosen), 2);
    desk.is_at_rest();
}

#[test]
fn many_menus_leave_nothing_behind() {
    let mut desk = Desk::new();
    desk.press(TAB);
    let owners = Rc::strong_count(&desk.chosen);
    for round in 0..300 {
        desk.press(ENTER);
        desk.press(DOWN);
        desk.press(RIGHT);
        assert_eq!(desk.open().len(), 2);
        match round % 3 {
            0 => desk.press(ENTER),
            1 => desk.session.compositor.desk.dismiss(),
            _ => {
                desk.press(LEFT);
                desk.press(ESCAPE);
            }
        }
        desk.session.settle();
        assert_eq!(desk.open(), [0; 0]);
        desk.session.compositor.desk.surfaces.truncate(1);
    }
    assert_eq!(desk.chosen().len(), 100);
    assert_eq!(Rc::strong_count(&desk.chosen), owners);
    desk.is_at_rest();
}

/// Puts a tooltip on the button.
fn with_tooltip() -> Desk {
    let mut desk = Desk::new();
    let theme = Theme::default();
    let (window, button) = (&desk.window, desk.button);
    window
        .tree(|tree| theme.tooltip(tree, window, button, "More to do with this"))
        .unwrap();
    desk.session.settle();
    desk
}

#[test]
fn a_tooltip_waits_and_goes_away() {
    let mut desk = with_tooltip();
    desk.point_at(0, 20.0, 20.0);
    assert_eq!(desk.open(), [0; 0]);
    desk.wait(600);
    let tooltip = desk.open()[0];
    let sheet = &desk.session.compositor.desk.surfaces[tooltip];
    // The pointer goes through it, and it leaves the keyboard alone.
    assert_eq!(
        (sheet.input.as_deref(), sheet.has_grab),
        (Some(&[][..]), false)
    );
    let wakeups = desk.session.app.wakeups();
    let pause = Duration::from_millis(100);
    desk.session.app.turn(Some(pause)).unwrap();
    assert_eq!(desk.session.app.wakeups(), wakeups + 1);
    desk.point_at(0, 200.0, 150.0);
    desk.is_at_rest();

    // Too short.
    desk.point_at(0, 20.0, 20.0);
    desk.wait(100);
    desk.point_at(0, 200.0, 150.0);
    desk.is_at_rest();

    // Whoever uses the button knows it already.
    desk.point_at(0, 20.0, 20.0);
    desk.wait(600);
    assert_eq!(desk.open().len(), 1);
    desk.click();
    let menu = desk.open()[0];
    assert!(desk.session.compositor.desk.surfaces[menu].has_grab);
    assert_eq!(desk.open(), [menu]);
    desk.press(ESCAPE);
    desk.is_at_rest();
}

/// The dialog belongs to the same window as the tooltip. It is not one of the tooltip.
#[test]
fn a_dialog_stays_when_a_tooltip_goes() {
    let mut desk = with_tooltip();
    desk.point_at(0, 20.0, 20.0);
    desk.wait(600);
    assert_eq!(desk.open().len(), 1);
    let options = WindowOptions::new("A question", (100, 50));
    let dialog = desk.window.open_dialog(&options).unwrap();
    desk.session.settle();
    assert_eq!(desk.open(), [0; 0]);
    assert!(dialog.is_open());
}

#[test]
fn a_key_for_the_button_hides_its_tooltip() {
    let mut desk = with_tooltip();
    desk.press(TAB);
    desk.point_at(0, 20.0, 20.0);
    desk.wait(600);
    assert_eq!(desk.open().len(), 1);
    desk.press(LEFT);
    desk.is_at_rest();
}

/// Such as one for a right click, after somebody used the keyboard.
#[test]
fn a_menu_under_the_pointer_starts_without_a_highlight() {
    let mut desk = Desk::new();
    desk.press(TAB);
    let options = PopupOptions {
        point: Some((5.0, 5.0)),
        ..PopupOptions::beside(desk.button)
    };
    let entries = menu(&desk.chosen);
    let theme = Theme::default();
    theme.open_menu(&desk.window, options, entries).unwrap();
    desk.session.settle();
    let menu = desk.open()[0];
    assert_eq!(desk.highlighted(menu), None);
    desk.point_at_entry(menu, COPY);
    assert_eq!(desk.highlighted(menu), Some(COPY));
}

#[test]
fn a_tooltip_does_not_disturb_a_menu() {
    let mut desk = with_tooltip();
    desk.open_by_keyboard();
    let menu = desk.open();
    desk.point_at(0, 20.0, 20.0);
    desk.wait(600);
    assert_eq!(desk.open(), menu);
    desk.press(ESCAPE);
    desk.is_at_rest();
}

#[test]
fn a_tooltip_goes_with_its_element() {
    let mut desk = with_tooltip();
    for wait in [600, 100] {
        desk.window.tree(|tree| {
            let new = Theme::default().button(tree, tree.root(), "New").unwrap();
            let tooltip = Theme::default().tooltip(tree, &desk.window, new, "A new note");
            tooltip.unwrap();
            tree.remove(desk.button).unwrap();
            desk.button = new;
        });
        desk.session.settle();
        desk.point_at(0, 20.0, 20.0);
        desk.wait(wait);
        assert_eq!(desk.open().len(), usize::from(wait == 600));
    }
    desk.window.tree(|tree| tree.remove(desk.button)).unwrap();
    desk.session.settle();
    desk.is_at_rest();
}

/// For people who do not see it.
#[test]
fn menus_have_roles_and_names() {
    let desk = Desk::new();
    let options = PopupOptions::beside(desk.button);
    let menu = menu(&desk.chosen);
    let menu = Theme::default()
        .open_menu(&desk.window, options, menu)
        .unwrap();
    menu.tree(|tree: &mut Tree| -> Result<(), TreeError> {
        assert_eq!(tree.role(tree.root())?, Role::Menu);
        let rows = tree.children(tree.root())?.to_vec();
        assert_eq!(tree.role(rows[0])?, Role::MenuItem);
        assert_eq!(tree.name(rows[3])?, Some("Text size"));
        assert!(tree.is_disabled(rows[1])? && !tree.is_disabled(rows[3])?);
        assert_eq!(tree.role(rows[2])?, Role::Generic);
        Ok(())
    })
    .unwrap();
}

#[test]
fn menu_icons_and_submenu_arrows_follow_the_text_without_another_decode() {
    use wadi_ui::{Image, ImageStatus};
    let mut desk = Desk::new();
    let icon = Image::svg(
        r#"<svg viewBox="0 0 12 12"><circle cx="6" cy="6" r="5"/></svg>"#,
        Color::TRANSPARENT,
    );
    let menu = Menu::new()
        .item_with_icon("Copy", icon, || {})
        .submenu("Other", Menu::new());
    let popup = Theme::default()
        .open_menu(&desk.window, PopupOptions::beside(desk.button), menu)
        .unwrap();
    desk.session.settle();
    desk.session.app.wait_for_images();
    desk.session.settle();
    popup.tree(|tree| {
        let rows = tree.children(tree.root()).unwrap();
        for (row, at) in [(rows[0], 0), (rows[1], 2)] {
            let child = tree.children(row).unwrap()[at];
            assert_eq!(tree.role(child), Ok(Role::Image));
            assert_eq!(tree.image_status(child), Ok(ImageStatus::Ready));
        }
    });
    let menu = desk.open()[0];
    let before = desk.session.app.image_stats();
    assert_eq!(before.decoded, 2);
    // How many pixels of the first entry have the colour of its text.
    let Color { r, g, b, .. } = Look::default().on_surface;
    let dark = |desk: &Desk| {
        let sheet = &desk.session.compositor.desk.surfaces[menu];
        let pixels = sheet.screen.as_chunks::<4>().0;
        pixels[..pixels.len() / 2]
            .iter()
            .filter(|pixel| **pixel == [b, g, r, 255])
            .count()
    };
    // Most of them are in the icon, a circle of 10 pixels.
    assert!(dark(&desk) > 50);
    desk.point_at_entry(menu, COPY);
    assert_eq!(dark(&desk), 0);
    desk.point_at_entry(menu, PASTE);
    assert_eq!(desk.session.app.image_stats(), before);
}

/// A menu for a screen that has room for a few of its entries.
#[test]
fn a_menu_that_is_too_high_scrolls() {
    let mut desk = Desk::new();
    desk.session.app.reduce_motion(true);
    let entries = (0..60).map(|number| (number, Rc::clone(&desk.chosen)));
    let menu = entries.fold(Menu::new(), |menu, (number, chosen)| {
        let name = if number == 59 { "last" } else { "other" };
        menu.item(&format!("Number {number}"), pick(&chosen, name))
    });
    let options = PopupOptions::beside(desk.button);
    let theme = Theme::default();
    theme.open_menu(&desk.window, options, menu).unwrap();
    desk.session.settle();
    let menu = desk.open()[0];
    let [_, _, _, height] = desk.session.compositor.desk.surfaces[menu]
        .geometry
        .unwrap();
    assert!(height < 1200, "it is {height} high");
    // The first one is at the top, and the last one at the bottom.
    let last = height as usize - 4 - (PASTE - COPY);
    for (key, place) in [(DOWN, COPY), (END, last), (DOWN, COPY), (UP, last)] {
        desk.press(key);
        assert_eq!(desk.highlighted(menu), Some(place), "{key}");
    }
    // Another entry comes to the pointer, but the pointer was not used.
    desk.press(HOME);
    desk.point_at_entry(menu, PASTE);
    assert_eq!(desk.highlighted(menu), Some(PASTE));
    for (key, place) in [(END, last), (HOME, COPY), (UP, last)] {
        desk.press(key);
        assert_eq!(desk.highlighted(menu), Some(place), "{key}");
    }
    // Fingers do use it. Two entries and a half further up, another one is there.
    desk.session.compositor.desk.swipe(10, -70.0);
    desk.session.settle();
    let place = desk.highlighted(menu).unwrap();
    assert!(
        (PASTE - 14..=PASTE + 14).contains(&place),
        "it starts at {place}"
    );
    desk.press(END);
    desk.press(ENTER);
    assert_eq!(desk.chosen(), ["last"]);
}
