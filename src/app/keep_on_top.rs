//! "Keep on top": the player stays in front of other apps, for watching on the side.

use crate::accent;
use crate::*;

impl NosTubeApp {
    pub(crate) fn toggle_keep_on_top(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let on_top = !self.keep_on_top;
        cx.spawn_in(window, async move |this, cx| {
            // Change the window after the update has returned.
            let Ok(Some(native)) = cx.update(|window, _| window_top::handle(window)) else {
                return;
            };
            let done = native.set(on_top);
            let _ = this.update(cx, |this, cx| {
                let lang = this.settings.language;
                let text = if !done {
                    "on_top.unsupported"
                } else {
                    this.keep_on_top = on_top;
                    cx.set_menus(app_menu::menus(lang, on_top));
                    if on_top { "on_top.on" } else { "on_top.off" }
                };
                this.set_notice(tr(lang, text), cx);
            });
        })
        .detach();
    }

    /// Shows in the title bar that the window is pinned; nothing while it is not.
    pub(crate) fn render_on_top_badge(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.keep_on_top {
            return None;
        }
        let tip: SharedString = tr(self.settings.language, "on_top.release").into();
        let badge = div()
            .id("on-top-btn")
            .size(px(26.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded_md()
            .bg(rgba(accent::tint(0x2c)))
            .border_1()
            .border_color(rgba(accent::tint(0x66)))
            .hover(|s| s.bg(rgba(accent::tint(0x44))))
            .cursor_pointer()
            .text_color(rgb(accent::text()))
            .tooltip(move |_, cx| Self::tooltip_view(tip.clone(), cx))
            .on_click(cx.listener(|this, _, window, cx| this.toggle_keep_on_top(window, cx)))
            .child(icons::icon(icons::Icon::Pin, 14.0));
        Some(badge.into_any_element())
    }
}
