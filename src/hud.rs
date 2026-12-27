//! A panel shown on its own, until it is dismissed.
//!
//! This is a runner, not a look. [`crate::Hud`] is still the look for a Gristle page.
use crate::{
    Act, Canvas, Painter, Panel,
    panel::{HIGH, STEP},
};
use gristle::{Input, Theme};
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
    shell::{
        WaylandSurface,
        wlr_layer::*,
        xdg::{
            XdgShell,
            window::{Window, WindowConfigure, WindowDecorations, WindowHandler},
        },
    },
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

/// Two clicks closer together than this may be a double click.
const DOUBLE: Duration = Duration::from_millis(500);
/// The event loop never waits less than this, so a zero tick cannot busy-poll.
const LEAST: Duration = Duration::from_millis(16);
/// A margin larger than this is cut, so a mistaken value cannot push the panel off the screen.
const MOST_MARGIN: f32 = 256.;
/// The default gap from a supported edge, in logical pixels.
const MARGIN: f32 = 8.;

/// Where the panel sits, when the desktop can place it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Place {
    /// In the middle of the screen the compositor chooses.
    #[default]
    Centre,
    /// At the top-right of that screen, inset by [`HudOptions::margin`].
    TopRight,
}

/// Which kind of surface to open.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Surface {
    /// A layer-shell overlay when the compositor offers one, otherwise an ordinary window.
    #[default]
    Auto,
    /// A layer-shell overlay. Fails if the compositor has no layer shell.
    Overlay,
    /// An ordinary `xdg_toplevel` window, even when an overlay is available.
    Window,
}

/// How the panel is shown.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HudOptions {
    /// Centre, or top-right. Used by an overlay. An ordinary window is placed by the compositor.
    pub place: Place,
    /// Overlay, ordinary window, or automatic choice.
    pub surface: Surface,
    /// Gap from a supported edge, in logical pixels. Used by top-right overlay placement.
    /// Centre placement leaves this unused, because an unanchored layer is centred.
    /// An ordinary window cannot be given a precise place on Wayland.
    pub margin: f32,
}

impl Default for HudOptions {
    fn default() -> Self {
        Self {
            place: Place::Centre,
            surface: Surface::Auto,
            margin: MARGIN,
        }
    }
}

impl HudOptions {
    /// The margin, kept finite and inside a usable range.
    pub fn gap(&self) -> i32 {
        gap(self.margin)
    }
}

/// The app that fills a HUD.
///
/// The runner asks for a panel, sends what was done in it, and waits for [`HudApp::tick`]
/// before looking again. It collects no system data of its own.
pub trait HudApp {
    /// The panel to show. Its [`Panel::width`] is the content width; the runner does not
    /// choose a width of its own.
    fn panel(&self) -> Panel;
    /// Something was done in the panel.
    fn act(&mut self, _act: Act) {}
    /// Bring the panel up to date, and say how long until it is worth looking again.
    /// The runner waits on the desktop in that time. It does not busy-poll.
    fn tick(&mut self) -> Duration;
    /// Whether the panel should stay open. Escape, a click outside, or closing the
    /// window still dismisses it. Return false to dismiss from the app, such as a Close row.
    fn keep_open(&self) -> bool {
        true
    }
    /// The panel has been dismissed, and the runner is about to return.
    fn dismissed(&mut self) {}
}

