//! Turns a grid of characters into pixels.
use crate::panel::{
    APART, ARROW, BANNER, CROSS, Chart, DAY, DAYS, EDGE, GRID, GUTTER, HEAD, HIGH, Item, LARGE,
    METER, Meter, Month, NAMES, NUMBER, Panel, SIDE, Size, TALL, TURN, WORDS,
};
use cosmic_text::{
    Attrs, Buffer as Text, Color as Ink, Family, FontSystem, Metrics, Shaping, SwashCache, Weight,
};
use gristle::{Buffer, Color, Modifier, Theme};
use resvg::{
    tiny_skia::{Pixmap, Transform},
    usvg,
};
use std::collections::HashMap;

/// Icons are single characters from here up, two cells wide: write one, then a space.
const ICONS: u32 = 0xF0000;

pub const fn icon(index: u32) -> char {
    match char::from_u32(ICONS + index) {
        Some(c) => c,
        None => ' ',
    }
}

/// How big things are, in real pixels, on one screen.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Cells {
    pub scale: f32,
    pub wide: u32,
    pub high: u32,
}

struct Dot {
    x: i32,
    y: i32,
    ink: Ink,
}

pub struct Painter {
    fonts: FontSystem,
    shapes: SwashCache,
    icons: Vec<usvg::Tree>,
    seen: HashMap<(String, bool, u32, u32), Vec<Dot>>,
    font: String,
    size: f32,
    solid: f32,
}

pub struct Canvas<'a> {
    pub bytes: &'a mut [u8],
    pub width: u32,
    pub height: u32,
}

pub(crate) fn rgb(c: Color, or: Color) -> [u8; 3] {
    match (c, or) {
        (Color::Rgb(r, g, b), _) | (_, Color::Rgb(r, g, b)) => [r, g, b],
        _ => [255, 0, 255],
    }
}

impl Canvas<'_> {
    pub(crate) fn dot(&mut self, x: i32, y: i32, c: [u8; 3], alpha: u8) {
        if x < 0 || y < 0 || x as u32 >= self.width || y as u32 >= self.height {
            return;
        }
        let at = (y as usize * self.width as usize + x as usize) * 4;
        let a = u32::from(alpha);
        for (i, new) in [c[2], c[1], c[0]].into_iter().enumerate() {
            let old = u32::from(self.bytes[at + i]);
            self.bytes[at + i] = ((u32::from(new) * a + old * (255 - a) + 127) / 255) as u8;
        }
        let old = u32::from(self.bytes[at + 3]);
        self.bytes[at + 3] = (a + (old * (255 - a) + 127) / 255) as u8;
    }

    pub(crate) fn block(&mut self, x: u32, y: u32, w: u32, h: u32, c: [u8; 3]) {
        self.back(x, y, w, h, c, 1.);
    }

    /// Light around something bright, which fades out `far` dots away.
    pub(crate) fn glow(&mut self, x: u32, y: u32, w: u32, h: u32, far: u32, c: [u8; 3]) {
        let away = |at: u32, from: u32, long: u32| {
            from.saturating_sub(at)
                .max((at + 1).saturating_sub(from + long))
        };
        for row in y.saturating_sub(far)..y + h + far {
            for col in x.saturating_sub(far)..x + w + far {
                let (dx, dy) = (away(col, x, w) as f32, away(row, y, h) as f32);
                let near = 1. - (dx * dx + dy * dy).sqrt() / (far + 1) as f32;
                if near > 0. {
                    self.dot(col as i32, row as i32, c, (near * near * 90.) as u8);
                }
            }
        }
    }

    /// A background, which lets some of what's behind the window through unless `solid` is 1.
    fn back(&mut self, x: u32, y: u32, w: u32, h: u32, c: [u8; 3], solid: f32) {
        // Wayland wants colours already dimmed by how solid they are.
        let [r, g, b, a] = [c[0], c[1], c[2], 255].map(|n| (f32::from(n) * solid).round() as u8);
        for row in y..(y + h).min(self.height) {
            for col in x..(x + w).min(self.width) {
                let at = (row as usize * self.width as usize + col as usize) * 4;
                self.bytes[at..at + 4].copy_from_slice(&[b, g, r, a]);
            }
        }
    }
}

/// A colour part of the way from one to another.
pub(crate) fn mix(from: Color, to: Color, part: f32) -> [u8; 3] {
    let (from, to) = (rgb(from, from), rgb(to, to));
    std::array::from_fn(|i| {
        let (a, b) = (f32::from(from[i]), f32::from(to[i]));
        (a + (b - a) * part).round() as u8
    })
}

impl Canvas<'_> {
    fn edge(&mut self, thin: u32, c: [u8; 3]) {
        let (width, height) = (self.width, self.height);
        self.block(0, 0, width, thin, c);
        self.block(0, height.saturating_sub(thin), width, thin, c);
        self.block(0, 0, thin, height, c);
        self.block(width.saturating_sub(thin), 0, thin, height, c);
    }
}

impl Painter {
    pub fn new(font: &str, size: f32, icons: &[&[u8]]) -> Self {
        let read = |svg: &&[u8]| {
            // Lucide icons say "the current colour". The real colour is put on when drawn.
            let svg = String::from_utf8_lossy(svg).replace("currentColor", "#ffffff");
            usvg::Tree::from_str(&svg, &usvg::Options::default()).expect("a readable icon")
        };
        Self {
            fonts: FontSystem::new(),
            shapes: SwashCache::new(),
            icons: icons.iter().map(read).collect(),
            seen: HashMap::new(),
            font: font.into(),
            size,
            solid: 1.,
        }
    }

    /// How solid backgrounds are, from 0 to 1. Words, icons and lines always stay solid.
    pub fn solid(mut self, solid: f32) -> Self {
        self.solid = solid.clamp(0., 1.);
        self
    }

    /// Fill a canvas with the window background, using the same opacity as a panel.
    pub(crate) fn fill_window(&self, theme: &Theme, to: &mut Canvas) {
        to.back(
            0,
            0,
            to.width,
            to.height,
            rgb(theme.window, theme.window),
            self.solid,
        );
    }

    pub fn cells(&mut self, scale: f32, row: f32) -> Cells {
        let high = (row * scale).round() as u32;
        let text = self.shape("0", false, self.size * scale, high as f32);
        let wide = text
            .layout_runs()
            .next()
            .map_or(self.size * scale * 0.6, |r| r.line_w);
        Cells {
            scale,
            wide: wide.round() as u32,
            high,
        }
    }

