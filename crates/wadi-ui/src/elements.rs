//! A button, a switch and a slider.
//!
//! They use nothing that an application could not use too, so they are also examples of how to
//! make others.

use std::cell::Cell;
use std::ops::RangeInclusive;
use std::time::Duration;

use wadi_ui_core::{
    Align, BoxStyle, Button, Color, Cursor, Direction, ElementId, Event, Insets, Justify, KeyCode,
    Length, Modifiers, Motion, Property, Reply, Role, Shadow, Signal, States, TextStyle, Tree,
    TreeError,
};

/// The diameter of the round part of a slider.
const KNOB: f32 = 16.0;

/// How the ready-made elements look. Everything else follows from these few values.
///
/// ```
/// # use wadi_ui::{App, Headless, Viewport};
/// # let app = App::without_system_fonts();
/// # let mut ui = Headless::new(&app, Viewport::new(300, 200, 1.0)?);
/// # let tree = ui.tree_mut();
/// use wadi_ui::Look;
///
/// let volume = app.signal(0.5);
/// let look = Look::default();
/// let mute = look.button(tree, tree.root(), "Mute")?;
/// let slider = look.slider(tree, tree.root(), "Volume", &volume, 0.0..=1.0)?;
/// tree.on_click(mute, move || volume.set(0.0))?;
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    /// Buttons, and whatever is turned on.
    pub accent: Color,
    /// What is on top of that, such as the label of a button.
    pub on_accent: Color,
    /// Whatever is turned off.
    pub track: Color,
    /// The radius of the corners of a button and of a menu.
    pub radius: f32,
    /// Menus. A tooltip has it as the colour of its text.
    pub surface: Color,
    /// What is on top of that. A tooltip has it behind its text.
    pub on_surface: Color,
    /// The shadow of a menu.
    pub shadow: Shadow,
    /// The label of a button. Menus and tooltips use it too, but with a normal weight. The
    /// colour is one of those above.
    pub text: TextStyle,
    /// How a switch gets to its other side.
    pub motion: Motion,
}

impl Default for Look {
    fn default() -> Self {
        Self {
            accent: Color::rgb(38, 110, 230),
            on_accent: Color::rgb(255, 255, 255),
            track: Color::rgb(176, 178, 184),
            radius: 8.0,
            surface: Color::rgb(255, 255, 255),
            on_surface: Color::rgb(36, 38, 44),
            shadow: Shadow {
                x: 0.0,
                y: 4.0,
                blur: 16.0,
                color: Color::rgba(0, 0, 0, 70),
            },
            text: TextStyle {
                size: 13.0,
                weight: 600,
                max_lines: Some(1),
                ..TextStyle::default()
            },
            motion: Motion::spring(Duration::from_millis(250), 0.0),
        }
    }
}

impl Look {
    /// Adds something to press. Say what it does with [`Tree::on_click`].
    pub fn button(
        &self,
        tree: &mut Tree,
        parent: ElementId,
        label: &str,
    ) -> Result<ElementId, TreeError> {
        let style = BoxStyle {
            align: Align::Center,
            justify: Justify::Center,
            padding: Insets::symmetric(12.0, 6.0),
            radius: self.radius,
            ..BoxStyle::default()
        };
        control(
            tree,
            parent,
            style,
            (Role::Button, label),
            |tree, button| {
                tree.set_cursor(button, Some(Cursor::Pointer))?;
                let (rest, over) = (self.accent, self.on_accent);
                let states = tree.states(button)?;
                tree.bind(
                    button,
                    Property::Background,
                    states.map(move |states| react(rest, over, states)),
                )?;
                let text = TextStyle {
                    color: self.on_accent,
                    ..self.text.clone()
                };
                tree.add_label(button, label, text).map(drop)
            },
        )
    }

    /// Adds something that turns a value on and off. The name is for people who do not see it.
    pub fn switch(
        &self,
        tree: &mut Tree,
        parent: ElementId,
        name: &str,
        value: &Signal<bool>,
    ) -> Result<ElementId, TreeError> {
        let style = BoxStyle {
            width: Length::Px(38.0),
            height: Length::Px(22.0),
            shrink: 0.0,
            padding: Insets::all(3.0),
            radius: 11.0,
            ..BoxStyle::default()
        };
        control(tree, parent, style, (Role::Switch, name), |tree, switch| {
            tree.set_cursor(switch, Some(Cursor::Pointer))?;
            let states = tree.states(switch)?;
            let (on, off, over) = (self.accent, self.track, self.on_accent);
            let is_on = value.clone();
            tree.bind(switch, Property::Background, move || {
                let rest = if is_on.get() { on } else { off };
                react(rest, over, &states.get())
            })?;
            let side = |is_on: &bool| if *is_on { Justify::End } else { Justify::Start };
            tree.bind(switch, Property::Justify, value.map(side))?;
            let knob = tree.add(switch, round(16.0, self.on_accent))?;
            // After the first values, so that it does not move when it appears.
            tree.animate_place(knob, self.motion)?;
            tree.animate(switch, Property::Background, self.motion)?;
            let value = value.clone();
            tree.on_click(switch, move || value.update(|is_on| *is_on = !*is_on))
        })
    }

