# Installation

Nostube Desktop builds on macOS, Linux and Windows in GitHub Actions (`.github/workflows/build.yml`). You can download the build artifacts from a workflow run or build from source with the Rust toolchain. The app needs [libmpv](https://mpv.io/) for video playback, on every platform.

| Platform | Status                                                      |
| -------- | ----------------------------------------------------------- |
| macOS    | Supported, developed here (`.dmg` artifact built in CI)     |
| Linux    | Builds in CI (`.deb` artifact on Ubuntu 24.04)              |
| Windows  | Builds in CI (`.zip` artifact), runtime not tested yet      |

## Prebuilt CI artifacts

The `Build` workflow publishes three artifacts for every release:

### macOS (`nostube-macos-dmg`)

- **Self-contained bundle:** `libmpv` and its transitive Homebrew `.dylib` dependencies are bundled inside `nostube.app/Contents/Frameworks/` using `dylibbundler` (along with `THIRD_PARTY_NOTICES.txt` in `Contents/Resources/`). You do not need Homebrew installed to run the app.
- **Gatekeeper:** the app bundle is ad-hoc signed, not notarized. On first launch, right-click `nostube.app` and choose **Open**, or run:

  ```bash
  xattr -cr /Applications/nostube.app
  ```

### Linux (`nostube-linux-deb`)

- Built on **Ubuntu 24.04** (`amd64`). Install with `apt` (not bare `dpkg -i`) so all runtime dependencies (`libmpv2`, `libfontconfig1`, `libvulkan1`, `libxkbcommon0`, `libxkbcommon-x11-0`, `libdbus-1-3`, `libsecret-1-0`, `libegl1`, `libwayland-*`) are resolved automatically:

  ```bash
  sudo apt install ./nostube_0.1.0_amd64.deb
  ```

- The app needs a **Vulkan** driver (`mesa-vulkan-drivers` for AMD and Intel).
- On **Wayland** the video is rendered on the GPU. X11 and systems without a suitable OpenGL driver use the software renderer. If the picture is missing or wrong, start the app with `NOSTUBE_VIDEO_RENDERER=software`. Started from a terminal, it prints `[mpv] video output: GPU` or `software`, and `[mpv] hardware decoding: …` for each video.
- Includes a desktop entry (`be.nostu.native.desktop`) so `.mp4`, `.mov`, `.mkv`, `.mp3`, `.flac`, `.m4a`, `.ogg`/`.opus`, `.wav` and `.aiff` files appear under **Open With**.
- Older Debian/Ubuntu releases may fail on `glibc` or `libmpv2` versions.
- For login credentials, a Secret Service daemon (GNOME Keyring or KWallet) must be running.

### Windows (`nostube-windows-zip`)

- **Largely self-contained:** `libmpv-2.dll` is bundled next to `nostube.exe`.
- Extract the **entire** ZIP into a folder before running `nostube.exe` (do not launch it from inside the archive).
- On a fresh Windows installation you may need the **Microsoft Visual C++ Redistributable (x64)**.
- Because the binary is not code-signed, Windows SmartScreen will warn on first launch (**More info → Run anyway**).

## Requirements on every platform

- **Rust** 1.88 or newer (stable). Install it with [rustup](https://rustup.rs).
- **libmpv**, the mpv player library, including its development files.
- **pkg-config**, which the build uses to find libmpv.
- **git**, to get the source.

## Get the source

The repository is hosted on Nostr with [ngit](https://gitworkshop.dev/ngit):

```bash
git clone nostr://npub1klr0dy2ul2dx9llk58czvpx73rprcmrvd5dc7ck8esg8f8es06qs427gxc/ngit.slidestr.net/nostube-desktop
cd nostube-desktop
```

Cloning a `nostr://` URL needs the ngit git helper (`git-remote-nostr`) on your `PATH`.

## macOS

1. Install the Xcode command line tools, if you have not yet:

   ```bash
   xcode-select --install
   ```

2. Install libmpv and pkg-config with [Homebrew](https://brew.sh):

   ```bash
   brew install mpv pkg-config
   ```

3. Build and start the app:

   ```bash
   cargo build --release
   ./target/release/nostube
   ```

The build finds libmpv through pkg-config. If that fails, it also looks in the Homebrew library folders `/opt/homebrew/lib` (Apple Silicon) and `/usr/local/lib` (Intel).

## Linux

1. Install libmpv, pkg-config and the GPUI system libraries:

   **Debian / Ubuntu:**

   ```bash
   sudo apt install pkg-config libmpv-dev \
     libwayland-dev libx11-dev libxkbcommon-dev libxkbcommon-x11-dev \
     libxcb1-dev libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev \
     libfontconfig1-dev libfreetype-dev libasound2-dev libvulkan-dev \
     libdbus-1-dev libzstd-dev libssl-dev
   ```

   **Arch Linux:** do **not** install the `.deb` package on Arch — `pacman` does not understand Debian package names and rolling-release library SONAMEs differ from Ubuntu 24.04. Build natively instead:

   ```bash
   sudo pacman -S --needed base-devel rust mpv pkgconf fontconfig freetype2 \
     vulkan-icd-loader wayland libglvnd libxcb libxkbcommon libxkbcommon-x11 \
     alsa-lib dbus libsecret
   ```

   On Fedora the mpv package is `mpv-libs-devel`. The [Zed Linux build guide](https://zed.dev/docs/development/linux) also lists distribution-specific GPUI dependencies.

2. Build and start the app:

   ```bash
   cargo build --release
   ./target/release/nostube
   ```

To sign in, the app stores its connection in the Secret Service. A keyring daemon such as GNOME Keyring or KWallet must be running. See [Login credentials](./data-locations#login-credentials).

## Windows

::: warning Build passes in CI, runtime not tested yet
The Windows build passes in GitHub Actions (`.github/workflows/build.yml`), but the app has not been run on Windows interactively yet. Expect rough edges.
:::

1. Install Rust with [rustup](https://rustup.rs) and the Visual Studio C++ build tools it asks for.
2. Get libmpv for Windows, for example the `mpv-dev-x86_64` archive from [shinchiro/mpv-winbuild-cmake](https://github.com/shinchiro/mpv-winbuild-cmake/releases/latest) or the [mpv Windows builds](https://sourceforge.net/projects/mpv-player-windows/files/libmpv/). It contains `libmpv-2.dll`.
3. Generate an import library `mpv.lib` from `mpv.def` (with MSVC `lib.exe /def:mpv.def /name:libmpv-2.dll /out:mpv.lib /machine:x64`) and add its folder to the `LIB` environment variable.
4. Build the app, and put `libmpv-2.dll` next to `nostube.exe` or in a folder on your `PATH`:

   ```powershell
   cargo build --release
   .\target\release\nostube.exe
   ```

## Local video playback & file associations

You can open local video files directly from the command line on any platform:

```bash
nostube /path/to/video.mp4
```

- **macOS:** open **Settings → Playback → File Associations**. Click **Create association** to register `.mp4`, `.mov`, `.mkv`, `.mp3`, `.flac`, `.m4a`, `.ogg`/`.opus`, `.wav` and `.aiff` with Finder's **Open With** menu without changing your default player (`LSHandlerRank = Alternate`). When running as a standalone binary, this creates a lightweight launcher bundle at `~/Applications/nostube.app` that symlinks to the executable. You can optionally toggle Nostube as the default handler per format; turning it off restores your previous default player.
- **Linux:** the `.deb` installs `be.nostu.native.desktop` with `Exec=nostube %F` and `MimeType=video/mp4;video/quicktime;video/x-matroska;audio/mpeg;audio/flac;audio/mp4;audio/ogg;audio/wav;audio/aiff;`.

## Updating

Pull the latest source and build again:

```bash
git pull
cargo build --release
```

Your settings, history and cache stay where they are. See [Where data is stored](./data-locations).

## Uninstalling

Delete the source folder with the built program. The app's data stays on disk until you remove it. [Where data is stored](./data-locations) lists the folders for each platform.
