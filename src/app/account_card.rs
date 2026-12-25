//! The popup of the signed-in account: who it is, how the signer is doing and what one can
//! do with the account.

use crate::accent;
use crate::icons::{Icon, icon};
use crate::*;
use gpui::ClickEvent;

const CARD_WIDTH: f32 = 340.0;
const BANNER_HEIGHT: f32 = 96.0;
const AVATAR_SIZE: f32 = 76.0;

/// Start and end of a long key, enough to recognize it.
fn shortened(key: &str) -> String {
    match (key.get(..12), key.get(key.len().saturating_sub(6)..)) {
        (Some(start), Some(end)) if key.len() > 20 => format!("{start}…{end}"),
        _ => key.to_owned(),
    }
}

/// A NIP-05 address as people read it: `_@domain` is just the domain.
fn readable_nip05(nip05: &str) -> &str {
    nip05.trim().trim_start_matches("_@")
}

impl NosTubeApp {
    pub(crate) fn render_account_card(&self, key: &str, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.settings.language;
        let profile = self.profiles.get(key);
        let (name, handle) = self.profile_labels(key, None);
        let address = profile
            .as_ref()
            .and_then(|p| p.nip05.as_deref())
            .map(readable_nip05)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .or(handle);
        let npub = Nip46PublicKey::parse(key)
            .ok()
            .and_then(|pk| pk.to_bech32().ok())
            .unwrap_or_else(|| key.to_owned());
        let banner = self.image(
            ImageKind::Banner,
            profile.as_ref().and_then(|p| p.banner.as_deref()),
            key,
        );
        let avatar = crate::render_avatar(key, self.avatar_image(key), &name, AVATAR_SIZE, true);
        let (status_color, status_label) = match self.account_signer_online {
            Some(true) => (0x22c55e, tr(lang, "profile.signer_connected")),
            Some(false) => (0xf59e0b, tr(lang, "profile.signer_unreachable")),
            None => (TEXT_MUTED, tr(lang, "profile.signer_checking")),
        };
        let check_tip: SharedString = tr(lang, "profile.check_signer").into();
        let copy_tip: SharedString = tr(lang, "profile.copy_npub").into();

        let header = div()
            .relative()
            .w_full()
            .h(px(BANNER_HEIGHT + AVATAR_SIZE / 2.0))
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(px(BANNER_HEIGHT))
                    .rounded_lg()
                    .overflow_hidden()
                    .bg(rgba(accent::tint(0x33)))
                    .children(banner.observer)
                    .when_some(banner.loaded, |el, image| {
                        el.child(img(image).size_full().object_fit(ObjectFit::Cover))
                    }),
            )
            .child(
                div()
                    .absolute()
                    .top_2()
                    .right_2()
                    .id("profile-close-btn")
                    .p_1p5()
                    .rounded_full()
                    .bg(rgba(0x00000099))
                    .hover(|s| s.bg(rgba(0x000000cc)))
                    .cursor_pointer()
                    .text_color(rgb(TEXT_PRIMARY))
                    .on_click(cx.listener(|this, _, _, cx| this.close_account_overlays(cx)))
                    .child(icon(Icon::X, 13.0)),
            )
            .child(
                div()
                    .absolute()
                    .bottom_0()
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .p(px(4.0))
                            .rounded_full()
                            .bg(rgb(BG_ELEVATED))
                            .child(avatar),
                    ),
            );

        let status = div()
            .id("profile-ping-btn")
            .flex()
            .items_center()
            .gap_1p5()
            .px_2p5()
            .py_1()
            .rounded_full()
            .bg(rgb(BG_BUTTON))
            .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
            .cursor_pointer()
            .text_xs()
            .text_color(rgb(TEXT_SECONDARY))
            .tooltip(move |_, cx| Self::tooltip_view(check_tip.clone(), cx))
            .on_click(cx.listener(|this, _, _, cx| this.check_signer_online(cx)))
            .child(div().size(px(7.0)).rounded_full().bg(rgb(status_color)))
            .child(status_label)
            .child(icon(Icon::RefreshCw, 11.0));

        let identity = div()
            .flex()
            .flex_col()
            .items_center()
            .gap_1()
            .w_full()
            .px_3()
            .child(
                div()
                    .max_w_full()
                    .truncate()
                    .text_lg()
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(TEXT_PRIMARY))
                    .child(name),
            )
            .when_some(address, |el, address| {
                el.child(
                    div()
                        .max_w_full()
                        .truncate()
                        .text_xs()
                        .text_color(rgb(TEXT_SECONDARY))
                        .child(address),
                )
            })
            .child(
                div()
                    .id("profile-copy-npub-btn")
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .px_2()
                    .py_0p5()
                    .rounded_md()
                    .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
                    .cursor_pointer()
                    .text_xs()
                    .text_color(rgb(TEXT_SECONDARY))
                    .tooltip(move |_, cx| Self::tooltip_view(copy_tip.clone(), cx))
                    .on_click(cx.listener(|this, _, _, cx| this.copy_account_npub(cx)))
                    .child(shortened(&npub))
                    .child(icon(Icon::Copy, 12.0)),
            )
            .child(div().mt_1().child(status));

        let own_key = key.to_owned();
        let actions = div()
            .flex()
            .flex_col()
            .pt_1()
            .border_t_1()
            .border_color(rgb(BORDER_SUBTLE))
            .child(account_row(
                "profile-own-btn",
                Icon::User,
                tr(lang, "profile.mine"),
                TEXT_PRIMARY,
                cx.listener(move |this, _, _, cx| {
                    this.close_account_overlays(cx);
                    this.open_author(own_key.clone(), vec![], cx);
                }),
            ))
            .child(account_row(
                "profile-history-btn",
                Icon::History,
                tr(lang, "profile.history"),
                TEXT_PRIMARY,
                cx.listener(|this, _, _, cx| {
                    this.close_account_overlays(cx);
                    this.push_nav_snapshot();
                    this.open_history_view(cx);
                }),
            ))
            .child(account_row(
                "profile-logout-btn",
                Icon::LogOut,
                tr(lang, "profile.logout"),
                TEXT_ERROR,
                cx.listener(|this, _, _, cx| this.logout_account(cx)),
            ));

        div()
            .flex()
            .flex_col()
            .gap_3()
            .w(px(CARD_WIDTH))
            .p_2()
            .rounded_2xl()
            .bg(rgb(BG_ELEVATED))
            .border_1()
            .border_color(rgb(BORDER_SUBTLE))
            .shadow_lg()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(header)
            .child(identity)
            .child(actions)
            .child(
                div()
                    .px_3()
                    .pb_2()
                    .text_size(px(11.0))
                    .text_color(rgb(TEXT_SECONDARY))
                    .child(tr(lang, "profile.body")),
            )
            .into_any_element()
    }
}

fn account_row(
    id: &'static str,
    symbol: Icon,
    label: &str,
    color: u32,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_3()
        .px_3()
        .py_2()
        .rounded_md()
        .hover(|s| s.bg(rgb(BG_BUTTON_HOVER)))
        .cursor_pointer()
        .text_sm()
        .text_color(rgb(color))
        .on_click(on_click)
        .child(icon(symbol, 15.0))
        .child(label.to_owned())
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_keys_keep_start_and_end() {
        assert_eq!(
            shortened("npub1abcdefghijklmnopqrstuvwxyz"),
            "npub1abcdefg…uvwxyz"
        );
        assert_eq!(shortened("short"), "short");
    }

    #[test]
    fn a_root_address_is_the_domain() {
        assert_eq!(readable_nip05(" _@example.com "), "example.com");
        assert_eq!(readable_nip05("ann@example.com"), "ann@example.com");
    }
}
