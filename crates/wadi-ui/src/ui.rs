//! A short way to write an interface.
//!
//! It only calls the functions of [`Tree`] and [`Theme`], one after the other, and keeps nothing. So it
//! runs once, and what it makes is the same as if somebody had called them.

use std::fmt;
use std::hash::Hash;
use std::ops::{Deref, RangeInclusive};
use std::panic::Location;

use wadi_ui_core::{
    Align, Animate, BoxStyle, Color, Content, Cursor, Derived, Direction, ElementId, Event, Field,
    FocusRing, FontFamily, Image, Insets, Justify, KeyCode, Kinds, Length, Modifiers, Motion,
    Offset, Property, Reply, Role, Setting, Shadow, Shortcut, Signal, States, TextAlign, TextStyle,
    Tree, TreeError,
};

use crate::{Headless, Look, Theme, Window};

/// Why an interface could not be built, and which line asked for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BuildError {
    /// What is wrong.
    pub why: TreeError,
    /// The line of the application.
    pub at: &'static Location<'static>,
}

impl fmt::Display for BuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}, at {}", self.why, self.at)
    }
}

impl std::error::Error for BuildError {}

/// Adds elements to one place in the tree, in the order in which they are called.
///
/// It is there while an interface is built, and that happens once. What should change later follows a
/// [`Signal`]: every value of an [`Element`] can be one.
///
/// ```
/// use wadi_ui::{App, Headless, Theme, Viewport};
///
/// let app = App::new();
/// let count = app.signal(0);
/// let mut page = Headless::new(&app, Viewport::new(300, 200, 1.0)?);
/// page.build(&Theme::default(), |ui| {
///     ui.column().padding(20).gap(8).children(|ui| {
///         ui.label(count.map(|n| format!("{n} clicks"))).font_size(20);
///         ui.button("More").on_click(count.updater(|n| *n += 1));
///     });
/// })?;
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
///
/// If something fails, the rest is skipped, and [`Window::build`] returns the first error with its
/// line. So nothing here returns a `Result`.
///
/// Everything else that a [`Tree`] can do is there too, see [`Element::with`].
pub struct Ui<'a> {
    tree: &'a mut Tree,
    parent: ElementId,
    theme: &'a Theme,
    failure: &'a mut Option<BuildError>,
}

