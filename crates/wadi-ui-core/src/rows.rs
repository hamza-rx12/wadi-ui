//! Which rows of a long list exist, and where they are.
//!
//! Only rows that can be seen exist, and a few beside them. Nobody knows how high the others are, so
//! nothing here depends on that. One row that can be seen is the anchor: it stays where it is when
//! rows come and go, and the others follow from it. Every row is a whole number of pixels high. So
//! a list looks the same whichever way somebody scrolled there.

use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;

use crate::motion::Motion;
use crate::pixels;
use crate::scroll::{Scroller, Window};
use crate::state::Source;
use crate::tree::{Element, Tree};
use crate::{ElementId, TreeError};

/// So many rows exist before the first one that can be seen, and after the last one. Tab goes there.
const BESIDE: usize = 2;

/// The height of a row in logical pixels, until there is one.
const GUESS: f64 = 32.0;

/// Rows that exist far from the others are here, where nobody can see them.
const FAR: f64 = (1 << 18) as f64;

/// Coordinates larger than this start again from 0, because layout has only 24 bits for them.
const LARGE: f64 = (1 << 20) as f64;

/// So often it looks for the right rows until it takes those that it has.
const TRIES: u32 = 20;

/// The rows that a list needs. The binding of the list reads this.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) struct Wanted {
    pub(crate) first: usize,
    /// The one after the last. There can be fewer items, so that a new one is there at once.
    pub(crate) end: usize,
    /// Rows that stay although nobody sees them, because they have the focus or are held.
    pub(crate) used: [Option<ElementId>; 2],
    /// Counts how often others were wanted, so that asking for the same numbers again after the items
    /// changed is something new.
    asked: u64,
}

/// Where a list should go once the rows there exist.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Goal {
    /// A row that can be seen.
    Row { number: usize, from: Way },
    /// A position as in [`crate::Scrolled`]. The row at the top is one of `between`, as far as the tries
    /// before have shown.
    Position {
        position: f64,
        tries: u32,
        between: (usize, usize),
    },
}

/// How a list goes to a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Way {
    /// Only as far as necessary.
    Near,
    /// At once, because it is before or after all that exist. It is the first or the last one that can
    /// be seen then.
    Below,
    Above,
}

/// A row that exists, or that could not be built.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Row {
    /// The number of its item.
    pub(crate) number: usize,
    pub(crate) element: Option<ElementId>,
    y: f64,
    /// `None` until the first layout.
    height: Option<f64>,
}

impl Row {
    pub(crate) fn new(number: usize, element: Option<ElementId>) -> Self {
        Self {
            number,
            element,
            y: 0.0,
            height: None,
        }
    }
}

/// All lengths are in physical pixels, in the coordinates of the content.
pub(crate) struct Rows {
    /// The number of items.
    count: usize,
    /// In the order of their numbers.
    all: Vec<Row>,
    /// The number of a row, and where its top is.
    anchor: (usize, f64),
    /// The heights of the rows that were built so far, added up, and how many they were.
    measured: (f64, f64),
    gap: f64,
    /// Where the first row is if nothing is scrolled. All others are whole pixels away from there.
    start: f64,
    scale: f64,
    goal: Option<Goal>,
    /// Whether the anchor went somewhere else, so that places cannot be compared with older ones.
    has_jumped: bool,
    /// Whether that happened after the last layout.
    needs_layout: bool,
    wants: Range<usize>,
    /// The rows that the binding built last, and how often it was asked for others.
    filled: Range<usize>,
    asked: u64,
    /// How often in a row there were too few of them.
    tries: u32,
    pub(crate) wanted: Rc<Source<Wanted>>,
}

impl std::fmt::Debug for Rows {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Rows")
            .field("count", &self.count)
            .field("anchor", &self.anchor)
            .field("goal", &self.goal)
            .field("all", &self.all)
            .finish_non_exhaustive()
    }
}

