//! From a tree to a list of commands.

use std::sync::Arc;
use std::time::Duration;

use crate::areas::Areas;
use crate::arena::{Arena, ElementId};
use crate::command::{BoxShape, ClipShape, Command, PixelRect, ShadowShape, Shape, TextShape};
use crate::dispatch::Dispatch;
use crate::exchange::Exchanging;
use crate::field::Part;
use crate::focus::FocusRing;
use crate::fonts::Fonts;
use crate::input::Request;
use crate::layout;
use crate::pixels::{self, ChildSpans, MAX_PIXELS, Margin, Span, Transform, Viewport};
use crate::state::Runtime;
use crate::tree::{Element, Tree};
use crate::{Color, Image, ImageError, ImageLoad, ImageStatus, Raster, Shadow};

type Waiting = std::sync::Weak<std::sync::OnceLock<Result<Raster, ImageError>>>;
type Load<'a> = dyn FnMut(&Image, (u32, u32)) -> ImageLoad + 'a;

/// How long [`View::show_changes`] colours an area, and with what.
const FLASH: (Duration, Color) = (Duration::from_millis(300), Color::rgba(255, 0, 160, 70));

/// Work done since the view was created. It does not vary between runs, so tests can rely on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Counters {
    /// How often layout had something to do.
    pub layouts: u64,
    /// How often the size or the content of an element was worked out. Earlier results that are
    /// used again do not count, but an element can need several sizes at once.
    pub placed: u64,
    /// How many frames had to be drawn.
    pub frames: u64,
    /// How often a text was turned into glyphs. A label that ends with an ellipsis needs it
    /// twice, and once more for the width of the ellipsis if its style is new.
    pub shaped: u64,
    /// How often a binding ran, including the first time. It belongs to the tree.
    pub bindings: u64,
    /// How often an element was marked because something about it changed. It belongs to the
    /// tree.
    pub marked: u64,
}

/// A picture to draw.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame<'a> {
    /// Width in physical pixels.
    pub width: u32,
    /// Height in physical pixels.
    pub height: u32,
    /// The part of the picture that is around the window, see [`View::set_room`].
    pub margin: Margin,
    /// The radius of the corners of the window, in logical pixels. It may be larger than the
    /// window allows.
    pub radius: f32,
    /// The time that was given to [`View::frame`].
    pub time: Duration,
    /// The whole picture, from back to front, over transparent pixels.
    pub commands: &'a [Command],
    /// What looks different from the frame before. Only commands whose bounds touch it are
    /// needed to bring a picture of that frame up to date. The first frame, and one of another
    /// size, changes everything.
    pub changed: &'a Areas,
}

impl Frame<'_> {
    /// Whether nothing behind the picture can shine through. It is only true if one opaque box
    /// covers everything, which is what the root of most windows is.
    pub fn is_opaque(&self) -> bool {
        // Everything else is drawn over the first command.
        let first = self.commands.first().filter(|c| c.transform.is_none());
        let Some(Shape::Box(first)) = first.map(|command| &command.shape) else {
            return false;
        };
        let picture = PixelRect::sized(self.width, self.height);
        let is_covered = first.rect.union(picture) == first.rect && first.radius == 0.0;
        let has_opaque_border = first.border == 0 || first.border_color.a == 255;
        is_covered && has_opaque_border && first.background.a == 255
    }
}

/// A tree of elements, shown at one size and scale.
#[derive(Debug)]
pub struct View {
    pub(crate) tree: Tree,
    /// Tells this view from others. See [`Tree::shown_by`].
    pub(crate) identity: Arc<()>,
    viewport: Viewport,
    /// The size and scale for which the elements were placed. The next frame can have others.
    pub(crate) placed_for: Viewport,
    /// Whether the shadow of the root is in the picture, and the room that it has there.
    has_room: bool,
    pub(crate) margin: Margin,
    commands: Vec<Command>,
    /// The commands of the last frame, and its size. The memory is used in turns.
    last_commands: Vec<Command>,
    /// The pictures in the last frame, and the number of that frame.
    images: Vec<ElementId>,
    collected: u64,
    /// Those of them that are not loaded yet.
    waiting: Vec<Waiting>,
    /// Those that had no room, with their size.
    refused: Vec<(ElementId, (u32, u32))>,
    last_size: Option<(u32, u32)>,
    changed: Areas,
    show_changes: bool,
    /// The coloured areas, and when each one ends.
    flashes: Vec<(PixelRect, Duration)>,
    pub(crate) dispatch: Dispatch,
    pub(crate) requests: Vec<Request>,
    pub(crate) exchanging: Exchanging,
    counters: Counters,
}

impl View {
    /// A view with nothing but the root. Its elements can use the state of `runtime`.
    pub fn new(viewport: Viewport, runtime: &Runtime) -> Self {
        Self {
            tree: Tree::new(runtime),
            identity: Arc::new(()),
            viewport,
            placed_for: viewport,
            has_room: false,
            margin: Margin::default(),
            commands: Vec::new(),
            last_commands: Vec::new(),
            last_size: None,
            images: Vec::new(),
            collected: 0,
            waiting: Vec::new(),
            refused: Vec::new(),
            changed: Areas::new(),
            show_changes: false,
            flashes: Vec::new(),
            dispatch: Dispatch::default(),
            requests: Vec::new(),
            exchanging: Exchanging::default(),
            counters: Counters::default(),
        }
    }

    /// The elements.
    pub fn tree(&self) -> &Tree {
        &self.tree
    }

    /// The elements, to change them.
    pub fn tree_mut(&mut self) -> &mut Tree {
        &mut self.tree
    }

