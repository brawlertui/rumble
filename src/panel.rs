//! A pop-up laid out in pixels, with three sizes of text, for what a grid of characters can't do.
use gristle::Input;

/// How big words are.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Size {
    /// Titles and notes.
    Small,
    /// What you can choose.
    Normal,
    /// The name of the picture that is chosen. Always bold.
    Title,
    /// The one fact a panel is about.
    Large,
    /// The one fact in a panel that is about nothing else. Always bold.
    Huge,
}

impl Size {
    pub(crate) const fn pixels(self) -> f32 {
        match self {
            Size::Small => 12.,
            Size::Normal => 14.,
            Size::Title => 24.,
            Size::Large => 34.,
            Size::Huge => 48.,
        }
    }
}

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Row {
    pub icon: Option<char>,
    pub name: String,
    pub note: String,
    /// The letter that chooses this row from anywhere in the panel.
    pub key: Option<char>,
    /// How full its slider is, from 0 to 1, if it has one.
    pub level: Option<f32>,
    /// Show a cross, for getting rid of just this one. Delete does it too.
    pub erase: bool,
}

impl Row {
    pub fn new(icon: char, name: &str, key: char) -> Self {
        Self {
            icon: Some(icon),
            name: name.into(),
            note: key.to_uppercase().collect(),
            key: Some(key),
            ..Self::default()
        }
    }
}

/// The one thing a panel is about, in large words.
#[derive(Clone, PartialEq, Debug)]
pub struct Fact {
    pub icon: char,
    pub large: String,
    pub name: String,
    pub note: String,
    /// How full its slider is, from 0 to 1, if it has one.
    pub level: Option<f32>,
    /// Show the slider without colour, for something that is switched off.
    pub dim: bool,
}