impl Rows {
    pub(crate) fn new(wanted: Rc<Source<Wanted>>) -> Self {
        Self {
            count: 0,
            all: Vec::new(),
            anchor: (0, 0.0),
            measured: (0.0, 0.0),
            gap: 0.0,
            start: 0.0,
            scale: 1.0,
            goal: Some(Goal::Row {
                number: 0,
                from: Way::Below,
            }),
            has_jumped: true,
            needs_layout: false,
            wants: 0..0,
            filled: 0..0,
            asked: 0,
            tries: 0,
            wanted,
        }
    }

    /// How high a row is most of the time, with the gap after it.
    fn typical(&self) -> f64 {
        let (sum, number) = self.measured;
        let height = if number > 0.0 {
            sum / number
        } else {
            GUESS * self.scale
        };
        (height + self.gap).max(1.0)
    }

    /// The rows without a missing one between them and the anchor. The others are out of sight.
    fn line(&self) -> &[Row] {
        &self.all[self.line_at()]
    }

    fn line_at(&self) -> Range<usize> {
        let number = |row: &Row| row.number;
        let Ok(at) = self.all.binary_search_by_key(&self.anchor.0, number) else {
            return 0..0;
        };
        let is_after = |at: usize| {
            let next = self.all.get(at + 1);
            next.is_some_and(|next| next.number == self.all[at].number + 1)
        };
        let (mut start, mut end) = (at, at);
        while start > 0 && is_after(start - 1) {
            start -= 1;
        }
        while is_after(end) {
            end += 1;
        }
        start..end + 1
    }

    fn height(&self, row: &Row) -> f64 {
        row.height.unwrap_or(self.typical() - self.gap)
    }

    fn bottom(&self, row: &Row) -> f64 {
        row.y + self.height(row)
    }

    /// Everything that exists, for the layout.
    /// The number of items.
    pub(crate) fn count(&self) -> usize {
        self.count
    }

    /// The number of the item that a row is for.
    pub(crate) fn number_of(&self, element: ElementId) -> Option<usize> {
        let row = self.all.iter().find(|row| row.element == Some(element));
        row.map(|row| row.number)
    }

    pub(crate) fn elements(&self) -> impl Iterator<Item = Option<ElementId>> {
        self.all.iter().map(|row| row.element)
    }

    /// Notes the height of a row after a layout.
    pub(crate) fn measure(&mut self, at: usize, height: f64) {
        if self.all[at].height.replace(height).is_none() {
            self.measured.0 += height;
            self.measured.1 += 1.0;
        }
    }

    /// Puts all rows below each other, now that their heights are known. Returns whether older places
    /// have nothing to do with these.
    pub(crate) fn line_up(&mut self, start: f64, gap: f64) -> bool {
        (self.start, self.gap) = (start, gap);
        self.anchor.1 = start + pixels::nearest_place(self.anchor.1 - start);
        let line = self.line_at();
        let anchor = self.anchor;
        let typical = self.typical() - gap;
        if let Some(at) = line.clone().find(|at| self.all[*at].number == anchor.0) {
            let mut y = anchor.1;
            for row in &mut self.all[at..line.end] {
                row.y = y;
                y += row.height.unwrap_or(typical) + gap;
            }
            let mut y = anchor.1;
            for row in self.all[line.start..at].iter_mut().rev() {
                y -= row.height.unwrap_or(typical) + gap;
                row.y = y;
            }
        }
        for (at, row) in self.all.iter_mut().enumerate() {
            if !line.contains(&at) {
                row.y = if row.number < anchor.0 {
                    anchor.1 - FAR
                } else {
                    anchor.1 + FAR
                };
            }
        }
        std::mem::take(&mut self.has_jumped)
    }

    /// A place that nobody can see.
    pub(crate) fn out_of_sight(&self) -> f64 {
        self.anchor.1 + FAR
    }

