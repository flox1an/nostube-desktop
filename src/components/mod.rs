//! Reusable UI components organized into two layers:
//! - [`primitives`]: generic, Nostr-free UI building blocks (buttons, badges, menus, icon toggles)
//! - [`nostr`]: Nostr-specific components (NIP-51 subscribe button, NIP-57 zap badge)

pub(crate) mod nostr;
pub(crate) mod primitives;

pub(crate) use nostr::{SubscribeButtonSize, format_sats_amount, subscribe_button, zap_badge};
pub(crate) use primitives::{
    CARD_IMAGE_RADIUS, MenuPlacement, Thumbnail, ThumbnailSize, icon_toggle_button, popup_menu,
    popup_menu_item, thumbnail,
};
