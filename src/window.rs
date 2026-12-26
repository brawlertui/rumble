//! Shows a page made with Gristle in a window of its own.
use crate::{Canvas, Look, Painter, look::Places};
use gristle::{
    Input, Theme,
    page::{Change, Kind, Screen},
};
use s::{
    compositor::{CompositorHandler, CompositorState},
    output::{OutputHandler, OutputState},
    registry::{ProvidesRegistryState, RegistryState},
    seat::{
        Capability, SeatHandler, SeatState,
        keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers},
        pointer::{
            PointerEvent, PointerEventKind, PointerHandler, cursor_shape::CursorShapeManager,
        },
    },
    shell::{
        WaylandSurface,
        xdg::{
            XdgShell,
            window::{Window, WindowConfigure, WindowDecorations, WindowHandler},
        },
    },
    shm::{Shm, ShmHandler, slot::SlotPool},
};
use smithay_client_toolkit as s;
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

/// How wide a window starts, if its look allows it.
const WIDTH: f32 = 720.;

/// Which control has the keyboard, how far down the page is scrolled, and what is being dragged.
struct View {
    look: Box<dyn Look>,
    chosen: usize,
    from: f32,
    held: Option<usize>,
}

impl View {
    fn new(look: impl Look + 'static) -> Self {
        Self {
            look: Box::new(look),
            chosen: 0,
            from: 0.,
            held: None,
        }
    }

    fn key(&mut self, screen: &mut dyn Screen, (wide, high): (f32, f32), input: Input) {
        let page = screen.page();
        let count = page.controls().count();
        if count == 0 {
            return;
        }
        self.chosen = self.chosen.min(count - 1);
        match input {
            Input::Down | Input::Next => self.chosen = (self.chosen + 1) % count,
            Input::Up | Input::Back => self.chosen = (self.chosen + count - 1) % count,
            _ => {
                let control = page.controls().nth(self.chosen);
                if let Some((control, change)) = control.and_then(|c| Some((c, c.key(input)?))) {
                    screen.change(control.id, change);
                }
            }
        }
        let page = screen.page();
        self.from = Places::new(&page, &*self.look, wide).follow(self.chosen, high, self.from);
    }

