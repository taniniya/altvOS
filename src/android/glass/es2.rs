mod backdrop;
mod home_snap;
mod panel;
mod popover;
pub(super) use backdrop::Backdrop;
pub(super) use home_snap::HomeSnap;
pub(super) use panel::Panel;
pub(super) use popover::Popover;
// GLES 2 only. The window and the Control Centre continue to belong to Skia.
use super::shared::{
    self, DOCK_H, DOCK_W_ES2, DUMMY_ART, HOME_SNAP_H, HOME_SNAP_W, PANEL_BLUR_SIZE,
    PANEL_CONTROLS_ES2, PANEL_CROP_ES2, PANEL_FIELD_ES2, POP_BLUR_ES2, POP_CARD_H, POP_CARD_W,
    POP_COPY_ES2, PanelLayout, PopoverDrawParams, PopoverKey, SOFT_LIFT,
};
use super::*;
use std::ffi::c_void;

const VERTEX: &str = include_str!("../../../ui/dock-es2.vert");
const LENS: &str = include_str!("../../../ui/dock-es2.frag");
// Match the ES3 vertical sampling grid for the long top and bottom highlights.
// The narrower target bounds fill cost and working memory on Mali-470.
const DOCK_W: i32 = DOCK_W_ES2;

// GLES 2 has no core VAOs. Save Skia's pointer (possibly a client address,
// not just a VBO offset). glow's pointer setter only accepts i32 offsets.
#[link(name = "GLESv2")]
unsafe extern "C" {
    fn glGetVertexAttribiv(index: u32, key: u32, value: *mut i32);
    fn glGetVertexAttribPointerv(index: u32, key: u32, value: *mut *const c_void);
    fn glVertexAttribPointer(
        index: u32,
        size: i32,
        ty: u32,
        normalized: u8,
        stride: i32,
        pointer: *const c_void,
    );
}

pub(super) struct Dock {
    base: DockProgram,
    clear: Option<DockProgram>,
    soft: Option<DockProgram>,
    lift: Option<DockProgram>,
    slide: Option<DockProgram>,
    entrance_prog: Option<DockProgram>,
    triangle: glow::Buffer,
    target: glow::Framebuffer,
    output: glow::Texture,
    art: glow::Texture,
    last: Option<(Scene, f32)>,
}

struct DockProgram {
    shader: glow::Program,
    panel: glow::UniformLocation,
    wall_dim: glow::UniformLocation,
    crop: glow::UniformLocation,
    // The wallpaper variants compile out unused uniforms and samplers.
    scene: Option<glow::UniformLocation>,
    entrance: Option<glow::UniformLocation>,
    lower: Option<glow::UniformLocation>,
    layer: Option<glow::UniformLocation>,
    dim_color: Option<glow::UniformLocation>,
    prev_mix: Option<glow::UniformLocation>,
    wall_offset: Option<glow::UniformLocation>,
}

impl DockProgram {
    fn new(gl: &Context, source: &str) -> Result<Self, String> {
        let shader = shared::link_program(gl, VERTEX, source)?;
        unsafe {
            let loc = |name| gl.get_uniform_location(shader, name);
            let (Some(panel), Some(crop), Some(wall_dim)) =
                (loc("panel"), loc("crop"), loc("wallDim"))
            else {
                gl.delete_program(shader);
                return Err("Missing Dock uniform".into());
            };
            let previous = gl.get_parameter_program(glow::CURRENT_PROGRAM);
            gl.use_program(Some(shader));
            for (name, unit) in [
                ("softArtwork", 1),
                ("prevArtwork", 2),
                ("prevSoftArtwork", 3),
            ] {
                if let Some(u) = loc(name) {
                    gl.uniform_1_i32(Some(&u), unit);
                }
            }
            gl.use_program(previous);
            Ok(Self {
                shader,
                panel,
                crop,
                wall_dim,
                scene: loc("scene"),
                entrance: loc("entrance"),
                lower: loc("lower"),
                layer: loc("layer"),
                dim_color: loc("dimColor"),
                prev_mix: loc("prevMix"),
                wall_offset: loc("wallOffset"),
            })
        }
    }

    fn variant(gl: &Context, source: &str, name: &str) -> Option<Self> {
        let source = source.replacen("#version 100", &format!("#version 100\n#define {name}"), 1);
        Self::new(gl, &source)
            .inspect_err(|err| eprintln!("Dock {name} unavailable: {err}"))
            .ok()
    }
}