    /// Where a row is, and whether it is out of sight.
    pub(crate) fn place(&self, at: usize) -> (f64, bool) {
        let y = self.all[at].y;
        (y, (y - self.anchor.1).abs() >= FAR)
    }

    /// The first and the last coordinate that can be at the top, as far as they are known.
    pub(crate) fn limits(&self, window: &Window) -> (Option<f64>, Option<f64>) {
        if self.count == 0 {
            let only = Some(self.anchor.1 - window.padding.0 - window.border);
            return (only, only);
        }
        let line = self.line();
        let first = line.first().filter(|row| row.number == 0);
        let last = line.last().filter(|row| row.number + 1 >= self.count);
        let first = first.map(|row| row.y - window.padding.0 - window.border);
        let end = last.map(|row| self.bottom(row) + window.padding.1 + window.border);
        (first, end.map(|end| pixels::rest(end, window.height)))
    }

    /// Scrolls to a row once it exists.
    pub(crate) fn show(&mut self, number: usize) {
        self.goal = Some(Goal::Row {
            number,
            from: Way::Near,
        });
    }

    /// The same for a row that exists out of sight. Returns `false` if it is not one of those.
    pub(crate) fn show_far(&mut self, element: ElementId) -> bool {
        let is_it = |row: &&Row| row.element == Some(element);
        let Some(row) = self.all.iter().find(is_it).copied() else {
            return false;
        };
        let is_far = !self.line().contains(&row);
        if is_far {
            self.show(row.number);
        }
        is_far
    }

    /// Scrolls to a position once the rows there exist.
    pub(crate) fn seek(&mut self, position: f32) {
        self.goal = Some(match position {
            // These are exact.
            0.0 => Goal::Row {
                number: 0,
                from: Way::Below,
            },
            1.0 => Goal::Row {
                number: usize::MAX,
                from: Way::Above,
            },
            _ => Goal::Position {
                position: position.into(),
                tries: 0,
                between: (0, usize::MAX),
            },
        });
    }

    /// Follows a new scale. The content is at the coordinate 0 afterwards, with the same row there.
    pub(crate) fn rescale(&mut self, at: f64, ratio: f64) {
        self.anchor.1 = (self.anchor.1 - at) * ratio;
        self.measured.0 *= ratio;
        self.scale *= ratio;
        self.gap *= ratio;
        self.has_jumped = true;
        for row in &mut self.all {
            row.height = None;
        }
    }

    /// Puts another row at a place, and forgets where the others were.
    fn anchor_at(&mut self, number: usize, y: f64) {
        self.anchor = (number, y);
        self.line_up(self.start, self.gap);
        self.has_jumped = true;
        self.needs_layout = true;
    }

    /// Whether the rows are somewhere else than the last layout put them.
    pub(crate) fn take_needs_layout(&mut self) -> bool {
        std::mem::take(&mut self.needs_layout)
    }

    /// Goes where it should, and finds a new anchor.
    pub(crate) fn settle(
        &mut self,
        scroller: &mut Scroller,
        window: &Window,
        now: Duration,
        how: Motion,
    ) {
        if self.count == 0 {
            self.goal = None;
            scroller.jump(pixels::nearest_place(scroller.at()));
            self.anchor = (0, scroller.at() + window.border + window.padding.0);
            return;
        }
        match self.goal {
            Some(Goal::Row { number, from }) => {
                let number = number.min(self.count - 1);
                self.go_to_row(number, from, scroller, window, now, how);
            }
            Some(Goal::Position {
                position,
                tries,
                between,
            }) => self.go_to_position(position, tries, between, scroller, window),
            None => self.catch_up(scroller.at(), window),
        }
        let top = scroller.at() + window.border;
        let line = self.line();
        let seen = line.iter().find(|row| self.bottom(row) > top);
        // If all are above, the next ones follow the last one.
        if let Some(row) = seen.or(line.last()) {
            self.anchor = (row.number, row.y);
        }
    }