impl Ui<'_> {
    /// Builds something inside of an element.
    pub fn build(
        tree: &mut Tree,
        parent: ElementId,
        theme: &Theme,
        build: impl FnOnce(&mut Ui<'_>),
    ) -> Result<(), BuildError> {
        let mut failure = None;
        build(&mut Ui {
            tree,
            parent,
            theme,
            failure: &mut failure,
        });
        failure.map_or(Ok(()), Err)
    }

    /// What the elements look like.
    pub fn theme(&self) -> &Theme {
        self.theme
    }

    #[track_caller]
    fn attempt<R>(
        &mut self,
        what: impl FnOnce(&mut Tree, &Theme, ElementId) -> Result<R, TreeError>,
    ) -> Option<R> {
        if self.failure.is_some() {
            return None;
        }
        let made = what(self.tree, self.theme, self.parent);
        self.check(made)
    }

    /// Remembers the first error, with the line of the application.
    #[track_caller]
    fn check<R>(&mut self, made: Result<R, TreeError>) -> Option<R> {
        let at = Location::caller();
        match made {
            Ok(made) => Some(made),
            Err(why) => {
                *self.failure = Some(BuildError { why, at });
                None
            }
        }
    }

    /// Adds an element that something else makes, such as a function of the application.
    #[track_caller]
    pub fn add(
        &mut self,
        make: impl FnOnce(&mut Tree, &Theme, ElementId) -> Result<ElementId, TreeError>,
    ) -> Element<'_> {
        // After a failure nothing is changed any more, so it does not matter which one this is.
        let element = self.attempt(make).unwrap_or(self.parent);
        Element {
            ui: Ui {
                tree: self.tree,
                parent: element,
                theme: self.theme,
                failure: self.failure,
            },
        }
    }

    /// Adds a box whose children follow each other to the right.
    #[track_caller]
    pub fn row(&mut self) -> Element<'_> {
        self.add(|tree, _, parent| tree.add(parent, BoxStyle::default()))
    }

    /// Adds a box whose children follow each other down.
    #[track_caller]
    pub fn column(&mut self) -> Element<'_> {
        let style = BoxStyle {
            direction: Direction::Column,
            ..BoxStyle::default()
        };
        self.add(|tree, _, parent| tree.add(parent, style))
    }

    /// Adds free space that takes what the others leave.
    #[track_caller]
    pub fn space(&mut self) -> Element<'_> {
        let style = BoxStyle {
            grow: 1.0,
            ..BoxStyle::default()
        };
        self.add(|tree, _, parent| tree.add(parent, style))
    }

    /// Adds text, in the colour and the size of the look.
    #[track_caller]
    pub fn label<K>(&mut self, text: impl Value<String, K>) -> Element<'_> {
        self.add(|tree, theme, parent| {
            let style = theme.with(|look| TextStyle {
                weight: 400,
                max_lines: None,
                ..look.text.clone()
            });
            tree.add_label(parent, "", style)
        })
        .set(Property::Text, text)
        .color(Look::on_surface)
    }

    /// Adds a picture. Give it a size.
    #[track_caller]
    pub fn image(&mut self, image: Image) -> Element<'_> {
        self.add(|tree, _, parent| tree.add_image(parent, image, BoxStyle::default()))
    }

    /// Adds something to press, see [`Theme::button`].
    #[track_caller]
    pub fn button(&mut self, label: &str) -> Element<'_> {
        self.add(|tree, theme, parent| theme.button(tree, parent, label))
    }

    /// Adds something that turns a value on and off, see [`Theme::switch`].
    #[track_caller]
    pub fn switch(&mut self, name: &str, value: &Signal<bool>) -> Element<'_> {
        self.add(|tree, theme, parent| theme.switch(tree, parent, name, value))
    }

    /// Adds something to choose a number with, see [`Theme::slider`].
    #[track_caller]
    pub fn slider(
        &mut self,
        name: &str,
        value: &Signal<f64>,
        range: RangeInclusive<f64>,
    ) -> Element<'_> {
        self.add(|tree, theme, parent| theme.slider(tree, parent, name, value, range))
    }

    /// Adds a line of text to write, see [`Theme::field`]. The hint is there while it is empty.
    #[track_caller]
    pub fn field(&mut self, name: &str, text: &Signal<String>, hint: &str) -> Element<'_> {
        let options = Field {
            placeholder: hint.into(),
            ..Field::default()
        };
        self.field_with(name, text, options)
    }

    /// The same with everything that a field can do, such as hiding a password.
    #[track_caller]
    pub fn field_with(&mut self, name: &str, text: &Signal<String>, options: Field) -> Element<'_> {
        self.add(|tree, theme, parent| theme.field(tree, parent, name, text, options))
    }

    /// Adds a bar that shows where another element is scrolled to, see [`Theme::scrollbar`].
    #[track_caller]
    pub fn scrollbar(&mut self, area: ElementId) -> Element<'_> {
        self.add(|tree, theme, parent| theme.scrollbar(tree, parent, area))
    }

    /// Adds a column with one row for each item, and keeps it up to date, see [`Tree::bind_list`].
    ///
    /// ```
    /// # use wadi_ui::{App, Headless, Theme, Viewport};
    /// # let app = App::without_system_fonts();
    /// # let mut page = Headless::new(&app, Viewport::new(300, 200, 1.0)?);
    /// let tasks = app.signal(vec![(1, "Milk"), (2, "Bread")]);
    /// page.build(&Theme::default(), |ui| {
    ///     ui.list(&tasks, |(id, _)| *id, |row, task| {
    ///         row.padding((12, 4)).children(|ui| {
    ///             ui.label(task.map(|(_, name)| name.to_string()));
    ///         });
    ///     });
    /// })?;
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[track_caller]
    pub fn list<T, K, M>(
        &mut self,
        items: impl Items<Vec<T>, M>,
        key: impl Fn(&T) -> K + 'static,
        build: impl Fn(Element<'_>, &Derived<T>) + 'static,
    ) -> Element<'_>
    where
        T: PartialEq + 'static,
        K: Eq + Hash + 'static,
    {
        let build = rows(self.theme, build);
        let mut list = self.column().role(Role::List);
        // Not in a closure, because the binding remembers the line that calls this.
        if let Some((tree, id)) = list.ready() {
            let bound = tree.bind_list(id, items.reader(), key, build);
            list.ui.check(bound);
        }
        list
    }

    /// Adds a list that scrolls and builds only the rows that can be seen, see
    /// [`Tree::bind_long_list`]. It takes the room that is left.
    #[track_caller]
    pub fn long_list<L, T, K, M>(
        &mut self,
        items: impl Items<L, M>,
        key: impl Fn(&T) -> K + 'static,
        build: impl Fn(Element<'_>, &Derived<T>) + 'static,
    ) -> Element<'_>
    where
        L: Deref<Target = [T]> + 'static,
        T: Clone + PartialEq + 'static,
        K: Eq + Hash + Clone + 'static,
    {
        let build = rows(self.theme, build);
        let mut list = self.space().role(Role::List);
        if let Some((tree, id)) = list.ready() {
            let bound = tree.bind_long_list(id, items.reader(), key, build);
            list.ui.check(bound);
        }
        list
    }

    /// Adds something that is only there while a condition is true. It is built anew each time.
    #[track_caller]
    pub fn when<M>(
        &mut self,
        condition: impl Items<bool, M>,
        build: impl Fn(&mut Ui<'_>) + 'static,
    ) -> Element<'_> {
        let condition = condition.reader();
        let items = move || condition().then_some(()).into_iter().collect();
        self.list(
            items,
            |()| (),
            move |row, _| {
                row.set(Property::Direction, Direction::Column)
                    .children(&build);
            },
        )
        .role(Role::Generic)
    }

    /// Runs a function when somebody presses these keys anywhere in the window.
    pub fn shortcut(&mut self, shortcut: Shortcut, run: impl FnMut() + 'static) {
        if self.failure.is_none() {
            self.tree.on_shortcut(shortcut, run);
        }
    }
}

/// What the tree wants for the rows of a list.
fn rows<T: 'static>(
    theme: &Theme,
    build: impl Fn(Element<'_>, &Derived<T>) + 'static,
) -> impl Fn(&mut Tree, ElementId, &Derived<T>) -> Result<(), TreeError> + 'static {
    let theme = theme.clone();
    move |tree, row, item| {
        let mut failure = None;
        let ui = Ui {
            tree,
            parent: row,
            theme: &theme,
            failure: &mut failure,
        };
        build(Element { ui }, item);
        failure.map_or(Ok(()), |failure| Err(failure.why))
    }
}

