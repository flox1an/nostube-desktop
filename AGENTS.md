# NosTube Native — Repository Guidelines

## Architecture & Module Layers

Keep UI primitives free of Nostr logic and keep business logic testable without GPUI:

- `src/components/primitives/` — Generic, Nostr-free UI building blocks (`badge`, `button`, `icon_button`, `menu`). Never import `nostr`, `nostr_sdk`, `community`, or `live` here.
- `src/components/nostr/` — Nostr-specific reusable UI components built on top of `primitives` (`subscribe_button`, `zap_badge`).
- `src/app/` — App views, navigation, playback/feed controllers, and pure UI helpers (`rich_text`, `cards`, `browse_grid`, `transport_bar`, `shell`, `top_bar`).
- `src/community/`, `src/live/`, `src/moderation/`, `src/local_relay/` — Domain logic, event parsing, filtering, and persistence. Keep functions pure where possible so they stay fast to unit-test.
- `src/community_views/` — Thin GPUI view adapters over `src/community/` and `src/live/`.

## Coding & Quality Standards

- **Formatting & lints:** Code must pass `cargo fmt --check` and `cargo clippy --locked --all-targets -- -D warnings`.
- **Localization:** User-facing strings must go through `src/i18n.rs` with both German (`De`) and English (`En`) entries.
- **Pure helpers + unit tests:** Extract non-trivial logic (parsing, filtering, sorting, layout math, state transitions) into pure functions with unit tests in `#[cfg(test)] mod tests`.
- **Keep files focused:** When touching oversized files (> 800 lines), extract cohesive submodules rather than growing them further. Current split candidates:
  - `src/app/cards.rs` → grid card, compact row, continue watching
  - `src/app/transport_bar.rs` → timeline scrubber, volume controls, subtitle picker
  - `src/settings_ui/filter_playback_cache.rs` → filter, playback, cache sections
  - `src/video_proxy/mod.rs` → proxy server, cache handling, range logic
- **Platform boundaries:** Guard macOS-only helpers with `#[cfg(any(target_os = "macos", test))]` so Linux/Windows builds stay warning-free.

## Required Checks Before Finishing

```bash
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

Optional dependency audit:

```bash
cargo deny check
```
