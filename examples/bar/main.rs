//! A bar with pop-ups. Only the clock is real, and nothing on the computer is changed.
//!
//! Show it: `cargo run --example bar`
//! Or draw it into picture files, with no desktop: `cargo run --example bar -- FOLDER SCALE`
use chrono::{Datelike, Local, Months, NaiveDate, TimeDelta};
use gristle::{Buffer, Memory, Rect, Style, Theme, Ui, frame};
use rumble::{
    Act, App, BAR, Canvas, Chart, Day, Fact, Item, MONTH_GRID, Meter, Month, Painter, Panel, Row,
    Week, hover, icon,
};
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
        "volume-x",
        "coffee",
        "bell-off",
        "shield",
        "shield-off",
        "usb",
        "keyboard",
        "folder-open",
        "message-square",
        "download",
        "eject",
        "calendar",
        "wifi-high",
        "wifi-low",
        "wifi-off"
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
const COFFEE: char = icon(17);
const QUIET: char = icon(18);
const SHIELD: char = icon(19);
const SHIELD_OFF: char = icon(20);
const USB: char = icon(21);
const KEYBOARD: char = icon(22);
const FOLDER: char = icon(23);
const MESSAGE: char = icon(24);
const DOWNLOAD: char = icon(25);
const EJECT: char = icon(26);
const CALENDAR: char = icon(27);
const WIFI_FAIR: char = icon(28);
const WIFI_WEAK: char = icon(29);
const WIFI_OFF: char = icon(30);

#[derive(Clone, Copy, PartialEq)]
enum Open {
    Calendar,
    Usb,
    Notices,
    Battery,
    Display,
    Sound,
    Wifi,
    Bluetooth,
    Power,
}

/// The icons on the right of the bar, each with a panel of its own.
const ICONS: [(char, Open); 8] = [
    (USB, Open::Usb),
    (BELL, Open::Notices),
    (BATTERY, Open::Battery),
    (SUN, Open::Display),
    (SOUND, Open::Sound),
    (WIFI, Open::Wifi),
    (BLUETOOTH, Open::Bluetooth),
    (POWER, Open::Power),
];

/// The icons either side of the clock, which only switch something on and off.
const SWITCHES: [(char, char); 4] = [
    (COFFEE, COFFEE),
    (QUIET, QUIET),
    (SLEEP, SLEEP),
    (SHIELD, SHIELD_OFF),
];

/// Each network, and how strong it is out of 100.
const NETWORKS: [(&str, i32); 4] = [
    ("Home", 82),
    ("Next door", 54),
    ("Corner Cafe", 47),
    ("Printer", 21),
];

/// The icon and the word for how strong a network is.
fn signal(strength: i32) -> (char, &'static str) {
    match strength {
        60.. => (WIFI, "Strong"),
        40.. => (WIFI_FAIR, "Fair"),
        _ => (WIFI_WEAK, "Weak"),
    }
}

const SIZES: [&str; 4] = ["100%", "125%", "150%", "200%"];

struct Device {
    icon: char,
    name: &'static str,
    battery: i32,
    connected: bool,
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
    today: NaiveDate,
    /// The first day of the month that the calendar shows.
    month: NaiveDate,
    space: usize,
    open: Option<Open>,
    sound: Voice,
    output: usize,
    apps: Vec<Voice>,
    mic: bool,
    mode: usize,
    care: bool,
    light: f32,
    size: usize,
    wifi: bool,
    network: usize,
    bluetooth: bool,
    devices: Vec<Device>,
    notices: Vec<(char, &'static str, &'static str)>,
    /// Whether the drive is plugged in, and then whether it is safe to unplug.
    drive: bool,
    ejected: bool,
    switches: [bool; 4],
}

