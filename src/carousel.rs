//! Pictures to choose from, over the whole screen: the chosen one large, with its neighbours
//! beside it. Typing searches.
use crate::{Area, Canvas, Painter, Pen, Size, paint::mix, pictures::Pictures};
use gristle::{Color, Input, Theme};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use s::{
    compositor::{CompositorHandler, CompositorState},
    output::{OutputHandler, OutputState},
    registry::{ProvidesRegistryState, RegistryState},
    seat::{
        Capability, SeatHandler, SeatState,
        keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers, RepeatInfo},
        pointer::{
            PointerEvent, PointerEventKind, PointerHandler, cursor_shape::CursorShapeManager,
        },
    },
    shell::{WaylandSurface, wlr_layer::*},
    shm::{Shm, ShmHandler, slot::SlotPool},
};
use smithay_client_toolkit as s;
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};
use wayland_client::{
    Connection, Dispatch, QueueHandle,
    globals::registry_queue_init,
    protocol::{
        wl_keyboard::WlKeyboard,
        wl_output::{Transform, WlOutput},
        wl_pointer::WlPointer,
        wl_seat::WlSeat,
        wl_shm::Format,
        wl_surface::WlSurface,
    },
};
use wayland_protocols::wp::{
    cursor_shape::v1::client::wp_cursor_shape_device_v1::Shape,
    fractional_scale::v1::client::{
        wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
        wp_fractional_scale_v1::{Event as ScaleEvent, WpFractionalScaleV1},
    },
    viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
};

type Q = QueueHandle<Client>;

/// How much of the desktop is hidden behind it.
const SOLID: f32 = 0.95;
/// Between one picture and the next.
const GAP: f32 = 24.;
/// How tall the words under the picture are: the name, the note and the colours.
const WORDS: f32 = 48. + 24. + 40.;
/// The search, above the picture.
const SEARCH: f32 = 40.;

/// One thing to choose.
#[derive(Clone, Debug, Default)]
pub struct Choice {
    pub name: String,
    /// A few small words under its name.
    pub note: String,
    pub picture: Option<PathBuf>,
    /// If it is a theme, the screen turns to its colours, with a small terminal to show them.
    pub theme: Option<Theme>,
    /// Shown as a row of squares.
    pub colours: Vec<Color>,
}

/// What to do after a key or a click.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Then {
    Nothing,
    Draw,
    Close,
    Choose(usize),
}

struct Carousel {
    choices: Vec<Choice>,
    /// Those that match the search, as places in `choices`.
    shown: Vec<usize>,
    /// Which of `shown` is in the middle.
    at: usize,
    typed: String,
}

impl Carousel {
    fn new(choices: Vec<Choice>, chosen: usize) -> Self {
        Self {
            shown: (0..choices.len()).collect(),
            at: chosen.min(choices.len().saturating_sub(1)),
            choices,
            typed: String::new(),
        }
    }

    fn chosen(&self) -> Option<usize> {
        self.shown.get(self.at).copied()
    }

    /// Move along, going round at the ends.
    fn turn(&mut self, by: isize) -> Then {
        let count = self.shown.len();
        if count < 2 {
            return Then::Nothing;
        }
        self.at = (self.at as isize + by).rem_euclid(count as isize) as usize;
        Then::Draw
    }

    fn search(&mut self, change: impl FnOnce(&mut String)) -> Then {
        let before = self.chosen();
        change(&mut self.typed);
        let plain = |words: &str| -> String {
            let words = words.to_lowercase();
            words.chars().filter(|c| c.is_alphanumeric()).collect()
        };
        let asked = plain(&self.typed);
        let named: Vec<String> = self.choices.iter().map(|c| plain(&c.name)).collect();
        self.shown = (0..named.len())
            .filter(|i| named[*i].contains(&asked))
            .collect();
        // One that starts with it is a better match than one that only holds it.
        let first = self
            .shown
            .iter()
            .position(|i| named[*i].starts_with(&asked));
        let same = self.shown.iter().position(|i| Some(*i) == before);
        self.at = if asked.is_empty() { same } else { first }.unwrap_or(0);
        Then::Draw
    }

