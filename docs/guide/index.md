# What is Nostube Desktop?

Nostube Desktop is a native desktop client for videos on [Nostr](https://nostr.com). It shows the same videos as the [nostu.be](https://nostu.be) web app: NIP-71 video events from Nostr relays, played from [Blossom](https://flox1an.github.io/nostube/media/blossom) servers or other hosts. It is written in Rust, draws its interface with [GPUI](https://www.gpui.rs/) and plays videos with [libmpv](https://mpv.io/).

## Features

- **Video player:** native playback with hardware decoding, subtitles, chapters taken from timestamps in the description, and playback speed control.
- **Shorts:** a looping vertical player. Scroll, use the arrow keys or swipe to move to the next Short.
- **Live streams:** a stream list with live badges and the live chat.
- **Browsing:** a home grid with Continue Watching and subscriptions, search with filters, tags, playlists and creator channels.
- **Local relay:** an embedded SQLite relay keeps the events you have seen. The app starts from it immediately, pages through it while you scroll and can search it offline.
- **Local video files:** open `.mp4`, `.mov` and `.mkv` files from the command line or via configurable desktop file associations (macOS **Settings → Playback → File Associations**, Linux `.desktop` entry).
- **Media cache:** videos and thumbnails are kept on disk, up to a size limit you set. Videos larger than 500 MiB bypass the disk cache via HTTP redirect so long videos stream and seek directly without evicting the cache.
- **Community:** subscriptions, comments, reactions, mute lists, reports and moderation presets. Signing works through a remote signer with Nostr Connect (NIP-46).
- **Optional Nostube services:** search, recommendations and the image proxy can each be turned off. With them off, the app talks only to Nostr relays and Blossom servers.
- **Languages:** English and German.

## Keyboard shortcuts

| Key                   | Action                                |
| --------------------- | ------------------------------------- |
| Space                 | Play or pause                         |
| ← / →                 | Seek backward or forward (player)     |
| ↑ / ↓                 | Previous or next Short (Shorts view)  |
| Page Up / Page Down   | Scroll a page (full views)            |
| Home / End            | Scroll to the start or end            |
| Arrow keys, Enter     | Select and open a card (full views)   |
| N / P                 | Next or previous video                |
| /                     | Focus search                          |
| Esc                   | Leave fullscreen or go back           |
| F / F11               | Toggle fullscreen                     |
| I / Cmd+I             | Toggle the info sidebar               |
| C                     | Toggle the live chat (live streams)   |
| G / Cmd+G             | Switch between gallery and player     |
| Cmd+F                 | Focus search                          |
| Cmd+R                 | Refresh the current feed              |
| S / Cmd+,             | Open settings                         |
| ?                     | Show all shortcuts                    |

Single-key shortcuts are disabled while you type in a text field or while an overlay is open. On Linux and Windows, use Ctrl instead of Cmd. Settings also have a button at the top right there.

## Next steps

- [Install Nostube Desktop](./installation) on macOS, Linux or Windows.
- See [where the app stores its data](./data-locations), for example to back it up or reset it.
