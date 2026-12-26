//! A pop-up laid out in pixels, with three sizes of text, for what a grid of characters can't do.
use gristle::Input;

/// How big words are.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Size {
    /// Titles, notes and keys.
    Small,
    /// What you can choose.
    Normal,
    /// The one fact a panel is about.
    Large,
}

impl Size {
    pub(crate) const fn pixels(self) -> f32 {
        match self {
            Size::Small => 12.,
            Size::Normal => 14.,
            Size::Large => 34.,
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Row {
    pub icon: Option<char>,
    pub name: String,
    pub note: String,
    /// The letter that chooses this row from anywhere in the panel.
    pub key: Option<char>,
}

impl Row {
    pub fn new(icon: char, name: &str, key: char) -> Self {
        Self {
            icon: Some(icon),
            name: name.into(),
            note: key.to_uppercase().collect(),
            key: Some(key),
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum Item {
    Row(Row),
    /// A thin line between groups.
    Line,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Panel {
    pub title: String,
    pub width: f32,
    pub items: Vec<Item>,
    /// Each key and what it does, along the bottom.
    pub keys: Vec<(String, String)>,
}

pub(crate) const EDGE: f32 = 1.;
pub(crate) const HEAD: f32 = 32.;
pub(crate) const FOOT: f32 = 32.;
pub(crate) const HIGH: f32 = 33.;
pub(crate) const GAP: f32 = 8.;
/// From the panel's edge to its words.
pub(crate) const SIDE: f32 = 16.;

impl Panel {
    pub fn size(&self) -> (f32, f32) {
        let items: f32 = self.items.iter().map(high).sum();
        (self.width, HEAD + GAP + items + GAP + FOOT + EDGE * 2.)
    }

    /// Everything between the title and the keys, with how far down it starts.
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
            Item::Line => None,
        })
    }

    /// Which row is under this point.
    pub fn row_at(&self, x: f32, y: f32) -> Option<usize> {
        if x < 0. || x >= self.width {
            return None;
        }
        self.rows().position(|(top, _)| y >= top && y < top + HIGH)
    }

    /// Move around with the keys. Gives back the row that was picked, if one was.
    pub fn key(&self, chosen: &mut usize, input: Input) -> Option<usize> {
        let count = self.rows().count();
        if count == 0 {
            return None;
        }
        *chosen = (*chosen).min(count - 1);
        match input {
            Input::Down | Input::Next => *chosen = (*chosen + 1) % count,
            Input::Up | Input::Back => *chosen = (*chosen + count - 1) % count,
            Input::Enter | Input::Char(' ') => return Some(*chosen),
            Input::Char(c) => {
                let same = |k: char| k.to_lowercase().eq(c.to_lowercase());
                if let Some(i) = self.rows().position(|(_, row)| row.key.is_some_and(same)) {
                    *chosen = i;
                    return Some(i);
                }
            }
            _ => {}
        }
        None
    }
}

fn high(item: &Item) -> f32 {
    match item {
        Item::Row(_) => HIGH,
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
            keys: Vec::new(),
        }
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
        assert_eq!(p.key(&mut at, Input::Enter), Some(1));
        assert_eq!((p.key(&mut at, Input::Char('L')), at), (Some(0), 0));
        assert_eq!(p.key(&mut at, Input::Char('x')), None);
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
        assert_eq!(p.row_at(20., p.size().1 - 5.), None, "the keys");
    }
}
