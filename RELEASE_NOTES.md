## Fixed

- **Linux with X11**: nostube crashed at startup on systems where OpenGL (EGL) offers no display for X11. It now goes on with Vulkan. Thanks to @alopatindev for the report ([#2](https://github.com/flox1an/nostube-desktop/issues/2)).
- **Linux**: if the Wayland compositor named by `WAYLAND_DISPLAY` does not answer, nostube uses X11 instead of crashing.
- **Lost terminal**: nostube no longer crashes when it cannot write its messages to the terminal it was started from.

## Improved

- **Errors at startup are visible** without a terminal: as a notification on Linux and as a message box on Windows. If no graphics driver was found, the message says how to check.
- **Video**: if the graphics card cannot be used when nostube starts, it falls back to software rendering in more cases.
- **Debian package**: it now requires `libmpv2`. The app never worked with `libmpv1`, which the package used to accept.

## Good to know

- **Windows is experimental.** GPU output has not been tested on real graphics hardware yet, and the mini player shows no picture there. `NOSTUBE_VIDEO_RENDERER=software` turns GPU output off.
- **macOS**: the app is not notarized, so macOS warns when you first open it.
- **Linux**: a working Vulkan or OpenGL driver is required. On X11 the video is rendered in software. Japanese text needs an installed Japanese font.