impl Dock {
    pub(super) fn new(gl: &Context) -> Result<Self, String> {
        unsafe {
            let source = LENS.replace(
                r#"#include "glass.frag""#,
                include_str!("../../../ui/glass.frag"),
            );
            let mut buffer = None;
            let mut framebuffer = None;
            let mut textures = Vec::new();
            let result = (|| {
                let triangle = make_triangle(gl)?;
                buffer = Some(triangle);
                let target = gl.create_framebuffer()?;
                framebuffer = Some(target);
                let mut allocate = |w, h, data| {
                    let tex = shared::rgba_texture(gl, w, h, data, glow::RGBA)?;
                    textures.push(tex);
                    Ok::<_, String>(tex)
                };
                let output = allocate(DOCK_W, DOCK_H, None)?;
                let art = allocate(1, 1, Some(&DUMMY_ART))?;
                Ok(Self {
                    base: DockProgram::new(gl, &source)?,
                    clear: DockProgram::variant(gl, &source, "DOCK_CLEAR"),
                    soft: DockProgram::variant(gl, &source, "DOCK_SOFT"),
                    lift: DockProgram::variant(gl, &source, "DOCK_LIFT"),
                    slide: DockProgram::variant(gl, &source, "DOCK_SLIDE"),
                    entrance_prog: DockProgram::variant(gl, &source, "DOCK_ENTRANCE"),
                    triangle,
                    target,
                    output,
                    art,
                    last: None,
                })
            })();
            if result.is_err() {
                for tex in textures {
                    gl.delete_texture(tex);
                }
                if let Some(b) = buffer {
                    gl.delete_buffer(b);
                }
                if let Some(f) = framebuffer {
                    gl.delete_framebuffer(f);
                }
            }
            result
        }
    }

    pub(super) fn release(self, gl: &Context) {
        unsafe {
            for tex in [self.output, self.art] {
                gl.delete_texture(tex);
            }
            gl.delete_framebuffer(self.target);
            gl.delete_buffer(self.triangle);
            gl.delete_program(self.base.shader);
            for program in [
                self.clear,
                self.soft,
                self.lift,
                self.slide,
                self.entrance_prog,
            ]
            .into_iter()
            .flatten()
            {
                gl.delete_program(program.shader);
            }
        }
    }

    pub(super) fn is_ready(&self) -> bool {
        self.last.is_some()
    }

    pub(super) fn render(
        &mut self,
        wall: &BasicWall,
        ui: &Launcher,
        mut scene: Scene,
    ) -> Result<(), String> {
        let [w, h] = scene.size;
        if w <= 0
            || h <= 0
            || scene.height <= 0.
            || scene.width <= 0.
            || scene.top + scene.height <= 0.
            || scene.top >= 1.
        {
            return Ok(());
        }
        // The shared shader uses scene.a for artwork opacity. Keep hidden brand
        // tint changes out of the cache key while an opaque wallpaper fills the Dock.
        if scene.tint_art[3] == 1. {
            scene.tint_art[..3].fill(0.);
            scene.lower = [0.; 3];
        }
        let focus = ui.get_glint();
        let dock_scene = scene.quantize_for_dock();
        // Frame 0 of TexToTex is 100% prev_texture: keep the already-rendered Dock
        // texture untouched so the freshly uploaded 8.3 MiB texture never stalls Frame 0.
        if dock_scene.prev_mix[0] >= 0.9999
            && self.last.is_some_and(|(prev, prev_focus)| {
                prev_focus == focus
                    && prev.prev_mix[0] == 0.
                    && prev.size == dock_scene.size
                    && prev.top == dock_scene.top
                    && prev.dimming == dock_scene.dimming
                    && prev.wall_offset[0] == dock_scene.wall_offset[1]
                    && prev.wall_dim == dock_scene.prev_mix[1]
            })
        {
            return Ok(());
        }
        if self.last == Some((dock_scene, focus)) {
            return Ok(());
        }
        let gl = &wall.gl;
        render_pass::<4>(gl, self.triangle, self.target, || {
            self.draw(wall, dock_scene, focus)
        })?;
        if self.last.is_none() {
            ui.set_es2_dock(shared::borrow_rgba(
                self.output,
                [DOCK_W as u32, DOCK_H as u32],
            ));
        }
        self.last = Some((dock_scene, focus));
        Ok(())
    }

