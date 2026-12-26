//! A bar with pop-ups. Only the clock is real, and nothing on the computer is changed.
//!
//! Show it: `cargo run --example bar`
//! Or draw it into picture files, with no desktop: `cargo run --example bar -- FOLDER SCALE`
use gristle::{Buffer, Memory, Rect, Theme, Ui, frame, line};
use rumble::{Act, App, BAR, Canvas, Chart, Fact, Item, PAD, Painter, Panel, ROW, Row, icon};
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
        "battery-medium",
        "power",
        "lock",
        "moon",
        "log-out",
        "rotate-ccw",
        "headphones",
        "radio",
        "app-window",
        "mic",
        "mic-off",
        "volume-x"
    ];
    Painter::new("JetBrains Mono", 14., &icons).solid(0.95)
}

const BELL: char = icon(0);
const SUN: char = icon(1);
const SOUND: char = icon(2);
const WIFI: char = icon(3);
const BLUETOOTH: char = icon(4);
const BATTERY: char = icon(5);
const POWER: char = icon(6);
const LOCK: char = icon(7);
const SLEEP: char = icon(8);
const SIGN_OUT: char = icon(9);
const RESTART: char = icon(10);
const HEADPHONES: char = icon(11);
const RADIO: char = icon(12);
const WINDOW: char = icon(13);
const MIC: char = icon(14);
const MIC_OFF: char = icon(15);
const SILENT: char = icon(16);

#[derive(Clone, Copy, PartialEq)]
enum Open {
    Settings,
    Sound,
    Battery,
    Power,
}

/// Something with a volume, which can be muted.
struct Voice {
    icon: char,
    name: &'static str,
    level: f32,
    muted: bool,
}

const MODES: [&str; 3] = ["Power saver", "Balanced", "Performance"];
/// How full the battery was, hour by hour, and when it was plugged in. Nothing where it was off.
const HOURS: [i32; 24] = [
    96, 91, 85, 80, 74, 69, 63, 58, 58, 57, -1, -1, -1, 55, 62, 74, 86, 97, 100, 100, 96, 92, 87,
    82,
];
const PLUGGED: std::ops::Range<usize> = 14..20;

const OUTPUTS: [(char, &str); 2] = [
    (SOUND, "Built-in speakers"),
    (HEADPHONES, "Bluetooth headphones"),
];

struct Bar {
    clock: String,
    space: usize,
    open: Option<Open>,
    sound: Voice,
    output: usize,
    apps: Vec<Voice>,
    mic: bool,
    mode: usize,
    care: bool,
    light: u16,
    wifi: bool,
    night: bool,
}

impl Default for Bar {
    fn default() -> Self {
        Self {
            clock: String::new(),
            space: 0,
            open: None,
            sound: voice(SOUND, "", 0.4),
            output: 0,
            apps: vec![voice(RADIO, "Radio", 0.7), voice(WINDOW, "Chromium", 0.35)],
            mic: false,
            mode: 1,
            care: false,
            light: 65,
            wifi: true,
            night: false,
        }
    }
}

fn voice(icon: char, name: &'static str, level: f32) -> Voice {
    Voice {
        icon,
        name,
        level,
        muted: false,
    }
}

impl Voice {
    fn words(&self) -> String {
        if self.muted {
            "Muted".into()
        } else {
            format!("{:.0}%", self.level * 100.)
        }
    }

