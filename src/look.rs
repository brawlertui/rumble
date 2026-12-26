//! How a page looks in a window. A look only draws: moving around, clicks and scrolling are done
//! for it.
use crate::{Canvas, Painter, Size, paint::rgb};
use gristle::{
    Color, Theme,
    page::{Control, Item, Kind, Page, unlit},
};

/// A part of the window, before scaling: from the left, from the top, and its size.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Area {
    pub x: f32,
    pub y: f32,
    pub wide: f32,
    pub high: f32,
}

impl Area {
    pub fn new(x: f32, y: f32, wide: f32, high: f32) -> Self {
        Self { x, y, wide, high }
    }
    pub fn right(&self) -> f32 {
        self.x + self.wide
    }
    pub fn foot(&self) -> f32 {
        self.y + self.high
    }
    pub fn contains(&self, x: f32, y: f32) -> bool {
        (self.x..self.right()).contains(&x) && (self.y..self.foot()).contains(&y)
    }
}

/// Draws in a window. Sizes are the same however much the screen is scaled.
pub struct Pen<'a, 'b> {
    pub theme: Theme,
    pub(crate) painter: &'a mut Painter,
    pub(crate) to: &'a mut Canvas<'b>,
    pub(crate) scale: f32,
}

impl Pen<'_, '_> {
    /// Its left, top, right and bottom in real dots. Neighbours always meet.
    fn real(&self, a: Area) -> [u32; 4] {
        [a.x, a.y, a.right(), a.foot()].map(|n| (n * self.scale).round().max(0.) as u32)
    }

    /// Fill an area. However thin it is, some of it always shows.
    pub fn block(&mut self, area: Area, colour: Color) {
        let [left, top, right, foot] = self.real(area);
        let (wide, high) = (right.saturating_sub(left), foot.saturating_sub(top));
        let colour = rgb(colour, colour);
        self.to.block(left, top, wide.max(1), high.max(1), colour);
    }

    /// Light around an area, which fades out this far away. Draw it before what is bright.
    pub fn glow(&mut self, area: Area, far: f32, colour: Color) {
        let [left, top, right, foot] = self.real(area);
        let far = (far * self.scale).round() as u32;
        let (wide, high) = (right.saturating_sub(left), foot.saturating_sub(top));
        self.to
            .glow(left, top, wide, high, far, rgb(colour, colour));
    }

    /// Words in the middle of a line this high. Says how wide they are.
    pub fn words(&mut self, x: f32, y: f32, high: f32, words: &str, size: Size, ink: Color) -> f32 {
        let at = (x, y, high);
        self.painter
            .words(words, size, ink, self.scale, at, Some(self.to))
    }

    /// The same, ending at `right`.
    pub fn words_right(
        &mut self,
        right: f32,
        y: f32,
        high: f32,
        words: &str,
        size: Size,
        ink: Color,
    ) -> f32 {
        let wide = self.wide(words, size);
        self.words(right - wide, y, high, words, size, ink)
    }

    /// How wide words would be.
    pub fn wide(&mut self, words: &str, size: Size) -> f32 {
        let (ink, at) = (self.theme.text, (0., 0., 20.));
        self.painter.words(words, size, ink, self.scale, at, None)
    }

    /// Corners around an area.
    pub fn brackets(&mut self, a: Area) {
        let (c, long, thin) = (self.theme.accent, 10., 2.);
        for (x, x2) in [(a.x, a.x), (a.right() - long, a.right() - thin)] {
            for (y, y2) in [(a.y, a.y), (a.foot() - long, a.foot() - thin)] {
                self.block(Area::new(x, y2, long, thin), c);
                self.block(Area::new(x2, y, thin, long), c);
            }
        }
    }
}

/// How a page is drawn in a window.
///
/// Anything left out is done as [`Plain`] does it. To change one thing about another look, call
/// that look for everything else.
pub trait Look {
    /// The widest it should be. A wider window has space at each side.
    fn width(&self) -> f32 {
        f32::MAX
    }
    /// How tall the title is. It stays when the rest is scrolled.
    fn head(&self) -> f32 {
        Plain::default().head()
    }
    /// How tall an item is, and the space after it.
    fn high(&self, item: &Item) -> (f32, f32) {
        Plain::default().high(item)
    }
    /// Where in a slider's area its track is, so that clicks and drags land on it. The same for a
    /// control of your own.
    fn track(&self, area: Area, control: &Control) -> Area {
        Plain::default().track(area, control)
    }
    /// `chosen` is which control has the keyboard, counting from 0.
    fn title(&self, pen: &mut Pen, area: Area, page: &Page, chosen: usize) {
        Plain::default().title(pen, area, page, chosen);
    }
    /// `live` is whether it has the keyboard.
    fn item(&self, pen: &mut Pen, area: Area, item: &Item, live: bool) {
        Plain::default().item(pen, area, item, live);
    }
}

