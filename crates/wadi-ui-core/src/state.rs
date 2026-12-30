//! State that knows who uses it.
//!
//! Values, derived values and bindings are nodes of a graph. A new value only marks what
//! depends on it. Derived values are computed when somebody reads them, and bindings run when
//! their tree is updated, so everything runs at most once however many values changed.
//!
//! The graph holds numbers and no owners. A signal lives as long as its handles, and a binding
//! as long as its element. So closures cannot keep each other alive in a circle.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::fmt;
use std::panic::Location;
use std::rc::{Rc, Weak};

use crate::ElementId;

/// Connects state with everything that uses it. One application has one.
///
/// A clone is the same runtime. It belongs to one thread.
#[derive(Clone, Default)]
pub struct Runtime(Rc<Shared>);

#[derive(Default)]
struct Shared {
    /// Never borrowed while code of the application runs.
    graph: RefCell<Graph>,
    /// The derived value or binding that is running. What it reads is noted.
    reader: Cell<Option<u32>>,
    /// Counts the bindings, so they can run in the order in which they were made.
    made: Cell<u64>,
    /// Whether nothing may move.
    is_still: Cell<bool>,
}

#[derive(Default)]
struct Graph {
    nodes: Vec<Node>,
    free_nodes: Vec<u32>,
    reads: Vec<Read>,
    free_reads: Vec<u32>,
    /// Work of [`Graph::mark`]. Empty in between, and kept for its memory.
    marks: Vec<(u32, Fresh)>,
}

struct Node {
    kind: Kind,
    /// What it read, in that order: the first and the last [`Read`], or [`NONE`].
    first_source: u32,
    last_source: u32,
    /// Who read it, the last one first.
    first_reader: u32,
    fresh: Fresh,
    /// Whether everything that depends on it knows that it is not fresh. A binding then waits
    /// in the queue of its tree.
    told: bool,
    /// Whether its closure is running now.
    runs: bool,
}

enum Kind {
    Value,
    Derived(Weak<dyn Compute>),
    Binding {
        made: u64,
        element: ElementId,
        queue: Rc<Queue>,
    },
}

/// The end of a list in [`Graph::reads`], or a node that was dropped.
const NONE: u32 = u32::MAX;

/// A node used the value of another one. This is an entry in two lists: the sources of the
/// reader, and the readers of the source.
struct Read {
    source: u32,
    reader: u32,
    next_source: u32,
    next_reader: u32,
    previous_reader: u32,
}

/// Whether the result of a node still fits its sources.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Fresh {
    Yes,
    /// Something further away changed. The derived values in between have to be asked first.
    Unknown,
    No,
}

/// A binding that has to run.
pub(crate) struct Waiting {
    pub(crate) made: u64,
    pub(crate) element: ElementId,
    /// The place that set the value.
    pub(crate) cause: Option<&'static Location<'static>>,
}

/// The bindings of one tree that have to run.
#[derive(Default)]
pub(crate) struct Queue {
    /// By their number, so the oldest comes first. A list is older than its rows, so it can
    /// remove a row before the bindings of that row ask for something that is gone.
    waiting: RefCell<BTreeMap<u64, Waiting>>,
    updates: Cell<u32>,
    is_updating: Cell<bool>,
}

/// Dropping it ends the update.
pub(crate) struct Update<'a> {
    pub(crate) number: u32,
    queue: &'a Queue,
}

impl Queue {
    /// Starts an update, or something that no update may interrupt. Returns `None` if one of
    /// them is going on.
    pub(crate) fn start(&self) -> Option<Update<'_>> {
        if self.is_updating.replace(true) {
            return None;
        }
        self.updates.set(self.updates.get().wrapping_add(1));
        Some(Update {
            number: self.updates.get(),
            queue: self,
        })
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.waiting.borrow().is_empty()
    }

    pub(crate) fn pop(&self) -> Option<Waiting> {
        self.waiting.borrow_mut().pop_first().map(|(_, next)| next)
    }
}

impl Drop for Update<'_> {
    fn drop(&mut self) {
        self.queue.is_updating.set(false);
    }
}

impl Graph {
    fn insert(&mut self, fresh: Fresh, kind: Kind) -> u32 {
        let node = Node {
            kind,
            first_source: NONE,
            last_source: NONE,
            first_reader: NONE,
            fresh,
            told: false,
            runs: false,
        };
        put(&mut self.nodes, &mut self.free_nodes, node)
    }

    fn at(&mut self, id: u32) -> &mut Node {
        &mut self.nodes[id as usize]
    }

