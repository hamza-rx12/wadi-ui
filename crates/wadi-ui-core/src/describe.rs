//! What is in a view, for people who do not see it.
//!
//! A backend for screen readers compares one outline with the next and tells what changed. So nothing else in
//! this crate has to think of readers, and nobody pays for them while there is none.

use std::fmt;
use std::ops::Range;

use crate::edit;
use crate::focus::Handler;
use crate::input::Bounds;
use crate::tree::Element;
use crate::{ElementId, Role, Tree, TreeError, View};

/// What an element is set to. An application says it with [`Property::Setting`](crate::Property::Setting),
/// because the colours that show it say nothing to a screen reader.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum Setting {
    /// On or off, like a switch.
    On(bool),
    /// Whether it is the one that was chosen, like a row of a list. While the list has the focus, a reader
    /// reads the chosen row.
    Chosen(bool),
    /// Whether what belongs to it is shown, like the menu of a button.
    Open(bool),
    /// A number between two others. If somebody sets it from outside, the element gets
    /// [`Event::Set`](crate::Event::Set).
    Number {
        /// The number itself.
        now: f64,
        /// The smallest one.
        min: f64,
        /// The largest one.
        max: f64,
        /// How far one step goes.
        step: f64,
    },
}

/// What a screen reader or another tool does with an element, see [`Input::Act`](crate::Input::Act).
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum Action {
    /// Uses it, like a click.
    Click,
    /// Gives it the focus. If it cannot have that, the nearest element around it that can gets it.
    Focus,
    /// Scrolls until it can be seen.
    Show,
    /// Sets the number of a [`Setting::Number`]. The element gets [`Event::Set`](crate::Event::Set).
    Set(f64),
    /// Selects a part of the text of a field, from where it begins to where the cursor is then. Both are bytes
    /// in [`FieldText::text`].
    Select(usize, usize),
}

/// What is in a view, see [`View::describe`].
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Outline {
    /// The root first, and every other one after the one that it is in.
    pub elements: Vec<Description>,
    /// Where the keyboard is. This is the chosen row if a list has the focus, and the root if nothing has it.
    pub focus: ElementId,
}

/// What there is to say about an element.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Description {
    /// The element.
    pub element: ElementId,
    /// What it is.
    pub role: Role,
    /// What it is called. For a label, this is its text. A button or a row of a list without a name of its own
    /// is called what the labels inside of it say.
    pub name: String,
    /// Where it is, in logical pixels from the corner of the window.
    pub bounds: Bounds,
    /// What it is set to.
    pub setting: Option<Setting>,
    /// Whether nobody can use it now.
    pub is_disabled: bool,
    /// Whether it can have the focus.
    pub is_focusable: bool,
    /// Whether a click does something. This is not known for elements with [`Tree::on_event`], unless their
    /// role says so.
    pub is_clickable: bool,
    /// Whether what is inside of it can scroll.
    pub scrolls: bool,
    /// Its number in the list around it, from 0.
    pub number: Option<usize>,
    /// How many rows a long list has, also those that nobody built.
    pub count: Option<usize>,
    /// What somebody writes in it.
    pub written: Option<FieldText>,
    /// Those inside of it that are worth mentioning.
    pub children: Vec<ElementId>,
}

/// The text of a field, as it is shown. A password only has dots.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldText {
    /// The text.
    pub text: String,
    /// The lines in it, in bytes and without the ends of the lines. Lines that wrap are known only while the
    /// field has the focus.
    pub lines: Vec<Range<usize>>,
    /// Where the selection begins, and where the cursor is. Both are bytes.
    pub selection: (usize, usize),
    /// What an empty field shows.
    pub placeholder: String,
    /// Whether there can be more than one line.
    pub many_lines: bool,
}

