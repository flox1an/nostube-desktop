## New

- **Accent color**: pick any color under Settings → Appearance. Matching shades are created automatically, and one click brings the original back.
- **Update notice**: nostube asks GitHub once a day for a new version and shows what is new. Nothing is installed automatically, and you can turn it off in the settings.
- **French** as the eighth language.
- **Audio offset**: if picture and sound do not match on your speakers, shift the sound under Settings → Playback.
- **Playlist badge**: click it in the player to open the playlist in the side panel.

## Improved

- **Live streams**: preview images of running streams are renewed every few minutes.
- **Fewer connections**: nostube asks relays less often while it is in the background, bundles its requests, and sends likes and comments over connections that are already open.
- **Shorter texts** in the settings, in all languages.
- The delivery list at the top clears itself once every relay has confirmed.

## Fixed

- **AirPlay on the Mac**: the picture now waits for the speaker, which plays about two seconds late. Therefore the first two seconds after starting or seeking are silent.
- **Comments and live chat**: the cursor sits in the right place in long messages, and the text box no longer keeps the focus after sending.
- **Refused by a relay**: such a like or comment is no longer shown as delivered.
- **Retry** now finishes the job: your comment or chat message appears and the text box is emptied.

## Good to know

- **Windows is experimental.** GPU output has not been tested on real graphics hardware yet, and the mini player shows no picture there. `NOSTUBE_VIDEO_RENDERER=software` turns GPU output off.
- **macOS**: the app is not notarized, so macOS warns when you first open it.
- **Linux**: Japanese text needs an installed Japanese font.
