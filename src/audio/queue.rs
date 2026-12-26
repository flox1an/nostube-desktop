//! Order of the play queue: repeat modes and shuffling.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Repeat {
    #[default]
    Off,
    /// The queue starts over after its last track.
    All,
    /// The track starts over when it ends.
    One,
}

impl Repeat {
    pub fn cycle(self) -> Self {
        match self {
            Self::Off => Self::All,
            Self::All => Self::One,
            Self::One => Self::Off,
        }
    }
}

/// The index `delta` steps from `index`, going round the ends when `wrap` is set.
pub fn step_index(index: usize, len: usize, delta: isize, wrap: bool) -> Option<usize> {
    if wrap && len > 0 {
        return Some((index as isize + delta).rem_euclid(len as isize) as usize);
    }
    index.checked_add_signed(delta).filter(|next| *next < len)
}

/// Moves the item at `first` to the front and shuffles the others. `random(n)` is below `n`.
pub fn shuffle_after<T>(items: &mut [T], first: usize, mut random: impl FnMut(usize) -> usize) {
    if first >= items.len() {
        return;
    }
    items.swap(0, first);
    for end in (2..items.len()).rev() {
        items.swap(end, 1 + random(end));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeat_cycles_through_all_modes() {
        assert_eq!(Repeat::Off.cycle(), Repeat::All);
        assert_eq!(Repeat::All.cycle(), Repeat::One);
        assert_eq!(Repeat::One.cycle(), Repeat::Off);
    }

    #[test]
    fn steps_stop_or_wrap_at_the_ends() {
        assert_eq!(step_index(2, 3, 1, false), None);
        assert_eq!(step_index(0, 3, -1, false), None);
        assert_eq!(step_index(2, 3, 1, true), Some(0));
        assert_eq!(step_index(0, 3, -1, true), Some(2));
    }

    #[test]
    fn shuffle_keeps_every_item_and_starts_with_the_current_one() {
        for seed in 0..20 {
            let mut items: Vec<usize> = (0..8).collect();
            shuffle_after(&mut items, 5, |n| (seed * 7 + n * 3) % n);
            assert_eq!(items[0], 5);
            items.sort_unstable();
            assert_eq!(items, (0..8).collect::<Vec<_>>());
        }
    }
}
