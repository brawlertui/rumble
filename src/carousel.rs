//! Pictures to choose from, over the desktop: the chosen one large, with the others as slanted
//! slices beside it. Moving the mouse goes through them, and typing searches.
//! Delete removes one that allows it, after asking.
//!
//! The look, and how the mouse moves through them, are from Omarchy: see the README.
use crate::{
    Area, Canvas, Painter, Pen, Size,
    paint::mix,
    pictures::{self, Pictures},
};
use gristle::{Color, Input, Theme};
use image::RgbImage;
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
    collections::HashSet,
    path::{Path, PathBuf},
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

/// The chosen picture, and the slices of the others.
const LARGE: (f32, f32) = (768., 475.);
const SLICE: (f32, f32) = (108., 432.);
/// Slices overlap by this much, and lean by this much from top to bottom.
const OVER: f32 = 30.;
const LEAN: f32 = 28.;
/// The most slices on each side.
const MOST: isize = 16;
/// How tall the words under the pictures are: a space, the name and the search.
const WORDS: f32 = 16. + 40. + 8. + 24.;

/// How far the mouse moves for each picture, at least and at most. It is less when there are
/// many, so that they can all be reached.
const STEP: (f32, f32) = (32., 96.);
/// Kept clear at the sides of the screen.
const SIDE: f32 = 40.;
/// How far past halfway the mouse goes before the next one is chosen, so that it doesn't flicker.
const STICK: f32 = 6.;

/// The question before one is deleted, and its two buttons.
const ASK: (f32, f32) = (520., 112.);
const BUTTON: (f32, f32) = (96., 32.);
/// Between the edge of the question and what is in it.
const IN: f32 = 20.;
const LINE: f32 = 22.;

/// One thing to choose.
#[derive(Clone, Debug, Default)]
pub struct Choice {
    pub name: String,
    pub picture: Option<PathBuf>,
    /// Whether the Delete key can remove it.
    pub removable: bool,
}

/// What is asked or said over the pictures. Nothing else works until it is answered.
#[derive(Clone, PartialEq, Debug)]
enum Notice {
    /// Whether to delete the chosen one, and whether the button that does is lit.
    Ask(bool),
    /// Why it couldn't be deleted.
    Said(String),
}

/// Where the mouse was when it started to go through the pictures.
#[derive(Clone, Copy, Debug)]
struct Drag {
    x: f32,
    at: usize,
    /// How far it moves for each picture to the left, and to the right.
    steps: (f32, f32),
}

/// Deletes a choice, or says why it can't.
type Remove = dyn FnMut(usize) -> Result<(), String>;

/// What to do after a key or a click.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Then {
    Nothing,
    Draw,
    Close,
    Choose(usize),
    Remove(usize),
}

struct Carousel {
    choices: Vec<Choice>,
    /// Those that match the search, as places in `choices`.
    shown: Vec<usize>,
    /// Which of `shown` is in the middle.
    at: usize,
    typed: String,
    drag: Option<Drag>,
    notice: Option<Notice>,
    /// Those that have been deleted, as places in `choices`.
    gone: HashSet<usize>,
}

