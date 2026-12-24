//! Icon residency is bounded by the viewport, independently of catalogue size.
use std::ops::Range;

pub(crate) const COLUMNS: usize = 6;

pub(crate) fn resident(row: usize, count: usize) -> Range<usize> {
    // The first lift shows three rows below the Dock. Keep the complete
    // first viewport, including the bottom row during the reverse transition.
    let end = (row + 3).max(4);
    (row.saturating_sub(2) * COLUMNS).min(count)..(end * COLUMNS).min(count)
}

// The selected app loads first, followed by its row and adjacent rows.
pub(crate) fn priority(window: Range<usize>, selected: usize) -> impl Iterator<Item = usize> {
    let row = selected / COLUMNS * COLUMNS;
    let above = window.start..row.min(window.end);
    let below = (row + COLUMNS).max(window.start)..window.end;
    std::iter::once(selected)
        .filter({
            let range = window.clone();
            move |i| range.contains(i)
        })
        .chain(
            (row.max(window.start)..(row + COLUMNS).min(window.end))
                .filter(move |&i| i != selected),
        )
        .chain(above.rev())
        .chain(below)
}

// Returning to Dock jumps directly to the first three (including the clipped
// third). During a scroll, keep the visible span and a neighbor on each side.
pub(crate) fn poster_resident(card: i32, index: usize) -> bool {
    let focus = card.max(0) as usize;
    let first = focus.saturating_sub(1);
    index < 3 || (first.saturating_sub(1)..first + 4).contains(&index)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_and_first_lift_keeps_all_visible_rows() {
        assert_eq!(resident(0, 10000), 0..24);
        assert_eq!(resident(0, 49), resident(1, 49));
        assert_eq!(resident(0, 17), resident(1, 17));
        assert_eq!(resident(1, 10000), 0..24);
        assert_eq!(resident(90, 10000).len(), 30);
        assert_eq!(resident(3, 19), 6..19);
        assert_eq!(resident(0, 0), 0..0);
    }

    #[test]
    fn shelf_starts_with_three_visible_and_one_neighbor() {
        let span = |card| {
            (0..8)
                .filter(|&i| poster_resident(card, i))
                .collect::<Vec<_>>()
        };
        assert_eq!(span(-1), [0, 1, 2, 3]);
        assert_eq!(span(0), span(-1));
        assert_eq!(span(2), [0, 1, 2, 3, 4]);
        assert_eq!(span(7), [0, 1, 2, 5, 6, 7]);
    }

    #[test]
    fn shelf_covers_next_step_in_either_direction_and_instant_return() {
        for count in 1..=8 {
            for card in 0i32..count {
                for next in [-1, card - 1, card, card + 1] {
                    let start = (next - 1).max(0);
                    for i in start..(start + 3).min(count) {
                        assert!(poster_resident(card, i as usize));
                    }
                }
            }
        }
    }

    #[test]
    fn priority_covers_exactly_the_window() {
        for count in 1..100 {
            for selected in 0..count {
                let range = resident(selected / COLUMNS, count);
                let mut slots: Vec<_> = priority(range.clone(), selected).collect();
                assert_eq!(slots[0], selected);
                slots.sort_unstable();
                assert_eq!(slots, range.collect::<Vec<_>>());
            }
        }
    }
}
