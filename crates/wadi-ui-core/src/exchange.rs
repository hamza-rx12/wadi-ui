//! What goes from one place to another: copied and pasted, or dragged and dropped.

use std::cell::RefCell;
use std::fmt;
use std::path::PathBuf;
use std::rc::Rc;

use crate::field::Hit;
use crate::fonts::Fonts;
use crate::input::{Attention, Clipboard, Request};
use crate::typing::Written;
use crate::{ElementId, Tree, TreeError, View};

/// So far the pointer moves with a button held until that is no click any more, in logical pixels.
const PULL: f64 = 5.0;

/// Something that somebody copies or drags, also from one application to another.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Content {
    /// A text.
    Text(String),
    /// Files and folders by their absolute paths. Nobody looked whether they exist.
    Files(Vec<PathBuf>),
}

impl Content {
    /// What it is.
    pub fn kinds(&self) -> Kinds {
        match self {
            Self::Text(_) => Kinds::TEXT,
            Self::Files(_) => Kinds::FILES,
        }
    }

    /// What it can become. Files are also a text with one path on each line.
    pub fn offers(&self) -> Kinds {
        match self {
            Self::Text(_) => Kinds::TEXT,
            Self::Files(_) => Kinds::ALL,
        }
    }

    /// The same as one of these kinds, if that is possible.
    pub fn into_one_of(self, kinds: Kinds) -> Option<Self> {
        match self {
            Self::Files(paths) if !kinds.files => {
                let paths: Vec<_> = paths.iter().map(|path| path.to_string_lossy()).collect();
                kinds.text.then(|| Self::Text(paths.join("\n")))
            }
            Self::Text(_) if !kinds.text => None,
            content => Some(content),
        }
    }
}

impl From<String> for Content {
    fn from(text: String) -> Self {
        Self::Text(text)
    }
}

impl From<&str> for Content {
    fn from(text: &str) -> Self {
        Self::Text(text.to_owned())
    }
}

impl From<Vec<PathBuf>> for Content {
    fn from(paths: Vec<PathBuf>) -> Self {
        Self::Files(paths)
    }
}

/// Kinds of [`Content`], for example those that an element takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Hash)]
#[allow(missing_docs)]
pub struct Kinds {
    pub text: bool,
    pub files: bool,
}

impl Kinds {
    /// Nothing.
    pub const NONE: Self = Self {
        text: false,
        files: false,
    };
    /// Only text.
    pub const TEXT: Self = Self {
        text: true,
        files: false,
    };
    /// Only files.
    pub const FILES: Self = Self {
        text: false,
        files: true,
    };
    /// Everything.
    pub const ALL: Self = Self {
        text: true,
        files: true,
    };

    /// Those that both have.
    pub fn and(self, other: Self) -> Self {
        Self {
            text: self.text && other.text,
            files: self.files && other.files,
        }
    }

    /// Those that one of them has.
    pub fn or(self, other: Self) -> Self {
        Self {
            text: self.text || other.text,
            files: self.files || other.files,
        }
    }

    /// Whether there is any.
    pub fn any(self) -> bool {
        self != Self::NONE
    }
}

type Take = Rc<RefCell<dyn FnMut(&Content)>>;
type Give = Rc<RefCell<dyn FnMut() -> Option<Content>>>;

/// The functions of an element for this.
#[derive(Default)]
pub(crate) struct Exchange {
    takes: Option<(Kinds, Take)>,
    gives: Option<Give>,
}

impl fmt::Debug for Exchange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Exchange")
    }
}

/// One of these functions, which is next.
#[derive(Clone)]
pub(crate) enum Trade {
    Take(Take, Content),
    /// For a drag, or else for the clipboard.
    Give(Give, bool),
}

impl fmt::Debug for Trade {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Trade")
    }
}

impl Trade {
    /// Runs it, unless it is running already. Returns what somebody drags or copies.
    pub(crate) fn run(&self) -> Option<Request> {
        match self {
            Self::Take(take, content) => {
                if let Ok(mut take) = take.try_borrow_mut() {
                    take(content);
                }
                None
            }
            Self::Give(give, drags) => {
                let content = give.try_borrow_mut().ok().and_then(|mut give| give())?;
                Some(match drags {
                    true => Request::Drag(content),
                    false => Request::Copy(Clipboard::Copied, content),
                })
            }
        }
    }
}

