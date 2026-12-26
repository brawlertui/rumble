//! Shows a page made with Gristle in a window of its own.
use crate::{Canvas, Item, Painter, Panel, Row, hud, paint::rgb, panel::HIGH};
use gristle::{
    Input, Theme,
    page::{self, Change, Kind, Look, Page, Screen},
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

const WIDTH: f32 = 480.;

/// A page laid out as rows in pixels.
fn laid_out(page: &Page, width: f32) -> Panel {
    let items = page.items.iter().map(|item| match item {
        page::Item::Heading(words) => Item::Heading(words.clone()),
        page::Item::Control(control) => Item::Row(Row {
            name: control.name.clone(),
            note: control.note(),
            level: match control.kind {
                Kind::Slider(level) => Some(f32::from(level) / 100.),
                _ => None,
            },
            ..Row::default()
        }),
    });
    Panel {
        title: page.title.clone(),
        width,
        items: items.collect(),
        start: 0,
        middle: false,
    }
}

/// Which control has the keyboard, how far down the page is scrolled, and the slider being dragged.
#[derive(Default)]
struct View {
    look: Look,
    chosen: usize,
    from: f32,
    slider: Option<usize>,
}

impl View {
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
            _ => self.change(screen, &page, |control| control.key(input)),
        }
        self.from = match self.look {
            Look::Plain => laid_out(&page, wide).follow(self.chosen, high, self.from),
            Look::Hud => hud::follow(&page, self.chosen, high, self.from),
        };
    }

    fn change(
        &self,
        screen: &mut dyn Screen,
        page: &Page,
        how: impl Fn(&page::Control) -> Option<Change>,
    ) {
        if let Some(control) = page.controls().nth(self.chosen)
            && let Some(change) = how(control)
        {
            screen.change(control.id, change);
        }
    }

    /// The pointer moved here, or its button went down.
    fn point(
        &mut self,
        screen: &mut dyn Screen,
        (wide, high): (f32, f32),
        (x, y): (f32, f32),
        press: bool,
    ) {
        let page = screen.page();
        if self.look == Look::Hud {
            return self.point_hud(screen, &page, wide, (x, y), press);
        }
        let panel = laid_out(&page, wide);
        let under = panel.inside(y, high.min(panel.size().1), self.from);
        if press {
            self.slider = under
                .and_then(|y| panel.track_at(x, y))
                .and_then(|track| track.row);
        }
        if let Some(row) = self.slider {
            self.chosen = row;
            if let Some(track) = panel.tracks().find(|track| track.row == Some(row)) {
                let level = (track.at(x) * 100.).round() as u16;
                self.change(screen, &page, |_| Some(Change::Level(level)));
            }
        } else if let Some(row) = under.and_then(|y| panel.row_at(x, y)) {
            self.chosen = row;
            if press {
                self.change(screen, &page, |control| control.key(Input::Enter));
            }
        }
    }
}

