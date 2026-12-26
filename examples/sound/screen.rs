//! One page of sound settings. Nothing here knows whether it's in a terminal or a window.
use gristle::page::{Change, Kind, Page, Screen};

#[derive(Debug, PartialEq)]
pub struct Sound {
    volume: u16,
    microphone: u16,
    muted: bool,
    clicks: bool,
    output: usize,
}

const OUTPUTS: [(&str, &str); 3] = [
    ("speakers", "Speakers"),
    ("headphones", "Headphones"),
    ("monitor", "Monitor"),
];

impl Default for Sound {
    fn default() -> Self {
        Self {
            volume: 65,
            microphone: 40,
            muted: false,
            clicks: true,
            output: 0,
        }
    }
}

impl Screen for Sound {
    fn page(&self) -> Page {
        let mut page = Page::new("Sound")
            .control("volume", "Volume", Kind::Slider(self.volume))
            .control("microphone", "Microphone", Kind::Slider(self.microphone))
            .control("muted", "Mute", Kind::Switch(self.muted))
            .control("clicks", "Key clicks", Kind::Switch(self.clicks))
            .heading("Play through");
        for (i, (id, name)) in OUTPUTS.into_iter().enumerate() {
            page = page.control(id, name, Kind::Choice(i == self.output));
        }
        page.heading("More")
            .control("reset", "Put everything back", Kind::Button)
    }

    fn change(&mut self, id: &str, change: Change) {
        match (id, change) {
            ("volume", Change::Level(level)) => self.volume = level,
            ("microphone", Change::Level(level)) => self.microphone = level,
            ("muted", Change::On(on)) => self.muted = on,
            ("clicks", Change::On(on)) => self.clicks = on,
            ("reset", _) => *self = Self::default(),
            _ => {
                if let Some(output) = OUTPUTS.iter().position(|(name, _)| *name == id) {
                    self.output = output;
                }
            }
        }
    }
}
