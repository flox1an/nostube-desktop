use gpui::ElementId;

use super::*;
use std::cell::RefCell;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_keys_without_local_profile_go_to_relays() {
        let keys = vec!["a".to_string(), "b".to_string(), "c".to_string()];
        let stored = ["b".to_string()].into_iter().collect();
        assert_eq!(network_profile_keys(&keys, &stored), vec!["a", "c"]);
    }
    #[test]
    fn profile_labels_keep_handle_and_hide_legacy_keys() {
        let key = "abcdef01".repeat(8);
        let mut profile = AuthorProfile {
            name: Some(" @alice ".into()),
            display_name: Some("Alice\nSmith".into()),
            ..Default::default()
        };
        assert_eq!(
            labels(Some(&profile), &key, None, Language::De),
            ("Alice Smith".into(), Some("@alice".into()))
        );
        profile.display_name = None;
        assert_eq!(
            labels(Some(&profile), &key, None, Language::De),
            ("@alice".into(), None)
        );
        for legacy in [&key[..8], &key, &short_pubkey(&key)] {
            assert_eq!(
                labels(None, &key, Some(legacy), Language::De).0,
                unknown_label(&key, Language::De)
            );
        }
        assert_eq!(labels(None, &key, Some("Alice"), Language::En).0, "Alice");
    }

    #[test]
    fn begin_frame_clears_requested_without_clearing_known_or_retry_after() {
        let key = "abcdef01".repeat(8);
        let profile = Arc::new(AuthorProfile {
            pubkey: key.clone(),
            display_name: Some("Alice".into()),
            ..Default::default()
        });
        let mut profiles = Profiles::default();
        profiles.known.insert(key.clone(), profile);
        profiles
            .retry_after
            .insert(key.clone(), Instant::now() + Duration::from_secs(60));
        profiles.requested.borrow_mut().push(key.clone());

        profiles.begin_frame();

        assert!(profiles.requested.borrow().is_empty());
        assert!(profiles.known.contains_key(&key));
        assert!(profiles.retry_after.contains_key(&key));
    }

    #[test]
    fn labels_fall_back_across_display_handle_hint_and_unknown() {
        let key = "abcdef01".repeat(8);
        let unknown_en = unknown_label(&key, Language::En);
        let unknown_de = unknown_label(&key, Language::De);

        // Missing profile and hint -> localized unknown.
        assert_eq!(
            labels(None, &key, None, Language::En),
            (unknown_en.clone(), None)
        );
        assert_eq!(labels(None, &key, None, Language::De), (unknown_de, None));

        // Blank/whitespace-only fields fall back to hint.
        let blank_profile = AuthorProfile {
            name: Some("   \n\t ".into()),
            display_name: Some("  ".into()),
            ..Default::default()
        };
        assert_eq!(
            labels(
                Some(&blank_profile),
                &key,
                Some("  Hint\nName "),
                Language::En
            ),
            ("Hint Name".into(), None)
        );

        // Bare "@" handle is ignored because formatted handle has length 1.
        let bare_at = AuthorProfile {
            name: Some("@@@".into()),
            display_name: None,
            ..Default::default()
        };
        assert_eq!(
            labels(Some(&bare_at), &key, None, Language::En),
            (unknown_en, None)
        );
    }

    #[test]
    fn labels_deduplicate_matching_display_name_and_handle() {
        let key = "abcdef01".repeat(8);
        let profile = AuthorProfile {
            name: Some("alice".into()),
            display_name: Some("@alice".into()),
            ..Default::default()
        };
        assert_eq!(
            labels(Some(&profile), &key, None, Language::En),
            ("@alice".into(), None)
        );

        // Multiple leading '@' are normalized to one.
        let normalized = AuthorProfile {
            name: Some("@@bob".into()),
            display_name: Some("Bob".into()),
            ..Default::default()
        };
        assert_eq!(
            labels(Some(&normalized), &key, None, Language::En),
            ("Bob".into(), Some("@bob".into()))
        );
    }

    #[test]
    fn labels_reject_hex_event_id_and_npub_values() {
        let key = "abcdef01".repeat(8);
        let other_hex = "12345678".repeat(8);
        let fake_npub = format!("npub1{}", "a".repeat(58));
        let unknown_en = unknown_label(&key, Language::En);

        for rejected in [other_hex.as_str(), fake_npub.as_str()] {
            let profile = AuthorProfile {
                name: Some(rejected.into()),
                display_name: Some(rejected.into()),
                ..Default::default()
            };
            assert_eq!(
                labels(Some(&profile), &key, Some(rejected), Language::En),
                (unknown_en.clone(), None)
            );
        }
    }

    #[test]
    fn labels_handle_empty_and_invalid_pubkeys() {
        let unknown_en = tr(Language::En, "profile.unknown").to_string();

        assert_eq!(
            labels(None, "", None, Language::En),
            (unknown_en.clone(), None)
        );
        assert_eq!(
            labels(None, "not-a-pubkey", Some("not-a-pubkey"), Language::En),
            (unknown_en, None)
        );

        let profile = AuthorProfile {
            display_name: Some("Valid Name".into()),
            name: Some("valid".into()),
            ..Default::default()
        };
        assert_eq!(
            labels(Some(&profile), "", None, Language::En),
            ("Valid Name".into(), Some("@valid".into()))
        );
    }
}

