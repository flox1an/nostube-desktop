//! Two dialogs: where to save a video, and changing one of the user's lists.

use super::library_lists::{DialogContent, LibraryDialog, ListId};
use crate::community::library::{LibraryPlaylistItem, resolve_playlist_items};
use crate::community::playlist_edit::{self, MAX_TITLE_CHARS, PlaylistChange};
use crate::components::primitives::text_input::apply_key;
use crate::local_file::readable_size;
use crate::saved_videos;
use crate::text_edit::{TextEditBuffer, TextInputOptions, TextKeyOutcome};
use crate::ui_controls::{ButtonVariant, action_button, checkbox, text_input};
use crate::*;

const TITLE_OPTIONS: TextInputOptions = TextInputOptions {
    multiline: false,
    max_chars: Some(MAX_TITLE_CHARS),
};

fn note(text: impl Into<SharedString>) -> gpui::Div {
    div()
        .text_xs()
        .text_color(rgb(TEXT_MUTED))
        .child(text.into())
}

/// One line of a list that is being changed.
struct Row {
    /// The entry of a playlist, or the canonical key of a video.
    key: String,
    title: String,
    /// None: nobody has this video any more.
    video: Option<VideoItem>,
    detail: Option<String>,
}

impl LibraryDialog {
    pub(super) fn focused_input(&mut self) -> Option<(&mut TextEditBuffer, TextInputOptions)> {
        self.typing.then_some((&mut self.title, TITLE_OPTIONS))
    }
}

impl NosTubeApp {
    /// Keys while a dialog is open. Nothing reaches the player.
    pub(crate) fn handle_library_dialog_key(
        &mut self,
        event: &KeyDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(dialog) = &mut self.library.dialog else {
            return false;
        };
        if event.keystroke.key == "escape" {
            self.close_library_dialog(cx);
            return true;
        }
        let Some((buffer, options)) = dialog.focused_input() else {
            return true;
        };
        match apply_key(buffer, event, options, cx) {
            TextKeyOutcome::Submit => self.submit_library_title(cx),
            TextKeyOutcome::Edited => cx.notify(),
            TextKeyOutcome::Cancel | TextKeyOutcome::Typed | TextKeyOutcome::Ignored => {}
        }
        true
    }

    fn submit_library_title(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = &self.library.dialog else {
            return;
        };
        let title = dialog.title.text.clone();
        match &dialog.content {
            DialogContent::Save(video) => {
                let video = video.clone();
                if self.create_playlist(&title, Some(&video), cx)
                    && let Some(dialog) = &mut self.library.dialog
                {
                    dialog.title.set_text("");
                    dialog.typing = false;
                }
            }
            DialogContent::Edit(ListId::Playlist(address)) => {
                let address = address.clone();
                self.change_playlist(address, PlaylistChange::Rename(title), cx);
            }
            DialogContent::Edit(_) => {}
        }
        cx.notify();
    }

    pub(crate) fn render_library_dialog(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let dialog = self.library.dialog.as_ref()?;
        let lang = self.settings.language;
        let (title, content) = match &dialog.content {
            DialogContent::Save(video) => (
                tr(lang, "library.save_title"),
                self.render_save_choices(dialog, video, cx),
            ),
            DialogContent::Edit(list) => (
                match list {
                    ListId::Later => tr(lang, "library.later"),
                    ListId::Saved => tr(lang, "library.on_device"),
                    ListId::Playlist(_) => tr(lang, "library.edit_title"),
                },
                self.render_list_editor(dialog, list, cx),
            ),
        };
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .child(div().text_base().font_weight(FontWeight::BOLD).child(title))
            .child(
                div()
                    .id("library-close")
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
                    .cursor_pointer()
                    .text_color(rgb(TEXT_MUTED))
                    .on_click(cx.listener(|this, _, _, cx| this.close_library_dialog(cx)))
                    .child(icons::icon(icons::Icon::X, 14.0)),
            );
        Some(
            div()
                .id("library-backdrop")
                .absolute()
                .inset_0()
                .bg(rgba(0x000000aa))
                .flex()
                .items_center()
                .justify_center()
                .p_4()
                .occlude()
                .on_click(cx.listener(|this, _, _, cx| this.close_library_dialog(cx)))
                .child(
                    div()
                        .id("library-card")
                        .w(px(420.0))
                        .max_w_full()
                        .max_h_full()
                        .p_5()
                        .rounded_2xl()
                        .bg(rgb(BG_ELEVATED))
                        .border_1()
                        .border_color(rgb(BORDER_SUBTLE))
                        .text_color(rgb(TEXT_PRIMARY))
                        .flex()
                        .flex_col()
                        .gap_4()
                        // Clicks inside must not reach the backdrop.
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(header)
                        .child(content),
                )
                .into_any_element(),
        )
    }

