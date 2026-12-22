//! Where the `"grid-search"` field goes. One function decides, so it is never drawn twice.

use crate::*;

/// Minimum logical viewport width at which the search box moves inline into the
/// persistent community navigation bar.
const COMPACT_NAV_SEARCH_MIN_WIDTH: f32 = 1100.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GridSearchSlot {
    /// Right side of the community navigation bar, so the top chrome stays at two rows.
    NavBar,
    /// Header row of `render_browse_grid`, next to the filters of a search.
    BrowseHeader,
    /// Row below the navigation bar, above the Shorts.
    ShortsRow,
}

/// The slot of the `"grid-search"` field, or `None` in views without one.
pub(crate) fn grid_search_slot(
    view: MainViewMode,
    is_feed_mode: bool,
    viewport_width: f32,
) -> Option<GridSearchSlot> {
    let wide = viewport_width >= COMPACT_NAV_SEARCH_MIN_WIDTH;
    match view {
        MainViewMode::BrowseGrid if is_feed_mode && wide => Some(GridSearchSlot::NavBar),
        MainViewMode::BrowseGrid => Some(GridSearchSlot::BrowseHeader),
        MainViewMode::ShortsGrid if wide => Some(GridSearchSlot::NavBar),
        MainViewMode::ShortsGrid => Some(GridSearchSlot::ShortsRow),
        _ => None,
    }
}

impl NosTubeApp {
    pub(crate) fn grid_search_slot(&self, viewport_width: f32) -> Option<GridSearchSlot> {
        let is_feed_mode = matches!(self.browse_mode, BrowseMode::Feed);
        grid_search_slot(self.main_view_mode, is_feed_mode, viewport_width)
    }

    /// Search row below the navigation bar: always there on a narrow Shorts page, and while
    /// searching in views without a field of their own.
    pub(crate) fn render_search_row(
        &self,
        viewport_width: f32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let search_box = match self.grid_search_slot(viewport_width) {
            Some(GridSearchSlot::ShortsRow) => div()
                .max_w(px(340.0))
                .child(self.render_search_box("grid-search", cx)),
            None if self.search_focused && self.main_view_mode != MainViewMode::Player => {
                div().child(self.render_search_box("overlay-search", cx))
            }
            _ => return None,
        };
        Some(
            div()
                .w_full()
                .flex_shrink_0()
                .px_4()
                .py_2()
                .bg(rgb(BG_CHROME))
                .border_b_1()
                .border_color(rgb(BORDER_SUBTLE))
                .child(search_box)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDTHS: [f32; 7] = [640.0, 900.0, 1099.0, 1099.9, 1100.0, 1280.0, 1920.0];

    #[test]
    fn home_and_shorts_move_the_field_into_the_nav_bar_from_1100px() {
        for width in WIDTHS {
            let wide = width >= 1100.0;
            let home = grid_search_slot(MainViewMode::BrowseGrid, true, width);
            let shorts = grid_search_slot(MainViewMode::ShortsGrid, true, width);
            if wide {
                assert_eq!(home, Some(GridSearchSlot::NavBar));
                assert_eq!(shorts, Some(GridSearchSlot::NavBar));
            } else {
                assert_eq!(home, Some(GridSearchSlot::BrowseHeader));
                assert_eq!(shorts, Some(GridSearchSlot::ShortsRow));
            }
        }
    }

    #[test]
    fn search_and_tag_results_keep_the_browse_header_at_all_widths() {
        for width in WIDTHS {
            assert_eq!(
                grid_search_slot(MainViewMode::BrowseGrid, false, width),
                Some(GridSearchSlot::BrowseHeader)
            );
        }
    }

    #[test]
    fn shorts_page_has_the_same_slot_while_a_search_is_open_behind_it() {
        for width in WIDTHS {
            let slot = grid_search_slot(MainViewMode::ShortsGrid, true, width);
            assert!(slot.is_some());
            assert_eq!(
                slot,
                grid_search_slot(MainViewMode::ShortsGrid, false, width)
            );
        }
    }

    #[test]
    fn other_views_have_no_slot() {
        for view in [
            MainViewMode::Player,
            MainViewMode::Shorts,
            MainViewMode::AuthorFull(AuthorTab::Shorts),
            MainViewMode::Subscriptions,
            MainViewMode::Live,
            MainViewMode::Library,
            MainViewMode::History,
            MainViewMode::Notifications,
        ] {
            for is_feed_mode in [true, false] {
                for width in WIDTHS {
                    assert_eq!(grid_search_slot(view, is_feed_mode, width), None);
                }
            }
        }
    }
}