    /// Takes all elements out, and starts with a root that has nothing in it. Drop the old ones
    /// while nothing is borrowed, because their functions can own anything.
    #[must_use]
    pub fn clear(&mut self) -> Tree {
        let mut new = Tree::new(&self.tree.bindings.runtime);
        new.bindings.runs = self.tree.bindings.runs;
        self.dispatch = Dispatch::default();
        self.requests.clear();
        self.commands.clear();
        self.last_size = None;
        self.images.clear();
        self.waiting.clear();
        self.refused.clear();
        std::mem::replace(&mut self.tree, new)
    }

    /// The current size and scale.
    pub fn viewport(&self) -> Viewport {
        self.viewport
    }

    /// Changes the size or the scale.
    pub fn set_viewport(&mut self, viewport: Viewport) {
        if viewport.scale() != self.viewport.scale() {
            self.tree.forget_layout();
        }
        if viewport != self.viewport {
            self.tree.place_all();
        }
        self.viewport = viewport;
    }

    /// Whether pictures have room for the shadow of the root around the window. They are larger
    /// than the window then, and [`Input`](crate::Input) counts from their corner.
    pub fn set_room(&mut self, has_room: bool) {
        // Everything has another place then, also if there is no shadow yet.
        self.tree.changed |= has_room != self.has_room;
        self.has_room = has_room;
    }

    /// The size in logical pixels that the content would like to have. If it is wider than
    /// `max_width`, texts wrap there. The root keeps a width and a height of its own.
    pub fn natural_size(&mut self, fonts: &mut Fonts, max_width: Option<u32>) -> (u32, u32) {
        self.tree.show_in(&self.identity, fonts);
        let scale = self.viewport.scale();
        let shaped = fonts.shaped;
        let max_width = max_width.map(|width| pixels::whole(width, scale) as f32);
        let (size, work) = layout::natural(&mut self.tree, fonts, scale, max_width);
        self.counters.placed += work.placed;
        self.counters.shaped += fonts.shaped - shaped;
        let enough = |length| pixels::enough(length, scale).min(MAX_PIXELS);
        (enough(size.width), enough(size.height))
    }

    /// Colours every area for a moment when it is drawn again. This shows what costs energy.
    ///
    /// Those areas are drawn once more when the colour ends, see [`View::next_frame`].
    pub fn show_changes(&mut self, show: bool) {
        self.show_changes = show;
        if !show {
            for (_, end) in &mut self.flashes {
                *end = Duration::ZERO;
            }
        }
    }

    /// Makes the next frame a complete one, for a backend that lost its picture.
    pub fn redraw(&mut self) {
        self.last_size = None;
        self.tree.changed = true;
    }

    /// When the next frame is due, if nothing else changes until then. `None` means never.
    ///
    /// While something moves, this is the time of the last frame, because the next one is due as soon
    /// as it can be seen.
    pub fn next_frame(&self) -> Option<Duration> {
        let moves = self.is_moving().then_some(self.tree.motions.now);
        let flashes = self.flashes.iter().map(|(_, end)| *end).min();
        let blink = self.tree.next_blink(self.tree.motions.now);
        [moves, flashes, blink].into_iter().flatten().min()
    }

    /// Whether something is on its way, so that the next frame can look different although nothing
    /// changes.
    pub fn is_moving(&self) -> bool {
        let scrolls = &self.tree.scrolls;
        self.tree.motions.any() || scrolls.is_moving || scrolls.waits
    }

    pub(crate) fn count_shaped(&mut self, texts: u64) {
        self.counters.shaped += texts;
    }

    /// Work done so far.
    pub fn counters(&self) -> Counters {
        Counters {
            bindings: self.tree.bindings.runs,
            marked: self.tree.marked,
            ..self.counters
        }
    }

    /// Gets ready for the frame at `now`: moves what is on its way, lays out, and finds out what is
    /// under the pointer now. If that is something else than before, this returns `true`, and also if a
    /// long list needs other rows. Then call [`Tree::update`] and this once more, so that everything
    /// follows.
    ///
    /// Something that moves away when the pointer is over it never settles. Give up at some time.
    pub fn arrange(&mut self, now: Duration, fonts: &mut Fonts) -> bool {
        self.tree.advance(now);
        self.lay_out(fonts);
        let has_moved = std::mem::take(&mut self.tree.has_moved);
        if has_moved {
            self.aim();
        }
        let is_other = has_moved && self.hover();
        // A long list can need other rows, and a scrollbar can follow.
        is_other || self.tree.scrolls.waits
    }

    fn lay_out(&mut self, fonts: &mut Fonts) {
        self.meet_tree();
        self.tree.settle_focus(&[]);
        self.tree.show_in(&self.identity, fonts);
        let shaped = fonts.shaped;
        let size = self.viewport.physical_size();
        self.tree.rescale_scrolls(self.viewport.scale());
        let work = layout::run(&mut self.tree, fonts, size, self.viewport.scale());
        if work.any {
            self.tree.follow_places();
        }
        // Before anything scrolls, because it can follow a cursor.
        for id in std::mem::take(&mut self.tree.lines) {
            let has_focus = self.tree.attention.focused == Some(id);
            if let Some(element) = self.tree.elements.get_mut(id) {
                element.place_text(fonts, self.viewport.scale(), has_focus);
            }
        }
        self.tree.settle_scrolls();
        self.tree.blink(self.tree.motions.now);
        self.placed_for = self.viewport;
        self.counters.layouts += u64::from(work.any);
        self.counters.placed += work.placed;
        self.counters.shaped += fonts.shaped - shaped;
        let root = self.tree.elements.at(self.tree.root().index());
        let style = &root.style;
        // One that fades in or out keeps its size.
        let is_visible = style.opacity > 0.0 || root.wanted().opacity > 0.0;
        let margin = match self.has_room && is_visible {
            true => Margin::of(&style.shadow),
            false => Margin::default(),
        };
        // If there is no memory for such a large picture, the shadow is cut off.
        let is_possible = self.viewport.with(margin).is_some();
        self.margin = if is_possible {
            margin
        } else {
            Margin::default()
        };
    }

