//! What moves in a tree, and what can still be seen of an element that was removed.

use std::collections::VecDeque;
use std::time::Duration;

use crate::motion::{Animate, Motion, Moving, Parts};
use crate::pixels::{SAME_EDGE, Transform};
use crate::property::{Affects, Movable, Property, Styles};
use crate::style::BoxStyle;
use crate::tree::{Element, Tree};
use crate::{ElementId, TreeError};

/// So many removed elements can still be seen at most. A window that nobody can see gets no frames,
/// and nothing would end there.
const MAX_LEAVING: usize = 64;

/// The movements of one element.
#[derive(Debug, Default)]
pub(crate) struct Moves {
    tracks: Vec<Track>,
    /// What the application asked for, while the element shows something else.
    wanted: Option<Box<Styles>>,
    glide: Option<Glide>,
    /// Whether it is in [`Motions::moving`].
    is_moving: bool,
    /// Whether it was removed.
    is_leaving: bool,
    /// The children that were removed and can still be seen. Each one is drawn before the child with
    /// this number, or after all if there is none.
    pub(crate) leaving: Vec<(usize, ElementId)>,
}

/// One property that can move.
#[derive(Debug)]
struct Track {
    property: &'static dyn Movable,
    /// For new values.
    motion: Motion,
    /// Where it goes when the element is removed.
    leave: Option<(Parts, Motion)>,
    moving: Option<Box<Moving>>,
}

/// Moves an element from its old place to its new one after a layout.
#[derive(Debug)]
struct Glide {
    motion: Motion,
    /// Where the last layout put it, or `None` if there was none. In physical pixels.
    place: Option<(f32, f32)>,
    /// How far it is from there.
    by: (f32, f32),
    moving: Option<Moving>,
}

/// The movements of a tree.
#[derive(Debug, Default)]
pub(crate) struct Motions {
    /// The time of the last frame.
    pub(crate) now: Duration,
    /// Elements with something on its way. Some of them can be removed by now.
    moving: Vec<ElementId>,
    /// Elements with a [`Glide`]. Some of them can be removed by now.
    gliders: Vec<ElementId>,
    /// Those that were removed, the first one first. Some of them can be gone by now.
    leavers: VecDeque<ElementId>,
    /// Whether the next layout moves everything at once, because the window changed.
    pub(crate) jumps: bool,
    /// Whether the size of something is on its way.
    pub(crate) resizes: bool,
    /// Whether new values are there at once for now.
    pub(crate) is_still: bool,
}

impl Motions {
    pub(crate) fn any(&self) -> bool {
        !self.moving.is_empty()
    }
}

impl Moves {
    /// The track of a property, which can be new.
    fn track(&mut self, property: &'static dyn Movable) -> &mut Track {
        let known = |track: &Track| track.property.name() == property.name();
        let at = self.tracks.iter().position(known).unwrap_or_else(|| {
            // Most elements have one or two.
            self.tracks.reserve_exact(1);
            self.tracks.push(Track {
                property,
                motion: Motion::NONE,
                leave: None,
                moving: None,
            });
            self.tracks.len() - 1
        });
        &mut self.tracks[at]
    }

    fn any(&self) -> bool {
        let glide = self.glide.as_ref().and_then(|glide| glide.moving);
        glide.is_some() || self.tracks.iter().any(|track| track.moving.is_some())
    }
}

impl Element {
    fn moves(&self) -> Option<&Moves> {
        self.extras.as_deref()?.moves.as_deref()
    }

    fn moves_mut(&mut self) -> &mut Moves {
        let extras = self.extras.get_or_insert_default();
        extras.moves.get_or_insert_default()
    }

    /// What the application asked for. The element can still be on the way to it.
    pub(crate) fn wanted(&self) -> &BoxStyle {
        let wanted = self.moves().and_then(|moves| moves.wanted.as_deref());
        wanted.map_or(&self.style, |wanted| &wanted.own)
    }

