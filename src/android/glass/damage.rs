use super::{Launcher, Scene};
use slint::ComponentHandle;
use std::ffi::{CStr, c_char, c_void};
use std::time::{Duration, Instant};

type SetDamage = unsafe extern "C" fn(*mut c_void, *mut c_void, *const i32, i32) -> u32;

#[link(name = "EGL")]
unsafe extern "C" {
    // Only resolve eglSetDamageRegionKHR with this signature.
    #[link_name = "eglGetProcAddress"]
    fn get_damage_proc(name: *const c_char) -> Option<SetDamage>;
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
    Popover(Base, Bounds),
    Shelf(Base),
}

pub(super) struct FrameDamage {
    set_damage: SetDamage,
    background: std::rc::Rc<i_slint_renderer_skia::OpaqueBackground>,
    history: [Option<Layer>; 4],
    phase: (bool, bool, bool, bool, bool, bool),
    motion: Option<(i32, Bounds, Instant)>,
    resting_since: Option<Instant>,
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
        Some(Self {
            set_damage: unsafe { get_damage_proc(c"eglSetDamageRegionKHR".as_ptr())? },
            background: i_slint_renderer_skia::OpaqueBackground::register(ui.window()),
            history: [None; 4],
            phase: (false, false, false, false, false, false),
            motion: None,
            resting_since: None,
        })
    }

    pub fn begin_frame(&mut self, ui: &Launcher) {
        self.background
            .retain_layers(ui.get_active() && ui.get_menu_visible());
        let phase = (
            ui.get_settings_opaque(),
            ui.get_folder_opaque(),
            ui.get_launching() || ui.get_closing(),
            ui.get_opened() > 0.,
            ui.get_menu_cached(),
            ui.get_page_progress() < 1.,
        );
        if phase != self.phase {
            self.phase = phase;
            self.background.release_scratch();
        }
    }

    pub fn reset(&mut self) {
        self.background.retain_layers(false);
        self.history.fill(None);
        self.motion = None;
        self.resting_since = None;
    }

    pub fn update(&mut self, ui: &Launcher, scene: Scene, focus: f32) -> Option<[i32; 4]> {
        let key = (scene, focus, ui.get_grid_revision(), ui.get_enable_glass());
        let [w, h] = scene.size;
        let now = Instant::now();
        let grid = ui.get_grid_base_static()
            && scene.entrance == 1.
            && scene.frame == 0
            && scene.dimming == 1.;
        let panel = ui.get_panel_base_static()
            && scene.entrance == 1.
            && scene.frame == 0
            && scene.tint_art[3] == 1.
            && scene.dimming == 0.
            && scene.softness == 0.;
        let shelf = ui.get_shelf_base_static()
            && scene.entrance == 1.
            && scene.frame == 0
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
        } else if grid || panel {
            let since = self.resting_since.get_or_insert(now);
            if grid {
                let index = ui.get_focused_index();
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
                (now.duration_since(*since) >= Duration::from_millis(200))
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
            && (grid || shelf || matches!(layer, Some(Layer::Popover(..))) || ui.get_opened() > 0.)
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