/// Show one panel until it is dismissed, then return.
///
/// Escape dismisses it. An overlay also dismisses on a click outside, where a backdrop can
/// be shown, and when it loses the keyboard. An ordinary window dismisses when it is closed.
/// Keyboard focus is released by destroying the surface; Wayland does not let a client put
/// focus back on the previous window.
///
/// There is no daemon, no global shortcut, and no work after this returns.
pub fn hud(
    theme: Theme,
    painter: Painter,
    options: HudOptions,
    app: impl HudApp + 'static,
) -> Result<(), Box<dyn std::error::Error>> {
    let conn = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<Client>(&conn)?;
    let q = queue.handle();
    let shm = Shm::bind(&globals, &q)?;
    let compositor = CompositorState::bind(&globals, &q)?;
    let layers = LayerShell::bind(&globals, &q).ok();
    let kind = host_kind(options.surface, layers.is_some())?;
    let xdg = match kind {
        Surface::Window => Some(XdgShell::bind(&globals, &q)?),
        _ => None,
    };
    let exact_managers = globals
        .bind::<WpFractionalScaleManagerV1, _, _>(&q, 1..=1, ())
        .ok()
        .zip(globals.bind::<WpViewporter, _, _>(&q, 1..=1, ()).ok());
    let mut client = Client {
        globals: RegistryState::new(&globals),
        outputs: OutputState::new(&globals, &q),
        seats: SeatState::new(&globals, &q),
        compositor,
        layers,
        xdg,
        pool: SlotPool::new(65536, &shm)?,
        shm,
        exact_managers,
        cursors: CursorShapeManager::bind(&globals, &q).ok(),
        pointer: None,
        keyboard: None,
        host: None,
        exact: None,
        size: (0, 0),
        asked: (0, 0),
        scale: 1.,
        chosen: 0,
        from: 0.,
        drawn: None,
        over: None,
        held: false,
        slider: None,
        erased: None,
        turned: 0.,
        again: None,
        repeat: None,
        ready: false,
        stale: true,
        done: false,
        options,
        kind,
        painter,
        theme,
        app: Box::new(app),
        backdrops: Vec::new(),
    };
    // Outputs must be known before a backdrop can cover each screen.
    queue.roundtrip(&mut client)?;
    client.open(&q)?;
    while !client.done {
        queue.dispatch_pending(&mut client)?;
        client.press_again();
        let mut wait = client.app.tick().max(LEAST);
        if let Some((_, _, next)) = client.again {
            wait = wait.min(next.saturating_duration_since(Instant::now()).max(LEAST));
        }
        if !client.app.keep_open() {
            client.dismiss();
        }
        client.fit();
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
    client.shut();
    client.app.dismissed();
    Ok(())
}

/// Which host to open, given what was asked and whether layer shell is present.
fn host_kind(asked: Surface, layer_shell: bool) -> Result<Surface, &'static str> {
    match (asked, layer_shell) {
        (Surface::Window, _) => Ok(Surface::Window),
        (Surface::Auto, true) | (Surface::Overlay, true) => Ok(Surface::Overlay),
        (Surface::Auto, false) => Ok(Surface::Window),
        (Surface::Overlay, false) => Err("this desktop cannot show an overlay"),
    }
}

fn gap(margin: f32) -> i32 {
    if margin.is_finite() {
        margin.round().clamp(0., MOST_MARGIN) as i32
    } else {
        MARGIN as i32
    }
}

fn anchors(place: Place) -> Anchor {
    match place {
        Place::Centre => Anchor::empty(),
        Place::TopRight => Anchor::TOP | Anchor::RIGHT,
    }
}

fn margins(place: Place, gap: i32) -> (i32, i32, i32, i32) {
    match place {
        Place::Centre => (0, 0, 0, 0),
        Place::TopRight => (gap, gap, 0, 0),
    }
}

/// An invisible sheet on each screen, so a click outside the overlay can close it.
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

enum Host {
    Overlay(LayerSurface),
    Window(Window),
}

impl Host {
    fn wl_surface(&self) -> &WlSurface {
        match self {
            Host::Overlay(layer) => layer.wl_surface(),
            Host::Window(window) => window.wl_surface(),
        }
    }

    fn commit(&self) {
        match self {
            Host::Overlay(layer) => layer.commit(),
            Host::Window(window) => window.commit(),
        }
    }
}