    /// The same for the text of a label.
    pub(crate) fn wanted_text(&self) -> Option<&crate::TextStyle> {
        let wanted = self.moves().and_then(|moves| moves.wanted.as_deref());
        match wanted {
            Some(wanted) => wanted.text.as_ref(),
            None => self.label.as_deref().map(|label| &label.style),
        }
    }

    /// Whether a new value of some property may take time.
    pub(crate) fn has_tracks(&self) -> bool {
        self.moves().is_some_and(|moves| !moves.tracks.is_empty())
    }

    /// How far it is drawn from where layout put it, in physical pixels.
    pub(crate) fn shift(&self, scale: f64) -> (f64, f64) {
        let glide = self.moves().and_then(|moves| moves.glide.as_ref());
        let (x, y) = glide.map_or((0.0, 0.0), |glide| glide.by);
        let offset = self.style.offset;
        (
            f64::from(offset.x) * scale + f64::from(x),
            f64::from(offset.y) * scale + f64::from(y),
        )
    }

    /// Whether it is drawn larger, smaller or turned.
    pub(crate) fn is_transformed(&self) -> bool {
        let turned = self.style.rotation;
        // Most are not, and `%` is slow.
        self.style.scale != 1.0 || (turned != 0.0 && turned % 360.0 != 0.0)
    }

    /// The same as numbers. `middle` is that of its box.
    pub(crate) fn transform(&self, middle: (f64, f64)) -> Option<Transform> {
        let is_needed = self.is_transformed();
        is_needed.then(|| Transform::about(middle, self.style.scale, self.style.rotation))
    }

    /// The children that were removed and can still be seen.
    pub(crate) fn leaving(&self) -> &[(usize, ElementId)] {
        self.moves().map_or(&[], |moves| &moves.leaving)
    }

    /// Forgets where layout put it, because that counted from another element.
    pub(crate) fn forget_place(&mut self) {
        let moves = self.extras.as_mut().and_then(|e| e.moves.as_deref_mut());
        if let Some(glide) = moves.and_then(|moves| moves.glide.as_mut()) {
            glide.place = None;
        }
    }

    fn styles(&self) -> Styles {
        Styles {
            own: self.style,
            text: self.label.as_deref().map(|label| label.style.clone()),
        }
    }

    /// Whether a layout gave it a place with pixels.
    fn is_placed(&self) -> bool {
        self.place.width > 0.0 && self.place.height > 0.0
    }
}

/// Motion. An application says once how something moves. After that no function of it runs until
/// everything is where it should be.
///
/// Everything moves in frames that somebody can see, and never wakes a hidden window. What was on its
/// way there is over when the window is shown again.
///
/// ```
/// # use std::time::Duration;
/// # use wadi_ui_core::{BoxStyle, Curve, Motion, Offset, Property, Runtime, View, Viewport};
/// # let mut view = View::new(Viewport::new(200, 100, 1.0)?, &Runtime::new());
/// # let tree = view.tree_mut();
/// let quick = Motion::over(Duration::from_millis(150), Curve::EaseOut);
/// let card = tree.add(tree.root(), BoxStyle::default())?;
/// // Fades and slides in, now.
/// tree.enter_from(card, Property::Opacity, 0.0, quick)?;
/// tree.enter_from(card, Property::Offset, Offset::new(0.0, 20.0), quick)?;
/// // Fades out when it is removed.
/// tree.leave_to(card, Property::Opacity, 0.0, quick)?;
/// // Goes to its new place when others come and go.
/// tree.animate_place(card, Motion::spring(Duration::from_millis(350), 0.0))?;
/// // Every new background fades in, also one from a binding.
/// tree.animate(card, Property::Background, quick)?;
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
impl Tree {
    /// Says how a property gets to new values from now on, wherever they come from.
    /// [`Tree::style`] returns the new value at once.
    ///
    /// Values that are set before this appear at once. If something is on its way already, it goes
    /// on as it was until the next change. [`Motion::NONE`] ends the use of motion.
    ///
    /// Position, scale, rotation, opacity and colours need no layout. Sizes, paddings and the size of
    /// a font need one for each frame, and new letters. [`Property::Scale`] is cheaper.
    pub fn animate<T: Animate>(
        &mut self,
        element: ElementId,
        property: Property<T>,
        motion: Motion,
    ) -> Result<(), TreeError> {
        let property = self.movable(element, property)?;
        self.element_mut(element)?
            .moves_mut()
            .track(property)
            .motion = motion;
        Ok(())
    }