/// Below the last item.
const FOOT: f32 = 16.;

/// Where everything goes in a window this wide.
pub(crate) struct Places<'a> {
    pub page: &'a Page,
    pub look: &'a dyn Look,
    x: f32,
    wide: f32,
}

impl<'a> Places<'a> {
    pub fn new(page: &'a Page, look: &'a dyn Look, width: f32) -> Self {
        let wide = width.min(look.width());
        let x = (width - wide) / 2.;
        Self {
            page,
            look,
            x,
            wide,
        }
    }

    pub fn items(&self) -> impl Iterator<Item = (Area, &'a Item)> {
        let mut y = self.look.head();
        self.page.items.iter().map(move |item| {
            let (high, gap) = self.look.high(item);
            let area = Area::new(self.x, y, self.wide, high);
            y += high + gap;
            (area, item)
        })
    }

    pub fn controls(&self) -> impl Iterator<Item = (Area, &'a Control)> {
        self.items().filter_map(|(area, item)| match item {
            Item::Control(control) => Some((area, control)),
            Item::Heading(_) => None,
        })
    }

    pub fn tall(&self) -> f32 {
        let items = self.page.items.iter().map(|item| self.look.high(item));
        self.look.head() + items.map(|(high, gap)| high + gap).sum::<f32>() + FOOT
    }

    /// How far the page can scroll.
    pub fn spare(&self, high: f32) -> f32 {
        (self.tall() - high).max(0.)
    }

    /// The place in the whole page that is `y` down the window. Nothing over the title.
    pub fn inside(&self, y: f32, from: f32) -> Option<f32> {
        (y >= self.look.head()).then_some(y + from)
    }

    /// Where to scroll to so that a control can be seen, moving no further than needed.
    pub fn follow(&self, chosen: usize, high: f32, from: f32) -> f32 {
        let spare = self.spare(high);
        let count = self.controls().count();
        let Some((area, _)) = self.controls().nth(chosen) else {
            return from.min(spare);
        };
        // The first and last bring what is beyond them too.
        if chosen == 0 {
            return 0.;
        }
        if chosen + 1 == count {
            return spare;
        }
        // A heading belongs with the control under it.
        let above = self.items().take_while(|(a, _)| a.y < area.y).last();
        let top = match above {
            Some((heading, Item::Heading(_))) => heading.y,
            _ => area.y,
        };
        from.min(top - self.look.head())
            .max(area.foot() + 8. - high)
            .clamp(0., spare)
    }

    /// On a canvas shorter than the page, the title stays and the rest is scrolled down by `from`.
    pub fn draw(
        &self,
        painter: &mut Painter,
        (chosen, from): (usize, f32),
        theme: &Theme,
        scale: f32,
        to: &mut Canvas,
    ) {
        let real = |n: f32| (n * scale).round() as u32;
        let (full, head) = (real(self.tall()), real(self.look.head()));
        if to.height >= full || to.height <= head {
            return self.whole(painter, chosen, theme, scale, to);
        }
        let line = to.width as usize * 4;
        let mut bytes = vec![0; line * full as usize];
        let mut all = Canvas {
            bytes: &mut bytes,
            width: to.width,
            height: full,
        };
        self.whole(painter, chosen, theme, scale, &mut all);
        let spare = full - to.height;
        let from = real(from).min(spare);
        for (y, row) in to.bytes.chunks_exact_mut(line).enumerate() {
            let y = if y as u32 >= head {
                y + from as usize
            } else {
                y
            };
            row.copy_from_slice(&bytes[y * line..][..line]);
        }
        // How much there is, and how far down this is.
        let room = to.height - head;
        let long = (room * room / (room + spare)).max(real(16.)).min(room);
        let top = head + (room - long) * from / spare;
        let wide = real(3.).max(1);
        let left = to.width.saturating_sub(wide * 2);
        to.block(left, top, wide, long, rgb(theme.quiet, theme.quiet));
    }

    fn whole(
        &self,
        painter: &mut Painter,
        chosen: usize,
        theme: &Theme,
        scale: f32,
        to: &mut Canvas,
    ) {
        to.block(0, 0, to.width, to.height, rgb(theme.window, theme.window));
        let mut pen = Pen {
            theme: *theme,
            painter,
            to,
            scale,
        };
        let head = Area::new(self.x, 0., self.wide, self.look.head());
        self.look.title(&mut pen, head, self.page, chosen);
        let mut number = 0;
        for (area, item) in self.items() {
            let control = matches!(item, Item::Control(_));
            self.look
                .item(&mut pen, area, item, control && number == chosen);
            number += usize::from(control);
        }
    }
}

