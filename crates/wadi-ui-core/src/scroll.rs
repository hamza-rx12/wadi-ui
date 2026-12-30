//! Elements whose content can be higher than they are.

use std::time::Duration;

use crate::field::Writing;
use crate::input::{KeyCode, KeyPress, Modifiers, Scroll};
use crate::motion::{Curve, Motion, Moving};
use crate::pixels;
use crate::property::Affects;
use crate::rows::Rows;
use crate::state::Derived;
use crate::tree::{Element, Tree};
use crate::{ElementId, TreeError};

/// So far one step of a wheel goes, and one press of an arrow key, in logical pixels.
const STEP: f32 = 60.0;

/// No device goes so far at once. Places and row numbers are exact up to here.
const FARTHEST: f32 = 1e9;
const LINE: f32 = 40.0;

/// This much of the page stays in sight when the next one comes.
const OVERLAP: f64 = 0.1;

/// How the content gets to a new place, if it does not follow fingers.
const STRIDE: Motion = Motion::over(Duration::from_millis(150), Curve::EaseOut);

/// The speed of fingers is that of their last movements. If they rest for some time before they are
/// lifted, the content stays.
const MEASURED: Duration = Duration::from_millis(100);
const RESTED: Duration = Duration::from_millis(50);

/// In logical pixels for each second. Slower content stays, and nothing gets faster than the second.
const COASTS: (f32, f32) = (50.0, 8000.0);

/// How much of the content of a scrolling element can be seen, and where that is. See
/// [`Tree::scrolled`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scrolled {
    /// 0 at the start of the content and 1 at its end. A long list counts rows and not pixels, because
    /// it does not know how high the others are.
    pub position: f32,
    /// The part of the content that can be seen, and 1 for all of it. A long list estimates it.
    pub page: f32,
    /// The height of the element in logical pixels.
    pub height: f32,
}

impl Default for Scrolled {
    fn default() -> Self {
        Self {
            position: 0.0,
            page: 1.0,
            height: 0.0,
        }
    }
}

/// How an element scrolls. All lengths are in physical pixels, unless something else is said.
///
/// The content has coordinates of its own. In a long list they can also be negative, because nobody
/// knows how high everything before the rows is that exist.
#[derive(Debug)]
pub(crate) struct Scroller {
    /// The coordinate that will be at the top of the element.
    pub(crate) to: f64,
    /// How far the content is from there.
    by: f32,
    moving: Option<Moving>,
    /// Whether it goes on after fingers were lifted. It does not know where that ends.
    is_coasting: bool,
    /// The last movements of fingers: when, and how far in logical pixels.
    fingers: Vec<(Duration, f32)>,
    /// The scale that all of this is for.
    pub(crate) scale: f64,
    /// The first and the last place, as far as they are known.
    pub(crate) limits: (Option<f64>, Option<f64>),
    /// The position to go to after the next layout, which can bring new limits. A long list has its goal
    /// for this.
    wanted: Option<f32>,
    state: Option<Derived<Scrolled>>,
    /// The rows, if this is a long list.
    pub(crate) rows: Option<Box<Rows>>,
}

/// What a tree knows about its scrolling elements.
#[derive(Debug, Default)]
pub(crate) struct Scrolls {
    /// Some of them can be removed by now.
    all: Vec<ElementId>,
    /// Whether one of them moves by itself.
    pub(crate) is_moving: bool,
    /// Whether the last layout has to be followed by another one, or by bindings. That is only so after a
    /// frame if nobody called [`crate::View::arrange`] before.
    pub(crate) waits: bool,
    /// The element that has to be seen after the next layout.
    show: Option<ElementId>,
    /// The one that follows the fingers.
    fingers: Option<ElementId>,
}

/// The box of a scrolling element without what scrolls. In physical pixels.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Window {
    pub(crate) height: f64,
    pub(crate) border: f64,
    /// Above the first row, and below the last one.
    pub(crate) padding: (f64, f64),
}

impl Window {
    /// The height of what can be seen.
    pub(crate) fn page(&self) -> f64 {
        (self.height - 2.0 * self.border).max(0.0)
    }
}

impl Default for Scroller {
    fn default() -> Self {
        Self {
            to: 0.0,
            by: 0.0,
            moving: None,
            is_coasting: false,
            fingers: Vec::new(),
            scale: 1.0,
            limits: (Some(0.0), None),
            wanted: None,
            state: None,
            rows: None,
        }
    }
}

