//! Rumble is a native graphical interface toolkit for Wayland desktops.
//!
//! It currently draws bars, pop-ups, a picture chooser and a standalone HUD.
//! A window can show a compact Gristle page. Ordinary native windows, with
//! Rumble's own layout, are not implemented yet. Rumble currently depends on
//! Gristle.
#[cfg(test)]
extern crate self as rumble;

mod carousel;
mod desktop;
mod hud;
mod look;
mod paint;
mod panel;
mod pictures;
mod typing;
mod window;
pub use carousel::{Choice, carousel, prepare};
pub use desktop::run;
pub use hud::{HudApp, HudOptions, Place, Surface, hud};
pub use look::{Area, Hud, Look, Pen, Plain};
pub use paint::{Canvas, Cells, Painter, icon};
pub use panel::{
    Act, Bar, Chart, Day, Fact, Item, MONTH_GRID, Meter, Month, Panel, Row, Size, Week,
};
use std::time::Duration;
pub use window::window;

pub const BAR: f32 = 30.;
pub const ROW: f32 = 22.;
/// Empty space inside a pop-up's edge.
pub const PAD: f32 = 10.;

/// Tint a part of the bar that can be clicked, while the pointer is over it.
pub fn hover(ui: &mut gristle::Ui, part: gristle::Rect, over: Option<(u16, u16)>) {
    if over.is_some_and(|at| part.contains(at.into())) {
        let [r, g, b] = paint::mix(ui.theme.window, ui.theme.quiet, 0.16);
        let tint = gristle::Style::new().bg(gristle::Color::Rgb(r, g, b));
        ui.buf.set_style(part.intersection(ui.buf.area), tint);
    }
}

pub trait App {
    /// `over` is the cell the pointer is on, for `hover`. `here` is whether the pop-up is open
    /// on this bar's screen, as there is a bar on each.
    fn bar(&mut self, ui: &mut gristle::Ui, over: Option<(u16, u16)>, here: bool);
    /// A pop-up made of Gristle's parts.
    fn popup(&mut self, _ui: &mut gristle::Ui) {}
    /// That pop-up's size in cells, while it is open.
    fn open(&self) -> Option<(u16, u16)> {
        None
    }
    fn close(&mut self);
    /// A pop-up made of rows, shown instead of `popup` while there is one.
    fn panel(&self) -> Option<Panel> {
        None
    }
    /// Something was done in the panel.
    fn act(&mut self, _act: Act) {}
    /// Bring facts such as the time up to date, and say how long until it is worth looking again.
    fn tick(&mut self) -> Duration;
}
