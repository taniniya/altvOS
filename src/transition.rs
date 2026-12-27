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
}
