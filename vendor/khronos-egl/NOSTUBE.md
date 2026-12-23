# Patched copy of `khronos-egl` 6.0.0

Unmodified crates.io sources (MIT or Apache-2.0, see `LICENSE-MIT` and `LICENSE-APACHE`) except for
the error handling in `src/lib.rs`, which panicked in two cases:

- **A call fails without an error code.** Every `Err(self.get_error().unwrap())` is now
  `Err(self.last_error())`, with a new internal method next to `get_error`:

  ```rust
  pub(crate) fn last_error(&self) -> Error {
      self.get_error().unwrap_or(Error::BadAccess)
  }
  ```

- **The error code is unknown**, since extensions define their own. In `get_error`:

  ```diff
  -Some(e.try_into().unwrap())
  +Some(e.try_into().unwrap_or(Error::BadAccess))
  ```

The `[[example]]` entries in `Cargo.toml` are removed, since the examples are not included.

**Why:** `eglGetPlatformDisplay` may return `EGL_NO_DISPLAY` without raising an error; the EGL
specification says so for a platform without a matching display. GPUI starts wgpu with Vulkan and
OpenGL, and wgpu skips a backend that returns an error, but the panic ended the app at startup
although Vulkan worked ([#2](https://github.com/flox1an/nostube-desktop/issues/2)). The GPU video
output (`src/gpu_video/linux/egl_surface.rs`) uses the same functions and falls back to software
rendering on errors.

**Updating:** replace this directory with the new version from crates.io, keeping this file, apply
the changes again and run `cargo update -p khronos-egl`.

Drop the directory and the `[patch.crates-io]` entry once `khronos-egl` handles these cases.
