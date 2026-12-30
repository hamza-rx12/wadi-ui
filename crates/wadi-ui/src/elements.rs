//! A button, a switch, a slider, a text field and a scrollbar.
//!
//! They use nothing that an application could not use too, so they are also examples of how to
//! make others.

use std::borrow::Cow;
use std::cell::Cell;
use std::ops::RangeInclusive;
use std::rc::Rc;
use std::time::Duration;

use wadi_ui_core::{
    Align, BoxStyle, Button, Color, Cursor, Derived, Direction, ElementId, Event, Field, Insets,
    Justify, KeyCode, Length, Modifiers, Motion, Offset, Property, Reply, Role, Scrolled, Setting,
    Shadow, Signal, States, TextStyle, Tree, TreeError,
};

/// The diameter of the round part of a slider.
const KNOB: f32 = 16.0;

/// How far an arrow key moves it, as a part of the whole.
const STEP: f64 = 0.05;

/// The width of the thumb of a scrollbar, and its least height, so that somebody can hold it.
const THUMB: (f32, f32) = (6.0, 24.0);

/// The space beside it. The line around an element with the focus fits into the first one.
const BESIDE_THUMB: (f32, f32) = (4.0, 2.0);

/// How the ready-made elements look. Everything else follows from these few values. A [`Theme`]
/// makes the elements.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    /// Buttons, and whatever is turned on.
    pub accent: Color,
    /// What is on top of that, such as the label of a button.
    pub on_accent: Color,
    /// Whatever is turned off.
    pub track: Color,
    /// The radius of the corners of a button, a field and a menu.
    pub radius: f32,
    /// Menus and fields. A tooltip has it as the colour of its text.
    pub surface: Color,
    /// What is on top of that. A tooltip has it behind its text.
    pub on_surface: Color,
    /// The shadow of a menu.
    pub shadow: Shadow,
    /// The label of a button. Menus, fields and tooltips use it too, but with a normal weight. The
    /// colour is one of those above.
    pub text: TextStyle,
    /// How a switch gets to its other side.
    pub motion: Motion,
    /// What the library says itself. Set these to the language of the application.
    pub words: Words,
}

/// The words of the library. Nobody sees them, but a screen reader reads them.
#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(missing_docs)]
pub struct Words {
    pub close: Cow<'static, str>,
    pub maximize: Cow<'static, str>,
    pub minimize: Cow<'static, str>,
}

impl Default for Words {
    fn default() -> Self {
        Self {
            close: "Close".into(),
            maximize: "Maximize".into(),
            minimize: "Minimize".into(),
        }
    }
}

/// The colours as functions, for [`Element`](crate::Element): `label.color(Look::accent)`.
impl Look {
    /// See the field [`accent`](Self::accent).
    pub fn accent(&self) -> Color {
        self.accent
    }

    /// See the field [`on_accent`](Self::on_accent).
    pub fn on_accent(&self) -> Color {
        self.on_accent
    }

    /// See the field [`track`](Self::track).
    pub fn track(&self) -> Color {
        self.track
    }

    /// See the field [`surface`](Self::surface).
    pub fn surface(&self) -> Color {
        self.surface
    }

    /// See the field [`on_surface`](Self::on_surface).
    pub fn on_surface(&self) -> Color {
        self.on_surface
    }
}

impl Default for Look {
    fn default() -> Self {
        Self::light()
    }
}

impl Look {
    /// Dark text on a light window.
    pub fn light() -> Self {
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
            words: Words::default(),
        }
    }

    /// Light text on a dark window.
    pub fn dark() -> Self {
        Self {
            accent: Color::rgb(52, 114, 228),
            track: Color::rgb(98, 101, 110),
            surface: Color::rgb(38, 40, 46),
            on_surface: Color::rgb(228, 230, 235),
            shadow: Shadow {
                color: Color::rgba(0, 0, 0, 150),
                ..Self::light().shadow
            },
            ..Self::light()
        }
    }
}

impl Look {
    /// The same look for people who need more contrast: the text is black or white, and what is behind a label
    /// or beside the surface is far enough from it.
    #[must_use]
    pub fn with_more_contrast(self) -> Self {
        let black = Color {
            r: 0,
            g: 0,
            b: 0,
            ..self.on_surface
        };
        let white = Color::rgb(255, 255, 255);
        let is_better = contrast(black, self.surface) > contrast(white, self.surface);
        Self {
            on_surface: if is_better { black } else { white },
            // As much as is wanted for text, and for the parts of controls.
            accent: away_from(self.accent, self.on_accent, 7.0),
            track: away_from(self.track, self.surface, 4.5),
            ..self
        }
    }
}

