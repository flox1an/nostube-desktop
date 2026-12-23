//! A panel of Unicode emoji, one category at a time. The list is the one of the web app.

use gpui::{AnyElement, App, Window, div, prelude::*, px, rgb, rgba};

use crate::accent;
use crate::ui_controls::{CONTENT_PANEL_BG, DIVIDER};

const HOVER_BG: u32 = 0xffffff14;

/// Emoji by category, separated by spaces. The first one of each stands for it.
const CATEGORIES: [&str; 6] = [
    // Smileys
    "😀 😃 😄 😁 😅 😂 🤣 😊 😇 🙂 😉 😍 🥰 😘 😋 😛 🤪 😜 🤨 🧐 🤓 😎 🥳 😏 😒 😞 😔 😟 😕 🙁 😣 😖 😫 😩 🥺 😢 😭 😤 😠 😡 🤬 😷 🤒 🤕 🤢 🤮 🤧 🥵 🥶 🥴 😵 🤯 🤠 😈 🤡 💩 👻 👽 🤖 😺 😸 😹 😻 😼 😽 🙀 😿 😾",
    // Animals
    "🐶 🐱 🐭 🐹 🐰 🦊 🐻 🐼 🐨 🐯 🦁 🐮 🐷 🐸 🐵 🐔 🐧 🐦 🐤 🦆 🦅 🦉 🦇 🐺 🐗 🐴 🦄 🐝 🐛 🦋 🐌 🐞 🐜 🕷️ 🕸️ 🐢 🐍 🦎 🦖 🦕 🐙 🦑 🦐 🦀 🐡 🐠 🐟 🐬 🐳 🦈 🐊 🐅 🐆 🦓 🦍 🐘 🦏 🐪 🦒 🦘 🐃 🐄 🐎 🐖 🐏 🐐 🦌 🐕 🐩 🐈 🐓 🦃 🕊️ 🐇 🐁 🐿️ 🦔",
    // Food
    "🍎 🍏 🍐 🍊 🍋 🍌 🍉 🍇 🍓 🍈 🍒 🍑 🥭 🍍 🥥 🥝 🍅 🍆 🥑 🥦 🥬 🥒 🌶️ 🌽 🥕 🥔 🍞 🥐 🥖 🥨 🥯 🥞 🧇 🧀 🍖 🍗 🥩 🥓 🍔 🍟 🍕 🌭 🥪 🌮 🌯 🍜 🍝 🍛 🍣 🍱 🥟 🍤 🍙 🍚 🍪 🎂 🍰 🧁 🥧 🍫 🍬 🍭 🍮 🍦 🍧 🍩 ☕ 🍵 🧉 🥛 🍼 🍺 🍻 🥂 🍷 🥃 🍸 🍹 🍾 🍶",
    // Activities
    "⚽ 🏀 🏈 ⚾ 🥎 🎾 🏐 🏉 🥏 🏓 🏸 🏒 🏑 🥅 🏏 🪃 🥊 🥋 ⛸️ 🎣 🤿 🎽 🎿 🛷 🏂 🪂 🏋️ 🤼 🤸 ⛹️ 🤺 🤾 🏌️ 🏇 🧘 🏄 🏊 🤽 🚣 🚴 🚵 🏎️ 🏍️ 🤹 🎪 🎭 🎨 🎬 🎤 🎧 🎼 🎹 🥁 🎷 🎺 🎸 🎻 🎲 ♟️ 🎯 🎳 🎮 🎰",
    // Objects
    "⌚ 📱 📲 💻 ⌨️ 🖥️ 🖨️ 🖱️ 🕹️ 🖲️ 📷 📸 📹 🎥 💡 🔦 🕯️ 🗑️ 🛢️ 💸 💵 💴 💶 💷 💰 💳 💎 ⚖️ 🪜 🔧 🔨 🛠️ ⛏️ 🔩 ⚙️ ⛓️ 🔗 🔪 🗡️ 🔫 🛡️ 🚬 ⚰️ ⚱️ 🏺 🔮 📿 💈 ⚗️ 🔬 🔭 📡 💉 💊 🩹 🩺 🚪 🛏️ 🛋️ 🚽 🚿 🛁 🪥 🧺 🧻 🧼 🧽 🧹 🧴 🛎️ 🔑 🗝️ 🪪 ✉️ 📧 📨 📩 📤 📥 📦 📫 📪 📬 📭 📮 🗳️ ✏️ ✒️ 🖋️ 🖊️ 🖍️ 🖌️ 📝 📁 📂 🗂️ 📅 📆 🗓️ 🗒️ 📈 📉 📊 📋 📌 📍 📎 🖇️ 📏 📐 ✂️ 🪚 🪛 🪓 🦯 🪝 🧲 🪞 🪟 🪠 🛍️ 🛒 🎁 🎈 🎉 🎊 🪅 🧧 🎀 🪄 🪆 🪩 🫧",
    // Symbols
    "❤️ 🧡 💛 💚 💙 💜 🖤 🤍 🤎 💔 ❣️ 💕 💞 💓 💗 💖 💘 💝 💯 💢 💥 🔥 ✨ 🌟 💫 ❕ ❓ ⁉️ ‼️ ⬆️ ↗️ ➡️ ↘️ ⬇️ ↙️ ⬅️ ↖️ ↕️ ↔️ ↩️ ↪️ ⤴️ ⤵️ ⚛️ 🕉️ ✡️ ☸️ ☯️ ✝️ ☦️ ☪️ ☮️ 🕎 🔯 ♈ ♉ ♊ ♋ ♌ ♍ ♎ ♏ ♐ ♑ ♒ ♓ ⛎ ♀️ ♂️ ⚧️ ✖️ ➕ ➖ ➗ ♾️ ❔ ❗ 〰️ 〽️ ♻️ ⚜️ 🔱 📛 🔰 ⭕ ✅ ☑️ ✔️ ❌ ❎ ™️ ©️ ®️ ℠️",
];