/// An element that was just added. Each function changes it and gives it back.
///
/// A value can be fixed, or it can follow something. Then it is one of these:
///
/// - `&signal`, for what is in a [`Signal`] or a [`Derived`],
/// - `signal.map(|value| …)` or `move || …`, for something made from one or more of them,
/// - [`Look::accent`] or `|look: &Look| …`, for something from the look,
/// - `|look: &Look, states: States| …`, if it also depends on what somebody does with the element.
///
/// ```
/// # use wadi_ui::{App, Color, Headless, Look, States, Theme, Viewport};
/// # let app = App::without_system_fonts();
/// # let mut page = Headless::new(&app, Viewport::new(300, 200, 1.0)?);
/// let share = app.signal(0.25);
/// page.build(&Theme::default(), |ui| {
///     ui.row()
///         .height(4)
///         .grow(&share)
///         .opacity(share.map(|share| 1.0 - share))
///         .border_color(Look::accent)
///         .background(|look: &Look, states: States| match states.hovered {
///             true => look.accent,
///             false => look.track,
///         });
/// })?;
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub struct Element<'a> {
    ui: Ui<'a>,
}

/// A function for each property, so that nobody has to write its name twice.
macro_rules! properties {
    ($($(#[$doc:meta])* $name:ident: $property:ident, $type:ty;)*) => {
        $(
            $(#[$doc])*
            #[track_caller]
            pub fn $name<K>(self, value: impl Value<$type, K>) -> Self {
                self.set(Property::$property, value)
            }
        )*
    };
}

impl Element<'_> {
    /// The handle, for functions of [`Tree`].
    pub fn id(&self) -> ElementId {
        self.ui.parent
    }

    /// Does anything else with the element.
    ///
    /// ```
    /// # use wadi_ui::{App, Headless, Role, Theme, Viewport};
    /// # let app = App::without_system_fonts();
    /// # let mut page = Headless::new(&app, Viewport::new(300, 200, 1.0)?);
    /// page.build(&Theme::default(), |ui| {
    ///     ui.row().with(|tree, row| tree.set_role(row, Role::Group));
    /// })?;
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[track_caller]
    pub fn with(mut self, run: impl FnOnce(&mut Tree, ElementId) -> Result<(), TreeError>) -> Self {
        self.ui.attempt(|tree, _, element| run(tree, element));
        self
    }

    /// Adds elements inside of this one.
    pub fn children(mut self, build: impl FnOnce(&mut Ui<'_>)) -> Self {
        build(&mut self.ui);
        self
    }

    /// Gives any property a value. It takes the place of an earlier one, also of one that follows
    /// something.
    #[track_caller]
    pub fn set<T: 'static, K>(mut self, property: Property<T>, value: impl Value<T, K>) -> Self {
        let theme = self.ui.theme;
        if let Some((tree, element)) = self.ready() {
            // Otherwise the colour of the look would come back when the look changes. Not in one closure with
            // the rest, because a binding remembers the line that calls this.
            let given = match tree.unbind(element, property) {
                Ok(()) => value.give(tree, theme, element, property),
                Err(error) => Err(error),
            };
            self.ui.check(given);
        }
        self
    }

    /// The tree and this element, unless something failed before.
    fn ready(&mut self) -> Option<(&mut Tree, ElementId)> {
        let is_fine = self.ui.failure.is_none();
        is_fine.then_some((&mut *self.ui.tree, self.ui.parent))
    }

    properties! {
        /// See [`BoxStyle::width`].
        width: Width, Length;
        /// See [`BoxStyle::height`].
        height: Height, Length;
        /// See [`BoxStyle::grow`].
        grow: Grow, f32;
        /// See [`BoxStyle::shrink`].
        shrink: Shrink, f32;
        /// See [`BoxStyle::align`].
        align: Align, Align;
        /// See [`BoxStyle::justify`].
        justify: Justify, Justify;
        /// See [`BoxStyle::padding`]. One number is for all sides, and two are for left and right, and for
        /// top and bottom.
        padding: Padding, Insets;
        /// See [`BoxStyle::gap`].
        gap: Gap, f32;
        /// See [`BoxStyle::border`].
        border: Border, f32;
        /// See [`BoxStyle::border_color`].
        border_color: BorderColor, Color;
        /// See [`BoxStyle::radius`].
        radius: Radius, f32;
        /// See [`BoxStyle::background`].
        background: Background, Color;
        /// See [`BoxStyle::shadow`].
        shadow: Shadow, Shadow;
        /// See [`BoxStyle::opacity`].
        opacity: Opacity, f32;
        /// See [`BoxStyle::offset`].
        offset: Offset, Offset;
        /// See [`BoxStyle::scale`].
        scale: Scale, f32;
        /// See [`BoxStyle::rotation`].
        rotation: Rotation, f32;
        /// See [`BoxStyle::clip`].
        clip: Clip, bool;
        /// See [`TextStyle::color`].
        color: TextColor, Color;
        /// See [`TextStyle::size`].
        font_size: FontSize, f32;
        /// See [`TextStyle::weight`].
        font_weight: FontWeight, u16;
        /// See [`TextStyle::family`].
        font_family: FontFamily, FontFamily;
        /// See [`TextStyle::align`].
        text_align: TextAlign, TextAlign;
        /// See [`TextStyle::max_lines`].
        max_lines: MaxLines, Option<u32>;
        /// See [`Tree::set_disabled`].
        disabled: Disabled, bool;
        /// What the element is called, for people who do not see it. Buttons are called what they say, if
        /// nobody gives them another name.
        name: Name, String;
        /// What the element is set to, for people who do not see it.
        setting: Setting, Setting;
    }

    /// Puts the children in the middle, in both directions.
    #[track_caller]
    pub fn center(self) -> Self {
        self.align(Align::Center).justify(Justify::Center)
    }

    /// What the element is, for people who do not see it.
    #[track_caller]
    pub fn role(self, role: Role) -> Self {
        self.with(|tree, element| tree.set_role(element, role))
    }

    /// The shape of the pointer over the element.
    #[track_caller]
    pub fn cursor(self, cursor: Cursor) -> Self {
        self.with(|tree, element| tree.set_cursor(element, Some(cursor)))
    }

    /// Gives the element the focus now.
    #[track_caller]
    pub fn focus(self) -> Self {
        self.with(|tree, element| tree.focus(Some(element)))
    }

    /// Shows a hint while the pointer rests on the element, see [`Theme::tooltip`].
    #[track_caller]
    pub fn tooltip(mut self, window: &Window, text: &str) -> Self {
        self.ui
            .attempt(|tree, theme, element| theme.tooltip(tree, window, element, text));
        self
    }

    /// Lets the keys choose a row of a long list, see [`Tree::choose_with_keys`]. The items and the key
    /// are those of the list.
    #[track_caller]
    pub fn choose_with_keys<L, T, K, M>(
        mut self,
        items: impl Items<L, M>,
        key: impl Fn(&T) -> K + 'static,
        chosen: &Signal<Option<K>>,
    ) -> Self
    where
        L: Deref<Target = [T]> + 'static,
        T: 'static,
        K: Clone + PartialEq + 'static,
    {
        if let Some((tree, id)) = self.ready() {
            let bound = tree.choose_with_keys(id, items.reader(), key, chosen);
            self.ui.check(bound);
        }
        self
    }

    /// Lets the element scroll if its children do not fit, see [`Tree::set_scrollable`].
    #[track_caller]
    pub fn scrollable(self) -> Self {
        self.with(|tree, element| tree.set_scrollable(element, true))
    }

    /// Lets people reach the element with Tab, see [`Tree::set_focusable`].
    #[track_caller]
    pub fn focusable(self) -> Self {
        self.with(|tree, element| tree.set_focusable(element, true))
    }

    /// Runs a function when somebody clicks on the element, see [`Tree::on_click`].
    #[track_caller]
    pub fn on_click(self, run: impl FnMut() + 'static) -> Self {
        self.with(|tree, element| tree.on_click(element, run))
    }

    /// Runs a function when somebody presses this key without others while the element has the focus.
    #[track_caller]
    pub fn on_key(self, key: KeyCode, mut run: impl FnMut() + 'static) -> Self {
        self.on_event(move |event| match event {
            Event::KeyDown(press)
                if press.key.code == key && press.modifiers == Modifiers::NONE =>
            {
                run();
                Reply::Stop
            }
            _ => Reply::Pass,
        })
    }

    /// Runs a function for everything that happens to the element, see [`Tree::on_event`].
    #[track_caller]
    pub fn on_event(self, run: impl FnMut(&Event) -> Reply + 'static) -> Self {
        self.with(|tree, element| tree.on_event(element, run))
    }

    /// Runs a function with what somebody drops on the element or pastes into it, see
    /// [`Tree::on_receive`].
    #[track_caller]
    pub fn on_receive(self, kinds: Kinds, run: impl FnMut(&Content) + 'static) -> Self {
        self.with(|tree, element| tree.on_receive(element, kinds, run))
    }

    /// Lets people drag something out of the element, and copy it, see [`Tree::on_give`].
    #[track_caller]
    pub fn on_give(self, give: impl FnMut() -> Option<Content> + 'static) -> Self {
        self.with(|tree, element| tree.on_give(element, give))
    }

    /// Lets a property move to new values, see [`Tree::animate`].
    #[track_caller]
    pub fn animate<T: Animate>(self, property: Property<T>, motion: Motion) -> Self {
        self.with(|tree, element| tree.animate(element, property, motion))
    }

    /// Lets the element glide when others make room, see [`Tree::animate_place`].
    #[track_caller]
    pub fn animate_place(self, motion: Motion) -> Self {
        self.with(|tree, element| tree.animate_place(element, motion))
    }

    /// Lets the element come from this value and go back to it, see [`Tree::enter_from`] and
    /// [`Tree::leave_to`].
    #[track_caller]
    pub fn come_and_go<T: Animate>(self, property: Property<T>, value: T, motion: Motion) -> Self {
        self.with(|tree, element| {
            tree.enter_from(element, property, value, motion)?;
            tree.leave_to(element, property, value, motion)
        })
    }
}

/// What a property can get: a value, or something that says it again after each change. [`Element`] has
/// the list.
///
/// `Kind` only tells the implementations apart. Rust finds it.
pub trait Value<T, Kind> {
    #[doc(hidden)]
    fn give(
        self,
        tree: &mut Tree,
        theme: &Theme,
        element: ElementId,
        property: Property<T>,
    ) -> Result<(), TreeError>;
}

/// Where the items of a list come from: a signal, a derived value, or a closure that reads some.
///
/// `Kind` only tells the implementations apart. Rust finds it.
pub trait Items<L, Kind> {
    #[doc(hidden)]
    fn reader(self) -> impl Fn() -> L + 'static;
}

/// Tell the implementations of [`Value`] and [`Items`] apart.
mod kind {
    #![allow(missing_debug_implementations)]
    pub struct Fixed;
    pub struct Other;
    pub struct Whole;
    pub struct Computed;
    pub struct FromLook;
    pub struct FromStates;
    pub struct Follows;
}

type Done = Result<(), TreeError>;

impl<T: 'static> Value<T, kind::Fixed> for T {
    fn give(self, tree: &mut Tree, _: &Theme, element: ElementId, property: Property<T>) -> Done {
        tree.set(element, property, self)
    }
}

/// Shorter ways to write some values.
macro_rules! shorter {
    ($($from:ty, $kind:ident => $to:ty: |$value:ident| $make:expr;)*) => {
        $(
            impl Value<$to, kind::$kind> for $from {
                fn give(
                    self,
                    tree: &mut Tree,
                    _: &Theme,
                    element: ElementId,
                    property: Property<$to>,
                ) -> Done {
                    let $value = self;
                    tree.set(element, property, $make)
                }
            }
        )*
    };
}

shorter! {
    i32, Whole => f32: |n| n as f32;
    f32, Other => Length: |n| Length::Px(n);
    i32, Whole => Length: |n| Length::Px(n as f32);
    f32, Other => Insets: |n| Insets::all(n);
    i32, Whole => Insets: |n| Insets::all(n as f32);
    (f32, f32), Other => Insets: |n| Insets::symmetric(n.0, n.1);
    (i32, i32), Whole => Insets: |n| Insets::symmetric(n.0 as f32, n.1 as f32);
    u32, Other => Option<u32>: |n| Some(n);
}

/// The text of a label needs no copy on the way.
impl Value<String, kind::Other> for &str {
    fn give(
        self,
        tree: &mut Tree,
        _: &Theme,
        element: ElementId,
        property: Property<String>,
    ) -> Done {
        match property == Property::Text {
            true => tree.set_text(element, self),
            false => tree.set(element, property, self.to_owned()),
        }
    }
}

impl Value<String, kind::Whole> for &String {
    fn give(
        self,
        tree: &mut Tree,
        theme: &Theme,
        element: ElementId,
        property: Property<String>,
    ) -> Done {
        self.as_str().give(tree, theme, element, property)
    }
}

impl<T: 'static, F: Fn() -> T + 'static> Value<T, kind::Computed> for F {
    #[track_caller]
    fn give(self, tree: &mut Tree, _: &Theme, element: ElementId, property: Property<T>) -> Done {
        tree.bind(element, property, self)
    }
}

impl<T: 'static, F: Fn(&Look) -> T + 'static> Value<T, kind::FromLook> for F {
    #[track_caller]
    fn give(
        self,
        tree: &mut Tree,
        theme: &Theme,
        element: ElementId,
        property: Property<T>,
    ) -> Done {
        theme.bind(tree, element, property, self)
    }
}

impl<T: 'static, F: Fn(&Look, States) -> T + 'static> Value<T, kind::FromStates> for F {
    #[track_caller]
    fn give(
        self,
        tree: &mut Tree,
        theme: &Theme,
        element: ElementId,
        property: Property<T>,
    ) -> Done {
        let states = tree.states(element)?;
        tree.bind(
            element,
            property,
            theme.map(move |look| self(look, states.get())),
        )
    }
}

macro_rules! follows {
    ($($source:ident)*) => {
        $(
            impl<T: Clone + 'static> Value<T, kind::Follows> for &$source<T> {
                #[track_caller]
                fn give(
                    self,
                    tree: &mut Tree,
                    _: &Theme,
                    element: ElementId,
                    property: Property<T>,
                ) -> Done {
                    tree.bind(element, property, self.map(T::clone))
                }
            }

            impl<L: Clone + 'static> Items<L, kind::Follows> for &$source<L> {
                fn reader(self) -> impl Fn() -> L + 'static {
                    self.map(L::clone)
                }
            }
        )*
    };
}

