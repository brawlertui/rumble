//! Draws a page like the instruments in a 1970s film.
use crate::{Canvas, Painter, Size, paint::rgb};
use gristle::{
    Theme,
    page::{Item, Kind, Page, unlit},
};

/// Wider than this, and a name is too far from what it is set to.
const WIDE: f32 = 760.;
const SIDE: f32 = 28.;
const HEAD: f32 = 84.;
const HEADING: f32 = 52.;
const SLIDER: f32 = 92.;
const ROW: f32 = 34.;
/// Room for a slider's large number.
const NUMBER: f32 = 120.;
/// The title and its line, which stay when the rest is scrolled.
const FIXED: f32 = HEAD - 8.;
/// How many blocks a gauge has: one for every two in a hundred.
const BLOCKS: u16 = 50;

/// Where one control is, and its gauge if it has one: how far across it starts, and its width.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Spot {
    pub y: f32,
    pub high: f32,
    pub gauge: Option<(f32, f32)>,
}

fn sides(width: f32) -> (f32, f32) {
    let wide = width.min(WIDE);
    ((width - wide) / 2., wide)
}

fn high(item: &Item) -> f32 {
    match item {
        Item::Heading(_) => HEADING,
        Item::Control(control) if matches!(control.kind, Kind::Slider(_)) => SLIDER,
        Item::Control(_) => ROW,
    }
}

pub(crate) fn tall(page: &Page) -> f32 {
    HEAD + page.items.iter().map(high).sum::<f32>() + SIDE
}

fn places(page: &Page) -> impl Iterator<Item = (f32, &Item)> {
    let mut y = HEAD;
    page.items.iter().map(move |item| {
        let top = y;
        y += high(item);
        (top, item)
    })
}

pub(crate) fn spots(page: &Page, width: f32) -> Vec<Spot> {
    let (left, wide) = sides(width);
    let controls = places(page).filter_map(|(y, item)| match item {
        Item::Heading(_) => None,
        Item::Control(control) => Some(Spot {
            y,
            high: high(item),
            gauge: matches!(control.kind, Kind::Slider(_))
                .then_some((left + SIDE, wide - SIDE * 2. - NUMBER)),
        }),
    });
    controls.collect()
}

/// How far the page can scroll.
pub(crate) fn spare(page: &Page, high: f32) -> f32 {
    (tall(page) - high).max(0.)
}

/// The place in the whole page that is `y` down the window. Nothing over the title.
pub(crate) fn inside(y: f32, from: f32) -> Option<f32> {
    (y >= FIXED).then_some(y + from)
}

/// Where to scroll to so that a control can be seen, moving no further than needed.
pub(crate) fn follow(page: &Page, chosen: usize, high: f32, from: f32) -> f32 {
    let controls = spots(page, WIDE);
    let Some(spot) = controls.get(chosen) else {
        return from.min(spare(page, high));
    };
    // The first and last bring what is beyond them too.
    if chosen == 0 {
        return 0.;
    }
    if chosen + 1 == controls.len() {
        return spare(page, high);
    }
    // A heading belongs with the control under it.
    let above = places(page).take_while(|(y, _)| *y < spot.y).last();
    let top = match above {
        Some((y, Item::Heading(_))) => y,
        _ => spot.y - 8.,
    };
    from.min(top - FIXED)
        .max(spot.y + spot.high + 8. - high)
        .clamp(0., spare(page, high))
}

impl Painter {
    /// On a canvas shorter than the page, the title stays and the rest is scrolled down by `from`.
    pub(crate) fn hud(
        &mut self,
        page: &Page,
        (chosen, from): (usize, f32),
        width: f32,
        t: &Theme,
        s: f32,
        to: &mut Canvas,
    ) {
        let real = |n: f32| (n * s).round() as u32;
        let (full, head) = (real(tall(page)), real(FIXED));
        if to.height >= full || to.height <= head {
            return self.whole_hud(page, chosen, width, t, s, to);
        }
        let line = to.width as usize * 4;
        let mut bytes = vec![0; line * full as usize];
        let mut all = Canvas {
            bytes: &mut bytes,
            width: to.width,
            height: full,
        };
        all.block(0, 0, to.width, full, rgb(t.window, t.window));
        self.whole_hud(page, chosen, width, t, s, &mut all);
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
        to.block(left, top, wide, long, rgb(t.quiet, t.quiet));
    }

