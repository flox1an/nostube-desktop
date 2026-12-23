//! Short introduction on the first start: language, account, a few hints.

use std::path::Path;

use crate::components::primitives::language_picker;
use crate::ui_controls::{ButtonVariant, action_button};
use crate::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OnboardingStep {
    Language,
    Account,
    Hints,
}

impl OnboardingStep {
    fn number(self) -> usize {
        match self {
            Self::Language => 1,
            Self::Account => 2,
            Self::Hints => 3,
        }
    }

    fn next(self) -> Option<Self> {
        match self {
            Self::Language => Some(Self::Account),
            Self::Account => Some(Self::Hints),
            Self::Hints => None,
        }
    }

    /// The sign-in step is over as soon as there is an account.
    fn visible(self, signed_in: bool) -> Self {
        match self {
            Self::Account if signed_in => Self::Hints,
            step => step,
        }
    }
}

fn should_show(pending: bool, opened_media: bool, signed_in: bool) -> bool {
    pending && !opened_media && !signed_in
}

/// Whether the app was started with a file or URL. macOS adds options like `-psn_...`.
fn has_media_argument(args: impl IntoIterator<Item = String>) -> bool {
    args.into_iter()
        .any(|arg| !arg.is_empty() && !arg.starts_with('-'))
}

/// The system's language if there is a translation, otherwise English.
fn language_for_locale(locale: Option<&str>) -> Language {
    locale
        .and_then(Language::from_locale)
        .unwrap_or(Language::En)
}

/// `false` if in doubt: the directory is unknown or cannot be read.
fn is_unused(dir: Option<&Path>) -> bool {
    dir.is_some_and(|dir| match std::fs::read_dir(dir) {
        Ok(mut entries) => entries.next().is_none(),
        Err(err) => err.kind() == std::io::ErrorKind::NotFound,
    })
}

/// Whether the app has never run here. Must be asked before anything writes to its
/// directories: settings, history and the local relay all leave files there.
pub(crate) fn is_new_installation() -> bool {
    is_unused(paths::data_dir().as_deref()) && is_unused(paths::cache_dir().as_deref())
}

/// Notes in the settings of a new installation that the introduction is still to come. It
/// may have to wait for a later start.
pub(crate) fn prepare(settings: &mut AppSettings) {
    settings.onboarding_pending = true;
    settings.language = language_for_locale(sys_locale::get_locale().as_deref());
    if let Err(err) = settings.save() {
        eprintln!("[settings] could not save: {err}");
    }
}

impl NosTubeApp {
    pub(crate) fn start_onboarding(&mut self, opened_file: bool, cx: &mut Context<Self>) {
        let args = std::env::args_os().skip(1);
        let opened_media =
            opened_file || has_media_argument(args.map(|arg| arg.to_string_lossy().into_owned()));
        let pending = self.settings.onboarding_pending;
        let signed_in = self.account_session.is_some();
        if should_show(pending, opened_media, signed_in) {
            self.onboarding = Some(OnboardingStep::Language);
        } else if pending && signed_in {
            self.finish_onboarding(cx);
        }
    }

    /// The step on screen. The sign-in panel takes its place while open.
    pub(super) fn onboarding_step(&self) -> Option<OnboardingStep> {
        self.onboarding
            .filter(|_| !self.login_panel_open)
            .map(|step| step.visible(self.account_session.is_some()))
    }

    fn finish_onboarding(&mut self, cx: &mut Context<Self>) {
        self.onboarding = None;
        self.apply_settings_change(false, cx, |s, _, _| s.onboarding_pending = false);
        cx.notify();
    }

    fn advance_onboarding(&mut self, cx: &mut Context<Self>) {
        match self.onboarding_step().and_then(OnboardingStep::next) {
            Some(step) => {
                self.onboarding = Some(step);
                cx.notify();
            }
            None => self.finish_onboarding(cx),
        }
    }

    /// Returns whether the introduction is open; it then keeps all keys to itself.
    pub(crate) fn handle_onboarding_key(
        &mut self,
        key: &str,
        modified: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(step) = self.onboarding_step() else {
            return false;
        };
        match (key, step) {
            ("escape", _) => self.finish_onboarding(cx),
            _ if modified => {}
            ("enter", OnboardingStep::Account) => self.open_login_panel_for(None, cx),
            ("enter", _) => self.advance_onboarding(cx),
            // The last step names this key.
            ("s", OnboardingStep::Hints) => {
                self.finish_onboarding(cx);
                self.open_settings(cx);
            }
            _ => {}
        }
        true
    }

