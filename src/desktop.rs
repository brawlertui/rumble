//! Talks to the compositor: a bar on every screen, and one pop-up.
use crate::{
    Act, App, BAR, Canvas, Cells, PAD, Painter, Panel, ROW,
    paint::rgb,
    panel::{HIGH, STEP},
    typing::Typing,
};
use gristle::{Buffer, Composing, Input, Memory, Rect, Theme, frame};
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
use std::time::{Duration, Instant};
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

/// Between a pop-up and the bar, and between it and the edges of the screen.
const SPACE: i32 = 8;
/// Two clicks closer together than this may be a double click.
const DOUBLE: Duration = Duration::from_millis(500);

/// What the pop-up is made of.
#[derive(Clone, Copy, PartialEq)]
enum Popup {
    Grid(u16, u16),
    /// Its size, before scaling.
    Panel(f32, f32),
}

struct Window {
    layer: LayerSurface,
    screen: WlOutput,
    popup: Option<Popup>,
    /// The panel's lit row, how far down it is scrolled, and what was last drawn.
    chosen: usize,
    from: f32,
    drawn: Option<(Panel, (usize, f32))>,
    exact: Option<(WpFractionalScaleV1, WpViewport)>,
    /// The size asked for, and the size given.
    asked: (u32, u32),
    size: (u32, u32),
    scale: f32,
    grid: Buffer,
    /// What was last drawn, and the cell its text cursor was in.
    shown: Option<(Buffer, Option<(u16, u16)>)>,
    /// That cursor, before scaling: left, top, width and height.
    caret: Option<(i32, i32, i32, i32)>,
    memory: Memory,
    /// Where the pointer is, before scaling.
    over: Option<(f64, f64)>,
}

impl Drop for Window {
    fn drop(&mut self) {
        if let Some((scale, view)) = &self.exact {
            scale.destroy();
            view.destroy();
        }
    }
}

/// An invisible sheet behind app windows, so a click on empty wallpaper closes the pop-up.
struct Backdrop {
    layer: LayerSurface,
    screen: WlOutput,
    view: WpViewport,
}

impl Drop for Backdrop {
    fn drop(&mut self) {
        self.view.destroy();
    }
}

pub(crate) struct Client {
    globals: RegistryState,
    outputs: OutputState,
    seats: SeatState,
    compositor: CompositorState,
    layers: LayerShell,
    shm: Shm,
    pool: SlotPool,
    exact: Option<(WpFractionalScaleManagerV1, WpViewporter)>,
    cursors: Option<CursorShapeManager>,
    pointer: Option<WlPointer>,
    keyboard: Option<WlKeyboard>,
    pub(crate) typing: Typing,
    held: bool,
    /// The panel's slider being dragged: a row's, or the fact's.
    slider: Option<Option<usize>>,
    /// When a row was last got rid of, which moves the ones below it up.
    erased: Option<Instant>,
    /// How far a wheel or touchpad has gone towards the next month.
    turned: f32,
    /// A key being held down, and when it next counts as pressed again.
    again: Option<(u32, Input, Instant)>,
    /// How long a key is held before it repeats, and the time between repeats.
    repeat: Option<(Duration, Duration)>,
    /// The screen last clicked on, where a pop-up belongs.
    last: Option<WlOutput>,
    windows: Vec<Window>,
    backdrops: Vec<Backdrop>,
    painter: Painter,
    theme: Theme,
    app: Box<dyn App>,
}