    fn shape(&mut self, words: &str, bold: bool, size: f32, high: f32) -> Text {
        let mut text = Text::new(&mut self.fonts, Metrics::new(size, high));
        let weight = if bold { Weight::BOLD } else { Weight::NORMAL };
        let attrs = Attrs::new().family(Family::Name(&self.font)).weight(weight);
        text.set_text(words, &attrs, Shaping::Advanced, None);
        text.shape_until_scroll(&mut self.fonts, false);
        text
    }

    fn dots(&mut self, symbol: &str, bold: bool, cells: Cells) -> &[Dot] {
        let key = (symbol.to_owned(), bold, cells.scale.to_bits(), cells.high);
        if !self.seen.contains_key(&key) {
            let mut dots = Vec::new();
            let n = symbol
                .chars()
                .next()
                .map_or(0, u32::from)
                .wrapping_sub(ICONS) as usize;
            if let Some(tree) = self.icons.get(n) {
                let side = (16. * cells.scale).round() as u32;
                let mut map = Pixmap::new(side, side).expect("an icon has a size");
                let grow = side as f32 / tree.size().width().max(tree.size().height());
                resvg::render(tree, Transform::from_scale(grow, grow), &mut map.as_mut());
                let left = (cells.wide as i32 * 2 - side as i32) / 2;
                let top = (cells.high as i32 - side as i32) / 2;
                for (i, p) in map
                    .pixels()
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| p.alpha() > 0)
                {
                    let (x, y) = (i as i32 % side as i32, i as i32 / side as i32);
                    dots.push(Dot {
                        x: x + left,
                        y: y + top,
                        ink: Ink::rgba(255, 255, 255, p.alpha()),
                    });
                }
            } else {
                let mut text = self.shape(symbol, bold, self.size * cells.scale, cells.high as f32);
                text.draw(
                    &mut self.fonts,
                    &mut self.shapes,
                    Ink::rgb(255, 255, 255),
                    |x, y, _, _, ink| {
                        if ink.a() > 0 {
                            dots.push(Dot { x, y, ink });
                        }
                    },
                );
            }
            self.seen.insert(key.clone(), dots);
        }
        &self.seen[&key]
    }

    /// Words on one line, halfway down a space `high` pixels tall. Gives back how wide they are.
    pub(crate) fn words(
        &mut self,
        words: &str,
        size: Size,
        ink: Color,
        scale: f32,
        at: (f32, f32, f32),
        to: Option<&mut Canvas>,
    ) -> f32 {
        self.heavy(words, size, size == Size::Huge, ink, scale, at, to)
    }

    /// The same, in bold if asked for.
    #[allow(clippy::too_many_arguments)]
    fn heavy(
        &mut self,
        words: &str,
        size: Size,
        bold: bool,
        ink: Color,
        scale: f32,
        (x, y, high): (f32, f32, f32),
        to: Option<&mut Canvas>,
    ) -> f32 {
        let high = (high * scale).round();
        let mut text = self.shape(words, bold, size.pixels() * scale, high);
        let wide = text.layout_runs().map(|r| r.line_w).fold(0., f32::max) / scale;
        if let Some(to) = to {
            let (left, top) = ((x * scale).round() as i32, (y * scale).round() as i32);
            let ink = rgb(ink, ink);
            text.draw(
                &mut self.fonts,
                &mut self.shapes,
                Ink::rgb(ink[0], ink[1], ink[2]),
                |x, y, w, h, c| {
                    for (dx, dy) in
                        (0..h as i32).flat_map(|dy| (0..w as i32).map(move |dx| (dx, dy)))
                    {
                        to.dot(left + x + dx, top + y + dy, [c.r(), c.g(), c.b()], c.a());
                    }
                },
            );
        }
        wide
    }

    /// A chart's bars, and the words around them. Its title is drawn like any other heading.
    fn chart(&mut self, chart: &Chart, wide: f32, y: f32, t: &Theme, s: f32, to: &mut Canvas) {
        let real = |n: f32| (n * s).round() as u32;
        let text = rgb(t.text, t.text);
        let mut small = |words: &str, right: bool, y: f32, to: &mut Canvas| {
            let w = self.words(words, Size::Small, t.quiet, s, (0., 0., 16.), None);
            let x = if right { wide - SIDE - w } else { SIDE };
            self.words(words, Size::Small, t.quiet, s, (x, y, 16.), Some(to));
            x
        };
        if !chart.marked.is_empty() {
            let x = small(&chart.marked, true, y + 25., to) - 18.;
            to.block(real(x), real(y + 33.), real(12.), real(1.).max(1), text);
        }
        let bottom = y + 49. + TALL;
        small(&chart.ends.0, false, bottom + 4., to);
        small(&chart.ends.1, true, bottom + 4., to);

        // Counted in the screen's own dots, so that every square is the same size.
        let pitch = real(4.).max(2);
        let dot = pitch - real(1.).max(1);
        let (left, right, bottom) = (real(SIDE), real(wide - SIDE), real(bottom));
        let each = (right - left + pitch) / chart.bars.len().max(1) as u32;
        let across = (each / pitch).saturating_sub(1).max(1);
        let rows = (real(TALL) / pitch).max(2);
        for (i, bar) in chart.bars.iter().rev().enumerate() {
            // From the right, so that the last bar is always above its words.
            let Some(x) = (right + pitch).checked_sub(each * (i as u32 + 1)) else {
                break;
            };
            let full = bar
                .level
                .map(|n| (n.clamp(0., 1.) * rows as f32).round() as u32);
            for row in 0..full.unwrap_or(1).max(1) {
                let up = row as f32 / (rows - 1) as f32;
                let ink = if up < 0.5 {
                    mix(t.bad, t.fair, up * 2.)
                } else {
                    mix(t.fair, t.good, up * 2. - 1.)
                };
                let c = match bar.level {
                    // One pale row, for a time nothing is known about.
                    None => text,
                    Some(_) if bar.marked || i == 0 => ink,
                    Some(_) => {
                        let [r, g, b] = ink;
                        mix(t.window, Color::Rgb(r, g, b), 0.62)
                    }
                };
                for column in 0..across {
                    let top = bottom - row * pitch - dot;
                    to.block(x + column * pitch, top, dot, dot, c);
                }
            }
            if bar.marked {
                // Joined to the next one, if that is marked too.
                let next = i > 0 && chart.bars[chart.bars.len() - i].marked;
                let long = if next {
                    each
                } else {
                    across * pitch - (pitch - dot)
                };
                to.block(x, bottom + real(2.), long, real(1.).max(1), text);
            }
        }
    }

    /// An icon and very large words, side by side in the middle.
    fn banner(
        &mut self,
        (icon, words): (char, &str),
        wide: f32,
        y: f32,
        t: &Theme,
        s: f32,
        to: &mut Canvas,
    ) {
        let (side, gap) = (44., 20.);
        let words = self.fit(words, Size::Huge, s, wide - SIDE * 2. - side - gap);
        let w = self.words(&words, Size::Huge, t.text, s, (0., 0., BANNER), None);
        let x = (wide - side - gap - w) / 2.;
        let at = (x, y + (BANNER - side) / 2.);
        self.picture(icon, side, t.text, s, at, to);
        let at = (x + side + gap, y, BANNER);
        self.words(&words, Size::Huge, t.text, s, at, Some(to));
    }

    /// A meter as wide as the panel allows, or as wide as the meter asks.
    fn meter(&mut self, panel: &Panel, meter: &Meter, y: f32, t: &Theme, s: f32, to: &mut Canvas) {
        let real = |n: f32| (n * s).round() as u32;
        let (x, span) = panel.meter_span(meter);
        // The note is the reading or status. It keeps its room first.
        let note = self.fit(&meter.note, Size::Small, s, span);
        let note_wide = self.words(&note, Size::Small, t.text, s, (0., 0., METER), None);
        let name_room = (span - note_wide - 12.).max(0.);
        let name = if name_room > 0. {
            self.fit(&meter.name, Size::Small, s, name_room)
        } else {
            String::new()
        };
        let at = (x, y, METER);
        let name_wide = if name.is_empty() {
            0.
        } else {
            self.words(&name, Size::Small, t.quiet, s, at, Some(to))
        };
        let at = (x + span - note_wide, y, METER);
        if !note.is_empty() {
            self.words(&note, Size::Small, t.text, s, at, Some(to));
        }
        let left = x + name_wide + 12.;
        let long = (span - name_wide - note_wide - 24.).max(0.);
        if long <= 0. {
            return;
        }
        let (top, high) = (real(y + METER / 2. - 3.), real(6.));
        match meter.fill() {
            Some(part) => {
                to.block(
                    real(left),
                    top,
                    real(left + long).saturating_sub(real(left)),
                    high,
                    rgb(t.edge, t.edge),
                );
                let end = real(left + long * part);
                to.block(
                    real(left),
                    top,
                    end.saturating_sub(real(left)),
                    high,
                    rgb(t.accent, t.accent),
                );
            }
            None => {
                // A broken track, so unavailable is not only a different colour from zero.
                let mut at = left;
                while at < left + long {
                    let piece = 4f32.min(left + long - at);
                    to.block(
                        real(at),
                        top,
                        real(at + piece).saturating_sub(real(at)),
                        high,
                        rgb(t.quiet, t.quiet),
                    );
                    at += 8.;
                }
            }
        }
    }

    fn month(&mut self, panel: &Panel, month: &Month, y: f32, t: &Theme, s: f32, to: &mut Canvas) {
        let real = |n: f32| (n * s).round() as u32;
        let thin = real(1.).max(1);
        let left = panel.grid();
        let faint = faint(t);
        let mut middle = |words: &str,
                          size,
                          bold,
                          ink,
                          (x, y, wide, high): (f32, f32, f32, f32),
                          to: &mut Canvas| {
            let w = self.heavy(words, size, bold, ink, s, (0., 0., high), None);
            let at = (x + (wide - w) / 2., y, high);
            self.heavy(words, size, bold, ink, s, at, Some(to));
        };

        let day_x = |i: usize| left + NUMBER + GUTTER + i as f32 * (DAY.0 + APART.0);
        let place = (left, y + NAMES, NUMBER, 16.);
        middle(&month.week, Size::Small, false, faint, place, to);
        for (i, name) in month.names.iter().enumerate() {
            let place = (day_x(i), y + NAMES, DAY.0, 16.);
            middle(name, Size::Small, false, t.quiet, place, to);
        }
        let end = y + TURN - 5. - APART.1;
        let x = real(left + NUMBER + GUTTER / 2.);
        to.block(
            x,
            real(y + DAYS),
            thin,
            real(end) - real(y + DAYS),
            rgb(t.edge, t.edge),
        );

        for (i, week) in month.weeks.iter().enumerate() {
            let y = y + DAYS + i as f32 * (DAY.1 + APART.1);
            let place = (left, y, NUMBER, DAY.1);
            middle(
                &week.number.to_string(),
                Size::Small,
                false,
                faint,
                place,
                to,
            );
            for (i, day) in week.days.iter().enumerate() {
                let x = day_x(i);
                if day.today {
                    // Outlined, as nothing here is chosen.
                    let (l, top, r, b) = (real(x), real(y), real(x + DAY.0), real(y + DAY.1));
                    let c = rgb(t.accent, t.accent);
                    to.block(l, top, r - l, thin, c);
                    to.block(l, b - thin, r - l, thin, c);
                    to.block(l, top, thin, b - top, c);
                    to.block(r - thin, top, thin, b - top, c);
                }
                let ink = match day {
                    d if !d.inside => faint,
                    d if d.weekend && !d.today => t.quiet,
                    _ => t.text,
                };
                let place = (x, y, DAY.0, DAY.1);
                middle(
                    &day.number.to_string(),
                    Size::Normal,
                    day.today,
                    ink,
                    place,
                    to,
                );
            }
        }

        let title = month.title.to_uppercase();
        let place = (left, y + TURN, GRID, ARROW);
        middle(&title, Size::Normal, false, t.quiet, place, to);
        for (words, x) in ["‹", "›"].into_iter().zip(panel.arrows()) {
            let place = (x, y + TURN, ARROW, ARROW);
            middle(words, Size::Normal, false, t.text, place, to);
        }
    }

    /// The words, cut short with a "…" if they need more room than there is.
    fn fit(&mut self, words: &str, size: Size, scale: f32, most: f32) -> String {
        // Names come from devices and other apps, and must stay on one line.
        let mut words: String = words
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect();
        let at = (0., 0., HIGH);
        if self.words(&words, size, Color::Reset, scale, at, None) <= most {
            return words;
        }
        while words.pop().is_some() {
            let short = format!("{}…", words.trim_end());
            if self.words(&short, size, Color::Reset, scale, at, None) <= most {
                return short;
            }
        }
        words
    }

    fn picture(
        &self,
        icon: char,
        side: f32,
        ink: Color,
        scale: f32,
        at: (f32, f32),
        to: &mut Canvas,
    ) {
        let Some(tree) = u32::from(icon)
            .checked_sub(ICONS)
            .and_then(|n| self.icons.get(n as usize))
        else {
            return;
        };
        let real = (side * scale).round().max(1.) as u32;
        let mut map = Pixmap::new(real, real).expect("an icon has a size");
        let grow = real as f32 / tree.size().width().max(tree.size().height());
        resvg::render(tree, Transform::from_scale(grow, grow), &mut map.as_mut());
        let (left, top) = ((at.0 * scale).round() as i32, (at.1 * scale).round() as i32);
        for (i, p) in map.pixels().iter().enumerate() {
            let (x, y) = (i as i32 % real as i32, i as i32 / real as i32);
            to.dot(left + x, top + y, rgb(ink, ink), p.alpha());
        }
    }

    /// Draw a panel with one row lit up. The canvas should be the panel's size times the scale.
    ///
    /// On a shorter canvas the title stays, and the rest is scrolled down by `from`.
    pub fn panel(
        &mut self,
        panel: &Panel,
        (chosen, from): (usize, f32),
        theme: &Theme,
        scale: f32,
        to: &mut Canvas,
    ) {
        let real = |n: f32| (n * scale).round() as u32;
        let high = panel.size().1;
        let (full, thin) = (real(high), real(EDGE).max(1));
        // The rows of dots that never scroll: the title with its line, and the bottom edge.
        let (head, foot) = (real(HEAD) + thin, thin);
        if to.height >= full || to.height <= head + foot {
            return self.whole(panel, chosen, theme, scale, to);
        }
        let line = to.width as usize * 4;
        let mut bytes = vec![0; line * full as usize];
        let mut all = Canvas {
            bytes: &mut bytes,
            width: to.width,
            height: full,
        };
        self.whole(panel, chosen, theme, scale, &mut all);
        let spare = full - to.height;
        let from = real(from).min(spare);
        for (y, row) in to.bytes.chunks_exact_mut(line).enumerate() {
            let y = y as u32;
            let y = match y {
                _ if y < head => y,
                _ if y >= to.height - foot => y + spare,
                _ => y + from,
            };
            row.copy_from_slice(&bytes[y as usize * line..][..line]);
        }
        // How much there is, and how far down this is.
        let room = to.height - head - foot;
        let long = (room * room / (room + spare)).max(real(16.)).min(room);
        let top = head + (room - long) * from / spare;
        let wide = real(2.).max(1);
        let left = to.width.saturating_sub(thin + real(2.) + wide);
        to.block(left, top, wide, long, rgb(theme.quiet, theme.quiet));
    }

    fn whole(&mut self, panel: &Panel, chosen: usize, theme: &Theme, scale: f32, to: &mut Canvas) {
        let t = theme;
        let (wide, high) = panel.size();
        let real = |n: f32| (n * scale).round() as u32;
        let thin = real(EDGE).max(1);
        let solid = self.solid;
        // From one place to another, so that neighbours always meet.
        let fill = |to: &mut Canvas, x: f32, y: f32, w: f32, h: f32, c: Color| {
            let (left, top) = (real(x), real(y));
            let (w, h) = (real(x + w) - left, real(y + h) - top);
            to.back(left, top, w, h, rgb(c, c), solid);
        };
        let line = |to: &mut Canvas, y: f32| {
            let (width, c) = (to.width, rgb(t.edge, t.edge));
            to.block(0, real(y), width, thin, c);
        };
        fill(to, 0., 0., wide + 1., high + 1., t.window);
        fill(to, 0., 0., wide, EDGE + HEAD, t.low);
        line(to, HEAD);
        let title = panel.title.to_uppercase();
        self.words(
            &title,
            Size::Small,
            t.quiet,
            scale,
            (SIDE, EDGE, HEAD - EDGE),
            Some(to),
        );

        let mut row_number = 0;
        for (y, item) in panel.places() {
            let row = match item {
                Item::Row(row) => row,
                Item::Line => {
                    line(to, y + 4.);
                    continue;
                }
                Item::Heading(words) | Item::Chart(Chart { title: words, .. }) => {
                    line(to, y + 12.);
                    let words = words.to_uppercase();
                    let at = (SIDE, y + 25., 16.);
                    self.words(&words, Size::Small, t.quiet, scale, at, Some(to));
                    if let Item::Chart(chart) = item {
                        self.chart(chart, wide, y, t, scale, to);
                    }
                    continue;
                }
                Item::Banner(icon, words) => {
                    self.banner((*icon, words), wide, y, t, scale, to);
                    continue;
                }
                Item::Meter(meter) => {
                    self.meter(panel, meter, y, t, scale, to);
                    continue;
                }
                Item::Month(month) => {
                    self.month(panel, month, y, t, scale, to);
                    continue;
                }
                Item::Info(name, note) => {
                    let w = self.words(note, Size::Small, t.quiet, scale, (0., 0., HIGH), None);
                    let name = self.fit(name, Size::Normal, scale, wide - SIDE * 2. - w - 12.);
                    let at = (SIDE, y, HIGH);
                    self.words(&name, Size::Normal, t.text, scale, at, Some(to));
                    let at = (wide - SIDE - w, y, HIGH);
                    self.words(note, Size::Small, t.quiet, scale, at, Some(to));
                    continue;
                }
                Item::Fact(fact) => {
                    let (y, x) = (y + 10., WORDS);
                    let at = (SIDE, y + (LARGE - 28.) / 2.);
                    self.picture(fact.icon, 28., t.text, scale, at, to);
                    let at = (x, y, LARGE);
                    // Long names give way, but leave room for what is beside them.
                    let mut beside = 0f32;
                    for (words, size) in [(&fact.name, Size::Normal), (&fact.note, Size::Small)] {
                        beside = beside.max(self.words(words, size, t.text, scale, at, None));
                    }
                    let most = wide - SIDE - x - beside.min(wide / 3.) - 16.;
                    let large = self.fit(&fact.large, Size::Large, scale, most);
                    let large = self.words(&large, Size::Large, t.text, scale, at, Some(to));
                    let most = wide - SIDE - x - large - 16.;
                    for (words, size, ink, down) in [
                        (&fact.name, Size::Normal, t.text, 0.),
                        (&fact.note, Size::Small, t.quiet, 20.),
                    ] {
                        let words = self.fit(words, size, scale, most);
                        let w = self.words(&words, size, ink, scale, (0., 0., 20.), None);
                        let at = (wide - SIDE - w, y + down, 20.);
                        self.words(&words, size, ink, scale, at, Some(to));
                    }
                    continue;
                }
            };
            let on = row_number == chosen;
            row_number += 1;
            if on {
                fill(to, EDGE, y, wide - EDGE * 2., HIGH, t.chosen);
            }
            let mut x = SIDE;
            if let Some(icon) = row.icon {
                let ink = if on { t.text } else { t.quiet };
                self.picture(icon, 16., ink, scale, (x, y + (HIGH - 16.) / 2.), to);
                x += 26.;
            }
            let w = self.words(&row.note, Size::Small, t.quiet, scale, (0., 0., HIGH), None);
            let track = panel.tracks().find(|t| t.row == Some(row_number - 1));
            let cross = if row.erase { CROSS } else { 0. };
            let end = track.map_or(wide - SIDE - cross - w, |t| t.x);
            let name = self.fit(&row.name, Size::Normal, scale, end - x - 12.);
            let at = (x, y, HIGH);
            self.words(&name, Size::Normal, t.text, scale, at, Some(to));
            self.words(
                &row.note,
                Size::Small,
                t.quiet,
                scale,
                (wide - SIDE - cross - w, y, HIGH),
                Some(to),
            );
            if row.erase {
                let ink = if on { t.text } else { t.quiet };
                let w = self.words("×", Size::Normal, ink, scale, (0., 0., HIGH), None);
                let at = (wide - SIDE - w, y, HIGH);
                self.words("×", Size::Normal, ink, scale, at, Some(to));
            }
        }

        let dim = panel
            .items
            .iter()
            .any(|item| matches!(item, Item::Fact(fact) if fact.dim));
        for track in panel.tracks() {
            let (left, top) = (real(track.x), real(track.y));
            let high = real(track.y + track.high) - top;
            let full = if track.row.is_none() && !dim {
                t.accent
            } else {
                t.quiet
            };
            for (part, c) in [(1., t.edge), (track.level.clamp(0., 1.), full)] {
                let end = real(track.x + track.wide * part);
                to.block(left, top, end - left, high, rgb(c, c));
            }
        }

        to.edge(thin, rgb(t.accent, t.accent));
    }

    /// `edge` draws a thin line around the outside, for pop-ups.
    pub fn paint(
        &mut self,
        grid: &Buffer,
        theme: &Theme,
        cells: Cells,
        from: (u32, u32),
        edge: bool,
        to: &mut Canvas,
    ) {
        let thin = (cells.scale.round() as u32).max(1);
        let (width, height) = (to.width, to.height);
        let back = rgb(theme.window, theme.window);
        to.back(0, 0, width, height, back, self.solid);
        let place = |x: u16, y: u16| {
            (
                from.0 + u32::from(x) * cells.wide,
                from.1 + u32::from(y) * cells.high,
            )
        };
        let area = grid.area;
        // Every background first, so an icon wider than its cell is not cut off by its neighbour.
        for y in 0..area.height {
            let (mut own, mut left) = (0, 0);
            for x in 0..area.width {
                // The cells a wide letter spreads over look like the one it starts in.
                if left == 0 {
                    (own, left) = (x, gristle::wide(grid[(x, y)].symbol()).max(1));
                }
                left -= 1;
                let cell = &grid[(own, y)];
                let (px, py) = place(x, y);
                let back = rgb(cell.bg, theme.window);
                to.back(px, py, cells.wide, cells.high, back, self.solid);
                if cell.modifier.contains(Modifier::UNDERLINED) {
                    let line = (2. * cells.scale).round() as u32;
                    let ink = rgb(cell.underline_color, cell.fg);
                    to.block(px, py + cells.high - line, cells.wide, line, ink);
                }
            }
        }
        for y in 0..area.height {
            for x in 0..area.width {
                let cell = &grid[(x, y)];
                let (px, py) = place(x, y);
                let ink = rgb(cell.fg, theme.text);
                // Lines and blocks are drawn exactly, so they always meet. [left, right, up, down]
                let arms = match cell.symbol() {
                    " " => continue,
                    "─" => [1, 1, 0, 0],
                    "━" => [3, 3, 0, 0],
                    "│" => [0, 0, 1, 1],
                    "┌" => [0, 1, 0, 1],
                    "┐" => [1, 0, 0, 1],
                    "└" => [0, 1, 1, 0],
                    "┘" => [1, 0, 1, 0],
                    "█" => {
                        to.block(px, py, cells.wide, cells.high, ink);
                        continue;
                    }
                    symbol => {
                        for dot in self.dots(symbol, cell.modifier.contains(Modifier::BOLD), cells)
                        {
                            let own = (dot.ink.r(), dot.ink.g(), dot.ink.b()) != (255, 255, 255);
                            let c = if own {
                                [dot.ink.r(), dot.ink.g(), dot.ink.b()]
                            } else {
                                ink
                            };
                            to.dot(px as i32 + dot.x, py as i32 + dot.y, c, dot.ink.a());
                        }
                        continue;
                    }
                };
                let (mx, my) = ((cells.wide - thin) / 2, (cells.high - thin) / 2);
                let [left, right, up, down] = arms.map(|n| n * thin);
                let mid = |n: u32| (cells.high - n) / 2;
                to.block(
                    px,
                    py + mid(left),
                    if left > 0 { mx + thin } else { 0 },
                    left,
                    ink,
                );
                to.block(
                    px + mx,
                    py + mid(right),
                    if right > 0 { cells.wide - mx } else { 0 },
                    right,
                    ink,
                );
                to.block(px + mx, py, up, if up > 0 { my + thin } else { 0 }, ink);
                to.block(
                    px + mx,
                    py + my,
                    down,
                    if down > 0 { cells.high - my } else { 0 },
                    ink,
                );
            }
        }
        if edge {
            to.edge(thin, rgb(theme.edge, theme.edge));
        }
    }
}