    fn read(&mut self, id: u32) -> &mut Read {
        &mut self.reads[id as usize]
    }

    /// Notes that `reader` used `source`.
    fn link(&mut self, reader: u32, source: u32) {
        let next_reader = self.at(source).first_reader;
        // Finds most of the closures that read a value several times.
        if next_reader != NONE && self.read(next_reader).reader == reader {
            return;
        }
        let read = Read {
            source,
            reader,
            next_source: NONE,
            next_reader,
            previous_reader: NONE,
        };
        let id = put(&mut self.reads, &mut self.free_reads, read);
        if next_reader != NONE {
            self.read(next_reader).previous_reader = id;
        }
        self.at(source).first_reader = id;
        match std::mem::replace(&mut self.at(reader).last_source, id) {
            NONE => self.at(reader).first_source = id,
            last => self.read(last).next_source = id,
        }
        if self.at(source).told {
            // The source changed while it was computed, before this reader could be told.
            self.marks.push((reader, Fresh::Unknown));
            self.mark(None);
        }
    }

    /// Forgets what a node read.
    fn unlink_sources(&mut self, reader: u32) {
        let node = self.at(reader);
        node.last_source = NONE;
        let mut next = std::mem::replace(&mut node.first_source, NONE);
        while next != NONE {
            self.free_reads.push(next);
            let Read {
                source,
                next_source,
                next_reader,
                previous_reader,
                ..
            } = *self.read(next);
            if next_reader != NONE {
                self.read(next_reader).previous_reader = previous_reader;
            }
            if previous_reader != NONE {
                self.read(previous_reader).next_reader = next_reader;
            } else if source != NONE {
                self.at(source).first_reader = next_reader;
            }
            next = next_source;
        }
    }

    fn remove(&mut self, id: u32) {
        self.unlink_sources(id);
        // The entries stay with the readers, so that a reader can go through its sources while
        // code of the application drops some.
        let mut next = std::mem::replace(&mut self.at(id).first_reader, NONE);
        while next != NONE {
            let read = self.read(next);
            read.source = NONE;
            read.previous_reader = NONE;
            next = std::mem::replace(&mut read.next_reader, NONE);
        }
        if let Kind::Binding { made, queue, .. } =
            std::mem::replace(&mut self.at(id).kind, Kind::Value)
        {
            // A window that is hidden may not be updated for a long time.
            queue.waiting.borrow_mut().remove(&made);
        }
        self.free_nodes.push(id);
    }

    fn sources_are_fresh(&mut self, id: u32) -> bool {
        let mut next = self.at(id).first_source;
        while next != NONE {
            let Read {
                source,
                next_source,
                ..
            } = *self.read(next);
            if source != NONE && (self.at(source).fresh != Fresh::Yes || self.at(source).runs) {
                return false;
            }
            next = next_source;
        }
        true
    }

    /// Marks everything that depends on a value that changed.
    fn mark_readers(&mut self, id: u32, cause: Option<&'static Location<'static>>) {
        self.push_readers(id, Fresh::No);
        self.mark(cause);
    }

    fn push_readers(&mut self, id: u32, fresh: Fresh) {
        let mut next = self.at(id).first_reader;
        while next != NONE {
            let read = &self.reads[next as usize];
            self.marks.push((read.reader, fresh));
            next = read.next_reader;
        }
    }

    /// Marks the nodes in `marks` and everything that depends on them.
    fn mark(&mut self, cause: Option<&'static Location<'static>>) {
        while let Some((id, fresh)) = self.marks.pop() {
            let node = self.at(id);
            node.fresh = node.fresh.max(fresh);
            if std::mem::replace(&mut node.told, true) {
                continue;
            }
            match &node.kind {
                Kind::Value => {}
                Kind::Derived(_) => self.push_readers(id, Fresh::Unknown),
                Kind::Binding {
                    made,
                    element,
                    queue,
                } => {
                    let (made, element) = (*made, *element);
                    let waiting = Waiting {
                        made,
                        element,
                        cause,
                    };
                    queue.waiting.borrow_mut().insert(made, waiting);
                }
            }
        }
    }
}

/// Stores an item in the first free place.
fn put<T>(items: &mut Vec<T>, free: &mut Vec<u32>, item: T) -> u32 {
    if let Some(id) = free.pop() {
        items[id as usize] = item;
        id
    } else {
        items.push(item);
        items.len() as u32 - 1
    }
}

impl Runtime {
    /// A runtime without any state.
    pub fn new() -> Self {
        Self::default()
    }