#[derive(Default)]
pub(super) struct Profiles {
    known: HashMap<String, Arc<AuthorProfile>>,
    requested: RefCell<Vec<String>>,
    retry_after: HashMap<String, Instant>,
    loading: bool,
}

impl Profiles {
    /// What is known about a person, without asking for it.
    pub(crate) fn get(&self, key: &str) -> Option<Arc<AuthorProfile>> {
        self.known.get(key).cloned()
    }

    pub(super) fn lightning_address(&self, pubkey: &str) -> Option<String> {
        self.known.get(pubkey)?.lud16.clone()
    }

    pub(super) fn begin_frame(&mut self) {
        self.requested.get_mut().clear();
    }
}

fn labels(
    profile: Option<&AuthorProfile>,
    key: &str,
    hint: Option<&str>,
    lang: Language,
) -> (String, Option<String>) {
    let clean = |s: &str| {
        let s = single_line(s);
        (!s.is_empty()
            && s != key
            && Some(s.as_str()) != key.get(..8)
            && s != short_pubkey(key)
            && !is_hex_event_id(&s)
            && !(s.starts_with("npub1") && s.len() >= 63))
            .then_some(s)
    };
    let handle = profile
        .and_then(|p| p.name.as_deref())
        .and_then(clean)
        .map(|name| format!("@{}", name.trim_start_matches('@')))
        .filter(|s| s.len() > 1);
    let display = profile
        .and_then(|p| p.display_name.as_deref())
        .and_then(clean);
    if let Some(name) = display {
        let secondary = handle.filter(|h| h != &name);
        return (name, secondary);
    }
    (
        handle
            .or_else(|| hint.and_then(clean))
            .unwrap_or_else(|| unknown_label(key, lang)),
        None,
    )
}

/// Keys that still need a relay query: those without a locally stored profile.
fn network_profile_keys(
    keys: &[String],
    stored: &std::collections::HashSet<String>,
) -> Vec<String> {
    keys.iter()
        .filter(|k| !stored.contains(k.as_str()))
        .cloned()
        .collect()
}

/// Name for an author without a usable profile name: the shortened npub
/// (`npub1abcd…wxyz`), or a localized "Unknown" when `key` is not a valid pubkey.
fn unknown_label(key: &str, lang: Language) -> String {
    use nostr_sdk::prelude::{PublicKey, ToBech32};
    let npub = is_hex_event_id(key)
        .then(|| PublicKey::from_hex(key).ok()?.to_bech32().ok())
        .flatten();
    match npub {
        Some(npub) => {
            let tail: String = npub.chars().skip(npub.chars().count() - 4).collect();
            format!("{}…{tail}", &npub[..10])
        }
        None => tr(lang, "profile.unknown").into(),
    }
}

