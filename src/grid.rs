#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Focus {
    App(usize),
    Profile,
    None,
}

impl Focus {
    pub(crate) fn after_refresh(
        self,
        retained_index: Option<usize>,
        count: usize,
        allow_profile: bool,
    ) -> Self {
        match self {
            Self::Profile if allow_profile => Self::Profile,
            _ if count > 0 => Self::App(retained_index.unwrap_or(0)),
            _ if allow_profile => Self::Profile,
            _ => Self::None,
        }
    }

    pub(crate) fn move_by(
        self,
        dx: i32,
        dy: i32,
        columns: usize,
        count: usize,
        allow_profile: bool,
    ) -> Self {
        match self {
            Self::Profile if dy > 0 && count > 0 => Self::App(0),
            Self::App(index) => {
                let column = index % columns;
                match (dx, dy) {
                    (-1, 0) if column > 0 => Self::App(index - 1),
                    (1, 0) if column + 1 < columns && index + 1 < count => Self::App(index + 1),
                    (0, -1) if index >= columns => Self::App(index - columns),
                    (0, -1) if allow_profile => Self::Profile,
                    (0, 1) if index - column + columns < count => {
                        Self::App((index + columns).min(count - 1))
                    }
                    _ => self,
                }
            }
            _ => self,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Focus::{App, None, Profile};

    #[test]
    fn moves_in_four_directions_without_wrapping_at_row_edges() {
        assert_eq!(App(0).move_by(1, 0, 5, 12, false), App(1));
        assert_eq!(App(1).move_by(-1, 0, 5, 12, false), App(0));
        assert_eq!(App(4).move_by(1, 0, 5, 12, false), App(4));
        assert_eq!(App(5).move_by(-1, 0, 5, 12, false), App(5));
        assert_eq!(App(6).move_by(0, -1, 5, 12, false), App(1));
        assert_eq!(App(9).move_by(0, 1, 5, 12, false), App(11));
        assert_eq!(App(11).move_by(0, 1, 5, 12, false), App(11));
    }

    #[test]
    fn reaches_profile_and_returns_to_grid() {
        assert_eq!(App(2).move_by(0, -1, 5, 8, true), Profile);
        assert_eq!(Profile.move_by(0, 1, 5, 8, true), App(0));
        assert_eq!(Profile.move_by(0, 1, 5, 0, true), Profile);
    }

    #[test]
    fn restores_selection_or_falls_back_after_refresh() {
        assert_eq!(App(3).after_refresh(Some(2), 8, false), App(2));
        assert_eq!(App(3).after_refresh(Option::None, 8, false), App(0));
        assert_eq!(Profile.after_refresh(Option::None, 8, false), App(0));
        assert_eq!(None.after_refresh(Option::None, 0, true), Profile);
        assert_eq!(App(3).after_refresh(Option::None, 0, false), None);
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum EditMode {
    #[default]
    Off,
    Browsing,
    Grabbed,
}

impl EditMode {
    pub(crate) fn active(self) -> bool {
        self != Self::Off
    }

    pub(crate) fn grabbed(self) -> bool {
        self == Self::Grabbed
    }

    pub(crate) fn toggle_grab(self) -> Self {
        match self {
            Self::Off => Self::Off,
            Self::Browsing => Self::Grabbed,
            Self::Grabbed => Self::Browsing,
        }
    }
}

pub(crate) fn relocate<T>(items: &mut Vec<T>, from: usize, to: usize) {
    if from != to {
        let item = items.remove(from);
        items.insert(to, item);
    }
}

#[test]
fn move_between_rows_and_cancel() {
    let original = (0..13).collect::<Vec<_>>();
    let mut items = original.clone();
    relocate(&mut items, 2, 12);
    assert_eq!(&items[..6], &[0, 1, 3, 4, 5, 6]);
    relocate(&mut items, 12, 2);
    assert_eq!(items, original);
}

#[test]
fn edit_mode_toggles_between_grabbed_and_browsing() {
    assert!(!EditMode::Off.active());
    assert!(!EditMode::Off.grabbed());
    assert_eq!(EditMode::Off.toggle_grab(), EditMode::Off);

    let grabbed = EditMode::Grabbed;
    assert!(grabbed.active());
    assert!(grabbed.grabbed());

    let browsing = grabbed.toggle_grab();
    assert_eq!(browsing, EditMode::Browsing);
    assert!(browsing.active());
    assert!(!browsing.grabbed());

    assert_eq!(browsing.toggle_grab(), EditMode::Grabbed);
}

pub(crate) fn panel_move(current: i32, dx: i32, dy: i32) -> i32 {
    // Left, right, up and down. The last row opens the hidden apps list.
    const LINKS: [[i32; 4]; 13] = [
        [0, 1, 0, 3],
        [0, 2, 1, 4],
        [1, 2, 2, 4],
        [3, 4, 0, 6],
        [3, 4, 1, 5],
        [3, 5, 4, 7],
        [6, 7, 3, 8],
        [6, 7, 5, 10],
        [8, 9, 6, 12],
        [8, 10, 6, 12],
        [9, 11, 7, 12],
        [10, 11, 7, 12],
        [12, 12, 8, 12],
    ];
    let direction = match (dx, dy) {
        (-1, 0) => 0,
        (1, 0) => 1,
        (0, -1) => 2,
        (0, 1) => 3,
        _ => return current,
    };
    LINKS[current as usize][direction]
}

#[test]
fn all_controls_reachable() {
    let mut seen = vec![1];
    let mut i = 0;
    while i < seen.len() {
        for (x, y) in [(0, 1), (0, -1), (1, 0), (-1, 0)] {
            let next = panel_move(seen[i], x, y);
            if !seen.contains(&next) {
                seen.push(next);
            }
        }
        i += 1;
    }
    assert_eq!(seen.len(), 13);
}
