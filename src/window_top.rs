//! Keeps a window above those of other apps. GPUI only knows this when a window is created,
//! so the platform is asked directly. Wayland offers no way to do it.

use gpui::Window;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

/// Fetched inside a GPUI update and used after it, because the system reports the change
/// back to GPUI at once (see `window_fit::NativeWindow`).
pub(crate) struct TopWindow(RawWindowHandle);

pub(crate) fn handle(window: &Window) -> Option<TopWindow> {
    Some(TopWindow(
        HasWindowHandle::window_handle(window).ok()?.as_raw(),
    ))
}

impl TopWindow {
    /// False where this cannot be done. Call on the main thread, while the window exists.
    pub(crate) fn set(&self, on_top: bool) -> bool {
        match self.0 {
            #[cfg(target_os = "macos")]
            RawWindowHandle::AppKit(handle) => macos::set(handle, on_top),
            #[cfg(target_os = "windows")]
            RawWindowHandle::Win32(handle) => windows::set(handle, on_top),
            #[cfg(target_os = "linux")]
            RawWindowHandle::Xcb(handle) => x11::set(handle.window.get(), on_top).is_ok(),
            _ => {
                let _ = on_top;
                false
            }
        }
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use objc2_app_kit::{NSView, NSWindowCollectionBehavior};
    use raw_window_handle::AppKitWindowHandle;

    const NORMAL_LEVEL: isize = 0;
    const FLOATING_LEVEL: isize = 3;

    pub(super) fn set(handle: AppKitWindowHandle, on_top: bool) -> bool {
        // SAFETY: GPUI's handle points at the window's live content view, and this runs on
        // the main thread.
        let view: &NSView = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
        let Some(window) = view.window() else {
            return false;
        };
        window.setLevel(if on_top { FLOATING_LEVEL } else { NORMAL_LEVEL });
        // Otherwise the window stays behind on the desktop where it was pinned.
        let mut behavior = window.collectionBehavior();
        behavior.set(NSWindowCollectionBehavior::CanJoinAllSpaces, on_top);
        window.setCollectionBehavior(behavior);
        true
    }
}

#[cfg(target_os = "windows")]
mod windows {
    use raw_window_handle::Win32WindowHandle;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos,
    };

    pub(super) fn set(handle: Win32WindowHandle, on_top: bool) -> bool {
        let order = if on_top { HWND_TOPMOST } else { HWND_NOTOPMOST };
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
        // SAFETY: GPUI's handle belongs to a live window of this process.
        unsafe { SetWindowPos(handle.hwnd.get() as _, order, 0, 0, 0, 0, flags) != 0 }
    }
}

#[cfg(target_os = "linux")]
mod x11 {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{ClientMessageEvent, ConnectionExt, EventMask};

    /// Asks the window manager, as the EWMH specification describes it.
    pub(super) fn set(window: u32, on_top: bool) -> anyhow::Result<()> {
        let (connection, screen) = x11rb::connect(None)?;
        let atom = |name: &[u8]| -> anyhow::Result<u32> {
            Ok(connection.intern_atom(false, name)?.reply()?.atom)
        };
        // Add or remove one state; the trailing 1 says that an application asks.
        let data = [u32::from(on_top), atom(b"_NET_WM_STATE_ABOVE")?, 0, 1, 0];
        let event = ClientMessageEvent::new(32, window, atom(b"_NET_WM_STATE")?, data);
        connection.send_event(
            false,
            connection.setup().roots[screen].root,
            EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
            event,
        )?;
        connection.flush()?;
        Ok(())
    }
}