impl Default for Bar {
    fn default() -> Self {
        Self {
            clock: String::new(),
            today: Local::now().date_naive(),
            month: first_day(Local::now().date_naive()),
            space: 0,
            open: None,
            sound: voice(SOUND, "", 0.4),
            output: 0,
            apps: vec![voice(RADIO, "Radio", 0.7), voice(WINDOW, "Chromium", 0.35)],
            mic: false,
            mode: 1,
            care: false,
            light: 0.65,
            size: 0,
            wifi: true,
            network: 0,
            bluetooth: true,
            devices: vec![
                device(HEADPHONES, "Headphones", 64, true),
                device(KEYBOARD, "Keyboard", 90, false),
            ],
            notices: vec![
                (MESSAGE, "Sam: Are we still on for six?", "2 min"),
                (DOWNLOAD, "holiday.zip has downloaded", "18 min"),
                (BATTERY, "Battery is fully charged", "3 h"),
            ],
            drive: true,
            ejected: false,
            switches: [false; 4],
        }
    }
}

fn device(icon: char, name: &'static str, battery: i32, connected: bool) -> Device {
    Device {
        icon,
        name,
        battery,
        connected,
    }
}

fn first_day(day: NaiveDate) -> NaiveDate {
    day.with_day(1).unwrap_or(day)
}

fn row(icon: char, name: &str, note: &str) -> Item {
    Item::Row(Row {
        icon: Some(icon),
        name: name.into(),
        note: note.into(),
        ..Row::default()
    })
}

fn on_off(on: bool) -> &'static str {
    if on { "On" } else { "Off" }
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
    fn bar(&mut self, ui: &mut Ui, over: Option<(u16, u16)>, here: bool) {
        let (all, t) = (ui.area(), ui.theme);
        for i in 0..4 {
            let part = Rect {
                x: 1 + i as u16 * 4,
                width: 4,
                ..all
            };
            if ui.tab(part, &(i + 1).to_string(), self.space == i) {
                self.space = i;
            }
            hover(ui, part, over);
        }
        let icons: Vec<_> = self.icons().collect();
        let right = all.width.saturating_sub(icons.len() as u16 * 4);
        for (i, (icon, opens)) in icons.into_iter().enumerate() {
            let icon = match opens {
                Open::Sound if self.sound.muted => SILENT,
                Open::Wifi => self.wifi_icon(),
                _ => icon,
            };
            let part = Rect {
                x: right + i as u16 * 4,
                width: 4,
                ..all
            };
            let on = here && self.open == Some(opens);
            if ui.tab(part, &format!("{icon} "), on) {
                self.show((!on).then_some(opens));
            }
            ui.buf.set_style(part, Style::new().fg(t.soft));
            hover(ui, part, over);
        }

        // The clock stays in the middle, with two switches on each side if they fit.
        let wide = self.clock.chars().count() as u16;
        let x = all.width.saturating_sub(wide) / 2;
        let clock = Rect {
            x: x.saturating_sub(1),
            width: wide + 2,
            ..all
        };
        let on = here && self.open == Some(Open::Calendar);
        if ui.tab(clock, &self.clock, on) {
            self.show((!on).then_some(Open::Calendar));
        }
        ui.buf.set_style(clock, Style::new().fg(t.text));
        hover(ui, clock, over);
        if x < 16 + 10 || x + wide + 10 > right {
            return;
        }
        for (i, (off, on)) in SWITCHES.into_iter().enumerate() {
            let part = Rect {
                x: [x - 9, x - 5, x + wide + 1, x + wide + 5][i],
                width: 4,
                ..all
            };
            let icon = if self.switches[i] { on } else { off };
            if ui.tab(part, &format!("{icon} "), false) {
                self.switches[i] = !self.switches[i];
            }
            let ink = if self.switches[i] { t.accent } else { t.quiet };
            ui.buf.set_style(part, Style::new().fg(ink));
            hover(ui, part, over);
        }
    }

    fn close(&mut self) {
        self.show(None);
    }

    fn panel(&self) -> Option<Panel> {
        Some(self.panel_for(self.open?))
    }

    fn act(&mut self, act: Act) {
        let Some(open) = self.open else {
            return;
        };
        let picked = match act {
            Act::Next => return self.step(1),
            Act::Back => return self.step(-1),
            Act::Picked(row) => Some(row),
            _ => None,
        };
        match (open, picked) {
            (Open::Sound, _) => self.act_on_sound(act),
            (Open::Calendar, _) => self.act_on_calendar(act),
            (Open::Display, None) => {
                if let Act::Slid(_, level) = act {
                    // Never so dark that nobody could find their way back.
                    self.light = level.max(0.05);
                }
            }
            (Open::Notices, None) => {
                if let Act::Erased(row) = act {
                    self.notices.remove(row);
                }
            }
            (_, None) => {}
            (Open::Display, Some(row)) => self.size = row,
            (Open::Battery, Some(row)) if row < MODES.len() => self.mode = row,
            (Open::Battery, _) => self.care = !self.care,
            (Open::Wifi, Some(0)) => self.wifi = !self.wifi,
            (Open::Wifi, Some(row)) => self.network = row - 1,
            (Open::Bluetooth, Some(0)) => self.bluetooth = !self.bluetooth,
            (Open::Bluetooth, Some(row)) => {
                let device = &mut self.devices[row - 1];
                device.connected = !device.connected;
            }
            (Open::Notices, Some(row)) if row == self.notices.len() => self.notices.clear(),
            (Open::Usb, Some(1)) => self.ejected = true,
            // Only an example, so nothing really happens.
            (Open::Usb | Open::Notices | Open::Power, _) => self.show(None),
        }
    }

    fn tick(&mut self) -> Duration {
        let now = Local::now();
        let today = now.date_naive();
        if self.month == first_day(self.today) {
            self.month = first_day(today);
        }
        self.today = today;
        self.clock = now.format("%a %-d %b  %H:%M").to_string();
        // Never far behind after the laptop wakes up, and right on the minute otherwise.
        let left = 60 - u64::from(chrono::Timelike::second(&now)).min(59);
        Duration::from_secs(left.min(5))
    }
}

