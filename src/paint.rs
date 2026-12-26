//! Turns a grid of characters into pixels.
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
}

pub struct Canvas<'a> {
    pub bytes: &'a mut [u8],
    pub width: u32,
    pub height: u32,
}

fn rgb(c: Color, or: Color) -> [u8; 3] {
    match (c, or) {
        (Color::Rgb(r, g, b), _) | (_, Color::Rgb(r, g, b)) => [r, g, b],
        _ => [255, 0, 255],
    }
}

impl Canvas<'_> {
    fn dot(&mut self, x: i32, y: i32, c: [u8; 3], alpha: u8) {
        if x < 0 || y < 0 || x as u32 >= self.width || y as u32 >= self.height {
            return;
        }
        let at = (y as usize * self.width as usize + x as usize) * 4;
        let a = u32::from(alpha);
        for (i, new) in [c[2], c[1], c[0]].into_iter().enumerate() {
            let old = u32::from(self.bytes[at + i]);
            self.bytes[at + i] = ((u32::from(new) * a + old * (255 - a) + 127) / 255) as u8;
        }
        self.bytes[at + 3] = 255;
    }

    fn block(&mut self, x: u32, y: u32, w: u32, h: u32, c: [u8; 3]) {
        for row in y..(y + h).min(self.height) {
            for col in x..(x + w).min(self.width) {
                let at = (row as usize * self.width as usize + col as usize) * 4;
                self.bytes[at..at + 4].copy_from_slice(&[c[2], c[1], c[0], 255]);
            }
        }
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
        }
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
        to.block(0, 0, width, height, rgb(theme.window, theme.window));
        let place = |x: u16, y: u16| {
            (
                from.0 + u32::from(x) * cells.wide,
                from.1 + u32::from(y) * cells.high,
            )
        };
        let area = grid.area;
        // Every background first, so an icon wider than its cell is not cut off by its neighbour.
        for y in 0..area.height {
            for x in 0..area.width {
                let (px, py) = place(x, y);
                to.block(
                    px,
                    py,
                    cells.wide,
                    cells.high,
                    rgb(grid[(x, y)].bg, theme.window),
                );
            }
        }
        for y in 0..area.height {
            for x in 0..area.width {
                let cell = &grid[(x, y)];
                let (px, py) = place(x, y);
                let ink = rgb(cell.fg, theme.text);
                if cell.modifier.contains(Modifier::UNDERLINED) {
                    let line = (2. * cells.scale).round() as u32;
                    to.block(
                        px,
                        py + cells.high - line,
                        cells.wide,
                        line,
                        rgb(cell.underline_color, cell.fg),
                    );
                }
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
                    "▎" => {
                        to.block(px, py, (2. * cells.scale).round() as u32, cells.high, ink);
                        continue;
                    }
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
            let c = rgb(theme.edge, theme.edge);
            to.block(0, 0, width, thin, c);
            to.block(0, height - thin, width, thin, c);
            to.block(0, 0, thin, height, c);
            to.block(width - thin, 0, thin, height, c);
        }
    }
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
}
