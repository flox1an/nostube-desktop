use gpui::Window;
use windows_sys::Win32::System::Power::{
    ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, SetThreadExecutionState,
};

/// Keeps display and system awake. The state belongs to the calling thread, so this has to
/// stay on the UI thread; Windows drops it when that thread ends.
pub(crate) struct ScreenAwake {
    held: bool,
}

impl ScreenAwake {
    pub(crate) fn new(_: &Window) -> Self {
        Self { held: false }
    }

    pub(crate) fn set(&mut self, hold: bool) {
        if self.held == hold {
            return;
        }
        self.held = hold;
        let required = if hold {
            ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED
        } else {
            0
        };
        // SAFETY: Takes flags only.
        if unsafe { SetThreadExecutionState(ES_CONTINUOUS | required) } == 0 {
            static LOGGED: std::sync::Once = std::sync::Once::new();
            LOGGED.call_once(|| eprintln!("[awake] SetThreadExecutionState failed"));
        }
    }
}

impl Drop for ScreenAwake {
    fn drop(&mut self) {
        self.set(false);
    }
}