    fn key(&mut self, input: Input) -> Then {
        match input {
            Input::Left | Input::Up | Input::Back => self.turn(-1),
            Input::Right | Input::Down | Input::Next => self.turn(1),
            Input::Enter => self.chosen().map_or(Then::Nothing, Then::Choose),
            Input::Erase if !self.typed.is_empty() => self.search(|t| {
                t.pop();
            }),
            Input::Char(c) if c != ' ' || !self.typed.is_empty() => self.search(|t| t.push(c)),
            _ => Then::Nothing,
        }
    }

    /// Esc clears a search first, and then closes.
    fn escape(&mut self) -> Then {
        if self.typed.is_empty() {
            Then::Close
        } else {
            self.search(String::clear)
        }
    }

    fn click(&mut self, room: (f32, f32), x: f32, y: f32) -> Then {
        let hit = self
            .cards(room)
            .into_iter()
            .find(|(_, area)| area.contains(x, y));
        match hit {
            Some((0, _)) => self.key(Input::Enter),
            Some((by, _)) => self.turn(by),
            None => Then::Close,
        }
    }

    /// Where the pictures go, counted from the middle one, which is first.
    fn cards(&self, (wide, high): (f32, f32)) -> Vec<(isize, Area)> {
        let count = self.shown.len();
        if count == 0 {
            return Vec::new();
        }
        // As large as fits, with room for a good part of one at each side.
        let spare = (high - WORDS - SEARCH - GAP * 4.).max(90.);
        let large = (wide * 0.56).min(spare * 16. / 9.).round();
        let tall = (large * 9. / 16.).round();
        let top = ((high - WORDS - SEARCH - GAP - tall) / 2. + SEARCH).round();
        let middle = Area::new(((wide - large) / 2.).round(), top, large, tall);
        let mut cards = vec![(0, middle)];
        let (small, short) = ((large * 0.45).round(), (tall * 0.45).round());
        let y = (top + (tall - short) / 2.).round();
        // Never the same one twice, so few choices leave space at the sides.
        let others = count as isize - 1;
        for by in 1..=(others + 1) / 2 {
            let far = by as f32 * (small + GAP);
            let right = Area::new(middle.right() + far - small, y, small, short);
            if right.x >= wide {
                break;
            }
            cards.push((by, right));
            if by <= others / 2 {
                cards.push((-by, Area::new(middle.x - far, y, small, short)));
            }
        }
        cards
    }

    fn at(&self, by: isize) -> &Choice {
        let at = (self.at as isize + by).rem_euclid(self.shown.len() as isize);
        &self.choices[self.shown[at as usize]]
    }

    fn draw(
        &self,
        painter: &mut Painter,
        pictures: &mut Pictures,
        theme: Theme,
        room: (f32, f32),
        scale: f32,
        to: &mut Canvas,
    ) {
        let theme = self
            .chosen()
            .and_then(|i| self.choices[i].theme)
            .unwrap_or(theme);
        to.fill(theme.window, SOLID);
        let cards = self.cards(room);
        let mut pen = Pen {
            theme,
            painter,
            to,
            scale,
        };
        let real = |area: &Area| {
            let [left, top, right, foot] =
                [area.x, area.y, area.right(), area.foot()].map(|n| (n * scale).round() as i32);
            (left, top, ((right - left) as u32, (foot - top) as u32))
        };
        if let Some((_, middle)) = cards.first() {
            // The ones in sight, and then the next few each way.
            let count = self.shown.len() as isize;
            let near = (0..count.min(13)).map(|n| if n % 2 == 0 { -n / 2 } else { n / 2 + 1 });
            let files = near.filter_map(|by| self.at(by).picture.as_deref());
            pictures.want(files, real(middle).2);
        }
        let shade = mix(theme.window, theme.window, 0.);
        for (by, area) in &cards {
            let choice = self.at(*by);
            let own = choice.theme.unwrap_or(theme);
            let (x, y, size) = real(area);
            let live = *by == 0;
            if live {
                let edge = Area::new(area.x - 2., area.y - 2., area.wide + 4., area.high + 4.);
                pen.block(edge, theme.accent);
            }
            pen.card(*area, own.window);
            let waiting = choice
                .picture
                .as_deref()
                .is_some_and(|f| pictures.waiting(f));
            if let Some(file) = choice.picture.as_deref() {
                if let Some(picture) = pictures.get(file, size) {
                    let dim = if live { 0. } else { 0.45 };
                    pen.to.picture(x, y, picture, shade, dim);
                } else if live && !waiting {
                    let words = "This picture can't be shown";
                    pen.middle(
                        area.x,
                        area.y,
                        area.wide,
                        area.high,
                        words,
                        Size::Small,
                        own.quiet,
                    );
                }
            }
            if let (true, Some(own)) = (live, choice.theme) {
                pen.sample(*area, own, &choice.colours);
            }
        }
        self.words(&mut pen, room, cards.first().map(|(_, area)| *area));
    }

