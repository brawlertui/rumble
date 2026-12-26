//! Rumble shows Gristle's parts on the desktop, with no terminal.
mod desktop;
mod paint;
mod panel;
pub use desktop::run;
pub use paint::{Canvas, Cells, Painter, icon};
pub use panel::{Item, Panel, Row, Size};
use std::time::Duration;

pub const BAR: f32 = 30.;
pub const ROW: f32 = 22.;
/// Empty space inside a pop-up's edge.
pub const PAD: f32 = 10.;

pub trait App {
    fn bar(&mut self, ui: &mut gristle::Ui);
    fn popup(&mut self, ui: &mut gristle::Ui);
    /// The pop-up's size in cells, while it is open.
    fn open(&self) -> Option<(u16, u16)>;
    fn close(&mut self);
    /// A pop-up made of rows, shown instead of `popup` while there is one.
    fn panel(&self) -> Option<Panel> {
        None
    }
    /// A row of the panel was chosen, counting from 0 and leaving out the lines.
    fn picked(&mut self, _row: usize) {}
    /// Bring facts such as the time up to date, and say how long until it is worth looking again.
    fn tick(&mut self) -> Duration;
}