    fn draw(&self, wall: &BasicWall, s: Scene, focus: f32) -> Result<(), String> {
        let gl = &wall.gl;
        let aspect = s.size[0] as f32 / s.size[1] as f32;
        let panel_aspect = s.width / (s.height / aspect);
        let static_wall = s.wall > 0
            && s.entrance == 1.
            && s.tint_art[3] == 1.
            && s.prev_mix[0] == 0.
            && s.wall_offset[0] == 0.;
        let program = if static_wall {
            if s.dimming == 0. {
                self.clear.as_ref()
            } else if s.dimming >= SOFT_LIFT {
                self.soft.as_ref()
            } else {
                self.lift.as_ref()
            }
        } else if s.wall > 0
            && s.entrance < 1.
            && s.tint_art[3] == 1.
            && s.dimming == 0.
            && s.prev_mix[0] == 0.
            && s.wall_offset[0] == 0.
        {
            self.entrance_prog.as_ref()
        } else if s.wall > 0
            && s.entrance == 1.
            && s.tint_art[3] == 1.
            && s.dimming == 0.
            && (s.prev_mix[0] > 0. || s.wall_offset[0] != 0.)
        {
            self.slide.as_ref()
        } else {
            None
        }
        .unwrap_or(&self.base);
        unsafe {
            if self.last.is_none() {
                gl.framebuffer_texture_2d(
                    glow::FRAMEBUFFER,
                    glow::COLOR_ATTACHMENT0,
                    glow::TEXTURE_2D,
                    Some(self.output),
                    0,
                );
                if gl.check_framebuffer_status(glow::FRAMEBUFFER) != glow::FRAMEBUFFER_COMPLETE {
                    return Err(String::from("Incomplete Dock framebuffer"));
                }
            }
            gl.viewport(0, 0, DOCK_W, DOCK_H);
            gl.use_program(Some(program.shader));
            gl.active_texture(glow::TEXTURE3);
            gl.bind_texture(
                glow::TEXTURE_2D,
                wall.prev_soft_texture.or(wall.prev_texture).or(Some(self.art)),
            );
            gl.active_texture(glow::TEXTURE2);
            gl.bind_texture(glow::TEXTURE_2D, wall.prev_texture.or(Some(self.art)));
            gl.active_texture(glow::TEXTURE1);
            gl.bind_texture(
                glow::TEXTURE_2D,
                if s.wall > 0 {
                    wall.soft_texture.or(wall.texture).or(Some(self.art))
                } else {
                    Some(self.art)
                },
            );
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(
                glow::TEXTURE_2D,
                if s.wall > 0 {
                    wall.texture.or(Some(self.art))
                } else {
                    Some(self.art)
                },
            );
            gl.uniform_4_f32_slice(program.scene.as_ref(), &s.tint_art);
            gl.uniform_1_f32(program.entrance.as_ref(), s.entrance);
            gl.uniform_1_f32(Some(&program.wall_dim), s.wall_dim);
            gl.uniform_3_f32_slice(program.lower.as_ref(), &s.lower);
            gl.uniform_4_f32(
                Some(&program.crop),
                (1. - s.width) * 0.5,
                s.top,
                s.width,
                s.height,
            );
            gl.uniform_2_f32(program.layer.as_ref(), s.dimming, s.dimming);
            gl.uniform_4_f32(Some(&program.panel), panel_aspect, focus, s.dimming, s.top);
            gl.uniform_3_f32_slice(program.dim_color.as_ref(), &s.dim_color());
            gl.uniform_2_f32(program.prev_mix.as_ref(), s.prev_mix[0], s.prev_mix[1]);
            gl.uniform_2_f32(
                program.wall_offset.as_ref(),
                s.wall_offset[0],
                s.wall_offset[1],
            );
            if self.last.is_some_and(|(previous, _)| previous == s) {
                shared::draw_dock_rim(gl, DOCK_W, DOCK_H, panel_aspect);
            } else {
                gl.draw_arrays(glow::TRIANGLES, 0, 3);
            }
        }
        Ok(())
    }
}

fn make_triangle(gl: &Context) -> Result<glow::Buffer, String> {
    unsafe {
        let triangle = gl.create_buffer()?;

        let old = gl.get_parameter_buffer(glow::ARRAY_BUFFER_BINDING);
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(triangle));
        gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, &[0, 0, 2, 0, 0, 2], glow::STATIC_DRAW);
        gl.bind_buffer(glow::ARRAY_BUFFER, old);
        Ok(triangle)
    }
}