    /// Makes every new value appear at once, in all trees with this runtime. What is on its way is
    /// there with the next frame.
    pub fn reduce_motion(&self, reduce: bool) {
        self.0.is_still.set(reduce);
    }

    pub(crate) fn is_still(&self) -> bool {
        self.0.is_still.get()
    }

    /// State that can be changed.
    pub fn signal<T: 'static>(&self, value: T) -> Signal<T> {
        Signal(self.value(value))
    }

    /// A value that is computed from others. See [`Derived`].
    pub fn derived<T: PartialEq + 'static>(&self, compute: impl Fn() -> T + 'static) -> Derived<T> {
        let mut graph = self.0.graph.borrow_mut();
        let node = graph.insert(Fresh::No, Kind::Value);
        let derived = Rc::new(Source {
            runtime: self.clone(),
            node,
            value: RefCell::new(None),
            compute: Some(Box::new(move |this: &Source<T>| {
                // If the closure panics there is no value, and the next read tries again.
                let old = this.value.take();
                let new = this.runtime.run(this.node, &compute);
                if old.as_deref() == Some(&new) {
                    this.value.replace(old);
                } else {
                    this.value.replace(Some(Rc::new(new)));
                    let mut graph = this.runtime.0.graph.borrow_mut();
                    graph.mark_readers(this.node, None);
                }
            })),
        });
        let this: Rc<dyn Compute> = derived.clone();
        graph.at(node).kind = Kind::Derived(Rc::downgrade(&this));
        Derived(derived)
    }

    pub(crate) fn value<T: 'static>(&self, value: T) -> Rc<Source<T>> {
        let node = self.0.graph.borrow_mut().insert(Fresh::Yes, Kind::Value);
        Rc::new(Source {
            runtime: self.clone(),
            node,
            value: RefCell::new(Some(Rc::new(value))),
            compute: None,
        })
    }

    pub(crate) fn watch(&self, element: ElementId, queue: &Rc<Queue>) -> Watch {
        let made = self.0.made.get();
        self.0.made.set(made + 1);
        let kind = Kind::Binding {
            made,
            element,
            queue: Rc::clone(queue),
        };
        Watch {
            node: self.0.graph.borrow_mut().insert(Fresh::No, kind),
            made,
            runs: Cell::default(),
            runtime: self.clone(),
        }
    }

    /// Runs the closure of a node and notes what it reads.
    fn run<R>(&self, node: u32, closure: impl FnOnce() -> R) -> R {
        struct Running<'a> {
            runtime: &'a Runtime,
            node: u32,
            before: Option<u32>,
            finished: bool,
        }
        impl Drop for Running<'_> {
            fn drop(&mut self) {
                self.runtime.0.reader.set(self.before);
                let mut graph = self.runtime.0.graph.borrow_mut();
                let node = graph.at(self.node);
                node.runs = false;
                if !self.finished {
                    // The closure panicked. What it read until then can make it run again.
                    node.fresh = Fresh::No;
                    node.told = false;
                }
            }
        }
        {
            let mut graph = self.0.graph.borrow_mut();
            graph.unlink_sources(node);
            let node = graph.at(node);
            node.runs = true;
            // From now on, a change to something it read marks it again.
            node.fresh = Fresh::Yes;
            node.told = false;
        }
        let mut running = Running {
            runtime: self,
            node,
            before: self.0.reader.replace(Some(node)),
            finished: false,
        };
        let result = closure();
        running.finished = true;
        result
    }

    /// Whether a node has to run. Computes the derived values it read, in the same order, until
    /// one of them turns out to be different.
    fn is_outdated(&self, id: u32) -> bool {
        /// However this ends, also by a panic: the next change has to be told again.
        struct Checked<'a>(&'a Runtime, u32);
        impl Drop for Checked<'_> {
            fn drop(&mut self) {
                self.0.0.graph.borrow_mut().at(self.1).told = false;
            }
        }
        let _checked = Checked(self, id);
        let mut next = self.0.graph.borrow_mut().at(id).first_source;
        loop {
            let source = {
                let mut graph = self.0.graph.borrow_mut();
                match graph.at(id).fresh {
                    Fresh::Yes => return false,
                    Fresh::No => return true,
                    Fresh::Unknown => {}
                }
                if next == NONE {
                    // Computing one source can make an earlier one old again.
                    let fresh = graph.sources_are_fresh(id);
                    if fresh {
                        graph.at(id).fresh = Fresh::Yes;
                    }
                    return !fresh;
                }
                let read = graph.read(next);
                next = read.next_source;
                read.source
            };
            if source != NONE {
                self.refresh(source);
            }
        }
    }

    /// Computes a derived value if that is necessary.
    fn refresh(&self, id: u32) {
        let compute = {
            let mut graph = self.0.graph.borrow_mut();
            match &graph.at(id) {
                Node {
                    runs: false,
                    kind: Kind::Derived(compute),
                    ..
                } => compute.upgrade(),
                _ => None,
            }
        };
        if let Some(compute) = compute
            && self.is_outdated(id)
        {
            compute.compute();
        }
    }
}

