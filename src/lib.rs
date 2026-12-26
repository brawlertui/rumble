//! Rumble shows Gristle's parts on the desktop, with no terminal.
mod desktop;
mod paint;
mod panel;
pub use desktop::run;
pub use paint::{Canvas, Cells, Painter, icon};
pub use panel::{Act, Bar, Chart, Day, Fact, Item, Meter, Month, Panel, Row, Size, Week};
use std::time::Duration;

pub const BAR: f32 = 30.;
pub const ROW: f32 = 22.;
/// Empty space inside a pop-up's edge.
pub const PAD: f32 = 10.;

pub trait App {
    fn bar(&mut self, ui: &mut gristle::Ui);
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
