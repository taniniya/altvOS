//! Frame-paced app open/close transition timing.
//!
//! Advancing normalized time `elapsed` strictly after each painted frame
//! (with bounded `dt`) keeps the easing curve intact and guarantees the
//! exact same visual speed on every repeat, regardless of first-frame
//! cache uploads or mid-transition IPC spikes.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Idle,
    OpenApp,
    OpenMenu,
    CloseApp,
    CloseMenu,
}

pub struct Transition {
    mode: Mode,
    warmup: u8,
    elapsed: f32,
    duration: f32,
    done: bool,
    last_frame: Option<std::time::Instant>,
}

impl Default for Transition {
    fn default() -> Self {
        Self {
            mode: Mode::Idle,
            warmup: 0,
            elapsed: 0.0,
            duration: 0.36,
            done: false,
            last_frame: None,
        }
    }
}

pub struct Step {
    pub progress: Option<f32>,
    pub preparing: Option<bool>,
    pub redraw: bool,
}

impl Transition {
    pub fn step(
        &mut self,
        desired: Mode,
        captured: bool,
        menu_primed: bool,
        now: std::time::Instant,
    ) -> Step {
        if desired == Mode::Idle {
            self.reset();
            return Step {
                progress: None,
                preparing: None,
                redraw: false,
            };
        }

        if desired != self.mode {
            if !captured {
                return Step {
                    progress: None,
                    preparing: None,
                    redraw: true,
                };
            }
            self.mode = desired;
            self.elapsed = 0.0;
            self.done = false;
            self.duration = match desired {
                Mode::OpenApp | Mode::OpenMenu => 0.36,
                Mode::CloseApp | Mode::CloseMenu => 0.32,
                Mode::Idle => 0.36,
            };
            // Frame 1 just finished painting and uploading/caching layers.
            // Unprimed Settings gets one extra warmup frame before motion starts.
            self.warmup = match desired {
                Mode::OpenMenu if !menu_primed => 1,
                _ => 0,
            };
            if self.warmup == 0 {
                self.last_frame = Some(now);
                return Step {
                    progress: None,
                    preparing: Some(false),
                    redraw: true,
                };
            }
            self.last_frame = None;
            return Step {
                progress: None,
                preparing: Some(true),
                redraw: true,
            };
        }

        if self.warmup > 0 {
            self.warmup -= 1;
            if self.warmup == 0 {
                self.last_frame = Some(now);
                return Step {
                    progress: None,
                    preparing: Some(false),
                    redraw: true,
                };
            }
            return Step {
                progress: None,
                preparing: None,
                redraw: true,
            };
        }

        if self.done {
            return Step {
                progress: None,
                preparing: None,
                redraw: false,
            };
        }

        let dt = self
            .last_frame
            .replace(now)
            .map_or(1.0 / 60.0, |prev| {
                now.saturating_duration_since(prev)
                    .as_secs_f32()
                    .clamp(0.008, 0.034)
            });
        self.elapsed = (self.elapsed + dt).min(self.duration);
        let t = (self.elapsed / self.duration).clamp(0.0, 1.0);
        let progress = progress_for(self.mode, t);
        if self.elapsed >= self.duration {
            self.done = true;
        }
        Step {
            progress: Some(progress),
            preparing: None,
            redraw: true,
        }
    }

    fn reset(&mut self) {
        self.mode = Mode::Idle;
        self.warmup = 0;
        self.elapsed = 0.0;
        self.done = false;
        self.last_frame = None;
    }
}

pub fn progress_for(mode: Mode, t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t <= 0.0 {
        return match mode {
            Mode::CloseMenu => 1.0,
            Mode::CloseApp => 0.85,
            _ => 0.0,
        };
    }
    if t >= 1.0 {
        return match mode {
            Mode::CloseApp | Mode::CloseMenu => 0.0,
            _ => 1.0,
        };
    }
    let e = cubic_bezier(0.22, 0.61, 0.36, 1.0, t);
    match mode {
        Mode::OpenApp | Mode::OpenMenu => e,
        Mode::CloseMenu => 1.0 - e,
        Mode::CloseApp => 0.85 * (1.0 - e),
        Mode::Idle => 0.0,
    }
}

