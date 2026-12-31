# Rumble

A pixel graphics toolkit for Wayland. Rumble is part of the core toolkit of [BrawlerTUI](https://github.com/brawlertui), a terminal-focused ecosystem.

**Status: just begun.** A bar, a pop-up, a picture chooser and a standalone HUD runner work. A window can show a compact Gristle page. Anything can still change. What comes next is in the [roadmap](ROADMAP.md).

- **Wayland.** Built for Linux desktops that use Wayland
- **Bars and pop-ups.** A bar can sit on each screen, with a pop-up panel
- **Pictures to choose from.** `carousel` shows them over the desktop. `prepare` gets them ready ahead of time
- **Text and icons.** Drawn for the current screen scale
- **Mouse and keyboard.** Used by the current examples

Rumble currently depends on [Gristle](https://github.com/brawlertui/gristle) for themes, input types and the compact page window. The intended architecture is a standalone pixel-based Wayland toolkit with no required Gristle, Bruiser or Brawl dependency. Gristle is retired; removing the dependency requires a separate migration preserving existing HUD and picker consumers. That independence is not implemented yet. Develop further capabilities when real requirements justify them.

Ordinary native windows, with Rumble's own layout, remain a core milestone. The current bars, pop-ups and carousel stay.

**Future direction:** pixel graphics, animation and visualisation for terminal applications. None of this is built: today Rumble draws only in Wayland windows, and cannot draw in a terminal. An [architectural review](ROADMAP.md#future-direction-terminal-graphics) comes first.

A panel meter is a thin bar that cannot be moved. `Meter.level` is `Option<f32>`: `Some` is a reading from 0 to 1, and `None` means the reading is unavailable. Zero is a known empty reading, drawn as a solid empty track. An unavailable reading is drawn as a broken track. The caller must put the reading or status in `Meter.note`, such as `0%` or `Unavailable`; Rumble does not invent that text. When space is limited, the note is kept in preference to the name. `Meter.wide` sets the meter width in pixels; leave it out to fill the panel. A meter that sits over a calendar uses `MONTH_GRID`. This is a public API change from the earlier `level: f32` field.

## A HUD of your own

`rumble::hud` shows one panel until it is dismissed. It does not need a bar, and it does not collect system data: the app supplies the figures. `rumble::Hud` is still the look for a Gristle page, not this runner.

The app implements `HudApp`: `panel` returns what to draw, `tick` says how long to wait before looking again, `act` receives keys and clicks, and `keep_open` can dismiss from the app. The panel's `width` is the content width. The runner does not pick a width of its own.

`HudOptions` chooses the surface and, where the desktop can place it, the position:

- `Surface::Auto` uses a Wayland layer-shell overlay when the compositor offers one, and an ordinary window otherwise
- `Surface::Overlay` asks for the overlay, and fails if layer shell is missing
- `Surface::Window` forces an ordinary `xdg_toplevel` window
- `Place::Centre` and `Place::TopRight` apply to the overlay. Top-right uses `margin`. Centre leaves the margin unused, because an unanchored layer is centred
- An overlay does not reserve desktop space, and sits clear of existing bars and other reserved areas

Escape dismisses the HUD. An overlay also dismisses on a click outside, where a backdrop can be shown, and when it loses the keyboard. An ordinary window dismisses when it is closed. The runner then returns. There is no daemon and no work while it is closed.

Wayland does not let a client put keyboard focus back on the previous window, promise click-outside dismissal on every compositor, or place an ordinary window at an exact spot. A tiling compositor may also resize that window. Those limits stay.

## Try it

It needs a recent version of Rust, the JetBrains Mono font, and a Wayland desktop. It is tested with Rust 1.100.1. No minimum version is declared; the locked dependencies ask for at least 1.89. Bars need a compositor that allows them, such as Niri, Hyprland or KDE. GNOME does not allow those bars.

```
git clone https://github.com/brawlertui/rumble
cd rumble
cargo run --example bar
```

Click an icon or the clock to open its panel. Tab moves to the next one, and Esc closes it. Ctrl+C in the terminal stops the bar.

A compact Gristle page in a window:

```
cargo run --example sound
```

A standalone HUD with made-up figures:

```
cargo run --example hud
cargo run --example hud -- --top-right
cargo run --example hud -- --window
```

Esc closes it.

## Thanks

Built with [Smithay's client toolkit](https://github.com/Smithay/client-toolkit), [cosmic-text](https://github.com/pop-os/cosmic-text) and [resvg](https://github.com/linebender/resvg). The example's icons are from [Lucide](https://lucide.dev), under [its own licence](examples/bar/icons/LICENSE).

The calendar's layout is based on the one in [Omarchy](https://github.com/omacom/omarchy).

Part of [BrawlerTUI](https://github.com/brawlertui).

## Licence

[MIT](LICENSE). Use it for anything.

The carousel follows the one in [Omarchy](https://github.com/omacom/omarchy), copyright David Heinemeier Hansson, under [its own licence](LICENSE-omarchy).