    /// The pointer moved here, or its button went down.
    fn point(&mut self, screen: &mut dyn Screen, wide: f32, (x, y): (f32, f32), press: bool) {
        let page = screen.page();
        let places = Places::new(&page, &*self.look, wide);
        let part = |at: f32, from: f32, long: f32| ((at - from) / long.max(1.)).clamp(0., 1.);
        let under = places
            .inside(y, self.from)
            .and_then(|y| places.controls().position(|(area, _)| area.contains(x, y)));
        if press {
            self.held = under.filter(|row| {
                places.controls().nth(*row).is_some_and(|(area, control)| {
                    let track = self.look.track(area, control);
                    match control.kind {
                        // With room around it, because it is thin.
                        Kind::Slider(_) => (track.x - 8.0..=track.right() + 8.).contains(&x),
                        Kind::Own(_) => true,
                        _ => false,
                    }
                })
            });
        }
        let Some(row) = self.held.or(under) else {
            return;
        };
        self.chosen = row;
        let Some((area, control)) = places.controls().nth(row) else {
            return;
        };
        let change = match control.kind {
            Kind::Slider(_) if self.held.is_some() => {
                let track = self.look.track(area, control);
                let level = part(x, track.x, track.wide) * 100.;
                Some(Change::Level(level.round() as u16))
            }
            Kind::Own(_) if self.held.is_some() => {
                let track = self.look.track(area, control);
                let down = part(y + self.from, track.y, track.high);
                Some(Change::At(part(x, track.x, track.wide), down))
            }
            _ if press => control.key(Input::Enter),
            _ => None,
        };
        if let Some(change) = change {
            screen.change(control.id, change);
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
    window: Window,
    exact: Option<(WpFractionalScaleV1, WpViewport)>,
    size: (u32, u32),
    scale: f32,
    /// Whether what is on the screen is out of date.
    stale: bool,
    ready: bool,
    done: bool,
    view: View,
    painter: Painter,
    theme: Theme,
    screen: Box<dyn Screen>,
}

/// Runs until the window is closed or Esc is pressed.
pub fn window(
    theme: Theme,
    painter: Painter,
    look: impl Look + 'static,
    screen: impl Screen + 'static,
) -> Result<(), Box<dyn std::error::Error>> {
    let conn = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<Client>(&conn)?;
    let q = queue.handle();
    let shm = Shm::bind(&globals, &q)?;
    let compositor = CompositorState::bind(&globals, &q)?;
    let surface = compositor.create_surface(&q);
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
    let page = screen.page();
    let view = View::new(look);
    let wide = view.look.width().min(WIDTH);
    let high = Places::new(&page, &*view.look, wide).tall();
    let window =
        XdgShell::bind(&globals, &q)?.create_window(surface, WindowDecorations::RequestServer, &q);
    window.set_title(page.title);
    window.set_app_id("rumble");
    window.set_min_size(Some((320, 160)));
    window.commit();
    let mut client = Client {
        globals: RegistryState::new(&globals),
        outputs: OutputState::new(&globals, &q),
        seats: SeatState::new(&globals, &q),
        pool: SlotPool::new(65536, &shm)?,
        shm,
        cursors: CursorShapeManager::bind(&globals, &q).ok(),
        pointer: None,
        keyboard: None,
        window,
        exact,
        size: (wide as u32, high as u32),
        scale: 1.,
        stale: true,
        ready: false,
        done: false,
        view,
        painter,
        theme,
        screen: Box::new(screen),
    };
    while !client.done {
        queue.blocking_dispatch(&mut client)?;
        client.draw()?;
    }
    Ok(())
}

impl Client {
    fn room(&self) -> (f32, f32) {
        (self.size.0 as f32, self.size.1 as f32)
    }

    fn draw(&mut self) -> Result<(), Box<dyn std::error::Error>> {
        if !self.ready || !std::mem::take(&mut self.stale) {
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
        let page = self.screen.page();
        let places = Places::new(&page, &*self.view.look, self.size.0 as f32);
        self.view.chosen = self
            .view
            .chosen
            .min(page.controls().count().saturating_sub(1));
        self.view.from = self.view.from.min(places.spare(self.size.1 as f32));
        let at = (self.view.chosen, self.view.from);
        places.draw(&mut self.painter, at, &self.theme, self.scale, &mut to);
        let surface = self.window.wl_surface();
        if let Some((_, view)) = &self.exact {
            view.set_destination(self.size.0 as i32, self.size.1 as i32);
        } else {
            surface.set_buffer_scale(self.scale as i32);
        }
        surface.damage_buffer(0, 0, width as i32, height as i32);
        buffer.attach_to(surface)?;
        self.window.commit();
        Ok(())
    }

    fn rescale(&mut self, scale: f32) {
        self.stale |= self.scale != scale;
        self.scale = scale;
    }
}

impl WindowHandler for Client {
    fn request_close(&mut self, _: &Connection, _: &Q, _: &Window) {
        self.done = true;
    }
    fn configure(&mut self, _: &Connection, _: &Q, _: &Window, e: WindowConfigure, _: u32) {
        if let Some(wide) = e.new_size.0 {
            self.size.0 = wide.get();
        }
        if let Some(high) = e.new_size.1 {
            self.size.1 = high.get();
        }
        (self.ready, self.stale) = (true, true);
    }
}

impl PointerHandler for Client {
    fn pointer_frame(&mut self, _: &Connection, q: &Q, pointer: &WlPointer, all: &[PointerEvent]) {
        for e in all {
            let at = (e.position.0 as f32, e.position.1 as f32);
            let room = self.room();
            let screen = &mut *self.screen;
            match e.kind {
                PointerEventKind::Enter { serial } => {
                    if let Some(cursors) = &self.cursors {
                        let device = cursors.get_shape_device(pointer, q);
                        device.set_shape(serial, Shape::Default);
                        device.destroy();
                    }
                    continue;
                }
                PointerEventKind::Press { button: 0x110, .. } => {
                    self.view.point(screen, room.0, at, true)
                }
                PointerEventKind::Release { button: 0x110, .. } => self.view.held = None,
                PointerEventKind::Motion { .. } => self.view.point(screen, room.0, at, false),
                PointerEventKind::Axis { vertical, .. } => {
                    let page = screen.page();
                    let spare = Places::new(&page, &*self.view.look, room.0).spare(room.1);
                    let far = match vertical.discrete {
                        0 => vertical.absolute as f32,
                        clicks => clicks as f32 * 33.,
                    };
                    self.view.from = (self.view.from + far).clamp(0., spare);
                }
                _ => continue,
            }
            self.stale = true;
        }
    }
}

impl KeyboardHandler for Client {
    fn press_key(&mut self, _: &Connection, _: &Q, _: &WlKeyboard, _: u32, key: KeyEvent) {
        let input = match key.keysym {
            Keysym::Escape => {
                self.done = true;
                return;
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
        let room = self.room();
        self.view.key(&mut *self.screen, room, input);
        self.stale = true;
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
    fn leave(&mut self, _: &Connection, _: &Q, _: &WlKeyboard, _: &WlSurface, _: u32) {}
    fn release_key(&mut self, _: &Connection, _: &Q, _: &WlKeyboard, _: u32, _: KeyEvent) {}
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
s::delegate_xdg_shell!(Client);
s::delegate_xdg_window!(Client);
s::delegate_registry!(Client);

#[cfg(test)]
#[path = "../examples"]
mod examples {
    #[path = "mixer/mixer.rs"]
    pub mod mixer;
    #[path = "sound/screen.rs"]
    pub mod sound;
}

#[cfg(test)]
mod tests {
    use super::examples::{
        mixer::{self, Mixer},
        sound::Sound,
    };
    use super::*;
    use gristle::{Buffer, Memory, Rect, frame, page};

    /// The same app twice: one in a terminal, and one in a window.
    struct Both<S> {
        grid: Buffer,
        memory: Memory,
        look: Box<dyn page::Look>,
        view: View,
        terminal: S,
        window: S,
        room: (f32, f32),
    }

    impl<S: Screen + Default> Both<S> {
        fn new(look: impl page::Look + 'static, view: impl Look + 'static) -> Self {
            Self {
                grid: Buffer::empty(Rect::new(0, 0, 60, 40)),
                memory: Memory::default(),
                look: Box::new(look),
                view: View::new(view),
                terminal: S::default(),
                window: S::default(),
                room: (480., 700.),
            }
        }
        fn in_terminal(&mut self, input: Option<Input>) {
            let (look, screen) = (&*self.look, &mut self.terminal);
            let (theme, memory) = (Theme::default(), &mut self.memory);
            frame(&mut self.grid, theme, memory, input, |ui| {
                ui.page(ui.area(), look, screen)
            });
        }
        fn key(&mut self, key: Input) {
            self.in_terminal(Some(key));
            self.view.key(&mut self.window, self.room, key);
            self.in_terminal(None);
        }
        fn row(&self, y: u16) -> String {
            let row: String = (2..30).map(|x| self.grid[(x, y)].symbol()).collect();
            row.to_uppercase()
        }
        fn name(&self, row: usize) -> String {
            let page = self.window.page();
            page.controls().nth(row).unwrap().name.to_uppercase()
        }
        /// Where a control is in the window, once it is scrolled.
        fn area(&self, row: usize) -> crate::Area {
            let page = self.window.page();
            let places = Places::new(&page, &*self.view.look, self.room.0);
            let mut area = places.controls().nth(row).unwrap().0;
            area.y -= self.view.from;
            area
        }
    }

    fn the_same_keys<S: Screen + Default + PartialEq + std::fmt::Debug>(mut both: Both<S>) {
        use Input::*;
        let keys = [
            Up,
            Down,
            Left,
            Right,
            Next,
            Back,
            Enter,
            Char(' '),
            Char('c'),
        ];
        let mut n = 7u32;
        for i in 0..3000 {
            // Mixed up, but the same every time this runs.
            n = n.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            let key = keys[(n >> 16) as usize % keys.len()];
            both.key(key);
            assert_eq!(both.terminal, both.window, "after {key:?}, number {i}");
            let chosen = Theme::default().chosen;
            let y = (0..40).find(|y| both.grid[(1, *y)].bg == chosen).unwrap();
            let (row, name) = (both.row(y), both.name(both.view.chosen));
            assert!(row.starts_with(&name), "{i}: {row} and {name}");
        }
    }

    #[test]
    fn the_same_keys_do_the_same_plainly() {
        the_same_keys(Both::<Sound>::new(
            page::Plain::default(),
            crate::Plain::default(),
        ));
    }

    #[test]
    fn the_same_keys_do_the_same_in_a_hud() {
        the_same_keys(Both::<Sound>::new(page::Hud, crate::Hud));
    }

    #[test]
    fn the_same_keys_do_the_same_with_your_own_control() {
        the_same_keys(Both::<Mixer>::new(
            page::Plain::default(),
            crate::Plain::default(),
        ));
    }

    #[test]
    fn the_same_keys_do_the_same_with_your_own_look() {
        the_same_keys(Both::<Mixer>::new(mixer::Needles, mixer::Needles));
    }

    fn a_short_screen(mut make: impl FnMut() -> Both<Sound>) {
        for lines in 9..30 {
            let mut both = make();
            both.grid = Buffer::empty(Rect::new(0, 0, 60, lines));
            both.room = (480., 160. + f32::from(lines) * 15.);
            for key in [[Input::Down; 9], [Input::Up; 9]].concat() {
                both.key(key);
                let row = both.view.chosen;
                let name = both.name(row);
                let y = (3..lines).find(|y| both.row(*y).starts_with(&name));
                assert!(y.is_some(), "{name} can be seen in {lines} lines");
                let area = both.area(row);
                assert!(area.y >= both.view.look.head(), "{name} in {:?}", both.room);
                assert!(area.foot() <= both.room.1, "{name} in {:?}", both.room);

                // A click lands on what is shown there, and not on what was there before.
                if name == "MUTE" || name == "KEY CLICKS" {
                    both.in_terminal(Some(Input::Press(4, y.unwrap())));
                    let at = (40., area.y + 9.);
                    both.view.point(&mut both.window, both.room.0, at, true);
                    assert_eq!(both.terminal, both.window, "{name} in {lines} lines");
                }
            }
        }
    }

    #[test]
    fn a_short_screen_scrolls_to_the_lit_control() {
        a_short_screen(|| Both::new(page::Plain::default(), crate::Plain::default()));
        a_short_screen(|| Both::new(page::Hud, crate::Hud));
    }

    /// Click the right-hand end of each slider, and then the name of everything else.
    fn a_click_on_each(mut both: Both<Sound>) {
        let page = both.window.page();
        for (row, control) in page.controls().enumerate() {
            if control.id == "reset" {
                assert_ne!(both.window, Sound::default(), "the clicks did something");
            }
            both.in_terminal(None);
            let name = both.name(row);
            let y = (0..40).find(|y| both.row(*y).starts_with(&name)).unwrap();
            let slider = matches!(control.kind, Kind::Slider(_));
            let track = both.look.track(Rect::new(0, y, 60, 3), control);
            let x = if slider { track.right() - 1 } else { 4 };
            both.in_terminal(Some(Input::Press(x, y)));
            let area = both.area(row);
            let track = both.view.look.track(area, control);
            let x = if slider { track.right() } else { 40. };
            let at = (x, area.y + 16.);
            both.view.point(&mut both.window, both.room.0, at, true);
            both.view.held = None;
            assert_eq!(both.terminal, both.window, "after {name}");
        }
        assert_eq!(both.window, Sound::default());
    }

    #[test]
    fn a_click_on_each_control_does_the_same_in_both() {
        a_click_on_each(Both::new(page::Plain::default(), crate::Plain::default()));
        a_click_on_each(Both::new(page::Hud, crate::Hud));
    }

    fn balance(mixer: &Mixer) -> u16 {
        let page = mixer.page();
        match page.controls().find(|c| c.id == "balance").unwrap().kind {
            Kind::Own(balance) => balance,
            _ => unreachable!(),
        }
    }

    #[test]
    fn a_control_of_your_own_can_be_dragged_in_both() {
        let mut both = Both::<Mixer>::new(mixer::Needles, mixer::Needles);
        both.in_terminal(None);
        let page = both.window.page();
        let row = page.controls().position(|c| c.id == "balance").unwrap();
        let control = page.controls().nth(row).unwrap();
        let y = (0..40)
            .find(|y| both.row(*y).starts_with("BALANCE"))
            .unwrap();
        let r = Rect::new(
            0,
            y,
            60,
            page::Look::rows(&mixer::Needles, &page::Item::Control(control.clone())).0,
        );
        let track = both.look.track(r, control);
        both.in_terminal(Some(Input::Press(track.x, track.y)));
        assert_eq!(balance(&both.terminal), 0, "all the way left");
        both.in_terminal(Some(Input::Drag(track.right() - 1, track.y)));
        assert_eq!(balance(&both.terminal), 100, "all the way right");

        let track = both.view.look.track(both.area(row), control);
        let wide = both.room.0;
        both.view
            .point(&mut both.window, wide, (track.x, track.y + 2.), true);
        assert_eq!(balance(&both.window), 0, "all the way left");
        // Dragging goes on past the end, and off the control.
        both.view
            .point(&mut both.window, wide, (track.right() + 50., 5.), false);
        assert_eq!(balance(&both.window), 100, "all the way right");
        assert_eq!(both.terminal, both.window);
        both.key(Input::Char('c'));
        assert_eq!((balance(&both.terminal), balance(&both.window)), (50, 50));
    }
}
