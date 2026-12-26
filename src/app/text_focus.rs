//! Which text input of the main window gets what the system types.

use crate::components::primitives::system_input::TextInputHost;
use crate::text_edit::{MULTILINE, TextEditBuffer, TextInputOptions};
use crate::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FocusedInput {
    ZapDialog,
    Library,
    Community,
    AudioFilter,
    Search,
}

impl NosTubeApp {
    /// The same order as in `handle_key_down`.
    fn focused_input(&self) -> Option<FocusedInput> {
        if self.shortcuts_open || self.update_dialog_open() || self.login_panel_open {
            None
        } else if self.zaps.dialog.is_some() {
            self.zap_form_open().then_some(FocusedInput::ZapDialog)
        } else if let Some(dialog) = &self.library.dialog {
            dialog.typing.then_some(FocusedInput::Library)
        } else if self.onboarding_step().is_some() {
            None
        } else if self.community_input_ready() {
            Some(FocusedInput::Community)
        } else if self.audio.filter_focused {
            Some(FocusedInput::AudioFilter)
        } else {
            self.search_focused.then_some(FocusedInput::Search)
        }
    }

    pub(crate) fn has_focused_input(&self) -> bool {
        self.focused_input().is_some()
    }
}

impl TextInputHost for NosTubeApp {
    fn with_text_input<R>(
        &mut self,
        edit: impl FnOnce(&mut TextEditBuffer, TextInputOptions) -> R,
    ) -> Option<R> {
        match self.focused_input()? {
            FocusedInput::ZapDialog => {
                let (buffer, options) = self.zaps.dialog.as_mut()?.focused_input();
                Some(edit(buffer, options))
            }
            FocusedInput::Library => {
                let (buffer, options) = self.library.dialog.as_mut()?.focused_input()?;
                Some(edit(buffer, options))
            }
            FocusedInput::Community => self.with_community_editor(|buffer| edit(buffer, MULTILINE)),
            FocusedInput::AudioFilter => Some(edit(
                &mut self.audio.filter,
                app::audio_view::AUDIO_FILTER_OPTIONS,
            )),
            FocusedInput::Search => Some(edit(&mut self.search_input, SEARCH_INPUT_OPTIONS)),
        }
    }

    fn text_input_changed(&mut self, cx: &mut Context<Self>) {
        if let Some(dialog) = &mut self.zaps.dialog {
            dialog.error = None;
        }
        if self.audio.filter_focused {
            self.refresh_audio_search(cx);
        }
        cx.notify();
    }
}