impl Carousel {
    fn new(choices: Vec<Choice>, chosen: usize) -> Self {
        Self {
            shown: (0..choices.len()).collect(),
            at: chosen.min(choices.len().saturating_sub(1)),
            choices,
            typed: String::new(),
            drag: None,
            notice: None,
            gone: HashSet::new(),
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
        self.drag = None;
        self.at = (self.at as isize + by).rem_euclid(count as isize) as usize;
        Then::Draw
    }

    fn search(&mut self, change: impl FnOnce(&mut String)) -> Then {
        self.drag = None;
        let before = self.chosen();
        change(&mut self.typed);
        let plain = |words: &str| -> String {
            let words = words.to_lowercase();
            words.chars().filter(|c| c.is_alphanumeric()).collect()
        };
        let asked = plain(&self.typed);
        let named: Vec<String> = self.choices.iter().map(|c| plain(&c.name)).collect();
        self.shown = (0..named.len())
            .filter(|i| !self.gone.contains(i) && named[*i].contains(&asked))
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
        match &mut self.notice {
            Some(Notice::Ask(delete)) => {
                match input {
                    Input::Left | Input::Right | Input::Next | Input::Back => *delete = !*delete,
                    Input::Enter => return self.answer(),
                    _ => return Then::Nothing,
                }
                return Then::Draw;
            }
            Some(Notice::Said(_)) if input == Input::Enter => return self.escape(),
            Some(Notice::Said(_)) => return Then::Nothing,
            None => {}
        }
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
        if self.notice.take().is_some() {
            self.drag = None;
            Then::Draw
        } else if self.typed.is_empty() {
            Then::Close
        } else {
            self.search(String::clear)
        }
    }

    /// Ask before deleting the chosen one. Keeping it is lit first.
    fn delete(&mut self) -> Then {
        let removable = self.chosen().is_some_and(|i| self.choices[i].removable);
        if !removable || self.notice.is_some() {
            return Then::Nothing;
        }
        self.notice = Some(Notice::Ask(false));
        Then::Draw
    }

    fn answer(&mut self) -> Then {
        self.drag = None;
        match (self.notice.take(), self.chosen()) {
            (Some(Notice::Ask(true)), Some(one)) => Then::Remove(one),
            _ => Then::Draw,
        }
    }

    /// It has been deleted, or it couldn't be. The one before it is chosen next.
    fn removed(&mut self, one: usize, went: Result<(), String>) {
        if let Err(why) = went {
            self.notice = Some(Notice::Said(why));
            return;
        }
        self.gone.insert(one);
        if let Some(at) = self.shown.iter().position(|i| *i == one) {
            self.shown.remove(at);
            self.at = at.saturating_sub(1);
        }
    }

    /// Where the question is, and its buttons to keep and to delete.
    fn asking((wide, high): (f32, f32)) -> (Area, [Area; 2]) {
        let area = Self::middle_box((wide, high), ASK.1);
        let y = area.foot() - IN - BUTTON.1;
        let delete = Area::new(area.right() - IN - BUTTON.0, y, BUTTON.0, BUTTON.1);
        let keep = Area::new(delete.x - 8. - BUTTON.0, y, BUTTON.0, BUTTON.1);
        (area, [keep, delete])
    }

    fn middle_box((wide, high): (f32, f32), tall: f32) -> Area {
        let across = ASK.0.min(wide - 16.);
        let (x, y) = ((wide - across) / 2., (high - tall) / 2.);
        Area::new(x.round(), y.round(), across, tall)
    }

    /// Level with the pictures a click takes the chosen one, and anywhere else it closes.
    fn click(&mut self, room: (f32, f32), x: f32, y: f32) -> Then {
        match self.notice {
            Some(Notice::Ask(_)) => {
                let (area, buttons) = Self::asking(room);
                if let Some(delete) = buttons.iter().position(|b| b.contains(x, y)) {
                    self.notice = Some(Notice::Ask(delete == 1));
                    return self.answer();
                }
                return if area.contains(x, y) {
                    Then::Nothing
                } else {
                    self.escape()
                };
            }
            Some(Notice::Said(_)) => return self.escape(),
            None => {}
        }
        let cards = self.cards(room);
        let Some((_, middle)) = cards.last() else {
            return Then::Close;
        };
        if y < middle.y || y >= middle.foot() {
            return Then::Close;
        }
        // Before the mouse has moved, what is under it isn't chosen yet.
        let hit = cards.iter().rev().find(|(_, area)| area.contains(x, y));
        match (self.drag, hit) {
            (None, Some((by, _))) if *by != 0 => self.turn(*by),
            (None, None) => Then::Close,
            _ => self.key(Input::Enter),
        }
    }

    /// The mouse moved. Each step along chooses the next picture.
    fn slide(&mut self, room: (f32, f32), x: f32, y: f32) -> Then {
        if self.notice.is_some() {
            return Then::Nothing;
        }
        let level = self.cards(room).last().map(|(_, a)| (a.y, a.foot()));
        let Some((top, foot)) = level else {
            return Then::Nothing;
        };
        if y < top || y >= foot {
            self.drag = None;
            return Then::Nothing;
        }
        let last = self.shown.len() - 1;
        let drag = *self.drag.get_or_insert_with(|| {
            let step = |space: f32, count: usize| match count {
                0 => STEP.1,
                n => (space.max(0.) / n as f32).clamp(STEP.0, STEP.1),
            };
            Drag {
                x,
                at: self.at,
                steps: (
                    step(x - SIDE, self.at),
                    step(room.0 - SIDE - x, last - self.at),
                ),
            }
        });
        let along = |by: f32| by / if by < 0. { drag.steps.0 } else { drag.steps.1 };
        // Where the mouse is, counted in pictures, and how far that is from the chosen one.
        let place = drag.at as f32 + along(x - drag.x);
        let off = place - self.at as f32;
        let stick = STICK / if off < 0. { drag.steps.0 } else { drag.steps.1 };
        if off.abs() <= 0.5 + stick {
            return Then::Nothing;
        }
        let new = place.round().clamp(0., last as f32) as usize;
        if new == self.at {
            return Then::Nothing;
        }
        self.at = new;
        Then::Draw
    }

    /// Where the pictures go, counted from the chosen one. Each is drawn over the ones before it,
    /// so the chosen one is last.
    fn cards(&self, (wide, high): (f32, f32)) -> Vec<(isize, Area)> {
        let count = self.shown.len() as isize;
        if count == 0 {
            return Vec::new();
        }
        let grow = Self::grow((wide, high));
        let [slice, short, over] = [SLICE.0, SLICE.1, OVER].map(|n| (n * grow).round());
        let middle = Self::large((wide, high));
        let y = (middle.y + (middle.high - short) / 2.).round();
        let at = self.at as isize;
        let mut cards = Vec::new();
        for far in (1..=MOST).rev() {
            let along = (far - 1) as f32 * (slice - over);
            let (left, right) = (
                middle.x + over - slice - along,
                middle.right() - over + along,
            );
            if at - far >= 0 && left + slice > 0. {
                cards.push((-far, Area::new(left, y, slice, short)));
            }
            if at + far < count && right < wide {
                cards.push((far, Area::new(right, y, slice, short)));
            }
        }
        cards.push((0, middle));
        cards
    }

    /// Where the chosen one goes.
    fn large((wide, high): (f32, f32)) -> Area {
        let [large, tall] = [LARGE.0, LARGE.1].map(|n| (n * Self::grow((wide, high))).round());
        let [x, y] = [wide - large, high - tall - WORDS].map(|n| (n / 2.).round());
        Area::new(x, y, large, tall)
    }

    /// Smaller than usual on a screen without the room.
    fn grow((wide, high): (f32, f32)) -> f32 {
        let beside = 2. * (SLICE.0 - OVER);
        ((wide - 16.) / (LARGE.0 + beside))
            .min((high - WORDS - 32.) / LARGE.1)
            .clamp(0.1, 1.)
    }

    fn at(&self, by: isize) -> &Choice {
        let at = (self.at as isize + by).rem_euclid(self.shown.len() as isize);
        &self.choices[self.shown[at as usize]]
    }

    #[allow(clippy::too_many_arguments)]
    fn draw(
        &self,
        painter: &mut Painter,
        pictures: &mut Pictures,
        theme: Theme,
        room: (f32, f32),
        scale: f32,
        to: &mut Canvas,
    ) {
        to.bytes.fill(0);
        let cards = self.cards(room);
        let mut pen = Pen {
            theme,
            painter,
            to,
            scale,
        };
        let Some((_, middle)) = cards.last() else {
            let y = (room.1 / 2. - 20.).round();
            let words = if self.typed.is_empty() {
                "Nothing to choose from".into()
            } else {
                format!("Nothing called “{}”", self.typed)
            };
            pen.outlined(0., y, room.0, 40., &words, Size::Title, theme.text);
            return;
        };
        let real = |area: &Area| real(area, scale);
        // The nearest ones soonest.
        let files = cards.iter().rev();
        let files = files.filter_map(|(by, _)| self.at(*by).picture.as_deref());
        pictures.want(files, real(middle).2);
        let lean = LEAN * Self::grow(room) * scale;
        let shade = mix(theme.window, theme.window, 0.);
        for (by, area) in &cards {
            let choice = self.at(*by);
            let (x, y, size) = real(area);
            let live = *by == 0;
            let (line, solid, thick, dim) = if live {
                (theme.accent, 1., 3., 0.)
            } else {
                (theme.text, 0.28, 1., 0.42)
            };
            let file = choice.picture.as_deref();
            let waiting = file.is_some_and(|f| pictures.waiting(f));
            let picture = file.and_then(|f| pictures.get(f, size));
            pen.to.slant(&Slant {
                x,
                y,
                size,
                lean,
                picture,
                shade,
                dim,
                line: mix(line, line, 0.),
                solid,
                thick: (thick * scale).max(1.),
            });
            if live && picture.is_none() && !waiting {
                let words = "This picture can't be shown";
                pen.middle(
                    area.x,
                    area.y,
                    area.wide,
                    area.high,
                    words,
                    Size::Small,
                    theme.quiet,
                );
            }
        }
        let y = middle.foot() + 16.;
        let name = &self.at(0).name;
        pen.outlined(0., y, room.0, 40., name, Size::Title, theme.text);
        if !self.typed.is_empty() {
            pen.outlined(
                0.,
                y + 48.,
                room.0,
                24.,
                &self.typed,
                Size::Normal,
                theme.text,
            );
        }
        match &self.notice {
            Some(Notice::Ask(delete)) => {
                let (area, buttons) = Self::asking(room);
                pen.notice(area);
                let words = format!("Delete {name}?");
                pen.words(
                    area.x + IN,
                    area.y + 16.,
                    LINE,
                    &words,
                    Size::Normal,
                    theme.text,
                );
                for (button, words, lit) in [
                    (buttons[0], "Keep", !delete),
                    (buttons[1], "Delete", *delete),
                ] {
                    let (back, ink) = if lit {
                        (theme.accent, theme.on_accent)
                    } else {
                        (theme.raised, theme.text)
                    };
                    pen.block(button, back);
                    let Area { x, y, wide, high } = button;
                    pen.middle(x, y, wide, high, words, Size::Normal, ink);
                }
            }
            Some(Notice::Said(why)) => {
                let across = Self::middle_box(room, 0.).wide - IN * 2.;
                let lines = pen.lines(why, across);
                let area = Self::middle_box(room, lines.len() as f32 * LINE + IN * 2.);
                pen.notice(area);
                for (n, line) in lines.iter().enumerate() {
                    let y = area.y + IN + n as f32 * LINE;
                    pen.words(area.x + IN, y, LINE, line, Size::Normal, theme.text);
                }
            }
            None => {}
        }
    }
}

/// A picture cut to a leaning shape, with a line round it, in real pixels.
struct Slant<'a> {
    x: i32,
    y: i32,
    size: (u32, u32),
    /// How much further right the top is than the foot.
    lean: f32,
    picture: Option<&'a RgbImage>,
    /// `dim` is from 0, for the picture as it is, to 1, for all `shade`.
    shade: [u8; 3],
    dim: f32,
    line: [u8; 3],
    solid: f32,
    thick: f32,
}

