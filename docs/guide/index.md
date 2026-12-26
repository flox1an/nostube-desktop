# What is Nostube Desktop?

Nostube Desktop is a native desktop client for videos on [Nostr](https://nostr.com). It shows the same videos as the [nostu.be](https://nostu.be) web app: NIP-71 video events from Nostr relays, played from [Blossom](https://flox1an.github.io/nostube/media/blossom) servers or other hosts. It is written in Rust, draws its interface with [GPUI](https://www.gpui.rs/) and plays videos with [libmpv](https://mpv.io/).

## Features

- **Video player:** native playback with hardware decoding, subtitles, chapters taken from timestamps in the description, loudness normalization, track/quality pickers, and playback speed control.
- **Music & audio:** browse Nostr audio feeds, artists, and albums, optionally index local MP3, FLAC, M4A, Ogg, Opus, and WAV folders under **Settings → Storage**, and switch to a compact Mini Player (`Cmd+Shift+M`).
- **Shorts:** a looping vertical player. Scroll, use the arrow keys or swipe to move to the next Short.
- **Live streams:** a stream list with live badges and the live chat. A channel that is live shows its stream on top of its page.
- **Zaps:** send Lightning payments to videos and live streams, with a connected wallet (Nostr Wallet Connect) or by scanning a QR code.
- **Browsing:** a home grid with Continue Watching and subscriptions, search with filters, tags, playlists and creator channels.
- **Local relay:** an embedded SQLite relay keeps the events you have seen. The app starts from it immediately, pages through it while you scroll and can search it offline.
- **Local media files:** open `.mp4`, `.mov`, `.mkv` and audio files (`.mp3`, `.flac`, `.m4a`, `.ogg`, `.opus`, `.wav`, `.aiff`) from the command line or via configurable desktop file associations (macOS **Settings → Playback → File Associations**, Linux `.desktop` entry).
- **Media cache:** videos and thumbnails are kept on disk, up to a size limit you set. Videos larger than 500 MiB bypass the disk cache via HTTP redirect so long videos stream and seek directly without evicting the cache.
- **Community:** subscriptions, comments, reactions, mute lists, reports and moderation presets. Signing works through a remote signer with Nostr Connect (NIP-46).
- **Optional Nostube services:** search, recommendations and the image proxy can each be turned off. With them off, the app talks only to Nostr relays and Blossom servers.
- **Languages:** English and German.

## Keyboard shortcuts

| Key                 | Action                                    |
| ------------------- | ----------------------------------------- |
| Space / K           | Play or pause                             |
| ← / →               | Back or forward 5 seconds (player)        |
| J / L               | Back or forward 10 seconds                |
| 0 – 9               | Jump to 0% – 90% of the video             |
| Home / End          | Jump to the start or end (player)         |
| Option+← / Option+→ | Previous or next chapter (macOS)          |
| Ctrl+← / Ctrl+→     | Previous or next chapter (Windows, Linux) |
| < / >               | Slower or faster                          |
| , / .               | Back or forward one frame (while paused)  |
| ↑ / ↓               | Volume up or down (player)                |
| ↑ / ↓               | Previous or next Short (Shorts view)      |
| Page Up / Page Down | Scroll a page (full views)                |
| Home / End          | Scroll to the start or end (full views)   |
| Arrow keys, Enter   | Select and open a card (full views)       |
| N / P               | Next or previous video                    |
| /                   | Focus search                              |
| Esc                 | Leave fullscreen or go back               |
| F / F11             | Toggle fullscreen                         |
| I / Cmd+I           | Toggle the info sidebar                   |
| D                   | Toggle the comments or live chat          |
| C                   | Toggle subtitles                          |
| M                   | Mute or unmute                            |
| G / Cmd+G           | Switch between gallery and player         |
| Cmd+Shift+M         | Toggle Mini Player                        |
| Cmd+F               | Focus search                              |
| Cmd+R               | Refresh the current feed                  |
| S / Cmd+,           | Open settings                             |
| Ctrl+Cmd+Space      | Emoji dialog in a text field (macOS)      |
| ?                   | Show all shortcuts                        |

Single-key shortcuts are disabled while you type in a text field or while an overlay is open. On Linux and Windows, use Ctrl instead of Cmd. Settings also have a button at the top right there.

## Next steps

- [Install Nostube Desktop](./installation) on macOS, Linux or Windows.
- See [where the app stores its data](./data-locations), for example to back it up or reset it.