pub fn run(
    theme: Theme,
    painter: Painter,
    app: impl App + 'static,
) -> Result<(), Box<dyn std::error::Error>> {
    let conn = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<Client>(&conn)?;
    let q = queue.handle();
    let shm = Shm::bind(&globals, &q)?;
    let exact = globals
        .bind(&q, 1..=1, ())
        .ok()
        .zip(globals.bind(&q, 1..=1, ()).ok());
    let mut client = Client {
        globals: RegistryState::new(&globals),
        outputs: OutputState::new(&globals, &q),
        seats: SeatState::new(&globals, &q),
        compositor: CompositorState::bind(&globals, &q)?,
        layers: LayerShell::bind(&globals, &q)?,
        pool: SlotPool::new(65536, &shm)?,
        shm,
        exact,
        cursors: CursorShapeManager::bind(&globals, &q).ok(),
        pointer: None,
        keyboard: None,
        typing: Typing::new(globals.bind(&q, 1..=1, ()).ok()),
        held: false,
        slider: None,
        erased: None,
        turned: 0.,
        again: None,
        repeat: None,
        last: None,
        windows: Vec::new(),
        backdrops: Vec::new(),
        painter,
        theme,
        app: Box::new(app),
    };
    loop {
        queue.dispatch_pending(&mut client)?;
        client.press_again();
        let mut wait = client.app.tick();
        if let Some((_, _, next)) = client.again {
            wait = wait.min(next.saturating_duration_since(Instant::now()));
        }
        client.match_popup(&q);
        client.draw();
        queue.flush()?;
        let Some(read) = queue.prepare_read() else {
            continue;
        };
        let limit = Timespec {
            tv_sec: wait.as_secs() as i64,
            tv_nsec: wait.subsec_nanos().into(),
        };
        let ready = match poll(&mut [PollFd::new(&conn, PollFlags::IN)], Some(&limit)) {
            Err(rustix::io::Errno::INTR) => 0,
            other => other?,
        };
        if ready > 0 {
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
    fn add(&mut self, q: &Q, screen: WlOutput, popup: Option<Popup>, scale: f32) {
        let surface = self.compositor.create_surface(q);
        let exact = self.exact.as_ref().map(|(scales, views)| {
            (
                scales.get_fractional_scale(&surface, q, surface.clone()),
                views.get_viewport(&surface, q, ()),
            )
        });
        let name = if popup.is_some() {
            "rumble-popup"
        } else {
            "rumble-bar"
        };
        let layer =
            self.layers
                .create_layer_surface(q, surface, Layer::Top, Some(name), Some(&screen));
        let mut asked = (0, BAR as u32);
        if let Some(size) = popup {
            asked = self.popup_size(size, scale, &screen);
            let (w, h) = asked;
            // Held by the top edge alone, it sits in the middle.
            let side = match self.app.panel() {
                Some(panel) if panel.middle => Anchor::empty(),
                _ => Anchor::RIGHT,
            };
            layer.set_anchor(Anchor::TOP | side);
            layer.set_margin(SPACE, SPACE, 0, 0);
            layer.set_size(w, h);
            layer.set_keyboard_interactivity(KeyboardInteractivity::OnDemand);
        } else {
            layer.set_anchor(Anchor::TOP | Anchor::LEFT | Anchor::RIGHT);
            layer.set_size(0, BAR as u32);
            layer.set_exclusive_zone(BAR as i32);
            layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        }
        layer.commit();
        let panel = popup.and_then(|_| self.app.panel());
        let chosen = panel.map_or(0, |panel| panel.start);
        self.windows.push(Window {
            layer,
            screen,
            popup,
            chosen,
            from: 0.,
            drawn: None,
            exact,
            asked,
            size: (0, 0),
            scale,
            grid: Buffer::empty(Rect::ZERO),
            shown: None,
            caret: None,
            memory: Memory::default(),
            over: None,
        });
    }

    fn popup_size(&mut self, popup: Popup, scale: f32, screen: &WlOutput) -> (u32, u32) {
        let (cols, rows) = match popup {
            Popup::Grid(cols, rows) => (cols, rows),
            Popup::Panel(w, h) => {
                // No taller than the screen has room for. The rest can be scrolled to.
                let screen = self.outputs.info(screen).and_then(|info| info.logical_size);
                let room = screen.map_or(u32::MAX, |(_, high)| {
                    (high - BAR as i32 - SPACE * 2).max(1) as u32
                });
                return (w.ceil() as u32, (h.ceil() as u32).min(room));
            }
        };
        let c = self.painter.cells(scale, ROW);
        let size = |cells: u16, each: u32| {
            ((u32::from(cells) * each) as f32 / scale + PAD * 2.).ceil() as u32
        };
        (size(cols, c.wide), size(rows, c.high))
    }

    /// Ask for a new size, if the pop-up's contents or its screen have changed.
    fn resize(&mut self, i: usize) {
        let Window { popup, scale, .. } = self.windows[i];
        let (Some(popup), screen) = (popup, self.windows[i].screen.clone()) else {
            return;
        };
        let size = self.popup_size(popup, scale, &screen);
        let w = &mut self.windows[i];
        if w.asked != size {
            w.asked = size;
            w.layer.set_size(size.0, size.1);
            w.layer.commit();
        }
    }

    fn wanted(&self) -> Option<Popup> {
        match self.app.panel() {
            Some(panel) => {
                let (w, h) = panel.size();
                Some(Popup::Panel(w, h))
            }
            None => self.app.open().map(|(cols, rows)| Popup::Grid(cols, rows)),
        }
    }

    /// Open or close the pop-up, so that it agrees with what the app wants.
    fn match_popup(&mut self, q: &Q) {
        let want = self.wanted();
        let panel = self.app.panel();
        // The same panel with more or fewer rows stays open.
        if let (Some(Popup::Panel(..)), Some(panel)) = (want, &panel) {
            for i in 0..self.windows.len() {
                let w = &mut self.windows[i];
                let same = w.drawn.as_ref().is_some_and(|d| d.0.title == panel.title);
                if same && w.popup.is_some() && w.popup != want {
                    w.popup = want;
                    self.resize(i);
                }
            }
        }
        self.windows.retain(|w| {
            // Two different panels can be the same size.
            let other = match (&w.drawn, &panel) {
                (Some((old, _)), Some(new)) => old.title != new.title,
                _ => false,
            };
            w.popup.is_none() || (w.popup == want && !other)
        });
        if want.is_some() && !self.windows.iter().any(|w| w.popup.is_some()) {
            let bar = self
                .windows
                .iter()
                .find(|w| Some(&w.screen) == self.last.as_ref())
                .or(self.windows.first());
            if let Some((screen, scale)) = bar.map(|w| (w.screen.clone(), w.scale)) {
                self.add(q, screen, want, scale);
            }
        }
        if want.is_none() {
            self.backdrops.clear();
        } else if let Some((_, views)) = self.exact.as_ref() {
            let screens: Vec<_> = self
                .windows
                .iter()
                .filter(|w| w.popup.is_none())
                .map(|w| w.screen.clone())
                .collect();
            for screen in screens {
                if self.backdrops.iter().any(|b| b.screen == screen) {
                    continue;
                }
                let surface = self.compositor.create_surface(q);
                let view = views.get_viewport(&surface, q, ());
                let layer = self.layers.create_layer_surface(
                    q,
                    surface,
                    Layer::Bottom,
                    Some("rumble-backdrop"),
                    Some(&screen),
                );
                layer.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
                layer.set_size(0, 0);
                layer.set_exclusive_zone(0);
                layer.set_keyboard_interactivity(KeyboardInteractivity::None);
                layer.commit();
                self.backdrops.push(Backdrop {
                    layer,
                    screen,
                    view,
                });
            }
        }
    }

    /// Cell sizes, how many fit, and where the first one starts.
    fn measure(&mut self, i: usize) -> (Cells, Rect, (u32, u32), (u32, u32)) {
        let Window { size, scale, .. } = self.windows[i];
        let popup = self.windows[i].popup.is_some();
        let real = |n: u32| (n as f32 * scale).round() as u32;
        let (w, h) = (real(size.0), real(size.1));
        let mut cells = self.painter.cells(scale, if popup { ROW } else { BAR });
        if !popup {
            cells.high = h;
        }
        let pad = if popup {
            (PAD * scale).round() as u32
        } else {
            0
        };
        let cols = w.saturating_sub(pad * 2) / cells.wide;
        let rows = (h.saturating_sub(pad * 2) / cells.high.max(1)).max(1);
        let area = Rect::new(0, 0, cols as u16, rows as u16);
        (cells, area, ((w - cols * cells.wide) / 2, pad), (w, h))
    }

    /// The cell the pointer is on, if it is on this window.
    fn over(&mut self, i: usize) -> Option<(u16, u16)> {
        let (x, y) = self.windows[i].over?;
        let (cells, area, from, _) = self.measure(i);
        let scale = f64::from(self.windows[i].scale);
        let cell = |at: f64, from: u32, each: u32, most: u16| {
            (((at * scale - f64::from(from)) / f64::from(each)).max(0.) as u16)
                .min(most.saturating_sub(1))
        };
        let x = cell(x, from.0, cells.wide, area.width);
        Some((x, cell(y, from.1, cells.high, area.height)))
    }

    /// Whether the pop-up is on the same screen as this window.
    fn here(&self, i: usize) -> bool {
        let screen = &self.windows[i].screen;
        self.windows
            .iter()
            .any(|w| w.popup.is_some() && w.screen == *screen)
    }

    fn act(&mut self, i: usize, act: Act) {
        self.app.act(act);
        if let (Act::Erased(row), Some(panel)) = (act, self.app.panel()) {
            self.windows[i].chosen = panel.after_erasing(row);
            self.erased = Some(Instant::now());
        }
    }

    fn send(&mut self, i: usize, input: Input) {
        if self.windows[i].size.0 == 0 {
            return;
        }
        if let Some(Popup::Panel(..)) = self.windows[i].popup {
            if let Some(panel) = self.app.panel() {
                let w = &mut self.windows[i];
                let act = panel.key(&mut w.chosen, input);
                w.from = panel.follow(w.chosen, w.size.1 as f32, w.from);
                if let Some(act) = act {
                    self.act(i, act);
                }
            }
            return;
        }
        let area = self.measure(i).1;
        let over = self.over(i);
        let here = self.here(i);
        let Self {
            windows,
            app,
            theme,
            ..
        } = self;
        let w = &mut windows[i];
        w.grid.resize(area);
        let popup = w.popup.is_some();
        frame(&mut w.grid, *theme, &mut w.memory, Some(input), |ui| {
            if popup {
                app.popup(ui)
            } else {
                app.bar(ui, over, here)
            }
        });
    }

    fn popup(&mut self) -> Option<&mut Window> {
        self.windows.iter_mut().find(|w| w.popup.is_some())
    }

    /// Show words that are still being chosen.
    pub(crate) fn compose(&mut self, composing: Composing) {
        if let Some(w) = self.popup() {
            w.memory.composing = composing;
        }
    }

    pub(crate) fn type_words(&mut self, words: &str) {
        let Some(i) = self.windows.iter().position(|w| w.popup.is_some()) else {
            return;
        };
        for c in words.chars().filter(|c| !c.is_control()) {
            self.send(i, Input::Char(c));
        }
    }

    /// Keep the words being chosen as they are, before a click moves the keyboard elsewhere.
    fn settle(&mut self) {
        let Some(w) = self.popup() else {
            return;
        };
        let composing = std::mem::take(&mut w.memory.composing);
        if !composing.words.is_empty() {
            // Off and on again, so the input method forgets them too.
            self.typing.tell(None);
            self.type_words(&composing.words);
        }
    }

    /// Press a held key again, if it is time.
    fn press_again(&mut self) {
        let Some((key, input, next)) = self.again else {
            return;
        };
        let now = Instant::now();
        if now < next {
            return;
        }
        let window = self.windows.iter().position(|w| w.popup.is_some());
        self.again = None;
        if let (Some(i), Some((_, between))) = (window, self.repeat) {
            self.send(i, input);
            // Counted from now, so a slow moment is never followed by a burst.
            self.again = Some((key, input, now + between));
        }
    }

    fn draw(&mut self) {
        for i in 0..self.windows.len() {
            if self.windows[i].size.0 == 0 {
                continue;
            }
            let (cells, area, from, (width, height)) = self.measure(i);
            let over = self.over(i);
            let here = self.here(i);
            let Self {
                windows,
                app,
                theme,
                painter,
                pool,
                ..
            } = self;
            let w = &mut windows[i];
            let popup = w.popup.is_some();
            let (mut caret, mut at) = (None, None);
            let panel = match w.popup {
                Some(Popup::Panel(..)) => match app.panel() {
                    Some(panel) => {
                        // Rows can go while it is open.
                        w.chosen = w.chosen.min(panel.last());
                        w.from = w.from.min(panel.spare(w.size.1 as f32));
                        Some((panel, (w.chosen, w.from)))
                    }
                    None => continue,
                },
                _ => None,
            };
            if panel.is_some() {
                if w.drawn == panel {
                    continue;
                }
            } else {
                w.grid.resize(area);
                let cursor = frame(&mut w.grid, *theme, &mut w.memory, None, |ui| {
                    if popup {
                        app.popup(ui)
                    } else {
                        app.bar(ui, over, here)
                    }
                });
                caret = cursor.map(|(x, y)| {
                    let x = from.0 + u32::from(x) * cells.wide;
                    let y = from.1 + u32::from(y) * cells.high;
                    (x, y, (1.5 * w.scale).round() as u32, cells.high)
                });
                w.caret = caret.map(|(x, y, wide, high)| {
                    let small = |n: u32| (n as f32 / w.scale).round() as i32;
                    (small(x), small(y), small(wide).max(1), small(high))
                });
                let same = w
                    .shown
                    .as_ref()
                    .is_some_and(|(grid, at)| *grid == w.grid && *at == cursor);
                if same {
                    continue;
                }
                at = cursor;
            }
            let (buffer, bytes) = match pool.create_buffer(
                width as i32,
                height as i32,
                width as i32 * 4,
                Format::Argb8888,
            ) {
                Ok(made) => made,
                Err(e) => {
                    eprintln!("Could not make room to draw: {e}");
                    continue;
                }
            };
            let mut canvas = Canvas {
                bytes,
                width,
                height,
            };
            if let Some((panel, at)) = &panel {
                painter.panel(panel, *at, theme, w.scale, &mut canvas);
            } else {
                painter.paint(&w.grid, theme, cells, from, popup, &mut canvas);
                if let Some((x, y, wide, high)) = caret {
                    let short = high / 6;
                    let ink = rgb(theme.accent, theme.accent);
                    canvas.block(x, y + short, wide, high - short * 2, ink);
                }
            }
            let surface = w.layer.wl_surface();
            if let Some((_, view)) = &w.exact {
                view.set_destination(w.size.0 as i32, w.size.1 as i32);
            } else {
                surface.set_buffer_scale(w.scale as i32);
            }
            surface.damage_buffer(0, 0, width as i32, height as i32);
            if buffer.attach_to(surface).is_ok() {
                w.layer.commit();
                w.drawn = panel;
                w.shown = Some((w.grid.clone(), at));
            }
        }
        let caret = self.popup().and_then(|w| w.caret);
        if caret.is_none() {
            self.compose(Composing::default());
        }
        self.typing.tell(caret);
    }

    fn rescale(&mut self, surface: &WlSurface, scale: f32) {
        let Some(i) = self
            .windows
            .iter()
            .position(|w| w.layer.wl_surface() == surface)
        else {
            return;
        };
        if self.windows[i].scale == scale {
            return;
        }
        self.windows[i].scale = scale;
        self.windows[i].shown = None;
        self.windows[i].drawn = None;
        self.resize(i);
    }
}

impl LayerShellHandler for Client {
    fn closed(&mut self, _: &Connection, _: &Q, layer: &LayerSurface) {
        if self
            .windows
            .iter()
            .any(|w| w.popup.is_some() && w.layer == *layer)
        {
            self.app.close();
        }
        self.windows.retain(|w| w.layer != *layer);
        self.backdrops.retain(|b| b.layer != *layer);
    }
    fn configure(
        &mut self,
        _: &Connection,
        _: &Q,
        layer: &LayerSurface,
        e: LayerSurfaceConfigure,
        _: u32,
    ) {
        if let Some(b) = self.backdrops.iter().find(|b| b.layer == *layer) {
            let (w, h) = e.new_size;
            if w > 0
                && h > 0
                && let Ok((buffer, bytes)) = self.pool.create_buffer(1, 1, 4, Format::Argb8888)
            {
                bytes.fill(0);
                b.view.set_destination(w as i32, h as i32);
                let surface = b.layer.wl_surface();
                surface.damage_buffer(0, 0, 1, 1);
                if buffer.attach_to(surface).is_ok() {
                    b.layer.commit();
                }
            }
            return;
        }
        if let Some(w) = self.windows.iter_mut().find(|w| w.layer == *layer) {
            w.size = e.new_size;
            w.shown = None;
            w.drawn = None;
            if let (Some(Popup::Panel(..)), Some(panel)) = (w.popup, self.app.panel()) {
                w.from = panel.follow(w.chosen, w.size.1 as f32, w.from);
            }
        }
    }
}

impl PointerHandler for Client {
    fn pointer_frame(
        &mut self,
        _: &Connection,
        q: &Q,
        pointer: &WlPointer,
        events: &[PointerEvent],
    ) {
        for e in events {
            // Even if the pop-up it began in has gone.
            if let PointerEventKind::Release { button: 0x110, .. } = e.kind {
                self.held = false;
                self.slider = None;
                continue;
            }
            if self
                .backdrops
                .iter()
                .any(|b| *b.layer.wl_surface() == e.surface)
            {
                if matches!(e.kind, PointerEventKind::Press { .. }) {
                    self.app.close();
                }
                continue;
            }
            let Some(i) = self
                .windows
                .iter()
                .position(|w| *w.layer.wl_surface() == e.surface)
            else {
                continue;
            };
            self.windows[i].over = match e.kind {
                PointerEventKind::Leave { .. } => None,
                _ => Some(e.position),
            };
            let press = match e.kind {
                PointerEventKind::Enter { serial } => {
                    if let Some(cursors) = &self.cursors {
                        let device = cursors.get_shape_device(pointer, q);
                        device.set_shape(serial, Shape::Default);
                        device.destroy();
                    }
                    continue;
                }
                PointerEventKind::Press { button: 0x110, .. } => true,
                PointerEventKind::Motion { .. }
                    if self.held || matches!(self.windows[i].popup, Some(Popup::Panel(..))) =>
                {
                    false
                }
                PointerEventKind::Axis { vertical, .. } => {
                    let (x, y) = (e.position.0 as f32, e.position.1 as f32);
                    let w = &mut self.windows[i];
                    let Some(panel) = self.app.panel().filter(|_| w.popup.is_some()) else {
                        continue;
                    };
                    let high = w.size.1 as f32;
                    let spare = panel.spare(high);
                    if spare > 0. {
                        // Only ever scrolls, so a slider passing by is never moved by mistake.
                        let far = match vertical.discrete {
                            0 => vertical.absolute as f32,
                            clicks => clicks as f32 * HIGH,
                        };
                        w.from = (w.from + far).clamp(0., spare);
                        let under = panel.inside(y, high, w.from);
                        if let Some(row) = under.and_then(|y| panel.row_at(x, y)) {
                            w.chosen = row;
                        }
                    } else if panel.month().is_some() {
                        // One month for each click of a wheel, or as far on a touchpad.
                        self.turned += vertical.absolute as f32 / 15.;
                        let months = self.turned.trunc();
                        self.turned -= months;
                        if months != 0. {
                            self.app.act(Act::Months(months as i32));
                        }
                    } else if let Some(track) = panel.track_at(x, y) {
                        // One click of a wheel is 15. A touchpad sends many smaller numbers.
                        let level = track.level - vertical.absolute as f32 / 15. * STEP;
                        self.app.act(Act::Slid(track.row, level.clamp(0., 1.)));
                    }
                    continue;
                }
                _ => continue,
            };
            if self.windows[i].size.0 == 0 {
                continue;
            }
            if let Some(Popup::Panel(..)) = self.windows[i].popup {
                let (x, y) = (e.position.0 as f32, e.position.1 as f32);
                let Some(panel) = self.app.panel() else {
                    continue;
                };
                let w = &self.windows[i];
                let under = panel.inside(y, w.size.1 as f32, w.from);
                if press {
                    let track = under.and_then(|y| panel.track_at(x, y));
                    self.slider = track.map(|t| t.row);
                }
                if let Some(row) = self.slider {
                    if let Some(track) = panel.tracks().find(|t| t.row == row) {
                        self.app.act(Act::Slid(row, track.at(x)));
                    }
                    if let Some(row) = row {
                        self.windows[i].chosen = row;
                    }
                } else if let Some(row) = under.and_then(|y| panel.row_at(x, y)) {
                    self.windows[i].chosen = row;
                    if press {
                        let cross = under.and_then(|y| panel.cross_at(x, y));
                        // The second half of a double click is not meant for what moved up.
                        let again = self.erased.is_some_and(|at| at.elapsed() < DOUBLE);
                        if cross.is_some() || !again {
                            self.act(i, cross.map_or(Act::Picked(row), Act::Erased));
                        }
                    }
                } else if press && let Some(act) = under.and_then(|y| panel.act_at(x, y)) {
                    self.app.act(act);
                }
                continue;
            }
            let Some((x, y)) = self.over(i) else {
                continue;
            };
            let mut i = i;
            if press {
                // A pop-up left open on another screen closes, so this click can open it here.
                let screen = self.windows[i].screen.clone();
                let away = |w: &Window| w.popup.is_some() && w.screen != screen;
                if self.windows.iter().any(away) {
                    self.app.close();
                    i -= self.windows[..i].iter().filter(|w| away(w)).count();
                    self.windows.retain(|w| !away(w));
                }
                self.held = true;
                self.last = Some(self.windows[i].screen.clone());
            }
            if press {
                self.settle();
            }
            self.send(
                i,
                if press {
                    Input::Press(x, y)
                } else {
                    Input::Drag(x, y)
                },
            );
        }
    }
}

impl KeyboardHandler for Client {
    fn press_key(&mut self, _: &Connection, _: &Q, _: &WlKeyboard, _: u32, key: KeyEvent) {
        let Some(i) = self.windows.iter().position(|w| w.popup.is_some()) else {
            return;
        };
        let input = match key.keysym {
            Keysym::Escape => return self.app.close(),
            Keysym::Up => Input::Up,
            Keysym::Down => Input::Down,
            Keysym::Left => Input::Left,
            Keysym::Right => Input::Right,
            Keysym::Tab => Input::Next,
            Keysym::ISO_Left_Tab => Input::Back,
            Keysym::Return | Keysym::KP_Enter => Input::Enter,
            Keysym::BackSpace => Input::Erase,
            Keysym::Delete | Keysym::KP_Delete if self.app.panel().is_some() => Input::Erase,
            Keysym::space => Input::Char(' '),
            _ => {
                let words = key.utf8.as_deref().unwrap_or_default();
                let mut letters = words.chars().filter(|c| !c.is_control());
                match (letters.next(), letters.next()) {
                    (Some(c), None) => Input::Char(c),
                    // A few keyboards have keys that type several at once.
                    (Some(_), Some(_)) => return self.type_words(words),
                    _ => return,
                }
            }
        };
        // Outside a text box only moving repeats: holding M should not switch the sound off and on.
        let writing = self.windows[i].caret.is_some();
        let moves = matches!(
            input,
            Input::Up | Input::Down | Input::Left | Input::Right | Input::Next | Input::Back
        ) || (writing && matches!(input, Input::Char(_) | Input::Erase));
        self.again = self
            .repeat
            .filter(|_| moves)
            .map(|(delay, _)| (key.raw_code, input, Instant::now() + delay));
        self.send(i, input);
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
    fn leave(&mut self, _: &Connection, _: &Q, _: &WlKeyboard, surface: &WlSurface, _: u32) {
        self.again = None;
        if self
            .windows
            .iter()
            .any(|w| w.popup.is_some() && w.layer.wl_surface() == surface)
        {
            self.app.close();
        }
    }
    fn release_key(&mut self, _: &Connection, _: &Q, _: &WlKeyboard, _: u32, key: KeyEvent) {
        if self.again.is_some_and(|(held, ..)| held == key.raw_code) {
            self.again = None;
        }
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
            Capability::Keyboard => {
                self.typing.listen(q, &seat);
                self.keyboard = self.seats.get_keyboard(q, &seat, None).ok();
            }
            Capability::Pointer => self.pointer = self.seats.get_pointer(q, &seat).ok(),
            _ => {}
        }
    }
    fn remove_capability(&mut self, _: &Connection, _: &Q, _: WlSeat, cap: Capability) {
        match cap {
            Capability::Keyboard => {
                self.again = None;
                self.typing.stop();
                if let Some(keyboard) = self.keyboard.take() {
                    keyboard.release();
                }
            }
            Capability::Pointer => drop(self.pointer.take().map(|p| p.release())),
            _ => {}
        }
    }
}

impl CompositorHandler for Client {
    fn scale_factor_changed(&mut self, _: &Connection, _: &Q, surface: &WlSurface, n: i32) {
        if self.exact.is_none() {
            self.rescale(surface, n as f32);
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
    fn new_output(&mut self, _: &Connection, q: &Q, screen: WlOutput) {
        self.add(q, screen, None, 1.);
    }
    fn update_output(&mut self, _: &Connection, _: &Q, screen: WlOutput) {
        for i in 0..self.windows.len() {
            if self.windows[i].screen == screen {
                self.resize(i);
            }
        }
    }
    fn output_destroyed(&mut self, _: &Connection, _: &Q, screen: WlOutput) {
        if self
            .windows
            .iter()
            .any(|w| w.popup.is_some() && w.screen == screen)
        {
            self.app.close();
        }
        self.windows.retain(|w| w.screen != screen);
        self.backdrops.retain(|b| b.screen != screen);
    }
}

impl Dispatch<WpFractionalScaleV1, WlSurface> for Client {
    fn event(
        app: &mut Self,
        _: &WpFractionalScaleV1,
        e: ScaleEvent,
        surface: &WlSurface,
        _: &Connection,
        _: &Q,
    ) {
        if let ScaleEvent::PreferredScale { scale } = e {
            app.rescale(surface, scale as f32 / 120.);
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
