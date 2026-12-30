//! What elements do with input, and which one has the focus.

use std::cell::RefCell;
use std::fmt;
use std::panic::Location;
use std::rc::Rc;

use crate::input::{Attention, Cursor, Event, Reply, Shortcut, States};
use crate::property::Affects;
use crate::state::Derived;
use crate::{Color, ElementId, Tree, TreeError};

type Handle = dyn FnMut(&Event) -> Reply;

/// A function of the application. Nothing of ours is borrowed while it runs.
#[derive(Clone)]
pub(crate) struct Handler {
    handle: Rc<RefCell<Handle>>,
    /// Whether it only waits for clicks.
    is_click: bool,
}

impl Handler {
    pub(crate) fn new(handle: impl FnMut(&Event) -> Reply + 'static) -> Self {
        Self {
            handle: Rc::new(RefCell::new(handle)),
            is_click: false,
        }
    }

    pub(crate) fn is_click(&self) -> bool {
        self.is_click
    }

    /// Runs it, unless it is running already and made the application handle more input.
    pub(crate) fn run(&self, event: &Event) -> Reply {
        match self.handle.try_borrow_mut() {
            Ok(mut handle) => handle(event),
            Err(_) => Reply::Pass,
        }
    }
}

impl fmt::Debug for Handler {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Handler")
    }
}

/// The line around the element that the keyboard is used on. All lengths are in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FocusRing {
    /// Its colour.
    pub color: Color,
    /// How thick it is.
    pub width: f32,
    /// The space between the element and the line.
    pub gap: f32,
}

impl Default for FocusRing {
    fn default() -> Self {
        Self {
            color: Color::rgb(38, 110, 230),
            width: 2.0,
            gap: 2.0,
        }
    }
}

/// Input for elements. An element owns its functions, so they end with it.
impl Tree {
    /// Gives every event for an element to a function.
    ///
    /// Several functions for one element run in the order in which they were added. They run
    /// while nothing is borrowed, so they can change signals and elements, also remove this one.
    pub fn on_event(
        &mut self,
        element: ElementId,
        handle: impl FnMut(&Event) -> Reply + 'static,
    ) -> Result<(), TreeError> {
        let handlers = &mut self.extras_mut(element)?.handlers;
        handlers.push(Handler::new(handle));
        Ok(())
    }

    /// Runs a function when somebody clicks an element, or uses it with the keyboard. The parents
    /// do not get the click then.
    ///
    /// The keyboard only reaches elements that can have the focus, see
    /// [`Tree::set_focusable`].
    pub fn on_click(
        &mut self,
        element: ElementId,
        mut click: impl FnMut() + 'static,
    ) -> Result<(), TreeError> {
        let handler = Handler::new(move |event| match event {
            Event::Click => {
                click();
                Reply::Stop
            }
            _ => Reply::Pass,
        });
        self.extras_mut(element)?.handlers.push(Handler {
            is_click: true,
            ..handler
        });
        Ok(())
    }

    /// Runs a function when somebody presses these keys, wherever the focus is. Elements come
    /// first: a shortcut only runs if none of them stopped the event. Holding the keys runs it
    /// once.
    ///
    /// A second function for the same keys takes the place of the first.
    pub fn on_shortcut(&mut self, shortcut: Shortcut, mut run: impl FnMut() + 'static) {
        self.shortcuts.retain(|(known, _)| *known != shortcut);
        let handler = Handler::new(move |_| {
            run();
            Reply::Stop
        });
        self.shortcuts.push((shortcut, handler));
    }

    /// What the pointer and the keyboard do with an element. Bind properties to it, so that they
    /// follow.
    ///
    /// ```
    /// # use wadi_ui_core::{BoxStyle, Color, Property, Runtime, View, Viewport};
    /// # let mut view = View::new(Viewport::new(200, 100, 1.0)?, &Runtime::new());
    /// # let tree = view.tree_mut();
    /// let card = tree.add(tree.root(), BoxStyle::default())?;
    /// let states = tree.states(card)?;
    /// tree.bind(card, Property::Background, states.map(|states| match states.hovered {
    ///     true => Color::rgb(230, 230, 240),
    ///     false => Color::TRANSPARENT,
    /// }))?;
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn states(&mut self, element: ElementId) -> Result<Derived<States>, TreeError> {
        let states = self.states_of(element);
        let runtime = self.bindings.runtime.clone();
        let known = &mut self.extras_mut(element)?.states;
        Ok(known
            .get_or_insert_with(|| Derived(runtime.value(states)))
            .clone())
    }

