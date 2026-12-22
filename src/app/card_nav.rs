//! Selecting the cards of the full views with the arrow keys.
//!
//! While rendering, every group of cards registers itself with its columns, its keys and
//! what a click does. The key handler only works with what is on screen.

use crate::accent;
use crate::*;
use gpui::Point;
use std::cell::RefCell;
use std::ops::Range;

/// Space kept free above and below a card that scrolls into view; fits a section heading.
const REVEAL_MARGIN: f32 = 48.0;
/// The selection survives the jitter of a mouse that is not really being moved.
const MOUSE_SLACK: f32 = 4.0;

type OpenCard = Rc<dyn Fn(&mut NosTubeApp, usize, &mut Window, &mut Context<NosTubeApp>)>;
/// Top and bottom of every row, measured from the top of the scrolled content.
type RowSpans = Rc<RefCell<Vec<Range<f32>>>>;

#[derive(Default)]
pub(crate) struct CardNav {
    /// The groups of the last frame from top to bottom, none of them empty.
    sections: RefCell<Vec<CardSection>>,
    selected: Option<SelectedCard>,
}

struct CardSection {
    id: &'static str,
    columns: usize,
    cards: Cards,
    rows: RowSpans,
}

struct SelectedCard {
    /// Coming back to this view shows the selection again.
    view: NavSnapshot,
    section: &'static str,
    index: usize,
    /// Finds the card again after others were added in front of it.
    key: String,
    mouse: Point<Pixels>,
}

/// The cards of a group: a key for each, and what opens them.
pub(crate) struct Cards {
    keys: Rc<[String]>,
    open: OpenCard,
}

impl Cards {
    pub(crate) fn new<T: Clone + 'static>(
        cards: Vec<(String, T)>,
        open: impl Fn(&mut NosTubeApp, T, &mut Window, &mut Context<NosTubeApp>) + 'static,
    ) -> Self {
        let (keys, items): (Vec<_>, Vec<_>) = cards.into_iter().unzip();
        Self {
            keys: keys.into(),
            open: Rc::new(move |this, index, window, cx| {
                open(this, items[index].clone(), window, cx);
            }),
        }
    }

    /// Videos that are looked up in their queue when they are opened.
    pub(crate) fn of_queue<'a>(
        videos: impl Iterator<Item = &'a VideoItem>,
        queue: ActiveQueue,
    ) -> Self {
        let keys: Rc<[String]> = videos.map(|video| video.id.clone()).collect();
        let ids = keys.clone();
        Self {
            keys,
            open: Rc::new(move |this, index, window, cx| {
                let mut videos = this.grid_source(&queue).iter();
                if let Some(video) = videos.find(|video| video.id == ids[index]).cloned() {
                    this.open_video(video, queue.clone(), window, cx);
                }
            }),
        }
    }
}

#[derive(Clone, Copy)]
enum Direction {
    Up,
    Down,
    Left,
    Right,
}