/// What a view knows about it.
#[derive(Debug, Default)]
pub(crate) struct Exchanging {
    /// Where something is that somebody drags over the view, and what it can be.
    over: Option<((f64, f64), Kinds)>,
    /// As what it would be taken. The other side knows this.
    accepted: Kinds,
    /// Where the button went down on something that can be dragged, and on what.
    grip: Option<((f64, f64), ElementId)>,
    /// Where somebody let go of what looked like files. It can still turn out to be a text.
    dropped: Option<(f64, f64)>,
    /// The function that is next.
    pub(crate) next: Option<Trade>,
}

/// Copying, pasting and dragging.
impl Tree {
    /// Runs a function with what somebody drops on an element, and with what they paste while it or
    /// something inside of it has the focus. Only these kinds arrive. A second function takes the place of
    /// the first.
    ///
    /// The innermost element that takes something gets it. If there are files, only elements that take
    /// files count. Addresses in the web are no files, but a text. Fields take text without this. While something is over the element that would take it,
    /// [`States::dropping`](crate::States::dropping) is `true`.
    ///
    /// ```
    /// # use wadi_ui_core::{BoxStyle, Content, Kinds, Runtime, View, Viewport};
    /// # let mut view = View::new(Viewport::new(200, 100, 1.0)?, &Runtime::new());
    /// # let tree = view.tree_mut();
    /// let page = tree.add(tree.root(), BoxStyle::default())?;
    /// tree.on_receive(page, Kinds::FILES, |content| {
    ///     if let Content::Files(paths) = content {
    ///         println!("{} files", paths.len());
    ///     }
    /// })?;
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn on_receive(
        &mut self,
        element: ElementId,
        kinds: Kinds,
        take: impl FnMut(&Content) + 'static,
    ) -> Result<(), TreeError> {
        self.exchange_mut(element)?.takes = Some((kinds, Rc::new(RefCell::new(take))));
        Ok(())
    }

    /// Lets people drag something out of an element, also into other applications, and copy it while the
    /// element has the focus. The function says what. `None` means that there is nothing now. A second
    /// function takes the place of the first.
    ///
    /// Whoever gets it gets a copy, and nobody says what happened to it. In a field, the selected text can
    /// be dragged and copied without this. Something inside of the element that reacts to a press, such as a
    /// button, does not start a drag.
    pub fn on_give(
        &mut self,
        element: ElementId,
        give: impl FnMut() -> Option<Content> + 'static,
    ) -> Result<(), TreeError> {
        self.exchange_mut(element)?.gives = Some(Rc::new(RefCell::new(give)));
        Ok(())
    }

    fn exchange_mut(&mut self, element: ElementId) -> Result<&mut Exchange, TreeError> {
        let element = self.element_mut(element)?;
        let extras = element.extras.get_or_insert_default();
        Ok(extras.exchange.get_or_insert_default())
    }

    fn exchange(&self, element: ElementId) -> Option<&Exchange> {
        self.extras(element)?.exchange.as_deref()
    }

    pub(crate) fn is_field(&self, id: ElementId) -> bool {
        let element = self.elements.get(id);
        element.is_some_and(|element| element.writing().is_some())
    }

    /// What an element takes itself.
    fn takes(&self, id: ElementId) -> Kinds {
        let takes = self.exchange(id).and_then(|all| all.takes.as_ref());
        let own = takes.map_or(Kinds::NONE, |(kinds, _)| *kinds);
        match self.is_field(id) {
            true => own.or(Kinds::TEXT),
            false => own,
        }
    }