impl Scroller {
    /// The coordinate that is at the top now.
    pub(crate) fn at(&self) -> f64 {
        self.to + f64::from(self.by)
    }

    /// Goes to a place at once.
    pub(crate) fn jump(&mut self, to: f64) {
        self.to = to;
        self.stop();
        self.to = to;
    }

    /// Stays where it is.
    fn stop(&mut self) {
        self.to = self.at();
        self.by = 0.0;
        self.moving = None;
        self.is_coasting = false;
    }

    /// Goes to the position that was asked for last, as far as the content is known.
    fn arrive(&mut self) {
        if let Some(position) = self.wanted.take() {
            let (first, way) = self.way();
            self.jump(first + way * f64::from(position));
        }
    }

    /// The first place, and how far it is from there to the last one. Both are 0 until they are known.
    fn way(&self) -> (f64, f64) {
        let first = self.limits.0.unwrap_or(0.0);
        (first, self.limits.1.map_or(0.0, |last| last - first))
    }

    fn limited(&self, to: f64) -> f64 {
        let (first, last) = self.limits;
        let to = last.map_or(to, |last| to.min(last));
        first.map_or(to, |first| to.max(first))
    }

    /// Goes to a place, and starts from where it is and as fast as it is.
    pub(crate) fn go(&mut self, now: Duration, to: f64, motion: Motion) {
        if self.is_coasting {
            self.stop();
        }
        let to = self.limited(to);
        if motion == Motion::NONE {
            return self.jump(to);
        }
        if to == self.to {
            return;
        }
        let more = [(self.to - to) as f32, 0.0, 0.0, 0.0];
        self.moving = Some(match &self.moving {
            Some(moving) => moving.turn(now, motion, more, [0.0; 4]),
            None => Moving::new(motion, more, [0.0; 4]),
        });
        self.by += more[0];
        self.to = to;
    }

    /// Whether there is more in this direction, or nobody knows.
    fn can_go(&self, by: f64) -> bool {
        let at = if self.is_coasting { self.at() } else { self.to };
        match self.limits {
            (_, Some(last)) if by > 0.0 => at < last,
            (Some(first), _) if by < 0.0 => at > first,
            _ => by != 0.0,
        }
    }

    /// Follows fingers.
    fn follow(&mut self, time: Duration, by: f32) {
        self.stop();
        self.to = self.limited(self.to + f64::from(by) * self.scale);
        let first = time.saturating_sub(MEASURED);
        self.fingers
            .retain(|(then, _)| (first..=time).contains(then));
        match self.fingers.last_mut() {
            Some((last, way)) if *last == time => *way += by,
            _ => self.fingers.push((time, by)),
        }
    }

    /// Goes on alone, as fast as the fingers were.
    fn coast(&mut self, time: Duration) {
        let fingers = std::mem::take(&mut self.fingers);
        let (Some((first, _)), Some((last, _))) = (fingers.first(), fingers.last()) else {
            return;
        };
        let took = last.saturating_sub(*first).as_secs_f32();
        if took <= 0.0 || time.saturating_sub(*last) > RESTED {
            return;
        }
        // Nobody knows how long the first movement took.
        let way: f32 = fingers[1..].iter().map(|(_, by)| by).sum();
        let (least, most) = COASTS;
        let speed = (way / took).clamp(-most, most);
        if speed.abs() < least {
            return;
        }
        let (motion, way) = Motion::coast(speed * self.scale as f32);
        self.moving = Some(Moving::new(motion, [-way, 0.0, 0.0, 0.0], [0.0; 4]));
        self.by = -way;
        self.to += f64::from(way);
        self.is_coasting = true;
    }

    /// Brings it to where it is at this time.
    fn step(&mut self, now: Duration) {
        if let Some(moving) = &mut self.moving {
            let moment = moving.step(now);
            self.by = moment.value[0];
            if moment.is_over {
                self.jump(self.to);
            }
        }
    }

    /// Stays inside of its limits, which can be new.
    fn limit(&mut self, now: Duration, limits: (Option<f64>, Option<f64>)) {
        self.limits = limits;
        let (at, to) = (self.limited(self.at()), self.limited(self.to));
        // What is too fast to stop at the end stops there anyway.
        let is_beyond = at != self.at() && (self.is_coasting || at == to);
        if self.moving.is_none() || is_beyond {
            self.jump(at);
        } else if !self.is_coasting && to != self.to {
            self.go(now, to, STRIDE);
        }
    }

