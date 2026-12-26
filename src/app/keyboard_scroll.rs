//! Scrolling the full views with the keyboard.

use crate::*;

/// Distance of one arrow key press.
const LINE: f32 = 80.0;
/// Part of the previous page that stays visible.
const PAGE_OVERLAP: f32 = 60.0;

/// Scroll positions of the views that don't need their own handle for anything else.
#[derive(Default)]
pub(crate) struct PageScrollHandles {
    pub(crate) subscriptions: ScrollHandle,
    pub(crate) live: ScrollHandle,
    pub(crate) audio: ScrollHandle,
    pub(crate) audio_artist: ScrollHandle,
    pub(crate) audio_album: ScrollHandle,
    pub(crate) library: ScrollHandle,
    pub(crate) history: ScrollHandle,
    pub(crate) notifications: ScrollHandle,
}

/// New distance from the top after a key press; `None` if the key doesn't scroll.
fn scrolled(key: &str, top: f32, page: f32, max: f32) -> Option<f32> {
    let page = (page - PAGE_OVERLAP).max(LINE);
    let target = match key {
        "up" => top - LINE,
        "down" => top + LINE,
        "pageup" => top - page,
        "pagedown" => top + page,
        "home" => 0.0,
        "end" => max,
        _ => return None,
    };
    Some(target.clamp(0.0, max.max(0.0)))
}

impl NosTubeApp {
    /// Scroll position of the full view on screen.
    pub(crate) fn page_scroll_handle(&self) -> Option<&ScrollHandle> {
        let pages = &self.page_scroll_handles;
        Some(match self.main_view_mode {
            MainViewMode::Player | MainViewMode::Shorts | MainViewMode::AudioPlayer => return None,
            MainViewMode::BrowseGrid => &self.grid_scroll_handle,
            MainViewMode::ShortsGrid => &self.shorts_grid_scroll_handle,
            MainViewMode::AudioGrid => &pages.audio,
            MainViewMode::AudioArtist => &pages.audio_artist,
            MainViewMode::AudioAlbum => &pages.audio_album,
            MainViewMode::AuthorFull(_) => &self.author_full_scroll_handle,
            MainViewMode::Subscriptions => &pages.subscriptions,
            MainViewMode::Live => &pages.live,
            MainViewMode::Library => &pages.library,
            MainViewMode::History => &pages.history,
            MainViewMode::Notifications => &pages.notifications,
        })
    }

    /// Returns whether the key was meant for the list on screen.
    pub(crate) fn scroll_with_key(&self, key: &str, cx: &mut Context<Self>) -> bool {
        let Some(handle) = self.page_scroll_handle() else {
            return false;
        };
        let offset = handle.offset();
        let page = handle.bounds().size.height.as_f32();
        let max = handle.max_offset().y.as_f32();
        let Some(top) = scrolled(key, -offset.y.as_f32(), page, max) else {
            return false;
        };
        // The grids fetch their next page while rendering, if the end is near.
        handle.set_offset(point(offset.x, px(-top)));
        cx.notify();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_scroll_within_the_list() {
        let scroll = |key, top| scrolled(key, top, 600.0, 2000.0);
        assert_eq!(scroll("pagedown", 0.0), Some(540.0));
        assert_eq!(scroll("pagedown", 1900.0), Some(2000.0));
        assert_eq!(scroll("pageup", 100.0), Some(0.0));
        assert_eq!(scroll("down", 0.0), Some(80.0));
        assert_eq!(scroll("home", 700.0), Some(0.0));
        assert_eq!(scroll("end", 0.0), Some(2000.0));
        assert_eq!(scroll("x", 0.0), None);
    }

    #[test]
    fn short_lists_stay_at_the_top() {
        assert_eq!(scrolled("pagedown", 0.0, 600.0, 0.0), Some(0.0));
        assert_eq!(scrolled("end", 0.0, 0.0, -5.0), Some(0.0));
    }
}