    /// The first of these elements that takes something of what is offered, and as what.
    fn taker(&self, path: &[ElementId], offered: Kinds) -> Option<(ElementId, Kinds)> {
        if !path.first().is_some_and(|id| self.is_enabled(*id)) {
            return None;
        }
        // An application that offers files often offers their names as a text too.
        [Kinds::FILES, Kinds::TEXT].into_iter().find_map(|kind| {
            let is_right = |id: &&ElementId| self.takes(**id).and(offered).and(kind).any();
            path.iter().find(is_right).map(|id| (*id, kind))
        })
    }

    /// Whether a text that is dropped goes into the field itself, and not to a function.
    fn lands_in_field(&self, taker: ElementId, kinds: Kinds) -> bool {
        let own = self.exchange(taker).and_then(|all| all.takes.as_ref());
        kinds.text && self.is_field(taker) && own.is_none_or(|(own, _)| !own.text)
    }

    /// What these elements take of what is offered, all together.
    fn all_takes(&self, path: &[ElementId], offered: Kinds) -> Kinds {
        let is_enabled = path.first().is_some_and(|id| self.is_enabled(*id));
        let all = path.iter().filter(|_| is_enabled);
        let all = all.map(|id| self.takes(*id));
        all.fold(Kinds::NONE, Kinds::or).and(offered)
    }

    /// The function that says what somebody drags or copies from an element.
    fn gives(&self, id: ElementId) -> Option<Give> {
        self.exchange(id)?.gives.clone()
    }
}

impl View {
    /// Something is dragged over the view, or it left.
    pub(crate) fn drag_over(&mut self, over: Option<((f64, f64), Kinds)>, fonts: &mut Fonts) {
        self.exchanging.over = over;
        self.aim();
        let field = self.tree.attention.dropping;
        let field = field.filter(|id| self.tree.lands_in_field(*id, self.exchanging.accepted));
        if let (Some(field), Some((at, _))) = (field, over) {
            self.point_at(field, at, Hit::Land, fonts);
        }
    }

    /// Finds out who would get what is over the view. Elements can move below it.
    pub(crate) fn aim(&mut self) {
        let taker = self.exchanging.over.and_then(|(at, offered)| {
            let path = self.path_at(at);
            self.tree.taker(&path, offered)
        });
        let element = taker.map(|(element, _)| element);
        let old = self.tree.attention.dropping;
        if old != element {
            let change = |attention: &mut Attention| attention.dropping = element;
            self.tree.attend(change);
            if let Some(old) = old.filter(|id| self.tree.is_field(*id)) {
                // It is there, or it would be no field.
                let _ = self.tree.write(old, |writing, _| writing.landing = None);
            }
        }
        let kinds = taker.map_or(Kinds::NONE, |(_, kinds)| kinds);
        let is_other = std::mem::replace(&mut self.exchanging.accepted, kinds) != kinds;
        if is_other && self.exchanging.over.is_some() {
            self.requests.push(Request::Accept(kinds));
        }
    }

    /// Somebody let go of what they dragged. It comes later.
    pub(crate) fn drop_here(&mut self, fonts: &mut Fonts) {
        self.aim();
        let Some((at, offered)) = self.exchanging.over else {
            // It left before, but whoever dragged it has to know.
            self.requests.push(Request::Drop(None));
            return;
        };
        let kinds = self.exchanging.accepted;
        let taker = self.tree.attention.dropping.filter(|_| kinds.any());
        let field = taker.filter(|id| self.tree.lands_in_field(*id, kinds));
        match field {
            Some(field) => self.land(field, at, fonts),
            None => self.exchanging.dropped = Some(at),
        }
        // What arrives decides in the end who gets it.
        let path = self.path_at(at);
        let kinds = self.tree.all_takes(&path, offered);
        let innermost = path.first().filter(|_| taker.is_some());
        self.requests
            .push(Request::Drop(innermost.map(|id| (*id, kinds))));
        self.exchanging.accepted = Kinds::NONE;
        self.drag_over(None, fonts);
    }

    /// Brings the cursor to the place in a field where a text was dropped.
    fn land(&mut self, field: ElementId, at: (f64, f64), fonts: &mut Fonts) {
        self.dispatch.clicks = 0;
        self.point_at(field, at, Hit::Place, fonts);
        self.let_go_of(field);
        self.tree
            .attend(|attention| attention.focused = Some(field));
    }

