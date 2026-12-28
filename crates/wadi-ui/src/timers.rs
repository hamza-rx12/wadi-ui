//! Functions of the application that run later.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::fmt;
use std::rc::{Rc, Weak};
use std::time::Duration;

use crate::events::Events;

/// A shorter period would keep the processor busy.
const SHORTEST: Duration = Duration::from_millis(1);

pub(crate) type Call = Box<dyn FnMut()>;

/// Everything that waits for its time, in this order. The clock belongs to the caller.
#[derive(Default)]
pub(crate) struct Timers {
    waiting: BTreeMap<(Duration, u64), Waiting>,
    /// The number of the next timer. Those that are due at the same time run in this order.
    next: u64,
}

pub(crate) struct Waiting {
    call: Call,
    period: Option<Duration>,
    is_stopped: Rc<Cell<bool>>,
}

impl Timers {
    /// Adds a timer. One without a period runs once.
    pub(crate) fn add(&mut self, due: Duration, period: Option<Duration>, call: Call) -> Key {
        let is_stopped = Rc::new(Cell::new(false));
        let waiting = Waiting {
            call,
            period: period.map(|period| period.max(SHORTEST)),
            is_stopped: Rc::clone(&is_stopped),
        };
        let id = self.next;
        self.next += 1;
        self.waiting.insert((due, id), waiting);
        Key { id, is_stopped }
    }

    /// When the next one is due.
    pub(crate) fn next_due(&self) -> Option<Duration> {
        self.waiting.keys().next().map(|(due, _)| *due)
    }

    /// The first timer that is due, and only if it was there before number `end`. It is not in
    /// the list while it runs, so it can do everything, also stop itself.
    pub(crate) fn take_due(&mut self, now: Duration, end: u64) -> Option<(Duration, u64, Waiting)> {
        let key = *self
            .waiting
            .range(..=(now, u64::MAX))
            .map(|(key, _)| key)
            .find(|(_, id)| *id < end)?;
        let waiting = self.waiting.remove(&key)?;
        Some((key.0, key.1, waiting))
    }

    /// The number that the next new timer gets.
    pub(crate) fn end(&self) -> u64 {
        self.next
    }

    /// Puts a timer back after it ran. The times that were missed meanwhile are left out.
    pub(crate) fn put_back(&mut self, due: Duration, id: u64, waiting: Waiting, now: Duration) {
        let Some(period) = waiting.period else {
            return;
        };
        if waiting.is_stopped.get() {
            return;
        }
        let missed = now.saturating_sub(due).as_nanos() / period.as_nanos();
        let steps = u32::try_from(missed).unwrap_or(u32::MAX).saturating_add(1);
        let next = due.saturating_add(period.saturating_mul(steps));
        self.waiting.insert((next.max(now), id), waiting);
    }

    fn remove(&mut self, id: u64) {
        self.waiting.retain(|(_, known), _| *known != id);
    }
}

impl Waiting {
    pub(crate) fn run(&mut self) {
        (self.call)();
    }
}

/// Names a timer.
pub(crate) struct Key {
    id: u64,
    is_stopped: Rc<Cell<bool>>,
}

/// A function that runs later, see [`App::after`](crate::App::after) and
/// [`App::every`](crate::App::every). It also runs if nobody keeps this.
pub struct Timer {
    pub(crate) key: Key,
    pub(crate) events: Weak<Events>,
}

impl Timer {
    /// Makes sure that it does not run again. It can do this itself while it runs.
    pub fn stop(&self) {
        self.key.is_stopped.set(true);
        if let Some(events) = self.events.upgrade() {
            events.timers.borrow_mut().remove(self.key.id);
        }
    }
}