    fn words(&self, pen: &mut Pen, (wide, high): (f32, f32), middle: Option<Area>) {
        let t = pen.theme;
        let Some(middle) = middle else {
            let y = (high / 2. - 36.).round();
            pen.middle(
                0.,
                y,
                wide,
                40.,
                &format!("Nothing called “{}”", self.typed),
                Size::Normal,
                t.text,
            );
            pen.middle(
                0.,
                y + 32.,
                wide,
                24.,
                "Esc clears it",
                Size::Small,
                t.quiet,
            );
            return;
        };
        if !self.typed.is_empty() {
            pen.middle(
                0.,
                middle.y - SEARCH - 4.,
                wide,
                32.,
                &format!("{}▏", self.typed),
                Size::Normal,
                t.accent,
            );
        }
        let choice = self.at(0);
        let y = middle.foot() + GAP;
        pen.middle(0., y, wide, 48., &choice.name, Size::Large, t.text);
        let place = format!("{} of {}", self.at + 1, self.shown.len());
        let note = match choice.note.as_str() {
            "" => place,
            note => format!("{note}  ·  {place}"),
        };
        pen.middle(0., y + 48., wide, 24., &note, Size::Small, t.quiet);
        let count = choice.colours.len() as f32;
        let mut x = ((wide - count * 22. + 6.) / 2.).round();
        for colour in &choice.colours {
            pen.block(Area::new(x, y + 84., 16., 16.), *colour);
            x += 22.;
        }
    }
}

impl Canvas<'_> {
    fn fill(&mut self, colour: Color, solid: f32) {
        let [r, g, b] = mix(colour, colour, 0.);
        let [r, g, b, a] = [r, g, b, 255].map(|n| (f32::from(n) * solid).round() as u8);
        for dot in self.bytes.as_chunks_mut::<4>().0 {
            dot.copy_from_slice(&[b, g, r, a]);
        }
    }
}

impl Pen<'_, '_> {
    /// A block that can start off the left of the screen.
    fn card(&mut self, area: Area, colour: Color) {
        let x = area.x.max(0.);
        let wide = area.right() - x;
        if wide > 0. {
            self.block(Area::new(x, area.y, wide, area.high), colour);
        }
    }

    /// Words in the middle of a space.
    #[allow(clippy::too_many_arguments)]
    fn middle(
        &mut self,
        x: f32,
        y: f32,
        wide: f32,
        high: f32,
        words: &str,
        size: Size,
        ink: Color,
    ) {
        let spare = (wide - self.wide(words, size)) / 2.;
        self.words((x + spare).round(), y, high, words, size, ink);
    }

    /// A small terminal in a theme's own colours.
    fn sample(&mut self, card: Area, t: Theme, colours: &[Color]) {
        let (wide, high) = (300f32.min(card.wide * 0.6), 128f32);
        if card.high < high + 40. || wide < 180. {
            return;
        }
        let a = Area::new(
            card.right() - wide - 20.,
            card.foot() - high - 20.,
            wide,
            high,
        );
        self.block(
            Area::new(a.x - 1., a.y - 1., a.wide + 2., a.high + 2.),
            t.accent,
        );
        self.block(a, t.window);
        let colour = |n: usize| colours.get(n).copied().unwrap_or(t.text);
        let left = a.x + 14.;
        let mut y = a.y + 10.;
        let lines: [&[(&str, Color)]; 5] = [
            &[("~ ", t.accent), ("ls", t.text)],
            &[("Documents  Music  ", colour(4)), ("notes.md", t.text)],
            &[("~ ", t.accent), ("git status", t.text)],
            &[
                ("  new  ", colour(2)),
                ("changed  ", colour(1)),
                ("gone", colour(0)),
            ],
            &[("~ ", t.accent), ("▏", t.text)],
        ];
        for line in lines {
            let mut x = left;
            for (words, ink) in line {
                x += self.words(x, y, 21., words, Size::Small, *ink);
            }
            y += 21.6;
        }
    }
}

