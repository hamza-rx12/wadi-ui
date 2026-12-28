//! The elements of a view and how they are connected.

use std::fmt;
use std::sync::Arc;

use taffy::ClearState;

use crate::arena::{Arena, ElementId};
use crate::style::BoxStyle;

/// How many elements can be inside of each other.
///
/// Layout calls itself for every level. A debug build ends the process somewhere between 200
/// and 400 levels on a thread with 2 MiB of stack, so the tree refuses more than this.
pub const MAX_DEPTH: usize = 128;

/// Why a change to the tree was refused. The tree is unchanged then.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TreeError {
    /// The element was removed.
    Removed,
    /// The root cannot be moved or removed.
    Root,
    /// An element cannot move into itself or one of its descendants.
    InsideItself,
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
    /// No handle is left for another element.
    Full,
}

impl fmt::Display for TreeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Removed => write!(f, "the element was removed"),
            Self::Root => write!(f, "the root cannot be moved or removed"),
            Self::InsideItself => write!(f, "an element cannot move into itself"),
            Self::TooDeep => write!(f, "more than {MAX_DEPTH} elements inside of each other"),
            Self::NoSuchPlace { index, len } => {
                write!(f, "place {index} does not exist among {len} children")
            }
            Self::InvalidStyle { property } => write!(f, "{property} is not a usable number"),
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
    /// Elements that belong together.
    Group,
    /// Something to press.
    Button,
    /// A list. Its children are [`Role::ListItem`]s.
    List,
    /// An entry of a list.
    ListItem,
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
    parent: Option<ElementId>,
    pub(crate) children: Vec<ElementId>,
    pub(crate) style: BoxStyle,
    pub(crate) place: Place,
    /// Earlier results of layout. Empty if this element or one inside of it changed.
    pub(crate) cache: taffy::Cache,
    role: Role,
    name: Option<Box<str>>,
}

impl Element {
    fn new(parent: Option<ElementId>, style: BoxStyle) -> Self {
        Self {
            parent,
            children: Vec::new(),
            style,
            place: Place::default(),
            cache: taffy::Cache::new(),
            role: Role::default(),
            name: None,
        }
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
    /// The view that used this tree last. An application can swap the trees of two views, and
    /// then neither the layout nor `changed` belongs to the view that shows it now.
    shown_by: Option<Arc<()>>,
}

impl Tree {
    pub(crate) fn new() -> Self {
        let mut elements = Arena::new();
        let root = elements
            .insert(Element::new(None, BoxStyle::default()))
            .expect("an empty arena has room");
        Self {
            elements,
            root,
            changed: true,
            shown_by: None,
        }
    }

    /// The element that holds all others.
    pub fn root(&self) -> ElementId {
        self.root
    }

    /// The number of elements, including the root.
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
        let element = Element::new(Some(parent), style);
        let id = self.elements.insert(element).ok_or(TreeError::Full)?;
        self.element_mut(parent)?.children.insert(index, id);
        self.mark_layout(parent);
        Ok(id)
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
        if self.depth(parent) + self.height(element) >= MAX_DEPTH {
            return Err(TreeError::TooDeep);
        }
        self.unlink(element, old_parent);
        self.element_mut(parent)?.children.insert(index, element);
        self.element_mut(element)?.parent = Some(parent);
        self.mark_layout(old_parent);
        self.mark_layout(parent);
        Ok(())
    }

    /// Removes an element and everything inside of it.
    pub fn remove(&mut self, element: ElementId) -> Result<(), TreeError> {
        let parent = self.parent(element)?.ok_or(TreeError::Root)?;
        self.unlink(element, parent);
        self.mark_layout(parent);
        let mut doomed = vec![element];
        while let Some(id) = doomed.pop() {
            if let Some(gone) = self.elements.remove(id) {
                doomed.extend(gone.children);
            }
        }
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

    /// The current style.
    pub fn style(&self, element: ElementId) -> Result<&BoxStyle, TreeError> {
        Ok(&self.element(element)?.style)
    }

    /// Replaces the style. Layout runs again only if it can be affected.
    pub fn set_style(&mut self, element: ElementId, style: BoxStyle) -> Result<(), TreeError> {
        style.check()?;
        let current = &mut self.element_mut(element)?.style;
        if *current == style {
            return Ok(());
        }
        let layout = current.layout_differs(&style);
        *current = style;
        if layout {
            self.mark_layout(element);
        }
        self.changed = true;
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
        Ok(self.element(element)?.name.as_deref())
    }

    /// Sets the name that a screen reader would say.
    pub fn set_name(&mut self, element: ElementId, name: Option<&str>) -> Result<(), TreeError> {
        self.element_mut(element)?.name = name.map(Into::into);
        Ok(())
    }

    /// Starts again if another view used this tree before.
    pub(crate) fn show_in(&mut self, view: &Arc<()>) {
        let known = self.shown_by.as_ref();
        if !known.is_some_and(|known| Arc::ptr_eq(known, view)) {
            self.forget_layout();
            self.shown_by = Some(Arc::clone(view));
        }
    }

    /// Forgets every result of layout, because each one depends on the scale.
    pub(crate) fn forget_layout(&mut self) {
        for element in self.elements.iter_mut() {
            element.cache.clear();
        }
        self.changed = true;
    }

    fn element(&self, id: ElementId) -> Result<&Element, TreeError> {
        self.elements.get(id).ok_or(TreeError::Removed)
    }

    fn element_mut(&mut self, id: ElementId) -> Result<&mut Element, TreeError> {
        self.elements.get_mut(id).ok_or(TreeError::Removed)
    }

    /// Forgets the layout of an element and of everything around it.
    fn mark_layout(&mut self, id: ElementId) {
        self.changed = true;
        let mut next = Some(id);
        while let Some(element) = next.and_then(|id| self.elements.get_mut(id)) {
            // Layout fills caches from the root down. If this one is empty, so are those above.
            if let ClearState::AlreadyEmpty = element.cache.clear() {
                break;
            }
            next = element.parent;
        }
    }

    fn unlink(&mut self, element: ElementId, parent: ElementId) {
        if let Some(parent) = self.elements.get_mut(parent) {
            parent.children.retain(|child| *child != element);
        }
    }

    /// The element itself, its parent, and so on up to the root.
    fn ancestors(&self, id: ElementId) -> impl Iterator<Item = ElementId> {
        std::iter::successors(Some(id), |id| self.elements.get(*id)?.parent)
    }

    /// The number of elements around this one.
    fn depth(&self, id: ElementId) -> usize {
        self.ancestors(id).count() - 1
    }

    /// The number of levels, counting the element itself. Never more than [`MAX_DEPTH`].
    fn height(&self, id: ElementId) -> usize {
        let children = self.elements.get(id).map_or(&[][..], |e| &e.children);
        1 + children.iter().map(|c| self.height(*c)).max().unwrap_or(0)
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
        let mut tree = Tree::new();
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
        let mut tree = Tree::new();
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
        let mut tree = Tree::new();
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
        let mut tree = Tree::new();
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
    fn a_role_and_a_name_are_stored() {
        let mut tree = Tree::new();
        let root = tree.root();
        let element = add(&mut tree, root);
        assert_eq!(tree.role(element), Ok(Role::Generic));
        tree.set_role(element, Role::Button).unwrap();
        tree.set_name(element, Some("New note")).unwrap();
        assert_eq!(tree.role(element), Ok(Role::Button));
        assert_eq!(tree.name(element), Ok(Some("New note")));
    }
}