impl Bar {
    fn icons(&self) -> impl Iterator<Item = (char, Open)> {
        let drive = self.drive;
        ICONS
            .into_iter()
            .filter(move |(_, opens)| drive || *opens != Open::Usb)
    }

    fn show(&mut self, open: Option<Open>) {
        // A drive that is safe to unplug has been, by the time you look again.
        if self.ejected {
            self.drive = false;
        }
        self.month = first_day(self.today);
        self.open = open;
    }

    /// Open the panel this many along, starting with the clock's, and round again at the end.
    fn step(&mut self, by: isize) {
        let icons = self.icons().map(|(_, opens)| opens);
        let all: Vec<_> = std::iter::once(Open::Calendar).chain(icons).collect();
        if let Some(at) = all.iter().position(|opens| Some(*opens) == self.open) {
            let at = (at as isize + by).rem_euclid(all.len() as isize);
            self.show(Some(all[at as usize]));
        }
    }

    fn panel_for(&self, open: Open) -> Panel {
        match open {
            Open::Calendar => self.calendar_panel(),
            Open::Usb => self.usb_panel(),
            Open::Notices => self.notices_panel(),
            Open::Battery => self.battery_panel(),
            Open::Display => self.display_panel(),
            Open::Sound => self.sound_panel(),
            Open::Wifi => self.wifi_panel(),
            Open::Bluetooth => self.bluetooth_panel(),
            Open::Power => power(),
        }
    }

    fn act_on_calendar(&mut self, act: Act) {
        let month = self.month;
        // Nothing past the ends of the calendar, which are a very long way off.
        self.month = match act {
            Act::Months(by) if by < 0 => month.checked_sub_months(Months::new(by.unsigned_abs())),
            Act::Months(by) => month.checked_add_months(Months::new(by.unsigned_abs())),
            Act::Home | Act::Letter('t' | 'T') => Some(first_day(self.today)),
            _ => None,
        }
        .unwrap_or(month);
    }

