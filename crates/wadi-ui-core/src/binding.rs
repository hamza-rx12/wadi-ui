//! Closures that keep an element up to date, and the errors they can end with.

use std::error::Error;
use std::fmt;
use std::panic::Location;
use std::rc::Rc;

use crate::property::Property;
use crate::state::{Queue, Runtime, Watch};
use crate::{ElementId, Tree, TreeError};

/// How often one binding may run in one update. A binding that changes what it reads itself
/// settles after a few runs or never.
const MAX_RUNS: u32 = 100;

/// The number of errors that wait for [`Tree::take_errors`]. Later ones are dropped, because
/// the first ones say most about the cause.
const MAX_ERRORS: usize = 100;

/// One run of a binding: which one, and why.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Run {
    /// The element that the binding belongs to.
    pub element: ElementId,
    /// The name of the [`Property`], or `rows` for [`Tree::bind_list`] and [`Tree::bind_long_list`], or
    /// `chosen row` for [`Tree::choose_with_keys`].
    pub property: &'static str,
    /// The line that made the binding.
    pub bound_at: &'static Location<'static>,
    /// The line that changed a signal, or `None` when the binding was just made. If several
    /// lines did, it is the first one.
    pub cause: Option<&'static Location<'static>>,
}

impl fmt::Display for Run {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (property, element) = (self.property, self.element.index());
        write!(
            f,
            "{property} of element {element}, bound at {}",
            self.bound_at
        )?;
        match self.cause {
            Some(cause) => write!(f, ", after a change at {cause}"),
            None => write!(f, ", for the first time"),
        }
    }
}

/// A binding that failed. Its element keeps what it had, and the binding runs again when
/// something that it read changes.
#[derive(Debug)]
pub struct BindingError {
    /// The run that failed.
    pub run: Run,
    /// What went wrong.
    pub failure: Failure,
}

/// What went wrong in a binding.
#[derive(Debug)]
pub enum Failure {
    /// The element refused the value.
    Refused(TreeError),
    /// The closure returned an error. See [`Tree::try_bind`].
    Failed(Box<dyn Error>),
    /// The binding changed what it reads, again and again.
    Endless,
}

impl fmt::Display for BindingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: ", self.run)?;
        match &self.failure {
            Failure::Refused(error) => write!(f, "{error}"),
            Failure::Failed(error) => write!(f, "{error}"),
            Failure::Endless => write!(f, "it keeps changing what it reads"),
        }
    }
}

impl Error for BindingError {}

/// Something that an element owns and that runs again when state changes.
pub(crate) trait Binding {
    fn watch(&self) -> &Watch;

    fn bound_at(&self) -> &'static Location<'static>;

    /// An element has one binding at most with the same name.
    fn property(&self) -> &'static str;

    fn run(&self, tree: &mut Tree, run: &Run) -> Result<(), Failure>;

    /// Takes back what it added to the tree, because it ends before its element does.
    fn end(&self, _tree: &mut Tree, _element: ElementId) {}
}

/// A binding in its first run. If that fails, also by a panic, nothing of it stays.
struct Unfinished<'a> {
    tree: &'a mut Tree,
    element: ElementId,
    binding: Option<&'a dyn Binding>,
}

impl Drop for Unfinished<'_> {
    fn drop(&mut self) {
        if let Some(binding) = self.binding {
            binding.end(self.tree, self.element);
        }
    }
}

impl fmt::Debug for dyn Binding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} bound at {}", self.property(), self.bound_at())
    }
}

struct Bound<T: 'static, F> {
    watch: Watch,
    bound_at: &'static Location<'static>,
    property: Property<T>,
    value: F,
}

impl<T, F: Fn() -> Result<T, Box<dyn Error>>> Binding for Bound<T, F> {
    fn watch(&self) -> &Watch {
        &self.watch
    }

    fn bound_at(&self) -> &'static Location<'static> {
        self.bound_at
    }

    fn property(&self) -> &'static str {
        self.property.definition().name
    }

    fn run(&self, tree: &mut Tree, run: &Run) -> Result<(), Failure> {
        let value = self.watch.run(&self.value).map_err(Failure::Failed)?;
        let done = tree.set(run.element, self.property, value);
        done.map_err(Failure::Refused)
    }
}

type Trace = Rc<dyn Fn(&Run)>;

/// What a tree knows about its bindings. The bindings themselves are in the elements.
pub(crate) struct Bindings {
    pub(crate) runtime: Runtime,
    pub(crate) queue: Rc<Queue>,
    /// How often one ran.
    pub(crate) runs: u64,
    errors: Vec<BindingError>,
    trace: Option<Trace>,
}

impl Bindings {
    pub(crate) fn new(runtime: &Runtime) -> Self {
        Self {
            runtime: runtime.clone(),
            queue: Rc::default(),
            runs: 0,
            errors: Vec::new(),
            trace: None,
        }
    }

    fn report(&mut self, run: Run, failure: Failure) {
        if self.errors.len() < MAX_ERRORS {
            self.errors.push(BindingError { run, failure });
        }
    }
}

impl fmt::Debug for Bindings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Bindings")
            .field("runs", &self.runs)
            .field("errors", &self.errors)
            .finish_non_exhaustive()
    }
}

