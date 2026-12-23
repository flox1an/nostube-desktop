# NosTube Desktop

A native, video-focused desktop client for [NosTube](https://nostu.be) built with Rust, [GPUI](https://www.gpui.rs/), and [libmpv](https://mpv.io/).

## Features

- **Native video playback** via `libmpv` with hardware-accelerated decoding (`auto-copy`), playback speed control, subtitle support, click-and-drag seek and volume scrubbing, automatic rotation handling (`video-params/rotate`), and smooth auto-hiding player controls.
- **Gallery, Player, Shorts & Live views**
  - Browse grid with **Continue Watching**, online/offline search (with local SQLite FTS5 prefix search), and filters.
  - **Live streams** with thumbnail gallery, live badge and live-edge jump, direct HLS playback (segments excluded from disk cache), and collapsible live chat (`C`).
  - **Shorts** vertical player with looping playback, keyboard/wheel navigation, full-bleed thumbnails, and minimal chrome.
  - **Playlists & Creator channels** with NIP-65 outbox relay discovery.
- **Local Nostr relay & media cache**
  - Built-in SQLite-backed local relay for instant startup, offline search, and bounded 7-day Negentropy sync.
  - Loopback range-caching video proxy and Blossom thumbnail cache (with non-Blossom CDN detection and HLS segment exclusion).
- **Community & NIP-46 remote signing**
  - Sign in via QR code / `nostrconnect://` (NIP-46); keys stay on your remote signer.
  - Zap videos and live streams (NIP-57) with a connected wallet (Nostr Wallet Connect) or by scanning a Lightning QR code.
  - Subscriptions, comments (NIP-22/NIP-10), reactions, mutes, reports (NIP-56), and moderation presets.
  - Header **Activity / Publish Queue** showing per-relay confirmation status and retry actions.
- **Localized UI**: English and German (`src/i18n.rs`).

## Keyboard Shortcuts

| Key | Action |
| --- | --- |
| `Space` / `K` | Play / Pause |
| `←` / `→` | Back / forward 5 seconds (in the player) |
| `J` / `L` | Back / forward 10 seconds |
| `0` – `9` | Jump to 0% – 90% of the video |
| `Home` / `End` | Jump to the start / end (in the player) |
| `Option+←` / `Option+→` (macOS), `Ctrl+←` / `Ctrl+→` | Previous / next chapter |
| `<` / `>` | Slower / faster |
| `,` / `.` | Back / forward one frame (while paused) |
| `↑` / `↓` | Volume up / down (in the player) |
| `↑` / `↓` | Previous / next Short (in Shorts view) |
| Arrow keys, `Enter` | Select and open a card (in full views) |
| `Page Up` / `Page Down`, `Home` / `End` | Scroll (in full views) |
| `N` / `P` | Next / previous video |
| `/` | Focus search |
| `Esc` | Leave fullscreen / go back |
| `F` / `F11` / `Cmd+Ctrl+F` (macOS) | Toggle fullscreen |
| `I` / `Cmd+I` | Toggle info / right sidebar |
| `D` | Toggle comments, or the live chat of a stream |
| `C` | Toggle subtitles |
| `M` | Mute / unmute |
| `G` / `Cmd+G` | Toggle gallery / player view |
| `Cmd+F` | Focus search |
| `Cmd+R` | Refresh current feed |
| `S` / `Cmd+,` | Open settings |
| `?` | Show all shortcuts |

On Linux and Windows, use `Ctrl` instead of `Cmd`. Settings also have a button at the top right there.

Single-key shortcuts are automatically disabled while typing in text inputs or when overlays are open.

## Documentation

User documentation (installation for macOS, Linux and Windows, and where the app stores its data) lives in [`docs/`](docs/) as a [VitePress](https://vitepress.dev) site:

```bash
cd docs
npm install
npm run docs:dev
```

## Requirements

- Rust toolchain (Edition 2024)
- `libmpv` development headers and library (`pkg-config`)
  - **macOS:** `brew install mpv pkg-config`
  - **Debian / Ubuntu:** see [`docs/guide/installation.md`](docs/guide/installation.md#linux) for the full package list

## Building & Running

```bash
# Development build & run
cargo run

# Release build
cargo build --release
./target/release/nostube
```

## Testing

```bash
cargo fmt --check
cargo check --locked --release
cargo test --locked
```

## Architecture

```text
src/
├── main.rs              # App entry point, constants, state shell
├── app/                 # UI views, controllers, navigation, video helpers
├── community/           # Pure domain logic (comments, reactions, follows, delivery)
├── community_views/     # Community UI views, live chat, overlays, queue popover
├── live/                # Live stream model, discovery, chat, playback planning
├── local_relay/         # Embedded SQLite relay, FTS5 search, Negentropy sync
├── moderation/          # Moderation presets, policy, mutes, trust, reports
├── nostr_feed/          # Feed/search/author loaders, event parsing, media URLs
├── settings_ui/         # Settings window tabs
├── video_proxy/         # Loopback HTTP range-caching proxy
├── icons.rs             # Embedded monochrome Lucide SVG assets
├── i18n.rs              # English & German translations
└── mpv_*.rs             # libmpv FFI, control loop, software render & rotation
```

## Third-Party Assets

Monochrome UI icons in `assets/icons/` are from [Lucide](https://lucide.dev) (ISC License / MIT License for Feather-derived icons). See [assets/icons/LICENSE.md](assets/icons/LICENSE.md) for details.
