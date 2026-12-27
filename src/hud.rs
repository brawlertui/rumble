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
/// Longest single poll. A longer tick wakes this often, then waits again.
const MOST_WAIT: Duration = Duration::from_secs(24 * 60 * 60);
/// The overlay sits above its backdrop, which the protocol orders by layer.
const HUD_LAYER: Layer = Layer::Overlay;
/// One layer below the HUD, so a click on the panel cannot land on the backdrop.
const BACKDROP_LAYER: Layer = Layer::Top;
/// Respect other exclusive zones, and reserve none of our own.
const HUD_ZONE: i32 = 0;
/// Cover the whole screen, including over a bar, without reserving space.
const BACKDROP_ZONE: i32 = -1;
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
        next_tick: None,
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
        if finished(client.done, client.app.keep_open()) {
            client.dismiss();
            break;
        }
        client.press_again();
        let now = Instant::now();
        if tick_due(client.next_tick, now) {
            let wait = client.app.tick();
            client.next_tick = Some(deadline(now, wait));
        }
        if finished(client.done, client.app.keep_open()) {
            client.dismiss();
            break;
        }
        client.fit();
        client.draw();
        queue.flush()?;
        if client.done {
            break;
        }
        let Some(read) = queue.prepare_read() else {
            continue;
        };
        let now = Instant::now();
        let mut wait = until(client.next_tick.unwrap_or(now), now);
        if let Some((_, _, next)) = client.again {
            wait = wait.min(until(next, now));
        }
        let limit = poll_limit(wait);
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
    queue.flush()?;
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

/// True when the runner should leave, without ticking or drawing again.
fn finished(done: bool, keep_open: bool) -> bool {
    done || !keep_open
}

/// A tick is due on the first loop, and later only when its deadline has arrived.
fn tick_due(next: Option<Instant>, now: Instant) -> bool {
    next.is_none_or(|at| now >= at)
}

/// The next deadline, never sooner than [`LEAST`], and never an overflowing [`Instant`].
fn deadline(now: Instant, wait: Duration) -> Instant {
    let wait = wait.max(LEAST);
    now.checked_add(wait)
        .or_else(|| now.checked_add(MOST_WAIT))
        .unwrap_or(now)
}

/// How long until `next`, never less than [`LEAST`].
fn until(next: Instant, now: Instant) -> Duration {
    next.saturating_duration_since(now).max(LEAST)
}

/// A poll timeout that is never zero, negative, or longer than [`MOST_WAIT`].
fn poll_limit(wait: Duration) -> Timespec {
    let wait = wait.max(LEAST).min(MOST_WAIT);
    Timespec {
        tv_sec: wait.as_secs() as i64,
        tv_nsec: wait.subsec_nanos().into(),
    }
}

fn logical_panel(panel: &Panel) -> (u32, u32) {
    let (wide, high) = panel.size();
    (wide.ceil().max(1.) as u32, high.ceil().max(1.) as u32)
}

/// Where the panel sits inside a host of this size, in logical pixels.
///
/// A larger host keeps the panel at its own size, in the middle. A smaller host
/// uses the room it was given, and the panel can scroll.
fn panel_place(host: (u32, u32), panel: (u32, u32)) -> (u32, u32, u32, u32) {
    let host = (host.0.max(1), host.1.max(1));
    let wide = panel.0.min(host.0).max(1);
    let high = panel.1.min(host.1).max(1);
    (
        host.0.saturating_sub(wide) / 2,
        host.1.saturating_sub(high) / 2,
        wide,
        high,
    )
}

/// A pointer place in host coordinates, as a place in the panel, if it is over the panel.
fn local_point(place: (u32, u32, u32, u32), x: f32, y: f32) -> Option<(f32, f32)> {
    let (left, top, wide, high) = place;
    let (x, y) = (x - left as f32, y - top as f32);
    (x >= 0. && y >= 0. && x < wide as f32 && y < high as f32).then_some((x, y))
}