    fn calendar_panel(&self) -> Panel {
        let (month, today) = (self.month, self.today);
        let year_end = NaiveDate::from_ymd_opt(today.year(), 12, 31).unwrap_or(today);
        let gone = today.ordinal0() as f32 / year_end.ordinal() as f32;
        // Weeks start on a Monday, and the first one has the 1st in it.
        let before = month.weekday().num_days_from_monday();
        let day = |at: u32| {
            let day = month + TimeDelta::days(i64::from(at) - i64::from(before));
            Day {
                number: day.day() as u8,
                inside: (day.year(), day.month()) == (month.year(), month.month()),
                weekend: at % 7 >= 5,
                today: day == today,
            }
        };
        let weeks = std::array::from_fn(|week| {
            let first = week as u32 * 7;
            let monday = month + TimeDelta::days(i64::from(first) - i64::from(before));
            Week {
                number: monday.iso_week().week() as u8,
                days: std::array::from_fn(|i| day(first + i as u32)),
            }
        });
        let items = vec![
            Item::Banner(CALENDAR, today.format("%-d %B").to_string()),
            Item::Meter(Meter {
                name: today.year().to_string(),
                note: format!("{:.0}%", gone * 100.),
                level: Some(gone),
                wide: Some(MONTH_GRID),
            }),
            Item::Month(Box::new(Month {
                title: month.format("%B %Y").to_string(),
                week: "W".into(),
                names: ["MON", "TUE", "WED", "THU", "FRI", "SAT", "SUN"].map(String::from),
                weeks,
            })),
        ];
        Panel {
            width: 560.,
            middle: true,
            ..panel("Calendar", 0, items)
        }
    }

    fn act_on_sound(&mut self, act: Act) {
        let first_app = 1 + OUTPUTS.len();
        match act {
            Act::Icon | Act::Picked(0) => self.sound.muted = !self.sound.muted,
            Act::Picked(row) if row < first_app => self.output = row - 1,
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
            _ => {}
        }
    }

    fn wifi_icon(&self) -> char {
        if self.wifi {
            signal(NETWORKS[self.network].1).0
        } else {
            WIFI_OFF
        }
    }

    fn wifi_panel(&self) -> Panel {
        let (name, strength) = NETWORKS[self.network];
        let note = format!("{} signal", signal(strength).1);
        let (large, name, note) = if self.wifi {
            (name, "Connected", note.as_str())
        } else {
            ("Off", "Not connected", "")
        };
        let mut items = vec![
            fact(self.wifi_icon(), large, name, note),
            Item::Line,
            row(
                if self.wifi { WIFI } else { WIFI_OFF },
                "Wi-Fi",
                on_off(self.wifi),
            ),
        ];
        if self.wifi {
            items.push(Item::Heading("Networks".into()));
            for (i, (name, strength)) in NETWORKS.into_iter().enumerate() {
                let (icon, word) = signal(strength);
                let note = if i == self.network { "In use" } else { word };
                items.push(row(icon, name, note));
            }
        }
        let start = if self.wifi { self.network + 1 } else { 0 };
        panel("Wi-Fi", start, items)
    }

    fn bluetooth_panel(&self) -> Panel {
        let first = self.devices.iter().find(|d| d.connected);
        let top = match first {
            _ if !self.bluetooth => fact(BLUETOOTH, "Off", "Not connected", ""),
            Some(d) => fact(d.icon, &format!("{}%", d.battery), d.name, "Battery"),
            None => fact(BLUETOOTH, "On", "Nothing connected", ""),
        };
        let mut items = vec![
            top,
            Item::Line,
            row(BLUETOOTH, "Bluetooth", on_off(self.bluetooth)),
        ];
        if self.bluetooth {
            items.push(Item::Heading("Your devices".into()));
            for d in &self.devices {
                // The first one's battery is already at the top.
                let note = match first {
                    _ if !d.connected => "Not connected".into(),
                    Some(first) if std::ptr::eq(first, d) => "Connected".into(),
                    _ => format!("Connected, {}%", d.battery),
                };
                items.push(row(d.icon, d.name, &note));
            }
        }
        panel("Bluetooth", usize::from(self.bluetooth), items)
    }

    fn display_panel(&self) -> Panel {
        let top = Fact {
            icon: SUN,
            large: format!("{:.0}%", self.light * 100.),
            name: "Built-in screen".into(),
            note: "1920 × 1080".into(),
            level: Some(self.light),
            dim: false,
        };
        let mut items = vec![Item::Fact(top), Item::Heading("Size of everything".into())];
        for (i, name) in SIZES.into_iter().enumerate() {
            items.push(Item::Row(Row {
                icon: None,
                name: name.into(),
                note: if i == self.size { "In use" } else { "" }.into(),
                ..Row::default()
            }));
        }
        Panel {
            ..panel("Display", self.size, items)
        }
    }