fn sample_bezier(p1: f32, p2: f32, s: f32) -> f32 {
    let inv = 1.0 - s;
    3.0 * inv * inv * s * p1 + 3.0 * inv * s * s * p2 + s * s * s
}

fn sample_bezier_slope(p1: f32, p2: f32, s: f32) -> f32 {
    let inv = 1.0 - s;
    3.0 * inv * inv * p1 + 6.0 * inv * s * (p2 - p1) + 3.0 * s * s * (1.0 - p2)
}

fn cubic_bezier(x1: f32, y1: f32, x2: f32, y2: f32, x: f32) -> f32 {
    let mut s = x;
    for _ in 0..5 {
        let err = sample_bezier(x1, x2, s) - x;
        let slope = sample_bezier_slope(x1, x2, s);
        if slope.abs() < 1e-5 {
            break;
        }
        s = (s - err / slope).clamp(0.0, 1.0);
    }
    sample_bezier(y1, y2, s).clamp(0.0, 1.0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FolderState {
    Closed,
    Opening,
    Open,
    Closing,
}

/// Frame-paced open/close timing for tvOS folders.
///
/// Mirrors `Transition`: waits for the warmup frame that uploads the bokeh
/// backdrop and caches the folder sheet into a single GPU layer before
/// advancing `elapsed` with clamped `dt`, and supports smooth mid-flight
/// reversal when the user presses Back or OK before the animation settles.
pub struct FolderTransition {
    state: FolderState,
    start_progress: f32,
    progress: f32,
    elapsed: f32,
    duration: f32,
    last_frame: Option<std::time::Instant>,
}

impl Default for FolderTransition {
    fn default() -> Self {
        Self {
            state: FolderState::Closed,
            start_progress: 0.0,
            progress: 0.0,
            elapsed: 0.0,
            duration: 0.30,
            last_frame: None,
        }
    }
}

pub struct FolderStep {
    pub progress: Option<f32>,
    pub preparing: Option<bool>,
    pub redraw: bool,
    pub closed: bool,
}

impl FolderTransition {
    /// Open/close frame-paced transition state.
    pub fn step(
        &mut self,
        open: bool,
        has_content: bool,
        enable_motion: bool,
        now: std::time::Instant,
    ) -> FolderStep {
        // Immediate teardown (folder dissolved/ungrouped): reset without animating.
        if !open && !has_content {
            let was_active = self.state != FolderState::Closed || self.progress != 0.0;
            self.reset();
            return FolderStep {
                progress: was_active.then_some(0.0),
                preparing: was_active.then_some(false),
                redraw: false,
                closed: false,
            };
        }

        match self.state {
            FolderState::Closed => {
                if !open {
                    return FolderStep {
                        progress: None,
                        preparing: None,
                        redraw: false,
                        closed: false,
                    };
                }
                // Frame 1 just finished painting/caching the folder sheet at p = 0.
                // Start smooth motion immediately on the next frame with one nominal step.
                self.state = FolderState::Opening;
                self.start_progress = 0.0;
                self.duration = if enable_motion { 0.30 } else { 0.14 };
                self.elapsed = 1.0 / 60.0;
                self.last_frame = Some(now);
                let e = cubic_bezier(0.32, 0.72, 0.36, 1.0, (self.elapsed / self.duration).clamp(0.0, 1.0));
                self.progress = e;
                FolderStep {
                    progress: Some(self.progress),
                    preparing: Some(false),
                    redraw: true,
                    closed: false,
                }
            }
            FolderState::Opening => {
                if !open {
                    // Smooth mid-flight reversal back to closed from current progress.
                    self.state = FolderState::Closing;
                    self.start_progress = self.progress;
                    let base = if enable_motion { 0.28 } else { 0.12 };
                    self.duration = base * self.start_progress.max(0.25);
                    self.elapsed = 1.0 / 60.0;
                    self.last_frame = Some(now);
                    let t = (self.elapsed / self.duration).clamp(0.0, 1.0);
                    let e = cubic_bezier(0.32, 0.72, 0.36, 1.0, t);
                    self.progress = (self.start_progress * (1.0 - e)).clamp(0.0, 1.0);
                    if self.elapsed >= self.duration || self.progress <= 0.0 {
                        self.reset();
                        return FolderStep {
                            progress: Some(0.0),
                            preparing: Some(false),
                            redraw: true,
                            closed: true,
                        };
                    }
                    return FolderStep {
                        progress: Some(self.progress),
                        preparing: Some(false),
                        redraw: true,
                        closed: false,
                    };
                }
                let dt = self.advance_dt(now);
                self.elapsed = (self.elapsed + dt).min(self.duration);
                let t = (self.elapsed / self.duration).clamp(0.0, 1.0);
                if self.elapsed >= self.duration {
                    self.state = FolderState::Open;
                    self.progress = 1.0;
                    self.last_frame = None;
                    return FolderStep {
                        progress: Some(1.0),
                        preparing: Some(false),
                        redraw: true,
                        closed: false,
                    };
                }
                let e = cubic_bezier(0.32, 0.72, 0.36, 1.0, t);
                self.progress = (self.start_progress + (1.0 - self.start_progress) * e).clamp(0.0, 1.0);
                FolderStep {
                    progress: Some(self.progress),
                    preparing: None,
                    redraw: true,
                    closed: false,
                }
            }
            FolderState::Open => {
                if open {
                    return FolderStep {
                        progress: None,
                        preparing: None,
                        redraw: false,
                        closed: false,
                    };
                }
                // Frame 1 of closing just finished caching the settled folder sheet at p = 1.
                self.state = FolderState::Closing;
                self.start_progress = 1.0;
                self.duration = if enable_motion { 0.28 } else { 0.12 };
                self.elapsed = 1.0 / 60.0;
                self.last_frame = Some(now);
                let e = cubic_bezier(0.32, 0.72, 0.36, 1.0, (self.elapsed / self.duration).clamp(0.0, 1.0));
                self.progress = (1.0 - e).clamp(0.0, 1.0);
                FolderStep {
                    progress: Some(self.progress),
                    preparing: Some(false),
                    redraw: true,
                    closed: false,
                }
            }
            FolderState::Closing => {
                if open {
                    // Smooth mid-flight reversal back to open from current progress.
                    self.state = FolderState::Opening;
                    self.start_progress = self.progress;
                    let base = if enable_motion { 0.30 } else { 0.14 };
                    self.duration = base * (1.0 - self.start_progress).max(0.25);
                    self.elapsed = 1.0 / 60.0;
                    self.last_frame = Some(now);
                    let t = (self.elapsed / self.duration).clamp(0.0, 1.0);
                    let e = cubic_bezier(0.32, 0.72, 0.36, 1.0, t);
                    self.progress = (self.start_progress + (1.0 - self.start_progress) * e).clamp(0.0, 1.0);
                    return FolderStep {
                        progress: Some(self.progress),
                        preparing: Some(false),
                        redraw: true,
                        closed: false,
                    };
                }
                let dt = self.advance_dt(now);
                self.elapsed = (self.elapsed + dt).min(self.duration);
                let t = (self.elapsed / self.duration).clamp(0.0, 1.0);
                if self.elapsed >= self.duration {
                    self.reset();
                    return FolderStep {
                        progress: Some(0.0),
                        preparing: Some(false),
                        redraw: true,
                        closed: true,
                    };
                }
                let e = cubic_bezier(0.32, 0.72, 0.36, 1.0, t);
                self.progress = (self.start_progress * (1.0 - e)).clamp(0.0, 1.0);
                FolderStep {
                    progress: Some(self.progress),
                    preparing: None,
                    redraw: true,
                    closed: false,
                }
            }
        }
    }

    fn advance_dt(&mut self, now: std::time::Instant) -> f32 {
        self.last_frame
            .replace(now)
            .map_or(1.0 / 60.0, |prev| {
                now.saturating_duration_since(prev)
                    .as_secs_f32()
                    .clamp(0.008, 0.034)
            })
    }

    fn reset(&mut self) {
        self.state = FolderState::Closed;
        self.start_progress = 0.0;
        self.progress = 0.0;
        self.elapsed = 0.0;
        self.last_frame = None;
    }
}

/// Keep the glass, focus highlight and caption on the same frame clock.
#[derive(Default)]
pub struct MenuTransition {
    target_open: bool,
    start_progress: f32,
    start_release: f32,
    progress: f32,
    release: f32,
    elapsed: f32,
    duration: f32,
    frame_interval: f32,
    previous_intervals: [f32; 2],
    last_frame: Option<std::time::Instant>,
}

#[derive(Default)]
pub struct MenuStep {
    pub progress: Option<f32>,
    pub release: f32,
    pub redraw: bool,
    pub closed: bool,
}

impl MenuTransition {
    pub fn step(
        &mut self,
        open: bool,
        capturing: bool,
        has_items: bool,
        enable_motion: bool,
        now: std::time::Instant,
    ) -> MenuStep {
        if !has_items {
            let active = self.progress != 0.0;
            *self = Self::default();
            return MenuStep {
                progress: active.then_some(0.0),
                ..MenuStep::default()
            };
        }
        if open && capturing {
            return MenuStep {
                redraw: true,
                ..MenuStep::default()
            };
        }
        // Back can arrive after capture but before the first visible frame.
        // In that case there is no sheet to animate, only its model to release.
        if !open && self.progress == 0.0 {
            *self = Self::default();
            return MenuStep {
                closed: true,
                ..MenuStep::default()
            };
        }
        let target = if open { 1.0 } else { 0.0 };
        if self.target_open != open {
            self.target_open = open;
            self.start_progress = self.progress;
            self.start_release = self.release;
            let seconds = if !enable_motion {
                0.08
            } else if open {
                0.275
            } else {
                0.295
            };
            self.duration = seconds * (target - self.progress).abs().max(0.25);
            self.elapsed = 0.0;
            self.frame_interval = 1.0 / 60.0;
            self.previous_intervals = [self.frame_interval; 2];
            self.last_frame = None;
        } else if self.progress == target {
            return MenuStep::default();
        }

        // An isolated late swap is often followed by a very short frame.
        // Use the median of three frame starts to reject that pair without
        // accelerating the fold, while adapting to a sustained rate change.
        if let Some(prev) = self.last_frame.replace(now) {
            let dt = now
                .saturating_duration_since(prev)
                .as_secs_f32()
                .clamp(0.008, 0.034);
            let [a, b] = self.previous_intervals;
            self.previous_intervals = [b, dt];
            let median = dt.clamp(a.min(b), a.max(b));
            self.frame_interval += 0.25 * (median - self.frame_interval);
        }
        self.elapsed += self.frame_interval;
        let t = (self.elapsed / self.duration).min(1.0);
        let phase = if !enable_motion {
            t
        } else if open {
            cubic_bezier(0.25, 0.265, 0.36, 1.0, t)
        } else if self.start_progress < 0.99 {
            // Back during expansion should immediately reverse the moving sheet.
            cubic_bezier(0.27, 0.25, 0.48, 1.0, t)
        } else if t < 0.20 {
            // Short press, then accelerate from the same velocity into the fold.
            0.08 * t
        } else {
            0.016 + 0.984 * cubic_bezier(0.49, 0.032, 0.50, 1.0, (t - 0.20) / 0.80)
        };
        self.progress = if t >= 1.0 {
            target
        } else {
            self.start_progress + (target - self.start_progress) * phase
        };
        let release_target = if open || !enable_motion { 0.0 } else { 1.0 };
        let u = (self.elapsed / self.duration.min(0.115)).min(1.0);
        self.release =
            self.start_release + (release_target - self.start_release) * u * u * (3.0 - 2.0 * u);
        let closed = !open && t >= 1.0;
        if closed {
            *self = Self::default();
        }
        MenuStep {
            progress: Some(self.progress),
            release: self.release,
            redraw: t < 1.0,
            closed,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn repeated_closes_produce_identical_frame_counts() {
        let mut tr = Transition::default();
        let mut t = Instant::now();
        let mut counts = Vec::new();
        for _ in 0..3 {
            let mut frames = 0;
            // Frame 1 (warmup)
            let s = tr.step(Mode::CloseMenu, true, true, t);
            assert_eq!(s.preparing, Some(false));
            assert!(s.redraw);
            loop {
                t += Duration::from_micros(16_683);
                let s = tr.step(Mode::CloseMenu, true, true, t);
                frames += 1;
                if let Some(p) = s.progress
                    && p <= 0.0
                {
                    break;
                }
            }
            tr.step(Mode::Idle, false, true, t);
            counts.push(frames);
        }
        assert_eq!(counts[0], counts[1]);
        assert_eq!(counts[1], counts[2]);
        assert!(counts[0] >= 18 && counts[0] <= 21, "got {counts:?}");
    }

    #[test]
    fn frame_hiccup_does_not_skip_easing_curve() {
        let mut tr = Transition::default();
        let mut t = Instant::now();
        tr.step(Mode::OpenApp, true, true, t);
        // Simulate a 200ms stall (e.g. Binder IPC or cache upload)
        t += Duration::from_millis(200);
        let s = tr.step(Mode::OpenApp, true, true, t);
        let p = s.progress.unwrap();
        // Bounded dt (34ms / 360ms = 0.094) keeps opening smoothly at takeoff
        assert!(p > 0.0 && p < 0.28, "expected smooth takeoff, got {p}");
    }

    #[test]
    fn curves_are_monotonic_and_hit_endpoints() {
        for mode in [Mode::OpenApp, Mode::OpenMenu] {
            let mut prev = 0.0;
            for i in 0..=20 {
                let p = progress_for(mode, i as f32 / 20.0);
                assert!(p >= prev);
                prev = p;
            }
            assert_eq!(prev, 1.0);
        }
        for mode in [Mode::CloseApp, Mode::CloseMenu] {
            let mut prev = 1.0;
            for i in 0..=20 {
                let p = progress_for(mode, i as f32 / 20.0);
                assert!(p <= prev);
                prev = p;
            }
            assert_eq!(prev, 0.0);
        }
    }

    #[test]
    fn folder_open_and_close_are_smooth_and_bounded() {
        let mut ft = FolderTransition::default();
        let mut t = Instant::now();
        // Opening: frame 1 warmup finished, first step takes off gently.
        let mut open_steps = Vec::new();
        let s0 = ft.step(true, true, true, t);
        assert_eq!(s0.preparing, Some(false));
        assert!(s0.redraw);
        assert!(!s0.closed);
        open_steps.push(s0.progress.unwrap());
        // Simulate a 200ms stall on frame 2: bounded dt keeps curve intact.
        t += Duration::from_millis(200);
        let s1 = ft.step(true, true, true, t);
        let p1 = s1.progress.unwrap();
        assert!(p1 > open_steps[0] && p1 < 0.45, "stall skipped open curve: {p1}");
        open_steps.push(p1);
        loop {
            t += Duration::from_millis(20);
            let s = ft.step(true, true, true, t);
            let p = s.progress.unwrap();
            assert!(p >= *open_steps.last().unwrap());
            open_steps.push(p);
            if p >= 1.0 {
                break;
            }
        }
        assert_eq!(*open_steps.last().unwrap(), 1.0);
        assert!(open_steps.len() >= 13 && open_steps.len() <= 17, "got {}", open_steps.len());

        // Settled open emits no redraw.
        let idle = ft.step(true, true, true, t);
        assert!(!idle.redraw);

        // Closing: monotonic down to 0.0 with closed=true on completion.
        let mut close_steps = Vec::new();
        let c0 = ft.step(false, true, true, t);
        assert_eq!(c0.preparing, Some(false));
        assert!(!c0.closed);
        close_steps.push(c0.progress.unwrap());
        loop {
            t += Duration::from_millis(20);
            let s = ft.step(false, true, true, t);
            let p = s.progress.unwrap();
            assert!(p <= *close_steps.last().unwrap());
            close_steps.push(p);
            if s.closed {
                break;
            }
        }
        assert_eq!(*close_steps.last().unwrap(), 0.0);
        assert!(close_steps.len() >= 12 && close_steps.len() <= 17, "got {}", close_steps.len());
    }

    #[test]
    fn folder_mid_flight_reversal_is_continuous() {
        let mut ft = FolderTransition::default();
        let mut t = Instant::now();
        let mut p = ft.step(true, true, true, t).progress.unwrap();
        for _ in 0..4 {
            t += Duration::from_millis(20);
            p = ft.step(true, true, true, t).progress.unwrap();
        }
        assert!(p > 0.3 && p < 0.85, "mid-open p={p}");
        // Reverse to closing: must step downward smoothly from p, not jump to 1.0.
        t += Duration::from_millis(20);
        let rev = ft.step(false, true, true, t).progress.unwrap();
        assert!(rev < p && rev > 0.0, "expected smooth reverse from {p}, got {rev}");
    }

    #[test]
    fn folder_immediate_dissolve_resets_without_animating() {
        let mut ft = FolderTransition::default();
        let mut t = Instant::now();
        ft.step(true, true, true, t);
        t += Duration::from_millis(20);
        let s = ft.step(false, false, true, t);
        assert_eq!(s.progress, Some(0.0));
        assert!(!s.redraw);
        assert!(!s.closed);
    }

    #[test]
    fn menu_waits_for_capture_then_unfurls_and_collapses_smoothly() {
        let mut mt = MenuTransition::default();
        let mut t = Instant::now();
        // Capture frame holds progress at None while requesting redraw.
        let cap = mt.step(true, true, true, true, t);
        assert_eq!(cap.progress, None);
        assert!(cap.redraw);
        assert!(!cap.closed);

        // Once captured, unfurls monotonically to 1.0.
        let mut prev = 0.0;
        let mut frames = 0;
        loop {
            t += Duration::from_millis(16);
            let s = mt.step(true, false, true, true, t);
            let p = s.progress.unwrap();
            assert!(p >= prev);
            prev = p;
            frames += 1;
            if p >= 1.0 {
                break;
            }
        }
        assert_eq!(prev, 1.0);
        assert!((14..=18).contains(&frames), "open frames={frames}");

        // Collapse runs smoothly back to 0.0 and emits closed=true at the end.
        let mut cframes = 0;
        loop {
            t += Duration::from_millis(16);
            let s = mt.step(false, false, true, true, t);
            let p = s.progress.unwrap();
            assert!(p <= prev);
            prev = p;
            cframes += 1;
            if s.closed {
                break;
            }
        }
        assert_eq!(prev, 0.0);
        assert!((17..=19).contains(&cframes), "close frames={cframes}");
    }

    #[test]
    fn menu_releases_highlight_before_collapsing() {
        let mut menu = MenuTransition::default();
        let mut now = Instant::now();
        let mut frame = |open| {
            now += Duration::from_secs_f32(1.0 / 60.0);
            menu.step(open, false, true, true, now)
        };
        for i in 1..=18 {
            let step = frame(true);
            assert_eq!(step.release, 0.0);
            match i {
                3 => assert!((0.25..0.35).contains(&step.progress.unwrap())),
                6 => assert!((0.58..0.68).contains(&step.progress.unwrap())),
                18 => assert!(!step.redraw),
                _ => {}
            }
        }
        let mut prev = 1.0;
        for i in 1..=18 {
            let step = frame(false);
            let p = step.progress.unwrap();
            assert!(prev - p < 0.145, "abrupt fold at frame {i}");
            prev = p;
            if i == 4 {
                assert!(step.release > 0.5 && p > 0.97);
            } else if i == 7 {
                assert_eq!(step.release, 1.0);
                assert!((0.83..0.92).contains(&p));
            } else if i == 12 {
                assert!((0.23..0.37).contains(&p));
            }
            assert_eq!(step.closed, i == 18);
        }
        assert!(!frame(false).redraw);
    }

    #[test]
    fn menu_does_not_jump_when_a_frame_is_late() {
        let mut menu = MenuTransition::default();
        let mut now = Instant::now();
        let mut previous = 0.0;
        for ms in [17, 16, 17, 83, 8, 17, 16, 17] {
            now += Duration::from_millis(ms);
            let p = menu.step(true, false, true, true, now).progress.unwrap();
            assert!((0.0..0.155).contains(&(p - previous)));
            previous = p;
        }
    }

    #[test]
    fn menu_close_starts_on_back_and_rejects_an_isolated_late_swap() {
        let mut menu = MenuTransition::default();
        let mut now = Instant::now();
        let tick = Duration::from_secs_f32(1.0 / 60.0);
        for _ in 0..18 {
            now += tick;
            menu.step(true, false, true, true, now);
        }
        now += Duration::from_secs(5);
        let first = menu.step(false, false, true, true, now);
        assert!(first.progress.unwrap() < 1.0 && first.release > 0.0);
        assert!(first.redraw);
        for frame in 2..=18 {
            now += match frame {
                2 => Duration::from_millis(50),
                3 => Duration::from_millis(8),
                _ => tick,
            };
            let step = menu.step(false, false, true, true, now);
            assert_eq!(step.closed, frame == 18);
            assert_eq!(step.redraw, frame != 18);
            if frame < 18 {
                assert!((menu.elapsed - frame as f32 / 60.0).abs() < 0.0001);
            }
        }
    }

    #[test]
    fn back_during_menu_capture_does_not_leave_rows_or_start_motion() {
        let mut menu = MenuTransition::default();
        let now = Instant::now();
        assert!(menu.step(true, true, true, true, now).redraw);
        let cancel = menu.step(false, false, true, true, now);
        assert!(cancel.closed && !cancel.redraw && cancel.progress.is_none());
        assert!(!menu.step(false, false, false, true, now).closed);
    }

    #[test]
    fn reopening_during_release_restores_the_highlight_continuously() {
        let mut menu = MenuTransition::default();
        let mut now = Instant::now();
        let mut frame = |open| {
            now += Duration::from_millis(17);
            menu.step(open, false, true, true, now)
        };
        for _ in 0..18 {
            frame(true);
        }
        for _ in 0..4 {
            frame(false);
        }
        let release = frame(false).release;
        let next = frame(true);
        assert!(next.release > 0.0 && next.release < release);
        for _ in 0..5 {
            assert!(!frame(true).closed);
        }
        assert!(!frame(true).redraw);
    }

    #[test]
    fn menu_reverses_without_replaying_the_release_or_losing_the_anchor() {
        let mut menu = MenuTransition::default();
        let mut now = Instant::now();
        let mut frame = |open, items| {
            now += Duration::from_millis(16);
            menu.step(open, false, items, true, now)
        };
        for _ in 0..5 {
            frame(true, true);
        }
        let opening = frame(true, true).progress.unwrap();
        let closing = frame(false, true).progress.unwrap();
        assert!(closing > 0.0 && closing < opening - 0.02);
        let reopened = frame(true, true).progress.unwrap();
        assert!(reopened > closing && reopened < 1.0);
        assert_eq!(frame(false, false).progress, Some(0.0));
        assert!(!frame(false, false).redraw);
    }
}