follows!(Signal Derived);

impl<L: 'static, F: Fn() -> L + 'static> Items<L, kind::Computed> for F {
    fn reader(self) -> impl Fn() -> L + 'static {
        self
    }
}

/// Gives a closure its own clone of each value, so that the values can still be used afterwards.
///
/// ```
/// use wadi_ui::{App, clone};
///
/// let app = App::new();
/// let (count, limit) = (app.signal(0), app.signal(3));
/// let more = clone!(count, limit => move || {
///     if count.get() < limit.get() {
///         count.update(|n| *n += 1);
///     }
/// });
/// more();
/// assert_eq!(count.get(), 1);
/// ```
#[macro_export]
macro_rules! clone {
    ($($name:ident),+ $(,)? => $closure:expr) => {{
        $(let $name = $name.clone();)+
        $closure
    }};
}

/// What everything in a window follows: the colour behind it, and the ring around the focus.
fn set_up(tree: &mut Tree, theme: &Theme) -> Result<(), TreeError> {
    let root = tree.root();
    theme.bind(tree, root, Property::Background, Look::surface)?;
    theme.bind(tree, root, Property::FocusRing, |look| {
        Some(FocusRing {
            color: look.accent,
            ..FocusRing::default()
        })
    })
}

impl Window {
    /// Builds what is in the window. Where the compositor draws no title bar, the window gets one of its
    /// own, see [`Theme::frame`].
    pub fn build(&self, theme: &Theme, build: impl FnOnce(&mut Ui<'_>)) -> Result<(), BuildError> {
        self.tree(|tree| {
            let root = tree.root();
            Ui::build(tree, root, theme, |ui| {
                ui.attempt(|tree, theme, _| set_up(tree, theme));
                ui.add(|tree, theme, _| theme.frame(tree, self))
                    .set(Property::Direction, Direction::Column)
                    .children(build);
            })
        })
    }
}

impl Headless {
    /// Builds what is in the picture, like [`Window::build`], but with no title bar.
    pub fn build(
        &mut self,
        theme: &Theme,
        build: impl FnOnce(&mut Ui<'_>),
    ) -> Result<(), BuildError> {
        let tree = self.tree_mut();
        let root = tree.root();
        Ui::build(tree, root, theme, |ui| {
            ui.attempt(|tree, theme, root| {
                tree.set(root, Property::Direction, Direction::Column)?;
                set_up(tree, theme)
            });
            build(ui);
        })
    }
}