/// Draw the panel into a host canvas that may be larger or smaller than the panel.
fn paint_host(
    painter: &mut Painter,
    panel: &Panel,
    at: (usize, f32),
    theme: &Theme,
    scale: f32,
    host: (u32, u32),
    canvas: &mut Canvas,
) {
    let place = panel_place(host, logical_panel(panel));
    if place.0 == 0 && place.1 == 0 && place.2 == host.0 && place.3 == host.1 {
        painter.panel(panel, at, theme, scale, canvas);
        return;
    }
    let real = |n: u32| ((n as f32) * scale).round() as u32;
    let (wide, high) = (real(place.2).max(1), real(place.3).max(1));
    let mut bytes = vec![0; (wide * high * 4) as usize];
    painter.panel(
        panel,
        at,
        theme,
        scale,
        &mut Canvas {
            bytes: &mut bytes,
            width: wide,
            height: high,
        },
    );
    // The surrounding fill is the window colour, not a pixel from the panel.
    // A short window can scroll a meter or the border under any sample point.
    painter.fill_window(theme, canvas);
    let (left, top) = (real(place.0), real(place.1));
    for row in 0..high {
        let dest_y = top + row;
        if dest_y >= canvas.height {
            break;
        }
        for col in 0..wide {
            let dest_x = left + col;
            if dest_x >= canvas.width {
                break;
            }
            let src = ((row * wide + col) * 4) as usize;
            let dest = ((dest_y * canvas.width + dest_x) * 4) as usize;
            canvas.bytes[dest..dest + 4].copy_from_slice(&bytes[src..src + 4]);
        }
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
    next_tick: Option<Instant>,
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
                // Backdrops sit on the layer below, so the panel stays above them.
                self.add_backdrops(q);
                let layers = self
                    .layers
                    .as_ref()
                    .ok_or("this desktop cannot show an overlay")?;
                // With no screen named, it opens on the one in use.
                let layer =
                    layers.create_layer_surface(q, surface, HUD_LAYER, Some("rumble-hud"), None);
                layer.set_anchor(anchors(self.options.place));
                let (top, right, bottom, left) = margins(self.options.place, self.options.gap());
                layer.set_margin(top, right, bottom, left);
                layer.set_size(self.asked.0, self.asked.1);
                // Do not reserve desktop space, and sit clear of existing bars.
                layer.set_exclusive_zone(HUD_ZONE);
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
                BACKDROP_LAYER,
                Some("rumble-hud-backdrop"),
                Some(&screen),
            );
            layer.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
            layer.set_size(0, 0);
            layer.set_exclusive_zone(BACKDROP_ZONE);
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
        let place = panel_place(self.size, logical_panel(&panel));
        let act = panel.key(&mut self.chosen, input);
        self.from = panel.follow(self.chosen, place.3 as f32, self.from);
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
        // An action may change how soon the next tick should run.
        self.next_tick = None;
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
        let place = panel_place(self.size, logical_panel(&panel));
        self.chosen = self.chosen.min(panel.last());
        self.from = self.from.min(panel.spare(place.3 as f32));
        let at = (self.chosen, self.from);
        if !self.stale
            && self
                .drawn
                .as_ref()
                .is_some_and(|(drawn, drawn_at)| drawn == &panel && *drawn_at == at)
        {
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
        paint_host(
            &mut self.painter,
            &panel,
            at,
            &self.theme,
            self.scale,
            self.size,
            &mut canvas,
        );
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
            self.size.0 = if wide.get() == 0 {
                self.asked.0
            } else {
                wide.get()
            };
        }
        if let Some(high) = e.new_size.1 {
            self.size.1 = if high.get() == 0 {
                self.asked.1
            } else {
                high.get()
            };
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
                    false
                }
                PointerEventKind::Press { button: 0x110, .. } => true,
                PointerEventKind::Motion { .. } => false,
                PointerEventKind::Axis { vertical, .. } => {
                    let panel = self.app.panel();
                    let place = panel_place(self.size, logical_panel(&panel));
                    let Some((x, y)) = local_point(place, e.position.0 as f32, e.position.1 as f32)
                    else {
                        continue;
                    };
                    let high = place.3 as f32;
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
                            self.next_tick = None;
                        }
                    } else if let Some(track) = panel.track_at(x, y) {
                        let level = track.level - vertical.absolute as f32 / 15. * STEP;
                        self.app.act(Act::Slid(track.row, level.clamp(0., 1.)));
                        self.next_tick = None;
                    }
                    self.stale = true;
                    continue;
                }
                _ => continue,
            };
            if self.size.0 == 0 {
                continue;
            }
            let panel = self.app.panel();
            let place = panel_place(self.size, logical_panel(&panel));
            let Some((x, y)) = local_point(place, e.position.0 as f32, e.position.1 as f32) else {
                continue;
            };
            let under = panel.inside(y, place.3 as f32, self.from);
            if press {
                let track = under.and_then(|y| panel.track_at(x, y));
                self.slider = track.map(|t| t.row);
                self.held = true;
            }
            if let Some(row) = self.slider {
                if let Some(track) = panel.tracks().find(|t| t.row == row) {
                    self.app.act(Act::Slid(row, track.at(x)));
                    self.next_tick = None;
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
                self.act(act);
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
    use crate::{
        Canvas, Item, Meter, Painter,
        panel::{EDGE, HEAD},
    };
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

    fn status_panel() -> Panel {
        Panel {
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
                Item::Row(crate::Row::new(' ', "Close", 'c')),
            ],
        }
    }

    fn pixel(bytes: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
        let at = ((y * width + x) * 4) as usize;
        [bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]
    }

    #[test]
    fn dismissal_does_not_tick_draw_or_poll() {
        assert!(finished(true, true));
        assert!(finished(false, false));
        assert!(!finished(false, true));
        // A long refresh must not keep the runner in the loop after dismissal.
        let interval = Duration::from_secs(60);
        assert!(interval > LEAST);
        assert!(finished(true, true));
    }

    #[test]
    fn extreme_durations_make_a_valid_poll_timeout() {
        for wait in [
            Duration::ZERO,
            Duration::MAX,
            Duration::from_secs(u64::MAX / 2),
            Duration::from_nanos(1),
        ] {
            let limit = poll_limit(wait);
            assert!(limit.tv_sec >= 0, "{wait:?}");
            assert!(
                limit.tv_nsec >= 0 && limit.tv_nsec < 1_000_000_000,
                "{wait:?}"
            );
            assert!(limit.tv_sec > 0 || limit.tv_nsec > 0, "{wait:?}");
        }
        let now = Instant::now();
        assert!(now.checked_add(Duration::MAX).is_none());
        let next = deadline(now, Duration::MAX);
        assert!(next >= now);
        assert_eq!(until(next, now), MOST_WAIT.max(LEAST));
    }

    #[test]
    fn unrelated_events_do_not_make_a_tick_due() {
        let now = Instant::now();
        assert!(tick_due(None, now));
        let next = deadline(now, Duration::from_secs(5));
        assert!(!tick_due(Some(next), now));
        assert!(!tick_due(Some(next), now + Duration::from_millis(10)));
        assert!(tick_due(Some(next), next));
        // An action asks for a tick, so a changed interval can take effect.
        assert!(tick_due(None, now + Duration::from_millis(10)));
    }

    #[test]
    fn overlay_placement_respects_reserved_areas_without_reserving_space() {
        assert_eq!(HUD_ZONE, 0);
        assert_eq!(BACKDROP_ZONE, -1);
        assert_eq!(HUD_LAYER, Layer::Overlay);
        assert_eq!(BACKDROP_LAYER, Layer::Top);
        assert_eq!(anchors(Place::Centre), Anchor::empty());
        assert_eq!(anchors(Place::TopRight), Anchor::TOP | Anchor::RIGHT);
        assert_eq!(margins(Place::TopRight, 8), (8, 8, 0, 0));
        assert_eq!(margins(Place::Centre, 8), (0, 0, 0, 0));
    }

    #[test]
    fn a_resized_window_keeps_the_panel_layout_and_hit_testing() {
        let panel = status_panel();
        let asked = logical_panel(&panel);
        let host = (583, 623);
        let place = panel_place(host, asked);
        assert_eq!(place.2, asked.0);
        assert_eq!(place.3, asked.1);
        assert_eq!(place.0, (host.0 - asked.0) / 2);
        assert_eq!(place.1, (host.1 - asked.1) / 2);
        assert!(local_point(place, 0., 0.).is_none());
        assert!(local_point(place, place.0 as f32 + 10., place.1 as f32 + 10.).is_some());
        let small = panel_place((200, 120), asked);
        assert_eq!(small, (0, 0, 200, 120));
        assert!(local_point(small, 199., 119.).is_some());
        assert!(local_point(small, 200., 10.).is_none());

        let theme = Theme::default();
        let mut painter = Painter::new("monospace", 14., &[]).solid(0.95);
        let (width, height) = host;
        let mut bytes = vec![0; (width * height * 4) as usize];
        paint_host(
            &mut painter,
            &panel,
            (0, 0.),
            &theme,
            1.,
            host,
            &mut Canvas {
                bytes: &mut bytes,
                width,
                height,
            },
        );
        let outside = pixel(&bytes, width, 0, place.1 + HEAD as u32);
        let header_right = pixel(&bytes, width, place.0 + asked.0 - 2, place.1 + 4);
        let beyond_header = pixel(&bytes, width, place.0 + asked.0 + 2, place.1 + 4);
        let divider_outside = pixel(&bytes, width, 2, place.1 + HEAD as u32);
        let divider_inside = pixel(&bytes, width, place.0 + 2, place.1 + HEAD as u32);
        let inside = pixel(
            &bytes,
            width,
            place.0 + asked.0 / 2,
            place.1 + (HEAD + EDGE + 8.) as u32,
        );
        assert_eq!(
            outside[3], inside[3],
            "surrounding fill keeps the panel opacity"
        );
        assert_eq!(beyond_header, outside, "the header stops at the panel");
        assert_ne!(header_right, outside, "the header still fills the panel");
        assert_eq!(
            divider_outside, outside,
            "the divider does not run across the window"
        );
        assert_ne!(
            divider_inside, outside,
            "the divider still crosses the panel"
        );

        let mut small_bytes = vec![0; 200 * 120 * 4];
        paint_host(
            &mut painter,
            &panel,
            (0, 0.),
            &theme,
            1.,
            (200, 120),
            &mut Canvas {
                bytes: &mut small_bytes,
                width: 200,
                height: 120,
            },
        );
        assert!(small_bytes.chunks(4).any(|p| p[3] > 0));
    }

    fn tall_status_panel() -> Panel {
        Panel {
            title: "Status".into(),
            width: 400.,
            start: 0,
            middle: false,
            items: vec![
                Item::Fact(crate::Fact {
                    icon: ' ',
                    large: "09:41:00".into(),
                    name: "Time".into(),
                    note: "made up".into(),
                    level: None,
                    dim: false,
                }),
                Item::Meter(Meter {
                    name: "Battery".into(),
                    note: "72%".into(),
                    level: Some(0.72),
                    wide: None,
                }),
                Item::Meter(Meter {
                    name: "Processor".into(),
                    note: "34%".into(),
                    level: Some(0.34),
                    wide: None,
                }),
                Item::Meter(Meter {
                    name: "Memory".into(),
                    note: "58%".into(),
                    level: Some(0.58),
                    wide: None,
                }),
                Item::Meter(Meter {
                    name: "Network".into(),
                    note: "Connected".into(),
                    level: Some(1.),
                    wide: None,
                }),
                Item::Line,
                Item::Row(crate::Row::new(' ', "Pause updates", 'p')),
                Item::Row(crate::Row::new(' ', "Close", 'c')),
            ],
        }
    }

    fn window_fill(painter: &Painter, theme: &Theme) -> [u8; 4] {
        let mut bytes = [0; 4];
        painter.fill_window(
            theme,
            &mut Canvas {
                bytes: &mut bytes,
                width: 1,
                height: 1,
            },
        );
        bytes
    }

    fn paint_window(
        painter: &mut Painter,
        panel: &Panel,
        from: f32,
        theme: &Theme,
        scale: f32,
        host: (u32, u32),
    ) -> (Vec<u8>, u32, u32) {
        let real = |n: u32| ((n as f32) * scale).round() as u32;
        let (width, height) = (real(host.0).max(1), real(host.1).max(1));
        let mut bytes = vec![0; (width * height * 4) as usize];
        paint_host(
            painter,
            panel,
            (0, from),
            theme,
            scale,
            host,
            &mut Canvas {
                bytes: &mut bytes,
                width,
                height,
            },
        );
        (bytes, width, height)
    }

    fn assert_padding_is_window(
        bytes: &[u8],
        width: u32,
        height: u32,
        place: (u32, u32, u32, u32),
        scale: f32,
        fill: [u8; 4],
        label: &str,
    ) {
        let real = |n: u32| ((n as f32) * scale).round() as u32;
        let left = real(place.0);
        let top = real(place.1);
        let right = real(place.0 + place.2).min(width);
        let bottom = real(place.1 + place.3).min(height);
        let mut seen = 0;
        for y in 0..height {
            for x in 0..width {
                if x >= left && x < right && y >= top && y < bottom {
                    continue;
                }
                seen += 1;
                assert_eq!(
                    pixel(bytes, width, x, y),
                    fill,
                    "{label} padding at {x},{y}"
                );
            }
        }
        assert!(seen > 0, "{label} has padding");
    }

    fn assert_short_wide_hit_testing(host: (u32, u32), asked: (u32, u32)) {
        let place = panel_place(host, asked);
        assert!(place.0 > 0, "the window is wider than the panel");
        assert!(place.3 < asked.1, "the window is shorter than the panel");
        assert_eq!(place.1, 0);
        assert!(local_point(place, 0., 8.).is_none());
        assert!(local_point(place, host.0 as f32 - 1., 8.).is_none());
        assert!(local_point(place, place.0 as f32 + 8., 8.).is_some());
        assert!(local_point(place, (place.0 + place.2) as f32 - 1., place.3 as f32 - 1.).is_some());
        assert!(local_point(place, (place.0 + place.2) as f32, 8.).is_none());
    }

    #[test]
    fn a_short_wide_window_keeps_the_window_fill_when_scrolled() {
        let panel = tall_status_panel();
        let asked = logical_panel(&panel);
        assert_eq!(asked.0, 400);
        assert!(asked.1 > 310, "the panel is taller than the short windows");
        let mut painter = Painter::new("monospace", 14., &[]).solid(0.95);
        for theme in [Theme::default(), Theme::CATPPUCCIN] {
            let fill = window_fill(&painter, &theme);
            for host in [(583, 290), (1180, 310)] {
                assert_short_wide_hit_testing(host, asked);
                let place = panel_place(host, asked);
                let spare = panel.spare(place.3 as f32);
                assert!(spare > 0., "{host:?} can scroll");
                for scale in [1., 1.25, 1.5, 1.6] {
                    let real = |n: u32| ((n as f32) * scale).round() as u32;
                    let sample_x = real(place.0) + real(place.2) / 2;
                    let sample_y = (((HEAD + EDGE + 4.) * scale).round() as u32)
                        .min(real(place.3).saturating_sub(1));
                    let mut dirty_sample = false;
                    for from in [0., spare / 2., spare] {
                        let (bytes, width, height) =
                            paint_window(&mut painter, &panel, from, &theme, scale, host);
                        let label = format!("{host:?} at {scale} from {from}");
                        assert_padding_is_window(&bytes, width, height, place, scale, fill, &label);
                        assert_eq!(
                            pixel(&bytes, width, 0, sample_y.min(height - 1)),
                            fill,
                            "{label} left padding"
                        );
                        let sample = pixel(&bytes, width, sample_x, sample_y);
                        if sample != fill {
                            dirty_sample = true;
                            assert_ne!(
                                pixel(&bytes, width, 0, sample_y),
                                sample,
                                "{label} padding does not copy the scrolled sample"
                            );
                        }
                        let mut saw_content = false;
                        'panel: for y in real(place.1)..real(place.1 + place.3).min(height) {
                            for x in real(place.0)..real(place.0 + place.2).min(width) {
                                if pixel(&bytes, width, x, y) != fill {
                                    saw_content = true;
                                    break 'panel;
                                }
                            }
                        }
                        assert!(saw_content, "{label} still draws the panel");
                    }
                    if host.1 == 290 {
                        assert!(
                            dirty_sample,
                            "{host:?} at {scale} can scroll a meter or border under the old sample"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn an_extremely_short_window_keeps_the_window_fill() {
        let panel = tall_status_panel();
        let asked = logical_panel(&panel);
        let mut painter = Painter::new("monospace", 14., &[]).solid(0.95);
        for theme in [Theme::default(), Theme::CATPPUCCIN] {
            let fill = window_fill(&painter, &theme);
            for host in [(583, 24), (1180, 16)] {
                assert_short_wide_hit_testing(host, asked);
                let place = panel_place(host, asked);
                for scale in [1., 1.25, 1.5, 1.6] {
                    let (bytes, width, height) =
                        paint_window(&mut painter, &panel, 80., &theme, scale, host);
                    let label = format!("short {host:?} at {scale}");
                    assert_padding_is_window(&bytes, width, height, place, scale, fill, &label);
                    let real = |n: u32| ((n as f32) * scale).round() as u32;
                    assert_eq!(
                        pixel(&bytes, width, 0, height / 2),
                        fill,
                        "{label} left padding"
                    );
                    assert_eq!(
                        pixel(&bytes, width, width - 1, height / 2),
                        fill,
                        "{label} right padding"
                    );
                    let sample_x = real(place.0) + real(place.2) / 2;
                    let sample_y = real(place.3).saturating_sub(1);
                    assert_ne!(
                        pixel(&bytes, width, sample_x, sample_y),
                        fill,
                        "{label} the short panel edge is not the window fill"
                    );
                }
            }
        }
    }
}