impl FieldText {
    /// How many bytes each character in a part of the text has. One that is longer than a number can say counts
    /// as more than one.
    pub fn characters(&self, part: Range<usize>) -> impl Iterator<Item = u8> {
        let text = self.text.get(part).unwrap_or_default();
        edit::pieces(text).flat_map(|character| {
            let mut rest = character;
            std::iter::from_fn(move || {
                let mut end = rest.len().min(u8::MAX.into());
                while !rest.is_char_boundary(end) {
                    end -= 1;
                }
                rest = &rest[end..];
                (end > 0).then_some(end as u8)
            })
        })
    }
}

impl Description {
    /// Whether somebody who does not see it cannot know what this is: something to use, or a picture, without a
    /// name. A test of the application can look for these. For a picture that only decorates, set
    /// [`Role::Generic`].
    pub fn lacks_name(&self) -> bool {
        let can_use = self.is_focusable || self.is_clickable;
        let is_list = matches!(self.role, Role::List | Role::Menu);
        let has_no_name = self.name.trim().is_empty();
        has_no_name && (can_use && !is_list || self.role == Role::Image)
    }
}

/// Whether an element of this kind is one thing. What is inside of it only shows what it is.
fn is_whole(role: Role) -> bool {
    matches!(
        role,
        Role::Label
            | Role::Image
            | Role::Button
            | Role::Switch
            | Role::Slider
            | Role::MenuItem
            | Role::Tooltip
            | Role::TextField
            | Role::PasswordField
    )
}

impl Tree {
    /// Says what an element is set to, for people who do not see it.
    pub fn set_setting(
        &mut self,
        element: ElementId,
        setting: Option<Setting>,
    ) -> Result<(), TreeError> {
        let known = self.element_mut(element)?;
        if setting.is_some() || known.extras.is_some() {
            known.extras.get_or_insert_default().setting = setting.map(Box::new);
        }
        Ok(())
    }

    /// The text of all labels inside of an element.
    fn words(&self, element: ElementId, words: &mut String) {
        let Some(known) = self.elements.get(element) else {
            return;
        };
        if let Some(label) = &known.label
            && !label.text.trim().is_empty()
        {
            if !words.is_empty() {
                words.push(' ');
            }
            words.push_str(&label.text);
        }
        // Whatever somebody can use in there is read by itself.
        let is_part = |child: &&ElementId| {
            let role = self.elements.get(**child).map(|child| child.role);
            matches!(role, Some(Role::Label)) || !role.is_some_and(is_whole)
        };
        let children = known.children.iter().filter(is_part);
        children.for_each(|child| self.words(*child, words));
    }

    fn name_of(&self, id: ElementId, element: &Element, role: Role) -> String {
        let says_it = is_whole(role) || role == Role::ListItem;
        match self.name(id) {
            Ok(Some(name)) => name.to_owned(),
            _ if says_it && element.writing().is_none() => {
                let mut words = String::new();
                self.words(id, &mut words);
                words
            }
            _ => String::new(),
        }
    }

    /// The chosen element inside of another one.
    fn chosen_in(&self, element: ElementId) -> Option<ElementId> {
        let children = &self.elements.get(element)?.children;
        children.iter().find_map(|child| {
            let extras = self.elements.get(*child)?.extras.as_deref();
            let setting = extras.and_then(|extras| extras.setting.as_deref().copied());
            match setting {
                Some(Setting::Chosen(true)) => Some(*child),
                _ => self.chosen_in(*child),
            }
        })
    }
}

impl View {
    /// Describes everything in the view, in the order in which it is read. Elements that only arrange others are
    /// left out, and so is what nobody can see because it is transparent.
    ///
    /// It takes about as long as the number of elements says, so ask only if somebody listens. Places are those
    /// of the last frame.
    pub fn describe(&self) -> Outline {
        let root = self.tree.root();
        let mut elements = Vec::new();
        self.describe_into(root, None, &mut elements);
        let known = |id: &ElementId| elements.iter().any(|one| one.element == *id);
        let focused = self.tree.focused();
        let around = focused.or_else(|| (self.tree.role(root) == Ok(Role::Menu)).then_some(root));
        let is_field = |id: ElementId| self.tree.is_field(id);
        let chosen = around.filter(|id| !is_field(*id));
        let chosen = chosen.and_then(|id| self.tree.chosen_in(id));
        let focus = [chosen, focused].into_iter().flatten().find(known);
        Outline {
            focus: focus.unwrap_or(root),
            elements,
        }
    }