    fn go_to_row(
        &mut self,
        number: usize,
        from: Way,
        scroller: &mut Scroller,
        window: &Window,
        now: Duration,
        how: Motion,
    ) {
        let line = self.line();
        let known = line.iter().find(|row| row.number == number);
        if let Some(row) = known.filter(|row| row.height.is_some() || row.element.is_none()) {
            let (above, below) = window.padding;
            let (top, bottom) = (row.y - above, self.bottom(row) + below);
            scroller.limits = self.limits(window);
            let is_high = bottom - top > window.page();
            match from {
                Way::Near => scroller.reveal(now, window, (top, bottom), how),
                Way::Above if !is_high => {
                    let to = pixels::rest(bottom, window.height - window.border);
                    scroller.go(now, to, Motion::NONE);
                }
                _ => scroller.go(now, top - window.border, Motion::NONE),
            }
            self.goal = None;
            return;
        }
        let from = match (from, line.last()) {
            (Way::Near, Some(last)) if last.number < number => Way::Above,
            (Way::Near, _) => Way::Below,
            _ => from,
        };
        let top = scroller.at() + window.border;
        let y = if from == Way::Above {
            top + window.page() - window.padding.1 - self.typical() + self.gap
        } else {
            top + window.padding.0
        };
        self.anchor_at(number, y);
        self.goal = Some(Goal::Row { number, from });
    }

    fn go_to_position(
        &mut self,
        position: f64,
        tries: u32,
        (mut least, mut most): (usize, usize),
        scroller: &mut Scroller,
        window: &Window,
    ) {
        if let Some(at) = self.find(position, window) {
            scroller.limits = self.limits(window);
            scroller.jump(at);
            self.goal = None;
            return;
        }
        if tries == TRIES {
            self.goal = None;
            return;
        }
        // So many rows fit, as far as anybody knows.
        let mut page = window.page() / self.typical();
        let line = self.line();
        if !line.is_empty() {
            if self.missing(scroller.at(), window) != (0.0, 0.0) {
                return; // The page is not complete yet.
            }
            let (above, below) = self.beside(scroller.at(), window);
            page = self.count as f64 - above - below;
            match above < position * (above + below) {
                true => least = least.max(above as usize),
                false => most = most.min(above.ceil() as usize),
            }
        }
        most = most.min(self.count - 1);
        // The row before the place, or the one after it. Both are fine, because a few rows exist
        // before that one too.
        let mut number = (position * (self.count as f64 - page)).ceil() as usize;
        // Where rows have very different heights, an estimate can be worse than the one before.
        if number <= least || number > most || tries % 3 == 2 {
            number = most - (most.saturating_sub(least)) / 2;
        }
        let top = scroller.at() + window.border;
        self.anchor_at(number, top);
        self.goal = Some(Goal::Position {
            position,
            tries: tries + 1,
            between: (least, most),
        });
    }

    /// If the rows that exist are far away, others take their place. Building all between them would
    /// take long.
    fn catch_up(&mut self, at: f64, window: &Window) {
        let line = self.line();
        let (Some(first), Some(last)) = (line.first(), line.last()) else {
            return;
        };
        let top = at + window.border;
        let (above, below) = (first.y - top, top - self.bottom(last));
        let far = 2.0 * window.page();
        let typical = self.typical();
        // Beyond the first row and the last one there is nothing to catch up with.
        if above > far && first.number > 0 {
            let number = first.number.saturating_sub((above / typical) as usize);
            self.anchor_at(number, top);
        } else if below > far && last.number + 1 < self.count {
            let number = last.number + 1 + ((below - self.gap) / typical) as usize;
            self.anchor_at(number.min(self.count - 1), top);
        }
    }