/// How much two opaque colours differ for the eye, from 1 to 21. This is the formula of the Web Content
/// Accessibility Guidelines.
fn contrast(one: Color, other: Color) -> f32 {
    let light = |color: Color| {
        let linear = |part: u8| match f32::from(part) / 255.0 {
            part if part <= 0.04045 => part / 12.92,
            part => ((part + 0.055) / 1.055).powf(2.4),
        };
        0.2126 * linear(color.r) + 0.7152 * linear(color.g) + 0.0722 * linear(color.b) + 0.05
    };
    let (one, other) = (light(one), light(other));
    one.max(other) / one.min(other)
}

/// The nearest shade of a colour with so much contrast to another one, or black or white.
fn away_from(color: Color, other: Color, wanted: f32) -> Color {
    let black = Color::rgb(0, 0, 0);
    let is_dark = contrast(color, black) < contrast(other, black);
    let end = if is_dark { 0 } else { 255 };
    let shade = |step: u32| {
        let part = |part: u8| ((u32::from(part) * (20 - step) + end * step) / 20) as u8;
        Color {
            r: part(color.r),
            g: part(color.g),
            b: part(color.b),
            ..color
        }
    };
    let mut shades = (0..20).map(shade);
    let found = shades.find(|shade| contrast(*shade, other) >= wanted);
    found.unwrap_or(shade(20))
}

/// Makes the ready-made elements, all in one [`Look`]. A clone makes the same.
///
/// The look can be a signal, or follow from one. The colours of every element then follow it, for example from light to
/// dark. The rest of the look is as it was when the element was made.
///
/// ```
/// # use wadi_ui::{App, Headless, Viewport};
/// # let app = App::without_system_fonts();
/// # let mut ui = Headless::new(&app, Viewport::new(300, 200, 1.0)?);
/// # let tree = ui.tree_mut();
/// use wadi_ui::{Look, Theme};
///
/// let look = app.signal(Look::light());
/// let theme = Theme::following(&look);
/// let volume = app.signal(0.5);
/// let mute = theme.button(tree, tree.root(), "Mute")?;
/// let slider = theme.slider(tree, tree.root(), "Volume", &volume, 0.0..=1.0)?;
/// tree.on_click(mute, move || volume.set(0.0))?;
/// look.set(Look::dark());
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Debug)]
pub struct Theme(Source);

#[derive(Clone, Debug)]
enum Source {
    Fixed(Rc<Look>),
    Live(Derived<Look>),
}

impl Default for Theme {
    fn default() -> Self {
        Self::new(Look::default())
    }
}

impl Theme {
    /// A look that stays as it is.
    pub fn new(look: Look) -> Self {
        Self(Source::Fixed(Rc::new(look)))
    }

    /// A look that can change.
    pub fn following(look: impl Into<Derived<Look>>) -> Self {
        Self(Source::Live(look.into()))
    }

    /// Reads the look. A binding that does this follows it.
    pub fn with<R>(&self, read: impl FnOnce(&Look) -> R) -> R {
        match &self.0 {
            Source::Fixed(look) => read(look),
            Source::Live(look) => look.with(read),
        }
    }

    /// Makes a value from the look. This is for [`Tree::bind`].
    pub fn map<R>(&self, read: impl Fn(&Look) -> R + 'static) -> impl Fn() -> R + 'static {
        let theme = self.clone();
        move || theme.with(&read)
    }

    /// Gives an element a value from the look, and keeps it up to date if the look can change.
    #[track_caller]
    pub fn bind<T: 'static>(
        &self,
        tree: &mut Tree,
        element: ElementId,
        property: Property<T>,
        read: impl Fn(&Look) -> T + 'static,
    ) -> Result<(), TreeError> {
        match &self.0 {
            Source::Fixed(look) => tree.set(element, property, read(look)),
            Source::Live(_) => tree.bind(element, property, self.map(read)),
        }
    }