impl Direction {
    fn from_key(key: &str) -> Option<Self> {
        Some(match key {
            "up" => Self::Up,
            "down" => Self::Down,
            "left" => Self::Left,
            "right" => Self::Right,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy)]
struct Shape {
    columns: usize,
    count: usize,
}

/// The (section, card) next to `at`; `None` at the edge. Left and right run on into the
/// neighbouring row, up and down keep the horizontal position between sections.
fn neighbour(
    sections: &[Shape],
    (section, index): (usize, usize),
    direction: Direction,
) -> Option<(usize, usize)> {
    let from = *sections.get(section)?;
    let previous = || {
        let previous = section.checked_sub(1)?;
        Some((previous, sections[previous]))
    };
    let next = || Some((section + 1, *sections.get(section + 1)?));
    let column_in = |to: Shape| {
        let center = 2 * (index % from.columns) + 1;
        center * to.columns / (2 * from.columns)
    };
    match direction {
        Direction::Left if index > 0 => Some((section, index - 1)),
        Direction::Left => previous().map(|(i, to)| (i, to.count - 1)),
        Direction::Right if index + 1 < from.count => Some((section, index + 1)),
        Direction::Right => next().map(|(i, _)| (i, 0)),
        Direction::Up if index >= from.columns => Some((section, index - from.columns)),
        Direction::Up => previous().map(|(i, to)| {
            let last_row = (to.count - 1) / to.columns * to.columns;
            (i, (last_row + column_in(to)).min(to.count - 1))
        }),
        Direction::Down if index / from.columns < (from.count - 1) / from.columns => {
            Some((section, (index + from.columns).min(from.count - 1)))
        }
        Direction::Down => next().map(|(i, to)| (i, column_in(to).min(to.count - 1))),
    }
}

/// Where the selected card is now. If it is gone, the one in its place is selected.
fn locate(keys: &[String], index: usize, key: &str) -> Option<usize> {
    if keys.get(index).is_some_and(|k| k == key) {
        return Some(index);
    }
    keys.iter()
        .position(|k| k == key)
        .or_else(|| Some(index.min(keys.len().checked_sub(1)?)))
}

/// Section and row of the first row that starts on screen, else the last row of all.
fn first_visible<'a>(
    sections: impl Iterator<Item = &'a [Range<f32>]>,
    top: f32,
) -> Option<(usize, usize)> {
    let mut last = None;
    for (section, rows) in sections.enumerate() {
        if let Some(row) = rows.iter().position(|row| row.start >= top) {
            return Some((section, row));
        }
        last = rows.len().checked_sub(1).map(|row| (section, row)).or(last);
    }
    last
}

/// New distance from the top that shows the whole row, or its start if it is too tall.
fn revealed(row: &Range<f32>, top: f32, page: f32, max: f32) -> f32 {
    let highest = row.start - REVEAL_MARGIN;
    let lowest = row.end + REVEAL_MARGIN - page;
    top.max(lowest).min(highest).clamp(0.0, max.max(0.0))
}

/// Draws the selection around a card, without changing its size.
pub(super) fn frame_card(card: AnyElement, selected: bool) -> AnyElement {
    if !selected {
        return card;
    }
    div()
        .relative()
        .flex()
        .flex_shrink_0()
        .child(card)
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded_xl()
                .border_2()
                .border_color(rgb(accent::fill())),
        )
        .into_any_element()
}

impl NosTubeApp {
    /// Forgets the cards of the last frame; the ones on screen register again.
    pub(super) fn begin_cards(&self) {
        self.card_nav.sections.borrow_mut().clear();
    }

    /// Returns which card is selected, and what has to be called with the top and bottom
    /// of each row in the window, once they are known.
    pub(super) fn register_cards(
        &self,
        id: &'static str,
        columns: usize,
        cards: Cards,
    ) -> (Option<usize>, impl Fn(Vec<Range<Pixels>>) + 'static) {
        let selected = self
            .card_nav
            .selected
            .as_ref()
            .filter(|card| card.section == id && card.view == self.nav_snapshot())
            .and_then(|card| locate(&cards.keys, card.index, &card.key));
        let rows = RowSpans::default();
        if !cards.keys.is_empty() {
            self.card_nav.sections.borrow_mut().push(CardSection {
                id,
                columns,
                cards,
                rows: rows.clone(),
            });
        }
        let scroll = self.page_scroll_handle().cloned();
        let measure = move |spans: Vec<Range<Pixels>>| {
            let origin = scroll
                .as_ref()
                .map_or(px(0.0), |s| s.bounds().top() + s.offset().y);
            *rows.borrow_mut() = spans
                .into_iter()
                .map(|row| (row.start - origin).as_f32()..(row.end - origin).as_f32())
                .collect();
        };
        (selected, measure)
    }

    /// Adds the cards to their wrapping container, selectable with the keyboard.
    pub(crate) fn card_group(
        &self,
        id: &'static str,
        columns: usize,
        cards: Cards,
        elements: Vec<AnyElement>,
        container: gpui::Div,
    ) -> gpui::Div {
        let (selected, measure) = self.register_cards(id, columns, cards);
        let elements = elements.into_iter().enumerate();
        container
            .children(elements.map(|(i, card)| frame_card(card, selected == Some(i))))
            .on_children_prepainted(move |cards, _, _| {
                let rows = cards.chunks(columns).map(|row| {
                    let bottom = row.iter().map(|card| card.bottom()).max();
                    row[0].top()..bottom.unwrap_or_default()
                });
                measure(rows.collect());
            })
    }

