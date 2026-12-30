//! The elements of a view and how they are connected.

use std::collections::HashSet;
use std::fmt;
use std::rc::Rc;
use std::sync::Arc;

use taffy::ClearState;

use crate::arena::{Arena, ElementId};
use crate::binding::{Binding, Bindings};
use crate::exchange::Exchange;
use crate::field::Writing;
use crate::focus::{FocusRing, Handler};
use crate::fonts::Fonts;
use crate::input::{Attention, Cursor, Shortcut, States};
use crate::moves::{Motions, Moves};
use crate::property::{Affects, Property};
use crate::scroll::{Scroller, Scrolls};
use crate::state::{Derived, Runtime};
use crate::style::BoxStyle;
use crate::text::{Label, TextStyle};
use crate::typing::Blink;

/// How many elements can be inside of each other.
///
/// Layout calls itself for every level. A debug build ends the process somewhere between 200
/// and 400 levels on a thread with 2 MiB of stack, so the tree refuses more than this.
pub const MAX_DEPTH: usize = 128;

/// So many changed elements are laid out one by one. More than this are so much work that one
/// layout from the root costs little more.
const MAX_UNPLACED: usize = 32;

/// Why a change to the tree was refused. The tree is unchanged then.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TreeError {
    /// The element was removed.
    Removed,
    /// The root cannot be moved or removed.
    Root,
    /// An element cannot move into itself or one of its descendants.
    InsideItself,
    /// A label holds text and cannot hold other elements.
    InsideLabel,
    /// The element holds no text. Only [`Tree::add_label`] makes one that does.
    NotALabel,
    /// The element is no field. Only [`Tree::add_field`] makes one, and its text comes from the signal
    /// that it was made with.
    NotAField,
    /// The element holds no image.
    NotAnImage,
    /// The element does not scroll, or it is no long list. See [`Tree::set_scrollable`] and
    /// [`Tree::bind_long_list`].
    CannotScroll,
    /// More than [`MAX_DEPTH`] elements would be inside of each other.
    TooDeep,
    /// The place is after the end of the children.
    NoSuchPlace {
        /// The place that was asked for.
        index: usize,
        /// The number of children.
        len: usize,
    },
    /// A number in the style is negative, too large or not a number.
    InvalidStyle {
        /// The name of the property.
        property: &'static str,
    },
    /// An element that was removed keeps its size, so this property cannot change then. See
    /// [`Tree::leave_to`].
    NeedsLayout {
        /// The name of the property.
        property: &'static str,
    },
    /// Two items of a list have the same key. See [`Tree::bind_list`].
    SameKey,
    /// The element cannot have the focus, or it is disabled or invisible.
    CannotFocus,
    /// No handle is left for another element.
    Full,
}

impl fmt::Display for TreeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Removed => write!(f, "the element was removed"),
            Self::Root => write!(f, "the root cannot be moved or removed"),
            Self::InsideItself => write!(f, "an element cannot move into itself"),
            Self::InsideLabel => write!(f, "a label cannot hold other elements"),
            Self::NotAnImage => write!(f, "the element is not an image"),
            Self::CannotScroll => write!(f, "the element does not scroll like this"),
            Self::NotALabel => write!(f, "the element is not a label"),
            Self::NotAField => write!(f, "the element is not a text field"),
            Self::TooDeep => write!(f, "more than {MAX_DEPTH} elements inside of each other"),
            Self::NoSuchPlace { index, len } => {
                write!(f, "place {index} does not exist among {len} children")
            }
            Self::InvalidStyle { property } => write!(f, "{property} is not a usable number"),
            Self::NeedsLayout { property } => {
                write!(f, "{property} cannot change after an element was removed")
            }
            Self::SameKey => write!(f, "two items of a list have the same key"),
            Self::CannotFocus => write!(f, "the element cannot have the focus now"),
            Self::Full => write!(f, "too many elements"),
        }
    }
}

impl std::error::Error for TreeError {}

