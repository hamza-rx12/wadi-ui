//! Choosing a row of a long list with the keys.

use std::cell::RefCell;
use std::ops::Deref;
use std::panic::Location;
use std::rc::Rc;

use crate::binding::{Binding, Failure, Run};
use crate::state::{Signal, Watch};
use crate::{ElementId, Event, KeyCode, Modifiers, Reply, Tree, TreeError};

/// Scrolls to the chosen row when it is another one than before.
struct Shown<K, F> {
    watch: Watch,
    bound_at: &'static Location<'static>,
    chosen: Signal<Option<K>>,
    /// Knows the number of the row with a key.
    find: F,
    /// The one that it scrolled to last.
    last: RefCell<Option<K>>,
}

impl Tree {
    /// Lets the keys choose a row of a long list, while the list or something inside of it has the
    /// focus: the arrow keys, Page Up, Page Down, Home and End. The list scrolls to the chosen row, also
    /// if something else chooses it. `items` and `key` are those of [`Tree::bind_long_list`].
    ///
    /// How the chosen row looks, and what Enter does, is up to the application.
    #[track_caller]
    pub fn choose_with_keys<L, T, K>(
        &mut self,
        list: ElementId,
        items: impl Fn() -> L + 'static,
        key: impl Fn(&T) -> K + 'static,
        chosen: &Signal<Option<K>>,
    ) -> Result<(), TreeError>
    where
        L: Deref<Target = [T]> + 'static,
        T: 'static,
        K: Clone + PartialEq + 'static,
    {
        self.rows_mut(list)?;
        let place = self.scrolled(list)?;
        self.set_focusable(list, true)?;
        let (items, key) = (Rc::new(items), Rc::new(key));
        let find = {
            let (items, key) = (Rc::clone(&items), Rc::clone(&key));
            move |wanted: &K| items().iter().position(|item| key(item) == *wanted)
        };
        let binding = Shown {
            watch: self.watch(list)?,
            bound_at: Location::caller(),
            chosen: chosen.clone(),
            find,
            last: RefCell::new(None),
        };
        self.connect(list, Rc::new(binding))?;
        let chosen = chosen.clone();
        self.on_event(list, move |event| {
            let Event::KeyDown(press) = event else {
                return Reply::Pass;
            };
            if press.modifiers != Modifiers::NONE {
                return Reply::Pass;
            }
            let all = items();
            let Some(last) = all.len().checked_sub(1) else {
                return Reply::Pass;
            };
            let now = chosen.get();
            let now = now.and_then(|now| all.iter().position(|item| key(item) == now));
            // One row of the page stays, so that nobody gets lost.
            let page = (place.get().page * all.len() as f32) as usize;
            let page = page.saturating_sub(1).max(1);
            let next = match (press.key.code, now) {
                (KeyCode::Home, _) | (KeyCode::Down | KeyCode::PageDown, None) => 0,
                (KeyCode::End, _) | (KeyCode::Up | KeyCode::PageUp, None) => last,
                (KeyCode::Up, Some(now)) => now.saturating_sub(1),
                (KeyCode::Down, Some(now)) => (now + 1).min(last),
                (KeyCode::PageUp, Some(now)) => now.saturating_sub(page),
                (KeyCode::PageDown, Some(now)) => (now + page).min(last),
                _ => return Reply::Pass,
            };
            if now == Some(next) {
                // The list itself scrolls to its end, if somebody went away from there.
                return Reply::Pass;
            }
            chosen.set(Some(key(&all[next])));
            Reply::Stop
        })
    }
}

impl<K, F> Binding for Shown<K, F>
where
    K: Clone + PartialEq,
    F: Fn(&K) -> Option<usize>,
{
    fn watch(&self) -> &Watch {
        &self.watch
    }

    fn bound_at(&self) -> &'static Location<'static> {
        self.bound_at
    }

    fn property(&self) -> &'static str {
        "chosen row"
    }

    fn run(&self, tree: &mut Tree, run: &Run) -> Result<(), Failure> {
        let last = self.last.borrow().clone();
        // It reads the items only as long as the chosen one is not there.
        let (now, number) = self.watch.run(|| {
            let now = self.chosen.get();
            let is_new = now.is_some() && now != last;
            let number = now.as_ref().filter(|_| is_new).and_then(&self.find);
            (now, number)
        });
        if now.is_none() || number.is_some() {
            drop(self.last.replace(now));
        }
        match number {
            Some(number) => tree.show_row(run.element, number).map_err(Failure::Refused),
            None => Ok(()),
        }
    }
}
