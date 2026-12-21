# Installation

There are no prebuilt downloads yet. You build Nostube Desktop from source with the Rust toolchain. The app needs [libmpv](https://mpv.io/) for video playback, on every platform.

| Platform | Status                                          |
| -------- | ----------------------------------------------- |
| macOS    | Supported, this is where the app is developed   |
| Linux    | Builds with the packages below                  |
| Windows  | Not tested yet, see [Windows](#windows)         |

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

1. Install libmpv and pkg-config. On Debian and Ubuntu:

   ```bash
   sudo apt install libmpv-dev pkg-config
   ```

   On Fedora the package is `mpv-libs-devel`, on Arch Linux `mpv`.

2. The interface toolkit GPUI also needs the usual X11, Wayland, font and Vulkan development packages. The [Zed Linux build guide](https://zed.dev/docs/development/linux) lists them for each distribution. Zed uses the same toolkit.

3. Build and start the app:

   ```bash
   cargo build --release
   ./target/release/nostube
   ```

To sign in, the app stores its connection in the Secret Service. A keyring daemon such as GNOME Keyring or KWallet must be running. See [Login credentials](./data-locations#login-credentials).

## Windows

::: warning Not tested yet
Nostube Desktop has not been built or run on Windows yet. The steps below are what it should take. Expect problems, and read [Data locations on Windows](./data-locations#windows) before you use it: the app does not use the usual Windows folders yet.
:::

1. Install Rust with [rustup](https://rustup.rs) and the Visual Studio C++ build tools it asks for.
2. Get libmpv for Windows, for example the `mpv-dev` archive from the [mpv Windows builds](https://sourceforge.net/projects/mpv-player-windows/files/libmpv/). It contains `libmpv-2.dll`.
3. Make the library findable for the linker. The build links against `mpv`, through pkg-config if it finds it and otherwise by name. With the MSVC toolchain you may have to create an import library `mpv.lib` from the DLL first, and add its folder to the `LIB` environment variable.
4. Build the app, and put `libmpv-2.dll` next to `nostube.exe` or in a folder on your `PATH`:

   ```powershell
   cargo build --release
   .\target\release\nostube.exe
   ```

## Updating

Pull the latest source and build again:

```bash
git pull
cargo build --release
```

Your settings, history and cache stay where they are. See [Where data is stored](./data-locations).

## Uninstalling

Delete the source folder with the built program. The app's data stays on disk until you remove it. [Where data is stored](./data-locations) lists the folders for each platform.
