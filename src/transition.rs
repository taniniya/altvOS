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
    FadeOpenMenu,
    FadeCloseMenu,
}

pub struct Transition {
    mode: Mode,
    warmup: u8,
    holding: bool,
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
            holding: false,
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
        close_revealed: bool,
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
                Mode::OpenApp | Mode::OpenMenu => 0.40,
                Mode::CloseApp => 0.36,
                Mode::CloseMenu => 0.32,
                Mode::FadeOpenMenu => 0.18,
                Mode::FadeCloseMenu => 0.16,
                Mode::Idle => 0.40,
            };
            // Frame 1 just finished painting and uploading/caching layers.
            // Unprimed Settings gets one extra warmup frame before motion starts.
            self.warmup = match desired {
                Mode::OpenMenu | Mode::FadeOpenMenu if !menu_primed => 1,
                _ => 0,
            };
            // Hold CloseApp at fullscreen (p = 1.0) until Android finishes
            // uncovering LauncherActivity, with zero wasted redraws during hold.
            self.holding = desired == Mode::CloseApp && !close_revealed;
            if self.holding {
                self.last_frame = None;
                return Step {
                    progress: None,
                    preparing: Some(true),
                    redraw: false,
                };
            }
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

        if self.holding {
            if !close_revealed {
                return Step {
                    progress: None,
                    preparing: None,
                    redraw: false,
                };
            }
            self.holding = false;
            self.last_frame = Some(now);
            self.elapsed = (1.0 / 60.0_f32).min(self.duration);
            let t = (self.elapsed / self.duration).clamp(0.0, 1.0);
            let progress = progress_for(self.mode, t);
            if self.elapsed >= self.duration {
                self.done = true;
            }
            return Step {
                progress: Some(progress),
                preparing: Some(false),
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
        self.holding = false;
        self.elapsed = 0.0;
        self.done = false;
        self.last_frame = None;
    }
}

