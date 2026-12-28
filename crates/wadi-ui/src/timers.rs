//! Functions of the application that run later.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fmt;
use std::rc::{Rc, Weak};
use std::time::Duration;

use crate::events::Events;

/// A shorter period would keep the processor busy.
const SHORTEST: Duration = Duration::from_millis(1);

/// A function of the application. It can be used up, stopped or replaced while it runs.
pub(crate) type Call = Rc<RefCell<dyn FnMut()>>;

/// Runs a function, unless it is running already and made the loop turn.
pub(crate) fn run(call: &Call) {
    if let Ok(mut call) = call.try_borrow_mut() {
        call();
    }
}

/// Everything that waits for its time, in this order. The clock belongs to the caller.
#[derive(Default)]
pub(crate) struct Timers {
    waiting: BTreeMap<(Duration, u64), Waiting>,
    /// The number of the next timer. Those that are due at the same time run in this order.
    next: u64,
}

struct Waiting {
    call: Call,
    period: Option<Duration>,
}

impl Timers {
    /// Adds a timer, and returns its number. One without a period runs once.
    pub(crate) fn add(&mut self, due: Duration, period: Option<Duration>, call: Call) -> u64 {
        let period = period.map(|period| period.max(SHORTEST));
        let id = self.next;
        self.next += 1;
        self.waiting.insert((due, id), Waiting { call, period });
        id
    }

    /// When the next one is due.
    pub(crate) fn next_due(&self) -> Option<Duration> {
        self.waiting.keys().next().map(|(due, _)| *due)
    }

    /// The number that the next new timer gets.
    pub(crate) fn end(&self) -> u64 {
        self.next
    }

    /// The function of the first timer that is due, and only if it was there before number
    /// `end`. One with a period then waits for its next time. Those that were missed are left out.
    pub(crate) fn take_due(&mut self, now: Duration, end: u64) -> Option<Call> {
        let mut due = self.waiting.range(..=(now, u64::MAX)).map(|(key, _)| *key);
        let (due, id) = due.find(|(_, id)| *id < end)?;
        let waiting = self.waiting.remove(&(due, id))?;
        let call = Rc::clone(&waiting.call);
        if let Some(period) = waiting.period {
            let missed = (now - due).as_nanos() / period.as_nanos();
            let steps = u32::try_from(missed).unwrap_or(u32::MAX).saturating_add(1);
            let next = due.saturating_add(period.saturating_mul(steps));
            // Later than now in any case, or this would never end.
            let next = next.max(now.saturating_add(SHORTEST));
            self.waiting.insert((next, id), waiting);
        }
        Some(call)
    }

    fn remove(&mut self, id: u64) -> Option<Call> {
        let mut keys = self.waiting.keys();
        let key = *keys.find(|(_, known)| *known == id)?;
        self.waiting.remove(&key).map(|waiting| waiting.call)
    }
}

/// A function that runs later, see [`App::after`](crate::App::after) and
/// [`App::every`](crate::App::every). It also runs if nobody keeps this.
pub struct Timer {
    pub(crate) id: u64,
    pub(crate) events: Weak<Events>,
}

impl Timer {
    /// Makes sure that it does not run again. It can do this itself while it runs.
    pub fn stop(&self) {
        if let Some(events) = self.events.upgrade() {
            let removed = events.timers.borrow_mut().remove(self.id);
            // What the function owns may use timers too when it is dropped.
            drop(removed);
        }
    }
}

impl fmt::Debug for Timer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Timer")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: Duration = Duration::from_secs(1);

    /// Runs everything that is due, like the loop does.
    fn run_due(timers: &RefCell<Timers>, now: Duration) {
        let end = timers.borrow().end();
        loop {
            let due = timers.borrow_mut().take_due(now, end);
            let Some(call) = due else {
                return;
            };
            run(&call);
        }
    }

    fn log() -> (Rc<RefCell<String>>, impl Fn(&'static str) -> Call) {
        let log = Rc::new(RefCell::new(String::new()));
        let writer = Rc::clone(&log);
        let call = move |name: &'static str| -> Call {
            let log = Rc::clone(&writer);
            Rc::new(RefCell::new(move || log.borrow_mut().push_str(name)))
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
        run_due(&timers, Duration::ZERO);
        assert_eq!(*log.borrow(), "");
        run_due(&timers, SECOND);
        assert_eq!(*log.borrow(), "aA");
        assert_eq!(timers.borrow().next_due(), Some(2 * SECOND));
        run_due(&timers, 5 * SECOND);
        assert_eq!(*log.borrow(), "aAbc");
        assert_eq!(timers.borrow().next_due(), None);
    }

    #[test]
    fn a_period_keeps_its_rhythm_and_leaves_out_what_it_missed() {
        let (log, call) = log();
        let timers = RefCell::new(Timers::default());
        timers.borrow_mut().add(SECOND, Some(SECOND), call("t"));
        // A little late does not add up.
        run_due(&timers, SECOND + SECOND / 10);
        assert_eq!(timers.borrow().next_due(), Some(2 * SECOND));
        // The computer slept for a while.
        run_due(&timers, 100 * SECOND + SECOND / 2);
        assert_eq!(*log.borrow(), "tt");
        assert_eq!(timers.borrow().next_due(), Some(101 * SECOND));
        // No period can keep the loop busy for ever.
        timers
            .borrow_mut()
            .add(Duration::ZERO, Some(Duration::ZERO), call("z"));
        run_due(&timers, 100 * SECOND + SECOND / 2);
        assert_eq!(*log.borrow(), "ttz");
        assert!(timers.borrow().next_due() > Some(100 * SECOND + SECOND / 2));
    }

    #[test]
    fn a_timer_can_stop_itself_and_start_others() {
        let timers = Rc::new(RefCell::new(Timers::default()));
        let (log, call) = log();
        let new = call("x");
        let inner = Rc::clone(&timers);
        let itself = Rc::new(RefCell::new(move || {
            // The list is free to be used, and this one has the first number.
            assert!(inner.borrow_mut().remove(0).is_some());
            let new = Rc::clone(&new);
            inner.borrow_mut().add(Duration::ZERO, None, new);
        }));
        timers.borrow_mut().add(SECOND, Some(SECOND), itself);
        run_due(&timers, SECOND);
        // The new one is due, but it waits for the next turn.
        assert_eq!(*log.borrow(), "");
        run_due(&timers, SECOND);
        assert_eq!(*log.borrow(), "x");
        assert_eq!(timers.borrow().next_due(), None);
    }
}
