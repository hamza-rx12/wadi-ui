//! Lists that build only the rows that can be seen.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::ops::{Deref, Range};
use std::panic::Location;
use std::rc::Rc;

use crate::binding::{Binding, Failure, Run};
use crate::list::build_row;
use crate::rows::{Row, Rows, Wanted};
use crate::state::{Derived, Source, Watch};
use crate::{ElementId, Tree, TreeError};

/// The items of an application, shared and not copied.
struct Items<L>(Rc<L>);

impl<L> Clone for Items<L> {
    fn clone(&self) -> Self {
        Self(Rc::clone(&self.0))
    }
}

impl<L: Deref<Target = [T]>, T: PartialEq> PartialEq for Items<L> {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0) || **self.0 == **other.0
    }
}

struct LongList<L, K, T, F, B> {
    watch: Watch,
    bound_at: &'static Location<'static>,
    items: Derived<Items<L>>,
    /// Which rows can be seen. The tree changes it.
    wanted: Rc<Source<Wanted>>,
    key: F,
    build: B,
    /// The items of the last run.
    last: RefCell<Option<Rc<L>>>,
    /// Never borrowed while code of the application builds a row.
    rows: RefCell<HashMap<K, Known<T>>>,
    /// The numbers of items whose rows could not be built. They get another chance when the items
    /// change.
    failed: RefCell<HashSet<usize>>,
    /// Whether the list has another binding by now. A function that builds a row can do that.
    is_over: Cell<bool>,
}

/// A row that exists.
struct Known<T> {
    element: ElementId,
    item: Derived<T>,
    number: usize,
    /// The last run in which there was an item for it, and the last one that needed it.
    found: u64,
    needed: u64,
}

impl Tree {
    /// Like [`Tree::bind_list`], for any number of items. Only the rows that can be seen exist, and
    /// a few beside them. The others are built when somebody scrolls there.
    ///
    /// The element scrolls, see [`Tree::set_scrollable`]. It needs a height from its style or from
    /// the elements around it, because its rows do not give it one. Each row is as wide as the list and
    /// as high as it likes. Other children of the element are not shown.
    ///
    /// `items` can return a `Vec`, or an `Rc<[T]>` that costs nothing to copy. It runs only when
    /// something that it reads changes, and not while somebody scrolls. If the items are large, or many
    /// of them pass a filter, return their numbers and let the rows look up the rest.
    ///
    /// When items change, the first row that can be seen stays where it is. If its item is gone, the
    /// next one does. A list that shows its start goes on to show it.
    ///
    /// A row that goes out of sight is removed at once, and built again when it comes back. So what has
    /// to last belongs into the state of the application, such as which row is chosen. A row with the
    /// focus stays. What a row does when it appears, see [`Tree::enter_from`], only happens if its item is new.
    ///
    /// Rows are built while a frame is made, so [`Tree::take_errors`] tells about those that fail.
    /// They leave an empty place.
    #[track_caller]
    pub fn bind_long_list<L, T, K>(
        &mut self,
        list: ElementId,
        items: impl Fn() -> L + 'static,
        key: impl Fn(&T) -> K + 'static,
        build: impl Fn(&mut Tree, ElementId, &Derived<T>) -> Result<(), TreeError> + 'static,
    ) -> Result<(), TreeError>
    where
        L: Deref<Target = [T]> + 'static,
        T: Clone + PartialEq + 'static,
        K: Eq + Hash + 'static,
    {
        self.set_scrollable(list, true)?;
        let runtime = self.bindings.runtime.clone();
        let wanted = runtime.value(Wanted::default());
        self.scroller_mut(list)?.rows = Some(Box::new(Rows::new(Rc::clone(&wanted))));
        let binding = LongList {
            watch: self.watch(list)?,
            bound_at: Location::caller(),
            items: runtime.derived(move || Items(Rc::new(items()))),
            wanted,
            key,
            build,
            last: RefCell::default(),
            rows: RefCell::default(),
            failed: RefCell::default(),
            is_over: Cell::new(false),
        };
        self.connect(list, Rc::new(binding))
    }
}