    /// Returns what to draw now, or `None` if the last frame still looks the same.
    ///
    /// Bindings that wait run first. Call [`Tree::update`] before, if something is borrowed that
    /// their closures could need, and [`View::arrange`], if there is a pointer or something scrolls.
    ///
    /// `now` is the time since any fixed moment. The view never reads a clock itself.
    pub fn frame(&mut self, now: Duration, fonts: &mut Fonts) -> Option<Frame<'_>> {
        self.frame_with_images(now, fonts, |_, _| ImageLoad::default())
    }

    /// Like [frame](Self::frame), asking the backend for each visible picture
    /// at its final physical size. A load that completes after collection will
    /// be noticed on the next call, even when the tree has not changed.
    pub fn frame_with_images(
        &mut self,
        now: Duration,
        fonts: &mut Fonts,
        mut load: impl FnMut(&Image, (u32, u32)) -> ImageLoad,
    ) -> Option<Frame<'_>> {
        self.tree.update();
        self.tree.advance(now);
        self.lay_out(fonts);
        let picture = self.viewport.with(self.margin).unwrap_or(self.viewport);
        let radius = self.tree.elements.at(self.tree.root().index()).style.radius;
        let size = picture.physical_size();
        self.changed.clear();
        if !self.flashes.is_empty() {
            // Only what comes from the tree is compared.
            let is_flash = |command: &Command| command.element == ElementId::NONE;
            self.commands.retain(|command| !is_flash(command));
        }
        // Another window can have made room meanwhile.
        self.ask_again(&mut load);
        if std::mem::take(&mut self.tree.changed)
            || self
                .waiting
                .iter()
                .any(|w| w.upgrade().is_some_and(|l| l.get().is_some()))
        {
            self.collect(size, &mut load);
        }
        if self.show_changes || !self.flashes.is_empty() {
            self.flash(now, PixelRect::sized(size.0, size.1));
        }
        fonts.release();
        // Something changed, but it may be outside of the picture or invisible.
        if self.changed.is_empty() {
            return None;
        }
        self.counters.frames += 1;
        Some(Frame {
            width: size.0,
            height: size.1,
            margin: self.margin,
            radius,
            time: now,
            commands: &self.commands,
            changed: &self.changed,
        })
    }

    /// Makes the commands, and finds out where they differ from the last ones.
    fn collect(&mut self, size: (u32, u32), load: &mut Load<'_>) {
        self.waiting.clear();
        self.refused.clear();
        self.collected += 1;
        let before = std::mem::take(&mut self.images);
        std::mem::swap(&mut self.commands, &mut self.last_commands);
        self.commands.clear();
        if self.last_size != Some(size) {
            self.last_size = Some(size);
            self.last_commands.clear();
            self.changed = Areas::whole(size.0, size.1);
        }
        let root = self.tree.root();
        let ring = self.tree.ringed().zip(self.tree.focus_ring);
        let cursor = self.tree.field_in_use().map(|(id, _)| id);
        let cursor = cursor.filter(|id| self.tree.shows_cursor(*id) && !self.tree.blink.is_off);
        let cursor = self.tree.landing().or(cursor);
        let mut collector = Collector {
            load,
            images: &mut self.images,
            collected: self.collected,
            waiting: &mut self.waiting,
            refused: &mut self.refused,
            elements: &mut self.tree.elements,
            scale: self.viewport.scale(),
            resizes: self.tree.motions.resizes,
            transform: None,
            ring,
            cursor,
            commands: &mut self.commands,
            changes: Changes {
                last: &self.last_commands,
                next: 0,
                areas: &mut self.changed,
            },
        };
        let window = self.viewport.physical_size();
        let start = self.margin.start(self.viewport.scale());
        let x = Span::root(window.0).moved(start.0);
        let y = Span::root(window.1).moved(start.1);
        let picture = PixelRect::sized(size.0, size.1);
        collector.visit(root, x, y, picture);
        collector.changes.skip_to(self.last_commands.len());
        // They hold pictures too.
        self.last_commands.clear();
        // Only now, because those that stay must not lose their place to new ones.
        for id in before {
            let element = self.tree.elements.get_mut(id);
            let picture = element.and_then(Element::picture_mut);
            if let Some(picture) = picture.filter(|picture| picture.seen != self.collected) {
                picture.release();
            }
        }
        self.ask_again(load);
    }

    /// Asks again for the pictures that had no room.
    fn ask_again(&mut self, load: &mut Load<'_>) {
        let (elements, waiting) = (&mut self.tree.elements, &mut self.waiting);
        self.refused.retain(|&(id, size)| {
            let Some(picture) = elements.get_mut(id).and_then(Element::picture_mut) else {
                return false;
            };
            let new = load(&picture.image, size);
            if let Some(Err(ImageError::NoRoom)) = new.get() {
                return true;
            }
            waiting.push(Arc::downgrade(&new));
            picture.status = ImageStatus::Loading;
            picture.load = Some(new);
            false
        });
    }
}

impl View {
    /// Colours what changed, and ends the colours that were shown long enough.
    fn flash(&mut self, now: Duration, picture: PixelRect) {
        let new: Vec<_> = match self.show_changes {
            true => self.changed.as_slice().to_vec(),
            false => Vec::new(),
        };
        self.flashes.retain(|(area, end)| {
            let stays = *end > now && !new.contains(area);
            if !stays {
                self.changed.add(area.intersect(picture));
            }
            stays
        });
        let (length, background) = FLASH;
        let end = now.saturating_add(length);
        self.flashes.extend(new.into_iter().map(|area| (area, end)));
        self.commands.extend(self.flashes.iter().map(|(area, _)| {
            let shape = BoxShape {
                rect: *area,
                radius: 0.0,
                background,
                border: 0,
                border_color: Color::TRANSPARENT,
            };
            Command::new(Shape::Box(shape), area.intersect(picture))
        }));
    }
}