pub fn progress_for(mode: Mode, t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t <= 0.0 {
        return match mode {
            Mode::CloseApp | Mode::CloseMenu | Mode::FadeCloseMenu => 1.0,
            _ => 0.0,
        };
    }
    if t >= 1.0 {
        return match mode {
            Mode::CloseApp | Mode::CloseMenu | Mode::FadeCloseMenu => 0.0,
            _ => 1.0,
        };
    }
    match mode {
        // Spring-loaded takeoff out of the compressed tile press, then smooth deceleration.
        Mode::OpenApp | Mode::OpenMenu => cubic_bezier(0.18, 0.72, 0.28, 1.0, t),
        Mode::FadeOpenMenu => cubic_bezier(0.22, 0.61, 0.36, 1.0, t),
        Mode::CloseMenu | Mode::FadeCloseMenu => 1.0 - cubic_bezier(0.22, 0.61, 0.36, 1.0, t),
        // Fast detachment from screen edges, then soft tvOS magnetic settle into the tile.
        Mode::CloseApp => 1.0 - cubic_bezier(0.18, 0.78, 0.24, 1.0, t),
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

/// Crossfade duration (seconds) matching the tvOS Top Shelf reference.
pub const WALL_FADE_SECS: f32 = 0.230;
/// Total directional slide duration (seconds) for the incoming layer.
pub const WALL_SLIDE_SECS: f32 = 0.480;
/// Initial horizontal UV offset (~5.8% of screen width, ~111 px at 1080p).
pub const WALL_SLIDE_AMPLITUDE: f32 = 0.058;
const WALL_SLIDE_OMEGA: f32 = 10.2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WallMode {
    /// Outgoing texture fades out stationary while incoming fades in and slides to center.
    TexToTex,
    /// Gradient transitions to an incoming texture that fades in and slides to center.
    GradToTex,
    /// Outgoing texture (or Settings gear) fades out stationary.
    TexToGrad,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WallSample {
    /// Active mode while animating (`None` when settled).
    pub mode: Option<WallMode>,
    /// Mode that completed on this exact step (`TexToGrad` callers use this to release old art).
    pub finished: Option<WallMode>,
    /// Smoothstep fade value in `[0.0, 1.0]`:
    /// incoming opacity for `TexToTex`/`GradToTex`, remaining outgoing opacity for `TexToGrad`.
    pub alpha: f32,
    /// Outgoing wallpaper dim captured at transition start.
    pub prev_wall_dim: f32,
    /// Current horizontal UV offset for the incoming layer (`-0.058..+0.058 -> 0.0`).
    pub offset: f32,
    /// Frozen horizontal UV offset for the outgoing layer.
    pub prev_offset: f32,
    /// True once the 230 ms crossfade phase is done (outgoing textures can be freed early).
    pub fade_done: bool,
    /// True while animation still needs further frames.
    pub active: bool,
}

impl Default for WallSample {
    fn default() -> Self {
        Self {
            mode: None,
            finished: None,
            alpha: 1.0,
            prev_wall_dim: 0.0,
            offset: 0.0,
            prev_offset: 0.0,
            fade_done: true,
            active: false,
        }
    }
}

/// Shared tvOS-style Top Shelf wallpaper & Settings gear transition core.
///
/// Decouples the fast uniform crossfade (~230 ms smoothstep) from the longer
/// critically-damped spring slide (~680 ms, ±5.8% screen width) of the
/// incoming layer, while keeping the outgoing layer stationary.
#[derive(Default)]
pub struct WallTransition {
    mode: Option<WallMode>,
    elapsed: f32,
    duration: f32,
    start_offset: f32,
    current_offset: f32,
    prev_offset: f32,
    prev_wall_dim: f32,
    last_frame: Option<std::time::Instant>,
}

pub fn smoothstep01(t: f32) -> f32 {
    let x = t.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// Normalized critically-damped spring displacement in `[1.0 -> 0.0]` over `WALL_SLIDE_SECS`.
pub fn wall_slide_factor(elapsed: f32) -> f32 {
    if elapsed <= 0.0 {
        return 1.0;
    }
    if elapsed >= WALL_SLIDE_SECS {
        return 0.0;
    }
    let raw = |t: f32| {
        let wt = WALL_SLIDE_OMEGA * t;
        (1.0 + wt) * (-wt).exp()
    };
    let tail = raw(WALL_SLIDE_SECS);
    ((raw(elapsed) - tail) / (1.0 - tail)).clamp(0.0, 1.0)
}

impl WallTransition {
    pub fn is_active(&self) -> bool {
        self.mode.is_some()
    }

    pub fn mode(&self) -> Option<WallMode> {
        self.mode
    }

    pub fn prev_wall_dim(&self) -> f32 {
        self.prev_wall_dim
    }

    pub fn reset(&mut self) {
        self.mode = None;
        self.elapsed = 0.0;
        self.duration = 0.0;
        self.start_offset = 0.0;
        self.current_offset = 0.0;
        self.prev_offset = 0.0;
        self.prev_wall_dim = 0.0;
        self.last_frame = None;
    }

    /// Start a new transition.
    ///
    /// `direction`: `-1` when moving left in the Dock (incoming enters from left,
    /// sliding left-to-right), `+1` when moving right (incoming enters from right,
    /// sliding right-to-left), `0` for an in-place crossfade without horizontal slide.
    pub fn start(
        &mut self,
        mode: WallMode,
        direction: i8,
        prev_wall_dim: f32,
        enable_motion: bool,
    ) {
        if !enable_motion {
            self.reset();
            return;
        }
        let prev_offset = self.current_offset;
        let dir = match mode {
            WallMode::TexToGrad => 0,
            WallMode::TexToTex | WallMode::GradToTex => direction.clamp(-1, 1),
        };
        let start_offset = dir as f32 * WALL_SLIDE_AMPLITUDE;
        self.mode = Some(mode);
        self.elapsed = 0.0;
        self.duration = if dir != 0 {
            WALL_SLIDE_SECS
        } else {
            WALL_FADE_SECS
        };
        self.start_offset = start_offset;
        self.current_offset = start_offset;
        self.prev_offset = prev_offset;
        self.prev_wall_dim = prev_wall_dim;
        self.last_frame = None;
    }

    /// Advance the transition for the current render frame.
    pub fn sample(&mut self, now: std::time::Instant) -> WallSample {
        let Some(mode) = self.mode else {
            return WallSample::default();
        };
        if let Some(prev) = self.last_frame.replace(now) {
            let dt = now
                .saturating_duration_since(prev)
                .as_secs_f32()
                .clamp(0.004, 0.034);
            self.elapsed = (self.elapsed + dt).min(self.duration);
        }
        let fade_raw = (self.elapsed / WALL_FADE_SECS).clamp(0.0, 1.0);
        let fade = smoothstep01(fade_raw);
        let fade_done = fade_raw >= 1.0;
        let alpha = match mode {
            WallMode::TexToGrad => 1.0 - fade,
            WallMode::TexToTex | WallMode::GradToTex => fade,
        };
        let offset = if self.start_offset != 0.0 {
            self.start_offset * wall_slide_factor(self.elapsed)
        } else {
            0.0
        };
        self.current_offset = offset;
        if self.elapsed >= self.duration {
            self.reset();
            return WallSample {
                mode: None,
                finished: Some(mode),
                alpha: if mode == WallMode::TexToGrad { 0.0 } else { 1.0 },
                prev_wall_dim: 0.0,
                offset: 0.0,
                prev_offset: 0.0,
                fade_done: true,
                active: false,
            };
        }
        WallSample {
            mode: Some(mode),
            finished: None,
            alpha,
            prev_wall_dim: self.prev_wall_dim,
            offset,
            prev_offset: self.prev_offset,
            fade_done,
            active: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SwitcherPhase {
    Closed,
    Warmup,
    Opening,
    Open,
    Closing,
    LaunchingWarmup,
    Launching,
}

/// Frame-paced animation state machine for the tvOS 27 App Switcher.
///
/// Advances strictly after each rendered frame with clamped `dt` (8..34 ms),
/// waits for Home Screen GPU capture when needed, uses an exact critically-damped
/// physical spring for horizontal card scrolling, and gives launch expansion a
/// warmup frame before signaling Android `startActivity`.
pub struct SwitcherTransition {
    epoch: i32,
    phase: SwitcherPhase,
    open_p: f32,
    open_start: f32,
    open_elapsed: f32,
    open_duration: f32,
    launch_p: f32,
    launch_elapsed: f32,
    launch_signaled: bool,
    scroll_pos: f32,
    scroll_vel: f32,
    scroll_initialized: bool,
    dismiss_active: bool,
    dismiss_p: f32,
    dismiss_elapsed: f32,
    bump_seq: i32,
    bump_elapsed: f32,
    bump_active: bool,
    last_frame: Option<std::time::Instant>,
}

impl Default for SwitcherTransition {
    fn default() -> Self {
        Self {
            epoch: 0,
            phase: SwitcherPhase::Closed,
            open_p: 0.0,
            open_start: 0.0,
            open_elapsed: 0.0,
            open_duration: 0.26,
            launch_p: 0.0,
            launch_elapsed: 0.0,
            launch_signaled: false,
            scroll_pos: 0.0,
            scroll_vel: 0.0,
            scroll_initialized: false,
            dismiss_active: false,
            dismiss_p: 0.0,
            dismiss_elapsed: 0.0,
            bump_seq: 0,
            bump_elapsed: 0.0,
            bump_active: false,
            last_frame: None,
        }
    }
}

pub struct SwitcherStep {
    pub open_p: f32,
    pub launch_p: f32,
    pub scroll_pos: f32,
    pub dismiss_p: f32,
    pub home_bump: f32,
    pub animating: bool,
    pub redraw: bool,
    pub closed: bool,
    pub launch_ready: bool,
    pub dismiss_done: bool,
}

impl SwitcherTransition {
    #[allow(clippy::too_many_arguments)]
    pub fn step(
        &mut self,
        epoch: i32,
        open: bool,
        capturing: bool,
        has_cards: bool,
        launching: bool,
        target_focus: f32,
        dismissing: bool,
        bump_seq: i32,
        enable_motion: bool,
        now: std::time::Instant,
    ) -> SwitcherStep {
        if !open && !has_cards {
            self.reset();
            return SwitcherStep {
                open_p: 0.0,
                launch_p: 0.0,
                scroll_pos: 0.0,
                dismiss_p: 0.0,
                home_bump: 0.0,
                animating: false,
                redraw: false,
                closed: false,
                launch_ready: false,
                dismiss_done: false,
            };
        }

        // Guarantee a fresh state on every new open session even when Android
        // stopped the window mid-launch and AfterRendering never ran while closed.
        if epoch != self.epoch {
            self.reset();
            self.epoch = epoch;
            self.scroll_pos = target_focus;
            self.scroll_vel = 0.0;
            self.scroll_initialized = true;
            self.bump_seq = bump_seq;
        }

        // Wait cleanly while Frame 0 captures the live Home Screen backbuffer.
        if capturing {
            self.scroll_pos = target_focus;
            self.scroll_vel = 0.0;
            self.scroll_initialized = true;
            self.last_frame = None;
            return SwitcherStep {
                open_p: 0.0,
                launch_p: 0.0,
                scroll_pos: target_focus,
                dismiss_p: 0.0,
                home_bump: 0.0,
                animating: true,
                redraw: true,
                closed: false,
                launch_ready: false,
                dismiss_done: false,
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

        let mut closed = false;
        let mut launch_ready = false;
        let mut dismiss_done = false;

        // Initialize scroll immediately on open so the active card starts centered.
        if !self.scroll_initialized {
            self.scroll_pos = target_focus;
            self.scroll_vel = 0.0;
            self.scroll_initialized = true;
        }

        // Phase transitions for enter / close / launch.
        match self.phase {
            SwitcherPhase::Closed => {
                if open {
                    if !enable_motion {
                        self.phase = SwitcherPhase::Open;
                        self.open_p = 1.0;
                    } else {
                        // Paint 1 warmup frame at open_p = 0 to prime layers before moving.
                        self.phase = SwitcherPhase::Warmup;
                        self.open_p = 0.0;
                    }
                    self.launch_p = 0.0;
                    self.launch_elapsed = 0.0;
                    self.launch_signaled = false;
                }
            }
            SwitcherPhase::Warmup => {
                if !open {
                    self.reset();
                    closed = true;
                } else {
                    self.phase = SwitcherPhase::Opening;
                    self.open_start = 0.0;
                    self.open_elapsed = 1.0 / 60.0;
                    self.open_duration = 0.26;
                    let t = (self.open_elapsed / self.open_duration).clamp(0.0, 1.0);
                    self.open_p = cubic_bezier(0.20, 0.88, 0.28, 1.0, t);
                }
            }
            SwitcherPhase::Opening => {
                if launching {
                    self.open_p = 1.0;
                    self.launch_elapsed = 0.0;
                    self.launch_signaled = false;
                    if enable_motion {
                        self.phase = SwitcherPhase::LaunchingWarmup;
                        self.launch_p = 0.0;
                    } else {
                        self.phase = SwitcherPhase::Launching;
                        self.launch_p = 1.0;
                        self.launch_signaled = true;
                        launch_ready = true;
                    }
                } else if !open {
                    self.phase = SwitcherPhase::Closing;
                    self.open_start = self.open_p;
                    self.open_elapsed = 0.0;
                    self.open_duration = 0.22 * self.open_start.max(0.25);
                } else {
                    self.open_elapsed = (self.open_elapsed + dt).min(self.open_duration);
                    let t = (self.open_elapsed / self.open_duration).clamp(0.0, 1.0);
                    self.open_p = self.open_start
                        + (1.0 - self.open_start) * cubic_bezier(0.20, 0.88, 0.28, 1.0, t);
                    if self.open_elapsed >= self.open_duration {
                        self.open_p = 1.0;
                        self.phase = SwitcherPhase::Open;
                    }
                }
            }
            SwitcherPhase::Open => {
                if launching {
                    self.launch_elapsed = 0.0;
                    self.launch_signaled = false;
                    if enable_motion {
                        self.phase = SwitcherPhase::LaunchingWarmup;
                        self.launch_p = 0.0;
                    } else {
                        self.phase = SwitcherPhase::Launching;
                        self.launch_p = 1.0;
                        self.launch_signaled = true;
                        launch_ready = true;
                    }
                } else if !open {
                    if !enable_motion {
                        self.reset();
                        closed = true;
                    } else {
                        self.phase = SwitcherPhase::Closing;
                        self.open_start = self.open_p;
                        self.open_elapsed = 1.0 / 60.0;
                        self.open_duration = 0.22;
                        let t = (self.open_elapsed / self.open_duration).clamp(0.0, 1.0);
                        self.open_p =
                            self.open_start * (1.0 - cubic_bezier(0.22, 0.72, 0.30, 1.0, t));
                    }
                }
            }
            SwitcherPhase::Closing => {
                if open {
                    self.phase = SwitcherPhase::Opening;
                    self.open_start = self.open_p;
                    self.open_elapsed = 0.0;
                    self.open_duration = 0.26 * (1.0 - self.open_start).max(0.25);
                } else {
                    self.open_elapsed = (self.open_elapsed + dt).min(self.open_duration);
                    let t = (self.open_elapsed / self.open_duration).clamp(0.0, 1.0);
                    self.open_p = self.open_start * (1.0 - cubic_bezier(0.22, 0.72, 0.30, 1.0, t));
                    if self.open_elapsed >= self.open_duration || self.open_p <= 0.001 {
                        self.reset();
                        closed = true;
                    }
                }
            }
            SwitcherPhase::LaunchingWarmup => {
                if !launching {
                    self.launch_p = 0.0;
                    self.launch_elapsed = 0.0;
                    self.launch_signaled = false;
                    self.phase = if open {
                        SwitcherPhase::Open
                    } else {
                        SwitcherPhase::Closing
                    };
                } else {
                    const LAUNCH_DUR: f32 = 0.28;
                    self.phase = SwitcherPhase::Launching;
                    self.launch_elapsed = 1.0 / 60.0;
                    let t = (self.launch_elapsed / LAUNCH_DUR).clamp(0.0, 1.0);
                    self.launch_p = cubic_bezier(0.20, 0.82, 0.26, 1.0, t);
                }
            }
            SwitcherPhase::Launching => {
                if !launching {
                    self.launch_p = 0.0;
                    self.launch_elapsed = 0.0;
                    self.launch_signaled = false;
                    self.phase = if open {
                        SwitcherPhase::Open
                    } else {
                        SwitcherPhase::Closing
                    };
                } else if self.launch_p < 1.0 {
                    const LAUNCH_DUR: f32 = 0.28;
                    self.launch_elapsed = (self.launch_elapsed + dt).min(LAUNCH_DUR);
                    let t = (self.launch_elapsed / LAUNCH_DUR).clamp(0.0, 1.0);
                    self.launch_p = cubic_bezier(0.20, 0.82, 0.26, 1.0, t);
                    if self.launch_elapsed >= LAUNCH_DUR {
                        self.launch_p = 1.0;
                    }
                    if !self.launch_signaled && self.launch_p >= 0.97 {
                        self.launch_signaled = true;
                        launch_ready = true;
                    }
                }
            }
        }

        // Exact analytical critically-damped physical spring (zeta = 1.0, omega = 18 rad/s):
        // gentle takeoff, natural momentum across rapid multi-taps, magnetic zero-overshoot settle.
        let x = self.scroll_pos - target_focus;
        let scrolling = if !enable_motion || (x.abs() < 0.0018 && self.scroll_vel.abs() < 0.01) {
            self.scroll_pos = target_focus;
            self.scroll_vel = 0.0;
            false
        } else {
            const OMEGA: f32 = 18.0;
            let exp = (-OMEGA * dt).exp();
            let c2 = self.scroll_vel + OMEGA * x;
            let next_x = (x + c2 * dt) * exp;
            let next_v = (self.scroll_vel - OMEGA * c2 * dt) * exp;
            self.scroll_pos = target_focus + next_x;
            self.scroll_vel = next_v;
            if next_x.abs() < 0.0018 && next_v.abs() < 0.01 {
                self.scroll_pos = target_focus;
                self.scroll_vel = 0.0;
                false
            } else {
                true
            }
        };

        // Simultaneous dismiss fly-up animation.
        if dismissing {
            if !self.dismiss_active {
                self.dismiss_active = true;
                self.dismiss_elapsed = 0.0;
                self.dismiss_p = if enable_motion { 0.0 } else { 1.0 };
            }
            if !enable_motion {
                self.dismiss_p = 1.0;
                self.dismiss_active = false;
                dismiss_done = true;
            } else {
                const DISMISS_DUR: f32 = 0.26;
                self.dismiss_elapsed = (self.dismiss_elapsed + dt).min(DISMISS_DUR);
                let t = (self.dismiss_elapsed / DISMISS_DUR).clamp(0.0, 1.0);
                self.dismiss_p = cubic_bezier(0.20, 0.85, 0.30, 1.0, t);
                if self.dismiss_elapsed >= DISMISS_DUR {
                    self.dismiss_p = 1.0;
                    self.dismiss_active = false;
                    dismiss_done = true;
                }
            }
        } else {
            self.dismiss_active = false;
            self.dismiss_p = 0.0;
            self.dismiss_elapsed = 0.0;
        }

        // Gentle vertical spring pulse on non-dismissible Home card.
        if bump_seq != self.bump_seq {
            self.bump_seq = bump_seq;
            if enable_motion {
                self.bump_active = true;
                self.bump_elapsed = 0.0;
            }
        }
        let home_bump = if self.bump_active {
            const BUMP_DUR: f32 = 0.22;
            self.bump_elapsed += dt;
            if self.bump_elapsed >= BUMP_DUR {
                self.bump_active = false;
                self.bump_elapsed = 0.0;
                0.0
            } else {
                (std::f32::consts::PI * (self.bump_elapsed / BUMP_DUR)).sin()
            }
        } else {
            0.0
        };

        let phase_moving = matches!(
            self.phase,
            SwitcherPhase::Warmup
                | SwitcherPhase::Opening
                | SwitcherPhase::Closing
                | SwitcherPhase::LaunchingWarmup
        ) || (self.phase == SwitcherPhase::Launching && self.launch_p < 1.0);
        let animating = phase_moving || scrolling || self.dismiss_active || self.bump_active;
        if !animating {
            self.last_frame = None;
        }
        SwitcherStep {
            open_p: self.open_p,
            launch_p: self.launch_p,
            scroll_pos: self.scroll_pos,
            dismiss_p: self.dismiss_p,
            home_bump,
            animating,
            redraw: animating,
            closed,
            launch_ready,
            dismiss_done,
        }
    }

    fn reset(&mut self) {
        self.phase = SwitcherPhase::Closed;
        self.open_p = 0.0;
        self.open_start = 0.0;
        self.open_elapsed = 0.0;
        self.launch_p = 0.0;
        self.launch_elapsed = 0.0;
        self.launch_signaled = false;
        self.scroll_vel = 0.0;
        self.scroll_initialized = false;
        self.dismiss_active = false;
        self.dismiss_p = 0.0;
        self.dismiss_elapsed = 0.0;
        self.bump_active = false;
        self.bump_elapsed = 0.0;
        self.last_frame = None;
    }
}

/// Frame-paced open/close transition for the Control Center panel.
///
/// Holds a single warmup frame at 0.004 (on open) or 0.996 (on close) so GPU
/// lens shaders and the cached `Controls` layer populate cleanly before motion
/// begins, preventing wall-clock skips on GLES 2 devices.
#[derive(Default)]
pub struct PanelTransition {
    target_open: bool,
    start_progress: f32,
    progress: f32,
    elapsed: f32,
    duration: f32,
    last_frame: Option<std::time::Instant>,
}

pub struct PanelStep {
    pub progress: Option<f32>,
    pub redraw: bool,
}

impl PanelTransition {
    pub fn step(
        &mut self,
        open: bool,
        instant_close: bool,
        enable_motion: bool,
        now: std::time::Instant,
    ) -> PanelStep {
        if !open && instant_close {
            let changed = self.progress != 0.0 || self.target_open;
            *self = Self::default();
            return PanelStep {
                progress: changed.then_some(0.0),
                redraw: false,
            };
        }
        let target = if open { 1.0 } else { 0.0 };
        if open != self.target_open {
            self.target_open = open;
            if !enable_motion {
                self.progress = target;
                self.elapsed = 0.0;
                self.last_frame = None;
                return PanelStep {
                    progress: Some(target),
                    redraw: false,
                };
            }
            self.start_progress = self.progress;
            let base = if open { 0.30 } else { 0.26 };
            self.duration = base * (target - self.progress).abs().max(0.25);
            self.elapsed = 0.0;
            self.last_frame = None;
            if (open && self.progress <= 0.004) || (!open && self.progress >= 0.996) {
                // Frame 1 just painted with `opened` already at 0.004 (or 0.996),
                // priming `Controls` and GPU lenses. Start moving immediately on Frame 2.
                self.progress = if open { 0.004 } else { 0.996 };
                self.start_progress = self.progress;
                self.last_frame = Some(now);
                return PanelStep {
                    progress: Some(self.progress),
                    redraw: true,
                };
            }
            self.last_frame = Some(now);
        } else if (self.progress - target).abs() <= 1e-5 {
            self.last_frame = None;
            return PanelStep {
                progress: None,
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
        let ease = cubic_bezier(0.22, 0.61, 0.36, 1.0, t);
        self.progress = if t >= 1.0 {
            target
        } else {
            self.start_progress + (target - self.start_progress) * ease
        };
        let done = t >= 1.0;
        if done {
            self.last_frame = None;
        }
        PanelStep {
            progress: Some(self.progress),
            redraw: !done,
        }
    }
}

/// Frame-paced subpage slide transition for Settings (`Preferences`).
#[derive(Default)]
pub struct PageTransition {
    seq: i32,
    active: bool,
    elapsed: f32,
    last_frame: Option<std::time::Instant>,
}

pub struct PageStep {
    pub progress: Option<f32>,
    pub redraw: bool,
}

impl PageTransition {
    pub fn step(
        &mut self,
        seq: i32,
        has_outgoing: bool,
        enable_motion: bool,
        now: std::time::Instant,
    ) -> PageStep {
        if !has_outgoing {
            self.seq = seq;
            self.active = false;
            self.elapsed = 0.0;
            self.last_frame = None;
            return PageStep {
                progress: None,
                redraw: false,
            };
        }
        if seq != self.seq {
            self.seq = seq;
            if !enable_motion {
                self.active = false;
                self.elapsed = 0.0;
                self.last_frame = None;
                return PageStep {
                    progress: Some(1.0),
                    redraw: false,
                };
            }
            // Frame 1 just finished laying out and rasterizing the new page's text;
            // begin advancing smoothly on Frame 2 without wall-clock skips.
            self.active = true;
            self.elapsed = 0.0;
            self.last_frame = Some(now);
            return PageStep {
                progress: Some(0.001),
                redraw: true,
            };
        }
        if !self.active {
            return PageStep {
                progress: None,
                redraw: false,
            };
        }
        const PAGE_DUR: f32 = 0.26;
        let dt = self
            .last_frame
            .replace(now)
            .map_or(1.0 / 60.0, |prev| {
                now.saturating_duration_since(prev)
                    .as_secs_f32()
                    .clamp(0.008, 0.034)
            });
        self.elapsed = (self.elapsed + dt).min(PAGE_DUR);
        let p = (self.elapsed / PAGE_DUR).clamp(0.0, 1.0);
        if p >= 1.0 {
            self.active = false;
            self.last_frame = None;
        }
        PageStep {
            progress: Some(p),
            redraw: p < 1.0,
        }
    }
}

/// Frame-paced home entrance animation (`entrance: 0 -> 1`).
///
/// Advances strictly in `AfterRendering` with bounded `dt` so cold shader
/// compiles, display wake-from-sleep hiccups, or wallpaper uploads never cause
/// wall-clock jumps in the rising Dock and zooming backdrop.
#[derive(Default)]
pub struct EntranceTransition {
    active: bool,
    elapsed: f32,
    progress: f32,
    last_frame: Option<std::time::Instant>,
}

pub struct EntranceStep {
    pub progress: Option<f32>,
    pub redraw: bool,
}

impl EntranceTransition {
    pub fn step(
        &mut self,
        starting: bool,
        enable_motion: bool,
        now: std::time::Instant,
    ) -> EntranceStep {
        if starting {
            let changed = self.active || self.progress != 0.0;
            self.active = false;
            self.elapsed = 0.0;
            self.progress = 0.0;
            self.last_frame = None;
            return EntranceStep {
                progress: changed.then_some(0.0),
                redraw: false,
            };
        }
        if !enable_motion {
            let changed = self.progress < 1.0 || self.active;
            self.active = false;
            self.elapsed = 0.72;
            self.progress = 1.0;
            self.last_frame = None;
            return EntranceStep {
                progress: changed.then_some(1.0),
                redraw: false,
            };
        }
        const ENTRANCE_DUR: f32 = 0.72;
        if !self.active {
            if self.progress >= 1.0 {
                return EntranceStep {
                    progress: None,
                    redraw: false,
                };
            }
            // Frame 0 just painted at entrance == 0.0 with textures/Optics warm;
            // start motion cleanly on Frame 1 with one nominal 60 Hz step.
            self.active = true;
            self.elapsed = 1.0 / 60.0;
            self.last_frame = Some(now);
            let t = (self.elapsed / ENTRANCE_DUR).clamp(0.0, 1.0);
            self.progress = cubic_bezier(0.24, 0.38, 0.23, 1.0, t);
            return EntranceStep {
                progress: Some(self.progress),
                redraw: true,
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
        self.elapsed = (self.elapsed + dt).min(ENTRANCE_DUR);
        let t = (self.elapsed / ENTRANCE_DUR).clamp(0.0, 1.0);
        let done = t >= 1.0;
        self.progress = if done {
            1.0
        } else {
            cubic_bezier(0.24, 0.38, 0.23, 1.0, t)
        };
        if done {
            self.active = false;
            self.last_frame = None;
        }
        EntranceStep {
            progress: Some(self.progress),
            redraw: true,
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
            let s = tr.step(Mode::CloseMenu, true, true, true, t);
            assert_eq!(s.preparing, Some(false));
            assert!(s.redraw);
            loop {
                t += Duration::from_micros(16_683);
                let s = tr.step(Mode::CloseMenu, true, true, true, t);
                frames += 1;
                if let Some(p) = s.progress
                    && p <= 0.0
                {
                    break;
                }
            }
            tr.step(Mode::Idle, false, true, true, t);
            counts.push(frames);
        }
        assert_eq!(counts[0], counts[1]);
        assert_eq!(counts[1], counts[2]);
        assert!(counts[0] >= 18 && counts[0] <= 21, "got {counts:?}");
    }

    #[test]
    fn close_app_holds_until_revealed_then_collapses_smoothly() {
        let mut tr = Transition::default();
        let mut t = Instant::now();
        // Frame 1 before window reveal: hold at p=1.0 without wasting redraws.
        let s0 = tr.step(Mode::CloseApp, true, true, false, t);
        assert_eq!(s0.preparing, Some(true));
        assert_eq!(s0.progress, None);
        assert!(!s0.redraw);

        // Even after a 250ms wait, still holding cleanly without advancing elapsed.
        t += Duration::from_millis(250);
        let s1 = tr.step(Mode::CloseApp, true, true, false, t);
        assert_eq!(s1.progress, None);
        assert!(!s1.redraw);

        // Reveal arrives: immediately starts collapsing on the very first step.
        t += Duration::from_millis(20);
        let s2 = tr.step(Mode::CloseApp, true, true, true, t);
        assert_eq!(s2.preparing, Some(false));
        assert!(s2.redraw);
        let mut prev = s2.progress.unwrap();
        assert!(prev < 1.0 && prev > 0.70, "expected crisp initial detach, got {prev}");

        let mut frames = 1;
        loop {
            t += Duration::from_micros(16_683);
            let s = tr.step(Mode::CloseApp, true, true, true, t);
            frames += 1;
            let p = s.progress.unwrap();
            assert!(p <= prev);
            prev = p;
            if p <= 0.0 {
                break;
            }
        }
        assert_eq!(prev, 0.0);
        assert!(frames >= 20 && frames <= 24, "got {frames}");
    }

    #[test]
    fn frame_hiccup_does_not_skip_easing_curve() {
        let mut tr = Transition::default();
        let mut t = Instant::now();
        tr.step(Mode::OpenApp, true, true, true, t);
        // Simulate a 200ms stall (e.g. Binder IPC or cache upload)
        t += Duration::from_millis(200);
        let s = tr.step(Mode::OpenApp, true, true, true, t);
        let p = s.progress.unwrap();
        // Bounded dt (34ms / 400ms = 0.085) keeps spring takeoff smooth without skipping the curve.
        assert!(p > 0.12 && p < 0.32, "expected spring takeoff, got {p}");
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

    #[test]
    fn wall_transition_decouples_fast_crossfade_from_directional_slide() {
        let mut wt = WallTransition::default();
        let mut now = Instant::now();
        // Moving left in Dock (dir = -1): incoming starts shifted left (-0.058) and slides left-to-right toward 0.
        wt.start(WallMode::TexToTex, -1, 0.2, true);
        assert!(wt.is_active());
        let first = wt.sample(now);
        assert!(first.active);
        assert_eq!(first.alpha, 0.0);
        assert!((first.offset + WALL_SLIDE_AMPLITUDE).abs() < 1e-5);
        assert_eq!(first.prev_offset, 0.0);
        assert_eq!(first.prev_wall_dim, 0.2);

        // Advance to 233 ms (14 frames @ 60 fps): crossfade completes while ~30% of slide remains.
        let tick = Duration::from_secs_f32(1.0 / 60.0);
        let mut prev_alpha = first.alpha;
        let mut prev_offset = first.offset;
        for _ in 0..14 {
            now += tick;
            let s = wt.sample(now);
            assert!(s.alpha >= prev_alpha);
            assert!(s.offset >= prev_offset && s.offset <= 0.0);
            prev_alpha = s.alpha;
            prev_offset = s.offset;
        }
        assert_eq!(prev_alpha, 1.0);
        // At ~233 ms, remaining offset should be around -0.016 (~28% of -0.058).
        assert!(
            (-0.022..-0.012).contains(&prev_offset),
            "expected ~28% slide remaining at 233ms, got {prev_offset}"
        );

        // Continue to completion (~680 ms total): settles cleanly to 0.0 and stops redrawing.
        let mut settled = false;
        for _ in 0..35 {
            now += tick;
            let s = wt.sample(now);
            assert!(s.offset >= prev_offset && s.offset <= 0.0);
            prev_offset = s.offset;
            if !s.active {
                assert_eq!(s.offset, 0.0);
                assert_eq!(s.alpha, 1.0);
                assert_eq!(s.finished, Some(WallMode::TexToTex));
                settled = true;
                break;
            }
        }
        assert!(settled);
        assert!(!wt.is_active());
    }

    #[test]
    fn wall_transition_right_direction_and_in_place_modes() {
        let mut wt = WallTransition::default();
        let mut now = Instant::now();
        // Moving right in Dock (dir = +1): incoming starts shifted right (+0.058) and slides right-to-left.
        wt.start(WallMode::GradToTex, 1, 0.0, true);
        let s0 = wt.sample(now);
        assert!((s0.offset - WALL_SLIDE_AMPLITUDE).abs() < 1e-5);
        now += Duration::from_millis(100);
        // Bounded dt clamps 100ms hiccup to 34ms so the curve is never skipped.
        let s1 = wt.sample(now);
        assert!(s1.offset > 0.045 && s1.offset < WALL_SLIDE_AMPLITUDE);
        assert!(s1.alpha > 0.0 && s1.alpha < 0.25);

        // Interrupt mid-slide with a second right move: outgoing freezes at s1.offset without snapping.
        wt.start(WallMode::TexToTex, 1, 0.0, true);
        let s2 = wt.sample(now);
        assert!((s2.prev_offset - s1.offset).abs() < 1e-5);
        assert!((s2.offset - WALL_SLIDE_AMPLITUDE).abs() < 1e-5);

        // In-place change (dir = 0) finishes in ~230 ms with zero offset.
        wt.start(WallMode::TexToTex, 0, 0.0, true);
        let mut frames = 0;
        loop {
            now += Duration::from_secs_f32(1.0 / 60.0);
            let s = wt.sample(now);
            assert_eq!(s.offset, 0.0);
            frames += 1;
            if !s.active {
                break;
            }
        }
        assert!((14..=16).contains(&frames), "expected ~14 frames, got {frames}");

        // TexToGrad fades out stationary even if a non-zero direction is passed.
        wt.start(WallMode::TexToGrad, -1, 0.35, true);
        assert_eq!(wt.mode(), Some(WallMode::TexToGrad));
        assert_eq!(wt.prev_wall_dim(), 0.35);
        let g0 = wt.sample(now);
        assert_eq!(g0.offset, 0.0);
        assert_eq!(g0.alpha, 1.0);
        assert_eq!(g0.prev_wall_dim, 0.35);

        // Disabled motion snaps immediately without activating.
        wt.start(WallMode::TexToTex, -1, 0.0, false);
        assert!(!wt.is_active());
    }

    #[test]
    fn switcher_transition_paces_enter_scroll_launch_and_close() {
        let mut st = SwitcherTransition::default();
        let mut now = Instant::now();
        let tick = Duration::from_secs_f32(1.0 / 60.0);

        // Capture frame holds cleanly at open_p = 0 while waiting for GPU Home blit.
        let cap = st.step(1, true, true, true, false, 3.0, false, 0, true, now);
        assert_eq!(cap.open_p, 0.0);
        assert_eq!(cap.scroll_pos, 3.0);
        assert!(cap.redraw);

        // Warmup frame stays at open_p = 0 so layers upload before motion starts.
        now += tick;
        let s0 = st.step(1, true, false, true, false, 3.0, false, 0, true, now);
        assert_eq!(s0.open_p, 0.0);
        assert_eq!(s0.scroll_pos, 3.0);
        assert!(s0.animating);

        // Enter animation completes smoothly in ~16 frames.
        let mut prev = 0.0;
        for _ in 0..20 {
            now += tick;
            let s = st.step(1, true, false, true, false, 3.0, false, 0, true, now);
            assert!(s.open_p >= prev && s.open_p <= 1.0);
            prev = s.open_p;
        }
        assert_eq!(prev, 1.0);

        // Critically-damped spring takes off gently (<10% on frame 1) and settles with zero overshoot.
        now += tick;
        let sc = st.step(1, true, false, true, false, 2.0, false, 0, true, now);
        assert!(
            sc.scroll_pos < 2.98 && sc.scroll_pos > 2.90,
            "expected gentle physical spring takeoff, got {}",
            sc.scroll_pos
        );
        assert!(sc.animating);
        let mut prev_pos = sc.scroll_pos;
        for _ in 0..45 {
            now += tick;
            let s = st.step(1, true, false, true, false, 2.0, false, 0, true, now);
            assert!(
                s.scroll_pos <= prev_pos + 1e-5 && s.scroll_pos >= 2.0,
                "spring overshot or reversed: {}",
                s.scroll_pos
            );
            prev_pos = s.scroll_pos;
        }
        let settled = st.step(1, true, false, true, false, 2.0, false, 0, true, now + tick);
        assert_eq!(settled.scroll_pos, 2.0);
        assert!(!settled.animating);

        // Launch paints 1 warmup frame at launch_p = 0, then signals launch_ready once at >= 0.97.
        now += tick;
        let lw = st.step(1, true, false, true, true, 2.0, false, 0, true, now);
        assert_eq!(lw.launch_p, 0.0);
        assert!(!lw.launch_ready);
        let mut ready_count = 0;
        for _ in 0..25 {
            now += tick;
            let s = st.step(1, true, false, true, true, 2.0, false, 0, true, now);
            if s.launch_ready {
                ready_count += 1;
                assert!(s.launch_p >= 0.97, "expected launch_p >= 0.97, got {}", s.launch_p);
            }
        }
        assert_eq!(ready_count, 1);

        // Closing reverses cleanly and reports closed once at 0.
        let mut st2 = SwitcherTransition::default();
        let t2 = Instant::now();
        st2.step(2, true, false, true, false, 1.0, false, 0, false, t2);
        // Exercise dismiss and home bump transitions as well.
        let d0 = st2.step(2, true, false, true, false, 1.0, true, 1, true, t2 + tick);
        assert!(d0.redraw && d0.home_bump > 0.0);
        let mut dismiss_seen = false;
        for i in 2..25 {
            let s = st2.step(2, true, false, true, false, 1.0, true, 1, true, t2 + tick * i);
            if s.dismiss_done {
                assert_eq!(s.dismiss_p, 1.0);
                dismiss_seen = true;
                break;
            }
        }
        assert!(dismiss_seen);
        let mut closed_seen = false;
        for i in 25..50 {
            let s = st2.step(2, false, false, true, false, 1.0, false, 1, true, t2 + tick * i);
            if s.closed {
                closed_seen = true;
                assert_eq!(s.open_p, 0.0);
                break;
            }
        }
        assert!(closed_seen);
    }

    #[test]
    fn switcher_reopen_after_stop_mid_launch_resets_to_newest_with_enter_curve() {
        let mut st = SwitcherTransition::default();
        let mut now = Instant::now();
        let tick = Duration::from_secs_f32(1.0 / 60.0);

        // Open epoch 1 at focus 4, scroll to oldest card 0, and enter Launching.
        st.step(1, true, false, true, false, 4.0, false, 0, false, now);
        st.step(1, true, false, true, false, 0.0, false, 0, false, now + tick);
        let launching = st.step(1, true, false, true, true, 0.0, false, 0, true, now + tick * 2);
        assert_eq!(launching.scroll_pos, 0.0);

        // Simulate Android MainEvent::Stop closing switcher without an AfterRendering closed step,
        // then reopening at epoch 2 with newest card 4 focused.
        now += Duration::from_secs(3);
        let reopened = st.step(2, true, false, true, false, 4.0, false, 0, true, now);
        assert_eq!(reopened.scroll_pos, 4.0, "must start on newest card without whipping from 0");
        assert_eq!(reopened.open_p, 0.0, "must start enter animation from warmup frame");
        assert_eq!(reopened.launch_p, 0.0);
        assert!(reopened.animating);

        let frame1 = st.step(2, true, false, true, false, 4.0, false, 0, true, now + tick);
        assert_eq!(frame1.scroll_pos, 4.0);
        assert!(frame1.open_p > 0.0 && frame1.open_p < 0.35);
    }

    #[test]
    fn fade_open_and_close_menu_are_frame_paced() {
        let mut tr = Transition::default();
        let mut now = Instant::now();
        let tick = Duration::from_secs_f32(1.0 / 60.0);

        // Unprimed FadeOpenMenu emits 1 warmup frame before advancing.
        let s0 = tr.step(Mode::FadeOpenMenu, true, false, true, now);
        assert_eq!(s0.preparing, Some(true));
        assert_eq!(s0.progress, None);
        now += tick;
        let s1 = tr.step(Mode::FadeOpenMenu, true, false, true, now);
        assert_eq!(s1.preparing, Some(false));
        assert!(s1.redraw);

        let mut prev = 0.0;
        let mut frames = 0;
        loop {
            now += tick;
            let s = tr.step(Mode::FadeOpenMenu, true, false, true, now);
            let p = s.progress.unwrap();
            assert!(p >= prev && p <= 1.0);
            prev = p;
            frames += 1;
            if p >= 1.0 {
                break;
            }
        }
        assert!((10..=13).contains(&frames), "got {frames}");

        tr.step(Mode::Idle, false, true, true, now);
        let c0 = tr.step(Mode::FadeCloseMenu, true, true, true, now);
        assert_eq!(c0.preparing, Some(false));
        let mut prev_c = 1.0;
        let mut cframes = 0;
        loop {
            now += tick;
            let s = tr.step(Mode::FadeCloseMenu, true, true, true, now);
            let p = s.progress.unwrap();
            assert!(p <= prev_c && p >= 0.0);
            prev_c = p;
            cframes += 1;
            if p <= 0.0 {
                break;
            }
        }
        assert!((9..=12).contains(&cframes), "got {cframes}");
    }

    #[test]
    fn panel_transition_paces_open_reverse_and_instant_close() {
        let mut pt = PanelTransition::default();
        let mut now = Instant::now();
        let tick = Duration::from_secs_f32(1.0 / 60.0);

        // Idle closed emits no redraw.
        assert!(!pt.step(false, false, true, now).redraw);

        // Opening starts with a warmup frame at 0.004, then advances monotonically to 1.0.
        let s0 = pt.step(true, false, true, now);
        assert_eq!(s0.progress, Some(0.004));
        assert!(s0.redraw);
        let mut prev = 0.004;
        let mut frames = 0;
        loop {
            now += tick;
            let s = pt.step(true, false, true, now);
            let p = s.progress.unwrap();
            assert!(p >= prev && p <= 1.0);
            prev = p;
            frames += 1;
            if !s.redraw {
                break;
            }
        }
        assert_eq!(prev, 1.0);
        assert!((17..=20).contains(&frames), "open frames={frames}");

        // Closing begins with warmup at 0.996 and reverses cleanly mid-flight.
        now += tick;
        let c0 = pt.step(false, false, true, now);
        assert_eq!(c0.progress, Some(0.996));
        for _ in 0..4 {
            now += tick;
            pt.step(false, false, true, now);
        }
        now += tick;
        let mid = pt.step(false, false, true, now).progress.unwrap();
        assert!(mid > 0.2 && mid < 0.85, "mid={mid}");

        // Mid-flight reopen increases smoothly from `mid`.
        now += tick;
        let rev = pt.step(true, false, true, now).progress.unwrap();
        assert!(rev > mid && rev < 1.0, "rev={rev} from mid={mid}");

        // Instant close snaps to 0.0 with no further redraw.
        let snap = pt.step(false, true, true, now);
        assert_eq!(snap.progress, Some(0.0));
        assert!(!snap.redraw);
    }

    #[test]
    fn page_transition_paces_subpage_slide_and_resets_when_settled() {
        let mut pgt = PageTransition::default();
        let mut now = Instant::now();
        let tick = Duration::from_secs_f32(1.0 / 60.0);

        // No outgoing page -> idle.
        assert!(!pgt.step(0, false, true, now).redraw);

        // New page sequence emits warmup at 0.001, then smoothly reaches 1.0.
        let s0 = pgt.step(1, true, true, now);
        assert_eq!(s0.progress, Some(0.001));
        assert!(s0.redraw);
        let mut prev = 0.001;
        let mut frames = 0;
        loop {
            now += tick;
            let s = pgt.step(1, true, true, now);
            let p = s.progress.unwrap();
            assert!(p >= prev && p <= 1.0);
            prev = p;
            frames += 1;
            if !s.redraw {
                break;
            }
        }
        assert_eq!(prev, 1.0);
        assert!((14..=17).contains(&frames), "page frames={frames}");

        // Motion disabled snaps immediately to 1.0.
        let snap = pgt.step(2, true, false, now);
        assert_eq!(snap.progress, Some(1.0));
        assert!(!snap.redraw);
    }

    #[test]
    fn entrance_transition_paces_startup_and_resets_on_reenter() {
        let mut et = EntranceTransition::default();
        let mut now = Instant::now();
        let tick = Duration::from_secs_f32(1.0 / 60.0);

        // Held at 0 while starting is true (zero wasted redraws).
        let hold = et.step(true, true, now);
        assert_eq!(hold.progress, None);
        assert!(!hold.redraw);

        // Once starting clears, advances monotonically over ~43 frames to 1.0.
        let mut prev = 0.0;
        let mut frames = 0;
        loop {
            let s = et.step(false, true, now);
            let p = s.progress.unwrap();
            assert!(p >= prev && p <= 1.0);
            prev = p;
            frames += 1;
            if p >= 1.0 {
                assert!(s.redraw, "final settled frame must paint once at 1.0");
                break;
            }
            now += tick;
        }
        assert!((41..=45).contains(&frames), "entrance frames={frames}");
        assert!(!et.step(false, true, now + tick).redraw);

        // Re-entering home (wake from sleep) resets cleanly back to 0.0.
        let reset = et.step(true, true, now + tick * 2);
        assert_eq!(reset.progress, Some(0.0));
        assert!(!reset.redraw);

        // Motion disabled snaps immediately to 1.0.
        let snap = et.step(false, false, now + tick * 3);
        assert_eq!(snap.progress, Some(1.0));
        assert!(!snap.redraw);
    }
}