    /// How many rows are above what can be seen, and how many are below. Parts of a row count too.
    fn beside(&self, at: f64, window: &Window) -> (f64, f64) {
        let top = at + window.border;
        let before = |y: f64| {
            let line = self.line();
            let mut result = line.first().map_or(0.0, |row| row.number as f64);
            for row in line {
                let is_last = row.number + 1 == self.count;
                let gap = if is_last { 0.0 } else { self.gap };
                let part = (y - row.y) / (self.height(row) + gap);
                if part <= 0.0 {
                    break;
                }
                result = row.number as f64 + part.min(1.0);
            }
            result
        };
        let below = self.count as f64 - before(top + window.page());
        (before(top), below.max(0.0))
    }

    /// The position, and the part of the content that can be seen.
    ///
    /// Scrolling down never makes the rows above fewer, nor those below more. So the position never
    /// goes back, whatever the heights are.
    ///
    /// `None` until the rows exist.
    pub(crate) fn position(&self, at: f64, window: &Window) -> Option<(f64, f64)> {
        if self.count == 0 {
            return Some((0.0, 1.0));
        }
        if self.line().is_empty() {
            return None;
        }
        let (above, below) = self.beside(at, window);
        let hidden = above + below;
        if hidden <= 0.0 {
            return Some((0.0, 1.0));
        }
        let all = self.count as f64 * self.typical();
        Some((above / hidden, window.page() / all.max(1.0)))
    }

    /// The coordinate at the top for a position, if all rows exist that can be seen then.
    fn find(&self, position: f64, window: &Window) -> Option<f64> {
        let line = self.line();
        let is_measured = |row: &Row| row.height.is_some() || row.element.is_none();
        let (first, last) = (line.first()?, line.last()?);
        if !line.iter().all(is_measured) {
            return None;
        }
        let limits = self.limits(window);
        let mut low = limits.0.unwrap_or(first.y - window.border);
        let end = self.bottom(last) - window.border - window.page();
        let mut high = limits.1.unwrap_or(end);
        if high < low {
            return limits.0;
        }
        let is_before = |at: f64| {
            let there = self.position(at, window);
            there.is_some_and(|(there, _)| there < position)
        };
        if !is_before(low) && limits.0.is_none() || is_before(high) && limits.1.is_none() {
            return None;
        }
        while high - low > 0.25 {
            let middle = (low + high) / 2.0;
            if is_before(middle) {
                low = middle;
            } else {
                high = middle;
            }
        }
        Some(pixels::nearest_place(high))
    }

    /// So much of the page above and below the rows is empty, although there are more items.
    fn missing(&self, at: f64, window: &Window) -> (f64, f64) {
        let line = self.line();
        let (Some(first), Some(last)) = (line.first(), line.last()) else {
            return (0.0, 0.0);
        };
        let top = at + window.border;
        let above = first.y - self.gap - top;
        let below = top + window.page() - self.bottom(last) - self.gap;
        let is_start = first.number == 0;
        let is_end = last.number + 1 >= self.count;
        (
            if is_start { 0.0 } else { above.max(0.0) },
            if is_end { 0.0 } else { below.max(0.0) },
        )
    }

    /// Finds out which rows should exist.
    pub(crate) fn want(&mut self, at: f64, window: &Window) {
        if self.count == 0 {
            // So many could be seen if there were some.
            self.wants = 0..(window.page() / self.typical()) as usize + 1 + BESIDE;
            return;
        }
        let top = at + window.border;
        let bottom = top + window.page();
        let typical = self.typical();
        let rows = |way: f64| (way / typical).ceil().max(0.0) as usize;
        let (above, below) = self.missing(at, window);
        self.tries = if above + below > 0.0 {
            self.tries + 1
        } else {
            0
        };
        let line = self.line();
        let (first, last) = if let (Some(first), Some(last)) = (line.first(), line.last()) {
            let is_seen = |row: &&Row| self.bottom(row) > top && row.y < bottom;
            let numbers = line.iter().filter(is_seen).map(|row| row.number);
            let least = numbers.clone().min().unwrap_or(last.number);
            let most = numbers.max().unwrap_or(first.number);
            // Where rows are much lower than most, twice as many each time get there soon.
            let more = if self.tries > 2 { line.len() } else { 1 };
            (
                match above > 0.0 {
                    true => first.number.saturating_sub(rows(above).max(more)),
                    false => least,
                },
                match below > 0.0 {
                    true => last.number.saturating_add(rows(below).max(more)),
                    false => most,
                },
            )
        } else {
            let (number, y) = self.anchor;
            (
                number.saturating_sub(rows(y - top)),
                number.saturating_add(rows(bottom - y)),
            )
        };
        let end = last.saturating_add(1 + BESIDE);
        self.wants = first.saturating_sub(BESIDE)..end;
    }

