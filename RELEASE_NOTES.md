## New

- **Zaps**: send sats to videos, Shorts and live streams with the bolt button. A click sends the default amount, holding it down or a right click lets you choose the amount and add a comment. Connect a wallet with Nostr Wallet Connect under Settings → Zaps & Wallet, or scan the QR code with any Lightning wallet.
- **Zaps show up at once**: with a connected wallet, your zap counts and appears in the live chat as soon as you click. A check mark tells you when it is paid. If it fails, it is taken back and you see why.
- **Emojis in the live chat**: a menu below the input field.
- **Live banner**: if a channel is live, its page shows the stream on top, with title, preview and number of viewers. A click opens it.

## Improved

- **Text fields** now take their text from the system. This enables dictation, accents, input methods such as Japanese, and on the Mac the emoji dialog (Ctrl+Cmd+Space).
- **Settings**: better text fields for servers and relays.
- **Live chat**: “Send” is only active when there is something to send.
- **Signer apps** now show nostube as “nostube-desktop”. Existing connections keep their old name until you sign in again.

## Good to know

- **Zaps are new**: try a small amount first. If you signed in with an older version, your signer app may ask you to approve each zap.
- **Text input** has only been tried on the Mac so far. Please report problems on Windows and Linux.
- **Windows is experimental.** GPU output has not been tested on real graphics hardware yet, and the mini player shows no picture there. `NOSTUBE_VIDEO_RENDERER=software` turns GPU output off.
- **macOS**: the app is not notarized, so macOS warns when you first open it.
- **Linux**: a working Vulkan or OpenGL driver is required. On X11 the video is rendered in software. Japanese text needs an installed Japanese font.
