# Roadmap

The one plan for Rumble. A decision, a piece of code, and a check are recorded separately.

## Architectural decisions

- [x] Written in Rust, for Linux desktops that use Wayland
- [x] Panels are laid out in pixels, not held to a grid of letters
- [x] Ordinary native windows are a foundational milestone
- [x] Bars, pop-ups and the carousel stay
- [x] Showing a Gristle page remains an optional path
- [ ] A Rumble app can be built without Gristle

## Implemented functionality

- [x] A bar on each screen, restored when a screen is unplugged or sleeps
- [x] A pop-up that closes with Esc or a click outside
- [x] Pixel panels with text, sliders, charts and a calendar
- [x] Panel meters that follow the panel width, including an unavailable reading
- [x] A picture chooser over the desktop, and `prepare` for picture copies
- [x] A window that shows a compact Gristle page
- [x] Current dependency on Gristle, including when Gristle's terminal feature is off

Not implemented yet: a Rumble window whose layout does not go through Gristle's page model, and a Rumble build that does not depend on Gristle.

## Verified behaviour

Checked on 27 December 2026 in this checkout, with `rustc 1.100.1`:

- [x] `cargo fmt --check`
- [x] `cargo clippy --all-targets -- -D warnings`
- [x] `cargo test`: 42 tests passed

Not verified in that check: live compositor behaviour, every Wayland desktop, or measured speed and memory use.

## Version 0.1: Bars, pop-ups and pictures

Existing work, kept while windows are built.

- [ ] Text and icon drawing checked at 100%, 125%, 150% and 200% in live use
- [ ] Themes that change while a surface is running
- [ ] Saved-picture checks where they help

## Early slice: panel meters for a HUD

This is a bounded first step towards graphical HUD surfaces. Ordinary native windows remain a core priority.

- [x] Meters that use the panel width, or a chosen width, and stay inside the panel
- [x] Unavailable, zero, invalid and out-of-range meter readings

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

- [x] Panel meters ready for a sample HUD, with made-up figures still to come
- [ ] A sample panel with made-up figures: time, battery, processor, memory and connection
- [ ] Open, update, dismiss, and leave the previous window as it was
- [ ] A normal window when the desktop cannot show an overlay
- [ ] No extra work while the panel is closed

## Version 0.4: More shell pieces

- [ ] Notifications, and volume and brightness pop-ups
- [ ] Menus, and icons from other apps
- [ ] Screen reader support
- [ ] Drag and drop

## Later

- [ ] A released Gristle, if the optional page path still needs it
- [ ] Other platforms, only after Wayland work is solid

## Not planned

- Web pages inside apps
- Collecting operating-system metrics inside Rumble
- Windows and macOS versions, until ordinary windows are solid