impl Canvas<'_> {
    /// Fade everything towards one colour.
    fn wash(&mut self, [r, g, b]: [u8; 3]) {
        for dot in self.bytes.as_chunks_mut::<4>().0 {
            for (old, new) in dot.iter_mut().zip([b, g, r, 255]) {
                *old = ((u32::from(*old) * 96 + u32::from(new) * 160) >> 8) as u8;
            }
        }
    }

    fn slant(&mut self, s: &Slant) {
        let (wide, high) = (s.size.0 as f32, s.size.1 as f32);
        let dim = (s.dim * 256.) as u32;
        let shade = s.shade.map(|c| u32::from(c) * dim);
        for row in 0..s.size.1 as i32 {
            let y = s.y + row;
            if y < 0 || y >= self.height as i32 {
                continue;
            }
            let down = (row as f32 + 0.5) / high;
            let (left, right) = (s.lean * (1. - down), wide - s.lean * down);
            // How much of a dot is between two places, for a smooth edge.
            let covers =
                |x: f32, from: f32, to: f32| ((x + 1.).min(to) - x.max(from)).clamp(0., 1.);
            let level = covers(row as f32, s.thick, high - s.thick);
            let from = (left.floor() as i32).max(-s.x);
            let to = (right.ceil() as i32).min(self.width as i32 - s.x);
            let photo = s.picture.filter(|p| (row as u32) < p.height());
            let photo = photo.map(|p| {
                let long = p.width() as usize * 3;
                p.as_raw()[row as usize * long..][..long].as_chunks::<3>().0
            });
            let color = |col: i32| {
                let new = photo.and_then(|p| p.get(col as usize));
                new.map_or(s.shade, |new| {
                    std::array::from_fn(|i| {
                        ((u32::from(new[i]) * (256 - dim) + shade[i]) >> 8) as u8
                    })
                })
            };
            // Past the slanted edges, it is all picture and there is nothing to blend.
            let clear = (left + s.thick).ceil() as i32..(right - s.thick).floor() as i32;
            let start = y as usize * self.width as usize;
            for col in from..to {
                if level == 1. && clear.contains(&col) {
                    let [r, g, b] = color(col);
                    let at = (start + (s.x + col) as usize) * 4;
                    self.bytes[at..at + 4].copy_from_slice(&[b, g, r, 255]);
                    continue;
                }
                let x = col as f32;
                let whole = covers(x, left, right);
                let inside = covers(x, left + s.thick, right - s.thick) * level;
                let c = color(col);
                let part = (1. - inside) * s.solid;
                let c = std::array::from_fn(|i| blend(c[i], s.line[i], part));
                self.dot(s.x + col, y, c, (whole * 255.).round() as u8);
            }
        }
    }
}