impl<L, K, T, F, B> LongList<L, K, T, F, B>
where
    L: Deref<Target = [T]>,
    T: Clone + PartialEq + 'static,
    K: Eq + Hash,
    F: Fn(&T) -> K,
    B: Fn(&mut Tree, ElementId, &Derived<T>) -> Result<(), TreeError>,
{
    /// Finds the items of the rows that exist. Returns the new number of each row.
    fn find(&self, items: &[T], now: u64) -> HashMap<ElementId, usize> {
        let mut left = self.rows.borrow().len();
        let mut found = HashMap::with_capacity(left);
        let mut check = |number: usize, item: &T| {
            let key = (self.key)(item);
            if let Some(row) = self.rows.borrow_mut().get_mut(&key)
                && row.found != now
            {
                (row.found, row.number) = (now, number);
                found.insert(row.element, number);
                return 1;
            }
            0
        };
        // Most changes do not move those that can be seen.
        let numbers: Vec<_> = self.rows.borrow().values().map(|row| row.number).collect();
        for number in numbers {
            if let Some(item) = items.get(number) {
                left -= check(number, item);
            }
        }
        for (number, item) in items.iter().enumerate() {
            if left == 0 {
                break;
            }
            left -= check(number, item);
        }
        found
    }

    /// How many of some items are still there. Those that are left are in their old order, as after a
    /// filter.
    fn passed(&self, old: &[T], new: &[T]) -> usize {
        let mut passed = 0;
        let mut next = new.first().map(&self.key);
        for item in old {
            if next.is_none() {
                break;
            }
            if next.as_ref() == Some(&(self.key)(item)) {
                passed += 1;
                next = new.get(passed).map(&self.key);
            }
        }
        passed
    }

    /// Which of the items without a row were not there before.
    fn new_among(&self, numbers: &[usize], items: &[T], old: &[T]) -> HashSet<usize> {
        let mut new = HashMap::new();
        for number in numbers {
            let key = (self.key)(&items[*number]);
            if !self.rows.borrow().contains_key(&key) {
                new.insert(key, *number);
            }
        }
        for item in old {
            if new.is_empty() {
                break;
            }
            new.remove(&(self.key)(item));
        }
        new.into_values().collect()
    }

    /// The row for a key, unless the application removed it or put it somewhere else.
    fn known(&self, tree: &Tree, list: ElementId, key: &K) -> Option<(ElementId, Derived<T>, u64)> {
        let rows = self.rows.borrow();
        let row = rows.get(key)?;
        let is_here = tree.parent(row.element) == Ok(Some(list));
        is_here.then(|| (row.element, row.item.clone(), row.needed))
    }

    /// The rows for some items, which are built if they do not exist.
    fn fill(
        &self,
        tree: &mut Tree,
        run: &Run,
        items: &[T],
        numbers: &[usize],
        new: Option<&HashSet<usize>>,
    ) -> (Vec<Row>, Result<(), Failure>) {
        let (list, now) = (run.element, tree.bindings.runs);
        let mut rows = Vec::with_capacity(numbers.len());
        let mut result = Ok(());
        let mut fail = |number: usize, error| {
            self.failed.borrow_mut().insert(number);
            if result.is_ok() {
                result = Err(Failure::Refused(error));
            }
        };
        for number in numbers.iter().copied() {
            if self.failed.borrow().contains(&number) {
                rows.push(Row::new(number, None));
                continue;
            }
            let item = &items[number];
            let key = (self.key)(item);
            let (element, value) = match self.known(tree, list, &key) {
                Some((.., needed)) if needed == now => {
                    fail(number, TreeError::SameKey);
                    rows.push(Row::new(number, None));
                    continue;
                }
                Some((element, value, _)) => {
                    if new.is_some() {
                        value.0.replace(item.clone(), run.cause);
                    }
                    (element, value)
                }
                None => {
                    let is_new = new.is_some_and(|new| new.contains(&number));
                    match build_row(tree, list, item.clone(), &self.build, is_new) {
                        Ok(built) => built,
                        Err(_) if !tree.contains(list) => break,
                        Err(error) => {
                            fail(number, error);
                            rows.push(Row::new(number, None));
                            continue;
                        }
                    }
                }
            };
            rows.push(Row::new(number, Some(element)));
            let known = Known {
                element,
                item: value,
                number,
                found: now,
                needed: now,
            };
            let old = self.rows.borrow_mut().insert(key, known);
            drop(old);
        }
        (rows, result)
    }
}