/// What was clicked in the panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EmojiPick {
    Category(usize),
    Emoji(&'static str),
}

fn emoji(category: usize) -> impl Iterator<Item = &'static str> {
    CATEGORIES[category.min(CATEGORIES.len() - 1)].split(' ')
}

/// Shows `category`: tabs for all categories above a grid that scrolls.
pub(crate) fn emoji_panel(
    category: usize,
    on_pick: impl Fn(EmojiPick, &mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    let cell = |id: (&'static str, usize), text: &'static str, pick: EmojiPick| {
        let on_pick = on_pick.clone();
        div()
            .id(id)
            .size(px(28.0))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded_md()
            .cursor_pointer()
            .hover(|s| s.bg(rgba(HOVER_BG)))
            .text_size(px(17.0))
            .on_click(move |_, window, cx| on_pick(pick, window, cx))
            .child(text)
    };
    let tabs = (0..CATEGORIES.len()).map(|index| {
        let symbol = emoji(index).next().unwrap_or_default();
        cell(("emoji-tab", index), symbol, EmojiPick::Category(index))
            .when(index == category, |el| el.bg(rgba(accent::tint(0x33))))
    });
    let grid = emoji(category)
        .enumerate()
        .map(|(index, text)| cell(("emoji", index), text, EmojiPick::Emoji(text)));
    div()
        .w_full()
        .rounded_md()
        .bg(rgb(CONTENT_PANEL_BG))
        .border_1()
        .border_color(rgba(DIVIDER))
        .child(
            div()
                .flex()
                .gap_0p5()
                .p_1()
                .border_b_1()
                .border_color(rgba(DIVIDER))
                .children(tabs),
        )
        .child(
            div()
                // Each category starts at its top.
                .id(("emoji-grid", category))
                .max_h(px(180.0))
                .overflow_y_scroll()
                .p_1()
                .flex()
                .flex_wrap()
                .children(grid),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_emoji_appears_once() {
        let mut seen = std::collections::HashSet::new();
        for category in 0..CATEGORIES.len() {
            assert!(emoji(category).count() > 5);
            for emoji in emoji(category) {
                assert!(!emoji.is_empty() && !emoji.is_ascii(), "{emoji:?}");
                assert!(seen.insert(emoji), "{emoji} twice");
            }
        }
    }
}