struct Client {
    globals: RegistryState,
    outputs: OutputState,
    seats: SeatState,
    shm: Shm,
    pool: SlotPool,
    cursors: Option<CursorShapeManager>,
    pointer: Option<WlPointer>,
    keyboard: Option<WlKeyboard>,
    layer: LayerSurface,
    exact: Option<(WpFractionalScaleV1, WpViewport)>,
    size: (u32, u32),
    scale: f32,
    stale: bool,
    /// How far a wheel or touchpad has gone towards the next one.
    turned: f32,
    /// A key being held down, and when it next counts as pressed again.
    again: Option<(u32, Input, Instant)>,
    repeat: Option<(Duration, Duration)>,
    /// Finished, with what was chosen.
    end: Option<Option<usize>>,
    view: Carousel,
    pictures: Pictures,
    painter: Painter,
    theme: Theme,
}

/// Fill the screen with these, starting at `chosen`, until one is picked or it is closed.
///
/// `kept` is a folder for small copies of the pictures, so that they show at once next time.
pub fn carousel(
    theme: Theme,
    painter: Painter,
    choices: Vec<Choice>,
    chosen: usize,
    kept: Option<PathBuf>,
) -> Result<Option<usize>, Box<dyn std::error::Error>> {
    let conn = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<Client>(&conn)?;
    let q = queue.handle();
    let shm = Shm::bind(&globals, &q)?;
    let surface = CompositorState::bind(&globals, &q)?.create_surface(&q);
    let exact = globals
        .bind::<WpFractionalScaleManagerV1, _, _>(&q, 1..=1, ())
        .ok()
        .zip(globals.bind::<WpViewporter, _, _>(&q, 1..=1, ()).ok())
        .map(|(scales, views)| {
            (
                scales.get_fractional_scale(&surface, &q, ()),
                views.get_viewport(&surface, &q, ()),
            )
        });
    // With no screen named, it opens on the one in use.
    let layer = LayerShell::bind(&globals, &q)?.create_layer_surface(
        &q,
        surface,
        Layer::Overlay,
        Some("rumble-carousel"),
        None,
    );
    layer.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
    layer.set_exclusive_zone(-1);
    layer.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
    layer.commit();
    let mut client = Client {
        globals: RegistryState::new(&globals),
        outputs: OutputState::new(&globals, &q),
        seats: SeatState::new(&globals, &q),
        pool: SlotPool::new(65536, &shm)?,
        shm,
        cursors: CursorShapeManager::bind(&globals, &q).ok(),
        pointer: None,
        keyboard: None,
        layer,
        exact,
        size: (0, 0),
        scale: 1.,
        stale: true,
        turned: 0.,
        again: None,
        repeat: None,
        end: None,
        view: Carousel::new(choices, chosen),
        pictures: Pictures::new(kept)?,
        painter,
        theme,
    };
    loop {
        queue.dispatch_pending(&mut client)?;
        client.press_again();
        client.stale |= client.pictures.collect();
        if let Some(end) = client.end {
            return Ok(end);
        }
        client.draw()?;
        queue.flush()?;
        let Some(read) = queue.prepare_read() else {
            continue;
        };
        let wait = client.again.map(|(_, _, next)| {
            let wait = next.saturating_duration_since(Instant::now());
            Timespec {
                tv_sec: wait.as_secs() as i64,
                tv_nsec: wait.subsec_nanos().into(),
            }
        });
        let mut both = [
            PollFd::new(&conn, PollFlags::IN),
            PollFd::new(&client.pictures.bell, PollFlags::IN),
        ];
        match poll(&mut both, wait.as_ref()) {
            Err(rustix::io::Errno::INTR) => continue,
            other => other?,
        };
        if !both[0].revents().is_empty() {
            match read.read() {
                Err(wayland_client::backend::WaylandError::Io(e))
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted
                    ) => {}
                other => {
                    other?;
                }
            }
        }
    }
}

impl Client {
    fn then(&mut self, then: Then) {
        match then {
            Then::Nothing => {}
            Then::Draw => self.stale = true,
            Then::Close => self.end = Some(None),
            Then::Choose(one) => self.end = Some(Some(one)),
        }
    }

    fn press_again(&mut self) {
        let Some((key, input, next)) = self.again else {
            return;
        };
        let now = Instant::now();
        if now >= next {
            // Counted from now, so a slow moment is never followed by a burst.
            self.again = self.repeat.map(|(_, between)| (key, input, now + between));
            let then = self.view.key(input);
            self.then(then);
        }
    }