    fn own_playlists(&self) -> Vec<LibraryPlaylistItem> {
        self.library_snapshot().playlists
    }

    fn title_input(
        &self,
        dialog: &LibraryDialog,
        placeholder: &'static str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let placeholder = tr(self.settings.language, placeholder);
        text_input(
            "library-title",
            &dialog.title,
            placeholder,
            dialog.typing,
            false,
        )
        .flex_1()
        .on_click(cx.listener(|this, _, window, cx| {
            if let Some(dialog) = &mut this.library.dialog {
                dialog.typing = true;
            }
            this.focus_handle.focus(window, cx);
            cx.notify();
        }))
        .into_any_element()
    }

    fn render_save_choices(
        &self,
        dialog: &LibraryDialog,
        video: &VideoItem,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.settings.language;
        let later_video = video.clone();
        let later = checkbox(
            "library-later",
            self.library.saved.is_later(video),
            false,
            Some(tr(lang, "library.later").into()),
            None,
            cx.listener(move |this, _, _, cx| this.toggle_watch_later(&later_video, cx)),
        );
        let this_device = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(later)
            .children(self.render_download(dialog, video, cx))
            .child(note(tr(lang, "library.device_note")));

        let section = |label: &'static str| {
            div()
                .flex()
                .flex_col()
                .gap_2()
                .pt_3()
                .border_t_1()
                .border_color(rgb(BORDER_SUBTLE))
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(TEXT_SECONDARY))
                        .child(tr(lang, label)),
                )
        };
        let playlists = if self.account_session.is_none() {
            section("playlists.title").child(action_button(
                "library-login",
                tr(lang, "login.reason.playlist"),
                ButtonVariant::Secondary,
                cx.listener(|this, _, _, cx| {
                    this.close_library_dialog(cx);
                    this.open_login_panel_for(Some(LoginReason::Playlist), cx);
                }),
            ))
        } else {
            let video_ref = video.video_ref();
            let rows: Vec<AnyElement> = self
                .own_playlists()
                .into_iter()
                .enumerate()
                .map(|(index, playlist)| {
                    let inside = playlist_edit::contains(&playlist.item_refs, &video_ref);
                    let busy = self.playlist_busy(&playlist.address);
                    let change = if inside {
                        PlaylistChange::Remove(video_ref.clone())
                    } else {
                        PlaylistChange::Add(video_ref.clone())
                    };
                    let address = playlist.address;
                    checkbox(
                        ("library-playlist-choice", index),
                        inside,
                        busy,
                        Some(truncate_chars(&playlist.title, 48).into()),
                        busy.then(|| tr(lang, "library.saving").into()),
                        cx.listener(move |this, _, _, cx| {
                            this.change_playlist(address.clone(), change.clone(), cx);
                        }),
                    )
                })
                .collect();
            let create = if self.new_playlist_busy() {
                note(tr(lang, "library.saving")).into_any_element()
            } else {
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(self.title_input(dialog, "library.new_playlist", cx))
                    .child(action_button(
                        "library-create",
                        tr(lang, "library.create"),
                        ButtonVariant::Primary,
                        cx.listener(|this, _, _, cx| this.submit_library_title(cx)),
                    ))
                    .into_any_element()
            };
            section("playlists.title")
                .child(
                    div()
                        .id("library-playlist-choices")
                        .max_h(px(220.0))
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .children(rows),
                )
                .child(create)
                .child(note(tr(lang, "library.public_note")))
        };
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .text_sm()
                    .text_color(rgb(TEXT_SECONDARY))
                    .line_clamp(2)
                    .child(video.title.clone()),
            )
            .child(this_device)
            // Clips are no videos of their own, so other apps would not find them in a list.
            .when(video_ref::is_video_kind(video.kind), |el| {
                el.child(playlists)
            })
            .into_any_element()
    }

    /// Download, its progress, or deleting the file. None for videos that are not files.
    fn render_download(
        &self,
        dialog: &LibraryDialog,
        video: &VideoItem,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let lang = self.settings.language;
        let item = video.clone();
        if let Some(progress) = self.download_progress(video) {
            let label = match progress {
                Some(percent) => tf(lang, "library.downloading", &[&percent.to_string()]),
                None => tr(lang, "library.download_started").to_string(),
            };
            return Some(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(note(label))
                    .child(action_button(
                        "library-download-cancel",
                        tr(lang, "common.cancel"),
                        ButtonVariant::Ghost,
                        cx.listener(move |this, _, _, cx| this.cancel_download(&item, cx)),
                    ))
                    .into_any_element(),
            );
        }
        if self.library.saved.file_of(video).is_some() {
            let bytes = self.library.saved.entry(video).map_or(0, |s| s.bytes);
            let key = video.video_ref().canonical_key();
            return Some(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(note(tf(lang, "library.is_saved", &[&readable_size(bytes)])))
                    .child(self.delete_button(
                        dialog,
                        key,
                        move |this, cx| {
                            this.delete_saved_video(&item, cx);
                        },
                        cx,
                    ))
                    .into_any_element(),
            );
        }
        saved_videos::can_save(video).then(|| {
            action_button(
                "library-download",
                tr(lang, "library.download"),
                ButtonVariant::Secondary,
                cx.listener(move |this, _, _, cx| this.start_download(item.clone(), cx)),
            )
        })
    }

    /// Asks once more before anything is lost for good.
    fn delete_button(
        &self,
        dialog: &LibraryDialog,
        key: String,
        delete: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let sure = dialog.confirm.as_ref() == Some(&key);
        action_button(
            SharedString::from(format!("library-delete-{key}")),
            tr(
                self.settings.language,
                if sure {
                    "library.delete_sure"
                } else {
                    "library.delete"
                },
            ),
            if sure {
                ButtonVariant::Destructive
            } else {
                ButtonVariant::Ghost
            },
            cx.listener(move |this, _, _, cx| {
                if sure {
                    delete(this, cx);
                }
                if let Some(dialog) = &mut this.library.dialog {
                    dialog.confirm = (!sure).then(|| key.clone());
                }
                cx.notify();
            }),
        )
    }

    fn editor_rows(&self, list: &ListId) -> Option<Vec<Row>> {
        let row = |video: &VideoItem, detail| Row {
            key: video.video_ref().canonical_key(),
            title: video.title.clone(),
            video: Some(video.clone()),
            detail,
        };
        let saved = &self.library.saved;
        Some(match list {
            ListId::Later => saved.later.iter().map(|video| row(video, None)).collect(),
            ListId::Saved => saved
                .files
                .iter()
                .map(|file| row(&file.video, Some(readable_size(file.bytes))))
                .collect(),
            ListId::Playlist(address) => {
                let playlist = self
                    .own_playlists()
                    .into_iter()
                    .find(|playlist| playlist.address == *address)?;
                playlist
                    .item_refs
                    .into_iter()
                    .map(|key| {
                        let (videos, _) = resolve_playlist_items(
                            std::slice::from_ref(&key),
                            &self.community.known_videos,
                        );
                        let video = videos.into_iter().next();
                        let title = video.as_ref().map(|video| video.title.clone());
                        Row {
                            key,
                            title: title.unwrap_or_else(|| {
                                tr(self.settings.language, "library.missing").to_string()
                            }),
                            video,
                            detail: None,
                        }
                    })
                    .collect()
            }
        })
    }

    fn render_list_editor(
        &self,
        dialog: &LibraryDialog,
        list: &ListId,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.settings.language;
        let Some(rows) = self.editor_rows(list) else {
            return note(tr(lang, "library.playlist_gone")).into_any_element();
        };
        let address = match list {
            ListId::Playlist(address) => Some(address.clone()),
            _ => None,
        };
        let busy = address
            .as_deref()
            .is_some_and(|address| self.playlist_busy(address));
        let last = rows.len().saturating_sub(1);
        let empty = rows.is_empty();
        let rows: Vec<AnyElement> = rows
            .into_iter()
            .enumerate()
            .map(|(index, row)| self.render_editor_row(dialog, list, index, last, row, busy, cx))
            .collect();
        let content = div().flex().flex_col().gap_3().min_h_0();
        let content = match &address {
            Some(_) => content.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(self.title_input(dialog, "library.new_playlist", cx))
                    .child(action_button(
                        "library-rename",
                        tr(
                            lang,
                            if busy {
                                "library.saving"
                            } else {
                                "library.rename"
                            },
                        ),
                        ButtonVariant::Secondary,
                        cx.listener(|this, _, _, cx| this.submit_library_title(cx)),
                    )),
            ),
            None => content.when(*list == ListId::Saved && !empty, |el| {
                let total = readable_size(self.library.saved.total_bytes());
                let folder = self.library.saved.dir().to_path_buf();
                el.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(note(tf(lang, "library.total", &[&total])))
                        .child(action_button(
                            "library-folder",
                            tr(lang, "library.show_folder"),
                            ButtonVariant::Ghost,
                            move |_, _, cx| cx.reveal_path(&folder),
                        )),
                )
            }),
        };
        content
            .child(if empty {
                note(tr(lang, "playlist.empty")).into_any_element()
            } else {
                div()
                    .id("library-rows")
                    .max_h(px(360.0))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .children(rows)
                    .into_any_element()
            })
            .children(address.map(|address| {
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(note(tr(lang, "library.public_note")))
                    .child(self.delete_button(
                        dialog,
                        String::new(),
                        move |this, cx| {
                            this.delete_playlist(&address, cx);
                            this.close_library_dialog(cx);
                        },
                        cx,
                    ))
            }))
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_editor_row(
        &self,
        dialog: &LibraryDialog,
        list: &ListId,
        index: usize,
        last: usize,
        row: Row,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let button = |name: &'static str, icon, enabled: bool| {
            div()
                .id((name, index))
                .p_1()
                .rounded_md()
                .text_color(rgb(if enabled { TEXT_SECONDARY } else { BG_BUTTON }))
                .when(enabled, |el| {
                    el.cursor_pointer().hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
                })
                .child(icons::icon(icon, 14.0))
        };
        let missing = row.video.is_none();
        let controls = div().flex().items_center().flex_shrink_0();
        let controls = match list {
            ListId::Playlist(address) => {
                let change = |change: PlaylistChange| {
                    let address = address.clone();
                    cx.listener(move |this: &mut Self, _: &gpui::ClickEvent, _, cx| {
                        this.change_playlist(address.clone(), change.clone(), cx);
                    })
                };
                let step = |up| PlaylistChange::Move {
                    entry: row.key.clone(),
                    up,
                };
                let (up, down) = (!busy && index > 0, !busy && index < last);
                controls
                    .child(
                        button("library-up", icons::Icon::ArrowUp, up)
                            .when(up, |el| el.on_click(change(step(true)))),
                    )
                    .child(
                        button("library-down", icons::Icon::ArrowDown, down)
                            .when(down, |el| el.on_click(change(step(false)))),
                    )
                    .child(
                        button("library-remove", icons::Icon::X, !busy).when(!busy, |el| {
                            el.on_click(change(PlaylistChange::RemoveEntry(row.key.clone())))
                        }),
                    )
            }
            ListId::Later => controls.children(row.video.map(|video| {
                button("library-remove", icons::Icon::X, true).on_click(
                    cx.listener(move |this, _, _, cx| this.toggle_watch_later(&video, cx)),
                )
            })),
            ListId::Saved => controls.children(row.video.map(|video| {
                self.delete_button(
                    dialog,
                    row.key.clone(),
                    move |this, cx| this.delete_saved_video(&video, cx),
                    cx,
                )
            })),
        };
        div()
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .py_1()
            .rounded_md()
            .bg(rgb(BG_CARD))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_xs()
                    .text_color(rgb(if missing { TEXT_MUTED } else { TEXT_PRIMARY }))
                    .child(crate::single_line(&row.title)),
            )
            .children(row.detail.map(|detail| note(detail).flex_shrink_0()))
            .child(controls)
            .into_any_element()
    }
}
