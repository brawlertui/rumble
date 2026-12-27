# Rumble

A native graphical interface toolkit for Wayland desktops.

**Status: just begun.** A bar, a pop-up and a picture chooser work. A window can show a compact Gristle page. Anything can still change. What comes next is in the [roadmap](ROADMAP.md).

- **Wayland.** Built for Linux desktops that use Wayland
- **Bars and pop-ups.** A bar can sit on each screen, with a pop-up panel
- **Pictures to choose from.** `carousel` shows them over the desktop. `prepare` gets them ready ahead of time
- **Text and icons.** Drawn for the current screen scale
- **Mouse and keyboard.** Used by the current examples

Rumble currently depends on [Gristle](https://github.com/jupitermission/gristle) for themes, input types and the compact page window. The intended architecture is that a Rumble app can be built without Gristle. That independence is not implemented yet.

Ordinary native windows, with Rumble's own layout, remain a core milestone. The current bars, pop-ups and carousel stay.

A panel meter is a thin bar that cannot be moved. `Meter.level` is `Option<f32>`: `Some` is a reading from 0 to 1, and `None` means the reading is unavailable. Zero is a known empty reading, drawn as a solid empty track. An unavailable reading is drawn as a broken track. The caller must put the reading or status in `Meter.note`, such as `0%` or `Unavailable`; Rumble does not invent that text. When space is limited, the note is kept in preference to the name. `Meter.wide` sets the meter width in pixels; leave it out to fill the panel. A meter that sits over a calendar uses `MONTH_GRID`. This is a public API change from the earlier `level: f32` field.

## Try it

It needs Rust, the JetBrains Mono font, and a Wayland desktop. Bars need a compositor that allows them, such as Niri, Hyprland or KDE. GNOME does not allow those bars.

```
git clone https://github.com/jupitermission/rumble
cd rumble
cargo run --example bar
```

Click an icon or the clock to open its panel. Tab moves to the next one, and Esc closes it. Ctrl+C in the terminal stops the bar.

A compact Gristle page in a window:

```
cargo run --example sound
```

## Thanks

Built with [Smithay's client toolkit](https://github.com/Smithay/client-toolkit), [cosmic-text](https://github.com/pop-os/cosmic-text) and [resvg](https://github.com/linebender/resvg). The example's icons are from [Lucide](https://lucide.dev), under [its own licence](examples/bar/icons/LICENSE).

The calendar's layout is based on the one in [Omarchy](https://github.com/omacom/omarchy).

Part of [Jupiter Mission](https://github.com/jupitermission).

## Licence

[MIT](LICENSE). Use it for anything.

The carousel follows the one in [Omarchy](https://github.com/omacom/omarchy), copyright David Heinemeier Hansson, under [its own licence](LICENSE-omarchy).
