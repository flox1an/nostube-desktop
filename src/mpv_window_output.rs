//! Switches mpv to its own Direct3D output in the window provided by `gpu_video::windows`.
//!
//! `NOSTUBE_MPV_GPU_CONTEXT` selects another `--gpu-context` of mpv, to track down driver
//! problems and to test the fallback.

use std::sync::Arc;

use super::ffi::{MpvHandle, error_string, get_string_property, run_command};
use crate::gpu_video::{GpuVideo, Output};

/// mpv tries these in order. `libmpv` is the software render context, which always exists.
const VIDEO_OUTPUTS: &str = "gpu-next,gpu,libmpv";

/// Used by the control thread only.
pub(super) struct WindowOutput {
    video: Arc<GpuVideo>,
    applied: Option<Output>,
    fallback_reported: bool,
}

impl WindowOutput {
    pub(super) fn new(video: Arc<GpuVideo>) -> Self {
        Self {
            video,
            applied: None,
            fallback_reported: false,
        }
    }

    /// Passes changes made by the UI thread on to mpv.
    pub(super) fn sync(&mut self, mpv: *mut MpvHandle) {
        let output = self.video.output();
        if output == self.applied {
            return;
        }
        let Some(output) = output else {
            return;
        };
        let set = |name: &str, value: &str| {
            let rc = run_command(mpv, &["set", name, value]);
            if rc < 0 {
                eprintln!("[mpv] cannot set {name}={value}: {}", error_string(rc));
            }
        };
        if self.applied.as_ref().map(|o| &o.letterbox) != Some(&output.letterbox) {
            set("background-color", &output.letterbox);
        }
        if self.applied.as_ref().map(|o| o.window) != Some(output.window) {
            // All input belongs to the app. Files dropped onto the video, too.
            for name in [
                "input-default-bindings",
                "input-vo-keyboard",
                "input-cursor",
                "input-media-keys",
                "drag-and-drop",
                "cursor-autohide",
            ] {
                set(name, "no");
            }
            let context = std::env::var("NOSTUBE_MPV_GPU_CONTEXT");
            set("gpu-context", context.as_deref().unwrap_or("d3d11"));
            set("wid", &output.window.to_string());
            // Decoders without zero-copy output are used as well, so this suits the
            // software output, too.
            set("hwdec", "auto-safe");
            set("vo", VIDEO_OUTPUTS);
        }
        self.applied = Some(output);
    }

    /// Playback has started or resumed after a seek, and mpv has shown the first frame.
    pub(super) fn first_frame_shown(&mut self, mpv: *mut MpvHandle) {
        match get_string_property(mpv, c"current-vo").as_deref() {
            // The software renderer delivers its frames through the render thread.
            Some("libmpv") => {
                if !std::mem::replace(&mut self.fallback_reported, true) {
                    eprintln!("[mpv] no GPU output available, rendering in software");
                }
            }
            Some(_) => self.video.frame_shown(),
            // Audio only.
            None => {}
        }
    }
}
