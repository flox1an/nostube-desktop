//! Stand-in for platforms without GPU video output; no value of these types exists.

use std::ffi::c_void;
use std::sync::Arc;

use gpui::Window;

use crate::app::video_layer::VideoViewport;

pub(crate) enum GpuVideo {}

impl GpuVideo {
    pub(crate) fn new() -> Option<Self> {
        None
    }

    pub(crate) fn proc_address_fn(
        &self,
    ) -> unsafe extern "C" fn(*mut c_void, *const std::ffi::c_char) -> *mut c_void {
        match *self {}
    }

    pub(crate) fn make_current(&self) {
        match *self {}
    }

    pub(crate) fn release_current(&self) {
        match *self {}
    }

    pub(crate) fn has_frame(&self) -> bool {
        match *self {}
    }

    pub(crate) fn clear(&self) {
        match *self {}
    }

    pub(crate) fn begin_load(&self) -> u64 {
        match *self {}
    }

    pub(crate) fn load_started(&self, _: u64) {
        match *self {}
    }

    /// Puts the output underneath the window. Returns whether it can be shown there.
    pub(crate) fn attach(&self, _: &Window) -> bool {
        match *self {}
    }

    /// Moves the picture to `viewport` (window coordinates from the top left), or hides it.
    /// Called on every repaint of the video layer.
    pub(crate) fn place(&self, _: Option<VideoViewport>, _: &Window) {
        match *self {}
    }
}

pub(crate) struct GpuRenderer(Arc<GpuVideo>);

impl GpuRenderer {
    pub(crate) fn new(video: Arc<GpuVideo>) -> Self {
        Self(video)
    }

    pub(crate) fn needs_redraw(&self) -> bool {
        match *self.0 {}
    }

    pub(crate) fn render(&mut self, _: (u32, u32), _: impl FnOnce(u32, u32, u32) -> bool) -> bool {
        match *self.0 {}
    }
}
