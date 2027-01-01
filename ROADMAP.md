# Roadmap

The one plan for Rumble. A decision, a piece of code, and a check are recorded separately.

## Architectural decisions

- [x] Written in Rust, for Linux desktops that use Wayland
- [x] Panels are laid out in pixels, not held to a grid of letters
- [x] Ordinary native windows are a foundational milestone
- [x] Bars, pop-ups and the carousel stay
- [x] Existing Gristle page path remains available until approved migration
- [x] Requirements-driven development; own pixel layout and types, without a required Bruiser/Brawl dependency
- [ ] A Rumble app can be built without Gristle

## Implemented functionality

- [x] A bar on each screen, restored when a screen is unplugged or sleeps
- [x] A pop-up that closes with Esc or a click outside
- [x] Pixel panels with text, sliders, charts and a calendar
- [x] Panel meters that follow the panel width, including an unavailable reading
- [x] A picture chooser over the desktop, and `prepare` for picture copies
- [x] A window that shows a compact Gristle page
- [x] A standalone HUD runner that shows one panel until it is dismissed
- [x] Current dependency on Gristle, including when Gristle's terminal feature is off

Not implemented yet: a Rumble window whose layout does not go through Gristle's page model, and a Rumble build that does not depend on Gristle.

## Verified behaviour

Checked on 27 December 2026 in this checkout, with `rustc 1.100.1`:

- [x] `cargo fmt --check`
- [x] `cargo clippy --all-targets -- -D warnings`
- [x] `cargo test`: 55 tests passed
- [x] `cargo build --examples`
- [x] HUD panel drawing at 100%, 125%, 150%, 160% and 200%
- [x] Short, wide ordinary-window padding keeps the theme window background when the panel is scrolled, including 125%, 150% and 160%
- [x] Live Hyprland 0.57.2 checks for the HUD overlay, top-right placement clear of the bar, hover, inside click, Escape, click-outside, updates, unavailable readings, and the ordinary-window fallback

Checked again on 31 December 2026, on Arch Linux with `rustc 1.100.1`: formatting, Clippy and the builds pass, but **one of the 55 tests fails**. `paint::tests::a_narrow_meter_keeps_the_note_before_the_name` cannot find the text it draws ("short note", `src/paint.rs`).

- The same test fails on untouched `main`, `29751b0`, so the change to BrawlerTUI's name and addresses did not cause it.
- **Cause, found on 1 January 2027:** the test looks for the exact text colour. The default font on Arch Linux, Noto Sans Mono, is too thin to reach that colour at normal size. Rumble draws the text correctly, so the fault is in the test.
- [ ] Correct the test, as a separate task. The test, the drawing code and the dependencies are unchanged until then

Not verified: Niri, GNOME, a desktop without layer shell, more than one monitor, or measured speed and memory use.

## Version 0.1: Bars, pop-ups and pictures

Existing work, kept while windows are built.

- [ ] Text and icon drawing checked at 100%, 125%, 150% and 200% in live use
- [ ] Themes that change while a surface is running
- [ ] Saved-picture checks where they help

## Early slice: panel meters and a HUD runner

This is a bounded step towards graphical HUD surfaces. Ordinary native windows remain a core priority.

- [x] Meters that use the panel width, or a chosen width, and stay inside the panel
- [x] Unavailable, zero, invalid and out-of-range meter readings
- [x] A standalone `rumble::hud` runner, with an overlay and an ordinary-window fallback

## Version 0.2: Ordinary native windows

- [ ] A window whose layout is Rumble's own, not a terminal grid and not only a Gristle page
- [ ] Windows that move and resize
- [ ] Keyboard focus, text entry and resizing
- [ ] Text entry for more than ASCII, including Japanese, once that is checked
- [ ] Copy and paste
- [ ] A guide that takes a newcomer from nothing to a running app
- [ ] The current Gristle-page window still works, as an optional path
- [ ] A Rumble app can be built without Gristle

## Version 0.3: Graphical HUD surfaces

A small overlay or fallback window for a short glance. The app supplies the figures. Rumble does not collect system data.

- [x] Panel meters ready for a sample HUD
- [x] A sample panel with made-up figures: time, battery, processor, memory and connection
- [x] Open, update and dismiss. Keyboard focus is released by closing the surface; putting it back on the previous window is left to the compositor
- [x] A normal window when the desktop cannot show an overlay, or when a window is asked for
- [x] No extra work while the panel is closed

## Version 0.4: More shell pieces

- [ ] Notifications, and volume and brightness pop-ups
- [ ] Menus, and icons from other apps
- [ ] Screen reader support
- [ ] Drag and drop

## Future direction: terminal graphics

Set by Finn on 31 December 2026: pixel graphics, animation and visualisation for terminal applications, in any style, from one colour to full colour.

**Nothing here is implemented or designed.** Rumble today is a Wayland toolkit, and everything listed under "Implemented functionality" stays. The plans above are unchanged until the review says otherwise.

- [ ] An architectural review, approved by Finn before any code. It must settle:
  - whether the Wayland code stays beside the terminal work or becomes a separate part
  - how to draw in a terminal: characters such as half blocks and braille, image protocols, or both, and what happens where a terminal supports less
  - how Rumble works with Bruiser, without either requiring the other
  - what belongs in Rumble, and what in Brawl
  - how animation is timed, paused and switched off
  - how this fits with the migration away from Gristle

## Later

- [ ] Replace the retired Gristle dependency through a separate reviewed migration; preserve existing consumers and test standalone operation
- [ ] Other platforms, only after Wayland work is solid

## Not planned

- Web pages inside apps
- Collecting operating-system metrics inside Rumble
- Windows and macOS versions, until ordinary windows are solid