impl<L, K, T, F, B> Binding for LongList<L, K, T, F, B>
where
    L: Deref<Target = [T]>,
    T: Clone + PartialEq + 'static,
    K: Eq + Hash,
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
        let read = || (self.items.get(), self.wanted.read());
        let (Items(items), wanted) = self.watch.run(read);
        let wanted = wanted.map(|wanted| *wanted).unwrap_or_default();
        let last = self.last.replace(Some(Rc::clone(&items)));
        let now = tree.bindings.runs;
        let has_new = last.as_ref().is_none_or(|last| !Rc::ptr_eq(last, &items));
        let mut range: Range<usize> = wanted.first..wanted.end;
        if has_new {
            self.failed.take();
            let found = self.find(&items, now);
            let number_of = |element| found.get(&element).copied();
            let old = last.as_ref().map_or(&[][..], |last| &***last);
            let passed = |number: usize| self.passed(&old[..number.min(old.len())], &items);
            let follow = tree.follow_items(list, items.len(), number_of, passed);
            range = follow.map_err(Failure::Refused)?;
        }
        let end = range.end.min(items.len());
        let mut numbers: Vec<usize> = (range.start.min(end)..end).collect();
        let is_used = |row: &&Known<T>| wanted.used.contains(&Some(row.element));
        let is_there = |row: &&Known<T>| !has_new || row.found == now;
        let used = self.rows.borrow();
        numbers.extend(
            used.values()
                .filter(is_used)
                .filter(is_there)
                .map(|row| row.number),
        );
        drop(used);
        numbers.sort_unstable();
        numbers.dedup();
        self.failed
            .borrow_mut()
            .retain(|number| numbers.contains(number));
        let new = has_new.then(|| match &last {
            Some(last) => self.new_among(&numbers, &items, last),
            None => HashSet::new(),
        });
        let (rows, result) = self.fill(tree, run, &items, &numbers, new.as_ref());
        // Collected first, because dropping an item can run code of the application.
        let mut known = self.rows.borrow_mut();
        let gone: Vec<_> = known.extract_if(|_, row| row.needed != now).collect();
        drop(known);
        for (_, row) in &gone {
            if !has_new || row.found == now {
                // The item is still there, and only out of sight.
                tree.stay_away(row.element);
            }
        }
        if self.is_over.get() || !tree.contains(list) {
            self.end(tree, list);
            return Ok(());
        }
        let order = rows.iter().filter_map(|row| row.element).collect();
        let gone = gone.iter().map(|(_, row)| row.element).collect();
        let refill = tree.refill(list, rows);
        let arrange = refill.and_then(|()| tree.arrange(list, order, gone));
        arrange.map_err(Failure::Refused).and(result)
    }

    fn end(&self, tree: &mut Tree, list: ElementId) {
        self.is_over.set(true);
        let rows = self.rows.take();
        let elements = rows.values().map(|row| row.element).collect();
        // It fails if the list is gone, and then its rows are too.
        let _ = tree.arrange(list, Vec::new(), elements);
        if let Ok(scroller) = tree.scroller_mut(list)
            && let Some(rows) = &scroller.rows
            && Rc::ptr_eq(&rows.wanted, &self.wanted)
        {
            scroller.rows = None;
        }
    }
}
