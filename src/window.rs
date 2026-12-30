//! Icon residency is bounded by the viewport, independently of catalogue size.
use std::ops::Range;

pub(crate) const COLUMNS: usize = 6;

pub(crate) fn resident(row: usize, count: usize) -> Range<usize> {
    // Match row-scroll in launcher.slint: the focused row stays third once
    // the grid starts scrolling. Keeping 4 rows resident at row 0 means
    // pressing Down into the grid (dock-lift) never decodes or uploads icons mid-animation.
    let first = row.saturating_sub(2);
    let rows = 4;
    (first * COLUMNS).min(count)..((first + rows) * COLUMNS).min(count)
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
    fn dock_preloads_two_rows_and_grid_stays_bounded() {
        assert_eq!(resident(0, 10000), 0..24);
        assert_eq!(resident(0, 17), 0..17);
        assert_eq!(resident(1, 10000), 0..24);
        assert_eq!(resident(90, 10000).len(), 24);
        assert_eq!(resident(3, 19), 6..19);
        assert_eq!(resident(0, 0), 0..0);
    }

    #[test]
    fn scrolling_both_ways_keeps_every_visible_grid_icon() {
        // Tile positions in launcher.slint at the 1920 × 1080 reference size.
        for count in 1usize..100 {
            let rows = 1..count.div_ceil(COLUMNS);
            let mut previous = resident(0, count);
            for row in rows.clone().chain(rows.rev().skip(1)) {
                let window = resident(row, count);
                assert!(window.len() <= 4 * COLUMNS);
                let entering = window.clone().filter(|slot| !previous.contains(slot));
                assert!(entering.count() <= COLUMNS);
                let top = 100 - 260 * (row as i32 - 2).max(0);
                for slot in 0..count {
                    let y = top + 260 * (slot / COLUMNS) as i32;
                    if y < 1080 && y + 150 > 0 {
                        assert!(window.contains(&slot), "row {row}, slot {slot}, {window:?}");
                    }
                }
                previous = window;
            }
        }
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
