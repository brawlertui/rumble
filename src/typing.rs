//! Typing with an input method, as for Japanese. It sends whole words, and shows them while they
//! are still being chosen.
use crate::desktop::Client;
use gristle::Composing;
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, protocol::wl_seat::WlSeat};
use wayland_protocols::wp::text_input::zv3::client::{
    zwp_text_input_manager_v3::ZwpTextInputManagerV3,
    zwp_text_input_v3::{Event, ZwpTextInputV3},
};

/// Where the cursor is in its window, before scaling: left, top, width and height.
pub type Caret = (i32, i32, i32, i32);

/// What has arrived since the last time it was used. It only counts once `Done` says so.
#[derive(Default)]
struct Coming {
    composing: Composing,
    words: String,
}

#[derive(Default)]
pub struct Typing {
    manager: Option<ZwpTextInputManagerV3>,
    input: Option<ZwpTextInputV3>,
    /// Whether one of our windows has the keyboard.
    here: bool,
    /// Where the input method was last told the cursor is, while it is switched on.
    told: Option<Caret>,
    coming: Coming,
}

impl Typing {
    pub fn new(manager: Option<ZwpTextInputManagerV3>) -> Self {
        Self {
            manager,
            ..Self::default()
        }
    }

    pub fn listen(&mut self, q: &QueueHandle<Client>, seat: &WlSeat) {
        if let (Some(manager), None) = (&self.manager, &self.input) {
            self.input = Some(manager.get_text_input(seat, q, ()));
        }
    }

    pub fn stop(&mut self) {
        if let Some(input) = self.input.take() {
            input.destroy();
        }
        (self.here, self.told) = (false, None);
        self.coming = Coming::default();
    }

    /// Switch the input method on while there is a text box to type in, and off when there isn't.
    pub fn tell(&mut self, caret: Option<Caret>) {
        let Some(input) = self.input.as_ref().filter(|_| self.here) else {
            return;
        };
        if self.told == caret {
            return;
        }
        match caret {
            Some((x, y, wide, high)) => {
                if self.told.is_none() {
                    input.enable();
                }
                // Its list of choices opens beside this.
                input.set_cursor_rectangle(x, y, wide, high);
            }
            None => {
                input.disable();
                self.coming = Coming::default();
            }
        }
        input.commit();
        self.told = caret;
    }
}

impl Dispatch<ZwpTextInputV3, ()> for Client {
    fn event(
        app: &mut Self,
        input: &ZwpTextInputV3,
        event: Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if app.typing.input.as_ref().map(Proxy::id) != Some(input.id()) {
            return;
        }
        let typing = &mut app.typing;
        match event {
            Event::Enter { .. } => (typing.here, typing.told) = (true, None),
            Event::Leave { .. } => {
                (typing.here, typing.told) = (false, None);
                typing.coming = Coming::default();
                app.compose(Composing::default());
            }
            Event::PreeditString {
                text,
                cursor_begin,
                cursor_end,
            } => {
                let words = text.unwrap_or_default();
                // Below zero means there is no cursor to show, so it goes at the end.
                let at = |n: i32| usize::try_from(n).unwrap_or(words.len());
                let part = at(cursor_begin)..at(cursor_end);
                typing.coming.composing = Composing { words, part };
            }
            Event::CommitString { text } => typing.coming.words = text.unwrap_or_default(),
            Event::Done { .. } => {
                let Coming { composing, words } = std::mem::take(&mut typing.coming);
                // Anything sent just before the text box closed is too late.
                if typing.told.is_some() {
                    app.type_words(&words);
                    app.compose(composing);
                }
            }
            _ => {}
        }
    }
}
wayland_client::delegate_noop!(Client: ZwpTextInputManagerV3);