    /// Moves the selection or opens the selected card. Returns whether the key did that.
    pub(super) fn select_card_with_key(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.is_gallery_mode() || self.community_overlay_open() {
            return false;
        }
        let current = self.selected_card();
        if key == "enter" {
            let Some((section, index)) = current else {
                return false;
            };
            let open = self.card_nav.sections.borrow()[section].cards.open.clone();
            open(self, index, window, cx);
            return true;
        }
        let (Some(direction), Some(scroll)) =
            (Direction::from_key(key), self.page_scroll_handle().cloned())
        else {
            return false;
        };
        let top = -scroll.offset().y.as_f32();
        let page = (scroll.bounds().size.height - self.mini_player_room(0.0)).as_f32();

        let sections = self.card_nav.sections.borrow();
        let target = match current {
            Some(at) => {
                let shapes: Vec<_> = sections
                    .iter()
                    .map(|section| Shape {
                        columns: section.columns,
                        count: section.cards.keys.len(),
                    })
                    .collect();
                neighbour(&shapes, at, direction)
            }
            None => {
                let rows: Vec<_> = sections.iter().map(|s| s.rows.borrow()).collect();
                first_visible(rows.iter().map(|rows| rows.as_slice()), top)
                    .map(|(section, row)| (section, row * sections[section].columns))
            }
        };
        let Some((section, index)) = target else {
            // Up and down go on scrolling to what is above and below the cards.
            return current.is_some() && matches!(direction, Direction::Left | Direction::Right);
        };
        let section = &sections[section];
        let selected = SelectedCard {
            view: self.nav_snapshot(),
            section: section.id,
            index,
            key: section.cards.keys[index].clone(),
            mouse: window.mouse_position(),
        };
        if let Some(row) = section.rows.borrow().get(index / section.columns) {
            let top = revealed(row, top, page, scroll.max_offset().y.as_f32());
            scroll.set_offset(point(scroll.offset().x, px(-top)));
        }
        drop(sections);
        self.card_nav.selected = Some(selected);
        cx.notify();
        true
    }

    /// Section and card of the selection, if it is on the page that is open.
    fn selected_card(&self) -> Option<(usize, usize)> {
        let selected = self.card_nav.selected.as_ref()?;
        if selected.view != self.nav_snapshot() {
            return None;
        }
        let sections = self.card_nav.sections.borrow();
        let section = sections.iter().position(|s| s.id == selected.section)?;
        let keys = &sections[section].cards.keys;
        Some((section, locate(keys, selected.index, &selected.key)?))
    }

    /// Returns whether there was a selection.
    pub(super) fn clear_card_selection(&mut self) -> bool {
        self.card_nav.selected.take().is_some()
    }

    /// The mouse takes over from the keyboard. Returns whether there was a selection.
    pub(super) fn clear_card_selection_on_move(&mut self, mouse: Point<Pixels>) -> bool {
        let moved = self.card_nav.selected.as_ref().is_some_and(|card| {
            (mouse.x - card.mouse.x).abs() > px(MOUSE_SLACK)
                || (mouse.y - card.mouse.y).abs() > px(MOUSE_SLACK)
        });
        moved && self.clear_card_selection()
    }
}

#[cfg(test)]
mod tests {
    use super::Direction::{Down, Left, Right, Up};
    use super::*;

    fn shapes(sections: &[(usize, usize)]) -> Vec<Shape> {
        sections
            .iter()
            .map(|&(columns, count)| Shape { columns, count })
            .collect()
    }

