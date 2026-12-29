//! Lists whose rows follow the items of an application.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::panic::Location;
use std::rc::Rc;

use crate::binding::{Binding, Failure, Run};
use crate::state::{Derived, Watch};
use crate::{BoxStyle, ElementId, Tree, TreeError};

struct List<K, T, I, F, B> {
    watch: Watch,
    bound_at: &'static Location<'static>,
    items: I,
    key: F,
    build: B,
    /// Never borrowed while code of the application builds a row.
    rows: RefCell<HashMap<K, Row<T>>>,
    /// Whether the list has another binding by now. A function that builds a row can do that.
    is_over: Cell<bool>,
}

struct Row<T> {
    element: ElementId,
    item: Derived<T>,
    /// The last update in which there was an item for it.
    seen: u64,
}

impl Tree {
    /// Keeps a row in `list` for every item that `items` returns, in the same order.
    ///
    /// `key` tells the items apart. While there is an item with the same key, its row stays the
    /// same element, wherever it moves. A new item gets a new, empty row, and `build` fills it.
    /// It runs once for each row. What should follow later changes of the item has to be bound
    /// to the value that `build` gets.
    ///
    /// Two items with the same key are an error, and all rows stay as they are. A row that
    /// cannot be built is left out until `items` runs again. Errors are handled as in
    /// [`Tree::bind`]. Children that do not come from here follow after the rows.
    ///
    /// Something that is only sometimes there is a list with one item or none.
    ///
    /// ```
    /// use wadi_ui_core::{Property, Runtime, TextStyle, Tree, TreeError, View, Viewport};
    ///
    /// let state = Runtime::new();
    /// let mut view = View::new(Viewport::new(200, 100, 1.0)?, &state);
    /// let tree = view.tree_mut();
    /// let notes = state.signal(vec![(1, "Milk"), (2, "Bread")]);
    /// tree.bind_list(
    ///     tree.root(),
    ///     notes.map(|notes| notes.clone()),
    ///     |(id, _)| *id,
    ///     |tree, row, note| {
    ///         let label = tree.add_label(row, "", TextStyle::default())?;
    ///         tree.bind(label, Property::Text, note.map(|(_, title)| title.to_string()))
    ///     },
    /// )?;
    /// notes.update(|notes| notes[0].1 = "Oat milk");
    /// tree.update();
    /// let row = tree.children(tree.root())?[0];
    /// assert_eq!(tree.text(tree.children(row)?[0])?, "Oat milk");
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[track_caller]
    pub fn bind_list<T, K>(
        &mut self,
        list: ElementId,
        items: impl Fn() -> Vec<T> + 'static,
        key: impl Fn(&T) -> K + 'static,
        build: impl Fn(&mut Tree, ElementId, &Derived<T>) -> Result<(), TreeError> + 'static,
    ) -> Result<(), TreeError>
    where
        T: PartialEq + 'static,
        K: Eq + Hash + 'static,
    {
        if self.text(list).is_ok() {
            return Err(TreeError::InsideLabel);
        }
        let binding = List {
            watch: self.watch(list)?,
            bound_at: Location::caller(),
            items,
            key,
            build,
            rows: RefCell::default(),
            is_over: Cell::new(false),
        };
        self.connect(list, Rc::new(binding))
    }
}

/// Makes a row. If that fails, also by a panic, nothing of it stays. A row that is not new is there
/// at once, whatever it does to appear.
pub(crate) fn build_row<T: 'static>(
    tree: &mut Tree,
    list: ElementId,
    item: T,
    build: &impl Fn(&mut Tree, ElementId, &Derived<T>) -> Result<(), TreeError>,
    is_new: bool,
) -> Result<(ElementId, Derived<T>), TreeError> {
    struct Unfinished<'a> {
        tree: &'a mut Tree,
        row: Option<ElementId>,
        was_still: bool,
    }
    impl Drop for Unfinished<'_> {
        fn drop(&mut self) {
            self.tree.motions.is_still = self.was_still;
            if let Some(row) = self.row {
                // It fails if the application removed the row itself.
                let _ = self.tree.remove(row);
            }
        }
    }
    let item = Derived(tree.bindings.runtime.value(item));
    let element = tree.add(list, BoxStyle::default())?;
    let was_still = tree.motions.is_still;
    tree.motions.is_still |= !is_new;
    let mut unfinished = Unfinished {
        tree,
        row: Some(element),
        was_still,
    };
    build(unfinished.tree, element, &item)?;
    unfinished.row = None;
    Ok((element, item))
}

impl<K, T, I, F, B> List<K, T, I, F, B>
where
    T: PartialEq + 'static,
    K: Eq + Hash,
    I: Fn() -> Vec<T>,
    F: Fn(&T) -> K,
    B: Fn(&mut Tree, ElementId, &Derived<T>) -> Result<(), TreeError>,
{
    /// The row for a key, unless the application removed it or put it somewhere else.
    fn known(&self, tree: &Tree, list: ElementId, key: &K) -> Option<(ElementId, Derived<T>)> {
        let rows = self.rows.borrow();
        let row = rows.get(key)?;
        let is_here = tree.parent(row.element) == Ok(Some(list));
        is_here.then(|| (row.element, row.item.clone()))
    }
}

impl<K, T, I, F, B> Binding for List<K, T, I, F, B>
where
    T: PartialEq + 'static,
    K: Eq + Hash,
    I: Fn() -> Vec<T>,
    F: Fn(&T) -> K,
    B: Fn(&mut Tree, ElementId, &Derived<T>) -> Result<(), TreeError>,
{
    fn watch(&self) -> &Watch {
        &self.watch
    }

    fn bound_at(&self) -> &'static Location<'static> {
        self.bound_at
    }

    fn property(&self) -> &'static str {
        "rows"
    }

    fn run(&self, tree: &mut Tree, run: &Run) -> Result<(), Failure> {
        let list = run.element;
        let items = self.watch.run(&self.items);
        let keys: Vec<K> = items.iter().map(&self.key).collect();
        if keys.iter().collect::<HashSet<_>>().len() < keys.len() {
            return Err(Failure::Refused(TreeError::SameKey));
        }
        let now = tree.bindings.runs;
        let mut order = Vec::with_capacity(items.len());
        let mut result = Ok(());
        for (key, item) in keys.into_iter().zip(items) {
            let row = if let Some((element, known)) = self.known(tree, list, &key) {
                known.0.replace(item, run.cause);
                Row {
                    element,
                    item: known,
                    seen: now,
                }
            } else {
                match build_row(tree, list, item, &self.build, true) {
                    Ok((element, item)) => Row {
                        element,
                        item,
                        seen: now,
                    },
                    Err(error) => {
                        result = result.and(Err(Failure::Refused(error)));
                        continue;
                    }
                }
            };
            order.push(row.element);
            let old = self.rows.borrow_mut().insert(key, row);
            drop(old);
        }
        if self.is_over.get() {
            self.end(tree, list);
            return Ok(());
        }
        // Collected first, because dropping an item can run code of the application.
        let mut rows = self.rows.borrow_mut();
        let gone: Vec<_> = rows.extract_if(|_, row| row.seen != now).collect();
        drop(rows);
        let elements = gone.iter().map(|(_, row)| row.element).collect();
        tree.arrange(list, order, elements)
            .map_err(Failure::Refused)
            .and(result)
    }

    fn end(&self, tree: &mut Tree, list: ElementId) {
        self.is_over.set(true);
        let rows = self.rows.take();
        let elements = rows.values().map(|row| row.element).collect();
        // It fails if the list is gone, and then its rows are too.
        let _ = tree.arrange(list, Vec::new(), elements);
    }
}