    /// Adds an element and what is inside of it. Returns those that stand for it: itself, or its children if
    /// there is nothing to say about it.
    fn describe_into(
        &self,
        id: ElementId,
        number: Option<usize>,
        all: &mut Vec<Description>,
    ) -> Vec<ElementId> {
        let tree = &self.tree;
        let Some(element) = tree.elements.get(id) else {
            return Vec::new();
        };
        let is_root = id == tree.root();
        let is_focused = tree.focused() == Some(id);
        let is_hidden = element.wanted().opacity <= 0.0 || element.role == Role::Scrollbar;
        if is_hidden && !is_root && !is_focused {
            return Vec::new();
        }
        let extras = element.extras.as_deref();
        let has_click = extras.is_some_and(|e| e.handlers.iter().any(Handler::is_click));
        let role = match element.role {
            Role::Generic if number.is_some() => Role::ListItem,
            role => role,
        };
        let name = tree.name_of(id, element, role);
        let is_whole = is_whole(role);
        let is_silent = match role {
            Role::Generic => name.is_empty() && !element.focusable && !has_click,
            Role::Label => name.trim().is_empty() && !element.focusable && !has_click,
            _ => false,
        };
        let place = all.len();
        if !is_silent || is_root {
            let bounds = self.bounds(id).unwrap_or_default();
            let is_clickable = has_click
                || matches!(role, Role::Button | Role::Switch | Role::MenuItem)
                    && extras.is_some_and(|e| !e.handlers.is_empty());
            all.push(Description {
                element: id,
                role,
                name,
                bounds,
                setting: extras.and_then(|extras| extras.setting.as_deref().copied()),
                is_disabled: !tree.is_enabled(id),
                is_focusable: element.focusable,
                is_clickable,
                scrolls: element.scroller().is_some(),
                number,
                count: element.rows().map(|rows| rows.count()),
                written: element.written(),
                children: Vec::new(),
            });
        }
        let mut children = Vec::new();
        if !is_whole {
            let is_list = role == Role::List;
            for (at, child) in element.children.iter().enumerate() {
                let number = match element.rows() {
                    Some(rows) => rows.number_of(*child),
                    None => is_list.then_some(at),
                };
                children.extend(self.describe_into(*child, number, all));
            }
        }
        match all.get_mut(place).filter(|one| one.element == id) {
            Some(own) => {
                own.children = children;
                vec![id]
            }
            None => children,
        }
    }
}

/// One line for each element, indented by how deep it is. This is for tests: compare it with a stored text, or
/// print it to see what a screen reader knows.
impl fmt::Display for Outline {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // How many are left at each depth.
        let mut left: Vec<usize> = Vec::new();
        for one in &self.elements {
            write!(f, "{:1$}{2:?}", "", left.len() * 2, one.role)?;
            if !one.name.is_empty() {
                write!(f, " {:?}", one.name)?;
            }
            if let Some(count) = one.count {
                write!(f, ", {count} rows")?;
            }
            if let Some(number) = one.number {
                write!(f, ", number {number}")?;
            }
            if let Some(setting) = one.setting {
                write!(f, ", {setting:?}")?;
            }
            if let Some(written) = &one.written {
                write!(f, ", says {:?}", written.text)?;
                if !written.placeholder.is_empty() {
                    write!(f, ", hint {:?}", written.placeholder)?;
                }
            }
            for (is_so, word) in [
                (one.is_disabled, "disabled"),
                (one.element == self.focus, "has the focus"),
                (one.lacks_name(), "LACKS A NAME"),
            ] {
                if is_so {
                    write!(f, ", {word}")?;
                }
            }
            writeln!(f)?;
            left.push(one.children.len());
            while left.pop_if(|left| *left == 0).is_some() {
                if let Some(around) = left.last_mut() {
                    *around -= 1;
                }
            }
        }
        Ok(())
    }
}