    fn draw(&mut self) -> Result<(), Box<dyn std::error::Error>> {
        if self.size.0 == 0 || self.size.1 == 0 || !std::mem::take(&mut self.stale) {
            return Ok(());
        }
        let real = |n: u32| (n as f32 * self.scale).round() as u32;
        let (width, height) = (real(self.size.0), real(self.size.1));
        let (buffer, bytes) = self.pool.create_buffer(
            width as i32,
            height as i32,
            width as i32 * 4,
            Format::Argb8888,
        )?;
        let mut to = Canvas {
            bytes,
            width,
            height,
        };
        let room = (self.size.0 as f32, self.size.1 as f32);
        self.view.draw(
            &mut self.painter,
            &mut self.pictures,
            self.theme,
            room,
            self.scale,
            &mut to,
        );
        let surface = self.layer.wl_surface();
        if let Some((_, view)) = &self.exact {
            view.set_destination(self.size.0 as i32, self.size.1 as i32);
        } else {
            surface.set_buffer_scale(self.scale as i32);
        }
        surface.damage_buffer(0, 0, width as i32, height as i32);
        buffer.attach_to(surface)?;
        self.layer.commit();
        Ok(())
    }

    fn rescale(&mut self, scale: f32) {
        self.stale |= self.scale != scale;
        self.scale = scale;
    }
}

impl LayerShellHandler for Client {
    fn closed(&mut self, _: &Connection, _: &Q, _: &LayerSurface) {
        // Its screen has gone, or the desktop shut it.
        self.end = Some(None);
    }
    fn configure(
        &mut self,
        _: &Connection,
        _: &Q,
        _: &LayerSurface,
        e: LayerSurfaceConfigure,
        _: u32,
    ) {
        self.size = e.new_size;
        self.stale = true;
    }
}

impl PointerHandler for Client {
    fn pointer_frame(&mut self, _: &Connection, q: &Q, pointer: &WlPointer, all: &[PointerEvent]) {
        for e in all {
            let (x, y) = (e.position.0 as f32, e.position.1 as f32);
            let room = (self.size.0 as f32, self.size.1 as f32);
            let then = match e.kind {
                PointerEventKind::Enter { serial } => {
                    if let Some(cursors) = &self.cursors {
                        let device = cursors.get_shape_device(pointer, q);
                        device.set_shape(serial, Shape::Default);
                        device.destroy();
                    }
                    Then::Nothing
                }
                PointerEventKind::Press { button: 0x110, .. } => self.view.click(room, x, y),
                PointerEventKind::Axis {
                    vertical,
                    horizontal,
                    ..
                } => {
                    self.turned += match vertical.discrete + horizontal.discrete {
                        0 => (vertical.absolute + horizontal.absolute) as f32 / 60.,
                        clicks => clicks as f32,
                    };
                    let whole = self.turned.trunc();
                    self.turned -= whole;
                    if whole == 0. {
                        Then::Nothing
                    } else {
                        self.view.turn(whole as isize)
                    }
                }
                _ => Then::Nothing,
            };
            self.then(then);
        }
    }
}

impl KeyboardHandler for Client {
    fn press_key(&mut self, _: &Connection, _: &Q, _: &WlKeyboard, _: u32, key: KeyEvent) {
        self.again = None;
        let input = match key.keysym {
            Keysym::Escape => {
                let then = self.view.escape();
                return self.then(then);
            }
            Keysym::Up => Input::Up,
            Keysym::Down => Input::Down,
            Keysym::Left => Input::Left,
            Keysym::Right => Input::Right,
            Keysym::Tab => Input::Next,
            Keysym::ISO_Left_Tab => Input::Back,
            Keysym::Return | Keysym::KP_Enter => Input::Enter,
            Keysym::BackSpace => Input::Erase,
            Keysym::space => Input::Char(' '),
            _ => {
                let words = key.utf8.as_deref().unwrap_or_default();
                match words.chars().find(|c| !c.is_control()) {
                    Some(c) => Input::Char(c),
                    None => return,
                }
            }
        };
        if input != Input::Enter
            && let Some((delay, _)) = self.repeat
        {
            self.again = Some((key.raw_code, input, Instant::now() + delay));
        }
        let then = self.view.key(input);
        self.then(then);
    }
    fn release_key(&mut self, _: &Connection, _: &Q, _: &WlKeyboard, _: u32, key: KeyEvent) {
        if self.again.is_some_and(|(held, ..)| held == key.raw_code) {
            self.again = None;
        }
    }
    fn update_repeat_info(&mut self, _: &Connection, _: &Q, _: &WlKeyboard, info: RepeatInfo) {
        self.repeat = match info {
            RepeatInfo::Repeat { rate, delay } => Some((
                Duration::from_millis(delay.into()),
                Duration::from_secs(1) / rate.get(),
            )),
            RepeatInfo::Disable => None,
        };
    }
    fn enter(
        &mut self,
        _: &Connection,
        _: &Q,
        _: &WlKeyboard,
        _: &WlSurface,
        _: u32,
        _: &[u32],
        _: &[Keysym],
    ) {
    }
    fn leave(&mut self, _: &Connection, _: &Q, _: &WlKeyboard, _: &WlSurface, _: u32) {
        self.again = None;
    }
    fn update_modifiers(
        &mut self,
        _: &Connection,
        _: &Q,
        _: &WlKeyboard,
        _: u32,
        _: Modifiers,
        _: u32,
    ) {
    }
}

