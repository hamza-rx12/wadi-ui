//! The title bar of windows that nobody else gives one.

use std::cell::Cell;

use wadi_ui_core::{
    Align, BoxStyle, Button, Color, Direction, ElementId, Event, Insets, Justify, Length, Property,
    Reply, Role, Shadow, Tree, TreeError,
};

use crate::{Look, Theme, Window, WindowState, Words};

const HEIGHT: f32 = 36.0;

/// The corners of a window that lies free.
const RADIUS: f32 = 10.0;

/// The shadow has to be wide enough to hold the window by it.
const SHADOW: Shadow = Shadow {
    x: 0.0,
    y: 4.0,
    blur: 24.0,
    color: Color::rgba(0, 0, 0, 90),
};

/// So far the pointer moves with a button down until the window follows. Otherwise nobody could
/// click twice.
const SLACK: f32 = 4.0;

impl Theme {
    /// Prepares a window for desktops that draw no title bar, such as GNOME, and returns the element
    /// for its content.
    ///
    /// Where the compositor draws one, nothing is added. Elsewhere the window gets round corners, a
    /// shadow, and a bar with its title and buttons. The bar moves the window, a double click makes it
    /// as large as the screen, and a right click shows the menu of the compositor. The shadow changes
    /// the size. All of this follows when the compositor changes its mind.
    ///
    /// The root gets the colour of a surface. The application can choose another one afterwards.
    pub fn frame(&self, tree: &mut Tree, window: &Window) -> Result<ElementId, TreeError> {
        let root = tree.root();
        let state = window.state();
        tree.set(root, Property::Direction, Direction::Column)?;
        self.bind(tree, root, Property::Background, |look| look.surface)?;
        let is_free = |state: &WindowState| {
            state.needs_frame && !state.maximized && !state.tiled && !state.fullscreen
        };
        let radius = state.map(move |state| if is_free(state) { RADIUS } else { 0.0 });
        tree.bind(root, Property::Radius, radius)?;
        tree.bind(root, Property::Clip, state.map(is_free))?;
        let shadow = state.map(move |state| match is_free(state) {
            true => SHADOW,
            false => Shadow::default(),
        });
        tree.bind(root, Property::Shadow, shadow)?;

        // A list with one row or none, so that a bar that nobody needs does not exist.
        let place = BoxStyle {
            direction: Direction::Column,
            shrink: 0.0,
            ..BoxStyle::default()
        };
        let place = tree.add(root, place)?;
        let kinds = state.map(|state| {
            let kind = (state.can_minimize, state.can_maximize);
            state.needs_frame.then_some(kind).into_iter().collect()
        });
        // The window owns this, so it must not own the window.
        let (theme, window) = (self.clone(), window.downgrade());
        tree.bind_list(
            place,
            kinds,
            |kind| *kind,
            move |tree, bar, kind| match window.upgrade() {
                Some(window) => theme.title_bar(tree, bar, &window, kind.get()),
                None => Ok(()),
            },
        )?;
        let content = BoxStyle {
            grow: 1.0,
            ..BoxStyle::default()
        };
        tree.add(root, content)
    }

