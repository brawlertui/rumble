//! A bar with a pop-up. Only the clock is real, and nothing on the computer is changed.
//!
//! Show it: `cargo run --example bar`
//! Or draw it into picture files, with no desktop: `cargo run --example bar -- FOLDER SCALE`
use gristle::{Buffer, Memory, Rect, Theme, Ui, frame, line};
use rumble::{App, BAR, Canvas, PAD, Painter, ROW, icon};
use std::time::Duration;

macro_rules! icons {
    ($($name:literal),*) => { [$(include_bytes!(concat!("icons/", $name, ".svg")).as_slice()),*] };
}

fn painter() -> Painter {
    let icons = icons![
        "bell",
        "sun",
        "volume-2",
        "wifi",
        "bluetooth",
        "battery-medium"
    ];
    Painter::new("JetBrains Mono", 14., &icons)
}

const BELL: char = icon(0);
const SUN: char = icon(1);
const SOUND: char = icon(2);
const WIFI: char = icon(3);
const BLUETOOTH: char = icon(4);
const BATTERY: char = icon(5);

struct Bar {
    clock: String,
    space: usize,
    open: bool,
    sound: u16,
    light: u16,
    wifi: bool,
    night: bool,
}

impl Default for Bar {
    fn default() -> Self {
        Self {
            clock: String::new(),
            space: 0,
            open: false,
            sound: 40,
            light: 65,
            wifi: true,
            night: false,
        }
    }
}

impl App for Bar {
    fn bar(&mut self, ui: &mut Ui) {
        let (all, t) = (ui.area(), ui.theme);
        for i in 0..4 {
            if ui.tab(
                Rect {
                    x: 1 + i as u16 * 4,
                    width: 4,
                    ..all
                },
                &(i + 1).to_string(),
                self.space == i,
            ) {
                self.space = i;
            }
        }
        let wide = self.clock.chars().count() as u16;
        ui.text(
            Rect {
                x: all.width.saturating_sub(wide) / 2,
                width: wide,
                ..all
            },
            &self.clock,
            t.text,
        );
        let words = format!("{BELL}  {SUN}  {SOUND}  {WIFI}  {BLUETOOTH}  {BATTERY}  82%");
        let wide = words.chars().count() as u16 + 2;
        let right = Rect {
            x: all.width.saturating_sub(wide),
            width: wide,
            ..all
        };
        if ui.tab(right, &words, self.open) {
            self.open = !self.open;
        }
        ui.buf.set_style(right, gristle::Style::new().fg(t.soft));
    }

    fn popup(&mut self, ui: &mut Ui) {
        let all = ui.area();
        let at = |y: u16, h: u16| {
            Rect {
                y,
                height: h,
                ..all
            }
            .intersection(all)
        };
        ui.slider(at(0, 2), "Sound", "Speakers", &mut self.sound);
        ui.slider(at(3, 2), "Brightness", "Built-in screen", &mut self.light);
        ui.switch(at(6, 2), "Wi-Fi", "Home", &mut self.wifi);
        ui.switch(
            at(9, 2),
            "Night light",
            "Warmer colours after sunset",
            &mut self.night,
        );
        let row = line(all, 12);
        if ui.button(
            Rect {
                x: row.right().saturating_sub(16),
                width: 16,
                ..row
            },
            "Close",
            true,
        ) {
            self.open = false;
        }
    }

    fn open(&self) -> Option<(u16, u16)> {
        self.open.then_some((48, 13))
    }

    fn close(&mut self) {
        self.open = false;
    }

    fn tick(&mut self) -> Duration {
        let now = chrono::Local::now();
        self.clock = now.format("%a %-d %b  %H:%M").to_string();
        // Never far behind after the laptop wakes up, and right on the minute otherwise.
        let left = 60 - u64::from(chrono::Timelike::second(&now)).min(59);
        Duration::from_secs(left.min(5))
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [folder, scale] => Ok(pictures(folder, scale.parse()?)?),
        _ => rumble::run(Theme::default(), painter(), Bar::default()),
    }
}

fn pictures(folder: &str, scale: f32) -> std::io::Result<()> {
    let (mut painter, mut app, theme) = (painter(), Bar::default(), Theme::default());
    app.tick();
    app.open = true;
    for popup in [false, true] {
        let cells = painter.cells(scale, if popup { ROW } else { BAR });
        let pad = if popup { (PAD * scale) as u32 } else { 0 };
        let (cols, rows) = if popup {
            app.open().unwrap()
        } else {
            ((1280. * scale) as u16 / cells.wide as u16, 1)
        };
        let (width, height) = (
            u32::from(cols) * cells.wide + pad * 2,
            u32::from(rows) * cells.high + pad * 2,
        );
        let mut grid = Buffer::empty(Rect::new(0, 0, cols, rows));
        frame(&mut grid, theme, &mut Memory::default(), None, |ui| {
            if popup { app.popup(ui) } else { app.bar(ui) }
        });
        let mut bytes = vec![0; (width * height * 4) as usize];
        painter.paint(
            &grid,
            &theme,
            cells,
            (pad, pad),
            popup,
            &mut Canvas {
                bytes: &mut bytes,
                width,
                height,
            },
        );
        let mut out = format!("P6 {width} {height} 255\n").into_bytes();
        out.extend(bytes.chunks(4).flat_map(|p| [p[2], p[1], p[0]]));
        std::fs::write(
            format!(
                "{folder}/{}-{scale}.ppm",
                if popup { "popup" } else { "bar" }
            ),
            out,
        )?;
    }
    Ok(())
}
