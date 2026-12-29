//! Input methods, for languages with more characters than keys. Pickers for emoji and keyboards on
//! the screen use the same way.
//!
//! Both sides talk at the same time. So the compositor says with everything how many of our
//! messages it had read, and what it says about an earlier field is ignored.

use smithay_client_toolkit::dispatch2::Dispatch2;
use wadi_ui_core::{Composition, Input, TextInput};
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, QueueHandle};
use wayland_protocols::wp::text_input::zv3::client::zwp_text_input_manager_v3::ZwpTextInputManagerV3;
use wayland_protocols::wp::text_input::zv3::client::zwp_text_input_v3::{
    self, ChangeCause, ContentHint, ContentPurpose, ZwpTextInputV3,
};

use crate::connection::State;
use crate::{Event, SurfaceId};

/// The input method of a seat.
pub(crate) struct Method {
    wl: ZwpTextInputV3,
    /// The surface that it can write into.
    on: Option<SurfaceId>,
    /// The field as the compositor knows it. Without one, the input method is off.
    known: Option<TextInput>,
    /// The number of our messages, and what it was when this field came.
    messages: u32,
    since: u32,
    /// The compositor will say more about something that it did not know yet.
    is_behind: bool,
    /// What it says until it is done.
    next: Composition,
    /// The field shows something that is not finished.
    is_composing: bool,
}

impl Drop for Method {
    fn drop(&mut self) {
        self.wl.destroy();
    }
}

/// Marks our objects.
pub(crate) struct Writes;

impl Method {
    pub(crate) fn new(
        all: &ZwpTextInputManagerV3,
        queue: &QueueHandle<State>,
        seat: &WlSeat,
    ) -> Self {
        Self {
            wl: all.get_text_input(seat, queue, Writes),
            on: None,
            known: None,
            messages: 0,
            since: 0,
            is_behind: false,
            next: Composition::default(),
            is_composing: false,
        }
    }

    /// Says which field somebody can write into now, if this surface is the one.
    pub(crate) fn tell(&mut self, on: SurfaceId, input: Option<&TextInput>) {
        if self.on != Some(on) {
            return;
        }
        let is_same = |a: &TextInput, b: &TextInput| {
            (a.field, a.session, a.is_password) == (b.field, b.session, b.is_password)
        };
        let is_known = |a: &TextInput, b: &TextInput| {
            is_same(a, b) && a.surrounding == b.surrounding && a.cursor == b.cursor
        };
        let (stays, has_news) = match (&self.known, input) {
            (Some(known), Some(input)) => (is_same(known, input), !is_known(known, input)),
            (known, input) => (false, known.is_some() || input.is_some()),
        };
        // It would mix up what it did with something older. The next time is soon.
        let waits = stays && self.is_behind && input.is_some_and(|input| input.by_method);
        if !has_news || waits {
            return;
        }
        if !stays {
            self.turn_off();
        }
        let Some(input) = input else {
            return;
        };
        if !stays {
            self.wl.enable();
            let (hint, purpose) = match input.is_password {
                true => (
                    ContentHint::HiddenText | ContentHint::SensitiveData,
                    ContentPurpose::Password,
                ),
                false => (ContentHint::None, ContentPurpose::Normal),
            };
            self.wl.set_content_type(hint, purpose);
        }
        if let Some((text, cursor, anchor)) = &input.surrounding {
            // A message ends at a zero.
            let text = text.replace('\0', " ");
            let place = |at: usize| i32::try_from(at).unwrap_or(0);
            self.wl
                .set_surrounding_text(text, place(*cursor), place(*anchor));
            if !input.by_method {
                self.wl.set_text_change_cause(ChangeCause::Other);
            }
        }
        let area = input.cursor;
        self.wl.set_cursor_rectangle(
            area.x.floor() as i32,
            area.y.floor() as i32,
            area.width.ceil().max(1.0) as i32,
            area.height.ceil().max(1.0) as i32,
        );
        self.send();
        if !stays {
            self.since = self.messages;
        }
        self.known = Some(input.clone());
    }

    fn turn_off(&mut self) {
        if self.known.take().is_some() {
            self.wl.disable();
            self.send();
        }
        self.next = Composition::default();
        self.is_behind = false;
        self.is_composing = false;
    }

    fn send(&mut self) {
        self.wl.commit();
        self.messages = self.messages.wrapping_add(1);
    }

    /// The compositor is done with something. Returns what the field has to do.
    fn finish(&mut self, read: u32) -> Option<Input> {
        let what = std::mem::take(&mut self.next);
        if self.known.is_none() || read < self.since {
            return None;
        }
        self.is_behind = read != self.messages;
        let was_composing = self.is_composing;
        self.is_composing = !what.text.is_empty();
        let is_nothing = what == Composition::default() && !was_composing;
        (!is_nothing).then_some(Input::Compose(what))
    }

    fn leave(&mut self) -> Option<Event> {
        let was_composing = self.is_composing;
        // Some compositors only remember that it is off if we say it.
        self.turn_off();
        let on = self.on.take()?;
        was_composing.then(|| Event::Input(on, Input::Compose(Composition::default())))
    }

    /// The surface is about to go.
    pub(crate) fn forget(&mut self, surface: SurfaceId) {
        if self.on == Some(surface) {
            self.leave();
        }
    }
}

impl Dispatch2<ZwpTextInputV3, State> for Writes {
    fn event(
        &self,
        state: &mut State,
        wl: &ZwpTextInputV3,
        event: zwp_text_input_v3::Event,
        _: &Connection,
        _: &QueueHandle<State>,
    ) {
        let id = |surface: &WlSurface| state.id(surface);
        let entered = match &event {
            zwp_text_input_v3::Event::Enter { surface } => id(surface),
            _ => None,
        };
        let Some(method) = state.seats.methods().find(|method| method.wl == *wl) else {
            return;
        };
        let size = |bytes: u32| usize::try_from(bytes).unwrap_or(usize::MAX);
        let event = match event {
            zwp_text_input_v3::Event::Enter { .. } => {
                let left = method.leave();
                method.on = entered;
                left
            }
            zwp_text_input_v3::Event::Leave { .. } => method.leave(),
            zwp_text_input_v3::Event::PreeditString {
                text,
                cursor_begin,
                cursor_end,
            } => {
                method.next.text = text.unwrap_or_default();
                // Both are -1 if it has no cursor.
                let place = |at: i32| usize::try_from(at).ok();
                method.next.cursor = place(cursor_begin).zip(place(cursor_end));
                None
            }
            zwp_text_input_v3::Event::CommitString { text } => {
                method.next.enter = text.unwrap_or_default();
                None
            }
            zwp_text_input_v3::Event::DeleteSurroundingText {
                before_length,
                after_length,
            } => {
                method.next.delete = (size(before_length), size(after_length));
                None
            }
            zwp_text_input_v3::Event::Done { serial } => {
                let on = method.on;
                let input = method.finish(serial);
                on.zip(input).map(|(on, input)| Event::Input(on, input))
            }
            _ => None,
        };
        state.events.extend(event);
    }
}