impl SeatHandler for Client {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seats
    }
    fn new_seat(&mut self, _: &Connection, _: &Q, _: WlSeat) {}
    fn remove_seat(&mut self, _: &Connection, _: &Q, _: WlSeat) {}
    fn new_capability(&mut self, _: &Connection, q: &Q, seat: WlSeat, cap: Capability) {
        match cap {
            Capability::Keyboard => self.keyboard = self.seats.get_keyboard(q, &seat, None).ok(),
            Capability::Pointer => self.pointer = self.seats.get_pointer(q, &seat).ok(),
            _ => {}
        }
    }
    fn remove_capability(&mut self, _: &Connection, _: &Q, _: WlSeat, cap: Capability) {
        match cap {
            Capability::Keyboard => drop(self.keyboard.take().map(|k| k.release())),
            Capability::Pointer => drop(self.pointer.take().map(|p| p.release())),
            _ => {}
        }
    }
}

impl CompositorHandler for Client {
    fn scale_factor_changed(&mut self, _: &Connection, _: &Q, _: &WlSurface, n: i32) {
        if self.exact.is_none() {
            self.rescale(n as f32);
        }
    }
    fn transform_changed(&mut self, _: &Connection, _: &Q, _: &WlSurface, _: Transform) {}
    fn surface_enter(&mut self, _: &Connection, _: &Q, _: &WlSurface, _: &WlOutput) {}
    fn surface_leave(&mut self, _: &Connection, _: &Q, _: &WlSurface, _: &WlOutput) {}
    fn frame(&mut self, _: &Connection, _: &Q, _: &WlSurface, _: u32) {}
}

impl OutputHandler for Client {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }
    fn new_output(&mut self, _: &Connection, _: &Q, _: WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &Q, _: WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &Q, _: WlOutput) {}
}

impl Dispatch<WpFractionalScaleV1, ()> for Client {
    fn event(
        app: &mut Self,
        _: &WpFractionalScaleV1,
        e: ScaleEvent,
        _: &(),
        _: &Connection,
        _: &Q,
    ) {
        if let ScaleEvent::PreferredScale { scale } = e {
            app.rescale(scale as f32 / 120.);
        }
    }
}
wayland_client::delegate_noop!(Client: WpFractionalScaleManagerV1);
wayland_client::delegate_noop!(Client: WpViewporter);
wayland_client::delegate_noop!(Client: WpViewport);

impl ShmHandler for Client {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}
impl ProvidesRegistryState for Client {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.globals
    }
    s::registry_handlers![OutputState, SeatState];
}
s::delegate_shm!(Client);
s::delegate_pointer!(Client);
s::delegate_keyboard!(Client);
s::delegate_seat!(Client);
s::delegate_compositor!(Client);
s::delegate_output!(Client);
s::delegate_layer!(Client);
s::delegate_registry!(Client);

#[cfg(test)]
mod tests {
    use super::*;

    const ROOM: (f32, f32) = (1920., 1080.);

    fn some(names: &[&str]) -> Carousel {
        let choice = |name: &&str| Choice {
            name: name.to_string(),
            ..Choice::default()
        };
        Carousel::new(names.iter().map(choice).collect(), 0)
    }