impl fmt::Debug for Runtime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let graph = self.0.graph.borrow();
        f.debug_struct("Runtime")
            .field("nodes", &(graph.nodes.len() - graph.free_nodes.len()))
            .finish_non_exhaustive()
    }
}

/// The node of a binding. Dropping it ends the binding.
pub(crate) struct Watch {
    runtime: Runtime,
    node: u32,
    /// The number of the binding. No other one ever has it.
    pub(crate) made: u64,
    /// The last update in which it ran, and how often.
    runs: Cell<(u32, u32)>,
}

impl Watch {
    pub(crate) fn run<R>(&self, closure: impl FnOnce() -> R) -> R {
        self.runtime.run(self.node, closure)
    }

    pub(crate) fn is_outdated(&self) -> bool {
        self.runtime.is_outdated(self.node)
    }

    /// Counts one more run in an update and returns how many there are.
    pub(crate) fn count_run(&self, update: u32) -> u32 {
        let runs = match self.runs.get() {
            (last, runs) if last == update => runs + 1,
            _ => 1,
        };
        self.runs.set((update, runs));
        runs
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.runtime.0.graph.borrow_mut().remove(self.node);
    }
}

trait Compute {
    fn compute(&self);
}

/// Computes a value and stores it.
type Closure<T> = Box<dyn Fn(&Source<T>)>;

/// A value in the graph.
pub(crate) struct Source<T> {
    runtime: Runtime,
    node: u32,
    /// `None` until a derived value is read the first time. It is shared so that nothing is
    /// borrowed while code of the application looks at it.
    value: RefCell<Option<Rc<T>>>,
    compute: Option<Closure<T>>,
}

impl<T> Source<T> {
    /// The current value, or `None` if it is being computed right now.
    pub(crate) fn read(&self) -> Option<Rc<T>> {
        /// Connects the two after the value is computed, so the reader is not told about that.
        /// Also after a panic, because a reader that catches it must hear of later changes.
        struct Read<'a>(&'a Shared, u32);
        impl Drop for Read<'_> {
            fn drop(&mut self) {
                if let Some(reader) = self.0.reader.get() {
                    self.0.graph.borrow_mut().link(reader, self.1);
                }
            }
        }
        let shared = &self.runtime.0;
        if self.compute.is_some() && shared.graph.borrow_mut().at(self.node).runs {
            return None;
        }
        let _read = Read(shared, self.node);
        if self.compute.is_some() && self.runtime.is_outdated(self.node) {
            self.compute();
        }
        self.value.borrow().clone()
    }
}

impl<T: PartialEq> Source<T> {
    /// Stores a value. If it is different, everything that read the old one is marked.
    pub(crate) fn replace(&self, value: T, cause: Option<&'static Location<'static>>) {
        // Comparing and dropping can run code of the application, so nothing is borrowed then.
        let old = self.value.borrow().clone();
        if old.as_deref() == Some(&value) {
            return;
        }
        drop(self.value.replace(Some(Rc::new(value))));
        let mut graph = self.runtime.0.graph.borrow_mut();
        graph.mark_readers(self.node, cause);
    }
}

impl<T> Compute for Source<T> {
    fn compute(&self) {
        if let Some(compute) = &self.compute {
            compute(self);
        }
    }
}

impl<T> Drop for Source<T> {
    fn drop(&mut self) {
        self.runtime.0.graph.borrow_mut().remove(self.node);
    }
}

/// State that can be changed. A clone is the same state.
///
/// Reading it in a binding or a [`Derived`] connects the two. A new value then runs that one
/// again, but not at once: all changes wait until the tree is updated before the next frame.
///
/// An equal value changes nothing.
pub struct Signal<T>(Rc<Source<T>>);

impl<T> Signal<T> {
    /// A copy of the value.
    pub fn get(&self) -> T
    where
        T: Clone,
    {
        self.with(T::clone)
    }