/// What an element is, for screen readers and other tools.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum Role {
    /// Nothing worth mentioning, such as a box that only arranges others.
    #[default]
    Generic,
    /// Text to read.
    Label,
    /// A picture or icon.
    Image,
    /// Elements that belong together.
    Group,
    /// Something to press.
    Button,
    /// Something to turn on and off.
    Switch,
    /// Something to choose a number with.
    Slider,
    /// A list. Its children are [`Role::ListItem`]s.
    List,
    /// An entry of a list.
    ListItem,
    /// Things to choose from. Its children are [`Role::MenuItem`]s.
    Menu,
    /// An entry of a menu.
    MenuItem,
    /// A few words about something else.
    Tooltip,
    /// Shows where something is scrolled to.
    Scrollbar,
    /// A line of text to write.
    TextField,
    /// The same for a password. [`Tree::text`] only has a dot for each character.
    PasswordField,
}

/// Where layout put an element: in physical pixels, not rounded, relative to its parent.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Place {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) width: f32,
    pub(crate) height: f32,
}

/// Everything about one element, including its layout. Dropping it releases all of it.
#[derive(Debug)]
pub(crate) struct Element {
    pub(crate) parent: Option<ElementId>,
    pub(crate) children: Vec<ElementId>,
    pub(crate) style: BoxStyle,
    /// The text, if the element is a label. Most elements are not, so it takes 8 bytes there.
    pub(crate) label: Option<Box<Label>>,
    pub(crate) place: Place,
    /// Earlier results of layout. Empty if this element or one inside of it changed.
    pub(crate) cache: taffy::Cache,
    /// The place of its first command in the last picture. Only a hint, see `Changes`.
    pub(crate) drawn: u32,
    pub(crate) role: Role,
    pub(crate) focusable: bool,
    pub(crate) disabled: bool,
    pub(crate) cursor: Option<Cursor>,
    /// Most elements have none, so it takes 8 bytes there.
    pub(crate) extras: Option<Box<Extras>>,
}

#[derive(Debug, Default)]
pub(crate) struct Extras {
    name: Option<Box<str>>,
    bindings: Vec<Rc<dyn Binding>>,
    pub(crate) handlers: Vec<Handler>,
    pub(crate) states: Option<Derived<States>>,
    /// The corners of its shape, if that is not the box.
    pub(crate) outline: Option<Arc<[(f32, f32)]>>,
    pub(crate) picture: Option<Box<crate::image::Picture>>,
    pub(crate) moves: Option<Box<Moves>>,
    pub(crate) scroller: Option<Box<Scroller>>,
    pub(crate) writing: Option<Box<Writing>>,
    pub(crate) exchange: Option<Box<Exchange>>,
    /// What it is set to, for people who do not see it.
    pub(crate) setting: Option<Box<crate::Setting>>,
}

impl Extras {
    /// Ends everything that runs functions of the application.
    pub(crate) fn end(&mut self) {
        self.bindings = Vec::new();
        self.handlers = Vec::new();
        self.exchange = None;
        self.states = None;
    }
}

impl Element {
    fn new(parent: Option<ElementId>, style: BoxStyle) -> Self {
        Self {
            parent,
            children: Vec::new(),
            style,
            label: None,
            place: Place::default(),
            cache: taffy::Cache::new(),
            drawn: 0,
            role: Role::default(),
            focusable: false,
            disabled: false,
            cursor: None,
            extras: None,
        }
    }

    /// Forgets everything that came out of shaping.
    pub(crate) fn forget_text(&mut self) {
        if let Some(label) = &mut self.label {
            label.forget();
        }
        if let Some((writing, _)) = self.writing_mut() {
            writing.forget();
        }
    }

    pub(crate) fn set_parent(&mut self, parent: ElementId) {
        self.parent = Some(parent);
    }
}

/// The elements of a view. They live until they are removed.
///
/// There is always a root. It fills the view, whatever its style says about its size.
#[derive(Debug)]
pub struct Tree {
    pub(crate) elements: Arena<Element>,
    root: ElementId,
    /// Whether anything changed that may be visible.
    pub(crate) changed: bool,
    /// How often an element was marked, because something about it changed.
    pub(crate) marked: u64,
    /// The elements whose content needs a new layout, up to [`MAX_UNPLACED`]. Some of them can be
    /// removed by now.
    pub(crate) unplaced: Vec<ElementId>,
    pub(crate) bindings: Bindings,
    pub(crate) attention: Attention,
    pub(crate) shortcuts: Vec<(Shortcut, Handler)>,
    pub(crate) focus_ring: Option<FocusRing>,
    /// Whether something else can be under the pointer now. The clip, the opacity and the shape of
    /// an element count too.
    pub(crate) has_moved: bool,
    pub(crate) motions: Motions,
    pub(crate) scrolls: Scrolls,
    /// The fields whose line or cursor changed. Some of them can be removed by now.
    pub(crate) lines: Vec<ElementId>,
    pub(crate) blink: Blink,
    /// The view that used this tree last, and the state of its fonts. An application can swap
    /// the trees of two views, and then neither the layout nor `changed` belongs to the view
    /// that shows it now.
    shown_by: Option<(Arc<()>, Arc<()>)>,
}

