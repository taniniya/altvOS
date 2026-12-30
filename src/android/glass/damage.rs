use super::shared::{Scene, ScratchTracker, egl_get_proc_address};
use super::Launcher;
use slint::{ComponentHandle, Model};
use std::ffi::{CStr, c_char, c_void};
use std::time::{Duration, Instant};

type SetDamage = unsafe extern "C" fn(*mut c_void, *mut c_void, *const i32, i32) -> u32;

#[link(name = "EGL")]
unsafe extern "C" {
    fn eglGetCurrentDisplay() -> *mut c_void;
    fn eglGetCurrentSurface(which: i32) -> *mut c_void;
    fn eglQueryString(display: *mut c_void, name: i32) -> *const c_char;
    fn eglQuerySurface(
        display: *mut c_void,
        surface: *mut c_void,
        key: i32,
        value: *mut i32,
    ) -> u32;
}

const EGL_EXTENSIONS: i32 = 0x3055;
const EGL_DRAW: i32 = 0x3059;
const EGL_BUFFER_AGE_KHR: i32 = 0x313D;

type Base = (Scene, f32, i32, bool);
type DockBase = (Scene, i32, bool, bool, i32, bool, u64);

fn hash_str(s: &str) -> u64 {
    let mut h = 0xcbf29ce484222325u64;
    for b in s.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

// A back buffer may still contain tiles from an earlier focus transition.
// Track the extent of the entire burst, not just the current selected tile.
#[derive(Clone, Copy)]
struct Bounds([i32; 4]);

impl Bounds {
    fn union(self, other: Self) -> Self {
        let [l, t, r, b] = self.0;
        let [x, y, z, w] = other.0;
        Self([l.min(x), t.min(y), r.max(z), b.max(w)])
    }

    fn tile(index: i32, scene: Scene) -> Self {
        let [w, h] = scene.size;
        let scale = (w as f32 / 1920.).min(h as f32 / 1080.);
        let x = w as f32 * 0.5 + (index % 6) as f32 * 298. * scale - 745. * scale;
        let y = scene.top * h as f32 + (115 + index / 6 * 260) as f32 * scale;
        // Include the full 1.22x face, feathered shadow and title with padding.
        Self(
            [
                x - 235. * scale,
                y - 190. * scale,
                x + 235. * scale,
                y + 210. * scale,
            ]
            .map(|v| v.round() as i32),
        )
    }

    fn popover(ui: &Launcher, scene: Scene) -> Self {
        let [w, h] = scene.size.map(|v| v as f32);
        let x = ui.get_menu_box_x() * w;
        let y = ui.get_menu_box_y() * h;
        let width = ui.get_menu_box_w() * w;
        let height = ui.get_menu_box_h() * h;
        // AppMenu's 1.4 × 1.66 shadow extends 10 design pixels downward.
        // Include a texel of filtering on either side of the transformed edge.
        let offset = 10. * (w / 1920.).min(h / 1080.);
        let shadow = Self([
            (x - 0.20 * width).floor() as i32 - 2,
            (y - 0.33 * height).floor() as i32 - 2,
            (x + 1.20 * width).ceil() as i32 + 2,
            (y + 1.33 * height + offset).ceil() as i32 + 2,
        ]);
        shadow.union(Self::tile(ui.get_menu_anchor_slot(), scene))
    }
}

#[derive(Clone, Copy)]
enum Layer {
    Panel(Base),
    Grid(Base, Bounds),
    Dock(DockBase),
    Popover(Base, Bounds),
    Shelf(Base),
}

pub(super) struct FrameDamage {
    set_damage: SetDamage,
    background: std::rc::Rc<i_slint_renderer_skia::OpaqueBackground>,
    history: [Option<Layer>; 4],
    scratch: ScratchTracker,
    motion: Option<(i32, Bounds, Instant)>,
    resting_since: Option<Instant>,
    last_focus: Option<(i32, Instant)>,
}

impl FrameDamage {
    pub fn new(ui: &Launcher) -> Option<Self> {
        // glutin only checks EXT_buffer_age. Android Mali exposes the same
        // attribute via KHR_partial_update even without the EXT extension.
        unsafe {
            let extensions = eglQueryString(eglGetCurrentDisplay(), EGL_EXTENSIONS);
            if extensions.is_null()
                || !CStr::from_ptr(extensions)
                    .to_bytes()
                    .split(|c| *c == b' ')
                    .any(|e| e == b"EGL_KHR_partial_update")
            {
                return None;
            }
        }
        let set_damage = unsafe {
            let ptr = egl_get_proc_address(c"eglSetDamageRegionKHR".as_ptr());
            if ptr.is_null() {
                return None;
            }
            std::mem::transmute::<*const c_void, SetDamage>(ptr)
        };
        Some(Self {
            set_damage,
            background: i_slint_renderer_skia::OpaqueBackground::register(ui.window()),
            history: [None; 4],
            scratch: ScratchTracker::default(),
            motion: None,
            resting_since: None,
            last_focus: None,
        })
    }

    pub fn begin_frame(&mut self, ui: &Launcher) {
        self.background
            .retain_layers(ui.get_active() && ui.get_menu_visible());
        self.scratch.update(ui, &self.background);
    }

    pub fn reset(&mut self) {
        self.background.retain_layers(false);
        self.history.fill(None);
        self.motion = None;
        self.resting_since = None;
        self.last_focus = None;
    }

    pub fn update(&mut self, ui: &Launcher, scene: Scene, focus: f32) -> Option<[i32; 4]> {
        let now = Instant::now();
        let focused_index = ui.get_focused_index();
        if self.last_focus.is_none_or(|(prev, _)| prev != focused_index) {
            self.last_focus = Some((focused_index, now));
        }
        if ui.get_switcher_open() || ui.get_switcher_cards().row_count() > 0 {
            self.history.fill(None);
            self.motion = None;
            self.resting_since = None;
            return None;
        }
        let key = (scene, focus, ui.get_grid_revision(), ui.get_enable_glass());
        let [w, h] = scene.size;
        let grid = ui.get_grid_base_static()
            && scene.entrance == 1.
            && scene.frame == 0
            && scene.prev_mix[0] == 0.
            && scene.wall_offset == [0., 0.]
            && scene.dimming == 1.;
        let panel = ui.get_panel_base_static()
            && scene.entrance == 1.
            && scene.frame == 0
            && scene.prev_mix[0] == 0.
            && scene.wall_offset == [0., 0.]
            && scene.tint_art[3] == 1.
            && scene.dimming == 0.
            && scene.softness == 0.;
        let shelf = ui.get_shelf_base_static()
            && scene.entrance == 1.
            && scene.frame == 0
            && scene.prev_mix[0] == 0.
            && scene.wall_offset == [0., 0.]
            && scene.dimming == 0.
            && scene.softness == 0.;
        let dock = ui.get_dock_base_static()
            && scene.entrance == 1.
            && scene.frame == 0
            && scene.prev_mix[0] == 0.
            && scene.wall_offset == [0., 0.]
            && scene.dimming == 0.
            && scene.softness == 0.;
        let layer = if ui.get_menu_visible() {
            self.motion = None;
            let since = self.resting_since.get_or_insert(now);
            // A buffer used before the scrim settled must be painted in full.
            // Exclude the capture frame and any unfinished focus zoom as well.
            (ui.get_popover_base_static()
                && scene.entrance == 1.
                && scene.frame == 0
                && scene.dimming == 1.
                && now.duration_since(*since) >= Duration::from_millis(200))
            .then(|| Layer::Popover(key, Bounds::popover(ui, scene)))
        } else if shelf {
            self.resting_since = None;
            self.motion = None;
            Some(Layer::Shelf(key))
        } else if dock {
            self.resting_since = None;
            self.motion = None;
            let dock_key = (
                scene,
                ui.get_grid_revision(),
                ui.get_enable_glass(),
                ui.get_settled_gear(),
                ui.get_settled_hero(),
                ui.get_offer_listings(),
                hash_str(ui.get_clock().as_str()),
            );
            Some(Layer::Dock(dock_key))
        } else if grid || panel {
            let since = self.resting_since.get_or_insert(now);
            if grid {
                let index = focused_index;
                let tile = Bounds::tile(index, scene);
                let (bounds, started) = match self.motion {
                    Some((previous, dirty, start)) => {
                        let prev = if now.duration_since(start) < Duration::from_millis(220) {
                            dirty
                        } else {
                            Bounds::tile(previous, scene)
                        };
                        (
                            tile.union(prev),
                            if previous == index { start } else { now },
                        )
                    }
                    None => (tile, now),
                };
                self.motion = Some((index, bounds, started));
                // Once dock-lift (540 ms) or row-scroll (280 ms) settles, any prior 185 ms
                // focus zoom is already complete unless the user moved focus within the
                // last 195 ms; activate partial grid updates immediately without waiting
                // an extra 200 ms.
                let focus_settled = self
                    .last_focus
                    .is_some_and(|(_, t)| now.duration_since(t) >= Duration::from_millis(195));
                (focus_settled || now.duration_since(*since) >= Duration::from_millis(200))
                    .then_some(Layer::Grid(key, bounds))
            } else {
                self.motion = None;
                (now.duration_since(*since) >= Duration::from_millis(280))
                    .then_some(Layer::Panel(key))
            }
        } else {
            self.resting_since = None;
            self.motion = None;
            None
        };
        let mut age = 0;
        let queried = layer.is_some()
            && (grid || dock || shelf || matches!(layer, Some(Layer::Popover(..))) || ui.get_opened() > 0.)
            && unsafe {
                eglQuerySurface(
                    eglGetCurrentDisplay(),
                    eglGetCurrentSurface(EGL_DRAW),
                    EGL_BUFFER_AGE_KHR,
                    &mut age,
                ) != 0
            };
        let old = if queried && age > 0 {
            self.history.get(age as usize - 1).copied().flatten()
        } else {
            None
        };
        self.history.rotate_right(1);
        self.history[0] = layer;
        let [l, t, r, b] = match (layer?, old?) {
            (Layer::Panel(base), Layer::Panel(prev)) if base == prev => {
                let u = (w as f32 / 16.).min(h as f32 / 9.);
                [
                    w - (5.6 * u).ceil() as i32 - 2,
                    0,
                    w,
                    (6.4 * u).ceil() as i32 + 2,
                ]
            }
            (Layer::Grid(base, bounds), Layer::Grid(prev, old))
            | (Layer::Popover(base, bounds), Layer::Popover(prev, old))
                if base == prev =>
            {
                bounds.union(old).0
            }
            (Layer::Shelf(base), Layer::Shelf(prev)) if base == prev => {
                let u = (w as f32 / 16.).min(h as f32 / 9.);
                // Clock sits above the shelf clip and shares a few pixels with it.
                [0, 0, w, ((0.9 + 5.38) * u).ceil() as i32 + 4]
            }
            (Layer::Dock(base), Layer::Dock(prev)) if base == prev => {
                // Only the Dock glass, Dock shadow, zoomed Dock tiles and peeking row 1 move.
                let top = ((scene.top - scene.height * 0.30) * h as f32).floor() as i32 - 4;
                [0, top, w, h]
            }
            _ => return None,
        };
        let [l, t, r, b] = [l.max(0), t.max(0), r.min(w), b.min(h)];
        if r <= l || b <= t {
            return None;
        }
        // EGL uses a lower-left origin and Skia uses an upper-left origin.
        let rect = [l, h - b, r - l, b - t];
        unsafe {
            if (self.set_damage)(
                eglGetCurrentDisplay(),
                eglGetCurrentSurface(EGL_DRAW),
                rect.as_ptr(),
                1,
            ) == 0
            {
                return None;
            }
        }
        self.background.clip([l, t, r, b]);
        Some(rect)
    }
}