    fn whole_hud(
        &mut self,
        page: &Page,
        chosen: usize,
        width: f32,
        t: &Theme,
        s: f32,
        to: &mut Canvas,
    ) {
        let (left, wide) = sides(width);
        let (from, end) = (left + SIDE, left + wide - SIDE);
        let real = |n: f32| (n * s).round() as u32;
        let block = |to: &mut Canvas, x: f32, y: f32, w: f32, h: f32, c| {
            to.block(real(x), real(y), real(w).max(1), real(h).max(1), rgb(c, c));
        };

        // The title, with a line under it that has a tick for every control.
        let title: String = page
            .title
            .to_uppercase()
            .chars()
            .flat_map(|c| [c, ' '])
            .collect();
        self.words(&title, Size::Normal, t.text, s, (from, 22., 24.), Some(to));
        let count = page.controls().count();
        let place = format!("{:02}/{count:02}", chosen + 1);
        let w = self.words(&place, Size::Normal, t.accent, s, (0., 0., 24.), None);
        let at = (end - w, 22., 24.);
        self.words(&place, Size::Normal, t.accent, s, at, Some(to));
        block(to, from, 54., end - from, 1., t.edge);
        let step = (end - from - 1.) / count.saturating_sub(1).max(1) as f32;
        for i in 0..count {
            let (tick, c) = if i == chosen {
                (9., t.accent)
            } else {
                (5., t.edge)
            };
            block(to, from + step * i as f32, 54., 1., tick, c);
        }

        let mut number = 0;
        for (y, item) in places(page) {
            let control = match item {
                Item::Heading(words) => {
                    let words = words.to_uppercase();
                    let at = (from, y + 18., 20.);
                    let w = self.words(&words, Size::Small, t.quiet, s, at, Some(to));
                    let x = from + w + 12.;
                    block(to, x, y + 28., end - x, 1., t.edge);
                    continue;
                }
                Item::Control(control) => control,
            };
            let live = number == chosen;
            number += 1;
            let high = high(item);
            let slider = matches!(control.kind, Kind::Slider(_));
            // A little space between one slider and the next.
            let lit = if slider { high - 8. } else { high };
            let (x, w) = (from - 14., end - from + 28.);
            if live {
                block(to, x, y, w, lit, t.chosen);
                self.corners(x, y, w, lit, t, s, to);
            }
            let ink = if live { t.text } else { t.soft };
            let name = control.name.to_uppercase();
            if let Kind::Slider(level) = control.kind {
                self.words(&name, Size::Small, ink, s, (from, y + 8., 18.), Some(to));
                self.gauge(
                    (level, live),
                    (from, y + 34., end - from - NUMBER),
                    t,
                    s,
                    to,
                );
                let words = format!("{level:03}");
                let w = self.words(&words, Size::Huge, t.accent, s, (0., 0., 60.), None);
                let at = (end - w, y + 12., 60.);
                self.words(&words, Size::Huge, t.accent, s, at, Some(to));
                continue;
            }
            let w = self.words(&name, Size::Normal, ink, s, (from, y, ROW), Some(to));
            // What it is set to: words in a column of their own, after a lamp.
            let on = matches!(control.kind, Kind::Switch(true) | Kind::Choice(true));
            let note = control.note().to_uppercase();
            let lamp = end - 78.;
            let ink = if on { t.accent } else { t.quiet };
            // The lamp keeps its colour, but small words need more to be read on a lit row.
            let words = if on && live { t.text } else { ink };
            let middle = y + ROW / 2.;
            if on {
                to.glow(
                    real(lamp),
                    real(middle - 4.),
                    real(8.),
                    real(8.),
                    real(7.),
                    rgb(ink, ink),
                );
                block(to, lamp, middle - 4., 8., 8., ink);
            } else if control.kind == Kind::Button {
                let at = (lamp, y, ROW);
                self.words("▸", Size::Normal, ink, s, at, Some(to));
            } else {
                block(to, lamp, middle - 4., 8., 8., ink);
                let inside = if live { t.chosen } else { t.window };
                block(to, lamp + 1., middle - 3., 6., 6., inside);
            }
            self.words(&note, Size::Small, words, s, (lamp + 20., y, ROW), Some(to));
            // Dots lead the eye from the name to the lamp.
            let mut x = from + w + 14.;
            while x < lamp - 12. {
                block(to, x, middle, 2., 1., t.edge);
                x += 8.;
            }
        }
    }

    /// Blocks up to its level, with a scale under them.
    fn gauge(
        &mut self,
        (level, live): (u16, bool),
        (x, y, wide): (f32, f32, f32),
        t: &Theme,
        s: f32,
        to: &mut Canvas,
    ) {
        let real = |n: f32| (n * s).round() as u32;
        let step = wide / f32::from(BLOCKS);
        let lit = (level * BLOCKS + 50) / 100;
        let accent = rgb(t.accent, t.accent);
        let dark = rgb(unlit(t, live), t.edge);
        if lit > 0 {
            let long = real(step * f32::from(lit) - 3.);
            to.glow(real(x), real(y), long, real(18.), real(7.), accent);
        }
        for i in 0..BLOCKS {
            let left = x + step * f32::from(i);
            let c = if i < lit { accent } else { dark };
            to.block(
                real(left),
                real(y),
                real(left + step - 3.) - real(left),
                real(18.),
                c,
            );
        }
        for i in 0..=20u8 {
            let across = x + (wide - 3.) * f32::from(i) / 20.;
            let long = if i % 5 == 0 { 7. } else { 4. };
            let c = rgb(t.quiet, t.quiet);
            to.block(real(across), real(y + 23.), real(1.).max(1), real(long), c);
            if i % 5 == 0 {
                let words = (u16::from(i) * 5).to_string();
                let w = self.words(&words, Size::Small, t.quiet, s, (0., 0., 14.), None);
                let left = (across - w / 2.).clamp(x, x + wide - w);
                self.words(
                    &words,
                    Size::Small,
                    t.quiet,
                    s,
                    (left, y + 31., 14.),
                    Some(to),
                );
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn corners(&self, x: f32, y: f32, w: f32, h: f32, t: &Theme, s: f32, to: &mut Canvas) {
        let real = |n: f32| (n * s).round() as u32;
        let thin = real(2.).max(1);
        let long = real(10.);
        let c = rgb(t.accent, t.accent);
        let (left, right) = (real(x), real(x + w));
        let (top, foot) = (real(y), real(y + h));
        for (x, x2) in [(left, left), (right - long, right - thin)] {
            for (y, y2) in [(top, top), (foot - long, foot - thin)] {
                to.block(x, y2, long, thin, c);
                to.block(x2, y, thin, long, c);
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