    fn title_bar(
        &self,
        tree: &mut Tree,
        bar: ElementId,
        window: &Window,
        (can_minimize, can_maximize): (bool, bool),
    ) -> Result<(), TreeError> {
        let style = BoxStyle {
            height: Length::Px(HEIGHT),
            align: Align::Center,
            padding: Insets {
                left: 14.0,
                right: 6.0,
                ..Insets::default()
            },
            gap: 2.0,
            ..BoxStyle::default()
        };
        tree.set_style(bar, style)?;
        // Whoever works with the window has to see that it is the one.
        let state = window.state();
        let opacity = state.map(|state| if state.active { 1.0 } else { 0.55 });
        tree.bind(bar, Property::Opacity, opacity)?;
        let title = tree.add_label(bar, "", self.with(|look| look.text.clone()))?;
        tree.set(title, Property::Grow, 1.0)?;
        self.bind(tree, title, Property::TextColor, |look| look.on_surface)?;
        let words = window.title();
        tree.bind(title, Property::Text, move || words.get())?;

        let line = BoxStyle {
            width: Length::Px(10.0),
            height: Length::Px(1.5),
            ..BoxStyle::default()
        };
        let ink = |look: &Look| look.on_surface;
        if can_minimize {
            let button = self.window_button(tree, bar, |words| &words.minimize)?;
            let icon = tree.add(button, line)?;
            self.bind(tree, icon, Property::Background, ink)?;
            let window = window.downgrade();
            tree.on_click(button, move || {
                window.upgrade().iter().for_each(Window::minimize);
            })?;
        }
        if can_maximize {
            let button = self.window_button(tree, bar, |words| &words.maximize)?;
            let square = BoxStyle {
                width: Length::Px(10.0),
                height: Length::Px(10.0),
                border: 1.5,
                radius: 2.0,
                ..BoxStyle::default()
            };
            let icon = tree.add(button, square)?;
            self.bind(tree, icon, Property::BorderColor, ink)?;
            let window = window.downgrade();
            tree.on_click(button, move || {
                window.upgrade().iter().for_each(change_size);
            })?;
        }
        let button = self.window_button(tree, bar, |words| &words.close)?;
        // Two lines, one inside of the other, so that they have the same middle.
        let length = Length::Px(12.0);
        let cross = tree.add(
            button,
            BoxStyle {
                width: length,
                rotation: 45.0,
                ..line
            },
        )?;
        let other = tree.add(
            cross,
            BoxStyle {
                width: length,
                rotation: 90.0,
                ..line
            },
        )?;
        self.bind(tree, cross, Property::Background, ink)?;
        self.bind(tree, other, Property::Background, ink)?;
        let weak = window.downgrade();
        tree.on_click(button, move || {
            weak.upgrade().iter().for_each(Window::ask_to_close);
        })?;

        let weak = window.downgrade();
        let pressed = Cell::new(None);
        tree.on_event(bar, move |event| {
            let Some(window) = weak.upgrade() else {
                return Reply::Pass;
            };
            match event {
                Event::Press(Button::Primary, at) => pressed.set(Some((at.x, at.y))),
                Event::Move(at) => {
                    let far = |(x, y): (f32, f32)| (at.x - x).hypot(at.y - y) > SLACK;
                    if pressed.get().is_some_and(far) {
                        pressed.set(None);
                        window.start_move();
                    }
                }
                Event::Release(Button::Primary, _) | Event::Cancel => pressed.set(None),
                Event::DoubleClick if can_maximize => change_size(&window),
                // The bar begins at the corner of the window.
                Event::Press(Button::Secondary, at) => window.show_window_menu(at.x, at.y),
                _ => return Reply::Pass,
            }
            Reply::Stop
        })
    }

    fn window_button(
        &self,
        tree: &mut Tree,
        bar: ElementId,
        name: impl Fn(&Words) -> &str + 'static,
    ) -> Result<ElementId, TreeError> {
        let style = BoxStyle {
            width: Length::Px(26.0),
            height: Length::Px(26.0),
            shrink: 0.0,
            align: Align::Center,
            justify: Justify::Center,
            radius: 13.0,
            ..BoxStyle::default()
        };
        let button = tree.add(bar, style)?;
        tree.set_role(button, Role::Button)?;
        self.bind(tree, button, Property::Name, move |look| {
            name(&look.words).to_owned()
        })?;
        let states = tree.states(button)?;
        let color = self.map(move |look| {
            let a = match states.get() {
                states if states.pressed => 60,
                states if states.hovered => 30,
                _ => 0,
            };
            Color {
                a,
                ..look.on_surface
            }
        });
        tree.bind(button, Property::Background, color)?;
        // It neither moves the window nor changes its size.
        tree.on_event(button, |event| match event {
            Event::Press(Button::Primary, _) | Event::DoubleClick => Reply::Stop,
            _ => Reply::Pass,
        })?;
        Ok(button)
    }
}

/// As large as the screen, or as it was before.
fn change_size(window: &Window) {
    let is_large = window.state().with(|state| state.maximized);
    window.set_maximized(!is_large);
}
