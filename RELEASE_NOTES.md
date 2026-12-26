## New

- **NIP-65 Inbox/Outbox & Private Relays**: Settings now separate **Video Feed Relays** (for browsing Home, Shorts and Live), personal **Inbox & Outbox Relays (NIP-65, `kind 10002`)** with interactive toggles and **Save & publish**, and local **Private Relays** (`wss://` or loopback `ws://127.0.0.1` / `ws://localhost`) for encrypted private lists and backups. Comments, reactions, zaps, channel pages and live banners now route using cached author relay lists.
- **Casting (AirPlay & Chromecast)**: send videos to a TV via AirPlay on macOS or Chromecast on the local network.
- **Watch later, saved videos & playlist editing**: keep videos in a Watch Later list, save whole video files locally for offline playback, and edit your own Nostr playlists (`kind 30005`).
- **Live stream extras**: viewer clips (`kind 1313`), streamer info panels (`kind 17777` / `37777` rendered as Markdown) and live raids.
- **Channel alerts**: optional desktop notifications when a subscribed channel goes live or publishes a new video.
- **Pictures in chat & comments**: GIF, PNG, WebP and JPEG links render as small previews (trusted authors only by default).
- **Keep on top**: pin the window above other apps via the View menu, `t`, or the pin button in the title bar.
- **Shorts preloading**: preloads the start of the next two Shorts into the video cache.

## Improved

- **Mute lists (NIP-51)**: public and private `p`, `e`, `t` and `word` entries are now kept strictly separate and enforced across videos, Shorts, live streams, comments, live chat and notifications. Unmuting a privately muted author re-encrypts the remaining private tags with NIP-44.
- **Local files**: nothing about local files is sent to relays, Nostr actions are hidden, file details are shown and neighboring subtitle files load automatically.
- **Responsive player bar**: hides secondary controls gracefully on narrow windows while keeping everything reachable via keyboard or side panel.
- **Account card & online search**: redesigned account card and a toggle for online search.

## Good to know

- **NIP-65 & private mute updates**: if you paired with an older version, your signer app may need to approve `nip44_encrypt` or `sign_event:10002`.
- **Chromecast & AirPlay**: AirPlay is macOS-only; Chromecast requires the device to reach the video server directly (local files cannot be cast).
- **Windows is experimental.** GPU output has not been tested on real graphics hardware yet, and the mini player shows no picture there. `NOSTUBE_VIDEO_RENDERER=software` turns GPU output off.
- **macOS**: the app is not notarized, so macOS warns when you first open it.
- **Linux**: a working Vulkan or OpenGL driver is required. On X11 the video is rendered in software. Japanese text needs an installed Japanese font.