    pub(crate) fn render_onboarding(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let step = self.onboarding_step()?;
        let lang = self.settings.language;
        let text = |key: &'static str| {
            div()
                .text_sm()
                .text_color(rgb(TEXT_SECONDARY))
                .child(tr(lang, key).to_string())
        };
        let next = |label: &'static str, variant, cx: &mut Context<Self>| {
            action_button(
                "onboarding-next",
                tr(lang, label).to_string(),
                variant,
                cx.listener(|this, _, _, cx| this.advance_onboarding(cx)),
            )
        };

        let body = div().flex().flex_col().gap_3();
        let buttons = div().flex().flex_row().justify_end().gap_2();
        let (body, buttons) = match step {
            OnboardingStep::Language => {
                let app = cx.entity();
                let languages = language_picker(lang, |language| {
                    let app = app.clone();
                    Box::new(move |_, cx| {
                        app.update(cx, |this, cx| {
                            this.apply_settings_change(false, cx, |s, _, _| s.language = language);
                            cx.notify();
                        });
                    })
                });
                (
                    body.child(text("onboarding.language")).child(languages),
                    buttons.child(next("onboarding.next", ButtonVariant::Primary, cx)),
                )
            }
            OnboardingStep::Account => (
                body.child(text("onboarding.account")),
                buttons
                    .child(next("onboarding.guest", ButtonVariant::Secondary, cx))
                    .child(action_button(
                        "onboarding-sign-in",
                        tr(lang, "topbar.sign_in").to_string(),
                        ButtonVariant::Primary,
                        cx.listener(|this, _, _, cx| this.open_login_panel_for(None, cx)),
                    )),
            ),
            OnboardingStep::Hints => (
                body.child(text("onboarding.shorts"))
                    .child(text("onboarding.live"))
                    .child(text("onboarding.settings")),
                buttons.child(next("onboarding.done", ButtonVariant::Primary, cx)),
            ),
        };

        let header = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_base()
                    .font_weight(FontWeight::BOLD)
                    .child(tr(lang, "onboarding.title").to_string()),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(TEXT_MUTED))
                    .child(format!("{}/3", step.number())),
            );
        let footer = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .child(action_button(
                "onboarding-skip",
                tr(lang, "onboarding.skip").to_string(),
                ButtonVariant::Ghost,
                cx.listener(|this, _, _, cx| this.finish_onboarding(cx)),
            ))
            .child(buttons);
        Some(ui_controls::overlay_card(
            "onboarding-overlay",
            520.0,
            div()
                .flex()
                .flex_col()
                .gap_5()
                .child(header)
                .child(body)
                .child(footer),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shows_only_on_a_normal_first_start_without_account() {
        assert!(should_show(true, false, false));
        assert!(!should_show(true, true, false));
        assert!(!should_show(true, false, true));
        for (opened_media, signed_in) in
            [(false, false), (false, true), (true, false), (true, true)]
        {
            assert!(!should_show(false, opened_media, signed_in));
        }
    }

    #[test]
    fn files_and_urls_count_as_media_but_options_do_not() {
        let has_media = |args: &[&str]| has_media_argument(args.iter().map(|a| a.to_string()));
        assert!(!has_media(&[]));
        assert!(!has_media(&["-psn_0_12345", ""]));
        assert!(has_media(&["/home/me/video.mp4"]));
        assert!(has_media(&["-psn_0_12345", "https://nostu.be/v/abc"]));
    }

    #[test]
    fn unsupported_system_languages_become_english() {
        for locale in ["de", "de-DE", "de_AT.UTF-8", "DE-ch", "de@euro"] {
            assert_eq!(language_for_locale(Some(locale)), Language::De, "{locale}");
        }
        assert_eq!(language_for_locale(Some("fr-CA")), Language::Fr);
        for locale in ["en-US", "nl-NL", "den", "C", ""] {
            assert_eq!(language_for_locale(Some(locale)), Language::En, "{locale}");
        }
        assert_eq!(language_for_locale(None), Language::En);
    }

    #[test]
    fn any_file_marks_the_installation_as_used() {
        let dir = std::env::temp_dir().join(format!("nostube-onboarding-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(is_unused(Some(&dir)));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(is_unused(Some(&dir)));
        std::fs::write(dir.join("history.json"), "[]").unwrap();
        assert!(!is_unused(Some(&dir)));
        // Not a directory, so it cannot be listed.
        assert!(!is_unused(Some(&dir.join("history.json"))));
        assert!(!is_unused(None));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn three_steps_and_no_sign_in_with_an_account() {
        use OnboardingStep::{Account, Hints, Language};
        assert_eq!(Language.next(), Some(Account));
        assert_eq!(Account.next(), Some(Hints));
        assert_eq!(Hints.next(), None);
        assert_eq!(Account.visible(false), Account);
        assert_eq!(Account.visible(true), Hints);
        assert_eq!(Language.visible(true), Language);
    }
}