    /// Asks the binding for the rows that should exist.
    pub(crate) fn ask(&mut self, used: [Option<ElementId>; 2]) {
        if self.filled != self.wants {
            self.filled = self.wants.clone();
            self.asked += 1;
        }
        let wanted = Wanted {
            first: self.wants.start,
            end: self.wants.end,
            used,
            asked: self.asked,
        };
        self.wanted.replace(wanted, None);
    }

    /// The items changed. Finds the anchor again, and returns which rows should exist now. `number_of`
    /// knows the new numbers of rows whose items are still there, and `passed` tells how many of the
    /// items before a number are.
    fn follow(
        &mut self,
        (at, limits): (f64, (Option<f64>, Option<f64>)),
        window: &Window,
        count: usize,
        number_of: impl Fn(ElementId) -> Option<usize>,
        passed: impl FnOnce(usize) -> usize,
    ) -> Range<usize> {
        self.count = count;
        let top = at + window.border;
        let mut old = self.anchor.0;
        if let Some(first) = self.line().iter().find(|row| self.bottom(row) > top) {
            old = first.number;
            if limits.0.is_some_and(|first| at <= first) {
                // Who sees the start wants to see what is new there.
                (old, self.anchor) = (0, (0, first.y));
            } else {
                let bottom = top + window.page();
                let line = self.line().iter();
                let seen = line.filter(|row| self.bottom(row) > top && row.y < bottom);
                let mut stay = seen.filter_map(|row| Some((row, number_of(row.element?)?)));
                self.anchor = match stay.next() {
                    Some((row, number)) => {
                        old = row.number;
                        (number, row.y)
                    }
                    None => (passed(first.number).min(count.saturating_sub(1)), first.y),
                };
            }
        } else {
            self.anchor.0 = old.min(count.saturating_sub(1));
        }
        let above = old.saturating_sub(self.wants.start);
        let below = self.wants.end.saturating_sub(old);
        self.filled = self.anchor.0.saturating_sub(above)..self.anchor.0.saturating_add(below);
        self.filled.clone()
    }

    /// Takes the rows that exist from now on. Returns whether they are others than before.
    fn refill(&mut self, mut new: Vec<Row>) -> bool {
        for row in &mut new {
            let is_same = |old: &&Row| old.element == row.element && row.element.is_some();
            if let Some(old) = self.all.iter().find(is_same) {
                (row.y, row.height) = (old.y, old.height);
            }
        }
        // One that failed has a place too, and nobody else knows about a change there.
        let is_same =
            |(old, new): (&Row, &Row)| old.element == new.element && new.element.is_some();
        let has_changed = self.all.len() != new.len() || !self.all.iter().zip(&new).all(is_same);
        self.all = new;
        has_changed
    }
}

impl Element {
    /// The rows, if this is a long list.
    pub(crate) fn rows(&self) -> Option<&Rows> {
        self.scroller()?.rows.as_deref()
    }
}

impl Tree {
    pub(crate) fn rows_mut(&mut self, list: ElementId) -> Result<&mut Rows, TreeError> {
        let rows = self.scroller_mut(list)?.rows.as_deref_mut();
        rows.ok_or(TreeError::CannotScroll)
    }