    /// Shows an element as if a property had this value until now, and lets it go to its real value.
    /// It suits something new.
    pub fn enter_from<T: Animate>(
        &mut self,
        element: ElementId,
        property: Property<T>,
        value: T,
        motion: Motion,
    ) -> Result<(), TreeError> {
        let property = self.movable(element, property)?;
        let from = self.checked(element, property, value)?;
        let is_still = self.is_still(motion);
        let now = self.element_mut(element)?;
        let (mut shown, moves) = (now.styles(), now.moves_mut());
        let wanted = moves.wanted.get_or_insert_with(|| Box::new(shown.clone()));
        let ends = from.zip(property.parts(wanted)).filter(|_| !is_still);
        // There is nothing between some values. Then it is there already.
        if let Some((from, to)) = ends {
            property.set_parts(&mut shown, from);
            moves.track(property).moving = Some(Box::new(Moving::new(motion, from, to)));
        }
        self.show(element, shown);
        self.settle(element);
        Ok(())
    }

    /// Lets a property go to this value when the element is removed. It can be seen until then, with
    /// everything inside of it.
    ///
    /// For the application it is gone at once: its handle, its bindings and its functions. The others
    /// take its place at once too, so [`Tree::animate_place`] goes well with it.
    ///
    /// Fails for properties that need a layout.
    pub fn leave_to<T: Animate>(
        &mut self,
        element: ElementId,
        property: Property<T>,
        value: T,
        motion: Motion,
    ) -> Result<(), TreeError> {
        let property = self.movable(element, property)?;
        if property.affects() > Affects::Paint {
            let property = property.name();
            return Err(TreeError::NeedsLayout { property });
        }
        let to = self.checked(element, property, value)?;
        let moves = self.element_mut(element)?.moves_mut();
        moves.track(property).leave = to.map(|to| (to, motion));
        Ok(())
    }

    /// Lets an element glide when layout gives it another place in its parent, for example because
    /// something before it was added or removed. This needs one layout, and none on the way.
    ///
    /// It is there at once if it is new or has a new parent, and if the window has another size.
    /// [`Motion::NONE`] ends it.
    pub fn animate_place(&mut self, element: ElementId, motion: Motion) -> Result<(), TreeError> {
        let found = self.element_mut(element)?;
        let place = found.is_placed().then_some((found.place.x, found.place.y));
        let glide = &mut found.moves_mut().glide;
        match glide {
            Some(glide) if motion != Motion::NONE => glide.motion = motion,
            Some(_) => {
                *glide = None;
                self.motions.gliders.retain(|glider| *glider != element);
                self.mark(element, Affects::Paint);
            }
            None if motion == Motion::NONE => {}
            None => {
                *glide = Some(Glide {
                    motion,
                    place,
                    by: (0.0, 0.0),
                    moving: None,
                });
                self.motions.gliders.push(element);
            }
        }
        Ok(())
    }

    fn is_still(&self, motion: Motion) -> bool {
        motion == Motion::NONE || self.stands_still()
    }

    /// Whether nothing may move now.
    pub(crate) fn stands_still(&self) -> bool {
        self.motions.is_still || self.bindings.runtime.is_still()
    }

    /// Lets an element go at once when it is removed, whatever it would do to leave.
    pub(crate) fn stay_away(&mut self, id: ElementId) {
        let element = self.elements.get_mut(id);
        let extras = element.and_then(|element| element.extras.as_mut());
        if let Some(moves) = extras.and_then(|extras| extras.moves.as_mut()) {
            moves.tracks.iter_mut().for_each(|track| track.leave = None);
        }
    }

