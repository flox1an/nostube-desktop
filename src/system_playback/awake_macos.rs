use gpui::Window;
use objc2::rc::Retained;
use objc2::runtime::{NSObjectProtocol, ProtocolObject};
use objc2_foundation::{NSActivityOptions, NSProcessInfo, NSString};

/// Keeps display and system awake through an `NSProcessInfo` activity.
pub(crate) struct ScreenAwake {
    activity: Option<Retained<ProtocolObject<dyn NSObjectProtocol>>>,
}

impl ScreenAwake {
    pub(crate) fn new(_: &Window) -> Self {
        Self { activity: None }
    }

    pub(crate) fn set(&mut self, hold: bool) {
        let process = NSProcessInfo::processInfo();
        if let Some(activity) = self.activity.take_if(|_| !hold) {
            // SAFETY: The token comes from `beginActivityWithOptions` and is used up here.
            unsafe { process.endActivity(&activity) };
        } else if hold && self.activity.is_none() {
            let options =
                NSActivityOptions::IdleDisplaySleepDisabled | NSActivityOptions::UserInitiated;
            let reason = NSString::from_str(super::AWAKE_REASON);
            self.activity = Some(process.beginActivityWithOptions_reason(options, &reason));
        }
    }
}

impl Drop for ScreenAwake {
    fn drop(&mut self) {
        self.set(false);
    }
}
