# AGENTS.md

GitHub is the engineering source of truth for this repository.
[`ROADMAP.md`](ROADMAP.md) is the authoritative development plan.

## This product

Rumble is a pixel graphics toolkit for Wayland, written in Rust.

- Implemented now: bars, pop-ups, a picture chooser, a window that shows a compact Gristle page, and a standalone HUD runner.
- Ordinary native windows, with Rumble's own layout, remain the next core engineering milestone.
- Keep the current bars, pop-ups, carousel and HUD runner while windows are built.
- Rumble currently depends on Gristle for themes, input types and the compact page window. That dependency stays until an approved migration replaces it.
- A Rumble app cannot yet be built without Gristle. Do not document that independence as finished.
- Preserve the legacy Gristle page path until an approved migration replaces it. Rumble owns pixel layout and must not require a Bruiser character grid or Brawl. Develop new capabilities in response to concrete needs.
- Pixel graphics, animation and visualisation for terminal applications are Rumble's future direction, pending an architectural review. Nothing is built. Do not start it, remove Wayland code for it, or describe it as working before Finn approves the review.
- Rumble does not collect operating-system metrics. The app supplies the figures.
- Do not claim measured speed or memory use, or support for every Wayland desktop, until those checks exist.

## Rules

- Rust is the default implementation language.
- Keep the product independently useful.
- Legitimate shared library dependencies are permitted. Avoid unnecessary coupling between products.
- Preserve existing architectural dependencies until an approved migration replaces them.
- Prefer simple, idiomatic, maintainable Rust.
- Avoid speculative abstractions and premature framework expansion.
- Preserve approved product names, terminology, identity and scope.
- Protect experimental branches, uncommitted work and existing test evidence.
- Use persistent worktrees for substantial implementation.
- Run engineering checks locally. Do not add or trigger GitHub Actions unless Finn asks.
- Distinguish implemented, verified, unverified and planned functionality.
- Never present a planned feature as working.
- Do not publish private handovers or retired strategic ideas as current direction.
- Obtain Finn's explicit approval before merging, changing visibility, or expanding scope.

## Local checks

```
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```