/// Bindings connect elements with state. An element owns its bindings, so they end with it.
impl Tree {
    /// Keeps a property equal to what `value` returns.
    ///
    /// The closure runs now, and again in [`Tree::update`] if a [`Signal`](crate::Signal) or
    /// [`Derived`](crate::Derived) that it read last time has changed. They have to belong to
    /// the same [`Runtime`] as this tree.
    ///
    /// A second binding for the same property takes the place of the first. If the element
    /// refuses the first value, there is no new binding.
    ///
    /// Other ways to change the property still work, and the last one wins. So a later
    /// [`Tree::set_style`] also replaces what is bound, until the closure runs again. Use
    /// [`Tree::set`] for the other properties of such an element, and [`Tree::unbind`] before a value
    /// that should stay.
    #[track_caller]
    pub fn bind<T: 'static>(
        &mut self,
        element: ElementId,
        property: Property<T>,
        value: impl Fn() -> T + 'static,
    ) -> Result<(), TreeError> {
        self.try_bind(element, property, move || Ok(value()))
    }

    /// Like [`Tree::bind`], for a closure that can fail.
    ///
    /// The element then keeps what it had, [`Tree::take_errors`] returns the error, and the
    /// closure runs again after the next change of something that it read. This is also so for
    /// the first run.
    #[track_caller]
    pub fn try_bind<T: 'static>(
        &mut self,
        element: ElementId,
        property: Property<T>,
        value: impl Fn() -> Result<T, Box<dyn Error>> + 'static,
    ) -> Result<(), TreeError> {
        let binding = Bound {
            watch: self.watch(element)?,
            bound_at: Location::caller(),
            property,
            value,
        };
        self.connect(element, Rc::new(binding))
    }

    /// Ends the binding of a property, if there is one. The element keeps the value that it has.
    pub fn unbind<T>(
        &mut self,
        element: ElementId,
        property: Property<T>,
    ) -> Result<(), TreeError> {
        self.parent(element)?;
        if let Some(old) = self.drop_binding(element, property.definition().name) {
            old.end(self, element);
        }
        Ok(())
    }

    /// Runs the bindings that wait because state has changed. Every frame does this first.
    ///
    /// Those that were made earlier run earlier. However many signals changed, each binding
    /// runs once, unless another binding changes something that it reads.
    pub fn update(&mut self) {
        let queue = Rc::clone(&self.bindings.queue);
        let Some(update) = queue.start() else {
            // A row that is being built asked for it. The update that builds it goes on later.
            return;
        };
        while let Some(next) = queue.pop() {
            let bindings = self.bindings_of(next.element);
            let binding = bindings.iter().find(|b| b.watch().made == next.made);
            let Some(binding) = binding.cloned() else {
                continue; // It ended while it waited.
            };
            if !binding.watch().is_outdated() {
                continue;
            }
            let run = Run {
                element: next.element,
                property: binding.property(),
                bound_at: binding.bound_at(),
                cause: next.cause,
            };
            let times = binding.watch().count_run(update.number);
            if times <= MAX_RUNS {
                if let Err(failure) = self.run(&*binding, &run) {
                    self.bindings.report(run, failure);
                }
            } else if times == MAX_RUNS + 1 {
                self.bindings.report(run, Failure::Endless);
            }
        }
    }

    /// The errors of bindings since the last call, at most 100.
    pub fn take_errors(&mut self) -> Vec<BindingError> {
        std::mem::take(&mut self.bindings.errors)
    }

    /// Calls `trace` before each run of a binding, to find out what runs and why. It takes the
    /// place of an earlier one, so `|_| {}` ends it.
    pub fn set_trace(&mut self, trace: impl Fn(&Run) + 'static) {
        self.bindings.trace = Some(Rc::new(trace));
    }

    pub(crate) fn watch(&self, element: ElementId) -> Result<Watch, TreeError> {
        self.parent(element)?;
        let Bindings { runtime, queue, .. } = &self.bindings;
        Ok(runtime.watch(element, queue))
    }

    /// Runs a new binding for the first time and gives it to its element.
    pub(crate) fn connect(
        &mut self,
        element: ElementId,
        binding: Rc<dyn Binding>,
    ) -> Result<(), TreeError> {
        let run = Run {
            element,
            property: binding.property(),
            bound_at: binding.bound_at(),
            cause: None,
        };
        // A row can ask for an update while it is built. That must not run a list that is only
        // half there.
        let queue = Rc::clone(&self.bindings.queue);
        let _no_update = queue.start();
        let mut unfinished = Unfinished {
            tree: self,
            element,
            binding: Some(&*binding),
        };
        match unfinished.tree.run(&*binding, &run) {
            Ok(()) => {}
            Err(Failure::Refused(error)) => return Err(error),
            Err(failure) => unfinished.tree.bindings.report(run, failure),
        }
        unfinished.binding = None;
        drop(unfinished);
        if let Some(old) = self.keep_binding(element, binding)? {
            old.end(self, element);
        }
        Ok(())
    }

    fn run(&mut self, binding: &dyn Binding, run: &Run) -> Result<(), Failure> {
        self.bindings.runs += 1;
        if let Some(trace) = self.bindings.trace.clone() {
            trace(run);
        }
        binding.run(self, run)
    }
}