impl Tree {
    pub(crate) fn new(runtime: &Runtime) -> Self {
        let mut elements = Arena::new();
        let root = elements
            .insert(Element::new(None, BoxStyle::default()))
            .expect("an empty arena has room");
        Self {
            elements,
            root,
            changed: true,
            marked: 0,
            unplaced: vec![root],
            bindings: Bindings::new(runtime),
            attention: Attention::default(),
            shortcuts: Vec::new(),
            focus_ring: Some(FocusRing::default()),
            has_moved: false,
            motions: Motions::default(),
            scrolls: Scrolls::default(),
            lines: Vec::new(),
            blink: Blink::default(),
            shown_by: None,
        }
    }

    /// What all state belongs to that the elements can use.
    pub fn runtime(&self) -> &Runtime {
        &self.bindings.runtime
    }

    /// The element that holds all others.
    pub fn root(&self) -> ElementId {
        self.root
    }

    /// The number of elements, including the root and those that were removed but can still be seen.
    #[allow(clippy::len_without_is_empty)] // The root is always there.
    pub fn len(&self) -> usize {
        self.elements.len()
    }

    /// Whether the element still exists.
    pub fn contains(&self, element: ElementId) -> bool {
        self.elements.get(element).is_some()
    }

    /// Adds an element after the other children of `parent`.
    pub fn add(&mut self, parent: ElementId, style: BoxStyle) -> Result<ElementId, TreeError> {
        let end = self.children(parent)?.len();
        self.insert(parent, end, style)
    }

    /// Adds an element before the child that is at `index` now.
    pub fn insert(
        &mut self,
        parent: ElementId,
        index: usize,
        style: BoxStyle,
    ) -> Result<ElementId, TreeError> {
        style.check()?;
        let len = self.children(parent)?.len();
        if index > len {
            return Err(TreeError::NoSuchPlace { index, len });
        }
        if self.depth(parent) + 1 >= MAX_DEPTH {
            return Err(TreeError::TooDeep);
        }
        if self.element(parent)?.label.is_some() {
            return Err(TreeError::InsideLabel);
        }
        let element = Element::new(Some(parent), style);
        let id = self.elements.insert(element).ok_or(TreeError::Full)?;
        self.element_mut(parent)?.children.insert(index, id);
        self.mark(parent, Affects::Content);
        Ok(id)
    }

    /// Adds an element that shows a text, after the other children of `parent`.
    ///
    /// Its box can be styled like any other with [`Tree::set_style`].
    pub fn add_label(
        &mut self,
        parent: ElementId,
        text: &str,
        style: TextStyle,
    ) -> Result<ElementId, TreeError> {
        style.check()?;
        let id = self.add(parent, BoxStyle::default())?;
        let element = self.element_mut(id)?;
        element.label = Some(Box::new(Label::new(text, style)));
        element.role = Role::Label;
        Ok(id)
    }

    /// The text of a label, or what a field shows. That is not always what somebody wrote: a password has a
    /// dot for each character.
    pub fn text(&self, label: ElementId) -> Result<&str, TreeError> {
        Ok(&self.label(label)?.text)
    }

    /// Replaces the text of a label.
    pub fn set_text(&mut self, label: ElementId, text: &str) -> Result<(), TreeError> {
        if self.element(label)?.writing().is_some() {
            return Err(TreeError::NotALabel);
        }
        let current = self.label_mut(label)?;
        if *current.text != *text {
            current.text = text.into();
            self.mark(label, Property::Text.definition().affects);
        }
        Ok(())
    }

    /// The style of the text of a label.
    pub fn text_style(&self, label: ElementId) -> Result<&TextStyle, TreeError> {
        let style = self.element(label)?.wanted_text();
        style.ok_or(TreeError::NotALabel)
    }