    /// Asks for what somebody copied or selected.
    pub(crate) fn ask_for(&mut self, from: Clipboard, element: ElementId, kinds: Kinds) {
        self.exchanging.dropped = None;
        self.requests.push(Request::Paste(from, element, kinds));
    }

    /// Gives what arrived to the element that takes it.
    pub(crate) fn receive(&mut self, element: ElementId, content: Content, fonts: &mut Fonts) {
        let dropped = self.exchanging.dropped.take();
        if !self.tree.contains(element) {
            return;
        }
        let path: Vec<_> = self.tree.ancestors(element).collect();
        let Some((taker, kinds)) = self.tree.taker(&path, content.kinds()) else {
            return;
        };
        if self.tree.lands_in_field(taker, kinds) {
            if let Content::Text(text) = content {
                if let Some(at) = dropped {
                    self.land(taker, at, fonts);
                }
                self.write(taker, Written::Paste(text), fonts);
            }
            return;
        }
        let takes = self.tree.exchange(taker).and_then(|all| all.takes.as_ref());
        self.exchanging.next = takes.map(|(_, take)| Trade::Take(Rc::clone(take), content));
    }

    /// Asks for what somebody copied. Returns whether one of these elements takes anything.
    pub(crate) fn ask_to_paste(&mut self, path: &[ElementId]) -> bool {
        let kinds = self.tree.all_takes(path, Kinds::ALL);
        if let Some(element) = path.first().filter(|_| kinds.any()) {
            self.ask_for(Clipboard::Copied, *element, kinds);
        }
        kinds.any()
    }

    /// Copies what one of these elements gives. Returns whether one gives anything.
    pub(crate) fn ask_to_copy(&mut self, path: &[ElementId]) -> bool {
        let is_enabled = path.first().is_some_and(|id| self.tree.is_enabled(*id));
        let mut all = path.iter().filter(|_| is_enabled);
        let giver = all.find_map(|id| self.tree.gives(*id));
        let has_giver = giver.is_some();
        self.exchanging.next = giver.map(|give| Trade::Give(give, false));
        has_giver
    }

    /// Notes where the button went down, if something there can be dragged. `pressed` is the innermost
    /// element that does something with a press. What is around that one cannot be dragged from there, or
    /// nobody could use a slider on something that can.
    pub(crate) fn grip(&mut self, path: &[ElementId], pressed: Option<ElementId>) {
        let mut element = None;
        for id in path {
            let can_drag = self.tree.is_field(*id) || self.tree.gives(*id).is_some();
            element = can_drag.then_some(*id);
            if can_drag || pressed == Some(*id) {
                break;
            }
        }
        self.exchanging.grip = self.dispatch.position.zip(element);
    }

    pub(crate) fn lose_grip(&mut self) {
        self.exchanging.grip = None;
    }

    /// Finds out whether the pointer went so far that this is a drag, once for each press. A function can
    /// still say that there is nothing to drag.
    pub(crate) fn pull(&mut self, (x, y): (f64, f64)) {
        let far = |(from, _): &mut ((f64, f64), ElementId)| {
            let distance = (x - from.0).hypot(y - from.1);
            distance > PULL
        };
        let Some((_, element)) = self.exchanging.grip.take_if(far) else {
            return;
        };
        if self.tree.is_field(element) {
            let writing = self.tree.elements.get(element).and_then(|e| e.writing());
            let grabbed = writing.filter(|writing| writing.is_grabbed());
            // Otherwise the pointer selects something.
            if let Some(text) = grabbed.and_then(|writing| writing.selected()) {
                let content = Content::Text(text.to_owned());
                self.start_drag(Request::Drag(content));
            }
            return;
        }
        let give = self.tree.gives(element);
        self.exchanging.next = give.map(|give| Trade::Give(give, true));
    }

    /// From now on the pointer belongs to whoever shows the drag, so the press is over.
    pub(crate) fn start_drag(&mut self, request: Request) {
        if matches!(request, Request::Drag(_)) {
            self.end_press();
        }
        self.requests.push(request);
    }
}