    /// Whether an element can have the focus. Tab goes through all of these in their order.
    pub fn set_focusable(&mut self, element: ElementId, focusable: bool) -> Result<(), TreeError> {
        self.element_mut(element)?.focusable = focusable;
        self.settle_focus(&[]);
        Ok(())
    }

    /// Whether an element is disabled itself. See [`States::disabled`] for those around it.
    pub fn is_disabled(&self, element: ElementId) -> Result<bool, TreeError> {
        Ok(self.element(element)?.disabled)
    }

    /// Disables an element with everything inside of it, or enables it again.
    ///
    /// It then gets no events except [`Event::Enter`], [`Event::Leave`] and [`Event::Cancel`],
    /// and neither do its parents, except for scrolling. This is the property
    /// [`Property::Disabled`](crate::Property::Disabled).
    pub fn set_disabled(&mut self, element: ElementId, disabled: bool) -> Result<(), TreeError> {
        if self.element(element)?.disabled == disabled {
            return Ok(());
        }
        self.element_mut(element)?.disabled = disabled;
        self.settle_focus(&[]);
        let mut next = vec![element];
        while let Some(id) = next.pop() {
            self.refresh(id);
            next.extend_from_slice(self.children(id).unwrap_or_default());
        }
        Ok(())
    }

    /// The shape of the pointer over an element. `None` leaves it to the parents.
    pub fn set_cursor(
        &mut self,
        element: ElementId,
        cursor: Option<Cursor>,
    ) -> Result<(), TreeError> {
        self.element_mut(element)?.cursor = cursor;
        Ok(())
    }

    /// Says which part of an element the pointer can be on, if that is not the box with its
    /// round corners. If the element clips or shows a picture, this also counts for what is inside,
    /// and cuts off what is drawn there.
    ///
    /// The corners are fractions of the width and height, so (1, 1) is the right end of the
    /// bottom. None at all means the whole box again. Fails if one is outside of the box, or if there
    /// are more than 4096.
    pub fn set_outline(
        &mut self,
        element: ElementId,
        corners: &[(f32, f32)],
    ) -> Result<(), TreeError> {
        if corners.len() > 4096
            || corners
                .iter()
                .any(|&(x, y)| !(0.0..=1.0).contains(&x) || !(0.0..=1.0).contains(&y))
        {
            return Err(TreeError::InvalidStyle {
                property: "outline",
            });
        }
        let outline = (!corners.is_empty()).then(|| corners.into());
        if self.extras(element).and_then(|e| e.outline.as_ref()) == outline.as_ref() {
            self.element(element)?;
            return Ok(());
        }
        self.extras_mut(element)?.outline = outline;
        self.changed = true;
        self.has_moved = true;
        Ok(())
    }

    /// Changes the line around the element that the keyboard is used on. `None` draws none: then
    /// the application has to show [`States::ring`] in another way.
    pub fn set_focus_ring(&mut self, ring: Option<FocusRing>) {
        self.focus_ring = ring;
        if let Some(focused) = self.ringed() {
            self.mark(focused, Affects::Paint);
        }
    }

    /// The element that has the focus. It gets the keys.
    pub fn focused(&self) -> Option<ElementId> {
        self.attention.focused
    }

    /// Whether the last one to use this was the keyboard, and not the pointer.
    pub fn is_used_by_keyboard(&self) -> bool {
        self.attention.by_keyboard
    }

    /// Gives the focus to an element, or takes it away from all.
    pub fn focus(&mut self, element: Option<ElementId>) -> Result<(), TreeError> {
        if let Some(element) = element {
            self.element(element)?;
            if !self.can_focus(element) {
                return Err(TreeError::CannotFocus);
            }
        }
        self.attend(|attention| attention.focused = element);
        element.map_or(Ok(()), |element| self.scroll_into_view(element))
    }

    /// Moves the focus to the next element that can have it, or to the one before. After the last
    /// one comes the first.
    pub(crate) fn move_focus(&mut self, back: bool) {
        let mut order = self.in_order();
        order.retain(|id| self.can_focus(*id));
        let current = self.attention.focused;
        let at = order.iter().position(|id| Some(*id) == current);
        let next = match (at, back) {
            (Some(at), false) => order.get(at + 1).or(order.first()),
            (Some(at), true) => order[..at].last().or(order.last()),
            (None, false) => order.first(),
            (None, true) => order.last(),
        };
        let next = next.copied();
        self.attend(|attention| attention.focused = next);
        if let Some(next) = next {
            // Whoever comes with Tab most likely wants to write something else. It is no mistake if
            // this is not a field.
            let _ = self.write(next, |writing, _| writing.select_all());
            // It exists, so this cannot fail.
            let _ = self.scroll_into_view(next);
        }
    }