    /// Replaces the style of the text of a label. A new colour shapes nothing again.
    pub fn set_text_style(&mut self, label: ElementId, style: TextStyle) -> Result<(), TreeError> {
        style.check()?;
        if self.element(label)?.has_tracks() && self.text_style(label)? != &style {
            return self.aim(label, |wanted| wanted.text = Some(style));
        }
        let current = self.label_mut(label)?;
        if let Some(affects) = current.style.change(&style) {
            current.style = style;
            self.mark(label, affects);
        }
        Ok(())
    }

    /// Moves an element with everything inside of it. Handles stay valid.
    ///
    /// `index` is its place among the children of `parent` afterwards.
    pub fn move_to(
        &mut self,
        element: ElementId,
        parent: ElementId,
        index: usize,
    ) -> Result<(), TreeError> {
        let old_parent = self.parent(element)?.ok_or(TreeError::Root)?;
        let siblings = self.children(parent)?;
        let len = siblings.len() - usize::from(old_parent == parent);
        if index > len {
            return Err(TreeError::NoSuchPlace { index, len });
        }
        if siblings.get(index) == Some(&element) {
            return Ok(());
        }
        if self.ancestors(parent).any(|above| above == element) {
            return Err(TreeError::InsideItself);
        }
        if self.element(parent)?.label.is_some() {
            return Err(TreeError::InsideLabel);
        }
        if self.depth(parent) + self.height(element) >= MAX_DEPTH {
            return Err(TreeError::TooDeep);
        }
        self.unlink(element, old_parent);
        self.element_mut(parent)?.children.insert(index, element);
        self.element_mut(element)?.parent = Some(parent);
        if old_parent != parent {
            self.element_mut(element)?.forget_place();
        }
        self.mark(old_parent, Affects::Content);
        self.mark(parent, Affects::Content);
        Ok(())
    }

    /// Removes an element and everything inside of it. It can still be seen for a while if it has a
    /// way to leave, see [`Tree::leave_to`].
    pub fn remove(&mut self, element: ElementId) -> Result<(), TreeError> {
        let parent = self.parent(element)?.ok_or(TreeError::Root)?;
        self.settle_focus(&[element]);
        let mut siblings = self.children(parent)?.iter();
        let at = siblings.position(|child| *child == element).unwrap_or(0);
        self.unlink(element, parent);
        self.mark(parent, Affects::Content);
        self.let_go(parent, vec![(at, element)]);
        Ok(())
    }

    /// The element that holds this one. The root has none.
    pub fn parent(&self, element: ElementId) -> Result<Option<ElementId>, TreeError> {
        Ok(self.element(element)?.parent)
    }

    /// The children in the order in which they are placed and drawn.
    pub fn children(&self, element: ElementId) -> Result<&[ElementId], TreeError> {
        Ok(&self.element(element)?.children)
    }

    /// The current style. What can be seen may still be on the way to it, see [`Tree::animate`].
    pub fn style(&self, element: ElementId) -> Result<&BoxStyle, TreeError> {
        Ok(self.element(element)?.wanted())
    }

    /// Replaces the style. Layout runs again only if it can be affected, and only as far out as
    /// sizes can follow from it. So a part with a fixed size keeps its changes to itself.
    pub fn set_style(&mut self, element: ElementId, style: BoxStyle) -> Result<(), TreeError> {
        style.check()?;
        let found = self.element(element)?;
        if found.has_tracks() {
            if *found.wanted() == style {
                return Ok(());
            }
            return self.aim(element, |wanted| wanted.own = style);
        }
        let current = &mut self.element_mut(element)?.style;
        if let Some(affects) = current.change(&style) {
            *current = style;
            self.mark(element, affects);
        }
        Ok(())
    }

    /// What the element is.
    pub fn role(&self, element: ElementId) -> Result<Role, TreeError> {
        Ok(self.element(element)?.role)
    }

    /// Says what the element is.
    pub fn set_role(&mut self, element: ElementId, role: Role) -> Result<(), TreeError> {
        self.element_mut(element)?.role = role;
        Ok(())
    }

