//! A mixer with a control and a look that are neither Gristle's nor Rumble's.
use gristle::{
    Input, Rect, Ui, line,
    page::{self, Change, Control, Item, Kind, Page, Screen},
};
use rumble::{Area, Pen, Size};

#[derive(Debug, PartialEq)]
pub struct Mixer {
    level: u16,
    /// From 0, all on the left, to 100, all on the right.
    balance: u16,
    muted: bool,
}

impl Default for Mixer {
    fn default() -> Self {
        Self {
            level: 65,
            balance: 50,
            muted: false,
        }
    }
}

impl Screen for Mixer {
    fn page(&self) -> Page {
        Page::new("Mixer")
            .control("level", "Level", Kind::Slider(self.level))
            .control("balance", "Balance", Kind::Own(self.balance))
            .control("muted", "Mute", Kind::Switch(self.muted))
    }

    fn change(&mut self, id: &str, change: Change) {
        match (id, change) {
            ("level", Change::Level(level)) => self.level = level,
            ("muted", Change::On(on)) => self.muted = on,
            // Balance is our own, so what its keys and the pointer do is up to us.
            ("balance", Change::Key(Input::Left)) => self.balance = self.balance.saturating_sub(5),
            ("balance", Change::Key(Input::Right)) => self.balance = (self.balance + 5).min(100),
            ("balance", Change::Key(Input::Char('c'))) => self.balance = 50,
            ("balance", Change::At(across, _)) => self.balance = (across * 100.).round() as u16,
            _ => {}
        }
    }
}

/// The HUD, but with a needle for the level and a scale for the balance.
#[derive(Clone, Copy)]
pub struct Needles;

/// In a terminal.
impl page::Look for Needles {
    fn width(&self) -> u16 {
        page::Hud.width()
    }
    fn head(&self) -> u16 {
        page::Hud.head()
    }
    fn title(&self, ui: &mut Ui, r: Rect, page: &Page, chosen: Option<usize>) {
        page::Hud.title(ui, r, page, chosen);
    }
    fn rows(&self, item: &Item) -> (u16, u16) {
        match item {
            Item::Control(control) if matches!(control.kind, Kind::Own(_)) => (3, 1),
            _ => page::Hud.rows(item),
        }
    }
    fn track(&self, r: Rect, control: &Control) -> Rect {
        match control.kind {
            Kind::Own(_) => Rect {
                x: r.x + 2,
                width: r.width.saturating_sub(4),
                ..line(r, 1)
            },
            _ => page::Hud.track(r, control),
        }
    }
    fn item(&self, ui: &mut Ui, r: Rect, item: &Item, live: bool) {
        let t = ui.theme;
        let Item::Control(control) = item else {
            return page::Hud.item(ui, r, item, live);
        };
        let Kind::Own(balance) = control.kind else {
            return page::Hud.item(ui, r, item, live);
        };
        if live {
            ui.fill(r, t.chosen);
            ui.brackets(r);
        }
        let track = self.track(r, control);
        let last = track.width.saturating_sub(1);
        let at = |part: u16| Rect {
            x: track.x + (last * part + 50) / 100,
            width: 1.min(track.width),
            ..track
        };
        let words = Rect { y: r.y, ..track };
        ui.text(words, "BALANCE", if live { t.text } else { t.soft });
        ui.text(track, &"─".repeat(track.width.into()), t.edge);
        ui.text(at(50), "┼", t.quiet);
        ui.text(at(balance), "█", t.accent);
        let under = line(r, 2).intersection(Rect {
            y: r.y,
            height: r.height,
            ..track
        });
        ui.text(under, "L", t.quiet);
        ui.text_right(under, "R", t.quiet);
    }
}

/// In a window.
impl rumble::Look for Needles {
    fn width(&self) -> f32 {
        rumble::Hud.width()
    }
    fn head(&self) -> f32 {
        rumble::Hud.head()
    }
    fn title(&self, pen: &mut Pen, area: Area, page: &Page, chosen: usize) {
        rumble::Hud.title(pen, area, page, chosen);
    }
    fn high(&self, item: &Item) -> (f32, f32) {
        let Item::Control(control) = item else {
            return rumble::Hud.high(item);
        };
        match control.kind {
            Kind::Slider(_) => (190., 8.),
            Kind::Own(_) => (76., 8.),
            _ => rumble::Hud.high(item),
        }
    }
    fn track(&self, a: Area, control: &Control) -> Area {
        match control.kind {
            Kind::Slider(_) => Area::new(a.x + a.wide / 2. - 150., a.y, 300., a.high),
            Kind::Own(_) => Area::new(a.x + 28., a.y + 34., a.wide - 56., 16.),
            _ => a,
        }
    }
    fn item(&self, pen: &mut Pen, a: Area, item: &Item, live: bool) {
        let t = pen.theme;
        let Item::Control(control) = item else {
            return rumble::Hud.item(pen, a, item, live);
        };
        let track = rumble::Look::track(self, a, control);
        if live && !matches!(control.kind, Kind::Switch(_)) {
            let lit = Area::new(a.x + 14., a.y, a.wide - 28., a.high);
            pen.block(lit, t.chosen);
            pen.brackets(lit);
        }
        let ink = if live { t.text } else { t.soft };
        let name = control.name.to_uppercase();
        match control.kind {
            Kind::Slider(level) => {
                pen.words(a.x + 28., a.y + 8., 18., &name, Size::Small, ink);
                // An arc of marks, and a needle, each made of small blocks.
                let (x, y) = (track.x + 150., a.y + 160.);
                let place = |part: f32, far: f32| {
                    let turn = (180. + 180. * part).to_radians();
                    (x + turn.cos() * far, y + turn.sin() * far)
                };
                for i in 0..=50u8 {
                    let long = if i % 5 == 0 { 12 } else { 6 };
                    let on = u16::from(i) * 2 <= level;
                    for d in 0..long {
                        let (x, y) = place(f32::from(i) / 50., 130. - f32::from(d as u8));
                        let c = if on { t.accent } else { t.edge };
                        pen.block(Area::new(x - 1., y - 1., 2., 2.), c);
                    }
                }
                for d in 0..112u8 {
                    let (x, y) = place(f32::from(level) / 100., f32::from(d));
                    pen.block(Area::new(x - 1., y - 1., 2., 2.), t.text);
                }
                pen.block(Area::new(x - 5., y - 5., 10., 10.), t.accent);
                let number = format!("{level:03}");
                let right = a.right() - 28.;
                pen.words_right(right, a.y + 118., 60., &number, Size::Huge, t.accent);
            }
            Kind::Own(balance) => {
                pen.words(a.x + 28., a.y + 8., 18., &name, Size::Small, ink);
                pen.block(Area::new(track.x, track.y + 8., track.wide, 1.), t.quiet);
                for i in 0..=20u8 {
                    let long = if i % 10 == 0 { 12. } else { 6. };
                    let x = track.x + (track.wide - 1.) * f32::from(i) / 20.;
                    pen.block(Area::new(x, track.y + 8. - long / 2., 1., long), t.quiet);
                }
                let x = track.x + track.wide * f32::from(balance) / 100.;
                let mark = Area::new(x - 3., track.y, 6., 16.);
                pen.glow(mark, 7., t.accent);
                pen.block(mark, t.accent);
                pen.words(track.x, a.y + 54., 14., "L", Size::Small, t.quiet);
                pen.words_right(track.right(), a.y + 54., 14., "R", Size::Small, t.quiet);
            }
            _ => rumble::Hud.item(pen, a, item, live),
        }
    }
}