fn blend(from: u8, to: u8, part: f32) -> u8 {
    let (from, to) = (f32::from(from), f32::from(to));
    (from + (to - from) * part).round() as u8
}

impl Pen<'_, '_> {
    /// An empty box with a line round it. What is behind it fades.
    fn notice(&mut self, a: Area) {
        let shade = self.theme.window;
        self.to.wash(mix(shade, shade, 0.));
        let line = Area::new(a.x - 1., a.y - 1., a.wide + 2., a.high + 2.);
        self.block(line, self.theme.accent);
        self.block(a, shade);
    }

    /// Words cut into lines that are no wider than this.
    fn lines(&mut self, words: &str, wide: f32) -> Vec<String> {
        let mut lines = vec![String::new()];
        for word in words.split_whitespace() {
            let line = lines.last_mut().unwrap();
            let longer = format!("{line} {word}");
            if line.is_empty() {
                *line = word.into();
            } else if self.wide(&longer, Size::Normal) <= wide {
                *line = longer;
            } else {
                lines.push(word.into());
            }
        }
        lines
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

    /// Words in the middle, with an edge so that they can be read over anything.
    #[allow(clippy::too_many_arguments)]
    fn outlined(
        &mut self,
        x: f32,
        y: f32,
        wide: f32,
        high: f32,
        words: &str,
        size: Size,
        ink: Color,
    ) {
        let edge = self.theme.window;
        for (right, down) in [
            (-1., 0.),
            (1., 0.),
            (0., -1.),
            (0., 1.),
            (-1., -1.),
            (1., -1.),
            (-1., 1.),
            (1., 1.),
        ] {
            self.middle(x + right, y + down, wide, high, words, size, edge);
        }
        self.middle(x, y, wide, high, words, size, ink);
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
    /// Where the mouse is.
    mouse: Option<(f32, f32)>,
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
    remove: Box<Remove>,
}

/// An area in the screen's own dots: its corner, and its size.
fn real(area: &Area, scale: f32) -> (i32, i32, (u32, u32)) {
    let [left, top, right, foot] =
        [area.x, area.y, area.right(), area.foot()].map(|n| (n * scale).round() as i32);
    (left, top, ((right - left) as u32, (foot - top) as u32))
}

/// Make the small copies that `carousel` keeps, for every screen there is, so that it has them the
/// first time it opens. Those already in `kept` are left alone, and so are files that aren't
/// pictures. It takes a while: use a thread or a program of its own.
pub fn prepare(
    pictures: impl IntoIterator<Item = PathBuf>,
    kept: &Path,
) -> Result<(), Box<dyn std::error::Error>> {
    let conn = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<Screens>(&conn)?;
    let mut screens = Screens {
        globals: RegistryState::new(&globals),
        outputs: OutputState::new(&globals, &queue.handle()),
    };
    // Once to hear about the screens, and once more for their exact sizes.
    queue.roundtrip(&mut screens)?;
    queue.roundtrip(&mut screens)?;
    let mut sizes: Vec<_> = screens
        .outputs
        .outputs()
        .filter_map(|screen| screens.outputs.info(&screen))
        .filter_map(|screen| {
            let mode = screen.modes.iter().find(|mode| mode.current)?;
            large_on(
                mode.dimensions,
                screen.transform,
                screen.logical_size,
                screen.scale_factor,
            )
        })
        .collect();
    sizes.sort_unstable();
    sizes.dedup();
    for file in pictures {
        for size in &sizes {
            pictures::prepare(&file, *size, kept);
        }
    }
    Ok(())
}

/// How large the chosen picture is on a screen, in its own dots.
fn large_on(
    (mut wide, mut high): (i32, i32),
    turned: Transform,
    room: Option<(i32, i32)>,
    whole: i32,
) -> Option<(u32, u32)> {
    let on_its_side = [
        Transform::_90,
        Transform::_270,
        Transform::Flipped90,
        Transform::Flipped270,
    ];
    if on_its_side.contains(&turned) {
        (wide, high) = (high, wide);
    }
    let whole = whole.max(1);
    let room = room.unwrap_or((wide / whole, high / whole));
    if wide < 1 || high < 1 || room.0 < 1 || room.1 < 1 {
        return None;
    }
    // Wayland counts scales in 120ths.
    let scale = (wide as f32 / room.0 as f32 * 120.).round() / 120.;
    let middle = Carousel::large((room.0 as f32, room.1 as f32));
    Some(real(&middle, scale).2)
}

/// Only to ask what screens there are.
struct Screens {
    globals: RegistryState,
    outputs: OutputState,
}

impl OutputHandler for Screens {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {}
}

impl ProvidesRegistryState for Screens {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.globals
    }
    s::registry_handlers![OutputState];
}

s::delegate_output!(Screens);
s::delegate_registry!(Screens);

/// Show these over the desktop, starting at `chosen`, until one is picked or it is closed.
///
/// `kept` is a folder for small copies of the pictures, so that they show at once next time.
/// `remove` deletes a choice that is `removable`, once they have said yes, or says why it can't. The
/// others keep their numbers. If none are removable, use `|_| Ok(())`.
pub fn carousel(
    theme: Theme,
    painter: Painter,
    choices: Vec<Choice>,
    chosen: usize,
    kept: Option<PathBuf>,
    remove: impl FnMut(usize) -> Result<(), String> + 'static,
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
        mouse: None,
        turned: 0.,
        again: None,
        repeat: None,
        end: None,
        view: Carousel::new(choices, chosen),
        pictures: Pictures::new(kept)?,
        painter,
        theme,
        remove: Box::new(remove),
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
            Then::Remove(one) => {
                let went = (self.remove)(one);
                self.view.removed(one, went);
                self.stale = true;
            }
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
                    self.mouse = Some((x, y));
                    Then::Nothing
                }
                PointerEventKind::Leave { .. } => {
                    self.mouse = None;
                    self.view.drag = None;
                    Then::Nothing
                }
                // It can be told of a move that isn't one, such as when it opens under the mouse.
                PointerEventKind::Motion { .. } if self.mouse.replace((x, y)) != Some((x, y)) => {
                    self.view.slide(room, x, y)
                }
                PointerEventKind::Press { button: 0x110, .. } => self.view.click(room, x, y),
                PointerEventKind::Axis { .. } if self.view.notice.is_some() => Then::Nothing,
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
            Keysym::Delete | Keysym::KP_Delete => {
                let then = self.view.delete();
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
    fn the_mouse_goes_through_them_all() {
        let names: Vec<String> = (0..25).map(|n| n.to_string()).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut c = some(&names);
        c.at = 12;
        let y = c.cards(ROOM).last().unwrap().1.y + 9.;
        assert_eq!(c.slide(ROOM, 960., 5.), Then::Nothing, "above them");
        assert_eq!(c.slide(ROOM, 960., y), Then::Nothing, "where it starts");
        assert_eq!(c.slide(ROOM, 990., y), Then::Nothing);
        assert_eq!(c.slide(ROOM, 1020., y), Then::Draw);
        assert_eq!(c.at, 13);
        // A shake at the halfway line doesn't flicker.
        assert_eq!(c.slide(ROOM, 996., y), Then::Nothing);
        for (x, at) in [(1890., 24), (1919., 24), (30., 0), (960., 12)] {
            c.slide(ROOM, x, y);
            assert_eq!(c.at, at, "at {x}");
        }
        assert_eq!(c.click(ROOM, 100., y), Then::Choose(12));
        assert_eq!(c.click(ROOM, 960., 5.), Then::Close);
        // From where it is now, once a key has moved it on.
        c.key(Input::Right);
        assert_eq!(c.slide(ROOM, 300., y), Then::Nothing);
        assert_eq!(c.at, 13);
        assert_eq!(some(&[]).slide(ROOM, 5., 5.), Then::Nothing);
    }

    #[test]
    fn a_click_before_the_mouse_moves_takes_what_is_under_it() {
        let mut c = some(&["a", "b", "c", "d"]);
        c.at = 1;
        for (by, area) in c.cards(ROOM) {
            let mut c = some(&["a", "b", "c", "d"]);
            c.at = 1;
            // The side away from the middle is the one in sight.
            let x = if by < 0 {
                area.x + 2.
            } else {
                area.right() - 2.
            };
            let then = c.click(ROOM, x, area.y + 200.);
            assert_eq!(then, if by == 0 { Then::Choose(1) } else { Then::Draw });
            assert_eq!(c.at as isize, 1 + by);
        }
        assert_eq!(some(&["a"]).click(ROOM, 5., 500.), Then::Close);
    }

    #[test]
    fn deleting_one_asks_first() {
        let mut c = some(&["a", "b", "ab"]);
        assert_eq!(c.delete(), Then::Nothing, "it can't be removed");
        c.choices[1].removable = true;
        c.at = 1;
        // Enter keeps it, unless Delete is lit, and so does Esc.
        assert_eq!(c.delete(), Then::Draw);
        assert_eq!(c.key(Input::Char('x')), Then::Nothing);
        assert_eq!(c.slide(ROOM, 300., 500.), Then::Nothing);
        assert_eq!(c.key(Input::Enter), Then::Draw);
        c.delete();
        assert_eq!(c.escape(), Then::Draw);
        assert_eq!((c.notice.clone(), c.shown.len()), (None, 3));
        // The buttons work, and a click outside keeps it.
        let (_, [keep, delete]) = Carousel::asking(ROOM);
        for (x, y, then) in [
            (keep.x + 5., keep.y + 5., Then::Draw),
            (5., 5., Then::Draw),
            (delete.x + 5., delete.y + 5., Then::Remove(1)),
        ] {
            c.delete();
            assert_eq!(c.click(ROOM, x, y), then);
            assert_eq!(c.notice, None);
        }
        // If it can't be, it says why and nothing has changed.
        c.removed(1, Err("in use".into()));
        assert_eq!(c.key(Input::Enter), Then::Draw);
        assert_eq!((c.chosen(), c.shown.len()), (Some(1), 3));
        c.delete();
        c.key(Input::Right);
        assert_eq!(c.key(Input::Enter), Then::Remove(1));
        c.removed(1, Ok(()));
        assert_eq!(c.chosen(), Some(0), "the one before it");
        c.key(Input::Char('b'));
        assert_eq!(c.shown, [2], "a search doesn't bring it back");
        assert_eq!(c.key(Input::Enter), Then::Choose(2));
    }

    #[test]
    fn everything_fits_on_any_screen() {
        let mut c = some(&["a", "b", "c", "d", "e", "f"]);
        c.at = 2;
        for room in [
            (1024., 600.),
            (1280., 720.),
            (1536., 864.),
            (1920., 1080.),
            (3440., 1440.),
            (1080., 1920.),
        ] {
            let cards = c.cards(room);
            let (_, middle) = *cards.last().unwrap();
            assert!(middle.y >= 0. && middle.x > 0., "{room:?}: {middle:?}");
            assert!(middle.foot() + WORDS <= room.1, "{room:?}: {middle:?}");
            assert!(cards.len() > 2, "{room:?} shows none beside it");
        }
    }

    #[test]
    fn copies_made_ahead_are_the_size_it_asks_for() {
        let (upright, on_side) = (Transform::Normal, Transform::_90);
        for (mode, turned, room, whole, scale) in [
            ((1920, 1080), upright, Some((1920, 1080)), 1, 1.),
            ((1920, 1080), upright, Some((1536, 864)), 2, 1.25),
            ((2560, 1600), upright, Some((1600, 1000)), 2, 1.6),
            ((2560, 1440), on_side, Some((1080, 1920)), 2, 160. / 120.),
            ((3840, 2160), upright, None, 2, 2.),
        ] {
            let (wide, high) = room.unwrap_or((mode.0 / whole, mode.1 / whole));
            let cards = some(&["a", "b", "c"]).cards((wide as f32, high as f32));
            let asked = real(&cards.last().unwrap().1, scale).2;
            assert_eq!(large_on(mode, turned, room, whole), Some(asked), "{mode:?}");
        }
        assert_eq!(large_on((0, 0), upright, None, 1), None);
    }

    /// Draw it with no desktop, at a few scales, to be sure that nothing is off the edge.
    #[test]
    fn it_draws_at_any_scale() {
        let mut painter = Painter::new("JetBrains Mono", 14., &[]);
        let mut pictures = Pictures::new(None).unwrap();
        let long = "there is something of yours in it, so move that out first. ".repeat(3);
        let notices = [None, Some(Notice::Ask(true)), Some(Notice::Said(long))];
        for (scale, notice) in [1., 1.25, 1.5, 2.].into_iter().zip(notices.iter().cycle()) {
            for typed in ["", "a", "zz"] {
                let mut c = some(&["a", "ab", "c", "d"]);
                c.choices[1].picture = Some("/nowhere.png".into());
                c.search(|t| t.push_str(typed));
                c.notice = notice.clone().filter(|_| c.chosen().is_some());
                let washed = c.notice.is_some();
                let (width, height) = ((1280. * scale) as u32, (720. * scale) as u32);
                let mut bytes = vec![9; (width * height * 4) as usize];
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
                let live = c.cards(room).last().map(|(_, area)| *area);
                // The desktop shows round it, and the picture leans.
                let solid = |x: f32, y: f32| {
                    let at = (y * scale) as usize * width as usize + (x * scale) as usize;
                    bytes[at * 4 + 3]
                };
                assert_eq!(solid(2., 2.) > 0, washed);
                if let Some(a) = live.filter(|_| !washed) {
                    assert_eq!(solid(a.x + a.wide / 2., a.y + a.high / 2.), 255);
                    assert_eq!(solid(a.right() - 2., a.foot() - 2.), 0);
                }
            }
        }
    }
}