    /// The name that a screen reader would say.
    pub fn name(&self, element: ElementId) -> Result<Option<&str>, TreeError> {
        let extras = self.element(element)?.extras.as_deref();
        Ok(extras.and_then(|extras| extras.name.as_deref()))
    }

    /// Sets the name that a screen reader would say.
    pub fn set_name(&mut self, element: ElementId, name: Option<&str>) -> Result<(), TreeError> {
        let extras = &mut self.element_mut(element)?.extras;
        if name.is_some() || extras.is_some() {
            extras.get_or_insert_default().name = name.map(Into::into);
        }
        Ok(())
    }

    /// Starts again if another view used this tree before, or if there are new fonts.
    pub(crate) fn show_in(&mut self, view: &Arc<()>, fonts: &Fonts) {
        let fonts = &fonts.version;
        let same = |(by, with): &_| Arc::ptr_eq(by, view) && Arc::ptr_eq(with, fonts);
        if !self.shown_by.as_ref().is_some_and(same) {
            self.forget_layout();
            self.shown_by = Some((Arc::clone(view), Arc::clone(fonts)));
        }
    }

    /// Forgets every result of layout and shaping, because each one depends on the scale.
    pub(crate) fn forget_layout(&mut self) {
        self.finish_all();
        for element in self.elements.iter_mut() {
            element.cache.clear();
            element.forget_text();
        }
        self.place_all();
    }

    /// Lays out from the root the next time. What did not change is still known.
    pub(crate) fn place_all(&mut self) {
        self.place(self.root);
        self.changed = true;
        self.has_moved = true;
        self.motions.jumps = true;
    }

    /// Lays out the content of an element the next time.
    fn place(&mut self, id: ElementId) {
        // Nothing follows the root, because everything is inside of it.
        if self.unplaced.contains(&id) || self.unplaced.contains(&self.root) {
            return;
        }
        if id == self.root || self.unplaced.len() == MAX_UNPLACED {
            self.unplaced.clear();
            self.unplaced.push(self.root);
        } else {
            self.unplaced.push(id);
        }
    }

    fn label(&self, id: ElementId) -> Result<&Label, TreeError> {
        let label = self.element(id)?.label.as_deref();
        label.ok_or(TreeError::NotALabel)
    }

    pub(crate) fn label_mut(&mut self, id: ElementId) -> Result<&mut Label, TreeError> {
        let label = self.element_mut(id)?.label.as_deref_mut();
        label.ok_or(TreeError::NotALabel)
    }

    pub(crate) fn element(&self, id: ElementId) -> Result<&Element, TreeError> {
        self.elements.get(id).ok_or(TreeError::Removed)
    }

    /// What most elements do not have.
    pub(crate) fn extras(&self, id: ElementId) -> Option<&Extras> {
        self.elements.get(id)?.extras.as_deref()
    }

    pub(crate) fn extras_mut(&mut self, id: ElementId) -> Result<&mut Extras, TreeError> {
        Ok(self.element_mut(id)?.extras.get_or_insert_default())
    }

    pub(crate) fn element_mut(&mut self, id: ElementId) -> Result<&mut Element, TreeError> {
        self.elements.get_mut(id).ok_or(TreeError::Removed)
    }

    /// Notes that something about an element changed, and forgets the results that it affects.
    pub(crate) fn mark(&mut self, id: ElementId, affects: Affects) {
        self.changed = true;
        self.has_moved = true;
        self.marked += 1;
        if affects == Affects::Text
            && let Ok(element) = self.element_mut(id)
        {
            element.forget_text();
        }
        if affects == Affects::Line && !self.lines.contains(&id) {
            self.lines.push(id);
        }
        if affects <= Affects::Line {
            return;
        }
        let parent = self.elements.get(id).and_then(|element| element.parent);
        let from = match affects {
            Affects::Size => parent.unwrap_or(id),
            _ => id,
        };
        self.place(from);
        // What is known about an element depends on everything inside of it.
        let mut next = Some(id);
        while let Some(element) = next.and_then(|id| self.elements.get_mut(id)) {
            // Layout fills caches from the root down. If this one is empty, so are those above.
            if let ClearState::AlreadyEmpty = element.cache.clear() {
                break;
            }
            next = element.parent;
        }
    }