    /// Adds something to choose a number with, by dragging or with the arrow keys. The name is
    /// for people who do not see it.
    ///
    /// It is 160 pixels wide, until [`Property::Width`] or [`Property::Grow`] says otherwise.
    pub fn slider(
        &self,
        tree: &mut Tree,
        parent: ElementId,
        name: &str,
        value: &Signal<f64>,
        range: RangeInclusive<f64>,
    ) -> Result<ElementId, TreeError> {
        let style = BoxStyle {
            width: Length::Px(160.0),
            height: Length::Px(22.0),
            align: Align::Center,
            radius: 6.0,
            ..BoxStyle::default()
        };
        control(tree, parent, style, (Role::Slider, name), |tree, slider| {
            let share = {
                let range = range.clone();
                move |value: &f64| share(*value, &range)
            };
            let part = |background| BoxStyle {
                height: Length::Px(4.0),
                radius: 2.0,
                background,
                ..BoxStyle::default()
            };
            // The parts beside the knob take what is left, so nobody has to know the width.
            let before = tree.add(slider, part(self.accent))?;
            tree.bind(before, Property::Grow, value.map(share.clone()))?;
            let knob = tree.add(slider, round(KNOB, self.accent))?;
            let after = tree.add(slider, part(self.track))?;
            let rest = {
                let share = share.clone();
                move |value: &f64| 1.0 - share(value)
            };
            tree.bind(after, Property::Grow, value.map(rest))?;
            let states = tree.states(slider)?;
            let (rest, over) = (self.accent, self.on_accent);
            tree.bind(
                knob,
                Property::Background,
                states.map(move |states| react(rest, over, states)),
            )?;
            let value = value.clone();
            // How far from the middle of the knob somebody holds it.
            let held = Cell::new(None);
            tree.on_event(slider, move |event| {
                let room = |width: f32| (width - KNOB).max(1.0);
                let middle = |width| KNOB / 2.0 + value.with(&share) * room(width);
                match event {
                    Event::Press(Button::Primary, at) => {
                        let from_middle = at.x - middle(at.width);
                        let is_on_knob = from_middle.abs() <= KNOB / 2.0;
                        held.set(Some(if is_on_knob { from_middle } else { 0.0 }));
                    }
                    Event::Release(Button::Primary, _) | Event::Cancel => held.set(None),
                    Event::Move(_) if held.get().is_some() => {}
                    Event::KeyDown(press) if press.modifiers == Modifiers::NONE => {
                        let now = f64::from(value.with(&share));
                        let new = match press.key.code {
                            KeyCode::Left | KeyCode::Down => now - 0.05,
                            KeyCode::Right | KeyCode::Up => now + 0.05,
                            KeyCode::PageDown => now - 0.2,
                            KeyCode::PageUp => now + 0.2,
                            KeyCode::Home => 0.0,
                            KeyCode::End => 1.0,
                            _ => return Reply::Pass,
                        };
                        value.set(at_share(new, &range));
                        return Reply::Stop;
                    }
                    _ => return Reply::Pass,
                }
                if let (Some(offset), Event::Press(_, at) | Event::Move(at)) = (held.get(), event) {
                    let share = (at.x - offset - KNOB / 2.0) / room(at.width);
                    value.set(at_share(share.into(), &range));
                }
                Reply::Stop
            })
        })
    }
}

/// Adds an element that the pointer and the keyboard can use. If it cannot be finished, nothing
/// of it stays.
fn control(
    tree: &mut Tree,
    parent: ElementId,
    style: BoxStyle,
    (role, name): (Role, &str),
    finish: impl FnOnce(&mut Tree, ElementId) -> Result<(), TreeError>,
) -> Result<ElementId, TreeError> {
    let style = BoxStyle {
        direction: Direction::Row,
        ..style
    };
    let element = tree.add(parent, style)?;
    let set_up = || {
        tree.set_role(element, role)?;
        tree.set_name(element, Some(name))?;
        tree.set_focusable(element, true)?;
        let states = tree.states(element)?;
        let opacity = states.map(|states| if states.disabled { 0.45 } else { 1.0 });
        tree.bind(element, Property::Opacity, opacity)?;
        finish(tree, element)
    };
    if let Err(error) = set_up() {
        tree.remove(element)?;
        return Err(error);
    }
    Ok(element)
}

fn round(size: f32, background: Color) -> BoxStyle {
    BoxStyle {
        width: Length::Px(size),
        height: Length::Px(size),
        shrink: 0.0,
        radius: size / 2.0,
        background,
        ..BoxStyle::default()
    }
}

/// A little of the colour that is on top shows that something can be pressed, and is.
fn react(rest: Color, over: Color, states: &States) -> Color {
    let amount = match (states.disabled, states.pressed, states.hovered) {
        (true, ..) => 0,
        (_, true, true) => 28,
        (_, false, false) => 0,
        _ => 14,
    };
    let mix = |from: u8, to: u8| {
        let sum = u32::from(from) * (100 - amount) + u32::from(to) * amount;
        (sum / 100) as u8
    };
    Color {
        r: mix(rest.r, over.r),
        g: mix(rest.g, over.g),
        b: mix(rest.b, over.b),
        a: rest.a,
    }
}

/// Where a value is in its range, from 0 to 1. A range without an inside has everything at 0.
fn share(value: f64, range: &RangeInclusive<f64>) -> f32 {
    let share = (value - range.start()) / (range.end() - range.start());
    if share.is_finite() {
        share.clamp(0.0, 1.0) as f32
    } else {
        0.0
    }
}

fn at_share(share: f64, range: &RangeInclusive<f64>) -> f64 {
    let share = share.clamp(0.0, 1.0);
    // Written like this, the ends are exact.
    range.start() * (1.0 - share) + range.end() * share
}
