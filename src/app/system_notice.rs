//! Messages of the desktop, for news that come while the app is in the background.
//! Windows has none yet: there the news are only in the app.

/// Asks for permission the first time there is something to show.
#[cfg(target_os = "macos")]
pub(crate) fn show(title: &str, body: &str) {
    use block2::RcBlock;
    use objc2::runtime::Bool;
    use objc2_foundation::{NSBundle, NSError, NSString};
    use objc2_user_notifications::{
        UNAuthorizationOptions, UNMutableNotificationContent, UNNotificationRequest,
        UNUserNotificationCenter,
    };

    // Without an app bundle, as in development, the system ends the program.
    if NSBundle::mainBundle().bundleIdentifier().is_none() {
        return;
    }
    let content = UNMutableNotificationContent::new();
    content.setTitle(&NSString::from_str(title));
    content.setBody(&NSString::from_str(body));
    let id = NSString::from_str(&format!("{title}\n{body}"));
    let request = UNNotificationRequest::requestWithIdentifier_content_trigger(&id, &content, None);
    let answered = RcBlock::new(move |granted: Bool, _error: *mut NSError| {
        if granted.as_bool() {
            UNUserNotificationCenter::currentNotificationCenter()
                .addNotificationRequest_withCompletionHandler(&request, None);
        }
    });
    UNUserNotificationCenter::currentNotificationCenter()
        .requestAuthorizationWithOptions_completionHandler(
            UNAuthorizationOptions::Alert,
            &answered,
        );
}

#[cfg(target_os = "linux")]
pub(crate) fn show(title: &str, body: &str) {
    let (title, body) = (title.to_owned(), crate::startup::escape_markup(body));
    // The session bus may take its time.
    let thread = std::thread::Builder::new().name("system-notice".into());
    let _ = thread.spawn(move || {
        if let Err(err) = crate::startup::notify(&title, &body, false) {
            eprintln!("[alerts] cannot show a notification: {err}");
        }
    });
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(crate) fn show(_title: &str, _body: &str) {}
