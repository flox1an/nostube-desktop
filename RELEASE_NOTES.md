## New

- **Audio Hub & Player**: Browse Nostr audio feeds, artists, albums, and tracks with a persistent bottom player bar, queue with shuffle/repeat, and full-screen artwork view.
- **Local Music Library**: Add folders under **Settings → Storage → Music folders** to index local MP3, FLAC, M4A, Ogg, Opus, and WAV files with tags and artwork into a fast SQLite FTS5 catalog with **All | Local | Nostr** filtering and grouped search results.
- **Mini Player toggle**: Switch between the full library window and a compact mini player from the View menu, with `Cmd+Shift+M` (`Ctrl+Shift+M` on Linux/Windows), or by clicking the track cover in the player bar.
- **Session resume**: Remembers your last view, active video or audio track, queue, and playback position across restarts so you can pick up paused right where you left off.
- **Loudness normalization, track pickers & Share dialog**: Toggle loudness normalization in Settings → Playback, switch audio tracks and video quality from the player bar, and share video or channel links.

## Improved

- **Local relay audio sync**: Syncs Nostr audio events via Negentropy alongside videos and shows audio event statistics in Settings → Local Relay.
- **Fast incremental audio scan**: Reads metadata in parallel across threads, commits snapshots progressively so results appear right away, and only rescans changed files at startup.
- **Blossom failover & NIP-05 cache**: Automatically falls back across discovered Blossom servers and caches NIP-05 lookups.
- **Settings, app icon & file associations**: Unified Settings layout, updated application icon, and desktop/Open With support for `.mp3`, `.flac`, `.m4a`, `.ogg`, `.opus`, `.wav`, and `.aiff`.

## Good to know

- **Windows is experimental.** GPU output has not been tested on real graphics hardware yet, and the mini player shows no picture there. `NOSTUBE_VIDEO_RENDERER=software` turns GPU output off.
- **macOS**: the app is not notarized, so macOS warns when you first open it.
- **Linux**: a working Vulkan or OpenGL driver is required. On X11 the video is rendered in software. Japanese text needs an installed Japanese font.