/// Fainter than `quiet`, but never too faint to read.
fn faint(t: &Theme) -> Color {
    let shades = (12..20).map(|n| mix(t.window, t.quiet, n as f32 / 20.));
    let back = rgb(t.window, t.window);
    shades
        .map(|[r, g, b]| Color::Rgb(r, g, b))
        .find(|c| contrast(rgb(*c, *c), back) >= 4.5)
        .unwrap_or(t.quiet)
}

/// How far apart two colours are to the eye, from 1 to 21. Small words need 4.5.
pub(crate) fn contrast(a: [u8; 3], b: [u8; 3]) -> f32 {
    let light = |c: [u8; 3]| {
        let [r, g, b] = c.map(|n| {
            let n = f32::from(n) / 255.;
            if n <= 0.04045 {
                n / 12.92
            } else {
                ((n + 0.055) / 1.055).powf(2.4)
            }
        });
        0.2126 * r + 0.7152 * g + 0.0722 * b + 0.05
    };
    let (a, b) = (light(a), light(b));
    a.max(b) / a.min(b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gristle::{Rect, Style};

    #[test]
    fn blocks_fill_their_cell_and_lines_meet() {
        let theme = Theme::default();
        let mut grid = Buffer::empty(Rect::new(0, 0, 3, 1));
        grid.set_string(0, 0, "█──", Style::new().fg(theme.accent));
        let cells = Cells {
            scale: 1.5,
            wide: 9,
            high: 20,
        };
        let mut bytes = vec![0; 27 * 20 * 4];
        let mut to = Canvas {
            bytes: &mut bytes,
            width: 27,
            height: 20,
        };
        Painter::new("monospace", 14., &[]).paint(&grid, &theme, cells, (0, 0), false, &mut to);
        let [r, g, b] = rgb(theme.accent, theme.accent);
        let lit = |x: usize, y: usize| bytes[(y * 27 + x) * 4..][..4] == [b, g, r, 255];
        assert!(
            (0..20).all(|y| (0..9).all(|x| lit(x, y))),
            "the block has no gaps"
        );
        assert!(
            (9..27).all(|x| (0..20).any(|y| lit(x, y))),
            "the line has no gaps"
        );
        assert!(!lit(10, 0) && !lit(10, 19), "and it stays thin");
    }

    #[test]
    fn a_wide_letter_keeps_its_background() {
        let theme = Theme::default();
        let mut grid = Buffer::empty(Rect::new(0, 0, 3, 1));
        let style = Style::new().fg(theme.text).bg(theme.raised);
        grid.set_string(0, 0, "語", style.add_modifier(Modifier::UNDERLINED));
        let cells = Cells {
            scale: 1.,
            wide: 9,
            high: 20,
        };
        let mut bytes = vec![0; 27 * 20 * 4];
        let mut to = Canvas {
            bytes: &mut bytes,
            width: 27,
            height: 20,
        };
        Painter::new("monospace", 14., &[]).paint(&grid, &theme, cells, (0, 0), false, &mut to);
        let is = |x: usize, y: usize, c| {
            let [r, g, b] = rgb(c, c);
            bytes[(y * 27 + x) * 4..][..4] == [b, g, r, 255]
        };
        assert!((0..18).all(|x| is(x, 0, theme.raised)), "both halves");
        assert!((0..18).all(|x| is(x, 19, theme.text)), "one unbroken line");
        assert!(is(18, 0, theme.window) && is(18, 19, theme.window));
    }

    #[test]
    fn faint_words_can_be_read_in_every_theme() {
        assert_eq!(contrast([0; 3], [255; 3]).round(), 21.);
        for (name, t) in Theme::ALL {
            let shade = |c| contrast(rgb(c, c), rgb(t.window, t.window));
            assert!(shade(faint(&t)) >= 4.5, "{name}");
            assert!(shade(faint(&t)) <= shade(t.quiet), "{name}");
        }
    }

    #[test]
    fn only_a_panels_backgrounds_are_see_through() {
        let theme = Theme::default();
        let panel = Panel {
            title: "Title".into(),
            start: 0,
            width: 200.,
            middle: false,
            items: ["One", "Two"]
                .map(|name| Item::Row(crate::Row::new(' ', name, 'x')))
                .into(),
        };
        for scale in [1., 1.25, 1.5, 2.] {
            let (w, h) = panel.size();
            let (width, height) = ((w * scale).round() as u32, (h * scale).round() as u32);
            let mut bytes = vec![0; (width * height * 4) as usize];
            let mut to = Canvas {
                bytes: &mut bytes,
                width,
                height,
            };
            let mut painter = Painter::new("monospace", 14., &[]).solid(0.95);
            painter.panel(&panel, (1, 0.), &theme, scale, &mut to);
            let at = |x: u32, y: u32| &bytes[((y * width + x) * 4) as usize..][..4];
            let y = |n: f32| (n * scale) as u32;
            let [r, g, b] = rgb(theme.accent, theme.accent);
            for (x, y) in [
                (0, 0),
                (width - 1, 0),
                (0, height - 1),
                (width - 1, height - 1),
            ] {
                assert_eq!(at(x, y), [b, g, r, 255], "the edge is solid at {scale}");
            }
            let second = crate::panel::EDGE + HEAD + crate::panel::GAP + HIGH;
            let clear = |c| rgb(c, c).map(|n| (f32::from(n) * 0.95).round() as u8);
            for (y, c) in [
                (y(second - 5.), theme.window),
                (y(second + 5.), theme.chosen),
            ] {
                let [r, g, b] = clear(c);
                assert_eq!(at(width - margin(scale), y), [b, g, r, 242]);
            }
            assert!(bytes.chunks(4).all(|p| p[3] >= 242), "no holes at {scale}");
            assert!(
                bytes.chunks(4).all(|p| p[..3].iter().all(|c| *c <= p[3])),
                "colours are dimmed to match at {scale}"
            );
        }
    }

    #[test]
    fn a_short_panel_keeps_its_title() {
        let theme = Theme::default();
        let panel = Panel {
            title: "Title".into(),
            start: 0,
            width: 200.,
            middle: false,
            items: ["One", "Two", "Three", "Four"]
                .map(|name| Item::Row(crate::Row::new(' ', name, 'x')))
                .into(),
        };
        let mut painter = Painter::new("monospace", 14., &[]).solid(0.95);
        for scale in [1., 1.25, 1.5, 2.] {
            let real = |n: f32| (n * scale).round() as u32;
            let (width, high) = (real(200.), panel.size().1);
            let mut draw = |high: f32, from: f32| {
                let height = real(high);
                let mut bytes = vec![0; (width * height * 4) as usize];
                let mut to = Canvas {
                    bytes: &mut bytes,
                    width,
                    height,
                };
                painter.panel(&panel, (1, from), &theme, scale, &mut to);
                bytes
            };
            let line = width as usize * 4;
            let all = draw(high, 0.);
            let head = real(HEAD) as usize * line;
            for from in [0., 20., 60., 999.] {
                let short = draw(high - 60., from);
                assert_eq!(short[..head], all[..head], "the title at {scale}");
                assert!(short.ends_with(&all[all.len() - line..]), "the edge");
                // Left of the mark that shows how far down this is.
                let y = real(HEAD + 40.) as usize;
                let down = real(from).min(real(high) - real(high - 60.)) as usize;
                let part = line - real(10.) as usize * 4;
                assert_eq!(
                    short[y * line..][..part],
                    all[(y + down) * line..][..part],
                    "scrolled by {from} at {scale}"
                );
            }
        }
    }

    #[test]
    fn a_chart_is_made_of_whole_squares() {
        let t = Theme::default();
        let bar = |level, marked| crate::Bar { level, marked };
        let mut bars = vec![bar(Some(0.5), false); 21];
        bars.extend([bar(None, false), bar(Some(0.), false), bar(Some(1.), true)]);
        let chart = Chart {
            title: String::new(),
            marked: String::new(),
            ends: Default::default(),
            bars,
        };
        for scale in [1., 1.25, 1.5, 2.] {
            let (width, height) = ((412. * scale) as u32, (125. * scale) as u32);
            let mut bytes = vec![0; (width * height * 4) as usize];
            let mut to = Canvas {
                bytes: &mut bytes,
                width,
                height,
            };
            Painter::new("monospace", 14., &[]).chart(&chart, 412., 0., &t, scale, &mut to);
            let lit = |x: u32, y: u32| bytes[((y * width + x) * 4 + 3) as usize] > 0;
            let squares = |from_end: u32| {
                let x = ((412. - SIDE - 16. * from_end as f32 - 10.) * scale) as u32;
                let (top, bottom) = ((49. * scale) as u32, (105. * scale) as u32);
                (top..bottom)
                    .filter(|&y| lit(x, y) && (y + 1 == bottom || !lit(x, y + 1)))
                    .count()
            };
            assert_eq!([0, 1, 2, 3].map(squares), [14, 1, 1, 7], "at {scale}");
        }
    }

    /// A column with nothing written in it.
    fn margin(scale: f32) -> u32 {
        (SIDE / 2. * scale) as u32
    }

    fn meter_panel(width: f32, meter: crate::Meter) -> Panel {
        Panel {
            title: "Status".into(),
            start: 0,
            width,
            middle: false,
            items: vec![Item::Meter(meter)],
        }
    }

    fn draw_meter(panel: &Panel, scale: f32) -> (u32, u32, Vec<u8>) {
        let (w, h) = panel.size();
        let width = (w * scale).round() as u32;
        let height = (h * scale).round() as u32;
        let mut bytes = vec![0; (width * height * 4) as usize];
        let mut to = Canvas {
            bytes: &mut bytes,
            width,
            height,
        };
        Painter::new("monospace", 14., &[]).panel(
            panel,
            (0, 0.),
            &Theme::default(),
            scale,
            &mut to,
        );
        (width, height, bytes)
    }

    fn colour_at(bytes: &[u8], width: u32, x: u32, y: u32) -> [u8; 3] {
        let at = ((y * width + x) * 4) as usize;
        [bytes[at + 2], bytes[at + 1], bytes[at]]
    }

    fn meter_row(panel: &Panel, scale: f32) -> u32 {
        let y = panel.places().next().unwrap().0 + crate::panel::METER / 2.;
        (y * scale).round() as u32
    }

    fn meter_of(panel: &Panel) -> &crate::Meter {
        match &panel.items[0] {
            Item::Meter(meter) => meter,
            _ => unreachable!(),
        }
    }

    fn inner(x: u32, width: u32, scale: f32) -> bool {
        let thin = ((crate::panel::EDGE * scale).round() as u32).max(1);
        x >= thin && x + thin < width
    }

    #[test]
    fn meters_stay_inside_narrow_and_wide_panels() {
        let theme = Theme::default();
        let edge = rgb(theme.edge, theme.edge);
        let accent = rgb(theme.accent, theme.accent);
        for width in [200., 360., 800.] {
            let panel = meter_panel(
                width,
                crate::Meter {
                    name: "CPU".into(),
                    note: "40%".into(),
                    level: Some(0.4),
                    wide: None,
                },
            );
            for scale in [1., 1.25, 1.5, 2.] {
                let (canvas, height, bytes) = draw_meter(&panel, scale);
                let y = meter_row(&panel, scale).min(height - 1);
                let (left, span) = panel.meter_span(meter_of(&panel));
                let from = (left * scale).round() as u32;
                let to = ((left + span) * scale).round() as u32;
                let track = |x: u32| {
                    let c = colour_at(&bytes, canvas, x, y);
                    c == edge || c == accent
                };
                assert!(
                    (0..from)
                        .filter(|&x| inner(x, canvas, scale))
                        .all(|x| !track(x)),
                    "meter ink left of the span at {width} {scale}"
                );
                assert!(
                    (to.min(canvas)..canvas)
                        .filter(|&x| inner(x, canvas, scale))
                        .all(|x| !track(x)),
                    "meter ink right of the span at {width} {scale}"
                );
                assert!(
                    (from..to.min(canvas)).any(|x| colour_at(&bytes, canvas, x, y) == accent),
                    "a known reading fills some of the track at {width} {scale}"
                );
            }
        }
    }

    #[test]
    fn a_calendar_meter_is_drawn_over_the_month() {
        let panel = meter_panel(
            560.,
            crate::Meter {
                name: "2026".into(),
                note: "99%".into(),
                level: Some(0.99),
                wide: Some(crate::MONTH_GRID),
            },
        );
        let (left, wide) = panel.meter_span(meter_of(&panel));
        assert_eq!((left, wide), (panel.grid(), crate::MONTH_GRID));
        let (canvas, height, bytes) = draw_meter(&panel, 1.);
        let y = meter_row(&panel, 1.).min(height - 1);
        let accent = rgb(Theme::default().accent, Theme::default().accent);
        let from = left.round() as u32;
        let to = (left + wide).round() as u32;
        assert!((from..to).any(|x| colour_at(&bytes, canvas, x, y) == accent));
        assert!(
            (0..from)
                .filter(|&x| inner(x, canvas, 1.))
                .all(|x| colour_at(&bytes, canvas, x, y) != accent)
        );
        assert!(
            (to..canvas)
                .filter(|&x| inner(x, canvas, 1.))
                .all(|x| colour_at(&bytes, canvas, x, y) != accent)
        );
    }

    #[test]
    fn zero_and_unavailable_meters_look_different() {
        let known = |level: Option<f32>| {
            meter_panel(
                360.,
                crate::Meter {
                    name: "RAM".into(),
                    note: if level.is_some() {
                        "0%".into()
                    } else {
                        "—".into()
                    },
                    level,
                    wide: None,
                },
            )
        };
        let theme = Theme::default();
        let edge = rgb(theme.edge, theme.edge);
        let quiet = rgb(theme.quiet, theme.quiet);
        let accent = rgb(theme.accent, theme.accent);
        let zero = known(Some(0.));
        let missing = known(None);
        let (width, height, zero_bytes) = draw_meter(&zero, 1.);
        let (_, _, missing_bytes) = draw_meter(&missing, 1.);
        let y = meter_row(&zero, 1.).min(height - 1);
        let (left, span) = zero.meter_span(meter_of(&zero));
        let mid = (left + span / 2.).round() as u32;
        assert_eq!(colour_at(&zero_bytes, width, mid, y), edge, "zero is empty");
        assert_ne!(colour_at(&zero_bytes, width, mid, y), accent);
        assert_ne!(zero_bytes, missing_bytes);
        let from = (left + span * 0.35).round() as u32;
        let to = (left + span * 0.65).round() as u32;
        let track_xs = |bytes: &[u8], colour| {
            (from..to)
                .filter(|&x| colour_at(bytes, width, x, y) == colour)
                .collect::<Vec<_>>()
        };
        let zero_track = track_xs(&zero_bytes, edge);
        assert!(
            zero_track.windows(2).all(|pair| pair[1] == pair[0] + 1),
            "zero keeps a solid track"
        );
        let broken = track_xs(&missing_bytes, quiet);
        assert!(
            broken.windows(2).any(|pair| pair[1] > pair[0] + 1),
            "unavailable uses a broken track, not only another colour"
        );
    }

    #[test]
    fn invalid_and_out_of_range_meters_stay_on_the_track() {
        let theme = Theme::default();
        let accent = rgb(theme.accent, theme.accent);
        let quiet = rgb(theme.quiet, theme.quiet);
        let edge = rgb(theme.edge, theme.edge);
        for (level, filled) in [
            (Some(f32::NAN), false),
            (Some(f32::INFINITY), false),
            (Some(-2.), false),
            (Some(4.), true),
        ] {
            let panel = meter_panel(
                320.,
                crate::Meter {
                    name: "Disk".into(),
                    note: "n".into(),
                    level,
                    wide: Some(180.),
                },
            );
            let (width, height, bytes) = draw_meter(&panel, 1.);
            let y = meter_row(&panel, 1.).min(height - 1);
            let (left, span) = panel.meter_span(meter_of(&panel));
            let from = left.round() as u32;
            let to = (left + span).round() as u32;
            let ink: Vec<_> = (0..width)
                .filter(|&x| inner(x, width, 1.))
                .filter(|&x| {
                    let c = colour_at(&bytes, width, x, y);
                    c == accent || c == quiet || c == edge
                })
                .collect();
            assert!(ink.iter().all(|&x| x >= from && x < to), "{level:?}");
            let mid = (left + span / 2.).round() as u32;
            if filled {
                assert_eq!(colour_at(&bytes, width, mid, y), accent, "{level:?}");
            } else if level.is_some_and(|n| !n.is_finite()) {
                let quiet_xs: Vec<_> = ((left + span * 0.35).round() as u32
                    ..(left + span * 0.65).round() as u32)
                    .filter(|&x| colour_at(&bytes, width, x, y) == quiet)
                    .collect();
                assert!(
                    quiet_xs.windows(2).any(|pair| pair[1] > pair[0] + 1),
                    "{level:?} is a broken track"
                );
            } else {
                assert_eq!(colour_at(&bytes, width, mid, y), edge, "{level:?}");
            }
        }
    }

    fn ink_range(
        bytes: &[u8],
        width: u32,
        height: u32,
        y: u32,
        colour: [u8; 3],
    ) -> Option<(u32, u32)> {
        let top = y.saturating_sub(8);
        let foot = (y + 8).min(height.saturating_sub(1));
        let xs: Vec<_> = (0..width)
            .filter(|&x| (top..=foot).any(|row| colour_at(bytes, width, x, row) == colour))
            .collect();
        Some((*xs.first()?, *xs.last()?))
    }

    #[test]
    fn long_meter_words_do_not_overlap_when_the_meter_is_narrow() {
        let theme = Theme::default();
        let name_ink = rgb(theme.quiet, theme.quiet);
        let note_ink = rgb(theme.text, theme.text);
        for scale in [1., 1.25, 1.5, 2.] {
            for level in [Some(0.4), None] {
                let panel = meter_panel(
                    180.,
                    crate::Meter {
                        name: "Processor load average over fifteen minutes".into(),
                        note: "Unavailable".into(),
                        level,
                        wide: None,
                    },
                );
                let (width, height, bytes) = draw_meter(&panel, scale);
                let y = meter_row(&panel, scale).min(height - 1);
                let name = ink_range(&bytes, width, height, y, name_ink);
                let note =
                    ink_range(&bytes, width, height, y, note_ink).expect("the status note is kept");
                if let Some((_, name_end)) = name {
                    assert!(
                        name_end < note.0,
                        "name and note overlap at {scale}: {name:?} {note:?}"
                    );
                }
                let (left, span) = panel.meter_span(meter_of(&panel));
                let from = (left * scale).round() as u32;
                let to = ((left + span) * scale).round() as u32;
                assert!(
                    note.0 >= from && note.1 < to,
                    "note stays in the meter at {scale}"
                );
            }
        }
    }

    #[test]
    fn a_narrow_meter_keeps_the_note_before_the_name() {
        let theme = Theme::default();
        let note_ink = rgb(theme.text, theme.text);
        for scale in [1., 1.25, 1.5, 2.] {
            let short = meter_panel(
                160.,
                crate::Meter {
                    name: String::new(),
                    note: "82%".into(),
                    level: Some(0.82),
                    wide: None,
                },
            );
            let crowded = meter_panel(
                160.,
                crate::Meter {
                    name: "A very long meter name that cannot fit beside the reading".into(),
                    note: "82%".into(),
                    level: Some(0.82),
                    wide: None,
                },
            );
            let (width, height, short_bytes) = draw_meter(&short, scale);
            let (_, _, crowded_bytes) = draw_meter(&crowded, scale);
            let y = meter_row(&short, scale).min(height - 1);
            let short_note =
                ink_range(&short_bytes, width, height, y, note_ink).expect("short note");
            let crowded_note =
                ink_range(&crowded_bytes, width, height, y, note_ink).expect("crowded note");
            assert_eq!(
                short_note.1 - short_note.0,
                crowded_note.1 - crowded_note.0,
                "the reading keeps its width at {scale}"
            );
        }
    }
}