impl fmt::Debug for Timer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Timer")
            .field("is_stopped", &self.key.is_stopped.get())
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    const SECOND: Duration = Duration::from_secs(1);

    /// Runs everything that is due, like the loop does.
    fn run(timers: &RefCell<Timers>, now: Duration) {
        let end = timers.borrow().end();
        loop {
            let due = timers.borrow_mut().take_due(now, end);
            let Some((due, id, mut waiting)) = due else {
                return;
            };
            waiting.run();
            let mut timers = timers.borrow_mut();
            timers.put_back(due, id, waiting, now);
            if timers.next_due().is_some_and(|due| due <= now) {
                // Only new ones may be left. They run the next time.
                assert!(
                    timers
                        .waiting
                        .keys()
                        .all(|(due, id)| *due > now || *id >= end || *due <= now)
                );
            }
        }
    }

    fn log() -> (Rc<RefCell<String>>, impl Fn(&'static str) -> Call) {
        let log = Rc::new(RefCell::new(String::new()));
        let writer = Rc::clone(&log);
        let call = move |name: &'static str| -> Call {
            let log = Rc::clone(&writer);
            Box::new(move || log.borrow_mut().push_str(name))
        };
        (log, call)
    }

    #[test]
    fn they_run_in_order_and_only_when_due() {
        let (log, call) = log();
        let timers = RefCell::new(Timers::default());
        assert_eq!(timers.borrow().next_due(), None);
        for (due, name) in [(3, "c"), (1, "a"), (2, "b"), (1, "A")] {
            timers.borrow_mut().add(due * SECOND, None, call(name));
        }
        run(&timers, Duration::ZERO);
        assert_eq!(*log.borrow(), "");
        run(&timers, SECOND);
        assert_eq!(*log.borrow(), "aA");
        assert_eq!(timers.borrow().next_due(), Some(2 * SECOND));
        run(&timers, 5 * SECOND);
        assert_eq!(*log.borrow(), "aAbc");
        assert_eq!(timers.borrow().next_due(), None);
    }

    #[test]
    fn a_period_keeps_its_rhythm_and_leaves_out_what_it_missed() {
        let (log, call) = log();
        let timers = RefCell::new(Timers::default());
        timers.borrow_mut().add(SECOND, Some(SECOND), call("t"));
        // A little late does not add up.
        run(&timers, SECOND + SECOND / 10);
        assert_eq!(timers.borrow().next_due(), Some(2 * SECOND));
        // The computer slept for a while.
        run(&timers, 100 * SECOND + SECOND / 2);
        assert_eq!(*log.borrow(), "tt");
        assert_eq!(timers.borrow().next_due(), Some(101 * SECOND));
        // No period can keep the loop busy for ever.
        timers
            .borrow_mut()
            .add(Duration::ZERO, Some(Duration::ZERO), call("z"));
        run(&timers, 100 * SECOND + SECOND / 2);
        assert_eq!(*log.borrow(), "ttz");
        assert!(timers.borrow().next_due() > Some(100 * SECOND + SECOND / 2));
    }

    #[test]
    fn a_timer_can_stop_itself_and_start_others() {
        let timers = Rc::new(RefCell::new(Timers::default()));
        let (log, call) = log();
        let own_key = Rc::new(RefCell::new(None::<Key>));
        let (inner, key) = (Rc::clone(&timers), Rc::clone(&own_key));
        let once = call("x");
        let once = Rc::new(RefCell::new(Some(once)));
        let itself: Call = Box::new(move || {
            // It is not in the list now, and the list is free to be used.
            let new = once.borrow_mut().take().expect("it runs only once");
            inner.borrow_mut().add(Duration::ZERO, None, new);
            if let Some(key) = &*key.borrow() {
                key.is_stopped.set(true);
            }
        });
        let key = timers.borrow_mut().add(SECOND, Some(SECOND), itself);
        *own_key.borrow_mut() = Some(key);
        run(&timers, SECOND);
        // The new one is due, but it waits for the next turn.
        assert_eq!(*log.borrow(), "");
        run(&timers, SECOND);
        assert_eq!(*log.borrow(), "x");
        assert_eq!(timers.borrow().next_due(), None);
    }
}