    /// Goes as far as necessary to show what is between two coordinates.
    pub(crate) fn reveal(&mut self, now: Duration, window: &Window, part: (f64, f64), how: Motion) {
        let (top, bottom) = part;
        let start = if self.is_coasting { self.at() } else { self.to };
        let to_top = pixels::top(top - window.border);
        let to_bottom = pixels::rest(bottom, window.height - window.border);
        // Whatever is higher than the page shows the end that is nearer, or stays if it fills the page.
        let to = start.clamp(to_top.min(to_bottom), to_top.max(to_bottom));
        if to != start {
            self.go(now, to, how);
        }
    }

    /// Follows a new scale. Motion ends then.
    fn rescale(&mut self, scale: f64) {
        let ratio = scale / std::mem::replace(&mut self.scale, scale);
        if ratio == 1.0 {
            return;
        }
        let at = self.at();
        let is_at_start = self.limits.0 == Some(at);
        match &mut self.rows {
            Some(rows) => {
                rows.rescale(at, ratio);
                self.jump(0.0);
            }
            None => self.jump(at * ratio),
        }
        // Who sees the start still does, however it is rounded now.
        self.limits = (is_at_start.then_some(self.to), None);
    }
}

impl Element {
    pub(crate) fn scroller(&self) -> Option<&Scroller> {
        self.extras.as_deref()?.scroller.as_deref()
    }

    pub(crate) fn scroller_mut(&mut self) -> Option<&mut Scroller> {
        self.extras.as_deref_mut()?.scroller.as_deref_mut()
    }

    /// So many pixels higher its children are drawn than layout put them.
    pub(crate) fn scrolled(&self) -> i32 {
        let scroller = self.scroller();
        scroller.map_or(0, |scroller| pixels::nearest(scroller.at()))
    }

    /// Whether nothing inside of it is drawn outside of it.
    pub(crate) fn clips(&self) -> bool {
        self.style.clip || self.scroller().is_some() || self.writing().is_some()
    }

    /// What does not scroll, at this scale.
    pub(crate) fn window(&self, scale: f64) -> Window {
        let length = |length| f64::from(pixels::scaled(length, scale));
        let padding = self.style.padding;
        Window {
            height: self.place.height.into(),
            border: pixels::border(self.style.border, scale).into(),
            padding: (length(padding.top), length(padding.bottom)),
        }
    }
}

/// Scrolling. Wheels, touchpads and keys do what people expect, unless a function of the application
/// stops the event.
///
/// ```
/// # use wadi_ui_core::{BoxStyle, Direction, Length, Runtime, View, Viewport};
/// # let mut view = View::new(Viewport::new(200, 100, 1.0)?, &Runtime::new());
/// # let tree = view.tree_mut();
/// let page = tree.add(tree.root(), BoxStyle {
///     direction: Direction::Column,
///     grow: 1.0,
///     ..BoxStyle::default()
/// })?;
/// tree.set_scrollable(page, true)?;
/// // The arrow keys reach it when it has the focus.
/// tree.set_focusable(page, true)?;
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
impl Tree {
    /// Lets people scroll up and down in an element whose content is higher. Its children keep the
    /// height that they would like to have, and what does not fit is cut off. A long list always scrolls.
    ///
    /// Wheels and touchpads scroll the innermost element under the pointer that still can. The arrow
    /// keys, Page Up, Page Down, Home and End do the same for what has the focus. When the focus moves
    /// by keyboard to something that cannot be seen, everything around it scrolls there.
    pub fn set_scrollable(&mut self, element: ElementId, scrolls: bool) -> Result<(), TreeError> {
        let is_label = self.text(element).is_ok();
        let found = self.element_mut(element)?;
        if is_label {
            return Err(TreeError::InsideLabel);
        }
        if found.scroller().is_some() == scrolls {
            return Ok(());
        }
        if scrolls {
            let extras = found.extras.get_or_insert_default();
            extras.scroller = Some(Box::default());
            self.scrolls.all.push(element);
        } else {
            if found.scroller().is_some_and(|s| s.rows.is_some()) {
                return Ok(());
            }
            if let Some(extras) = &mut found.extras {
                extras.scroller = None;
            }
        }
        self.mark(element, Affects::Size);
        Ok(())
    }

    /// Where an element is scrolled to, for a scrollbar.
    pub fn scrolled(&mut self, element: ElementId) -> Result<Derived<Scrolled>, TreeError> {
        let runtime = self.bindings.runtime.clone();
        let scroller = self.scroller_mut(element)?;
        let state = &mut scroller.state;
        Ok(state
            .get_or_insert_with(|| Derived(runtime.value(Scrolled::default())))
            .clone())
    }

