//! mpv renders with Direct3D 11 into a child window of the GPUI window, and hardware-decoded
//! frames (D3D11VA) stay on the GPU all the way. DirectComposition draws the UI on top of the
//! child window; that takes a patched `gpui_renderer_d3d11` (see `vendor/`).
//!
//! The UI thread owns the host window and moves it. mpv puts its own window inside and keeps it
//! at the size of the host. The control thread reads what mpv should use through
//! [`GpuVideo::output`] and switches mpv over (see `mpv_window_output`). Until then, and if no
//! GPU output can be opened, mpv renders in software.

use std::ffi::{c_char, c_void};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use gpui::Window;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, SWP_HIDEWINDOW, SWP_NOACTIVATE, SWP_NOCOPYBITS, SWP_NOMOVE,
    SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SetWindowPos, WS_CHILD,
    WS_DISABLED, WS_EX_NOPARENTNOTIFY,
};
use windows_sys::w;

use super::{FrameGate, covering_pixels, mpv_color};
use crate::app::video_layer::VideoViewport;

/// What mpv should render to.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Output {
    /// Handle of the host window.
    pub window: isize,
    /// Colour of the bars around the picture, as an mpv option value.
    pub letterbox: String,
}

#[derive(Default)]
struct Shown {
    /// Physical pixels in the client area of the GPUI window; `None` while hidden.
    rect: Option<(i32, i32, i32, i32)>,
    letterbox: Option<String>,
}

pub(crate) struct GpuVideo {
    /// The host window, 0 if it could not be created. Unset before [`Self::attach`].
    host: OnceLock<isize>,
    shown: Mutex<Shown>,
    gate: Mutex<FrameGate>,
}

impl GpuVideo {
    /// `None` if software rendering was requested, or if GPUI does not use DirectComposition
    /// and so cannot draw the UI on top of a child window.
    pub(crate) fn new() -> Option<Self> {
        if std::env::var_os("NOSTUBE_VIDEO_RENDERER").is_some_and(|v| v == "software") {
            return None;
        }
        // Same test as in GPUI.
        if std::env::var("GPUI_DISABLE_DIRECT_COMPOSITION").is_ok_and(|v| v == "true" || v == "1") {
            return None;
        }
        Some(Self {
            host: OnceLock::new(),
            shown: Mutex::default(),
            gate: Mutex::default(),
        })
    }

    pub(crate) fn proc_address_fn(
        &self,
    ) -> unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void {
        unreachable!("mpv draws without a render context")
    }

    /// There is no GL context on Windows.
    pub(crate) fn make_current(&self) -> bool {
        true
    }

    pub(crate) fn release_current(&self) {}

    /// Whether a frame of the current source is being shown.
    pub(crate) fn has_frame(&self) -> bool {
        lock(&self.gate).has_frame
    }

    /// Drops the current picture. The window disappears with the next [`Self::place`].
    pub(crate) fn clear(&self) {
        lock(&self.gate).has_frame = false;
    }

    /// Drops the current picture and ignores frames until [`Self::load_started`] is called
    /// with the returned number.
    pub(crate) fn begin_load(&self) -> u64 {
        lock(&self.gate).begin_load()
    }

    /// mpv shows a frame of this load, so all that follow belong to it.
    pub(crate) fn load_started(&self, load: u64) {
        lock(&self.gate).load_started(load);
    }

    /// Ignores frames until the next [`Self::load_started`], without dropping the picture.
    pub(crate) fn load_ended(&self) {
        lock(&self.gate).close();
    }

    /// mpv has put the first frame after a load or seek into its window.
    pub(crate) fn frame_shown(&self) {
        let mut gate = lock(&self.gate);
        if gate.accepts_frames() {
            gate.has_frame = true;
        }
    }

    /// What mpv should render to, once the host window exists.
    pub(crate) fn output(&self) -> Option<Output> {
        let window = *self.host.get().filter(|&&host| host != 0)?;
        let letterbox = lock(&self.shown).letterbox.clone();
        Some(Output {
            window,
            letterbox: letterbox.unwrap_or_else(|| mpv_color(gpui::rgb(crate::BG_CANVAS))),
        })
    }

    /// Creates the hidden host window. Returns whether there is one; further calls only
    /// report that.
    pub(crate) fn attach(&self, window: &Window) -> bool {
        *self.host.get_or_init(|| create_host(window).unwrap_or(0)) != 0
    }

    /// Moves the picture to `viewport` (window coordinates from the top left), or hides it.
    pub(crate) fn place(&self, viewport: Option<VideoViewport>, window: &Window) {
        let Some(&host) = self.host.get().filter(|&&host| host != 0) else {
            return;
        };
        // The UI is always drawn on top of the child window, so the mini player, which lies on
        // top of the page, has no picture yet.
        let viewport = viewport.filter(|viewport| !viewport.in_front);
        let mut shown = lock(&self.shown);
        if let Some(viewport) = viewport {
            shown.letterbox = Some(mpv_color(viewport.letterbox));
        }
        let rect = viewport.map(|vp| covering_pixels(vp.bounds, window.scale_factor()));
        if shown.rect == rect {
            return;
        }
        shown.rect = rect;
        drop(shown);

        let keep = SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER;
        let (x, y, width, height) = rect.unwrap_or_default();
        let flags = match rect {
            Some(_) => keep | SWP_NOCOPYBITS | SWP_SHOWWINDOW,
            None => keep | SWP_NOMOVE | SWP_NOSIZE | SWP_HIDEWINDOW,
        };
        // SAFETY: Plain window call. If the GPUI window is gone, so is the host, and the call
        // fails without consequences.
        unsafe {
            SetWindowPos(
                host as HWND,
                std::ptr::null_mut(),
                x,
                y,
                width,
                height,
                flags,
            )
        };
    }
}

impl Drop for GpuVideo {
    /// The last owner is on the UI thread, which created the window, and mpv has been
    /// destroyed before. If GPUI has destroyed its window already, the call just fails.
    fn drop(&mut self) {
        if let Some(&host) = self.host.get().filter(|&&host| host != 0) {
            // SAFETY: Plain window call on a window of ours.
            unsafe { DestroyWindow(host as HWND) };
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// A window without content of its own. Being disabled, it passes all mouse input on to the
/// GPUI window and never gets the keyboard focus; the same goes for mpv's window inside.
fn create_host(window: &Window) -> Option<isize> {
    let RawWindowHandle::Win32(parent) = HasWindowHandle::window_handle(window).ok()?.as_raw()
    else {
        return None;
    };
    // SAFETY: `Static` is a system class, `parent` is the live window of this thread, and the
    // strings are static.
    let host = unsafe {
        CreateWindowExW(
            WS_EX_NOPARENTNOTIFY,
            w!("Static"),
            w!(""),
            WS_CHILD | WS_DISABLED,
            0,
            0,
            640,
            360,
            parent.hwnd.get() as HWND,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null(),
        )
    };
    if host.is_null() {
        eprintln!(
            "gpu_video: cannot create the video window ({}), using software",
            std::io::Error::last_os_error()
        );
        return None;
    }
    Some(host as isize)
}

/// Not used: mpv draws by itself (see `MPV_OWNS_OUTPUT`).
pub(crate) enum GpuRenderer {}

impl GpuRenderer {
    pub(crate) fn new(_: Arc<GpuVideo>) -> Self {
        unreachable!("mpv draws without a render context")
    }

    pub(crate) fn needs_redraw(&self) -> bool {
        match *self {}
    }

    pub(crate) fn render(&mut self, _: (u32, u32), _: impl FnOnce(u32, u32, u32) -> bool) -> bool {
        match *self {}
    }
}