    /// Looks at the value without a copy.
    pub fn with<R>(&self, look: impl FnOnce(&T) -> R) -> R {
        let value = self.0.read();
        look(&value.expect("a signal always has a value"))
    }

    /// Replaces the value.
    #[track_caller]
    pub fn set(&self, value: T)
    where
        T: PartialEq,
    {
        self.0.replace(value, Some(Location::caller()));
    }

    /// Changes a copy of the value, which then replaces the value.
    #[track_caller]
    pub fn update(&self, change: impl FnOnce(&mut T))
    where
        T: Clone + PartialEq,
    {
        self.change(change, Location::caller());
    }

    fn change(&self, change: impl FnOnce(&mut T), at: &'static Location<'static>)
    where
        T: Clone + PartialEq,
    {
        let current = self.0.value.borrow().clone();
        if let Some(mut value) = current.as_deref().cloned() {
            change(&mut value);
            self.0.replace(value, Some(at));
        }
    }

    /// A closure for a binding that uses only this value.
    pub fn map<R>(&self, look: impl Fn(&T) -> R + 'static) -> impl Fn() -> R + 'static
    where
        T: 'static,
    {
        let signal = self.clone();
        move || signal.with(&look)
    }

    /// A closure that changes the value each time it runs, for example after a click. See
    /// [`Signal::update`].
    #[track_caller]
    pub fn updater(&self, change: impl Fn(&mut T) + 'static) -> impl Fn() + 'static
    where
        T: Clone + PartialEq + 'static,
    {
        let (signal, at) = (self.clone(), Location::caller());
        move || signal.change(&change, at)
    }

    /// A closure that replaces the value by this one each time it runs. See [`Signal::set`].
    #[track_caller]
    pub fn setter(&self, value: T) -> impl Fn() + 'static
    where
        T: Clone + PartialEq + 'static,
    {
        let (signal, at) = (self.clone(), Location::caller());
        move || signal.0.replace(value.clone(), Some(at))
    }
}

/// Two are equal if they are the same signal, whatever their values are. So a struct with signals in it can
/// be an item of a list, and only counts as another one if it has other signals.
impl<T> PartialEq for Signal<T> {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl<T> Eq for Signal<T> {}

impl<T> Clone for Signal<T> {
    fn clone(&self) -> Self {
        Self(Rc::clone(&self.0))
    }
}

impl<T> fmt::Debug for Signal<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Signal({})", self.0.node)
    }
}

/// A value that others can only read. A clone is the same value.
///
/// It is computed when it is read and something it used has changed since. If the result is
/// equal to the last one, whatever reads it does not run again.
///
/// Values can depend on each other over thousands of steps, but each one needs some stack: a
/// debug build reaches about 2200 on a thread with 2 MiB.
pub struct Derived<T>(pub(crate) Rc<Source<T>>);

impl<T> Derived<T> {
    /// A copy of the value, or `None` if this value is being computed right now, which means
    /// that it depends on itself.
    pub fn try_get(&self) -> Option<T>
    where
        T: Clone,
    {
        self.0.read().as_deref().cloned()
    }

    /// A copy of the value.
    ///
    /// # Panics
    ///
    /// If the value depends on itself. [`Derived::try_get`] does not.
    pub fn get(&self) -> T
    where
        T: Clone,
    {
        self.with(T::clone)
    }

    /// Looks at the value without a copy.
    ///
    /// # Panics
    ///
    /// If the value depends on itself. [`Derived::try_get`] does not.
    pub fn with<R>(&self, look: impl FnOnce(&T) -> R) -> R {
        let value = self.0.read();
        look(&value.expect("a derived value must not depend on itself"))
    }

    /// A closure for a binding that uses only this value.
    pub fn map<R>(&self, look: impl Fn(&T) -> R + 'static) -> impl Fn() -> R + 'static
    where
        T: 'static,
    {
        let derived = self.clone();
        move || derived.with(&look)
    }
}

/// The same value, but only to read. It costs nothing.
impl<T> From<&Signal<T>> for Derived<T> {
    fn from(signal: &Signal<T>) -> Self {
        Self(Rc::clone(&signal.0))
    }
}

impl<T> From<&Derived<T>> for Derived<T> {
    fn from(derived: &Derived<T>) -> Self {
        derived.clone()
    }
}

impl<T> Clone for Derived<T> {
    fn clone(&self) -> Self {
        Self(Rc::clone(&self.0))
    }
}

impl<T> fmt::Debug for Derived<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Derived({})", self.0.node)
    }
}