    #[test]
    fn moves_within_a_grid_with_an_incomplete_last_row() {
        let grid = shapes(&[(4, 10)]);
        let go = |index, direction| neighbour(&grid, (0, index), direction).map(|(_, i)| i);
        assert_eq!(go(1, Down), Some(5));
        assert_eq!(go(5, Down), Some(9));
        // Nothing below in this column: the last card.
        assert_eq!(go(7, Down), Some(9));
        assert_eq!(go(9, Down), None);
        assert_eq!(go(9, Up), Some(5));
        assert_eq!(go(3, Up), None);
        assert_eq!(go(3, Right), Some(4));
        assert_eq!(go(4, Left), Some(3));
        assert_eq!(go(0, Left), None);
        assert_eq!(go(9, Right), None);
    }

    #[test]
    fn full_last_row_ends_the_grid() {
        let grid = shapes(&[(4, 8)]);
        assert_eq!(neighbour(&grid, (0, 6), Down), None);
        assert_eq!(neighbour(&grid, (0, 2), Down), Some((0, 6)));
    }

    #[test]
    fn moves_between_sections() {
        let home = shapes(&[(4, 6), (4, 2), (8, 20)]);
        // Up and down skip the unfinished rest of a row.
        assert_eq!(neighbour(&home, (0, 5), Down), Some((1, 1)));
        assert_eq!(neighbour(&home, (0, 3), Down), Some((0, 5)));
        assert_eq!(neighbour(&home, (1, 1), Up), Some((0, 5)));
        assert_eq!(neighbour(&home, (1, 0), Up), Some((0, 4)));
        // Other column widths keep the place on screen.
        assert_eq!(neighbour(&home, (1, 1), Down), Some((2, 3)));
        assert_eq!(neighbour(&home, (2, 1), Up), Some((1, 0)));
        assert_eq!(neighbour(&home, (2, 7), Up), Some((1, 1)));
        assert_eq!(neighbour(&home, (0, 5), Right), Some((1, 0)));
        assert_eq!(neighbour(&home, (2, 0), Left), Some((1, 1)));
    }

    #[test]
    fn no_cards_no_selection() {
        assert_eq!(neighbour(&[], (0, 0), Down), None);
        assert_eq!(locate(&[], 3, "a"), None);
        assert_eq!(first_visible(std::iter::empty(), 0.0), None);
        assert_eq!(first_visible([&[][..]].into_iter(), 0.0), None);
    }

    #[test]
    fn selection_follows_its_card_when_the_list_changes() {
        let keys = |list: &str| list.chars().map(String::from).collect::<Vec<_>>();
        assert_eq!(locate(&keys("abcd"), 1, "b"), Some(1));
        assert_eq!(locate(&keys("xyabc"), 1, "b"), Some(3));
        // A video listed twice does not hold the selection back.
        assert_eq!(locate(&keys("abab"), 2, "a"), Some(2));
        // The card is gone: the next one takes its place.
        assert_eq!(locate(&keys("acd"), 1, "b"), Some(1));
        assert_eq!(locate(&keys("a"), 5, "b"), Some(0));
    }

    #[test]
    fn selection_starts_at_the_first_row_on_screen() {
        let first = [50.0..150.0];
        let second = [200.0..300.0, 316.0..416.0];
        let at = |top| first_visible([&first[..], &second[..]].into_iter(), top);
        assert_eq!(at(0.0), Some((0, 0)));
        assert_eq!(at(60.0), Some((1, 0)));
        assert_eq!(at(210.0), Some((1, 1)));
        assert_eq!(at(1000.0), Some((1, 1)));
    }

    #[test]
    fn scrolls_only_as_far_as_needed() {
        let reveal = |row, top| revealed(&row, top, 600.0, 2000.0);
        assert_eq!(reveal(300.0..500.0, 100.0), 100.0);
        assert_eq!(reveal(700.0..900.0, 100.0), 348.0);
        assert_eq!(reveal(300.0..500.0, 800.0), 252.0);
        assert_eq!(reveal(20.0..200.0, 500.0), 0.0);
        assert_eq!(reveal(2400.0..2590.0, 1000.0), 2000.0);
        // Taller than the page: its start.
        assert_eq!(reveal(1000.0..1900.0, 0.0), 952.0);
    }
}
