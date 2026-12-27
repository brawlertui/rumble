# Rumble

An interface toolkit for fast desktop apps, bars and pop-ups.

**Status: just begun.** A bar and a pop-up work, but anything can still change. What comes next is in the [roadmap](ROADMAP.md).

- **Quick to open.** Small and light on memory
- **Sharp at any size.** Text and icons stay crisp on every screen
- **Mouse and keyboard.** Both work everywhere
- **Bars and pop-ups first.** They work now, and app windows come later
- **Pictures to choose from.** `carousel` shows them over the desktop, for themes or wallpapers. `prepare` gets them ready ahead of time

Rumble shares its controls with [Gristle](https://github.com/jupitermission/gristle), so an app can look the same in a terminal or a window.

## Try it

It needs Rust, the JetBrains Mono font, and a Wayland desktop that allows bars, such as Niri, Hyprland or KDE. GNOME doesn't.

```
git clone https://github.com/jupitermission/rumble
cd rumble
cargo run --example bar
```

Click an icon or the clock to open its panel. Tab moves to the next one, and Esc closes it. Ctrl+C in the terminal stops the bar.

## Thanks

Built with [Smithay's client toolkit](https://github.com/Smithay/client-toolkit), [cosmic-text](https://github.com/pop-os/cosmic-text) and [resvg](https://github.com/linebender/resvg). The example's icons are from [Lucide](https://lucide.dev), under [its own licence](examples/bar/icons/LICENSE).

The calendar's layout is based on the one in [Omarchy](https://github.com/omacom/omarchy).

Part of [Jupiter Mission](https://github.com/jupitermission).

## Licence

[MIT](LICENSE). Use it for anything.

The carousel follows the one in [Omarchy](https://github.com/omacom/omarchy), copyright David Heinemeier Hansson, under [its own licence](LICENSE-omarchy).
