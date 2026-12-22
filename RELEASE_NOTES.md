## New

- **More keys in the player**, as on YouTube: `K` plays and pauses, `J` and `L` jump 10 seconds, `0` to `9` jump to a part of the video, `<` and `>` change the speed, `,` and `.` show single frames while paused, and Option+arrow (Ctrl+arrow on Windows and Linux) goes to the next chapter. Press `?` to see all of them.
- **Changed keys**: `C` now turns subtitles on and off, `D` opens the comments or the live chat (which used to be `C`), and `M` mutes the sound. The arrow keys jump 5 instead of 10 seconds.
- **Audio offset**: if picture and sound do not match on your speakers, shift the sound under Settings → Playback.
- **Live streams from FIPS and your home network** are no longer refused. FIPS addresses work without https, all others need it.

## Improved

- **Side panel**: the button at the top has a new icon. It opens and closes the whole panel with one click, and the open tab, such as the playlist, is kept.
- **Names and avatars** open the person's profile, now also in comments, live chat, notifications, live streams, playlists and the history.

## Fixed

- **NSFW filter**: with “Hide”, videos marked by the moderation list still showed up on the home page while scrolling. The home page, Shorts, subscriptions, search and “Continue watching” now leave them out. Playlists, the history and a person's own page still show them.
- **AirPlay on the Mac**: the picture now waits for the speaker, which plays about two seconds late. Therefore the first two seconds after starting or seeking are silent.

## Security

- **Updating is recommended.** A crafted video could make the player open files on your computer. Videos from the network can no longer do that.
- Videos from the network may only use common formats. Rare ones, such as those of old games, are refused. Files you open yourself are not restricted.
- Addresses in posts that lead directly to your own computer are ignored. Servers you have entered yourself still work.

## Good to know

- **Windows is experimental.** GPU output has not been tested on real graphics hardware yet, and the mini player shows no picture there. `NOSTUBE_VIDEO_RENDERER=software` turns GPU output off.
- **macOS**: the app is not notarized, so macOS warns when you first open it.
- **Linux**: Japanese text needs an installed Japanese font.