    /// Finds a new place for the focus if its element is about to go with others, or can no longer
    /// have it. It goes to the next one that can, or to the last one before.
    pub(crate) fn settle_focus(&mut self, gone: &[ElementId]) {
        let Some(focused) = self.attention.focused else {
            return;
        };
        let stays = |id: &ElementId| {
            self.can_focus(*id) && !self.ancestors(*id).any(|above| gone.contains(&above))
        };
        if stays(&focused) {
            return;
        }
        let order = self.in_order();
        let at = order.iter().position(|id| *id == focused).unwrap_or(0);
        let mut after = order[at..].iter();
        let mut before = order[..at].iter().rev();
        let next = after.find(|id| stays(id));
        let next = next.or_else(|| before.find(|id| stays(id))).copied();
        self.attend(|attention| attention.focused = next);
    }

    /// The elements that want the focus, and the one that has it, in the order of the tree.
    fn in_order(&self) -> Vec<ElementId> {
        let mut order = Vec::new();
        let mut next = vec![self.root()];
        while let Some(id) = next.pop() {
            let Some(element) = self.elements.get(id) else {
                continue;
            };
            if element.focusable || self.attention.focused == Some(id) {
                order.push(id);
            }
            next.extend(element.children.iter().rev());
        }
        order
    }

    /// Whether an element can have the focus now: it wants it, is enabled, and can be seen.
    pub(crate) fn can_focus(&self, element: ElementId) -> bool {
        let is_focusable = self.elements.get(element).is_some_and(|e| e.focusable);
        let mut path = self.ancestors(element);
        let is_out = |id| {
            let element = self.elements.get(id);
            element.is_none_or(|e| e.disabled || e.wanted().opacity == 0.0)
        };
        is_focusable && !path.any(is_out)
    }

    /// Whether neither the element nor one around it is disabled.
    pub(crate) fn is_enabled(&self, element: ElementId) -> bool {
        let mut path = self.ancestors(element);
        !path.any(|id| self.is_disabled(id) == Ok(true))
    }

    /// The element with the ring.
    pub(crate) fn ringed(&self) -> Option<ElementId> {
        let attention = &self.attention;
        let is_shown = attention.is_active && attention.by_keyboard;
        attention
            .focused
            .filter(|id| is_shown && self.has_ring(*id))
    }

    /// A field shows with its cursor that it has the focus.
    fn has_ring(&self, element: ElementId) -> bool {
        let element = self.elements.get(element);
        element.is_some_and(|element| element.writing().is_none())
    }

    /// Changes what the pointer and the keyboard are used on. All states follow.
    pub(crate) fn attend(&mut self, change: impl FnOnce(&mut Attention)) {
        let touched = |attention: &Attention| {
            let others = [attention.pressed, attention.focused, attention.dropping];
            let others = others.into_iter().flatten();
            others.chain(attention.hovered.iter().copied()).collect()
        };
        let mut ids: Vec<ElementId> = touched(&self.attention);
        let ring = self.ringed();
        let field = self.field_in_use();
        change(&mut self.attention);
        ids.append(&mut touched(&self.attention));
        for id in ids {
            self.refresh(id);
        }
        if field != self.field_in_use() {
            self.change_field(field);
            self.restart_blink();
        }
        if ring != self.ringed() {
            for id in [ring, self.ringed()].into_iter().flatten() {
                self.mark(id, Affects::Paint);
            }
        }
    }

    /// Brings the states of one element up to date, if somebody asked for them.
    fn refresh(&self, element: ElementId) {
        if let Some(states) = self.extras(element).and_then(|e| e.states.as_ref()) {
            states
                .0
                .replace(self.states_of(element), Some(Location::caller()));
        }
    }

    fn states_of(&self, element: ElementId) -> States {
        let attention = &self.attention;
        let is_focused = attention.focused == Some(element) && attention.is_active;
        States {
            hovered: attention.hovered.contains(&element),
            pressed: attention.pressed == Some(element),
            focused: is_focused,
            ring: is_focused && attention.by_keyboard && self.has_ring(element),
            disabled: !self.is_enabled(element),
            dropping: attention.dropping == Some(element),
        }
    }

    /// The functions of an element. None if it was removed.
    pub(crate) fn handlers(&self, element: ElementId) -> &[Handler] {
        self.extras(element).map_or(&[], |extras| &extras.handlers)
    }

    /// The function for a shortcut.
    pub(crate) fn shortcut(&self, press: &crate::input::KeyPress) -> Option<Handler> {
        let mut all = self.shortcuts.iter();
        let found = all.find(|(shortcut, _)| shortcut.matches(press));
        found.map(|(_, handler)| handler.clone())
    }
}
