## New

- **Mouse cursor & text selection in text inputs**: Click to place the caret anywhere, Shift+click to extend, click and drag to select text, double-click (and drag) to select words, and triple-click (and drag) to select a line (or the whole text in single-line fields). Works in both single-line and multi-line inputs across the main window and Settings.
- **Emoji picker in video comments**: Added the same smiley button and emoji panel from Live Chat to the comment editor in the video info panel.
- **Sending state lock for comments & live chat**: While a comment or chat message is being signed or sent, the text box, emoji button, and Send button switch to a visually inactive state and ignore input to prevent editing or double-posting.

## Improved

- **Audio catalog & preview filtering**: Excludes paywall and `?preview=true` audio excerpts from feeds, local relay ingestion, author catalogs, and SQLite FTS search results.
- **Release-date sorting**: Parses release date formats (`YYYY-MM-DD`, `YYYY-MM`, `YYYY`, `DD.MM.YYYY`) for consistent chronological ordering in the audio catalog.
- **Artist album grid & search layout**: Fixed horizontal overflow in the Artist page album grid and aligned audio search preview rows with the active grid column count.

## Good to know

- **Windows is experimental.** GPU output has not been tested on real graphics hardware yet, and the mini player shows no picture there. `NOSTUBE_VIDEO_RENDERER=software` turns GPU output off.
- **macOS**: the app is not notarized, so macOS warns when you first open it.
- **Linux**: a working Vulkan or OpenGL driver is required. On X11 the video is rendered in software. Japanese text needs an installed Japanese font.