    /// Puts the rows of a list in order, before all other children, and removes those in `gone`.
    /// Ignores rows that the application moved elsewhere.
    pub(crate) fn arrange(
        &mut self,
        list: ElementId,
        mut rows: Vec<ElementId>,
        mut gone: Vec<ElementId>,
    ) -> Result<(), TreeError> {
        let is_here = |row: &ElementId| self.parent(*row) == Ok(Some(list));
        rows.retain(is_here);
        gone.retain(is_here);
        let children = self.children(list)?;
        if gone.is_empty() && children.starts_with(&rows) {
            return Ok(());
        }
        self.settle_focus(&gone);
        let children = self.children(list)?;
        let gone: HashSet<_> = gone.into_iter().collect();
        let known: HashSet<_> = rows.iter().chain(&gone).copied().collect();
        rows.extend(children.iter().filter(|child| !known.contains(child)));
        let mut stay = 0;
        let mut leave = Vec::with_capacity(gone.len());
        for child in children {
            match gone.contains(child) {
                true => leave.push((stay, *child)),
                false => stay += 1,
            }
        }
        self.element_mut(list)?.children = rows;
        self.mark(list, Affects::Content);
        self.let_go(list, leave);
        Ok(())
    }

    /// Drops elements that nothing holds any more, and everything inside of them.
    pub(crate) fn discard(&mut self, mut doomed: Vec<ElementId>) {
        while let Some(id) = doomed.pop() {
            if let Some(gone) = self.elements.remove(id) {
                doomed.extend_from_slice(&gone.children);
                doomed.extend(gone.leaving().iter().map(|(_, id)| id));
            }
        }
    }

    /// The bindings of an element, or none if it was removed.
    pub(crate) fn bindings_of(&self, id: ElementId) -> &[Rc<dyn Binding>] {
        let extras = self.elements.get(id).and_then(|e| e.extras.as_deref());
        extras.map_or(&[], |extras| &extras.bindings)
    }

    /// Gives a binding to an element. Returns the one whose place it took.
    pub(crate) fn keep_binding(
        &mut self,
        id: ElementId,
        new: Rc<dyn Binding>,
    ) -> Result<Option<Rc<dyn Binding>>, TreeError> {
        let extras = &mut self.element_mut(id)?.extras;
        let bindings = &mut extras.get_or_insert_default().bindings;
        let mut same = bindings
            .iter_mut()
            .filter(|b| b.property() == new.property());
        if let Some(old) = same.next() {
            return Ok(Some(std::mem::replace(old, new)));
        }
        // Most elements have one binding or none.
        bindings.reserve_exact(1);
        bindings.push(new);
        Ok(None)
    }

    /// Takes the binding with this name away from an element.
    pub(crate) fn drop_binding(&mut self, id: ElementId, name: &str) -> Option<Rc<dyn Binding>> {
        let bindings = &mut self.elements.get_mut(id)?.extras.as_mut()?.bindings;
        let at = bindings.iter().position(|b| b.property() == name)?;
        Some(bindings.remove(at))
    }

    fn unlink(&mut self, element: ElementId, parent: ElementId) {
        if let Some(parent) = self.elements.get_mut(parent) {
            parent.children.retain(|child| *child != element);
        }
    }

    /// The element itself, its parent, and so on up to the root.
    pub(crate) fn ancestors(&self, id: ElementId) -> impl Iterator<Item = ElementId> {
        std::iter::successors(Some(id), |id| self.elements.get(*id)?.parent)
    }

    /// The number of elements around this one.
    pub(crate) fn depth(&self, id: ElementId) -> usize {
        self.ancestors(id).count() - 1
    }