/// One bar for each stretch of time, up to now.
#[derive(Clone, PartialEq, Debug)]
pub struct Chart {
    pub title: String,
    /// What a line under a bar means.
    pub marked: String,
    /// Words under the first bar and the last.
    pub ends: (String, String),
    pub bars: Vec<Bar>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Bar {
    /// How tall, from 0 to 1, or nothing if it isn't known.
    pub level: Option<f32>,
    pub marked: bool,
}

/// A thin bar showing how much of something has gone, which can't be moved.
///
/// `level` used to be a plain `f32` from 0 to 1. It is now optional, so a
/// missing reading can stay missing. `wide` is new: leave it out to fill the
/// panel, or set it when a meter must match something else, such as a month.
#[derive(Clone, PartialEq, Debug)]
pub struct Meter {
    pub name: String,
    pub note: String,
    /// From 0 to 1 when the reading is known. `None` means unavailable.
    /// A finite value outside that range is drawn at the nearer end.
    /// `NaN` and infinity count as unavailable.
    /// The caller supplies the note: Rumble does not invent "0%" or
    /// "Unavailable". Use words that still make sense if colour is hard to see.
    pub level: Option<f32>,
    /// How wide the meter is, in pixels. `None` fills the panel between its
    /// side margins. A width larger than the panel is cut to fit.
    /// A month-aligned meter uses [`MONTH_GRID`].
    pub wide: Option<f32>,
}

impl Meter {
    /// Known fill from 0 to 1, or none if the reading is unavailable or not a
    /// finite number. Zero is a known empty reading, not unavailable.
    pub fn fill(&self) -> Option<f32> {
        self.level
            .filter(|n| n.is_finite())
            .map(|n| n.clamp(0., 1.))
    }
}

/// One month as a grid of days, with arrows under it that turn to another.
#[derive(Clone, PartialEq, Debug)]
pub struct Month {
    pub title: String,
    /// What to call the numbers of the weeks, and then each day, in the order they are shown.
    pub week: String,
    pub names: [String; 7],
    /// Always six, so that nothing jumps when the month changes.
    pub weeks: [Week; 6],
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Week {
    pub number: u8,
    pub days: [Day; 7],
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Day {
    pub number: u8,
    /// Whether it belongs to this month, and not the one before or after.
    pub inside: bool,
    pub weekend: bool,
    pub today: bool,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Item {
    Fact(Fact),
    /// An icon and very large words, in the middle. Clicking them is `Act::Home`.
    Banner(char, String),
    Meter(Meter),
    /// The arrow keys turn it, so a panel with one should have no rows.
    Month(Box<Month>),
    /// A line, and small words saying what comes next.
    Heading(String),
    Chart(Chart),
    /// A name and a fact about it, which can't be chosen.
    Info(String, String),
    Row(Row),
    /// A thin line between groups.
    Line,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Panel {
    pub title: String,
    pub width: f32,
    pub items: Vec<Item>,
    /// The row that is lit when the panel opens.
    pub start: usize,
    /// Open in the middle of the screen's top edge, and not at the right.
    pub middle: bool,
}

/// What someone did in a panel. Rows count from 0 and leave out everything else.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Act {
    Picked(usize),
    /// Get rid of this row, which has `erase`.
    Erased(usize),
    /// The fact's large icon was clicked.
    Icon,
    /// A row's slider moved, or the fact's when there is no row. From 0 to 1.
    Slid(Option<usize>, f32),
    /// Turn to the month this many along, or back.
    Months(i32),
    /// Go back to where the panel began, such as today.
    Home,
    /// A letter that belongs to no row.
    Letter(char),
    /// Tab, for the panel after this one, and Shift+Tab, for the one before.
    Next,
    Back,
}

/// A slider, and where it is.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Track {
    pub row: Option<usize>,
    pub x: f32,
    pub y: f32,
    pub wide: f32,
    pub high: f32,
    pub level: f32,
}

impl Track {
    /// How full it would be with its end at `x`.
    pub fn at(&self, x: f32) -> f32 {
        ((x - self.x) / self.wide).clamp(0., 1.)
    }
}

/// How far one press of a key or one click of a wheel goes.
pub(crate) const STEP: f32 = 0.05;
/// A slider in a row, and the room for the words after it.
const TRACK: f32 = 120.;
const AFTER: f32 = 44.;
pub(crate) const LARGE: f32 = 40.;
/// Where a fact's large words start, after its icon.
pub(crate) const WORDS: f32 = SIDE + 42.;
/// A row's cross, and the space before it.
pub(crate) const CROSS: f32 = 22.;
/// How tall a chart's tallest bar is.
pub(crate) const TALL: f32 = 56.;
const HEADING: f32 = 49.;
pub(crate) const BANNER: f32 = 76.;
pub(crate) const METER: f32 = 48.;
/// A month: the week's number, a gap with a line down it, then the days.
pub(crate) const NUMBER: f32 = 32.;
pub(crate) const GUTTER: f32 = 18.;
pub(crate) const DAY: (f32, f32) = (52., 34.);
/// Between one day and the next, across and down.
pub(crate) const APART: (f32, f32) = (2., 3.);
pub(crate) const GRID: f32 = NUMBER + GUTTER + DAY.0 * 7. + APART.0 * 6.;
/// How wide a month is, including week numbers. A meter over a calendar uses this.
pub const MONTH_GRID: f32 = GRID;
/// How far down the names of the days start, and then the days.
pub(crate) const NAMES: f32 = 18.;
pub(crate) const DAYS: f32 = NAMES + 19.;
/// Each of the arrows either side of the month's name, and how far down they are.
pub(crate) const ARROW: f32 = 28.;
pub(crate) const TURN: f32 = DAYS + (DAY.1 + APART.1) * 6. + 5.;

pub(crate) const EDGE: f32 = 1.;
pub(crate) const HEAD: f32 = 32.;
pub(crate) const HIGH: f32 = 33.;
pub(crate) const GAP: f32 = 8.;
/// From the panel's edge to its words.
pub(crate) const SIDE: f32 = 16.;

impl Panel {
    pub fn size(&self) -> (f32, f32) {
        let items: f32 = self.items.iter().map(high).sum();
        (self.width, HEAD + GAP + items + GAP + EDGE * 2.)
    }

    /// Everything under the title, with how far down it starts.
    pub(crate) fn places(&self) -> impl Iterator<Item = (f32, &Item)> {
        let mut y = EDGE + HEAD + GAP;
        self.items.iter().map(move |item| {
            let top = y;
            y += high(item);
            (top, item)
        })
    }

    fn rows(&self) -> impl Iterator<Item = (f32, &Row)> {
        self.places().filter_map(|(y, item)| match item {
            Item::Row(row) => Some((y, row)),
            _ => None,
        })
    }

    /// The month, if there is one, and how far down it starts.
    pub(crate) fn month(&self) -> Option<(f32, &Month)> {
        self.places().find_map(|(y, item)| match item {
            Item::Month(month) => Some((y, &**month)),
            _ => None,
        })
    }

    /// The left of a month, which is as wide as what goes with it.
    pub(crate) fn grid(&self) -> f32 {
        (self.width - GRID) / 2.
    }

    /// Left and width of a meter, kept inside the panel.
    pub(crate) fn meter_span(&self, meter: &Meter) -> (f32, f32) {
        let panel = self.width.max(0.);
        let content = (panel - SIDE * 2.).max(0.);
        let asked = meter.wide.filter(|wide| wide.is_finite() && *wide > 0.);
        let wide = asked.unwrap_or(content).min(panel);
        let left = if asked.is_some() {
            ((panel - wide) / 2.).max(0.)
        } else {
            SIDE.min(panel)
        };
        (left, wide.min((panel - left).max(0.)))
    }

    /// Where the arrows that turn a month start. Each is wider than what is drawn in it, so they
    /// stick out a little to line up with the month's sides.
    pub(crate) fn arrows(&self) -> [f32; 2] {
        let out = (ARROW - 8.) / 2.;
        [self.grid() - out, self.grid() + GRID + out - ARROW]
    }

    /// What clicking here would do, away from rows and sliders.
    pub(crate) fn act_at(&self, x: f32, y: f32) -> Option<Act> {
        self.places().find_map(|(top, item)| match item {
            Item::Fact(_) => {
                let over = (top..top + 10. + LARGE).contains(&y) && (0. ..WORDS).contains(&x);
                over.then_some(Act::Icon)
            }
            Item::Banner(..) => (y >= top && y < top + BANNER).then_some(Act::Home),
            Item::Month(_) if y >= top + TURN && y < top + TURN + ARROW => self
                .arrows()
                .into_iter()
                .zip([-1, 1])
                .find(|(left, _)| x >= *left && x < left + ARROW)
                .map(|(_, by)| Act::Months(by)),
            _ => None,
        })
    }

    /// The last row, or 0 if there are none.
    pub(crate) fn last(&self) -> usize {
        self.rows().count().saturating_sub(1)
    }

    /// Which row is under this point.
    ///
    /// The point is a place in the whole panel, however much of it is on the screen.
    pub fn row_at(&self, x: f32, y: f32) -> Option<usize> {
        if x < 0. || x >= self.width {
            return None;
        }
        self.rows().position(|(top, _)| y >= top && y < top + HIGH)
    }

    pub(crate) fn erases(&self, row: usize) -> bool {
        self.rows().nth(row).is_some_and(|(_, row)| row.erase)
    }

    /// The row whose cross is under this point, with room around it because it is small.
    pub(crate) fn cross_at(&self, x: f32, y: f32) -> Option<usize> {
        self.row_at(x, y)
            .filter(|row| x >= self.width - SIDE - CROSS && self.erases(*row))
    }

    /// Which row to light once this one has gone: the next, or the one before if it was the last.
    pub(crate) fn after_erasing(&self, row: usize) -> usize {
        if self.erases(row) {
            row
        } else {
            row.saturating_sub(1)
        }
    }

    /// How far the middle can scroll, when only `high` of the panel fits on the screen.
    pub(crate) fn spare(&self, high: f32) -> f32 {
        (self.size().1 - high).max(0.)
    }

    /// The place in the whole panel that is `y` down the screen's part of it, when it has been
    /// scrolled down by `from`. Nothing over the title, which never scrolls.
    pub(crate) fn inside(&self, y: f32, high: f32, from: f32) -> Option<f32> {
        (y >= EDGE + HEAD && y < high - EDGE).then_some(y + from)
    }

    /// Where to scroll to so that a row can be seen, moving no further than needed.
    pub(crate) fn follow(&self, chosen: usize, high: f32, from: f32) -> f32 {
        let spare = self.spare(high);
        let Some((y, _)) = self.rows().nth(chosen) else {
            return from.min(spare);
        };
        // The first and last rows bring what is beyond them too, which no key could reach.
        let from = if chosen == 0 {
            0.
        } else if chosen + 1 == self.rows().count() {
            spare
        } else {
            from
        };
        // A heading belongs with the row under it.
        let above = self.places().take_while(|(top, _)| *top < y).last();
        let top = match above {
            Some((top, Item::Heading(_))) => top,
            _ => y - GAP,
        };
        from.min(top - EDGE - HEAD)
            .max(y + HIGH + GAP + EDGE - high)
            .clamp(0., spare)
    }

    pub(crate) fn tracks(&self) -> impl Iterator<Item = Track> {
        let mut rows = 0;
        self.places().filter_map(move |(top, item)| match item {
            Item::Fact(fact) => fact.level.map(|level| Track {
                row: None,
                x: SIDE,
                y: top + 10. + LARGE + 12.,
                wide: self.width - SIDE * 2.,
                high: 6.,
                level,
            }),
            Item::Row(row) => {
                rows += 1;
                row.level.map(|level| Track {
                    row: Some(rows - 1),
                    x: self.width - SIDE - AFTER - TRACK,
                    y: top + (HIGH - 4.) / 2.,
                    wide: TRACK,
                    high: 4.,
                    level,
                })
            }
            _ => None,
        })
    }

    /// The slider under this point, with room around it because it is thin.
    pub(crate) fn track_at(&self, x: f32, y: f32) -> Option<Track> {
        self.tracks().find(|t| {
            let middle = t.y + t.high / 2.;
            (t.x - 8.0..=t.x + t.wide + 8.).contains(&x) && (y - middle).abs() <= 12.
        })
    }

    /// Move around with the keys. Left and right move the lit row's slider, or else the fact's.
    pub fn key(&self, chosen: &mut usize, input: Input) -> Option<Act> {
        let count = self.rows().count();
        *chosen = (*chosen).min(self.last());
        let slide = |step: f32| {
            let track = self.tracks().find(|t| t.row == Some(*chosen));
            let track = track.or_else(|| self.tracks().find(|t| t.row.is_none()))?;
            // Whole hundredths, so that small errors never add up.
            let level = ((track.level + step) * 100.).round() / 100.;
            Some(Act::Slid(track.row, level.clamp(0., 1.)))
        };
        if self.month().is_some() {
            match input {
                Input::Left => return Some(Act::Months(-1)),
                Input::Right => return Some(Act::Months(1)),
                Input::Up => return Some(Act::Months(-12)),
                Input::Down => return Some(Act::Months(12)),
                Input::Enter | Input::Char(' ') => return Some(Act::Home),
                _ => {}
            }
        }
        match input {
            Input::Left => return slide(-STEP),
            Input::Right => return slide(STEP),
            Input::Next => return Some(Act::Next),
            Input::Back => return Some(Act::Back),
            Input::Erase => return self.erases(*chosen).then_some(Act::Erased(*chosen)),
            Input::Char(c) if c != ' ' => {
                let same = |k: char| k.to_lowercase().eq(c.to_lowercase());
                let row = self.rows().position(|(_, row)| row.key.is_some_and(same));
                let Some(row) = row else {
                    return Some(Act::Letter(c));
                };
                *chosen = row;
                return Some(Act::Picked(row));
            }
            _ if count == 0 => {}
            Input::Down => *chosen = (*chosen + 1) % count,
            Input::Up => *chosen = (*chosen + count - 1) % count,
            Input::Enter | Input::Char(_) => return Some(Act::Picked(*chosen)),
            _ => {}
        }
        None
    }
}

fn high(item: &Item) -> f32 {
    match item {
        Item::Fact(fact) if fact.level.is_some() => 78.,
        Item::Fact(_) => 56.,
        Item::Heading(_) => HEADING,
        Item::Chart(_) => HEADING + TALL + 20.,
        Item::Banner(..) => BANNER,
        Item::Meter(_) => METER,
        Item::Month(_) => TURN + ARROW + 6.,
        Item::Row(_) | Item::Info(..) => HIGH,
        Item::Line => 9.,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn panel() -> Panel {
        Panel {
            title: "Power".into(),
            width: 300.,
            items: vec![
                Item::Row(Row::new(' ', "Lock", 'l')),
                Item::Line,
                Item::Row(Row::new(' ', "Restart", 'r')),
            ],
            start: 0,
            middle: false,
        }
    }

    #[test]
    fn a_month_turns_with_keys_and_clicks() {
        let day = Day {
            number: 1,
            inside: true,
            weekend: false,
            today: false,
        };
        let week = Week {
            number: 1,
            days: [day; 7],
        };
        let p = Panel {
            width: 560.,
            items: vec![
                Item::Banner(' ', "26 December".into()),
                Item::Month(Box::new(Month {
                    title: "December".into(),
                    week: "W".into(),
                    names: Default::default(),
                    weeks: [week; 6],
                })),
            ],
            ..panel()
        };
        for (input, act) in [
            (Input::Left, Act::Months(-1)),
            (Input::Right, Act::Months(1)),
            (Input::Up, Act::Months(-12)),
            (Input::Down, Act::Months(12)),
            (Input::Enter, Act::Home),
            (Input::Char('t'), Act::Letter('t')),
            (Input::Next, Act::Next),
        ] {
            assert_eq!(p.key(&mut 0, input), Some(act));
        }

        let top = p.month().unwrap().0;
        let y = top + TURN + ARROW / 2.;
        let [left, right] = p.arrows().map(|x| x + ARROW / 2.);
        assert_eq!(p.act_at(left, y), Some(Act::Months(-1)));
        assert_eq!(p.act_at(right, y), Some(Act::Months(1)));
        assert_eq!(p.act_at(280., y), None, "the month's name");
        assert_eq!(p.act_at(280., top + DAYS + 5.), None, "a day");
        assert_eq!(p.act_at(280., top - 5.), Some(Act::Home));
        assert!(top + TURN + ARROW <= p.size().1 - EDGE, "it all fits");
    }

    #[test]
    fn keys_move_and_pick() {
        let (p, mut at) = (panel(), 0);
        assert_eq!((p.key(&mut at, Input::Down), at), (None, 1));
        assert_eq!(
            (p.key(&mut at, Input::Down), at),
            (None, 0),
            "round to the top"
        );
        assert_eq!((p.key(&mut at, Input::Up), at), (None, 1));
        assert_eq!(p.key(&mut at, Input::Enter), Some(Act::Picked(1)));
        assert_eq!(
            (p.key(&mut at, Input::Char('L')), at),
            (Some(Act::Picked(0)), 0)
        );
        assert_eq!(p.key(&mut at, Input::Char('x')), Some(Act::Letter('x')));
        assert_eq!(p.key(&mut at, Input::Right), None, "there is no slider");
        assert_eq!((p.key(&mut at, Input::Next), at), (Some(Act::Next), 0));
        assert_eq!((p.key(&mut at, Input::Back), at), (Some(Act::Back), 0));
        at = 9;
        p.key(&mut at, Input::Right);
        assert_eq!(at, 1, "there are fewer rows than before");
    }

    #[test]
    fn the_pointer_finds_rows_and_not_lines() {
        let p = panel();
        let top = EDGE + HEAD + GAP;
        assert_eq!(p.row_at(20., top - 1.), None);
        assert_eq!(p.row_at(20., top), Some(0));
        assert_eq!(p.row_at(20., top + HIGH + 4.), None, "the line");
        assert_eq!(p.row_at(20., top + HIGH + 9.), Some(1));
        assert_eq!(p.row_at(301., top), None);
        assert_eq!(p.row_at(20., p.size().1 - 5.), None, "under the last row");
    }

    #[test]
    fn facts_and_charts_are_never_chosen() {
        let chart = Chart {
            title: "Today".into(),
            marked: String::new(),
            ends: Default::default(),
            bars: Vec::new(),
        };
        let p = Panel {
            items: vec![
                Item::Chart(chart),
                Item::Info("Health".into(), "91%".into()),
                Item::Row(Row::new(' ', "Balanced", 'b')),
            ],
            ..panel()
        };
        let mut at = 0;
        p.key(&mut at, Input::Down);
        assert_eq!(at, 0, "there is only one row");
        let tops: Vec<_> = p.places().map(|(y, _)| y).collect();
        assert_eq!(p.row_at(20., tops[0] + 60.), None);
        assert_eq!(p.row_at(20., tops[1] + 5.), None);
        assert_eq!(p.row_at(20., tops[2] + 5.), Some(0));
    }

    #[test]
    fn one_row_can_be_erased() {
        let message = |name| {
            Item::Row(Row {
                erase: true,
                ..Row::new(' ', name, ' ')
            })
        };
        let clear = || Item::Row(Row::new(' ', "Clear all", 'c'));
        let with = |items| Panel { items, ..panel() };
        let p = with(vec![message("One"), message("Two"), Item::Line, clear()]);
        assert_eq!(p.key(&mut 1, Input::Erase), Some(Act::Erased(1)));
        assert_eq!(p.key(&mut 2, Input::Erase), None, "it has no cross");
        assert_eq!(p.key(&mut 1, Input::Enter), Some(Act::Picked(1)));

        let y = EDGE + HEAD + GAP + HIGH + 5.;
        assert_eq!(p.cross_at(p.width - SIDE - 4., y), Some(1));
        assert_eq!(p.cross_at(p.width / 2., y), None, "its words");
        assert_eq!(p.cross_at(p.width - SIDE - 4., y + HIGH + 9.), None);

        let less = with(vec![message("One"), Item::Line, clear()]);
        assert_eq!(less.after_erasing(0), 0, "the next one moved up");
        assert_eq!(less.after_erasing(1), 0, "never on to Clear all");
        assert_eq!(with(vec![clear()]).after_erasing(0), 0);
    }

    #[test]
    fn a_short_screen_scrolls_to_the_lit_row() {
        let row = |name| Item::Row(Row::new(' ', name, 'x'));
        let p = Panel {
            items: vec![
                Item::Info("Above".into(), String::new()),
                row("One"),
                row("Two"),
                Item::Heading("More".into()),
                row("Three"),
                row("Four"),
                Item::Info("Below".into(), String::new()),
            ],
            ..panel()
        };
        let full = p.size().1;
        assert_eq!(p.spare(full), 0.);
        assert_eq!(p.follow(3, full, 0.), 0., "it all fits");

        let high = full - 100.;
        let tops: Vec<_> = p.rows().map(|(y, _)| y).collect();
        let mut from = 0.;
        for chosen in [0, 1, 2, 3, 2, 1, 0, 3, 0] {
            from = p.follow(chosen, high, from);
            let top = tops[chosen] - from;
            assert!(top >= EDGE + HEAD, "row {chosen} is under the title");
            assert!(top + HIGH <= high - EDGE, "row {chosen} is too low");
            match chosen {
                0 => assert_eq!(from, 0., "what is above can be seen"),
                3 => assert_eq!(from, 100., "what is below can be seen"),
                _ => {}
            }
        }

        assert_eq!(p.inside(5., high, 100.), None, "the title");
        assert_eq!(p.inside(high, high, 100.), None, "below the panel");
        let y = tops[3] - 100. + 5.;
        let there = p.inside(y, high, 100.).unwrap();
        assert_eq!(p.row_at(20., there), Some(3));
    }

    #[test]
    fn sliders_move_with_keys_and_pointer() {
        let row = |name: &str, level| {
            Item::Row(Row {
                level,
                ..Row::new(' ', name, name.chars().next().unwrap())
            })
        };
        let p = Panel {
            items: vec![
                Item::Fact(Fact {
                    icon: ' ',
                    large: "40%".into(),
                    name: String::new(),
                    note: String::new(),
                    level: Some(0.4),
                    dim: false,
                }),
                Item::Heading("Apps".into()),
                row("Speakers", None),
                row("Radio", Some(0.98)),
            ],
            ..panel()
        };
        let (mut first, mut second) = (0, 1);
        let slid = |row, level| Some(Act::Slid(row, level));
        assert_eq!(p.key(&mut first, Input::Right), slid(None, 0.45));
        assert_eq!(p.key(&mut first, Input::Left), slid(None, 0.35));
        assert_eq!(p.key(&mut second, Input::Right), slid(Some(1), 1.));

        let top = p.places().next().unwrap().0;
        assert_eq!(p.act_at(SIDE + 10., top + 20.), Some(Act::Icon));
        assert_eq!(p.act_at(SIDE + 100., top + 20.), None, "the large words");

        let tracks: Vec<_> = p.tracks().collect();
        assert_eq!(tracks.len(), 2);
        for t in tracks {
            let middle = t.x + t.wide / 2.;
            assert_eq!(p.track_at(middle, t.y), Some(t));
            assert_eq!(t.at(middle), 0.5);
            assert_eq!((t.at(-50.), t.at(900.)), (0., 1.));
            assert_eq!(p.row_at(middle, t.y), t.row);
            assert_eq!(p.track_at(middle, t.y + 20.), None);
        }
    }

    fn meter(level: Option<f32>, wide: Option<f32>) -> Meter {
        Meter {
            name: "Year".into(),
            note: "40%".into(),
            level,
            wide,
        }
    }

    fn with_meter(width: f32, meter: Meter) -> Panel {
        Panel {
            title: "Status".into(),
            width,
            items: vec![Item::Meter(meter)],
            start: 0,
            middle: false,
        }
    }

    #[test]
    fn a_meter_fills_a_narrow_or_wide_panel() {
        for width in [200., 360., 800.] {
            let panel = with_meter(width, meter(Some(0.4), None));
            let (left, wide) = panel.meter_span(&meter(Some(0.4), None));
            assert_eq!(left, SIDE, "narrow or wide, the meter starts inside");
            assert_eq!(wide, width - SIDE * 2.);
            assert!(left >= 0. && left + wide <= width);
            assert_eq!(panel.size().0, width);
        }
    }

    #[test]
    fn a_calendar_meter_still_lines_up_with_the_month() {
        let panel = Panel {
            width: 560.,
            items: vec![Item::Meter(meter(Some(0.4), Some(MONTH_GRID)))],
            ..with_meter(560., meter(Some(0.4), Some(MONTH_GRID)))
        };
        assert_eq!(
            panel.meter_span(&meter(Some(0.4), Some(MONTH_GRID))),
            (panel.grid(), MONTH_GRID)
        );
        assert!(panel.grid() >= 0. && panel.grid() + MONTH_GRID <= panel.width);
    }

    #[test]
    fn a_meter_stays_inside_when_its_width_is_wrong() {
        let panel = with_meter(240., meter(Some(0.5), Some(900.)));
        let (left, wide) = panel.meter_span(&meter(Some(0.5), Some(900.)));
        assert_eq!((left, wide), (0., 240.));

        for wide in [Some(f32::NAN), Some(f32::INFINITY), Some(0.), Some(-20.)] {
            let (left, span) = panel.meter_span(&meter(Some(0.5), wide));
            assert_eq!((left, span), (SIDE, 240. - SIDE * 2.), "{wide:?}");
        }
    }

    #[test]
    fn zero_is_not_the_same_as_unavailable() {
        assert_eq!(meter(Some(0.), None).fill(), Some(0.));
        assert_eq!(meter(None, None).fill(), None);
        assert_eq!(meter(Some(f32::NAN), None).fill(), None);
        assert_eq!(meter(Some(f32::INFINITY), None).fill(), None);
        assert_eq!(meter(Some(f32::NEG_INFINITY), None).fill(), None);
        assert_eq!(meter(Some(-0.4), None).fill(), Some(0.));
        assert_eq!(meter(Some(1.7), None).fill(), Some(1.));
        assert_eq!(meter(Some(0.25), None).fill(), Some(0.25));
    }
}
