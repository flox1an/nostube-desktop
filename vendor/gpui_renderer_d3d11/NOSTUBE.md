# Patched copy of `gpui_renderer_d3d11` 0.3.0

Unmodified crates.io sources (Apache-2.0, see `LICENSE-APACHE`) except for one argument in
`DirectComposition::new` (`src/directx_renderer.rs`):

```diff
-CreateTargetForHwnd(hwnd, false)
+CreateTargetForHwnd(hwnd, true)
```

**Why:** the argument is called `topmost`. With `false` DirectComposition places GPUI's picture
behind the child windows of the GPUI window. On Windows mpv renders the video into such a child
window (`src/gpu_video/windows.rs`), so it would cover the whole player UI. With `true` the UI is
composited on top of the video. Windows without child windows look the same either way.

**Updating** (together with `gpui`):

1. Replace this directory with the new version from crates.io, keeping this file. `Cargo.toml.orig`
   and `Cargo.lock` are not needed.
2. Apply the change above again.
3. Run `cargo update -p gpui_renderer_d3d11`. Cargo warns about an unused patch if the version does
   not match the one `gpui_platform` asks for.

Drop the directory and the `[patch.crates-io]` entry once GPUI offers the option itself.