    /// Moving a muted slider means you want to hear it.
    fn slide(&mut self, level: f32) {
        (self.level, self.muted) = (level, false);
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
        let sound = if self.sound.muted { SILENT } else { SOUND };
        let mut x = all.width;
        for (words, opens) in [
            (format!("{POWER} "), Some(Open::Power)),
            (format!("{BATTERY}  82%"), Some(Open::Battery)),
            (format!("{WIFI}  {BLUETOOTH} "), Some(Open::Settings)),
            (format!("{sound} "), Some(Open::Sound)),
            (format!("{BELL}  {SUN}"), None),
        ] {
            let wide = words.chars().count() as u16 + 2;
            x = x.saturating_sub(wide);
            let part = Rect {
                x,
                width: wide,
                ..all
            };
            let Some(opens) = opens else {
                let at = Rect { x: x + 1, ..part };
                ui.text(at, &words, t.soft);
                continue;
            };
            let on = self.open == Some(opens);
            if ui.tab(part, &words, on) {
                self.open = (!on).then_some(opens);
            }
            ui.buf.set_style(part, gristle::Style::new().fg(t.soft));
        }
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
        let mut sound = (self.sound.level * 100.).round() as u16;
        let before = sound;
        ui.slider(at(0, 2), "Sound", OUTPUTS[self.output].1, &mut sound);
        if sound != before {
            self.sound.slide(f32::from(sound) / 100.);
        }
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
            self.open = None;
        }
    }

    fn open(&self) -> Option<(u16, u16)> {
        (self.open == Some(Open::Settings)).then_some((48, 13))
    }

    fn close(&mut self) {
        self.open = None;
    }

    fn panel(&self) -> Option<Panel> {
        match self.open? {
            Open::Settings => None,
            Open::Sound => Some(self.sound_panel()),
            Open::Battery => Some(self.battery_panel()),
            Open::Power => Some(power()),
        }
    }

    fn act(&mut self, act: Act) {
        if self.open == Some(Open::Battery) {
            match act {
                Act::Picked(row) if row < MODES.len() => self.mode = row,
                Act::Picked(_) => self.care = !self.care,
                _ => {}
            }
            return;
        }
        if self.open != Some(Open::Sound) {
            // Only an example, so nothing really happens.
            if let Act::Picked(_) = act {
                self.open = None;
            }
            return;
        }
        let first_app = OUTPUTS.len();
        match act {
            Act::Picked(row) if row < first_app => self.output = row,
            Act::Picked(row) => match self.apps.get_mut(row - first_app) {
                Some(app) => app.muted = !app.muted,
                None => self.mic = !self.mic,
            },
            Act::Slid(None, level) => self.sound.slide(level),
            Act::Slid(Some(row), level) => {
                if let Some(app) = row
                    .checked_sub(first_app)
                    .and_then(|i| self.apps.get_mut(i))
                {
                    app.slide(level);
                }
            }
            Act::Letter('m' | 'M') => self.sound.muted = !self.sound.muted,
            Act::Letter(_) => {}
        }
    }

    fn tick(&mut self) -> Duration {
        let now = chrono::Local::now();
        self.clock = now.format("%a %-d %b  %H:%M").to_string();
        // Never far behind after the laptop wakes up, and right on the minute otherwise.
        let left = 60 - u64::from(chrono::Timelike::second(&now)).min(59);
        Duration::from_secs(left.min(5))
    }
}

impl Bar {
    fn sound_panel(&self) -> Panel {
        let row = |icon, name: &str, note: String, level| {
            Item::Row(Row {
                icon: Some(icon),
                name: name.into(),
                note,
                key: None,
                level,
            })
        };
        let mut items = vec![
            Item::Fact(Fact {
                icon: if self.sound.muted { SILENT } else { SOUND },
                large: self.sound.words(),
                name: OUTPUTS[self.output].1.into(),
                note: "Playing: Radio".into(),
                level: Some(self.sound.level),
                dim: self.sound.muted,
            }),
            Item::Heading("Play through".into()),
        ];
        for (i, (icon, name)) in OUTPUTS.into_iter().enumerate() {
            let note = if i == self.output { "In use" } else { "" };
            items.push(row(icon, name, note.into(), None));
        }
        items.push(Item::Heading("Apps".into()));
        for app in &self.apps {
            items.push(row(app.icon, app.name, app.words(), Some(app.level)));
        }
        items.push(Item::Heading("Microphone".into()));
        let (icon, note) = if self.mic {
            (MIC, "On")
        } else {
            (MIC_OFF, "Muted")
        };
        items.push(row(icon, "Built-in microphone", note.into(), None));
        Panel {
            title: "Sound".into(),
            start: self.output,
            width: 412.,
            items,
            keys: vec![key("←→", "Volume"), key("M", "Mute"), key("Esc", "Close")],
        }
    }
}

