use super::{Android, Launcher};
use crate::transition::{WallMode, WallSample};
use glow::{Context, HasContext};
use jni::objects::JValue;
use slint::{BorrowedOpenGLTextureBuilder, ComponentHandle, Image, Model};
use std::ffi::{c_char, c_void};
use std::sync::Arc;

#[link(name = "EGL")]
unsafe extern "C" {
    #[link_name = "eglGetProcAddress"]
    fn raw_egl_get_proc_address(name: *const c_char) -> *const c_void;
}

pub(super) unsafe fn egl_get_proc_address(name: *const c_char) -> *const c_void {
    unsafe { raw_egl_get_proc_address(name) }
}

// Shared dimensions and constants across ES 3 and ES 2 renderers.
pub(super) const EXTERNAL: u32 = 0x8D65;
pub(super) const EXTERNAL_BINDING: u32 = 0x8D67;

pub(super) const DOCK_W_ES3: i32 = 1536;
pub(super) const DOCK_W_ES2: i32 = 1088;
pub(super) const DOCK_H: i32 = 194;
pub(super) const HOME_SNAP_W: i32 = 960;
pub(super) const HOME_SNAP_H: i32 = 540;

pub(super) const POP_CARD_W: i32 = 512;
pub(super) const POP_CARD_H: i32 = 384;
pub(super) const POP_BLUR_ES3: [i32; 2] = [240, 135];
pub(super) const POP_BLUR_ES2: i32 = 128;
pub(super) const POP_COPY_ES2: i32 = 512;

pub(super) const PANEL_FIELD_ES3: [i32; 2] = [280, 320];
pub(super) const PANEL_FIELD_ES2: i32 = 256;
pub(super) const PANEL_BLUR_SIZE: i32 = 128;
pub(super) const PANEL_CONTROLS_ES3: [i32; 2] = [552, 696];
pub(super) const PANEL_CONTROLS_ES2: [i32; 2] = [460, 580];
pub(super) const PANEL_CROP_ES3: i32 = 120;
pub(super) const PANEL_CROP_ES2: i32 = 100;
pub(super) const CLOCK_SIZE: [i32; 2] = [256, 96];

// Match softLift in ui/glass.frag so program switches never shift color.
pub(super) const SOFT_LIFT: f32 = 0.70;
pub(super) const DUMMY_ART: [u8; 4] = [0, 0, 0, 255];
pub(super) const WALL_TAIL_QUANT_PX: f32 = 2.0;

/// Only the specular rim of the Dock depends on `glint`. When only focus moves
/// over a static Dock scene, preserve the interior in the retained FBO texture
/// and re-shade strictly the four perimeter bevel/corner strips (ES 2 & ES 3).
pub(super) fn draw_dock_rim(gl: &Context, w: i32, h: i32, aspect: f32) {
    const RADIUS: f32 = (184. * 0.24 + 23.) / 230.;
    const BEVEL: f32 = 0.19;
    let x = (w as f32 * RADIUS / aspect).ceil() as i32 + 1;
    let y = (h as f32 * BEVEL).ceil() as i32 + 1;
    unsafe {
        if x >= w / 2 || y >= h / 2 {
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
            return;
        }
        let mut old = [0; 4];
        gl.get_parameter_i32_slice(glow::SCISSOR_BOX, &mut old);
        let was_enabled = gl.is_enabled(glow::SCISSOR_TEST);
        gl.enable(glow::SCISSOR_TEST);
        for (left, top, width, height) in [
            (0, 0, w, y),
            (0, h - y, w, y),
            (0, y, x, h - 2 * y),
            (w - x, y, x, h - 2 * y),
        ] {
            gl.scissor(left, top, width, height);
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
        }
        if !was_enabled {
            gl.disable(glow::SCISSOR_TEST);
        }
        gl.scissor(old[0], old[1], old[2], old[3]);
    }
}

#[derive(Clone, PartialEq, Eq, Default)]
pub(super) enum BackdropMode {
    #[default]
    None,
    Wallpaper,
    Brand(String),
}