struct Client {
    globals: RegistryState,
    outputs: OutputState,
    seats: SeatState,
    compositor: CompositorState,
    layers: Option<LayerShell>,
    xdg: Option<XdgShell>,
    shm: Shm,
    pool: SlotPool,
    exact_managers: Option<(WpFractionalScaleManagerV1, WpViewporter)>,
    cursors: Option<CursorShapeManager>,
    pointer: Option<WlPointer>,
    keyboard: Option<WlKeyboard>,
    host: Option<Host>,
    exact: Option<(WpFractionalScaleV1, WpViewport)>,
    size: (u32, u32),
    asked: (u32, u32),
    scale: f32,
    chosen: usize,
    from: f32,
    drawn: Option<(Panel, (usize, f32))>,
    over: Option<(f64, f64)>,
    held: bool,
    slider: Option<Option<usize>>,
    erased: Option<Instant>,
    turned: f32,
    again: Option<(u32, Input, Instant)>,
    repeat: Option<(Duration, Duration)>,
    ready: bool,
    stale: bool,
    done: bool,
    options: HudOptions,
    kind: Surface,
    painter: Painter,
    theme: Theme,
    app: Box<dyn HudApp>,
    backdrops: Vec<Backdrop>,
}

impl Drop for Client {
    fn drop(&mut self) {
        self.shut();
    }
}

impl Client {
    fn open(&mut self, q: &Q) -> Result<(), Box<dyn std::error::Error>> {
        let panel = self.app.panel();
        self.chosen = panel.start;
        let (wide, high) = panel.size();
        self.asked = (wide.ceil().max(1.) as u32, high.ceil().max(1.) as u32);
        self.size = self.asked;
        let surface = self.compositor.create_surface(q);
        self.exact = self.exact_managers.as_ref().map(|(scales, views)| {
            (
                scales.get_fractional_scale(&surface, q, surface.clone()),
                views.get_viewport(&surface, q, ()),
            )
        });
        match self.kind {
            Surface::Overlay => {
                // Backdrops first, so the panel is stacked above them on the same layer.
                self.add_backdrops(q);
                let layers = self
                    .layers
                    .as_ref()
                    .ok_or("this desktop cannot show an overlay")?;
                // With no screen named, it opens on the one in use.
                let layer = layers.create_layer_surface(
                    q,
                    surface,
                    Layer::Overlay,
                    Some("rumble-hud"),
                    None,
                );
                layer.set_anchor(anchors(self.options.place));
                let (top, right, bottom, left) = margins(self.options.place, self.options.gap());
                layer.set_margin(top, right, bottom, left);
                layer.set_size(self.asked.0, self.asked.1);
                // Do not reserve desktop space, and sit against the full screen.
                layer.set_exclusive_zone(-1);
                layer.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
                layer.commit();
                self.host = Some(Host::Overlay(layer));
            }
            _ => {
                let xdg = self
                    .xdg
                    .as_ref()
                    .ok_or("this desktop cannot open a window")?;
                let window = xdg.create_window(surface, WindowDecorations::RequestServer, q);
                window.set_title(panel.title);
                window.set_app_id("rumble-hud");
                window.set_min_size(Some(self.asked));
                window.commit();
                self.host = Some(Host::Window(window));
            }
        }
        Ok(())
    }

    fn add_backdrops(&mut self, q: &Q) {
        let (Some(layers), Some((_, views))) = (self.layers.as_ref(), self.exact_managers.as_ref())
        else {
            return;
        };
        let screens: Vec<_> = self.outputs.outputs().collect();
        for screen in screens {
            if self.backdrops.iter().any(|b| b.screen == screen) {
                continue;
            }
            let surface = self.compositor.create_surface(q);
            let view = views.get_viewport(&surface, q, ());
            let layer = layers.create_layer_surface(
                q,
                surface,
                Layer::Overlay,
                Some("rumble-hud-backdrop"),
                Some(&screen),
            );
            layer.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
            layer.set_size(0, 0);
            layer.set_exclusive_zone(-1);
            layer.set_keyboard_interactivity(KeyboardInteractivity::None);
            layer.commit();
            self.backdrops.push(Backdrop {
                layer,
                screen,
                view,
            });
        }
    }

