//! A text box to try typing in, in any language. Nothing you type is kept.
//!
//! `cargo run --example typing`
use gristle::{Rect, Theme, Ui, line};
use rumble::{App, Painter};
use std::time::Duration;

struct Typing {
    open: bool,
    words: [String; 2],
}

impl App for Typing {
    fn bar(&mut self, ui: &mut Ui, _: Option<(u16, u16)>, _: bool) {
        let all = ui.area();
        let side = Rect {
            x: all.right().saturating_sub(8),
            width: 8,
            ..all
        };
        self.open ^= ui.tab(side, "Type", self.open);
    }
    fn popup(&mut self, ui: &mut Ui) {
        let all = ui.area();
        let quiet = ui.theme.quiet;
        for (i, name) in ["Name", "Another"].iter().enumerate() {
            let top = i as u16 * 4;
            ui.text(line(all, top), name, quiet);
            let part = Rect {
                y: all.y + top + 1,
                height: 3,
                ..all
            };
            if ui.field(part.intersection(all), &mut self.words[i]) {
                println!("{} {:?}", i + 1, self.words[i]);
            }
        }
    }
    fn open(&self) -> Option<(u16, u16)> {
        self.open.then_some((36, 8))
    }
    fn close(&mut self) {
        self.open = false;
    }
    fn tick(&mut self) -> Duration {
        Duration::from_secs(60)
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let app = Typing {
        open: true,
        words: Default::default(),
    };
    rumble::run(
        Theme::default(),
        Painter::new("JetBrains Mono", 14., &[]),
        app,
    )
}