/// One row for each control.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plain {
    /// How tall each row is.
    pub row: f32,
}

impl Default for Plain {
    fn default() -> Self {
        Self { row: 33. }
    }
}

const SIDE: f32 = 16.;

impl Look for Plain {
    fn head(&self) -> f32 {
        41.
    }
    fn high(&self, item: &Item) -> (f32, f32) {
        match item {
            Item::Heading(_) => (49., 0.),
            Item::Control(_) => (self.row, 0.),
        }
    }
    fn track(&self, a: Area, control: &Control) -> Area {
        if !matches!(control.kind, Kind::Slider(_)) {
            return a;
        }
        let (wide, high) = (120., 4.);
        let x = a.right() - SIDE - 44. - wide;
        Area::new(x, a.y + (a.high - high) / 2., wide, high)
    }
    fn title(&self, pen: &mut Pen, a: Area, page: &Page, _: usize) {
        let t = pen.theme;
        pen.block(Area { high: 32., ..a }, t.low);
        pen.block(Area::new(a.x, 32., a.wide, 1.), t.edge);
        let title = page.title.to_uppercase();
        pen.words(a.x + SIDE, 0., 32., &title, Size::Small, t.quiet);
    }
    fn item(&self, pen: &mut Pen, a: Area, item: &Item, live: bool) {
        let t = pen.theme;
        let (left, right) = (a.x + SIDE, a.right() - SIDE);
        let control = match item {
            Item::Heading(words) => {
                pen.block(Area::new(a.x, a.y + 12., a.wide, 1.), t.edge);
                let words = words.to_uppercase();
                pen.words(left, a.y + 25., 16., &words, Size::Small, t.quiet);
                return;
            }
            Item::Control(control) => control,
        };
        if live {
            pen.block(a, t.chosen);
        }
        pen.words(left, a.y, a.high, &control.name, Size::Normal, t.text);
        pen.words_right(right, a.y, a.high, &control.note(), Size::Small, t.quiet);
        if let Kind::Slider(level) = control.kind {
            let track = self.track(a, control);
            pen.block(track, t.edge);
            if level > 0 {
                let wide = track.wide * f32::from(level) / 100.;
                pen.block(Area { wide, ..track }, t.accent);
            }
        }
    }
}

/// Like the instruments in a 1970s film: blocks, scales, brackets and large numbers.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Hud;

/// From the edge to the words, and from the edge to what is lit.
const IN: f32 = 28.;
const LIT: f32 = 14.;
/// How many blocks a gauge has: one for every two in a hundred.
const BLOCKS: u16 = 50;

impl Look for Hud {
    fn width(&self) -> f32 {
        // Wider than this, and a name is too far from what it is set to.
        760.
    }
    fn head(&self) -> f32 {
        84.
    }
    fn high(&self, item: &Item) -> (f32, f32) {
        match item {
            Item::Heading(_) => (52., 0.),
            Item::Control(control) if matches!(control.kind, Kind::Slider(_)) => (84., 8.),
            Item::Control(_) => (34., 0.),
        }
    }
    fn track(&self, a: Area, control: &Control) -> Area {
        if !matches!(control.kind, Kind::Slider(_)) {
            return a;
        }
        Area::new(a.x + IN, a.y + 34., a.wide - IN * 2. - 120., 18.)
    }

    /// The title, with a line under it that has a tick for every control.
    fn title(&self, pen: &mut Pen, a: Area, page: &Page, chosen: usize) {
        let t = pen.theme;
        let (left, right) = (a.x + IN, a.right() - IN);
        let letters = page.title.to_uppercase();
        let title: String = letters.chars().flat_map(|c| [c, ' ']).collect();
        pen.words(left, 22., 24., &title, Size::Normal, t.text);
        let count = page.controls().count();
        let place = format!("{:02}/{count:02}", chosen + 1);
        pen.words_right(right, 22., 24., &place, Size::Normal, t.accent);
        pen.block(Area::new(left, 54., right - left, 1.), t.edge);
        let step = (right - left - 1.) / count.saturating_sub(1).max(1) as f32;
        for i in 0..count {
            let on = i == chosen;
            let (long, c) = if on { (9., t.accent) } else { (5., t.edge) };
            pen.block(Area::new(left + step * i as f32, 54., 1., long), c);
        }
    }