impl Element {
    fn picture_mut(&mut self) -> Option<&mut crate::image::Picture> {
        self.extras.as_mut()?.picture.as_deref_mut()
    }
}

struct Collector<'a> {
    load: &'a mut Load<'a>,
    images: &'a mut Vec<ElementId>,
    collected: u64,
    waiting: &'a mut Vec<Waiting>,
    refused: &'a mut Vec<(ElementId, (u32, u32))>,
    elements: &'a mut Arena<Element>,
    scale: f64,
    /// Whether some size is on its way. Pictures wait for the last one then.
    resizes: bool,
    /// Where everything goes that is added now.
    transform: Option<Arc<Transform>>,
    /// The element that the keyboard is used on.
    ring: Option<(ElementId, FocusRing)>,
    /// The field whose cursor can be seen now.
    cursor: Option<ElementId>,
    commands: &'a mut Vec<Command>,
    changes: Changes<'a>,
}

/// Compares new commands with those of the last picture, one after the other.
///
/// A new command stays if it equals one of the old ones, and if no command after that one stayed
/// already. So those that stay are in the same order in both pictures. The bounds of all others,
/// old and new, are where the pictures can differ. An element whose place in the order goes
/// far back can take the ones between along, which draws more than needed but never less.
struct Changes<'a> {
    last: &'a [Command],
    /// The first old command that is not settled yet.
    next: usize,
    areas: &'a mut Areas,
}

/// The start of a group of commands.
struct Start {
    /// Its place in the new list.
    at: usize,
    /// The place of the end of the same group in the old list, if the group itself is the same.
    old_end: Option<usize>,
}

impl Changes<'_> {
    /// Settles the old commands before a place in the list. They are gone.
    fn skip_to(&mut self, end: usize) {
        for gone in self.last.get(self.next..end).unwrap_or_default() {
            self.areas.add(gone.bounds);
        }
        self.next = self.next.max(end);
    }

    /// Finds an equal command among the old ones of an element, which began around `hint`.
    fn keep(&mut self, new: &Command, hint: usize) -> Option<&Command> {
        let is_group = matches!(
            new.shape,
            Shape::Fade(_) | Shape::Clip(_) | Shape::Outline(..)
        );
        let is_same = |at: &usize| {
            let old = &self.last[*at];
            // What is inside of a group is compared on its own.
            let is_there = old.transform == new.transform;
            is_there && (is_group || old.bounds == new.bounds) && old.shape == new.shape
        };
        let is_ours = |at: &usize| {
            self.last
                .get(*at)
                .is_some_and(|old| old.element == new.element)
        };
        // Most of the time nothing changed since the last one that stayed.
        let expected = Some(self.next).filter(|at| is_ours(at) && is_same(at));
        let at = expected.or_else(|| {
            let old = (hint.max(self.next)..).take_while(is_ours);
            old.into_iter().find(is_same)
        })?;
        self.skip_to(at);
        self.next = at + 1;
        self.last.get(at)
    }
}