    /// A colour from the look that also shows how somebody uses an element.
    fn reaction(
        &self,
        states: &Derived<States>,
        rest: impl Fn(&Look) -> Color + 'static,
        over: impl Fn(&Look) -> Color + 'static,
    ) -> impl Fn() -> Color + 'static {
        let states = states.clone();
        self.map(move |look| react(rest(look), over(look), &states.get()))
    }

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
            radius: self.with(|look| look.radius),
            ..BoxStyle::default()
        };
        control(
            tree,
            parent,
            style,
            (Role::Button, label),
            |tree, button| {
                tree.set_cursor(button, Some(Cursor::Pointer))?;
                let states = tree.states(button)?;
                let color = self.reaction(&states, |look| look.accent, |look| look.on_accent);
                tree.bind(button, Property::Background, color)?;
                let text = self.with(|look| look.text.clone());
                let label = tree.add_label(button, label, text)?;
                self.bind(tree, label, Property::TextColor, |look| look.on_accent)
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
            let is_on = value.clone();
            let rest = move |look: &Look| if is_on.get() { look.accent } else { look.track };
            let color = self.reaction(&states, rest, |look| look.on_accent);
            tree.bind(switch, Property::Background, color)?;
            tree.bind(switch, Property::Setting, value.map(|on| Setting::On(*on)))?;
            let side = |is_on: &bool| if *is_on { Justify::End } else { Justify::Start };
            tree.bind(switch, Property::Justify, value.map(side))?;
            let knob = tree.add(switch, round(16.0))?;
            self.bind(tree, knob, Property::Background, |look| look.on_accent)?;
            // After the first values, so that it does not move when it appears.
            let motion = self.with(|look| look.motion);
            tree.animate_place(knob, motion)?;
            tree.animate(switch, Property::Background, motion)?;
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
            let part = BoxStyle {
                height: Length::Px(4.0),
                radius: 2.0,
                ..BoxStyle::default()
            };
            // The parts beside the knob take what is left, so nobody has to know the width.
            let before = tree.add(slider, part)?;
            self.bind(tree, before, Property::Background, |look| look.accent)?;
            tree.bind(before, Property::Grow, value.map(share.clone()))?;
            let knob = tree.add(slider, round(KNOB))?;
            let after = tree.add(slider, part)?;
            self.bind(tree, after, Property::Background, |look| look.track)?;
            let rest = {
                let share = share.clone();
                move |value: &f64| 1.0 - share(value)
            };
            tree.bind(after, Property::Grow, value.map(rest))?;
            let states = tree.states(slider)?;
            let color = self.reaction(&states, |look| look.accent, |look| look.on_accent);
            tree.bind(knob, Property::Background, color)?;
            let setting = {
                let range = range.clone();
                move |now: &f64| Setting::Number {
                    now: *now,
                    min: *range.start(),
                    max: *range.end(),
                    step: (range.end() - range.start()) * STEP,
                }
            };
            tree.bind(slider, Property::Setting, value.map(setting))?;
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
                    Event::Set(new) => {
                        value.set(new.clamp(*range.start(), *range.end()));
                        return Reply::Stop;
                    }
                    Event::KeyDown(press) if press.modifiers == Modifiers::NONE => {
                        let now = f64::from(value.with(&share));
                        let new = match press.key.code {
                            KeyCode::Left | KeyCode::Down => now - STEP,
                            KeyCode::Right | KeyCode::Up => now + STEP,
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

    /// Adds a line of text to write. The name is for people who do not see it. The colours in the
    /// options have no effect, because they follow from this look.
    ///
    /// See [`Tree::add_field`] for what happens with the keys.
    pub fn field(
        &self,
        tree: &mut Tree,
        parent: ElementId,
        name: &str,
        text: &Signal<String>,
        options: Field,
    ) -> Result<ElementId, TreeError> {
        let style = self.with(|look| TextStyle {
            weight: 400,
            ..look.text.clone()
        });
        let field = tree.add_field(parent, text, style, Field::default())?;
        let set_up = || {
            tree.set_name(field, Some(name))?;
            let style = BoxStyle {
                padding: Insets::symmetric(9.0, 5.0),
                border: 1.0,
                radius: self.with(|look| look.radius),
                ..BoxStyle::default()
            };
            tree.set_style(field, style)?;
            self.bind(tree, field, Property::Background, |look| look.surface)?;
            self.bind(tree, field, Property::TextColor, |look| look.on_surface)?;
            let faded = |color: Color, a: u8| Color { a, ..color };
            self.bind(tree, field, Property::Field, move |look| Field {
                placeholder_color: faded(look.on_surface, 140),
                selection_color: faded(look.accent, 80),
                ..options.clone()
            })?;
            let states = tree.states(field)?;
            let opacity = states.map(|states| if states.disabled { 0.45 } else { 1.0 });
            tree.bind(field, Property::Opacity, opacity)?;
            let border = self.map(move |look| match states.get() {
                states if states.focused => look.accent,
                states => react(look.track, look.on_surface, &states),
            });
            tree.bind(field, Property::BorderColor, border)
        };
        if let Err(error) = set_up() {
            tree.remove(field)?;
            return Err(error);
        }
        Ok(field)
    }

    /// Adds a bar that shows where an element is scrolled to, and that can be dragged. Put it beside
    /// the element, into the same row. It cannot be seen if there is nothing to scroll.
    ///
    /// The element scrolls already, see [`Tree::set_scrollable`] and [`Tree::bind_long_list`]. This
    /// binds [`Property::ScrollPosition`] of it.
    pub fn scrollbar(
        &self,
        tree: &mut Tree,
        parent: ElementId,
        area: ElementId,
    ) -> Result<ElementId, TreeError> {
        let place = tree.scrolled(area)?;
        // Where somebody put the thumb. The number makes the same place something new after each press.
        let wanted = tree.runtime().signal(None::<(f32, u32)>);
        let bar = BoxStyle {
            width: Length::Px(BESIDE_THUMB.0 + THUMB.0 + BESIDE_THUMB.1),
            shrink: 0.0,
            direction: Direction::Column,
            padding: Insets {
                left: BESIDE_THUMB.0,
                right: BESIDE_THUMB.1,
                ..Insets::default()
            },
            ..BoxStyle::default()
        };
        let bar = tree.add(parent, bar)?;
        let set_up = || {
            tree.set_role(bar, Role::Scrollbar)?;
            let position = wanted.map(|wanted| wanted.map(|(position, _)| position));
            tree.bind(area, Property::ScrollPosition, position)?;
            let style = BoxStyle {
                radius: THUMB.0 / 2.0,
                shrink: 0.0,
                ..BoxStyle::default()
            };
            let knob = tree.add(bar, style)?;
            tree.bind(
                knob,
                Property::Height,
                place.map(|place| Length::Px(thumb(place))),
            )?;
            let opacity = place.map(|place| if place.page < 1.0 { 1.0 } else { 0.0 });
            tree.bind(knob, Property::Opacity, opacity)?;
            let offset = place.map(|place| Offset {
                x: 0.0,
                y: place.position * (place.height - thumb(place)),
            });
            tree.bind(knob, Property::Offset, offset)?;
            let states = tree.states(bar)?;
            let color = self.reaction(&states, |look| look.track, |look| look.on_surface);
            tree.bind(knob, Property::Background, color)?;
            // How far from the top of the thumb somebody holds it.
            let grip = Cell::new(None);
            let presses = Cell::new(0_u32);
            tree.on_event(bar, move |event| {
                let place = place.get();
                let (height, room) = (thumb(&place), place.height - thumb(&place));
                match event {
                    Event::Press(Button::Primary, _) if place.page >= 1.0 => return Reply::Pass,
                    Event::Press(Button::Primary, at) => {
                        let from_top = at.y - place.position * room;
                        let is_on_thumb = (0.0..=height).contains(&from_top);
                        grip.set(Some(if is_on_thumb { from_top } else { height / 2.0 }));
                        presses.set(presses.get().wrapping_add(1));
                    }
                    Event::Move(_) if grip.get().is_some() => {}
                    Event::Release(Button::Primary, _) | Event::Cancel => grip.set(None),
                    _ => return Reply::Pass,
                }
                if let (Some(grip), Event::Press(_, at) | Event::Move(at)) = (grip.get(), event) {
                    let position = (at.y - grip) / room.max(1.0);
                    wanted.set(Some((position.clamp(0.0, 1.0), presses.get())));
                }
                Reply::Stop
            })
        };
        if let Err(error) = set_up() {
            tree.remove(bar)?;
            return Err(error);
        }
        Ok(bar)
    }
}

/// How high the thumb of a scrollbar is.
fn thumb(place: &Scrolled) -> f32 {
    (place.height * place.page).max(THUMB.1).min(place.height)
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

fn round(size: f32) -> BoxStyle {
    BoxStyle {
        width: Length::Px(size),
        height: Length::Px(size),
        shrink: 0.0,
        radius: size / 2.0,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn more_contrast_is_enough_contrast() {
        let (black, white) = (Color::rgb(0, 0, 0), Color::rgb(255, 255, 255));
        assert!((contrast(black, white) - 21.0).abs() < 0.01);
        assert_eq!(contrast(white, white), 1.0);
        for look in [Look::light(), Look::dark()] {
            let new = look.clone().with_more_contrast();
            assert!(contrast(new.on_surface, new.surface) >= 12.0, "{new:?}");
            assert!(contrast(new.accent, new.on_accent) >= 7.0, "{new:?}");
            assert!(contrast(new.track, new.surface) >= 4.5, "{new:?}");
            // It is still the same colour, only another shade.
            assert!(new.accent.b > new.accent.r.max(new.accent.g));
            assert_eq!(new.clone().with_more_contrast(), new);
        }
    }
}
