//! Pure state and tvOS 27 card-stack geometry for the App Switcher.
//!
//! Keeps true chronological MRU ordering (including Home at its real visited
//! position), focus movement, non-dismissible Home handling, memory-bounded
//! preview windows, and 1920×1080 overlapping stack math cleanly testable on
//! the host without Android dependencies.

use std::ops::Range;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SwitcherItem {
    pub package: String,
    pub title: String,
    pub is_home: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SwitcherState {
    pub items: Vec<SwitcherItem>,
    pub focus: usize,
}

/// Geometry of a single card in 1920×1080 design pixels (`dp`).
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CardLayout {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub scale: f32,
    pub dim: f32,
    pub opacity: f32,
}

#[cfg(test)]
pub const HERO_W: f32 = 1360.0;
#[cfg(test)]
pub const HERO_H: f32 = 765.0;
#[cfg(test)]
pub const HERO_CY: f32 = 499.0;

impl SwitcherState {
    /// Builds left-to-right tvOS order from newest-first chronological entries
    /// (where `package == ""` represents the Home Screen at its real visited time).
    ///
    /// Preserves the exact chronological relative order of every screen behind the
    /// active screen:
    /// - Home appears exactly once (non-dismissible).
    /// - The calling screen (`from_package`, or Home when `from_package == ""`) is
    ///   placed rightmost and focused so opening App Switcher always shows the
    ///   screen the user came from without reshuffling earlier history.
    pub fn build(
        recent_entries: Vec<(String, String)>,
        home_title: String,
        from_package: &str,
    ) -> Self {
        // Input is newest-first; reverse to oldest -> newest (left -> right).
        let mut ordered: Vec<SwitcherItem> = Vec::with_capacity(recent_entries.len() + 1);
        for (package, title) in recent_entries.into_iter().rev() {
            if package.is_empty() {
                if ordered.iter().any(|i| i.is_home) {
                    continue;
                }
                ordered.push(SwitcherItem {
                    package: String::new(),
                    title: home_title.clone(),
                    is_home: true,
                });
            } else {
                if ordered.iter().any(|i| !i.is_home && i.package == package) {
                    continue;
                }
                ordered.push(SwitcherItem {
                    package,
                    title,
                    is_home: false,
                });
            }
        }

        // Guarantee Home exists exactly once even on cold start before Home was timestamped.
        if !ordered.iter().any(|i| i.is_home) {
            let home = SwitcherItem {
                package: String::new(),
                title: home_title,
                is_home: true,
            };
            if from_package.is_empty() {
                ordered.push(home);
            } else {
                let insert_at = ordered.len().saturating_sub(1);
                ordered.insert(insert_at, home);
            }
        }

        // Ensure the calling screen is rightmost & focused while keeping the exact
        // chronological order of all previous screens untouched.
        if from_package.is_empty() {
            if let Some(pos) = ordered.iter().position(|i| i.is_home)
                && pos + 1 != ordered.len()
            {
                let home = ordered.remove(pos);
                ordered.push(home);
            }
        } else if let Some(pos) = ordered
            .iter()
            .position(|i| !i.is_home && i.package == from_package)
            && pos + 1 != ordered.len()
        {
            let current = ordered.remove(pos);
            ordered.push(current);
        }

        let focus = ordered.len().saturating_sub(1);
        Self {
            items: ordered,
            focus,
        }
    }

    pub fn focused(&self) -> Option<&SwitcherItem> {
        self.items.get(self.focus)
    }

    pub fn move_focus(&mut self, delta: i32) -> bool {
        if self.items.is_empty() || delta == 0 {
            return false;
        }
        let next = (self.focus as i32 + delta).clamp(0, (self.items.len() - 1) as i32) as usize;
        if next == self.focus {
            return false;
        }
        self.focus = next;
        true
    }

    /// Removes the focused app card. Returns `None` for the non-dismissible Home card.
    ///
    /// After removal, focus shifts to the card peeking from underneath on the left
    /// (matching tvOS 27), or index 0 if the leftmost card was dismissed.
    pub fn dismiss_focused(&mut self) -> Option<(usize, SwitcherItem)> {
        let idx = self.focus;
        let item = self.items.get(idx)?;
        if item.is_home {
            return None;
        }
        let removed = self.items.remove(idx);
        if self.items.is_empty() {
            self.focus = 0;
        } else if idx > 0 {
            self.focus = (idx - 1).min(self.items.len() - 1);
        } else {
            self.focus = 0;
        }
        Some((idx, removed))
    }

    /// Bounded range of cards that should keep decoded RGB565 preview textures in RAM.
    pub fn preview_window(&self) -> Range<usize> {
        if self.items.is_empty() {
            return 0..0;
        }
        let start = self.focus.saturating_sub(2);
        let end = (self.focus + 3).min(self.items.len());
        start..end
    }

    /// Resolution budget per card distance to keep active carousel memory under ~3 MiB RGB565.
    pub fn preview_resolution(distance: usize) -> (u32, u32) {
        if distance == 0 {
            (960, 540)
        } else {
            (640, 360)
        }
    }
}

/// Computes the symmetric, C1-continuous 5-slot fan deck geometry in 1920×1080 design pixels
/// for a card at continuous offset `d = card_index - scroll_pos`.
///
/// The active card is always rendered on top, with matching tight grouping on both left
/// and right (`~186 dp` near peek, `~75 dp` far peek) and zero velocity jump across `d = 0`.
#[cfg(test)]
pub fn card_layout(d: f32) -> CardLayout {
    let dist = d.abs();
    let scale = 0.88_f32.powf(dist);
    let shift = 268.0 * (1.0 - 0.55_f32.powf(dist)) / (1.0 - 0.55);
    let cx = 960.0 + d.signum() * shift;
    let dim = (0.28 * dist).clamp(0.0, 0.72);
    let opacity = if dist > 2.15 {
        (1.0 - (dist - 2.15) / 0.45).clamp(0.0, 1.0)
    } else {
        1.0
    };
    let width = HERO_W * scale;
    let height = HERO_H * scale;
    CardLayout {
        x: cx - width * 0.5,
        y: HERO_CY - height * 0.5,
        width,
        height,
        scale,
        dim,
        opacity,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_oldest_to_newest_with_home_on_right_when_opened_from_home() {
        let state = SwitcherState::build(
            vec![
                ("".into(), "Home".into()),
                ("com.youtube".into(), "YouTube".into()),
                ("com.lampa".into(), "Lampa".into()),
                ("com.xplore".into(), "X-plore".into()),
            ],
            "Home".into(),
            "",
        );
        let pkgs: Vec<&str> = state.items.iter().map(|i| i.package.as_str()).collect();
        assert_eq!(pkgs, vec!["com.xplore", "com.lampa", "com.youtube", ""]);
        assert_eq!(state.focus, 3);
        assert!(state.focused().unwrap().is_home);
    }

    #[test]
    fn preserves_exact_chronological_order_including_home_position() {
        // Flow 1: X-plore -> Lampa -> Home -> Kinopoisk (opened from Kinopoisk)
        let from_home_launch = SwitcherState::build(
            vec![
                ("ru.kinopoisk.tv".into(), "Кинопоиск".into()),
                ("".into(), "Home".into()),
                ("top.rootu.lampa".into(), "Lampa".into()),
                ("com.xplore".into(), "X-plore".into()),
            ],
            "Home".into(),
            "ru.kinopoisk.tv",
        );
        let pkgs: Vec<&str> = from_home_launch
            .items
            .iter()
            .map(|i| i.package.as_str())
            .collect();
        assert_eq!(
            pkgs,
            vec!["com.xplore", "top.rootu.lampa", "", "ru.kinopoisk.tv"]
        );
        assert_eq!(from_home_launch.focus, 3);
        assert_eq!(
            from_home_launch.focused().unwrap().package,
            "ru.kinopoisk.tv"
        );

        // Flow 2: Direct switch via App Switcher from Kinopoisk -> Lampa (Home stays older!)
        let direct_switch = SwitcherState::build(
            vec![
                ("top.rootu.lampa".into(), "Lampa".into()),
                ("ru.kinopoisk.tv".into(), "Кинопоиск".into()),
                ("".into(), "Home".into()),
                ("com.xplore".into(), "X-plore".into()),
            ],
            "Home".into(),
            "top.rootu.lampa",
        );
        let direct_pkgs: Vec<&str> = direct_switch
            .items
            .iter()
            .map(|i| i.package.as_str())
            .collect();
        assert_eq!(
            direct_pkgs,
            vec!["com.xplore", "", "ru.kinopoisk.tv", "top.rootu.lampa"]
        );
        assert_eq!(direct_switch.focus, 3);
        // 1 tap left switches straight back to Kinopoisk!
        assert_eq!(direct_switch.items[2].package, "ru.kinopoisk.tv");

        // Single app open -> [Home, app], app is rightmost and focused
        let single = SwitcherState::build(
            vec![("ru.kinopoisk.tv".into(), "Кинопоиск".into())],
            "Home".into(),
            "ru.kinopoisk.tv",
        );
        let single_pkgs: Vec<&str> = single.items.iter().map(|i| i.package.as_str()).collect();
        assert_eq!(single_pkgs, vec!["", "ru.kinopoisk.tv"]);
        assert_eq!(single.focus, 1);
    }

    #[test]
    fn home_card_cannot_be_dismissed_and_app_dismiss_shifts_left() {
        let mut state = SwitcherState::build(
            vec![
                ("".into(), "Home".into()),
                ("com.youtube".into(), "YouTube".into()),
                ("com.lampa".into(), "Lampa".into()),
            ],
            "Home".into(),
            "",
        );
        // Home at index 2 cannot be dismissed
        assert!(state.dismiss_focused().is_none());
        assert_eq!(state.items.len(), 3);

        // Move left to YouTube (index 1) and dismiss -> Lampa (index 0) slides into focus
        assert!(state.move_focus(-1));
        let (idx, removed) = state.dismiss_focused().unwrap();
        assert_eq!(idx, 1);
        assert_eq!(removed.package, "com.youtube");
        assert_eq!(state.focus, 0);
        assert_eq!(state.focused().unwrap().package, "com.lampa");

        // Dismiss leftmost Lampa (index 0) -> Home becomes index 0
        let (idx2, removed2) = state.dismiss_focused().unwrap();
        assert_eq!(idx2, 0);
        assert_eq!(removed2.package, "com.lampa");
        assert_eq!(state.focus, 0);
        assert!(state.focused().unwrap().is_home);
    }

    #[test]
    fn symmetric_fan_deck_stays_tightly_grouped_without_discontinuity() {
        let c0 = card_layout(0.0);
        let l1 = card_layout(-1.0);
        let l2 = card_layout(-2.0);
        let r1 = card_layout(1.0);
        let r2 = card_layout(2.0);

        assert!((c0.width - 1360.0).abs() < 0.5);
        assert!((c0.height - 765.0).abs() < 0.5);

        let peek_l1 = c0.x - l1.x;
        let peek_l2 = l1.x - l2.x;
        let peek_r1 = (r1.x + r1.width) - (c0.x + c0.width);
        let peek_r2 = (r2.x + r2.width) - (r1.x + r1.width);

        assert!(
            (180.0..=195.0).contains(&peek_l1),
            "expected ~186 dp near peek, got {peek_l1}"
        );
        assert!(
            (70.0..=85.0).contains(&peek_l2),
            "expected ~75 dp far peek, got {peek_l2}"
        );
        assert!((peek_l1 - peek_r1).abs() < 0.5);
        assert!((peek_l2 - peek_r2).abs() < 0.5);
        // All 5 visible cards stay inside 1920 dp viewport
        assert!(l2.x >= 10.0 && (r2.x + r2.width) <= 1910.0);

        // Velocity across d = 0 is identical in both directions (zero jump)
        let eps = 0.01;
        let step_left =
            (c0.x + c0.width * 0.5) - (card_layout(-eps).x + card_layout(-eps).width * 0.5);
        let step_right =
            (card_layout(eps).x + card_layout(eps).width * 0.5) - (c0.x + c0.width * 0.5);
        assert!((step_left - step_right).abs() < 0.01);
        assert!(l1.scale < c0.scale && l2.scale < l1.scale);
        assert!(l1.dim > c0.dim && l2.dim > l1.dim);
    }

    #[test]
    fn preview_window_stays_bounded() {
        let state = SwitcherState::build(
            (0..10).map(|i| (format!("pkg.{i}"), format!("App {i}"))).collect(),
            "Home".into(),
            "pkg.5",
        );
        let win = state.preview_window();
        assert!(win.len() <= 5);
        assert!(win.contains(&state.focus));
        assert_eq!(SwitcherState::preview_resolution(0), (960, 540));
        assert_eq!(SwitcherState::preview_resolution(1), (640, 360));
        assert_eq!(SwitcherState::preview_resolution(2), (640, 360));
    }
}