    /// The property without its type, if the element has it.
    fn movable<T: Animate>(
        &self,
        element: ElementId,
        property: Property<T>,
    ) -> Result<&'static dyn Movable, TreeError> {
        let definition = property.definition();
        match definition.has_value(&mut self.element(element)?.styles()) {
            true => Ok(definition),
            false => Err(TreeError::NotALabel),
        }
    }

    /// The numbers of a value, if the element would accept it.
    fn checked<T: Animate>(
        &self,
        element: ElementId,
        property: &'static dyn Movable,
        value: T,
    ) -> Result<Option<Parts>, TreeError> {
        let parts = value.parts();
        if let Some(parts) = parts {
            let mut styles = self.element(element)?.styles();
            property.set_parts(&mut styles, parts);
            styles.own.check()?;
            styles.text.map_or(Ok(()), |text| text.check())?;
        }
        Ok(parts)
    }

    /// Changes what an element should look like. What has a motion goes there, and the rest is there
    /// at once.
    pub(crate) fn aim(
        &mut self,
        id: ElementId,
        change: impl FnOnce(&mut Styles),
    ) -> Result<(), TreeError> {
        let (now, is_still) = (self.motions.now, self.stands_still());
        let element = self.element_mut(id)?;
        let mut shown = element.styles();
        let moves = element.moves_mut();
        let mut old = moves
            .wanted
            .take()
            .map_or_else(|| shown.clone(), |old| *old);
        let mut wanted = old.clone();
        change(&mut wanted);
        let mut new = wanted.clone();
        for track in &mut moves.tracks {
            let Track {
                property, motion, ..
            } = *track;
            let to = property.parts(&mut wanted);
            if property.parts(&mut old) != to {
                let ends = property.parts(&mut shown).zip(to);
                let ends = ends.filter(|_| motion != Motion::NONE && !is_still);
                track.moving = ends.map(|(from, to)| {
                    Box::new(match &track.moving {
                        Some(moving) => moving.turn(now, motion, [0.0; 4], to),
                        None => Moving::new(motion, from, to),
                    })
                });
            }
            if track.moving.is_some() {
                property.copy(&mut shown, &mut new);
            }
        }
        moves.wanted = Some(Box::new(wanted));
        self.show(id, new);
        self.settle(id);
        Ok(())
    }

    /// Changes what can be seen of an element.
    fn show(&mut self, id: ElementId, new: Styles) {
        let Some(element) = self.elements.get_mut(id) else {
            return;
        };
        let own = element.style.change(&new.own);
        element.style = new.own;
        let mut text = None;
        if let (Some(label), Some(new)) = (element.label.as_deref_mut(), new.text) {
            text = label.style.change(&new);
            label.style = new;
        }
        for affects in [own, text].into_iter().flatten() {
            self.mark(id, affects);
        }
    }

    /// Notes whether something of an element is on its way, and forgets what is of no use any more.
    fn settle(&mut self, id: ElementId) {
        let Some(element) = self.elements.get_mut(id) else {
            return;
        };
        let moves = element.moves_mut();
        let is_used = |track: &Track| {
            track.moving.is_some() || track.leave.is_some() || track.motion != Motion::NONE
        };
        moves.tracks.retain(is_used);
        if moves.tracks.iter().all(|track| track.moving.is_none()) {
            moves.wanted = None;
        }
        if moves.any() && !moves.is_moving {
            moves.is_moving = true;
            self.motions.moving.push(id);
        }
    }

    /// Brings everything that moves to where it is at this time.
    pub(crate) fn advance(&mut self, now: Duration) {
        self.motions.now = now;
        self.advance_scrolls(now);
        let resized = std::mem::take(&mut self.motions.resizes);
        let mut moving = std::mem::take(&mut self.motions.moving);
        moving.retain(|id| self.step(*id, now));
        self.motions.moving = moving;
        // Pictures waited for this, and the last step can be too small to change anything else.
        self.changed |= resized && !self.motions.resizes;
    }

    /// Returns whether it still moves.
    fn step(&mut self, id: ElementId, now: Duration) -> bool {
        let is_still = self.bindings.runtime.is_still();
        let Some(element) = self.elements.get_mut(id) else {
            return false;
        };
        let mut new = element.styles();
        let moves = element.moves_mut();
        let mut resizes = false;
        for track in &mut moves.tracks {
            let Some(moving) = &mut track.moving else {
                continue;
            };
            let moment = moving.step(now);
            if !moment.is_over && !is_still {
                track.property.set_parts(&mut new, moment.value);
                resizes |= track.property.affects() > Affects::Paint;
                continue;
            }
            track.moving = None;
            // The numbers can be rounded, but the value may not.
            if let Some(wanted) = &mut moves.wanted {
                track.property.copy(wanted, &mut new);
            }
        }
        let mut has_glided = false;
        if let Some(glide) = &mut moves.glide
            && let Some(moving) = &mut glide.moving
        {
            let moment = moving.step(now);
            if moment.is_over || is_still {
                glide.moving = None;
            }
            let by = match glide.moving {
                Some(_) => (moment.value[0], moment.value[1]),
                None => (0.0, 0.0),
            };
            has_glided = std::mem::replace(&mut glide.by, by) != by;
        }
        let still_moves = moves.any();
        moves.is_moving = still_moves;
        let is_gone = moves.is_leaving && !still_moves;
        self.motions.resizes |= resizes;
        if is_gone {
            self.finish(id);
            return false;
        }
        new.own.make_usable();
        if let Some(text) = &mut new.text {
            text.make_usable();
        }
        self.show(id, new);
        if has_glided {
            self.mark(id, Affects::Paint);
        }
        if !still_moves {
            self.settle(id);
        }
        still_moves
    }

    /// Lets the elements that glide start from where they were before the last layout.
    pub(crate) fn follow_places(&mut self) {
        let now = self.motions.now;
        let jumps = std::mem::take(&mut self.motions.jumps) || self.bindings.runtime.is_still();
        let mut gliders = std::mem::take(&mut self.motions.gliders);
        gliders.retain(|id| {
            let Some(element) = self.elements.get_mut(*id) else {
                return false;
            };
            let place = (element.place.x, element.place.y);
            let is_placed = element.is_placed();
            let Some(glide) = &mut element.moves_mut().glide else {
                return false;
            };
            let old = glide.place.replace(place).filter(|_| is_placed);
            if !is_placed {
                glide.place = None;
            }
            if jumps {
                (glide.by, glide.moving) = ((0.0, 0.0), None);
            } else if let Some(old) = old {
                let by = (old.0 - place.0, old.1 - place.1);
                if by.0.abs().max(by.1.abs()) >= SAME_EDGE as f32 {
                    let more = [by.0, by.1, 0.0, 0.0];
                    glide.by = (glide.by.0 + by.0, glide.by.1 + by.1);
                    let from = [glide.by.0, glide.by.1, 0.0, 0.0];
                    let new = Moving::new(glide.motion, from, [0.0; 4]).since(now);
                    let turn = |old: &Moving| old.turn(now, glide.motion, more, [0.0; 4]);
                    glide.moving = Some(glide.moving.as_ref().map_or(new, turn));
                    self.settle(*id);
                }
            }
            true
        });
        // Nothing was added meanwhile.
        self.motions.gliders = gliders;
    }

    /// Lets go of children that `parent` does not have any more. Each one was before the child with
    /// this number. Those that have a way to leave can still be seen for a while.
    pub(crate) fn let_go(&mut self, parent: ElementId, gone: Vec<(usize, ElementId)>) {
        for (at, id) in gone {
            let leaves = |element: &Element| {
                let mut tracks = element.moves().into_iter().flat_map(|moves| &moves.tracks);
                element.is_placed()
                    && tracks.any(|track| track.leave.is_some_and(|(_, m)| m != Motion::NONE))
            };
            let leaves = self.elements.get(id).is_some_and(leaves);
            if !leaves || self.bindings.runtime.is_still() {
                self.discard(vec![id]);
                continue;
            }
            let Some(id) = self.rename(id, parent) else {
                continue;
            };
            let mut ends = Vec::new();
            if let Some(element) = self.elements.get_mut(id) {
                let moves = element.moves_mut();
                moves.is_leaving = true;
                for track in &mut moves.tracks {
                    if let Some((to, motion)) = track.leave.take() {
                        track.motion = motion;
                        ends.push((track.property, to));
                    }
                }
            }
            let go = |wanted: &mut Styles| {
                for (property, to) in ends {
                    property.set_parts(wanted, to);
                }
            };
            let is_on_its_way = self.aim(id, go).is_ok()
                && self
                    .elements
                    .get(id)
                    .and_then(Element::moves)
                    .is_some_and(Moves::any);
            let Some(parent) = self.elements.get_mut(parent).filter(|_| is_on_its_way) else {
                self.discard(vec![id]);
                continue;
            };
            parent.moves_mut().leaving.push((at, id));
            self.note_leaver(id);
        }
    }

    fn note_leaver(&mut self, id: ElementId) {
        let elements = &self.elements;
        let leavers = &mut self.motions.leavers;
        leavers.retain(|id| elements.get(*id).is_some());
        leavers.push_back(id);
        if leavers.len() > MAX_LEAVING
            && let Some(first) = leavers.pop_front()
        {
            self.finish(first);
        }
    }

    /// Gives new handles to an element and everything inside of it, which nobody knows. So nothing of
    /// the application can reach them any more. Their bindings and functions end.
    fn rename(&mut self, id: ElementId, parent: ElementId) -> Option<ElementId> {
        let mut element = self.elements.remove(id)?;
        element.set_parent(parent);
        if let Some(extras) = &mut element.extras {
            extras.end();
        }
        let children = std::mem::take(&mut element.children);
        let mut leaving = Vec::new();
        let mut is_moving = false;
        if let Some(moves) = element.extras.as_mut().and_then(|e| e.moves.as_mut()) {
            leaving = std::mem::take(&mut moves.leaving);
            is_moving = moves.is_moving;
        }
        let Some(new) = self.elements.insert(element) else {
            self.discard(children);
            self.discard(leaving.into_iter().map(|(_, id)| id).collect());
            return None;
        };
        if is_moving {
            self.motions.moving.push(new);
        }
        let children = children.into_iter();
        let children = children
            .filter_map(|child| self.rename(child, new))
            .collect();
        for (_, id) in &mut leaving {
            *id = self.rename(*id, new).unwrap_or(ElementId::NONE);
        }
        leaving.retain(|(_, id)| *id != ElementId::NONE);
        for (_, id) in &leaving {
            self.note_leaver(*id);
        }
        if let Some(element) = self.elements.get_mut(new) {
            element.children = children;
            if !leaving.is_empty() {
                element.moves_mut().leaving = leaving;
            }
        }
        Some(new)
    }

    /// Drops an element that was removed before, and now has left.
    fn finish(&mut self, id: ElementId) {
        let Ok(Some(parent)) = self.parent(id) else {
            return;
        };
        if let Some(element) = self.elements.get_mut(parent) {
            element
                .moves_mut()
                .leaving
                .retain(|(_, other)| *other != id);
        }
        self.mark(parent, Affects::Paint);
        self.discard(vec![id]);
    }

    /// Drops everything that was removed before. Nobody lays it out again.
    pub(crate) fn finish_all(&mut self) {
        while let Some(id) = self.motions.leavers.pop_front() {
            self.finish(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Fonts, Runtime, View, Viewport};

    #[test]
    fn gliding_can_be_turned_off_and_on_again() {
        let viewport = Viewport::new(100, 100, 1.0).unwrap();
        let mut view = View::new(viewport, &Runtime::new());
        let tree = view.tree_mut();
        let card = tree.add(tree.root(), BoxStyle::default()).unwrap();
        let quick = Motion::spring(Duration::from_millis(100), 0.0);
        for _ in 0..10 {
            tree.animate_place(card, quick).unwrap();
            tree.animate_place(card, Motion::NONE).unwrap();
        }
        tree.animate_place(card, quick).unwrap();
        view.frame(Duration::ZERO, &mut Fonts::without_system());
        assert_eq!(view.tree().motions.gliders, [card]);
    }
}