    fn shut(&mut self) {
        self.backdrops.clear();
        if let Some((scale, view)) = self.exact.take() {
            scale.destroy();
            view.destroy();
        }
        self.host = None;
        self.ready = false;
    }

    fn dismiss(&mut self) {
        self.done = true;
    }

    fn panel_size(&self) -> (u32, u32) {
        let (wide, high) = self.app.panel().size();
        (wide.ceil().max(1.) as u32, high.ceil().max(1.) as u32)
    }

    /// Ask an overlay for a new size if the panel has grown or shrunk.
    fn fit(&mut self) {
        if !matches!(self.host, Some(Host::Overlay(_))) {
            return;
        }
        let size = self.panel_size();
        if self.asked != size {
            self.asked = size;
            if let Some(Host::Overlay(layer)) = &self.host {
                layer.set_size(size.0, size.1);
                layer.commit();
            }
        }
    }

    fn send(&mut self, input: Input) {
        if self.size.0 == 0 {
            return;
        }
        let panel = self.app.panel();
        let act = panel.key(&mut self.chosen, input);
        self.from = panel.follow(self.chosen, self.size.1 as f32, self.from);
        if let Some(act) = act {
            self.act(act);
        }
        self.stale = true;
    }

    fn act(&mut self, act: Act) {
        self.app.act(act);
        if let Act::Erased(row) = act {
            self.chosen = self.app.panel().after_erasing(row);
            self.erased = Some(Instant::now());
        }
        self.stale = true;
        self.drawn = None;
    }

    fn press_again(&mut self) {
        let Some((key, input, next)) = self.again else {
            return;
        };
        let now = Instant::now();
        if now < next {
            return;
        }
        self.again = None;
        if let Some((_, between)) = self.repeat {
            self.send(input);
            self.again = Some((key, input, now + between));
        }
    }

    fn draw(&mut self) {
        let Some(host) = self.host.as_ref() else {
            return;
        };
        if !self.ready || self.size.0 == 0 {
            return;
        }
        let panel = self.app.panel();
        self.chosen = self.chosen.min(panel.last());
        self.from = self.from.min(panel.spare(self.size.1 as f32));
        let at = (self.chosen, self.from);
        if !self.stale && self.drawn.as_ref() == Some(&(panel.clone(), at)) {
            return;
        }
        let real = |n: u32| (n as f32 * self.scale).round() as u32;
        let (width, height) = (real(self.size.0), real(self.size.1));
        if width == 0 || height == 0 {
            return;
        }
        let (buffer, bytes) = match self.pool.create_buffer(
            width as i32,
            height as i32,
            width as i32 * 4,
            Format::Argb8888,
        ) {
            Ok(made) => made,
            Err(e) => {
                eprintln!("Could not make room to draw: {e}");
                return;
            }
        };
        let mut canvas = Canvas {
            bytes,
            width,
            height,
        };
        // Fill first: a window may be larger than the panel, and a buffer starts empty.
        let [r, g, b] = crate::paint::rgb(self.theme.window, self.theme.window);
        canvas.block(0, 0, width, height, [r, g, b]);
        self.painter
            .panel(&panel, at, &self.theme, self.scale, &mut canvas);
        let surface = host.wl_surface();
        if let Some((_, view)) = &self.exact {
            view.set_destination(self.size.0 as i32, self.size.1 as i32);
        } else {
            surface.set_buffer_scale(self.scale as i32);
        }
        surface.damage_buffer(0, 0, width as i32, height as i32);
        if buffer.attach_to(surface).is_ok() {
            host.commit();
            self.drawn = Some((panel, at));
            self.stale = false;
        }
    }