    /// The number of levels, counting the element itself. Never more than [`MAX_DEPTH`].
    fn height(&self, id: ElementId) -> usize {
        let Some(element) = self.elements.get(id) else {
            return 1;
        };
        let leaving = element.leaving().iter().map(|(_, id)| id);
        let inside = element.children.iter().chain(leaving);
        1 + inside.map(|id| self.height(*id)).max().unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn add(tree: &mut Tree, parent: ElementId) -> ElementId {
        tree.add(parent, BoxStyle::default()).unwrap()
    }

    #[test]
    fn moving_keeps_handles_and_order() {
        let mut tree = Tree::new(&Runtime::new());
        let root = tree.root();
        let [a, b, c] = [(); 3].map(|()| add(&mut tree, root));
        let inner = add(&mut tree, a);
        tree.move_to(a, root, 2).unwrap();
        assert_eq!(tree.children(root).unwrap(), [b, c, a]);
        tree.move_to(a, b, 0).unwrap();
        assert_eq!(tree.children(root).unwrap(), [b, c]);
        assert_eq!(tree.parent(inner), Ok(Some(a)));
        assert_eq!(tree.parent(a), Ok(Some(b)));
    }

    #[test]
    fn removing_takes_everything_inside() {
        let mut tree = Tree::new(&Runtime::new());
        let root = tree.root();
        let outer = add(&mut tree, root);
        let inner = add(&mut tree, outer);
        tree.remove(outer).unwrap();
        assert_eq!(tree.len(), 1);
        assert!(!tree.contains(outer) && !tree.contains(inner));
        assert_eq!(tree.remove(inner), Err(TreeError::Removed));
        let gone = tree.add(outer, BoxStyle::default());
        assert_eq!(gone, Err(TreeError::Removed));
    }

    #[test]
    fn impossible_changes_are_refused() {
        let mut tree = Tree::new(&Runtime::new());
        let root = tree.root();
        let outer = add(&mut tree, root);
        let inner = add(&mut tree, outer);
        assert_eq!(tree.remove(root), Err(TreeError::Root));
        assert_eq!(tree.move_to(root, outer, 0), Err(TreeError::Root));
        let inside = Err(TreeError::InsideItself);
        assert_eq!(tree.move_to(outer, inner, 0), inside);
        assert_eq!(tree.move_to(outer, outer, 0), inside);
        assert_eq!(
            tree.move_to(outer, root, 1),
            Err(TreeError::NoSuchPlace { index: 1, len: 0 })
        );
        assert_eq!(tree.children(root).unwrap(), [outer]);
    }

    #[test]
    fn the_depth_is_limited_for_new_and_moved_elements() {
        let mut tree = Tree::new(&Runtime::new());
        let root = tree.root();
        let mut deepest = root;
        for _ in 1..MAX_DEPTH {
            deepest = add(&mut tree, deepest);
        }
        let deeper = tree.add(deepest, BoxStyle::default());
        assert_eq!(deeper, Err(TreeError::TooDeep));
        let above = tree.parent(deepest).unwrap().unwrap();
        let pair = add(&mut tree, root);
        add(&mut tree, pair);
        assert_eq!(tree.move_to(pair, above, 0), Err(TreeError::TooDeep));
        let single = tree.children(pair).unwrap()[0];
        assert_eq!(tree.move_to(single, above, 0), Ok(()));
    }

    #[test]
    fn labels_hold_text_and_nothing_else() {
        let mut tree = Tree::new(&Runtime::new());
        let root = tree.root();
        let label = tree.add_label(root, "one", TextStyle::default()).unwrap();
        assert_eq!(tree.role(label), Ok(Role::Label));
        tree.set_text(label, "two").unwrap();
        assert_eq!(tree.text(label), Ok("two"));
        let inside = Err(TreeError::InsideLabel);
        assert_eq!(tree.add(label, BoxStyle::default()), inside);
        let other = add(&mut tree, root);
        assert_eq!(tree.move_to(other, label, 0), Err(TreeError::InsideLabel));
        assert_eq!(tree.text(other), Err(TreeError::NotALabel));
        assert_eq!(tree.set_text(other, "no"), Err(TreeError::NotALabel));
        let style = TextStyle {
            size: -1.0,
            ..TextStyle::default()
        };
        let refused = TreeError::InvalidStyle { property: "size" };
        assert_eq!(tree.add_label(root, "no", style.clone()), Err(refused));
        assert_eq!(tree.set_text_style(label, style), Err(refused));
        assert_eq!(tree.len(), 3);
    }

    #[test]
    fn a_role_and_a_name_are_stored() {
        let mut tree = Tree::new(&Runtime::new());
        let root = tree.root();
        let element = add(&mut tree, root);
        assert_eq!(tree.role(element), Ok(Role::Generic));
        tree.set_role(element, Role::Button).unwrap();
        tree.set_name(element, Some("New note")).unwrap();
        assert_eq!(tree.role(element), Ok(Role::Button));
        assert_eq!(tree.name(element), Ok(Some("New note")));
    }
}