impl Collector<'_> {
    /// Adds an element and everything inside of it, as far as it shows in `visible`. Returns
    /// what they cover. Both are areas of the picture, whatever transform there is. The tree limits
    /// how deep this goes.
    fn visit(&mut self, id: ElementId, x: Span, y: Span, visible: PixelRect) -> PixelRect {
        let element = self.elements.at(id.index());
        if !element.is_transformed() {
            return self.visit_box(id, x, y, visible);
        }
        // Nothing of it is left.
        if element.style.scale == 0.0 {
            return PixelRect::EMPTY;
        }
        let outer = self.transform.clone();
        self.transform = self.transform_of(id, PixelRect::between(x, y));
        let covered = self.visit_box(id, x, y, visible);
        self.transform = outer;
        covered
    }

    /// Where an element with this box goes, together with what is inside of it.
    fn transform_of(&self, id: ElementId, rect: PixelRect) -> Option<Arc<Transform>> {
        let own = self.elements.at(id.index()).transform(pixels::middle(rect));
        match (own, &self.transform) {
            (Some(own), Some(outer)) => Some(Arc::new(own.then(**outer))),
            (Some(own), None) => Some(Arc::new(own)),
            (None, outer) => outer.clone(),
        }
    }

    /// The pixels of the picture that an area can touch.
    fn cover(&self, area: PixelRect) -> PixelRect {
        let transform = self.transform.as_deref();
        transform.map_or(area, |transform| transform.cover(area))
    }

    fn visit_box(&mut self, id: ElementId, x: Span, y: Span, visible: PixelRect) -> PixelRect {
        let next = self.commands.len();
        let element = self.elements.at_mut(id.index());
        let hint = std::mem::replace(&mut element.drawn, next as u32) as usize;
        let style = element.style;
        if style.opacity == 0.0 {
            return PixelRect::EMPTY;
        }
        let fade = (style.opacity < 1.0).then(|| self.start(id, hint, Shape::Fade(style.opacity)));
        let border = pixels::border(style.border, self.scale);
        let radius = pixels::scaled(style.radius, self.scale);
        let shape = BoxShape {
            rect: PixelRect::between(x, y),
            radius,
            background: style.background,
            border,
            border_color: style.border_color,
        };
        let mut covered = PixelRect::EMPTY;
        if style.shadow.color.a > 0 && !shape.rect.is_empty() {
            let (shadow, bounds) = self.shadow_of(&shape, &style.shadow);
            let bounds = self.cover(bounds).intersect(visible);
            // Around most windows there is no room for it.
            let is_hidden = shape.radius == 0.0
                && self.transform.is_none()
                && bounds.union(shape.rect) == shape.rect;
            if !is_hidden {
                covered = self.push(id, hint, Shape::Shadow(shadow), bounds);
            }
        }
        if shape.is_visible() {
            let bounds = self.cover(shape.rect).intersect(visible);
            covered = covered.union(self.push(id, hint, Shape::Box(shape), bounds));
        }
        let (inner_x, inner_y) = (x.inside(border), y.inside(border));
        let mut visible = visible;
        let mut clip = None;
        let element = self.elements.at(id.index());
        let extras = element.extras.as_deref();
        let is_image = extras.is_some_and(|e| e.picture.is_some());
        let is_field = element.writing().is_some();
        let mut outline = None;
        if element.clips() || is_image {
            if let Some(corners) = extras.and_then(|e| e.outline.clone()) {
                outline = Some(self.start(id, hint, Shape::Outline(shape.rect, corners)));
            }
            let mut shape = ClipShape {
                rect: PixelRect::between(inner_x, inner_y),
                radius: (radius - border as f32).max(0.0),
            };
            if is_field {
                let sides = [style.padding.left, style.padding.right];
                let [left, right] = sides.map(|side| pixels::scaled(side, self.scale));
                (shape.rect.left, shape.rect.right) = inner_x.padded(left, right);
                shape.radius = (shape.radius - left.min(right)).max(0.0);
            }
            visible = visible.intersect(self.cover(shape.rect));
            clip = Some(self.start(id, hint, Shape::Clip(shape)));
        }
        let mut content = PixelRect::EMPTY;
        if !visible.is_empty() {
            content = self.visit_content(id, hint, (x, y), (inner_x, inner_y), visible);
        }
        if let Some(clip) = clip {
            self.end(id, clip, Shape::ClipEnd, content);
        }
        if let Some(outline) = outline {
            self.end(id, outline, Shape::ClipEnd, content);
        }
        covered = covered.union(content);
        if let Some(fade) = fade {
            self.end(id, fade, Shape::FadeEnd, covered);
        }
        covered
    }

    /// The shadow of a box, and what it covers.
    fn shadow_of(&self, shape: &BoxShape, style: &Shadow) -> (ShadowShape, PixelRect) {
        let (offset, deviation, reach) = pixels::shadow(style, self.scale);
        // The edges of round corners are blended with what is below. Under an opaque box that
        // has to be the shadow, or a light line shows between them.
        let has_opaque_edge = match shape.border {
            0 => shape.background.a == 255,
            _ => shape.border_color.a == 255,
        };
        let inwards = i32::from(has_opaque_edge && shape.radius > 0.0);
        let shadow = ShadowShape {
            rect: shape.rect,
            radius: shape.radius,
            offset,
            deviation,
            color: style.color,
            hole: shape.rect.grown(-inwards),
            hole_radius: (shape.radius - inwards as f32).max(0.0),
        };
        let bounds = shape.rect.moved(offset).grown(reach).union(shape.rect);
        (shadow, bounds)
    }

    /// Adds the text and the children of an element.
    fn visit_content(
        &mut self,
        id: ElementId,
        hint: usize,
        (x, y): (Span, Span),
        (inner_x, inner_y): (Span, Span),
        visible: PixelRect,
    ) -> PixelRect {
        let mut covered = PixelRect::EMPTY;
        let element = self.elements.at(id.index());
        let mut over = None;
        if element.writing().is_some() {
            let (behind, front) = self.marks_of(id, inner_x, inner_y);
            covered = self.push_boxes(id, hint, &behind, visible);
            over = Some(front);
        }
        let mut number = 0;
        while let Some(text) = self.text_of(id, number, (inner_x, inner_y)) {
            number += 1;
            if !text.glyphs.runs.is_empty() && text.color.a > 0 {
                let bounds = self.cover(text.bounds()).intersect(visible);
                covered = covered.union(self.push(id, hint, Shape::Text(text), bounds));
            }
        }
        if let Some(over) = over {
            covered = covered.union(self.push_boxes(id, hint, &over, visible));
        }
        if let Some(picture) = self.elements.at_mut(id.index()).picture_mut() {
            let rect = PixelRect::between(inner_x, inner_y);
            let size = (
                (rect.right - rect.left) as u32,
                (rect.bottom - rect.top) as u32,
            );
            let load = match &picture.load {
                // Every size on the way would be loaded, and nobody would see it for long.
                Some(old) if self.resizes => old.clone(),
                // The old one stays until this one is there, or its work would be lost.
                _ => (self.load)(&picture.image, size),
            };
            let raster = match load.get() {
                Some(Ok(data)) => {
                    picture.status = ImageStatus::Ready;
                    picture.shown = Some(data.clone());
                    picture.shown.clone()
                }
                Some(Err(error)) => {
                    if *error == ImageError::NoRoom {
                        self.refused.push((id, size));
                    }
                    picture.status = ImageStatus::Failed(*error);
                    picture.shown = None;
                    None
                }
                None => {
                    self.waiting.push(Arc::downgrade(&load));
                    picture.status = ImageStatus::Loading;
                    picture.shown.clone()
                }
            };
            self.images.push(id);
            picture.seen = self.collected;
            picture.load = Some(load);
            let tint = raster.as_ref().and(picture.image.tint);
            // It has another size for a moment, until the new one is there.
            let place = |raster: &Raster| pixels::centred(raster.size(), rect);
            let rect = raster.as_ref().map_or(rect, place);
            covered = self.push(id, hint, Shape::Image { rect, raster, tint }, visible);
        }
        let element = self.elements.at(id.index());
        let has_leaving = !element.leaving().is_empty();
        let mut children = ChildSpans::new((x, y), (inner_x, inner_y)).scrolled(element.scrolled());
        let mut ring = None;
        let mut index = 0;
        while let Some(child) = self.elements.at(id.index()).children.get(index).copied() {
            if has_leaving {
                let leaving = self.visit_leaving(id, index..index + 1, &children, visible);
                covered = covered.union(leaving);
            }
            let element = self.elements.at(child.index());
            let radius = element.style.radius;
            let place = children.next(element.place);
            let (child_x, child_y) = pixels::shifted(place, element.shift(self.scale));
            covered = covered.union(self.visit(child, child_x, child_y, visible));
            if let Some((_, style)) = self.ring.filter(|(ringed, _)| *ringed == child) {
                let rect = PixelRect::between(child_x, child_y);
                let transform = self.transform_of(child, rect);
                let outer = std::mem::replace(&mut self.transform, transform);
                if !self.cover(rect).intersect(visible).is_empty() {
                    let shape = self.ring_around(rect, radius, style, visible);
                    ring = Some((shape, self.transform.clone()));
                }
                self.transform = outer;
            }
            index += 1;
        }
        if has_leaving {
            let leaving = self.visit_leaving(id, index..usize::MAX, &children, visible);
            covered = covered.union(leaving);
        }
        // Over the neighbours, which can be close.
        if let Some((ring, transform)) = ring {
            let outer = std::mem::replace(&mut self.transform, transform);
            let bounds = self.cover(ring.rect).intersect(visible);
            covered = covered.union(self.push(id, hint, Shape::Box(ring), bounds));
            self.transform = outer;
        }
        covered
    }

    /// The text of an element. In a field with many lines, each line is a text of its own.
    fn text_of(&self, id: ElementId, number: usize, (x, y): (Span, Span)) -> Option<TextShape> {
        let element = self.elements.at(id.index());
        let label = element.label.as_deref()?;
        let writing = element.writing();
        // An empty field shows something else.
        let placeholder = writing.and_then(|writing| writing.placed_placeholder());
        let shown = placeholder.filter(|_| label.text.is_empty());
        let label = shown.unwrap_or(label);
        let (glyphs, shift) = label.glyphs()?;
        let lines = writing.filter(|writing| shown.is_none() && writing.has_lines());
        let (glyphs, top) = match lines {
            Some(writing) => {
                let line = writing.ready_line(number)?;
                (&line.glyphs, line.top)
            }
            None if number == 0 => (glyphs, 0.0),
            None => return None,
        };
        let padding = |side| pixels::scaled(side, self.scale);
        Some(TextShape {
            left: x.text(padding(element.style.padding.left) + shift.0),
            top: y.text(padding(element.style.padding.top) + shift.1 + top),
            color: label.style.color,
            glyphs: Arc::clone(glyphs),
        })
    }

    /// What is behind the text of a field, and what is over it.
    fn marks_of(&self, id: ElementId, x: Span, y: Span) -> (Vec<BoxShape>, Vec<BoxShape>) {
        let element = self.elements.at(id.index());
        let (Some(writing), Some(label)) = (element.writing(), &element.label) else {
            return (Vec::new(), Vec::new());
        };
        let padding = |side| pixels::scaled(side, self.scale);
        let shift = label.glyphs().map_or(0.0, |(_, shift)| shift.0);
        let (before, after) = (element.style.padding.left, element.style.padding.right);
        let left = x.text(padding(before) + shift);
        let (_, end) = x.padded(padding(before), padding(after));
        let above = padding(element.style.padding.top);
        let thin = pixels::border(1.0, self.scale);
        // A mark for the whole height, or only for the lowest part of it.
        let mark = |part: &Part, least: i32, line: Option<i32>, background: Color| {
            let (left, right) = pixels::mark(left, part.x, least, end);
            let (top, bottom) = (y.text(above + part.y.0), y.text(above + part.y.1));
            let top = line.map_or(top, |line| bottom - line);
            BoxShape {
                rect: PixelRect {
                    left,
                    top,
                    right,
                    bottom,
                },
                radius: 0.0,
                background,
                border: 0,
                border_color: Color::TRANSPARENT,
            }
        };
        let (marks, color) = (writing.marks(), label.style.color);
        let selected = marks.selected.iter();
        let behind = selected.map(|part| mark(part, 0, None, writing.options.selection_color));
        let line = |part: &Part| mark(part, 0, Some(thin), color);
        let mut front: Vec<_> = marks.composed.iter().map(line).collect();
        if let Some(at) = marks.cursor.filter(|_| self.cursor == Some(id)) {
            front.push(mark(&at, thin, None, color));
        }
        (behind.collect(), front)
    }

    fn push_boxes(
        &mut self,
        id: ElementId,
        hint: usize,
        boxes: &[BoxShape],
        visible: PixelRect,
    ) -> PixelRect {
        let mut covered = PixelRect::EMPTY;
        for shape in boxes.iter().filter(|shape| shape.is_visible()) {
            let bounds = self.cover(shape.rect).intersect(visible);
            covered = covered.union(self.push(id, hint, Shape::Box(*shape), bounds));
        }
        covered
    }

    /// Adds the children that were removed and can still be seen, and that were before the children
    /// with these numbers.
    fn visit_leaving(
        &mut self,
        id: ElementId,
        before: std::ops::Range<usize>,
        siblings: &ChildSpans,
        visible: PixelRect,
    ) -> PixelRect {
        let mut covered = PixelRect::EMPTY;
        let mut next = 0;
        while let Some((at, child)) = self.elements.at(id.index()).leaving().get(next).copied() {
            next += 1;
            if !before.contains(&at) {
                continue;
            }
            let element = self.elements.at(child.index());
            let place = siblings.alone(element.place);
            let (x, y) = pixels::shifted(place, element.shift(self.scale));
            covered = covered.union(self.visit(child, x, y, visible));
        }
        covered
    }

    /// The line around an element with the focus. Where there is no room, it moves inwards, so that
    /// it always has four sides.
    fn ring_around(
        &self,
        rect: PixelRect,
        radius: f32,
        style: FocusRing,
        visible: PixelRect,
    ) -> BoxShape {
        let width = pixels::border(style.width, self.scale);
        let by = width + pixels::border(style.gap, self.scale);
        let radius = match radius > 0.0 {
            true => pixels::scaled(radius, self.scale) + by as f32,
            false => 0.0,
        };
        let around = rect.grown(by);
        BoxShape {
            rect: match self.transform {
                Some(_) => around,
                None => around.intersect(visible),
            },
            radius,
            background: Color::TRANSPARENT,
            border: width,
            border_color: style.color,
        }
    }

    /// Adds a command, unless no pixel of it can be seen.
    fn push(
        &mut self,
        element: ElementId,
        hint: usize,
        shape: Shape,
        bounds: PixelRect,
    ) -> PixelRect {
        if bounds.is_empty() {
            return PixelRect::EMPTY;
        }
        let command = Command {
            shape,
            bounds,
            transform: self.transform.clone(),
            element,
            end: 0,
        };
        if self.changes.keep(&command, hint).is_none() {
            self.changes.areas.add(bounds);
        }
        self.commands.push(command);
        bounds
    }

    fn start(&mut self, element: ElementId, hint: usize, shape: Shape) -> Start {
        let command = Command {
            shape,
            bounds: PixelRect::EMPTY,
            transform: self.transform.clone(),
            element,
            end: 0,
        };
        let old_end = self.changes.keep(&command, hint).map(|old| old.end);
        self.commands.push(command);
        Start {
            at: self.commands.len() - 1,
            old_end,
        }
    }

    /// Ends a group whose content covers `bounds`.
    fn end(&mut self, element: ElementId, start: Start, shape: Shape, bounds: PixelRect) {
        let end = self.commands.len();
        if end == start.at + 1 {
            // There is nothing inside.
            self.commands.pop();
            return;
        }
        match start.old_end {
            Some(old) => {
                self.changes.skip_to(old);
                // This can go back. What came into the group from behind it then counts as gone,
                // so its place is drawn again.
                self.changes.next = old + 1;
            }
            None => self.changes.areas.add(bounds),
        }
        let first = &mut self.commands[start.at];
        (first.bounds, first.end) = (bounds, end);
        self.commands.push(Command {
            shape,
            bounds,
            transform: None,
            element,
            end: 0,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BoxStyle, Color, Direction, Insets, Length, MAX_DEPTH, MAX_LENGTH};

    const RED: Color = Color::rgb(255, 0, 0);

    fn view(width: u32, height: u32, scale: f64) -> View {
        View::new(
            Viewport::new(width, height, scale).unwrap(),
            &Runtime::new(),
        )
    }

    fn rects(view: &mut View) -> Vec<(i32, i32, i32, i32)> {
        let mut fonts = Fonts::without_system();
        let commands = view.frame(Duration::ZERO, &mut fonts).unwrap().commands;
        let rects = commands.iter().filter_map(|command| match command.shape {
            Shape::Box(shape) => Some(shape.rect),
            _ => None,
        });
        rects.map(|r| (r.left, r.top, r.right, r.bottom)).collect()
    }

    fn fixed(width: f32, height: f32) -> BoxStyle {
        BoxStyle {
            width: Length::Px(width),
            height: Length::Px(height),
            background: RED,
            ..BoxStyle::default()
        }
    }

    #[test]
    fn padding_gap_and_border_take_their_space() {
        let mut view = view(100, 50, 1.6);
        let tree = view.tree_mut();
        let row = BoxStyle {
            padding: Insets::all(5.0),
            gap: 10.0,
            border: 1.0,
            border_color: RED,
            ..BoxStyle::default()
        };
        tree.set_style(tree.root(), row).unwrap();
        for _ in 0..2 {
            let child = BoxStyle {
                height: Length::Auto,
                ..fixed(20.0, 0.0)
            };
            tree.add(tree.root(), child).unwrap();
        }
        // A border of 1 pixel, 8 of padding, 32 for a child and 16 between them.
        let expected = [(0, 0, 160, 80), (9, 9, 41, 71), (57, 9, 89, 71)];
        assert_eq!(rects(&mut view), expected);
    }

    #[test]
    fn a_frame_knows_whether_something_shines_through() {
        let opaque = BoxStyle {
            background: RED,
            border: 2.0,
            border_color: RED,
            ..BoxStyle::default()
        };
        let see_through = Color::rgba(255, 0, 0, 254);
        let is_opaque = |style| {
            let mut view = view(20, 10, 1.6);
            let tree = view.tree_mut();
            tree.set_style(tree.root(), style).unwrap();
            // What is above does not matter.
            tree.add(
                tree.root(),
                BoxStyle {
                    background: see_through,
                    ..fixed(5.0, 5.0)
                },
            )
            .unwrap();
            let mut fonts = Fonts::without_system();
            view.frame(Duration::ZERO, &mut fonts).unwrap().is_opaque()
        };
        assert!(is_opaque(opaque));
        for style in [
            BoxStyle {
                background: see_through,
                ..opaque
            },
            BoxStyle {
                border_color: see_through,
                ..opaque
            },
            BoxStyle {
                radius: 3.0,
                ..opaque
            },
            BoxStyle {
                opacity: 0.9,
                ..opaque
            },
            BoxStyle::default(),
        ] {
            assert!(!is_opaque(style), "{style:?}");
        }
    }

    #[test]
    fn free_space_goes_to_those_who_grow() {
        let mut view = view(100, 10, 1.0);
        let tree = view.tree_mut();
        for grow in [1.0, 3.0] {
            let child = BoxStyle {
                grow,
                background: RED,
                ..BoxStyle::default()
            };
            tree.add(tree.root(), child).unwrap();
        }
        assert_eq!(rects(&mut view), [(0, 0, 25, 10), (25, 0, 100, 10)]);
    }

    #[test]
    fn only_those_who_shrink_give_way() {
        let mut view = view(100, 10, 1.0);
        let tree = view.tree_mut();
        for shrink in [0.0, 1.0, 1.0] {
            let child = BoxStyle {
                shrink,
                ..fixed(60.0, 10.0)
            };
            tree.add(tree.root(), child).unwrap();
        }
        let expected = [(0, 0, 60, 10), (60, 0, 80, 10), (80, 0, 100, 10)];
        assert_eq!(rects(&mut view), expected);
    }

    #[test]
    fn only_visible_changes_make_a_frame() {
        let mut fonts = Fonts::without_system();
        let mut view = view(100, 100, 1.0);
        let tree = view.tree_mut();
        let root = tree.root();
        let column = BoxStyle {
            direction: Direction::Column,
            ..BoxStyle::default()
        };
        tree.set_style(root, column).unwrap();
        let tall = BoxStyle {
            // Not smaller than its content, so what follows is outside.
            height: Length::Auto,
            ..fixed(10.0, 0.0)
        };
        let shown = tree.add(root, tall).unwrap();
        tree.add(shown, fixed(10.0, 200.0)).unwrap();
        let outside = tree.add(root, fixed(10.0, 10.0)).unwrap();
        assert!(view.frame(Duration::ZERO, &mut fonts).is_some());
        let before = view.counters();
        let expected = Counters {
            layouts: 1,
            placed: before.placed,
            frames: 1,
            // One new style and three new elements.
            marked: 4,
            ..Counters::default()
        };
        assert_eq!(before, expected);

        // Nothing at all, the same value again, and a name.
        assert_eq!(view.frame(Duration::from_secs(1), &mut fonts), None);
        let tree = view.tree_mut();
        tree.set_style(shown, tall).unwrap();
        tree.set_name(shown, Some("Shown")).unwrap();
        assert_eq!(view.frame(Duration::from_secs(2), &mut fonts), None);
        assert_eq!(view.counters(), before);
        // An element that cannot be seen.
        let green = BoxStyle {
            background: Color::rgb(0, 255, 0),
            ..fixed(10.0, 10.0)
        };
        view.tree_mut().set_style(outside, green).unwrap();
        assert_eq!(view.frame(Duration::from_secs(3), &mut fonts), None);
        assert_eq!(
            view.counters(),
            Counters {
                marked: 5,
                ..before
            }
        );

        // A colour that can be seen needs a frame, but no layout.
        let green = BoxStyle {
            background: Color::rgb(0, 255, 0),
            ..tall
        };
        view.tree_mut().set_style(shown, green).unwrap();
        let frame = view.frame(Duration::from_secs(4), &mut fonts).unwrap();
        assert_eq!(frame.time, Duration::from_secs(4));
        assert_eq!(
            view.counters(),
            Counters {
                frames: 2,
                marked: 6,
                ..before
            }
        );
    }

    #[test]
    fn a_new_size_or_scale_makes_a_frame() {
        let mut fonts = Fonts::without_system();
        let mut view = view(100, 100, 1.0);
        assert!(view.frame(Duration::ZERO, &mut fonts).is_some());
        for (width, scale) in [(120, 1.0), (120, 1.25)] {
            view.set_viewport(Viewport::new(width, 100, scale).unwrap());
            assert!(view.frame(Duration::ZERO, &mut fonts).is_some());
            assert!(view.frame(Duration::ZERO, &mut fonts).is_none());
        }
        assert_eq!(
            view.counters(),
            Counters {
                layouts: 3,
                placed: 3,
                frames: 3,
                ..Counters::default()
            }
        );
    }

    #[test]
    fn the_deepest_tree_fits_on_a_small_stack() {
        // Tests run on threads with 2 MiB, and in debug builds, which need the most.
        let mut view = view(500, 500, 1.6);
        let tree = view.tree_mut();
        let mut parent = tree.root();
        for level in 1..MAX_DEPTH {
            let style = BoxStyle {
                direction: [Direction::Row, Direction::Column][level % 2],
                padding: Insets::all(1.0),
                background: RED,
                ..BoxStyle::default()
            };
            parent = tree.add(parent, style).unwrap();
        }
        assert_eq!(rects(&mut view).len(), MAX_DEPTH - 1);
    }

    #[test]
    fn the_largest_lengths_do_no_harm() {
        let mut fonts = Fonts::without_system();
        let mut view = view(100, 100, 160.0);
        let tree = view.tree_mut();
        let huge = BoxStyle {
            grow: MAX_LENGTH,
            padding: Insets::all(MAX_LENGTH),
            gap: MAX_LENGTH,
            border: MAX_LENGTH,
            border_color: RED,
            radius: MAX_LENGTH,
            ..fixed(MAX_LENGTH, MAX_LENGTH)
        };
        let mut parent = tree.root();
        for _ in 0..40 {
            parent = tree.add(parent, huge).unwrap();
            tree.add(parent, huge).unwrap();
        }
        assert!(view.frame(Duration::ZERO, &mut fonts).is_some());
    }
}