impl NosTubeApp {
    pub(crate) fn remember_video_profiles(&mut self, videos: &[VideoItem]) {
        for profile in videos.iter().filter_map(|v| v.author_profile.as_ref()) {
            self.remember_profile(profile.clone());
        }
    }

    pub(super) fn remember_profile(&mut self, profile: Arc<AuthorProfile>) {
        if profile.picture.is_none() && profile.name.is_none() && profile.display_name.is_none() {
            return;
        }
        self.profiles.known.insert(profile.pubkey.clone(), profile);
    }

    // Rendering records demand only. The app loop dispatches one bounded batch at a time.
    pub(super) fn resolve_profiles(&mut self, cx: &mut Context<Self>) {
        if self.profiles.loading || self.profiles.requested.get_mut().is_empty() {
            return;
        }
        let now = Instant::now();
        let mut keys = Vec::new();
        for key in self.profiles.requested.get_mut().drain(..) {
            if self.profiles.known.contains_key(&key)
                || self
                    .profiles
                    .retry_after
                    .get(&key)
                    .is_some_and(|t| *t > now)
            {
                continue;
            }
            self.profiles
                .retry_after
                .insert(key.clone(), now + Duration::from_secs(120));
            keys.push(key);
            if keys.len() == 100 {
                break;
            }
        }
        if keys.is_empty() {
            return;
        }
        self.profiles.loading = true;
        let relays = self
            .session_state
            .relay_plan(&self.settings.relays)
            .read_relays;
        let ticket = self.session_state.current_ticket();
        // Local store first; only keys it has no profile for go to the relays, instead of
        // querying the network for every key in parallel. A stored profile is refreshed
        // from the relays when its author page is opened.
        let task = self.runtime.spawn(async move {
            use nostr::prelude::{Filter, Kind, PublicKey};
            let authors = keys.iter().filter_map(|k| PublicKey::from_hex(k).ok());
            let events =
                crate::local_relay::cached(Filter::new().kind(Kind::Metadata).authors(authors))
                    .await;
            let stored: std::collections::HashSet<String> =
                events.iter().map(|e| e.pubkey.to_hex()).collect();
            let local = nostr_feed::latest_profiles(events.iter());
            let missing = network_profile_keys(&keys, &stored);
            (local, missing)
        });
        cx.spawn(async move |this, cx| {
            let Ok((local, missing)) = task.await else {
                return;
            };
            if !local.is_empty() {
                let _ = this.update(cx, |app, cx| {
                    if app.session_state.is_current(&ticket) {
                        for profile in local.into_values() {
                            app.remember_profile(profile);
                        }
                        cx.notify();
                    }
                });
            }
            let result = if missing.is_empty() {
                Ok(Default::default())
            } else {
                let Ok(runtime) = this.read_with(cx, |app, _| app.runtime.clone()) else {
                    return;
                };
                runtime
                    .spawn(async move { nostr_feed::fetch_profiles(&missing, relays).await })
                    .await
            };
            let _ = this.update(cx, |this, cx| {
                this.profiles.loading = false;
                if this.session_state.is_current(&ticket)
                    && let Ok(found) = result
                {
                    for (key, profile) in found {
                        if !this.profiles.known.contains_key(&key) {
                            this.remember_profile(profile);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn profile_labels(&self, key: &str, hint: Option<&str>) -> (String, Option<String>) {
        let profile = self.profiles.known.get(key);
        if profile.is_none()
            && is_hex_event_id(key)
            && self
                .profiles
                .retry_after
                .get(key)
                .is_none_or(|t| Instant::now() >= *t)
        {
            self.profiles.requested.borrow_mut().push(key.to_owned());
        }
        labels(profile.map(Arc::as_ref), key, hint, self.settings.language)
    }

    pub(super) fn author_label(&self, video: &VideoItem) -> String {
        if is_local_video_item(video) {
            return tr(self.settings.language, "local.file").to_string();
        }
        self.profile_labels(&video.pubkey, video.author_name.as_deref())
            .0
    }

    pub(super) fn video_identity(&self, video: &VideoItem) -> AnyElement {
        if is_local_video_item(video) {
            return self.local_file_badge();
        }
        self.profile_identity(&video.pubkey, video.author_name.as_deref(), 20.)
    }

    /// The author of a video, linked to their profile.
    pub(super) fn video_author_link(&self, video: &VideoItem, cx: &Context<Self>) -> AnyElement {
        if is_local_video_item(video) {
            return self.local_file_badge();
        }
        self.profile_link(
            "video-author",
            &video.pubkey,
            video.author_name.as_deref(),
            20.,
            cx,
        )
    }

    /// Stands where the author would be: in the history and wherever else a file is listed.
    fn local_file_badge(&self) -> AnyElement {
        div()
            .flex()
            .child(
                div()
                    .px_1p5()
                    .rounded_sm()
                    .bg(rgb(BG_BUTTON))
                    .text_xs()
                    .text_color(rgb(TEXT_SECONDARY))
                    .child(tr(self.settings.language, "local.file")),
            )
            .into_any_element()
    }

    /// Avatar and name that open the person's profile.
    pub(super) fn profile_link(
        &self,
        id: impl Into<ElementId>,
        key: &str,
        hint: Option<&str>,
        size: f32,
        cx: &Context<Self>,
    ) -> AnyElement {
        let identity = self.profile_identity(key, hint, size);
        // The outer box may stretch; only the avatar and the name are clickable.
        div()
            .flex()
            .min_w_0()
            .child(self.link_to_profile(id, key, identity, cx))
            .into_any_element()
    }

    /// Makes `content` open the person's profile, also inside a card with its own click.
    pub(super) fn link_to_profile(
        &self,
        id: impl Into<ElementId>,
        key: &str,
        content: impl IntoElement,
        cx: &Context<Self>,
    ) -> AnyElement {
        if !is_real_author_pubkey(key) {
            return content.into_any_element();
        }
        let pubkey = key.to_owned();
        div()
            .id(id)
            .min_w_0()
            .cursor_pointer()
            .hover(|s| s.text_color(rgb(accent::text())).underline())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.close_account_overlays(cx);
                this.open_author(pubkey.clone(), vec![], cx);
            }))
            .child(content)
            .into_any_element()
    }

    pub(super) fn avatar_image(&self, key: &str) -> ImageSlot {
        let picture = self
            .profiles
            .known
            .get(key)
            .and_then(|p| p.picture.as_deref());
        self.image(ImageKind::Avatar, picture, key)
    }

    pub(super) fn profile_identity(&self, key: &str, hint: Option<&str>, size: f32) -> AnyElement {
        let (name, handle) = self.profile_labels(key, hint);
        let image = self.avatar_image(key);
        let stacked = size >= 32.;
        div()
            .flex()
            .items_center()
            .min_w_0()
            .gap_1p5()
            .when(is_real_author_pubkey(key), |el| {
                el.child(render_avatar(
                    key,
                    image,
                    if name == tr(self.settings.language, "profile.unknown")
                        || name.starts_with("npub1")
                    {
                        "?"
                    } else {
                        &name
                    },
                    size,
                    size >= 48.,
                ))
            })
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .when(stacked, |el| el.flex_col())
                    .when(!stacked, |el| el.items_center().gap_1())
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_xs()
                            .when(stacked, |el| el.text_sm().text_color(rgb(TEXT_PRIMARY)))
                            .when(size >= 48., |el| el.text_lg())
                            .child(name),
                    )
                    // One name inline (display name, else @name, else npub); the
                    // larger stacked layout (profile headers) also shows the handle.
                    .when_some(handle.filter(|_| stacked), |el, h| {
                        el.child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_xs()
                                .when(!stacked, |el| el.flex_shrink_0().max_w(px(88.)))
                                .text_color(rgb(0x9595aa))
                                .child(h),
                        )
                    }),
            )
            .into_any_element()
    }
}