    fn item(&self, pen: &mut Pen, a: Area, item: &Item, live: bool) {
        let t = pen.theme;
        let (left, right) = (a.x + IN, a.right() - IN);
        let control = match item {
            Item::Heading(words) => {
                let words = words.to_uppercase();
                let wide = pen.words(left, a.y + 18., 20., &words, Size::Small, t.quiet);
                let x = left + wide + 12.;
                return pen.block(Area::new(x, a.y + 28., right - x, 1.), t.edge);
            }
            Item::Control(control) => control,
        };
        if live {
            let lit = Area::new(a.x + LIT, a.y, a.wide - LIT * 2., a.high);
            pen.block(lit, t.chosen);
            pen.brackets(lit);
        }
        let ink = if live { t.text } else { t.soft };
        let name = control.name.to_uppercase();
        if let Kind::Slider(level) = control.kind {
            pen.words(left, a.y + 8., 18., &name, Size::Small, ink);
            pen.gauge(self.track(a, control), level, live);
            let number = format!("{level:03}");
            pen.words_right(right, a.y + 12., 60., &number, Size::Huge, t.accent);
            return;
        }
        let wide = pen.words(left, a.y, a.high, &name, Size::Normal, ink);
        // What it is set to: words in a column of their own, after a lamp.
        let on = matches!(control.kind, Kind::Switch(true) | Kind::Choice(true));
        let ink = if on { t.accent } else { t.quiet };
        let middle = a.y + a.high / 2.;
        let lamp = Area::new(right - 78., middle - 4., 8., 8.);
        match control.kind {
            Kind::Button => {
                pen.words(lamp.x, a.y, a.high, "▸", Size::Normal, ink);
            }
            Kind::Own(_) => {}
            _ if on => {
                pen.glow(lamp, 7., ink);
                pen.block(lamp, ink);
            }
            _ => {
                pen.block(lamp, ink);
                let inside = Area::new(lamp.x + 1., lamp.y + 1., 6., 6.);
                pen.block(inside, if live { t.chosen } else { t.window });
            }
        }
        // The lamp keeps its colour, but small words need more to be read on a lit row.
        let ink = if on && live { t.text } else { ink };
        let note = control.note().to_uppercase();
        pen.words(lamp.x + 20., a.y, a.high, &note, Size::Small, ink);
        // Dots lead the eye from the name to the lamp.
        let mut x = left + wide + 14.;
        while x < lamp.x - 12. {
            pen.block(Area::new(x, middle, 2., 1.), t.edge);
            x += 8.;
        }
    }
}

impl Pen<'_, '_> {
    /// Blocks up to a level from 0 to 100, with a scale under them.
    pub fn gauge(&mut self, a: Area, level: u16, live: bool) {
        let t = self.theme;
        let step = a.wide / f32::from(BLOCKS);
        let lit = (level.min(100) * BLOCKS + 50) / 100;
        if lit > 0 {
            let wide = step * f32::from(lit) - 3.;
            self.glow(Area { wide, ..a }, 7., t.accent);
        }
        let dark = unlit(&t, live);
        for i in 0..BLOCKS {
            let block = Area::new(a.x + step * f32::from(i), a.y, step - 3., a.high);
            self.block(block, if i < lit { t.accent } else { dark });
        }
        let foot = a.foot();
        for i in 0..=20u8 {
            let across = a.x + (a.wide - 3.) * f32::from(i) / 20.;
            let long = if i % 5 == 0 { 7. } else { 4. };
            self.block(Area::new(across, foot + 5., 1., long), t.quiet);
            if i % 5 == 0 {
                let words = (u16::from(i) * 5).to_string();
                let wide = self.wide(&words, Size::Small);
                let x = (across - wide / 2.).clamp(a.x, (a.right() - wide).max(a.x));
                self.words(x, foot + 13., 14., &words, Size::Small, t.quiet);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paint::contrast;

    #[test]
    fn it_can_be_read_in_every_theme() {
        for (name, t) in Theme::ALL {
            let far = |a, b| contrast(rgb(a, a), rgb(b, b));
            for (words, ground) in [
                (t.text, t.window),
                (t.soft, t.window),
                (t.quiet, t.window),
                (t.accent, t.window),
                (t.text, t.chosen),
                (t.quiet, t.chosen),
            ] {
                assert!(far(words, ground) >= 4.5, "{name}: {words} on {ground}");
            }
            assert!(far(t.accent, t.chosen) >= 3., "{name}: the large number");
            for live in [false, true] {
                let dark = unlit(&t, live);
                assert!(far(t.accent, dark) >= 2., "{name}: lit or not, {live}");
            }
        }
    }
}