impl Bar {
    fn battery_panel(&self) -> Panel {
        let row = |name: &str, note: &str| {
            Item::Row(Row {
                icon: None,
                name: name.into(),
                note: note.into(),
                key: None,
                level: None,
            })
        };
        let bars = HOURS.iter().enumerate().map(|(i, &full)| rumble::Bar {
            level: (full >= 0).then_some(full as f32 / 100.),
            marked: PLUGGED.contains(&i),
        });
        let mut items = vec![
            Item::Fact(Fact {
                icon: BATTERY,
                large: "82%".into(),
                name: "About 4 h 10 min left".into(),
                note: "Using 7.2 W".into(),
                level: None,
                dim: false,
            }),
            Item::Chart(Chart {
                title: "Last 24 hours".into(),
                marked: "Plugged in".into(),
                ends: ("Yesterday".into(), "Now".into()),
                bars: bars.collect(),
            }),
            Item::Heading("Power mode".into()),
        ];
        for (i, name) in MODES.into_iter().enumerate() {
            items.push(row(name, if i == self.mode { "In use" } else { "" }));
        }
        items.push(Item::Heading("Battery care".into()));
        let care = if self.care { "On" } else { "Off" };
        items.push(row("Stop charging at 80%", care));
        items.push(Item::Info("Battery health".into(), "91%".into()));
        Panel {
            title: "Battery".into(),
            width: 412.,
            items,
            start: self.mode,
            keys: vec![key("↑↓", "Move"), key("Enter", "Use"), key("Esc", "Close")],
        }
    }
}

fn key(key: &str, what: &str) -> (String, String) {
    (key.into(), what.into())
}

fn power() -> Panel {
    Panel {
        title: "Power".into(),
        start: 0,
        width: 300.,
        items: vec![
            Item::Row(Row::new(LOCK, "Lock", 'l')),
            Item::Row(Row::new(SLEEP, "Sleep", 's')),
            Item::Row(Row::new(SIGN_OUT, "Sign out", 'o')),
            Item::Line,
            Item::Row(Row::new(RESTART, "Restart", 'r')),
            Item::Row(Row::new(POWER, "Shut down", 'p')),
        ],
        keys: vec![key("Enter", "Choose"), key("Esc", "Close")],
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
    app.open = Some(Open::Settings);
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
        let name = if popup { "popup" } else { "bar" };
        save(
            &format!("{folder}/{name}-{scale}.ppm"),
            width,
            height,
            &bytes,
        )?;
    }
    // The last one is as it would be on a short screen, scrolled part of the way.
    for (name, panel, short, from) in [
        ("power", power(), 0., 0.),
        ("sound", app.sound_panel(), 0., 0.),
        ("battery", app.battery_panel(), 0., 0.),
        ("battery-short", app.battery_panel(), 200., 90.),
    ] {
        let (width, height) = panel.size();
        let height = height - short;
        let (width, height) = (
            (width * scale).round() as u32,
            (height * scale).round() as u32,
        );
        let mut bytes = vec![0; (width * height * 4) as usize];
        painter.panel(
            &panel,
            (panel.start, from),
            &theme,
            scale,
            &mut Canvas {
                bytes: &mut bytes,
                width,
                height,
            },
        );
        save(
            &format!("{folder}/{name}-{scale}.ppm"),
            width,
            height,
            &bytes,
        )?;
    }
    Ok(())
}

fn save(file: &str, width: u32, height: u32, bytes: &[u8]) -> std::io::Result<()> {
    let mut out = format!("P6 {width} {height} 255\n").into_bytes();
    out.extend(bytes.chunks(4).flat_map(|p| [p[2], p[1], p[0]]));
    std::fs::write(file, out)
}
