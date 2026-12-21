use gpui::{AnyElement, App, ClickEvent, ElementId, Window};

use crate::components::primitives::{ButtonSize, ButtonVariant, button};
use crate::i18n::{Language, tr};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SubscribeButtonSize {
    Compact,
    Regular,
}

impl From<SubscribeButtonSize> for ButtonSize {
    fn from(size: SubscribeButtonSize) -> Self {
        match size {
            SubscribeButtonSize::Compact => ButtonSize::Compact,
            SubscribeButtonSize::Regular => ButtonSize::Regular,
        }
    }
}

pub(crate) fn subscribe_button_variant(is_subscribed: bool) -> ButtonVariant {
    if is_subscribed {
        ButtonVariant::Secondary
    } else {
        ButtonVariant::Primary
    }
}

pub(crate) fn subscribe_button_label(lang: Language, is_subscribed: bool) -> &'static str {
    if is_subscribed {
        tr(lang, "subs.following")
    } else {
        tr(lang, "subs.follow")
    }
}

/// Shared Subscribe / Subscribed button backed by NIP-51 media follows (`kind 10020`).
pub(crate) fn subscribe_button(
    id: impl Into<ElementId>,
    lang: Language,
    is_subscribed: bool,
    size: SubscribeButtonSize,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    button(
        id,
        subscribe_button_label(lang, is_subscribed),
        subscribe_button_variant(is_subscribed),
        size.into(),
        on_click,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subscribe_button_labels_match_both_languages() {
        assert_eq!(subscribe_button_label(Language::De, false), "Abonnieren");
        assert_eq!(subscribe_button_label(Language::De, true), "Abonniert");
        assert_eq!(subscribe_button_label(Language::En, false), "Subscribe");
        assert_eq!(subscribe_button_label(Language::En, true), "Subscribed");
    }

    #[test]
    fn subscribe_button_variant_switches_between_primary_and_secondary() {
        assert_eq!(subscribe_button_variant(false), ButtonVariant::Primary);
        assert_eq!(subscribe_button_variant(true), ButtonVariant::Secondary);
    }

    #[test]
    fn subscribe_button_size_maps_to_button_size() {
        assert_eq!(
            ButtonSize::from(SubscribeButtonSize::Compact),
            ButtonSize::Compact
        );
        assert_eq!(
            ButtonSize::from(SubscribeButtonSize::Regular),
            ButtonSize::Regular
        );
    }
}