// Restore Skia's context even if the driver rejects an offscreen target.
fn render_pass<const N: usize>(
    gl: &Context,
    triangle: glow::Buffer,
    target: glow::Framebuffer,
    draw: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    render_pass_target::<N>(gl, triangle, Some(target), draw)
}

fn render_pass_target<const N: usize>(
    gl: &Context,
    triangle: glow::Buffer,
    target: Option<glow::Framebuffer>,
    draw: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    let index = 0; // Bound before linking the GLES 2 program.
    unsafe {
        let mut viewport = [0; 4];
        gl.get_parameter_i32_slice(glow::VIEWPORT, &mut viewport);
        let fbo = gl.get_parameter_framebuffer(glow::FRAMEBUFFER_BINDING);
        let program = gl.get_parameter_program(glow::CURRENT_PROGRAM);
        let unit = gl.get_parameter_i32(glow::ACTIVE_TEXTURE);
        let textures = std::array::from_fn::<_, N, _>(|i| {
            gl.active_texture(glow::TEXTURE0 + i as u32);
            gl.get_parameter_texture(glow::TEXTURE_BINDING_2D)
        });
        let mask = gl.get_parameter_bool_array::<4>(glow::COLOR_WRITEMASK);
        let mut clear_color = [0.0f32; 4];
        gl.get_parameter_f32_slice(glow::COLOR_CLEAR_VALUE, &mut clear_color);
        let flags = [
            glow::BLEND,
            glow::SCISSOR_TEST,
            glow::DEPTH_TEST,
            glow::STENCIL_TEST,
            glow::CULL_FACE,
        ]
        .map(|flag| (flag, gl.is_enabled(flag)));
        let buffer = gl.get_parameter_buffer(glow::ARRAY_BUFFER_BINDING);
        let [enabled, binding, size, ty, norm, stride] = [
            glow::VERTEX_ATTRIB_ARRAY_ENABLED,
            glow::VERTEX_ATTRIB_ARRAY_BUFFER_BINDING,
            glow::VERTEX_ATTRIB_ARRAY_SIZE,
            glow::VERTEX_ATTRIB_ARRAY_TYPE,
            glow::VERTEX_ATTRIB_ARRAY_NORMALIZED,
            glow::VERTEX_ATTRIB_ARRAY_STRIDE,
        ]
        .map(|key| {
            let mut v = 0;
            glGetVertexAttribiv(index, key, &mut v);
            v
        });
        let mut ptr = std::ptr::null();
        glGetVertexAttribPointerv(index, glow::VERTEX_ATTRIB_ARRAY_POINTER, &mut ptr);
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(triangle));
        gl.vertex_attrib_pointer_f32(index, 2, glow::UNSIGNED_BYTE, false, 0, 0);
        gl.enable_vertex_attrib_array(index);
        for (flag, on) in flags {
            if on {
                gl.disable(flag);
            }
        }
        gl.color_mask(true, true, true, true);
        gl.bind_framebuffer(glow::FRAMEBUFFER, target);
        let result = draw();

        gl.bind_framebuffer(glow::FRAMEBUFFER, fbo);
        gl.viewport(viewport[0], viewport[1], viewport[2], viewport[3]);
        gl.use_program(program);
        gl.bind_buffer(
            glow::ARRAY_BUFFER,
            std::num::NonZeroU32::new(binding as u32).map(glow::NativeBuffer),
        );
        glVertexAttribPointer(index, size, ty as u32, norm as u8, stride, ptr);
        if enabled == 0 {
            gl.disable_vertex_attrib_array(index);
        }
        gl.bind_buffer(glow::ARRAY_BUFFER, buffer);
        gl.clear_color(
            clear_color[0],
            clear_color[1],
            clear_color[2],
            clear_color[3],
        );
        gl.color_mask(mask[0], mask[1], mask[2], mask[3]);
        for (flag, on) in flags {
            if on {
                gl.enable(flag);
            }
        }
        for (i, t) in textures.into_iter().enumerate() {
            gl.active_texture(glow::TEXTURE0 + i as u32);
            gl.bind_texture(glow::TEXTURE_2D, t);
        }
        gl.active_texture(unit as u32);
        result
    }
}