    /// Scrolls to a place at once: 0 is the start and 1 is the end, as in [`Scrolled::position`]. What
    /// was added before the next frame counts too.
    ///
    /// This is also a property, see [`Property::ScrollPosition`](crate::Property::ScrollPosition).
    pub fn scroll_to(&mut self, element: ElementId, position: f32) -> Result<(), TreeError> {
        if !position.is_finite() {
            let property = "position";
            return Err(TreeError::InvalidStyle { property });
        }
        let position = position.clamp(0.0, 1.0);
        self.scrolls.show = None;
        let scroller = self.scroller_mut(element)?;
        match &mut scroller.rows {
            Some(rows) => rows.seek(position),
            None => scroller.wanted = Some(position),
        }
        self.has_scrolled();
        Ok(())
    }

    /// Scrolls everything around an element so that it can be seen, after the next layout.
    pub fn scroll_into_view(&mut self, element: ElementId) -> Result<(), TreeError> {
        self.element(element)?;
        self.scrolls.show = Some(element);
        self.changed = true;
        Ok(())
    }

    /// Scrolls so far that the cursor of a field with many lines can be seen, after the next layout.
    pub(crate) fn follow_cursor(&mut self, field: ElementId) {
        let writing = self.elements.get(field).and_then(Element::writing);
        if writing.is_some_and(Writing::has_lines) {
            self.scrolls.show = Some(field);
        }
    }

    /// Scrolls a long list so that a row can be seen. The number counts the items that the list has
    /// when the next frame is made. After the last one, it means the last one.
    ///
    /// [`Tree::choose_with_keys`] does this too.
    pub fn show_row(&mut self, list: ElementId, row: usize) -> Result<(), TreeError> {
        let rows = self.scroller_mut(list)?.rows.as_mut();
        rows.ok_or(TreeError::CannotScroll)?.show(row);
        self.scrolls.show = None;
        self.changed = true;
        Ok(())
    }

    pub(crate) fn scroller_mut(&mut self, id: ElementId) -> Result<&mut Scroller, TreeError> {
        let scroller = self.element_mut(id)?.scroller_mut();
        scroller.ok_or(TreeError::CannotScroll)
    }

    fn has_scrolled(&mut self) {
        self.changed = true;
        self.has_moved = true;
    }

    fn stride(&self) -> Motion {
        match self.stands_still() {
            true => Motion::NONE,
            false => STRIDE,
        }
    }

    /// The first of these elements that can still scroll in a direction, given in physical pixels.
    fn that_can_go(&self, path: &[ElementId], by: f64) -> Option<ElementId> {
        let can_go = |id: &&ElementId| {
            let scroller = self.elements.get(**id).and_then(Element::scroller);
            scroller.is_some_and(|scroller| scroller.can_go(by))
        };
        path.iter().find(can_go).copied()
    }

    /// A wheel turned or fingers moved over these elements, from the inside out.
    pub(crate) fn scroll(&mut self, path: &[ElementId], scroll: Scroll) {
        let is_wheel = scroll.steps_y != 0.0;
        let by = if is_wheel { scroll.steps_y } else { scroll.y };
        if !by.is_finite() {
            return;
        }
        let by = by.clamp(-FARTHEST, FARTHEST);
        let Some(id) = self.that_can_go(path, by.into()) else {
            return;
        };
        let (now, stride) = (self.motions.now, self.stride());
        self.scrolls.fingers = (!is_wheel).then_some(id);
        let Ok(scroller) = self.scroller_mut(id) else {
            return;
        };
        scroller.arrive();
        if is_wheel {
            let start = if scroller.is_coasting {
                scroller.at()
            } else {
                scroller.to
            };
            let to = start + f64::from(by * STEP) * scroller.scale;
            scroller.go(now, to, stride);
        } else {
            scroller.follow(scroll.time, by);
        }
        self.scrolls.is_moving |= is_wheel;
        self.has_scrolled();
    }

    /// The fingers were lifted.
    pub(crate) fn lift_fingers(&mut self, time: Duration) {
        let is_still = self.stands_still();
        let Some(id) = self.scrolls.fingers.take() else {
            return;
        };
        if let Ok(scroller) = self.scroller_mut(id)
            && !is_still
        {
            scroller.coast(time);
            self.scrolls.is_moving = true;
            self.changed = true;
        }
    }