    fn notices_panel(&self) -> Panel {
        let mut items: Vec<_> = self
            .notices
            .iter()
            .map(|(icon, words, when)| {
                Item::Row(Row {
                    icon: Some(*icon),
                    name: (*words).into(),
                    note: (*when).into(),
                    erase: true,
                    ..Row::default()
                })
            })
            .collect();
        if items.is_empty() {
            items.push(Item::Info("Nothing new".into(), String::new()));
        } else {
            items.push(Item::Line);
            items.push(Item::Row(Row {
                icon: None,
                ..Row::new(' ', "Clear all", 'c')
            }));
        }
        panel("Notifications", 0, items)
    }

    fn usb_panel(&self) -> Panel {
        let items = if self.ejected {
            vec![fact(USB, "Safe", "Holiday photos", "You can unplug it now")]
        } else {
            vec![
                fact(USB, "12 GB", "Free of 64 GB", "Holiday photos"),
                Item::Line,
                Item::Row(Row::new(FOLDER, "Open", 'o')),
                Item::Row(Row::new(EJECT, "Eject", 'e')),
            ]
        };
        panel("USB drive", 0, items)
    }

    fn sound_panel(&self) -> Panel {
        let row = |icon, name: &str, note: String, level| {
            Item::Row(Row {
                icon: Some(icon),
                name: name.into(),
                note,
                level,
                ..Row::default()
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
            Item::Line,
            Item::Row(if self.sound.muted {
                Row::new(SOUND, "Unmute", 'm')
            } else {
                Row::new(SILENT, "Mute", 'm')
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
            start: self.output + 1,
            width: 412.,
            items,
            middle: false,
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
                ..Row::default()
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
        panel("Battery", self.mode, items)
    }
}

fn fact(icon: char, large: &str, name: &str, note: &str) -> Item {
    Item::Fact(Fact {
        icon,
        large: large.into(),
        name: name.into(),
        note: note.into(),
        level: None,
        dim: false,
    })
}

fn panel(title: &str, start: usize, items: Vec<Item>) -> Panel {
    Panel {
        title: title.into(),
        width: 412.,
        items,
        start,
        middle: false,
    }
}

fn power() -> Panel {
    Panel {
        title: "Power".into(),
        start: 0,
        width: 300.,
        middle: false,
        items: vec![
            Item::Row(Row::new(LOCK, "Lock", 'l')),
            Item::Row(Row::new(SLEEP, "Sleep", 's')),
            Item::Row(Row::new(SIGN_OUT, "Sign out", 'o')),
            Item::Line,
            Item::Row(Row::new(RESTART, "Restart", 'r')),
            Item::Row(Row::new(POWER, "Shut down", 'p')),
        ],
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
    let cells = painter.cells(scale, BAR);
    let cols = (1280. * scale) as u16 / cells.wide as u16;
    let (width, height) = (u32::from(cols) * cells.wide, cells.high);
    let mut grid = Buffer::empty(Rect::new(0, 0, cols, 1));
    frame(&mut grid, theme, &mut Memory::default(), None, |ui| {
        app.bar(ui, None, true)
    });
    let mut bytes = vec![0; (width * height * 4) as usize];
    let mut canvas = Canvas {
        bytes: &mut bytes,
        width,
        height,
    };
    painter.paint(&grid, &theme, cells, (0, 0), false, &mut canvas);
    save(&format!("{folder}/bar-{scale}.ppm"), width, height, &bytes)?;
    // The last one is as it would be on a short screen, scrolled part of the way.
    for (name, panel, short, from) in [
        ("calendar", app.panel_for(Open::Calendar), 0., 0.),
        ("usb", app.panel_for(Open::Usb), 0., 0.),
        ("notifications", app.panel_for(Open::Notices), 0., 0.),
        ("battery", app.panel_for(Open::Battery), 0., 0.),
        ("display", app.panel_for(Open::Display), 0., 0.),
        ("sound", app.panel_for(Open::Sound), 0., 0.),
        ("wifi", app.panel_for(Open::Wifi), 0., 0.),
        ("bluetooth", app.panel_for(Open::Bluetooth), 0., 0.),
        ("power", app.panel_for(Open::Power), 0., 0.),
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