    /// See [`Rows::follow`].
    pub(crate) fn follow_items(
        &mut self,
        list: ElementId,
        count: usize,
        number_of: impl Fn(ElementId) -> Option<usize>,
        passed: impl FnOnce(usize) -> usize,
    ) -> Result<Range<usize>, TreeError> {
        let scroller = self.scroller_mut(list)?;
        let place = (scroller.at(), scroller.limits);
        let scale = scroller.scale;
        let window = self.element(list)?.window(scale);
        let rows = self.rows_mut(list)?;
        Ok(rows.follow(place, &window, count, number_of, passed))
    }

    /// See [`Rows::refill`].
    pub(crate) fn refill(&mut self, list: ElementId, rows: Vec<Row>) -> Result<(), TreeError> {
        if self.rows_mut(list)?.refill(rows) {
            self.mark(list, crate::property::Affects::Content);
        }
        Ok(())
    }

    /// Starts to count from 0 again if somebody scrolled very far. Everything stays where it is.
    pub(crate) fn move_far_rows(&mut self, list: ElementId) {
        let Ok(scroller) = self.scroller_mut(list) else {
            return;
        };
        let by = pixels::nearest_place(scroller.to);
        let Some(rows) = scroller.rows.as_mut().filter(|_| by.abs() > LARGE) else {
            return;
        };
        rows.anchor.1 -= by;
        for row in &mut rows.all {
            row.y -= by;
        }
        scroller.to -= by;
        let (first, last) = scroller.limits;
        scroller.limits = (first.map(|at| at - by), last.map(|at| at - by));
        let Some(element) = self.elements.get(list) else {
            return;
        };
        let leaving = element.leaving().iter().map(|(_, id)| *id);
        let children = element.children.iter().copied().chain(leaving);
        for id in children.collect::<Vec<_>>() {
            if let Some(row) = self.elements.get_mut(id) {
                row.place.y = (f64::from(row.place.y) - by) as f32;
                row.forget_place();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::LARGE;
    use crate::{
        BoxStyle, Derived, ElementId, Fonts, Input, Length, Property, Runtime, Scroll, Tree, View,
        Viewport,
    };

    #[test]
    fn coordinates_stay_small_enough_for_the_layout() {
        let mut view = View::new(Viewport::new(200, 1000, 1.0).unwrap(), &Runtime::new());
        let mut fonts = Fonts::without_system();
        let tree = view.tree_mut();
        let style = BoxStyle {
            grow: 1.0,
            ..BoxStyle::default()
        };
        let list = tree.add(tree.root(), style).unwrap();
        let row = |tree: &mut Tree, row: ElementId, _: &Derived<usize>| {
            tree.set(row, Property::Height, Length::Px(900.0))
        };
        let numbers: std::rc::Rc<[usize]> = (0..5000).collect();
        tree.bind_long_list(list, move || numbers.clone(), |number| *number, row)
            .unwrap();
        view.frame(Duration::ZERO, &mut fonts).unwrap();
        view.input(Input::PointerMove { x: 9.0, y: 9.0 });
        let mut was_reset = false;
        let mut last = 0.0;
        // Twice as far as the limit. Each time less than two pages, because more is a jump.
        for _ in 0..1200 {
            let y = 1800.0;
            view.input(Input::Scroll(Scroll {
                y,
                ..Scroll::default()
            }));
            assert!(view.next_call(true, &mut Fonts::without_system()).is_none());
            view.tree_mut().update();
            while view.arrange(Duration::ZERO, &mut fonts) {
                view.tree_mut().update();
            }
            let at = view.tree().element(list).unwrap().scroller().unwrap().at();
            assert!(at.abs() < LARGE + 1800.0, "{at}");
            was_reset |= at < last;
            last = at;
        }
        assert!(was_reset);
    }
}