    fn rescale(&mut self, scale: f32) {
        if self.scale != scale {
            self.scale = scale;
            self.stale = true;
            self.drawn = None;
        }
    }

    fn overlay_surface(&self) -> Option<&WlSurface> {
        match &self.host {
            Some(Host::Overlay(layer)) => Some(layer.wl_surface()),
            _ => None,
        }
    }
}

impl LayerShellHandler for Client {
    fn closed(&mut self, _: &Connection, _: &Q, layer: &LayerSurface) {
        if self.backdrops.iter().any(|b| b.layer == *layer) {
            self.backdrops.retain(|b| b.layer != *layer);
            return;
        }
        if matches!(&self.host, Some(Host::Overlay(open)) if open == layer) {
            self.dismiss();
        }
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
        if matches!(&self.host, Some(Host::Overlay(open)) if open == layer) {
            let asked = self.asked;
            self.size = (
                if e.new_size.0 == 0 {
                    asked.0
                } else {
                    e.new_size.0
                },
                if e.new_size.1 == 0 {
                    asked.1
                } else {
                    e.new_size.1
                },
            );
            (self.ready, self.stale, self.drawn) = (true, true, None);
        }
    }
}

impl WindowHandler for Client {
    fn request_close(&mut self, _: &Connection, _: &Q, _: &Window) {
        self.dismiss();
    }

    fn configure(&mut self, _: &Connection, _: &Q, _: &Window, e: WindowConfigure, _: u32) {
        if let Some(wide) = e.new_size.0 {
            self.size.0 = wide.get();
        }
        if let Some(high) = e.new_size.1 {
            self.size.1 = high.get();
        }
        (self.ready, self.stale, self.drawn) = (true, true, None);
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
                    self.dismiss();
                }
                continue;
            }
            let Some(host) = &self.host else {
                continue;
            };
            if host.wl_surface() != &e.surface {
                continue;
            }
            self.over = match e.kind {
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
                PointerEventKind::Motion { .. } if self.held => false,
                PointerEventKind::Axis { vertical, .. } => {
                    let (x, y) = (e.position.0 as f32, e.position.1 as f32);
                    let panel = self.app.panel();
                    let high = self.size.1 as f32;
                    let spare = panel.spare(high);
                    if spare > 0. {
                        let far = match vertical.discrete {
                            0 => vertical.absolute as f32,
                            clicks => clicks as f32 * HIGH,
                        };
                        self.from = (self.from + far).clamp(0., spare);
                        let under = panel.inside(y, high, self.from);
                        if let Some(row) = under.and_then(|y| panel.row_at(x, y)) {
                            self.chosen = row;
                        }
                    } else if panel.month().is_some() {
                        self.turned += vertical.absolute as f32 / 15.;
                        let months = self.turned.trunc();
                        self.turned -= months;
                        if months != 0. {
                            self.app.act(Act::Months(months as i32));
                        }
                    } else if let Some(track) = panel.track_at(x, y) {
                        let level = track.level - vertical.absolute as f32 / 15. * STEP;
                        self.app.act(Act::Slid(track.row, level.clamp(0., 1.)));
                    }
                    self.stale = true;
                    continue;
                }
                _ => continue,
            };
            if self.size.0 == 0 {
                continue;
            }
            let (x, y) = (e.position.0 as f32, e.position.1 as f32);
            let panel = self.app.panel();
            let under = panel.inside(y, self.size.1 as f32, self.from);
            if press {
                let track = under.and_then(|y| panel.track_at(x, y));
                self.slider = track.map(|t| t.row);
                self.held = true;
            }
            if let Some(row) = self.slider {
                if let Some(track) = panel.tracks().find(|t| t.row == row) {
                    self.app.act(Act::Slid(row, track.at(x)));
                }
                if let Some(row) = row {
                    self.chosen = row;
                }
            } else if let Some(row) = under.and_then(|y| panel.row_at(x, y)) {
                self.chosen = row;
                if press {
                    let cross = under.and_then(|y| panel.cross_at(x, y));
                    let again = self.erased.is_some_and(|at| at.elapsed() < DOUBLE);
                    if cross.is_some() || !again {
                        self.act(cross.map_or(Act::Picked(row), Act::Erased));
                    }
                }
            } else if press && let Some(act) = under.and_then(|y| panel.act_at(x, y)) {
                self.app.act(act);
            }
            self.stale = true;
        }
    }
}