    /// Somebody holds on to what coasts.
    pub(crate) fn hold(&mut self, path: &[ElementId]) {
        for id in path {
            if let Ok(scroller) = self.scroller_mut(*id)
                && scroller.is_coasting
            {
                scroller.stop();
            }
        }
    }

    /// Scrolls for a key that nobody else wanted.
    pub(crate) fn scroll_by_key(&mut self, path: &[ElementId], press: &KeyPress) {
        if press.modifiers != Modifiers::NONE {
            return;
        }
        let sign = match press.key.code {
            KeyCode::Up | KeyCode::PageUp | KeyCode::Home => -1.0,
            KeyCode::Down | KeyCode::PageDown | KeyCode::End => 1.0,
            _ => return,
        };
        let Some(id) = self.that_can_go(path, sign) else {
            return;
        };
        let (now, stride) = (self.motions.now, self.stride());
        let height = f64::from(self.elements.at(id.index()).place.height);
        let Ok(scroller) = self.scroller_mut(id) else {
            return;
        };
        scroller.arrive();
        let by = match press.key.code {
            KeyCode::Up | KeyCode::Down => f64::from(LINE) * scroller.scale,
            KeyCode::PageUp | KeyCode::PageDown => height * (1.0 - OVERLAP),
            _ => {
                let _ = self.scroll_to(id, if sign > 0.0 { 1.0 } else { 0.0 });
                return;
            }
        };
        let start = if scroller.is_coasting {
            scroller.at()
        } else {
            scroller.to
        };
        scroller.go(now, start + sign * by, stride);
        self.scrolls.is_moving = true;
        self.has_scrolled();
    }

    /// Brings everything that scrolls by itself to where it is at this time.
    pub(crate) fn advance_scrolls(&mut self, now: Duration) {
        if !std::mem::take(&mut self.scrolls.is_moving) {
            return;
        }
        let is_still = self.stands_still();
        for id in self.scrolls.all.clone() {
            let Some(element) = self.elements.get_mut(id) else {
                continue;
            };
            let before = element.scrolled();
            let Some(scroller) = element.scroller_mut() else {
                continue;
            };
            if is_still {
                scroller.jump(scroller.to);
            }
            scroller.step(now);
            self.scrolls.is_moving |= scroller.moving.is_some();
            if element.scrolled() != before {
                self.changed = true;
                self.has_moved = true;
            }
        }
    }

    /// Gets everything ready for a layout at this scale.
    pub(crate) fn rescale_scrolls(&mut self, scale: f64) {
        let elements = &mut self.elements;
        self.scrolls.all.retain(|id| {
            let scroller = elements.get_mut(*id).and_then(Element::scroller_mut);
            scroller.map(|scroller| scroller.rescale(scale)).is_some()
        });
    }

    /// Finds out after a layout how far everything can scroll, and which rows long lists need. Bindings
    /// can wait afterwards.
    pub(crate) fn settle_scrolls(&mut self) {
        self.scrolls.waits = false;
        let all = std::mem::take(&mut self.scrolls.all);
        for id in &all {
            self.settle_limits(*id);
        }
        if let Some(element) = self.scrolls.show.take() {
            self.bring(element);
        }
        for id in &all {
            self.settle_state(*id);
        }
        self.scrolls.waits |= !all.is_empty() && !self.bindings.queue.is_empty();
        self.scrolls.all = all;
    }

    fn settle_limits(&mut self, id: ElementId) {
        let (now, how) = (self.motions.now, self.stride());
        let Some(element) = self.elements.get(id) else {
            return;
        };
        let before = element.scrolled();
        let Some(scale) = element.scroller().map(|scroller| scroller.scale) else {
            return;
        };
        let window = element.window(scale);
        // Content that is too high for its place in the middle or at the end also begins above.
        let (mut start, mut end) = (f64::INFINITY, 0.0_f64);
        for child in &element.children {
            let place = self.elements.at(child.index()).place;
            start = start.min(place.y.into());
            end = end.max(f64::from(place.y) + f64::from(place.height));
        }
        let Ok(scroller) = self.scroller_mut(id) else {
            return;
        };
        let mut needs_layout = false;
        if let Some(mut rows) = scroller.rows.take() {
            rows.settle(scroller, &window, now, how);
            scroller.limit(now, rows.limits(&window));
            needs_layout = rows.take_needs_layout();
            scroller.rows = Some(rows);
        } else {
            let end = end + window.padding.1 + window.border;
            let last = pixels::rest(end, window.height).max(0.0);
            let first = pixels::top(start - window.padding.0 - window.border).min(0.0);
            let is_at_start = scroller.moving.is_none() && Some(scroller.to) == scroller.limits.0;
            scroller.limit(now, (Some(first), Some(last)));
            if is_at_start {
                scroller.jump(first);
            }
            scroller.arrive();
        }
        self.scrolls.is_moving |= scroller.moving.is_some();
        if needs_layout {
            self.mark(id, Affects::Content);
            self.scrolls.waits = true;
        }
        if self.elements.at(id.index()).scrolled() != before {
            self.has_scrolled();
        }
    }

