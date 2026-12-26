//! A control and a look of your own, in a terminal or in a window. It changes nothing on the
//! computer.
//!
//! `cargo run --example mixer`, or `cargo run --example mixer -- --terminal`
use gristle::{Theme, terminal};
use rumble::Painter;

mod mixer;
use mixer::{Mixer, Needles};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let theme = Theme::EVERFOREST;
    let mut mixer = Mixer::default();
    if std::env::args().any(|word| word == "--terminal") {
        terminal::run(theme, move |ui| {
            ui.page(ui.area(), &Needles, &mut mixer);
            false
        })?;
        return Ok(());
    }
    let painter = Painter::new("JetBrains Mono", 14., &[]);
    rumble::window(theme, painter, Needles, mixer)
}
