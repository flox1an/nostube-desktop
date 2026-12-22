//! The "Shorts" filter that a search from the Shorts page brings along.

use crate::*;

/// The page a search is started from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SearchOrigin {
    Shorts,
    /// The list of an earlier search or tag.
    Results,
    Elsewhere,
}

pub(crate) fn search_origin(view: MainViewMode, mode: &BrowseMode) -> SearchOrigin {
    match (view, mode) {
        (MainViewMode::ShortsGrid, _) => SearchOrigin::Shorts,
        (MainViewMode::BrowseGrid, BrowseMode::Search(_) | BrowseMode::Tag(_)) => {
            SearchOrigin::Results
        }
        _ => SearchOrigin::Elsewhere,
    }
}

/// Whether a new search has the filter of the Shorts page; a refined search keeps its own.
fn shorts_filter_after(origin: SearchOrigin, active: bool) -> bool {
    match origin {
        SearchOrigin::Shorts => true,
        SearchOrigin::Results => active,
        SearchOrigin::Elsewhere => false,
    }
}

/// New video type, and the type to go back to when the filter of the Shorts page ends
/// (`None` = that filter is not active).
fn with_shorts_filter(
    on: bool,
    current: SearchType,
    replaced: Option<SearchType>,
) -> (SearchType, Option<SearchType>) {
    let own = replaced.unwrap_or(current);
    if on {
        (SearchType::Shorts, Some(own))
    } else {
        (own, None)
    }
}

/// Text of the search field in a view: the open search, but nothing above the unfiltered
/// Shorts.
pub(crate) fn search_text(view: MainViewMode, mode: &BrowseMode) -> String {
    match mode {
        _ if view == MainViewMode::ShortsGrid => String::new(),
        BrowseMode::Feed => String::new(),
        BrowseMode::Search(query) => query.clone(),
        BrowseMode::Tag(tag) => format!("#{tag}"),
    }
}

/// Event kinds of a local search. Asking for Shorts only keeps pages from being filled with
/// videos the type filter then removes.
pub(crate) fn search_kinds(search_type: SearchType) -> Vec<nostr_sdk::prelude::Kind> {
    let kinds: &[u16] = match search_type {
        SearchType::Shorts => &[22, 34236],
        _ => &[21, 22, 34235, 34236],
    };
    kinds
        .iter()
        .copied()
        .map(nostr_sdk::prelude::Kind::from_u16)
        .collect()
}

impl NosTubeApp {
    /// Returns whether the video type has changed.
    pub(crate) fn set_shorts_filter(&mut self, on: bool) -> bool {
        let before = self.search_options.search_type;
        let (search_type, replaced) = with_shorts_filter(on, before, self.shorts_filter_replaced);
        self.search_options.search_type = search_type;
        self.shorts_filter_replaced = replaced;
        search_type != before
    }

    pub(crate) fn begin_search_from(&mut self, origin: SearchOrigin) {
        let on = shorts_filter_after(origin, self.shorts_filter_replaced.is_some());
        self.set_shorts_filter(on);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs searches one after the other and returns the video type of the last one.
    fn after(start: SearchType, origins: &[SearchOrigin]) -> SearchType {
        let (search_type, _) =
            origins
                .iter()
                .fold((start, None), |(current, replaced), &origin| {
                    let on = shorts_filter_after(origin, replaced.is_some());
                    with_shorts_filter(on, current, replaced)
                });
        search_type
    }

    #[test]
    fn shorts_filter_ends_with_the_next_search_from_home() {
        use SearchOrigin::{Elsewhere, Results, Shorts};
        assert_eq!(after(SearchType::All, &[Shorts]), SearchType::Shorts);
        assert_eq!(
            after(SearchType::All, &[Shorts, Results]),
            SearchType::Shorts
        );
        assert_eq!(
            after(SearchType::All, &[Shorts, Shorts, Results, Elsewhere]),
            SearchType::All
        );
    }

    #[test]
    fn type_chosen_by_the_user_survives() {
        use SearchOrigin::{Elsewhere, Shorts};
        for own in [SearchType::Videos, SearchType::Audio, SearchType::Shorts] {
            assert_eq!(after(own, &[Elsewhere]), own);
            assert_eq!(after(own, &[Shorts, Elsewhere]), own);
        }
    }

    #[test]
    fn origin_follows_the_visible_page() {
        let search = BrowseMode::Search("cat".into());
        let origin = |view, mode| search_origin(view, mode);
        // A search may still be open behind the Shorts page.
        assert_eq!(
            origin(MainViewMode::ShortsGrid, &search),
            SearchOrigin::Shorts
        );
        assert_eq!(
            origin(MainViewMode::BrowseGrid, &search),
            SearchOrigin::Results
        );
        assert_eq!(
            origin(MainViewMode::BrowseGrid, &BrowseMode::Feed),
            SearchOrigin::Elsewhere
        );
        assert_eq!(origin(MainViewMode::Live, &search), SearchOrigin::Elsewhere);
    }

    #[test]
    fn search_text_matches_the_list_on_screen() {
        let search = BrowseMode::Search("cat".into());
        let tag = BrowseMode::Tag("nostr".into());
        assert_eq!(search_text(MainViewMode::BrowseGrid, &search), "cat");
        assert_eq!(search_text(MainViewMode::BrowseGrid, &tag), "#nostr");
        assert_eq!(search_text(MainViewMode::BrowseGrid, &BrowseMode::Feed), "");
        assert_eq!(search_text(MainViewMode::ShortsGrid, &search), "");
    }

    #[test]
    fn local_search_for_shorts_asks_for_their_kinds_only() {
        let kinds = |t| -> Vec<u16> { search_kinds(t).iter().map(|k| k.as_u16()).collect() };
        assert_eq!(kinds(SearchType::Shorts), [22, 34236]);
        assert_eq!(kinds(SearchType::All), [21, 22, 34235, 34236]);
        assert_eq!(kinds(SearchType::Audio), [21, 22, 34235, 34236]);
    }
}