    /// Tells the application where an element is scrolled to, and a long list which rows it needs.
    fn settle_state(&mut self, id: ElementId) {
        let held = self.attention.held.first().copied();
        let used = [self.attention.focused, held];
        let used = used.map(|used| used.and_then(|used| self.child_around(id, used)));
        let Some(element) = self.elements.get_mut(id) else {
            return;
        };
        let height = element.place.height;
        let Some(scale) = element.scroller().map(|scroller| scroller.scale) else {
            return;
        };
        let window = element.window(scale);
        let Some(scroller) = element.scroller_mut() else {
            return;
        };
        let at = scroller.at();
        let place = match &mut scroller.rows {
            Some(rows) => {
                rows.want(at, &window);
                rows.ask(used);
                rows.position(at, &window)
            }
            None => {
                let (first, way) = scroller.way();
                let position = if way > 0.0 { (at - first) / way } else { 0.0 };
                Some((position, window.height / (window.height + way).max(1.0)))
            }
        };
        let state = scroller.state.clone();
        self.move_far_rows(id);
        if let (Some(state), Some((position, page))) = (state, place) {
            let new = Scrolled {
                position: position.clamp(0.0, 1.0) as f32,
                page: page.clamp(0.0, 1.0) as f32,
                height: (f64::from(height) / scale) as f32,
            };
            state.0.replace(new, None);
        }
    }

    /// The child of an element that something is inside of, or that it is itself.
    fn child_around(&self, id: ElementId, inside: ElementId) -> Option<ElementId> {
        let mut path = self.ancestors(inside);
        path.find(|inner| self.parent(*inner) == Ok(Some(id)))
    }

    /// The scale of the nearest element around this one that scrolls.
    fn scale_around(&self, id: ElementId) -> Option<f64> {
        let mut around = self.ancestors(id).skip(1);
        around.find_map(|id| Some(self.elements.get(id)?.scroller()?.scale))
    }

    /// Scrolls everything around an element so that it can be seen.
    fn bring(&mut self, element: ElementId) {
        let (now, how) = (self.motions.now, self.stride());
        let ring = self.focus_ring.unwrap_or_default();
        let Some(found) = self.elements.get(element) else {
            return;
        };
        let (mut top, mut bottom) = (0.0, f64::from(found.place.height));
        // Of a text with many lines, only the one with the cursor has to be seen.
        let writing = found.writing().filter(|writing| writing.has_lines());
        if let Some((writing, scale)) = writing.zip(self.scale_around(element))
            && let Some(cursor) = writing.marks().cursor
        {
            let Window {
                border, padding, ..
            } = found.window(scale);
            let start = border + padding.0;
            (top, bottom) = (start + f64::from(cursor.y.0), start + f64::from(cursor.y.1));
        }
        let path: Vec<_> = self.ancestors(element).collect();
        for pair in path.windows(2) {
            let (id, parent) = (pair[0], pair[1]);
            let y = f64::from(self.elements.at(id.index()).place.y);
            (top, bottom) = (top + y, bottom + y);
            let around = self.elements.at(parent.index());
            let Some(scale) = around.scroller().map(|scroller| scroller.scale) else {
                continue;
            };
            let window = around.window(scale);
            let Ok(scroller) = self.scroller_mut(parent) else {
                continue;
            };
            if let Some(rows) = &mut scroller.rows
                && rows.show_far(id)
            {
                return; // Its place is known after the next layout.
            }
            // With the line around what has the focus.
            let more = f64::from(ring.width + ring.gap) * scale;
            scroller.reveal(now, &window, (top - more, bottom + more), how);
            (top, bottom) = (top - scroller.to, bottom - scroller.to);
            self.scrolls.is_moving |= scroller.moving.is_some();
            self.has_scrolled();
        }
    }
}
