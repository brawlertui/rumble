//! A standalone HUD with made-up readings. Nothing on the computer is read or changed.
//!
//! Show it: `cargo run --example hud`
//! Top-right: `cargo run --example hud -- --top-right`
//! Ordinary window: `cargo run --example hud -- --window`
//! Draw it into picture files, with no desktop: `cargo run --example hud -- FOLDER SCALE`
use rumble::{
    Act, Canvas, Fact, HudApp, HudOptions, Item, Meter, Painter, Panel, Place, Row, Surface,
};
use std::time::{Duration, Instant};

/// Content width for this example. The runner uses whatever width the panel asks for.
const WIDE: f32 = 400.;

fn painter() -> Painter {
    Painter::new("JetBrains Mono", 14., &[]).solid(0.95)
}

/// Made-up figures that change on a timer. None of these come from the computer.
struct Sample {
    started: Instant,
    paused: bool,
    held: u32,
    open: bool,
    /// Seconds on a fictional clock that starts at 09:41:00.
    seconds: u32,
    battery: f32,
    cpu: f32,
    memory: f32,
    /// After a while the fictional link drops, so an unavailable reading can be seen.
    online: bool,
}

impl Default for Sample {
    fn default() -> Self {
        Self {
            started: Instant::now(),
            paused: false,
            held: 0,
            open: true,
            seconds: 9 * 3600 + 41 * 60,
            battery: 0.72,
            cpu: 0.34,
            memory: 0.58,
            online: true,
        }
    }
}

impl Sample {
    fn elapsed(&self) -> u32 {
        if self.paused {
            self.held
        } else {
            self.held + self.started.elapsed().as_secs() as u32
        }
    }

    fn refresh(&mut self) {
        let t = self.elapsed();
        self.seconds = 9 * 3600 + 41 * 60 + t;
        self.battery = (0.72 - t as f32 * 0.002).max(0.05);
        self.cpu = 0.34 + 0.18 * ((t as f32) / 3.).sin();
        self.memory = 0.58 + 0.04 * ((t as f32) / 5.).cos();
        // Unavailable for four seconds in every twelve, after the first four.
        self.online = t < 4 || t % 12 < 8;
    }

    fn clock(&self) -> String {
        let s = self.seconds % 86400;
        format!("{:02}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
    }

    fn percent(level: f32) -> String {
        format!("{}%", (level * 100.).round() as i32)
    }

    fn pause(&mut self) {
        if self.paused {
            self.started = Instant::now();
            self.paused = false;
        } else {
            self.held = self.elapsed();
            self.paused = true;
        }
    }
}

impl HudApp for Sample {
    fn panel(&self) -> Panel {
        let battery = Self::percent(self.battery);
        let cpu = Self::percent(self.cpu);
        let memory = Self::percent(self.memory);
        let (network, link) = if self.online {
            ("Connected", Some(1.))
        } else {
            ("Unavailable", None)
        };
        Panel {
            title: "Status".into(),
            width: WIDE,
            start: 0,
            middle: false,
            items: vec![
                Item::Fact(Fact {
                    icon: ' ',
                    large: self.clock(),
                    name: "Time".into(),
                    note: if self.paused {
                        "paused".into()
                    } else {
                        "made up".into()
                    },
                    level: None,
                    dim: false,
                }),
                Item::Meter(Meter {
                    name: "Battery".into(),
                    note: battery,
                    level: Some(self.battery),
                    wide: None,
                }),
                Item::Meter(Meter {
                    name: "Processor".into(),
                    note: cpu,
                    level: Some(self.cpu),
                    wide: None,
                }),
                Item::Meter(Meter {
                    name: "Memory".into(),
                    note: memory,
                    level: Some(self.memory),
                    wide: None,
                }),
                Item::Meter(Meter {
                    name: "Network".into(),
                    note: network.into(),
                    level: link,
                    wide: None,
                }),
                Item::Line,
                Item::Row(Row::new(
                    ' ',
                    if self.paused {
                        "Resume updates"
                    } else {
                        "Pause updates"
                    },
                    'p',
                )),
                Item::Row(Row::new(' ', "Close", 'c')),
            ],
        }
    }

    fn act(&mut self, act: Act) {
        match act {
            Act::Picked(0) | Act::Letter('p') | Act::Letter('P') => self.pause(),
            Act::Picked(1) | Act::Letter('c') | Act::Letter('C') => self.open = false,
            _ => {}
        }
    }

    fn tick(&mut self) -> Duration {
        if !self.paused {
            self.refresh();
        }
        Duration::from_secs(1)
    }

    fn keep_open(&self) -> bool {
        self.open
    }
}

fn options(args: &[String]) -> Result<HudOptions, String> {
    let mut options = HudOptions::default();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--centre" | "--center" => options.place = Place::Centre,
            "--top-right" => options.place = Place::TopRight,
            "--window" => options.surface = Surface::Window,
            "--overlay" => options.surface = Surface::Overlay,
            "--margin" => {
                let Some(value) = args.get(i + 1) else {
                    return Err("Say --margin and then a number of pixels.".into());
                };
                options.margin = value
                    .parse()
                    .map_err(|_| format!("There is no margin called {value}."))?;
                i += 1;
            }
            other => return Err(format!("Unknown option {other}.")),
        }
        i += 1;
    }
    Ok(options)
}

fn pictures(folder: &str, scale: f32) -> std::io::Result<()> {
    let (mut painter, mut app, theme) = (painter(), Sample::default(), gristle::Theme::default());
    app.refresh();
    std::fs::create_dir_all(folder)?;
    for (name, panel) in [
        ("status", app.panel()),
        ("unavailable", {
            app.online = false;
            app.panel()
        }),
    ] {
        let (width, height) = panel.size();
        let (width, height) = (
            (width * scale).round() as u32,
            (height * scale).round() as u32,
        );
        let mut bytes = vec![0; (width * height * 4) as usize];
        painter.panel(
            &panel,
            (panel.start, 0.),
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

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [folder, scale] if !folder.starts_with('-') => {
            pictures(folder, scale.parse()?)?;
            Ok(())
        }
        _ => {
            let options = options(&args)?;
            rumble::hud(
                gristle::Theme::default(),
                painter(),
                options,
                Sample::default(),
            )
        }
    }
}