pub(super) fn desired_backdrop(ui: &Launcher) -> BackdropMode {
    if !ui.get_active() {
        return BackdropMode::None;
    }
    if ui.get_brand_active() {
        let pkg = ui.get_settled_brand_package().to_string();
        if !pkg.is_empty() {
            return BackdropMode::Brand(pkg);
        }
    }
    if ui.get_custom_wall() {
        BackdropMode::Wallpaper
    } else {
        BackdropMode::None
    }
}

/// True when an opaque fullscreen overlay completely covers the Home screen.
pub(super) fn is_home_occluded(ui: &Launcher) -> bool {
    ui.get_settings_opaque()
        || ui.get_folder_opaque()
        || ui.get_switcher_opaque()
        || (ui.get_setup_page() >= 0 && ui.get_setup_opacity() >= 1.0)
}

/// Releases Skia scratch surfaces strictly on exit from heavy cached overlays,
/// never on entry when a transition is about to allocate its own layer.
#[derive(Default)]
pub(super) struct ScratchTracker {
    active_heavy: bool,
}

impl ScratchTracker {
    pub(super) fn update(
        &mut self,
        ui: &Launcher,
        scratch: &i_slint_renderer_skia::OpaqueBackground,
    ) {
        let heavy = ui.get_menu_cached()
            || ui.get_folder_animating()
            || ui.get_switcher_opaque()
            || ui.get_menu_visible()
            || ((ui.get_launching() || ui.get_closing()) && ui.get_captured());
        if self.active_heavy && !heavy {
            scratch.release_scratch();
        }
        self.active_heavy = heavy;
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Scene {
    pub frame: u32,
    pub wall: i32,
    pub wall_dim: f32,
    pub prev_mix: [f32; 2],
    pub wall_offset: [f32; 2],
    pub light: bool,
    pub size: [i32; 2],
    pub tint_art: [f32; 4],
    pub lower: [f32; 3],
    pub entrance: f32,
    pub softness: f32,
    pub dimming: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

impl Scene {
    pub(super) fn dim_color(&self) -> [f32; 3] {
        if self.light {
            [212. / 255., 215. / 255., 224. / 255.]
        } else {
            [16. / 255., 14. / 255., 18. / 255.]
        }
    }

    pub(super) fn current(ui: &Launcher) -> Self {
        let size = ui.window().size();
        let tint = ui.get_tint();
        let lower = ui.get_lower_tint();
        Self {
            frame: 0,
            wall: 0,
            wall_dim: 0.,
            prev_mix: [0., 0.],
            wall_offset: [0., 0.],
            light: ui.get_light_theme(),
            size: [size.width as i32, size.height as i32],
            lower: [lower.red(), lower.green(), lower.blue()].map(|v| v as f32 / 255.),
            tint_art: [
                tint.red() as f32 / 255.,
                tint.green() as f32 / 255.,
                tint.blue() as f32 / 255.,
                0.,
            ],
            entrance: ui.get_entrance(),
            softness: 0.,
            dimming: ui.get_dimming(),
            top: ui.get_dock_top(),
            width: ui.get_dock_width(),
            height: ui.get_dock_height(),
        }
    }

    /// Quantizes strictly invisible tail micro-steps (post-crossfade slide tail and
    /// fully-softened dock-lift deceleration over 64×36 softArtwork) while keeping
    /// sharp wallpaper entrance, crossfade, and early lift pixel-locked at 60 FPS.
    pub(super) fn quantize_for_dock(self) -> Self {
        let mut out = self;
        if out.size[0] > 0 && out.prev_mix[0] == 0. && out.wall_offset[0] != 0. {
            let step = WALL_TAIL_QUANT_PX / out.size[0] as f32;
            out.wall_offset[0] = (out.wall_offset[0] / step).round() * step;
        }
        if out.size[1] > 0 && out.dimming >= SOFT_LIFT {
            // Once lifted past SOFT_LIFT, the Dock samples only 64×36 softArtwork
            // (1 texel = 30 vertical screen px), so an 8 px step is 0.26 texels and
            // eliminates ~18 redundant Dock FBO redraws during deceleration.
            let grid = out.size[1] as f32 / 8.0;
            out.top = (out.top * grid).round() / grid;
            if out.dimming < 1. {
                out.dimming = (out.dimming * 48.0).round() / 48.0;
            }
        } else if out.size[1] > 0 && out.entrance < 1. {
            // Sub-pixel (< 0.5 px) grid skips redundant micro-steps in the slow
            // ease-out tail of entrance without any visible refraction lag, and
            // stays strictly below 1.0 until entrance finishes so DOCK_CLEAR
            // never switches early.
            let grid = out.size[1] as f32;
            out.top = (out.top * grid).round() / grid;
            out.entrance = ((out.entrance * 240.0).round() / 240.0).min(239.0 / 240.0);
        }
        out
    }

    /// Quantizes post-crossfade horizontal wallpaper tail steps for the clock pill.
    pub(super) fn quantize_for_clock(self) -> Self {
        if self.prev_mix[0] == 0. && self.wall_offset[0] != 0. && self.size[0] > 0 {
            let step = WALL_TAIL_QUANT_PX / self.size[0] as f32;
            Self {
                wall_offset: [
                    (self.wall_offset[0] / step).round() * step,
                    self.wall_offset[1],
                ],
                ..self
            }
        } else {
            self
        }
    }
}

pub(super) fn snap_wall_offset(offset: f32, width: i32) -> f32 {
    if offset == 0. || width <= 0 {
        return offset;
    }
    let w = width as f32;
    (offset * w).round() / w
}

pub(super) fn apply_wall_sample(
    scene: &mut Scene,
    sample: WallSample,
    wall_serial: i32,
    cur_wall_dim: f32,
    has_prev: bool,
) {
    let w = scene.size[0];
    scene.wall = wall_serial;
    match sample.mode {
        None => {
            scene.tint_art[3] = if wall_serial > 0 { 1. } else { 0. };
            scene.wall_dim = cur_wall_dim;
            scene.prev_mix = [0., 0.];
            scene.wall_offset = [0., 0.];
        }
        Some(WallMode::TexToTex) => {
            scene.tint_art[3] = 1.;
            scene.wall_dim = cur_wall_dim;
            scene.prev_mix = if has_prev && !sample.fade_done {
                [1.0 - sample.alpha, sample.prev_wall_dim]
            } else {
                [0., 0.]
            };
            scene.wall_offset = [
                snap_wall_offset(sample.offset, w),
                snap_wall_offset(sample.prev_offset, w),
            ];
        }
        Some(WallMode::GradToTex) => {
            scene.tint_art[3] = sample.alpha;
            scene.wall_dim = cur_wall_dim;
            scene.prev_mix = [0., 0.];
            scene.wall_offset = [snap_wall_offset(sample.offset, w), 0.];
        }
        Some(WallMode::TexToGrad) => {
            scene.tint_art[3] = sample.alpha;
            scene.wall_dim = sample.prev_wall_dim;
            scene.prev_mix = [0., 0.];
            scene.wall_offset = [snap_wall_offset(sample.prev_offset, w), 0.];
        }
    }
    if scene.tint_art[3] > 0. || scene.prev_mix[0] > 0. {
        scene.softness = scene.dimming;
    }
}

/// Shared Control Center & quick-submenu layout shared by ES 3 `Optics` and ES 2 `Panel`.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct PanelLayout {
    pub open: bool,
    pub quick: bool,
    pub count: usize,
    pub focus: i32,
    pub mask: [f32; 4],
}

impl PanelLayout {
    pub(super) fn from_ui(ui: &Launcher) -> Self {
        let open = ui.get_opened() > 0.;
        let quick = ui.get_quick_open() >= 0.45;
        let focus = if quick {
            ui.get_quick_index() - ui.get_quick_start()
        } else {
            ui.get_sheet_focus()
        };
        let count = if quick {
            ui.get_quick_count() as usize
        } else {
            0
        };
        let lenses = ui.get_lenses();
        let mask = if quick {
            let bottom = lenses
                .row_data(count.saturating_sub(1))
                .map_or(1.85, |r| (r.y + r.h + 0.14).clamp(1.75, 5.65));
            [1.46, bottom, 1.25, 0.85]
        } else if focus >= 8 {
            [1.46, 5.65, 1.25, 0.72]
        } else {
            [1.46, 4.66, 1.25, 1.15]
        };
        Self {
            open,
            quick,
            count,
            focus,
            mask,
        }
    }

    pub(super) fn light_center(&self, ui: &Launcher) -> (f32, f32) {
        ui.get_lenses()
            .row_data(self.focus as usize)
            .map(|r| (r.x + r.w * 0.5, r.y + r.h * 0.5))
            .unwrap_or((3., 0.))
    }

    /// Calls `draw` for each visible lens with `(viewport_xywh, rect_xywh, mode, focused)`.
    pub(super) fn for_each_lens(
        &self,
        ui: &Launcher,
        scale: f32,
        crop_offset: i32,
        mut draw: impl FnMut([i32; 4], [f32; 4], f32, bool),
    ) {
        for (i, r) in ui.get_lenses().iter().enumerate() {
            if i == 11
                || (self.quick && i >= self.count)
                || (!self.quick && (i < 3 || (i == 12 && self.focus < 8)))
            {
                continue;
            }
            let mode = match i {
                _ if self.quick => 5.,
                1 => 4.,
                3 => 2.,
                _ => 1.,
            };
            let vp = [
                (r.x * scale).round() as i32 - crop_offset,
                (r.y * scale).round() as i32,
                (r.w * scale).round() as i32,
                (r.h * scale).round() as i32,
            ];
            draw(vp, [r.x, r.y, r.w, r.h], mode, self.focus == i as i32);
        }
    }
}

/// Shared cache key and geometry snapshot for the floating Liquid Glass context menu.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct PopoverKey {
    quantized: [i32; 7],
    light: bool,
}

impl PopoverKey {
    pub(super) fn from_ui(ui: &Launcher) -> Self {
        let q = |v: f32| (v * 10000.).round() as i32;
        Self {
            quantized: [
                q(ui.get_menu_box_x()),
                q(ui.get_menu_box_y()),
                q(ui.get_menu_box_w()),
                q(ui.get_menu_box_h()),
                q(ui.get_menu_box_r()),
                ui.get_menu_glass_w(),
                ui.get_menu_glass_h(),
            ],
            light: ui.get_light_theme(),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct PopoverDrawParams {
    pub rect: [f32; 4],
    pub aspect: f32,
    pub radius: f32,
    pub light: f32,
    pub glass_w: i32,
    pub glass_h: i32,
}

impl PopoverDrawParams {
    pub(super) fn from_ui(ui: &Launcher) -> Option<Self> {
        let size = ui.window().size();
        let rw = ui.get_menu_box_w();
        let rh = ui.get_menu_box_h();
        if rw <= 0. || rh <= 0. || size.width == 0 || size.height == 0 {
            return None;
        }
        let glass_w = ui.get_menu_glass_w().clamp(1, POP_CARD_W);
        let glass_h = ui.get_menu_glass_h().clamp(1, POP_CARD_H);
        Some(Self {
            rect: [ui.get_menu_box_x(), ui.get_menu_box_y(), rw, rh],
            aspect: (rw * size.width as f32) / (rh * size.height as f32).max(1.),
            radius: ui.get_menu_box_r(),
            light: if ui.get_light_theme() { 1. } else { 0. },
            glass_w,
            glass_h,
        })
    }
}

/// Expands shared GLSL `#include "..."` directives (including nested includes).
pub(super) fn expand_shader(source: &str) -> String {
    const INCLUDES: &[(&str, &str)] = &[
        (
            r#"#include "liquid-glass.glsl""#,
            include_str!("../../../ui/liquid-glass.glsl"),
        ),
        (
            r#"#include "backdrop-core.frag""#,
            include_str!("../../../ui/backdrop-core.frag"),
        ),
        (
            r#"#include "glass.frag""#,
            include_str!("../../../ui/glass.frag"),
        ),
        (
            r#"#include "panel-blur-core.glsl""#,
            include_str!("../../../ui/panel-blur-core.glsl"),
        ),
        (
            r#"#include "menu-blur-core.glsl""#,
            include_str!("../../../ui/menu-blur-core.glsl"),
        ),
        (
            r#"#include "popover-glass-core.glsl""#,
            include_str!("../../../ui/popover-glass-core.glsl"),
        ),
        (
            r#"#include "panel-lenses-core.glsl""#,
            include_str!("../../../ui/panel-lenses-core.glsl"),
        ),
    ];
    let mut expanded = source.to_owned();
    for _ in 0..4 {
        let mut changed = false;
        for (needle, body) in INCLUDES {
            if expanded.contains(needle) {
                expanded = expanded.replace(needle, body);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    expanded
}

pub(super) fn program_es3(gl: &Context, fragment: &str) -> Result<glow::Program, String> {
    let fragment = expand_shader(fragment);
    link_program(gl, include_str!("../../../ui/glass.vert"), &fragment)
}

pub(super) fn link_program(
    gl: &Context,
    vertex: &str,
    fragment: &str,
) -> Result<glow::Program, String> {
    let fragment = expand_shader(fragment);
    unsafe {
        let program = gl.create_program()?;
        for (kind, source) in [
            (glow::VERTEX_SHADER, vertex),
            (glow::FRAGMENT_SHADER, fragment.as_str()),
        ] {
            let shader = gl
                .create_shader(kind)
                .inspect_err(|_| gl.delete_program(program))?;
            gl.shader_source(shader, source);
            gl.compile_shader(shader);
            if !gl.get_shader_compile_status(shader) {
                let error = gl.get_shader_info_log(shader);
                gl.delete_shader(shader);
                gl.delete_program(program);
                return Err(error);
            }
            gl.attach_shader(program, shader);
            gl.delete_shader(shader);
        }
        if gl.version().major < 3 {
            gl.bind_attrib_location(program, 0, "position");
        }
        gl.link_program(program);
        if !gl.get_program_link_status(program) {
            let error = gl.get_program_info_log(program);
            gl.delete_program(program);
            return Err(error);
        }
        Ok(program)
    }
}

pub(super) fn texture(
    gl: &Context,
    width: i32,
    height: i32,
    data: Option<&[u8]>,
) -> Result<glow::Texture, String> {
    rgba_texture(gl, width, height, data, glow::RGBA8)
}

pub(super) fn rgba_texture(
    gl: &Context,
    width: i32,
    height: i32,
    data: Option<&[u8]>,
    format: u32,
) -> Result<glow::Texture, String> {
    unsafe {
        let texture = gl.create_texture()?;
        let previous = gl.get_parameter_texture(glow::TEXTURE_BINDING_2D);
        gl.bind_texture(glow::TEXTURE_2D, Some(texture));
        for (key, value) in [
            (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
            (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
            (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
            (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
        ] {
            gl.tex_parameter_i32(glow::TEXTURE_2D, key, value as i32);
        }
        gl.tex_image_2d(
            glow::TEXTURE_2D,
            0,
            format as i32,
            width,
            height,
            0,
            glow::RGBA,
            glow::UNSIGNED_BYTE,
            glow::PixelUnpackData::Slice(data),
        );
        gl.bind_texture(glow::TEXTURE_2D, previous);
        Ok(texture)
    }
}

pub(super) fn rgb565_texture(
    gl: &Context,
    width: i32,
    height: i32,
    data: Option<&[u8]>,
) -> Result<glow::Texture, String> {
    unsafe {
        let texture = gl.create_texture()?;
        let previous = gl.get_parameter_texture(glow::TEXTURE_BINDING_2D);
        let align = gl.get_parameter_i32(glow::UNPACK_ALIGNMENT);
        gl.bind_texture(glow::TEXTURE_2D, Some(texture));
        gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 2);
        for (key, value) in [
            (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
            (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
            (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
            (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
        ] {
            gl.tex_parameter_i32(glow::TEXTURE_2D, key, value as i32);
        }
        let internal = if gl.version().major >= 3 {
            glow::RGB565 as i32
        } else {
            glow::RGB as i32
        };
        gl.tex_image_2d(
            glow::TEXTURE_2D,
            0,
            internal,
            width,
            height,
            0,
            glow::RGB,
            glow::UNSIGNED_SHORT_5_6_5,
            glow::PixelUnpackData::Slice(data),
        );
        gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, align);
        gl.bind_texture(glow::TEXTURE_2D, previous);
        Ok(texture)
    }
}

pub(super) fn shrink_texture_1x1(gl: &Context, tex: glow::Texture) {
    unsafe {
        let previous = gl.get_parameter_texture(glow::TEXTURE_BINDING_2D);
        gl.bind_texture(glow::TEXTURE_2D, Some(tex));
        gl.tex_image_2d(
            glow::TEXTURE_2D,
            0,
            glow::RGBA as i32,
            1,
            1,
            0,
            glow::RGBA,
            glow::UNSIGNED_BYTE,
            glow::PixelUnpackData::Slice(None),
        );
        gl.bind_texture(glow::TEXTURE_2D, previous);
    }
}

pub(super) fn upload_image(gl: &Context, image: Image) -> Result<glow::Texture, String> {
    if let Some(result) = i_slint_renderer_skia::with_raster_rgb565(&image, |w, h, rgb565| {
        rgb565_texture(gl, w, h, Some(rgb565))
    }) {
        return result;
    }
    if let Some(result) =
        i_slint_renderer_skia::with_raster_rgba(&image, |w, h, rgba| texture(gl, w, h, Some(rgba)))
    {
        return result;
    }
    let pixels = image
        .to_rgba8_premultiplied()
        .ok_or("Missing backdrop image")?;
    texture(
        gl,
        pixels.width() as i32,
        pixels.height() as i32,
        Some(pixels.as_bytes()),
    )
}

pub(super) fn delete_tex_pair(gl: &Context, pair: Option<[glow::Texture; 2]>) {
    if let Some(images) = pair {
        for image in images {
            unsafe { gl.delete_texture(image) };
        }
    }
}

pub(super) fn generate_art_mips(gl: &Context, art: glow::Texture) {
    // Build mip levels 0..=2 once per upload: Dock glass samples
    // lod <= 0.60 and Optics field downsamples <= 2.4x (lod ~1.26).
    unsafe {
        let prev = gl.get_parameter_texture(glow::TEXTURE_BINDING_2D);
        gl.bind_texture(glow::TEXTURE_2D, Some(art));
        gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAX_LEVEL, 2);
        gl.tex_parameter_i32(
            glow::TEXTURE_2D,
            glow::TEXTURE_MIN_FILTER,
            glow::LINEAR_MIPMAP_LINEAR as i32,
        );
        gl.generate_mipmap(glow::TEXTURE_2D);
        gl.bind_texture(glow::TEXTURE_2D, prev);
    }
}

pub(super) fn borrow_rgba(tex: glow::Texture, size: [u32; 2]) -> Image {
    unsafe { BorrowedOpenGLTextureBuilder::new_gl_2d_rgba_texture(tex.0, size.into()).build() }
}

pub(super) fn borrow_rgb565(tex: glow::Texture, size: [u32; 2]) -> Image {
    unsafe { i_slint_renderer_skia::borrowed_rgb565(tex.0, size.into()) }
}

pub(super) fn borrow_wall(tex: glow::Texture, size: [u32; 2], is_brand: bool) -> Image {
    if is_brand {
        borrow_rgba(tex, size)
    } else {
        borrow_rgb565(tex, size)
    }
}

pub(super) fn stop_movie(android: &Android) {
    let _ = android.call(|env, a| env.call_method(a, "stopPreview", "()V", &[])?.v());
}

pub(super) fn movie_frame(
    android: &Android,
    ui: &Launcher,
    texture: glow::Texture,
    matrix: &mut [f32; 16],
) -> bool {
    let status = android
        .call(|env, a| {
            let url = env.new_string(ui.get_preview_url().as_str())?;
            let data = env.new_float_array(16)?;
            let result = env
                .call_method(
                    a,
                    "previewFrame",
                    "(ILjava/lang/String;ZZ[F)I",
                    &[
                        JValue::Int(texture.0.get() as i32),
                        JValue::Object(&url),
                        JValue::Bool(ui.get_expanded() as u8),
                        JValue::Bool(ui.get_paused() as u8),
                        JValue::Object(&data),
                    ],
                )?
                .i()?;
            if result == 1 {
                env.get_float_array_region(&data, 0, matrix)?;
            }
            Ok(result)
        })
        .unwrap_or(-1);
    if status == 2 {
        let rows = ui.get_stories();
        let start = ui.get_trailer() as usize;
        if let Some(i) = (1..=rows.row_count())
            .map(|n| (start + n) % rows.row_count())
            .find(|i| rows.row_data(*i).is_some_and(|r| !r.video.is_empty()))
        {
            ui.set_trailer(i as i32);
        }
    } else if status < 0 {
        stop_movie(android);
        ui.set_trailer(-1);
        ui.set_expanded(false);
        ui.set_paused(false);
    }
    status == 1
}

pub(super) fn wallpaper_frame(
    android: &Android,
    ui: &Launcher,
    current: i32,
    w: i32,
    h: i32,
    art: glow::Texture,
    soft: i32,
) -> i32 {
    let status = android
        .call(|env, a| {
            env.call_method(
                a,
                "wallpaperFrame",
                "(IIIII)I",
                &[
                    JValue::Int(current),
                    JValue::Int(w),
                    JValue::Int(h),
                    JValue::Int(art.0.get() as i32),
                    JValue::Int(soft),
                ],
            )?
            .i()
        })
        .unwrap_or(0);
    ui.set_loading_wall(status < 0);
    status
}

pub(super) fn brand_frame(
    android: &Android,
    ui: &Launcher,
    pkg: &str,
    current: i32,
    w: i32,
    h: i32,
    art: glow::Texture,
    soft: i32,
) -> i32 {
    let status = android
        .call(|env, a| {
            let name = env.new_string(pkg)?;
            env.call_method(
                a,
                "brandFrame",
                "(Ljava/lang/String;IIIII)I",
                &[
                    JValue::Object(&name),
                    JValue::Int(current),
                    JValue::Int(w),
                    JValue::Int(h),
                    JValue::Int(art.0.get() as i32),
                    JValue::Int(soft),
                ],
            )?
            .i()
        })
        .unwrap_or(0);
    ui.set_loading_brand(status < 0);
    status
}

pub(super) fn spawn_save_home_snapshot(
    android: Arc<Android>,
    width: i32,
    height: i32,
    rgba: Vec<u8>,
) {
    let _ = std::thread::Builder::new()
        .name("altvos-home-snap".into())
        .spawn(move || {
            let pixels = (width as usize).saturating_mul(height as usize);
            if rgba.len() < pixels * 4 {
                return;
            }
            let mut rgb565 = Vec::with_capacity(pixels * 2);
            for chunk in rgba[..pixels * 4].chunks_exact(4) {
                let r = chunk[0] as u16;
                let g = chunk[1] as u16;
                let b = chunk[2] as u16;
                let px = ((r & 0xF8) << 8) | ((g & 0xFC) << 3) | (b >> 3);
                rgb565.extend_from_slice(&px.to_le_bytes());
            }
            android.save_home_snapshot(width, height, &rgb565);
        });
}
