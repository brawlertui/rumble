//! One app that opens in a terminal or in a window, with a choice of looks. It changes nothing on
//! the computer.
//!
//! `cargo run --example sound`, then any of `-- --terminal --hud --theme Nord`
use gristle::{Color, Theme, page, terminal};
use rumble::Painter;

mod screen;

/// Amber on black, like an old screen.
const AMBER: Theme = Theme {
    window: Color::from_u32(0x0b0a08),
    low: Color::from_u32(0x080705),
    raised: Color::from_u32(0x1c1710),
    edge: Color::from_u32(0x4a3818),
    text: Color::from_u32(0xffd9a0),
    soft: Color::from_u32(0xd9a75c),
    quiet: Color::from_u32(0xa88046),
    accent: Color::from_u32(0xffa21f),
    on_accent: Color::from_u32(0x0b0a08),
    chosen: Color::from_u32(0x21190c),
    good: Color::from_u32(0xffa21f),
    fair: Color::from_u32(0xffa21f),
    bad: Color::from_u32(0xff5a36),
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut sound = screen::Sound::default();
    let asked = |word: &str| std::env::args().any(|given| given == word);
    let hud = asked("--hud");
    let mut theme = if hud { AMBER } else { Theme::default() };
    if let Some(name) = std::env::args().skip_while(|word| word != "--theme").nth(1) {
        let Some((_, found)) = Theme::ALL.iter().find(|(known, _)| *known == name) else {
            let names = Theme::ALL.map(|(known, _)| known).join(", ");
            return Err(format!("There is no theme called {name}. There are: {names}").into());
        };
        theme = *found;
    }
    if asked("--terminal") {
        terminal::run(theme, move |ui| {
            if hud {
                ui.page(ui.area(), &page::Hud, &mut sound);
            } else {
                ui.page(ui.area(), &page::Plain::default(), &mut sound);
            }
            false
        })?;
        return Ok(());
    }
    let painter = Painter::new("JetBrains Mono", 14., &[]);
    if hud {
        rumble::window(theme, painter, rumble::Hud, sound)
    } else {
        rumble::window(theme, painter, rumble::Plain::default(), sound)
    }
}