impl KeyboardHandler for Client {
    fn press_key(&mut self, _: &Connection, _: &Q, _: &WlKeyboard, _: u32, key: KeyEvent) {
        let input = match key.keysym {
            Keysym::Escape => return self.dismiss(),
            Keysym::Up => Input::Up,
            Keysym::Down => Input::Down,
            Keysym::Left => Input::Left,
            Keysym::Right => Input::Right,
            Keysym::Tab => Input::Next,
            Keysym::ISO_Left_Tab => Input::Back,
            Keysym::Return | Keysym::KP_Enter => Input::Enter,
            Keysym::BackSpace => Input::Erase,
            Keysym::Delete | Keysym::KP_Delete => Input::Erase,
            Keysym::space => Input::Char(' '),
            _ => {
                let words = key.utf8.as_deref().unwrap_or_default();
                let mut letters = words.chars().filter(|c| !c.is_control());
                match (letters.next(), letters.next()) {
                    (Some(c), None) => Input::Char(c),
                    (Some(_), Some(_)) => {
                        for c in words.chars().filter(|c| !c.is_control()) {
                            self.send(Input::Char(c));
                        }
                        return;
                    }
                    _ => return,
                }
            }
        };
        let moves = matches!(
            input,
            Input::Up | Input::Down | Input::Left | Input::Right | Input::Next | Input::Back
        );
        self.again = self
            .repeat
            .filter(|_| moves)
            .map(|(delay, _)| (key.raw_code, input, Instant::now() + delay));
        self.send(input);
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
        // An overlay that loses the keyboard is done. An ordinary window stays until closed.
        if self.overlay_surface() == Some(surface) {
            self.dismiss();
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
            Capability::Keyboard => self.keyboard = self.seats.get_keyboard(q, &seat, None).ok(),
            Capability::Pointer => self.pointer = self.seats.get_pointer(q, &seat).ok(),
            _ => {}
        }
    }
    fn remove_capability(&mut self, _: &Connection, _: &Q, _: WlSeat, cap: Capability) {
        match cap {
            Capability::Keyboard => {
                self.again = None;
                let _ = self.keyboard.take().map(|k| k.release());
            }
            Capability::Pointer => {
                let _ = self.pointer.take().map(|p| p.release());
            }
            _ => {}
        }
    }
}

impl CompositorHandler for Client {
    fn scale_factor_changed(&mut self, _: &Connection, _: &Q, surface: &WlSurface, n: i32) {
        if self.exact.is_none()
            && self
                .host
                .as_ref()
                .is_some_and(|host| host.wl_surface() == surface)
        {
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
    fn new_output(&mut self, _: &Connection, q: &Q, _: WlOutput) {
        if matches!(self.kind, Surface::Overlay) && self.host.is_some() {
            self.add_backdrops(q);
        }
    }
    fn update_output(&mut self, _: &Connection, _: &Q, _: WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &Q, screen: WlOutput) {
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
        if let ScaleEvent::PreferredScale { scale } = e
            && app
                .host
                .as_ref()
                .is_some_and(|host| host.wl_surface() == surface)
        {
            app.rescale(scale as f32 / 120.);
        }
    }
}

// Window fractional scale is bound with () user data in window.rs; HUD uses the surface as
// user data for both hosts, matching desktop.rs.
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
s::delegate_xdg_shell!(Client);
s::delegate_xdg_window!(Client);
s::delegate_registry!(Client);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Canvas, Item, Meter, Painter};
    use gristle::Theme;