impl View {
    fn point_hud(
        &mut self,
        screen: &mut dyn Screen,
        page: &Page,
        wide: f32,
        (x, y): (f32, f32),
        press: bool,
    ) {
        let spots = hud::spots(page, wide);
        let under = hud::inside(y, self.from)
            .and_then(|y| spots.iter().position(|s| y >= s.y && y < s.y + s.high));
        let gauge = |row: usize| spots.get(row).and_then(|spot| spot.gauge);
        if press {
            self.slider = under.filter(|row| {
                gauge(*row).is_some_and(|(left, long)| (left - 8.0..=left + long + 8.).contains(&x))
            });
        }
        if let Some(row) = self.slider {
            self.chosen = row;
            if let Some((left, long)) = gauge(row) {
                let level = ((x - left) / long * 100.).round().clamp(0., 100.) as u16;
                self.change(screen, page, |_| Some(Change::Level(level)));
            }
        } else if let Some(row) = under {
            self.chosen = row;
            if press {
                self.change(screen, page, |control| control.key(Input::Enter));
            }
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
    look: Look,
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
    let (wide, high) = match look {
        Look::Plain => laid_out(&page, WIDTH).size(),
        Look::Hud => (720., hud::tall(&page)),
    };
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
        view: View {
            look,
            ..View::default()
        },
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
        // A window can be taller than its page.
        to.block(
            0,
            0,
            width,
            height,
            rgb(self.theme.window, self.theme.window),
        );
        let (page, wide) = (self.screen.page(), self.size.0 as f32);
        if self.view.look == Look::Hud {
            let high = self.size.1 as f32;
            self.view.from = self.view.from.min(hud::spare(&page, high));
            self.painter.hud(
                &page,
                (self.view.chosen, self.view.from),
                wide,
                &self.theme,
                self.scale,
                &mut to,
            );
        } else {
            let panel = laid_out(&page, wide);
            self.view.from = self.view.from.min(panel.spare(self.size.1 as f32));
            let at = (self.view.chosen, self.view.from);
            self.painter
                .panel(&panel, at, &self.theme, self.scale, &mut to);
        }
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
                    self.view.point(screen, room, at, true)
                }
                PointerEventKind::Release { button: 0x110, .. } => self.view.slider = None,
                PointerEventKind::Motion { .. } => self.view.point(screen, room, at, false),
                PointerEventKind::Axis { vertical, .. } => {
                    let page = screen.page();
                    let spare = match self.view.look {
                        Look::Plain => laid_out(&page, room.0).spare(room.1),
                        Look::Hud => hud::spare(&page, room.1),
                    };
                    let far = match vertical.discrete {
                        0 => vertical.absolute as f32,
                        clicks => clicks as f32 * HIGH,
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
            Keysym::space => Input::Char(' '),
            _ => return,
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
#[path = "../examples/sound/screen.rs"]
mod screen;

#[cfg(test)]
mod tests {
    use super::screen::Sound;
    use super::*;
    use gristle::{Buffer, Memory, Rect, frame};

    const ROOM: (f32, f32) = (480., 400.);

    /// The same app twice: one in a terminal, and one in a window.
    struct Both {
        grid: Buffer,
        memory: Memory,
        view: View,
        terminal: Sound,
        window: Sound,
    }

    impl Both {
        fn new(look: Look) -> Self {
            Self {
                grid: Buffer::empty(Rect::new(0, 0, 60, 40)),
                memory: Memory::default(),
                view: View {
                    look,
                    ..View::default()
                },
                terminal: Sound::default(),
                window: Sound::default(),
            }
        }
        fn in_terminal(&mut self, input: Option<Input>) {
            let (look, sound) = (self.view.look, &mut self.terminal);
            let (theme, memory) = (Theme::default(), &mut self.memory);
            frame(&mut self.grid, theme, memory, input, |ui| {
                ui.page(ui.area(), look, sound)
            });
        }
        fn row(&self, y: u16) -> String {
            let row: String = (2..30).map(|x| self.grid[(x, y)].symbol()).collect();
            row.to_uppercase()
        }
        /// The name of the lit control in each.
        fn lit(&mut self) -> [String; 2] {
            self.in_terminal(None);
            let chosen = Theme::default().chosen;
            let y = (0..40).find(|y| self.grid[(1, *y)].bg == chosen).unwrap();
            let page = self.window.page();
            let name = &page.controls().nth(self.view.chosen).unwrap().name;
            [self.row(y), name.to_uppercase()]
        }
    }

    #[test]
    fn the_same_keys_do_the_same_in_both() {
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
            Char('x'),
        ];
        for look in [Look::Plain, Look::Hud] {
            let (mut both, mut n) = (Both::new(look), 7u32);
            for i in 0..3000 {
                // Mixed up, but the same every time this runs.
                n = n.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                let key = keys[(n >> 16) as usize % keys.len()];
                both.in_terminal(Some(key));
                both.view.key(&mut both.window, ROOM, key);
                assert_eq!(both.terminal, both.window, "after {key:?}, number {i}");
                let [row, name] = both.lit();
                assert!(row.starts_with(&name), "{look:?} {i}: {row} and {name}");
            }
        }
    }

    #[test]
    fn a_short_hud_scrolls_to_the_lit_control() {
        for lines in 9..30 {
            let mut both = Both::new(Look::Hud);
            both.grid = Buffer::empty(Rect::new(0, 0, 60, lines));
            let room = (480., 160. + f32::from(lines) * 15.);
            for key in [[Input::Down; 9], [Input::Up; 9]].concat() {
                both.in_terminal(Some(key));
                both.view.key(&mut both.window, room, key);
                both.in_terminal(None);
                let page = both.window.page();
                let control = page.controls().nth(both.view.chosen).unwrap();
                let name = control.name.to_uppercase();
                let y = (3..lines).find(|y| both.row(*y).starts_with(&name));
                assert!(y.is_some(), "{name} can be seen in {lines} lines");

                let spot = hud::spots(&page, room.0)[both.view.chosen];
                let top = spot.y - both.view.from;
                assert_eq!(hud::inside(top, both.view.from), Some(spot.y), "{name}");
                assert!(top + spot.high <= room.1, "{name} in {room:?}");

                // A click lands on what is shown there, and not on what was there before.
                if matches!(control.kind, Kind::Switch(_)) {
                    both.in_terminal(Some(Input::Press(4, y.unwrap())));
                    both.view
                        .point(&mut both.window, room, (40., top + 9.), true);
                    assert_eq!(both.terminal, both.window, "{name} in {lines} lines");
                }
            }
        }
    }

    #[test]
    fn a_click_on_each_control_does_the_same_in_both() {
        for look in [Look::Plain, Look::Hud] {
            let mut both = Both::new(look);
            let page = both.window.page();
            let panel = laid_out(&page, ROOM.0);
            let spots = hud::spots(&page, ROOM.0);
            for (i, control) in page.controls().enumerate() {
                if control.id == "reset" {
                    assert_ne!(both.window, Sound::default(), "the clicks did something");
                }
                both.in_terminal(None);
                let name = control.name.to_uppercase();
                let y = (0..40).find(|y| both.row(*y).starts_with(&name)).unwrap();
                // The right-hand end of a slider, or a name.
                let x = match (control.kind, look) {
                    (Kind::Slider(_), Look::Plain) => 52,
                    (Kind::Slider(_), Look::Hud) => 41,
                    _ => 4,
                };
                both.in_terminal(Some(Input::Press(x, y)));
                let (x, y) = if look == Look::Hud {
                    let spot = spots[i];
                    (spot.gauge.map_or(40., |(x, long)| x + long), spot.y)
                } else {
                    let y = (0..400).find(|y| panel.row_at(20., *y as f32) == Some(i));
                    let track = panel.tracks().find(|t| t.row == Some(i));
                    (track.map_or(20., |t| t.x + t.wide), y.unwrap() as f32)
                };
                both.view.point(&mut both.window, ROOM, (x, y + 16.), true);
                both.view.slider = None;
                assert_eq!(both.terminal, both.window, "{look:?}, after {name}");
            }
            assert_eq!(both.window, Sound::default());
        }
    }
}