    #[test]
    fn it_goes_round_and_picks_the_middle_one() {
        let mut c = some(&["a", "b", "c"]);
        assert_eq!(c.key(Input::Left), Then::Draw);
        assert_eq!(c.key(Input::Enter), Then::Choose(2));
        c.key(Input::Right);
        assert_eq!(c.key(Input::Enter), Then::Choose(0));
        assert_eq!(some(&["a"]).key(Input::Right), Then::Nothing);
        let mut none = some(&[]);
        assert_eq!(none.key(Input::Enter), Then::Nothing);
        assert_eq!(none.key(Input::Right), Then::Nothing);
    }

    #[test]
    fn typing_searches_and_esc_clears_it_first() {
        let mut c = some(&["Matte Black", "Rosé Pine", "Catppuccin Latte", "Lupine"]);
        for letter in "pine".chars() {
            c.key(Input::Char(letter));
        }
        assert_eq!(c.shown, [1, 3]);
        assert_eq!(c.escape(), Then::Draw);
        assert_eq!(
            (c.shown.len(), c.chosen()),
            (4, Some(1)),
            "it stays where it was"
        );
        // A name that starts with it comes before one that only holds it.
        for letter in "la".chars() {
            c.key(Input::Char(letter));
        }
        assert_eq!(c.shown, [0, 2]);
        c.key(Input::Char('t'));
        assert_eq!(c.key(Input::Enter), Then::Choose(2));
        for letter in "zz".chars() {
            c.key(Input::Char(letter));
        }
        assert_eq!(c.key(Input::Enter), Then::Nothing);
        c.key(Input::Erase);
        c.key(Input::Erase);
        assert_eq!(c.shown, [2]);
        c.escape();
        assert_eq!(c.escape(), Then::Close);
        // Spaces in the name needn't be typed, and one alone isn't a search.
        assert_eq!(c.key(Input::Char(' ')), Then::Nothing);
    }

    #[test]
    fn clicks_land_on_what_is_there() {
        for count in 1..9 {
            let names: Vec<String> = (0..count).map(|n| n.to_string()).collect();
            let names: Vec<&str> = names.iter().map(String::as_str).collect();
            let mut seen = Vec::new();
            for (by, area) in some(&names).cards(ROOM) {
                let mut c = some(&names);
                let (x, y) = (area.x + area.wide / 2., area.y + area.high / 2.);
                let place = by.rem_euclid(count) as usize;
                let then = c.click(ROOM, x, y);
                assert_eq!(then, if by == 0 { Then::Choose(0) } else { Then::Draw });
                assert_eq!(c.chosen(), Some(place));
                assert!(!seen.contains(&place), "{place} is there twice of {count}");
                seen.push(place);
            }
        }
        assert_eq!(some(&["a"]).click(ROOM, 5., 5.), Then::Close);
    }

    #[test]
    fn everything_fits_on_any_screen() {
        let c = some(&["a", "b", "c", "d", "e", "f"]);
        for room in [
            (1280., 720.),
            (1536., 864.),
            (1920., 1080.),
            (3440., 1440.),
            (1080., 1920.),
        ] {
            let (_, middle) = c.cards(room)[0];
            assert!(middle.y >= SEARCH, "{room:?}: {middle:?}");
            assert!(
                middle.foot() + GAP + WORDS <= room.1,
                "{room:?}: {middle:?}"
            );
            assert!(middle.x > 0.);
        }
    }

    /// Draw it with no desktop, at a few scales, to be sure that nothing is off the edge.
    #[test]
    fn it_draws_at_any_scale() {
        let mut painter = Painter::new("JetBrains Mono", 14., &[]);
        let mut pictures = Pictures::new(None).unwrap();
        for scale in [1., 1.25, 1.5, 2.] {
            for typed in ["", "a", "zz"] {
                let mut c = some(&["a", "ab", "c", "d"]);
                c.choices[0].theme = Some(Theme::NORD);
                c.choices[1].picture = Some("/nowhere.png".into());
                c.search(|t| t.push_str(typed));
                let (width, height) = ((1280. * scale) as u32, (720. * scale) as u32);
                let mut bytes = vec![0; (width * height * 4) as usize];
                let mut to = Canvas {
                    bytes: &mut bytes,
                    width,
                    height,
                };
                let room = (1280., 720.);
                c.draw(
                    &mut painter,
                    &mut pictures,
                    Theme::NORD,
                    room,
                    scale,
                    &mut to,
                );
                assert!(bytes.chunks(4).all(|dot| dot[3] > 0));
            }
        }
    }
}