    #[test]
    fn automatic_surface_choice_follows_layer_shell() {
        assert_eq!(host_kind(Surface::Auto, true), Ok(Surface::Overlay));
        assert_eq!(host_kind(Surface::Auto, false), Ok(Surface::Window));
        assert_eq!(host_kind(Surface::Overlay, true), Ok(Surface::Overlay));
        assert!(host_kind(Surface::Overlay, false).is_err());
        assert_eq!(host_kind(Surface::Window, true), Ok(Surface::Window));
        assert_eq!(host_kind(Surface::Window, false), Ok(Surface::Window));
    }

    #[test]
    fn centre_and_top_right_use_the_anchors_the_protocol_supports() {
        assert_eq!(anchors(Place::Centre), Anchor::empty());
        assert_eq!(anchors(Place::TopRight), Anchor::TOP | Anchor::RIGHT);
        assert_eq!(margins(Place::Centre, 12), (0, 0, 0, 0));
        assert_eq!(margins(Place::TopRight, 12), (12, 12, 0, 0));
    }

    #[test]
    fn a_margin_is_kept_inside_a_usable_range() {
        assert_eq!(gap(8.), 8);
        assert_eq!(gap(8.4), 8);
        assert_eq!(gap(-3.), 0);
        assert_eq!(gap(900.), 256);
        assert_eq!(gap(f32::NAN), 8);
        assert_eq!(HudOptions::default().gap(), 8);
        assert_eq!(
            HudOptions {
                margin: 20.,
                ..HudOptions::default()
            }
            .gap(),
            20
        );
    }

    #[test]
    fn the_runner_does_not_choose_the_panel_width() {
        let panel = Panel {
            title: "Status".into(),
            width: 400.,
            items: vec![Item::Meter(Meter {
                name: "CPU".into(),
                note: "40%".into(),
                level: Some(0.4),
                wide: None,
            })],
            start: 0,
            middle: false,
        };
        assert_eq!(panel.size().0, 400.);
        let (left, wide) = panel.meter_span(match &panel.items[0] {
            Item::Meter(meter) => meter,
            _ => unreachable!(),
        });
        assert!(left >= 0. && left + wide <= 400.);
        let other = Panel {
            width: 280.,
            ..panel
        };
        assert_eq!(other.size().0, 280.);
    }

    #[test]
    fn a_tick_of_zero_cannot_busy_poll() {
        assert_eq!(Duration::ZERO.max(LEAST), LEAST);
        assert_eq!(Duration::from_secs(1).max(LEAST), Duration::from_secs(1));
    }

    #[test]
    fn a_status_panel_draws_at_each_screen_scale() {
        let panel = Panel {
            title: "Status".into(),
            width: 400.,
            start: 0,
            middle: false,
            items: vec![
                Item::Meter(Meter {
                    name: "Battery".into(),
                    note: "72%".into(),
                    level: Some(0.72),
                    wide: None,
                }),
                Item::Meter(Meter {
                    name: "Network".into(),
                    note: "Unavailable".into(),
                    level: None,
                    wide: None,
                }),
            ],
        };
        assert_eq!(panel.size().0, 400.);
        for scale in [1., 1.25, 1.5, 2.] {
            let (w, h) = panel.size();
            let (width, height) = ((w * scale).round() as u32, (h * scale).round() as u32);
            let mut bytes = vec![0; (width * height * 4) as usize];
            Painter::new("monospace", 14., &[]).panel(
                &panel,
                (0, 0.),
                &Theme::default(),
                scale,
                &mut Canvas {
                    bytes: &mut bytes,
                    width,
                    height,
                },
            );
            assert!(
                bytes.chunks(4).any(|p| p[3] > 0),
                "the panel is drawn at {scale}"
            );
            assert_eq!(width, (400. * scale).round() as u32);
        }
    }
}
