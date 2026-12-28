mod panel;
mod popover;
pub(super) use panel::Panel;
pub(super) use popover::Popover;
// GLES 2 only. The window and the Control Centre continue to belong to Skia.
use super::*;
use std::ffi::c_void;

const VERTEX: &str = include_str!("../../../ui/dock-es2.vert");
const LENS: &str = include_str!("../../../ui/dock-es2.frag");
const DUMMY_ART: [u8; 4] = [0, 0, 0, 255];
// Match the ES3 vertical sampling grid for the long top and bottom highlights.
// The narrower target bounds fill cost and working memory on Mali-470.
const DOCK_W: i32 = 1088;
const DOCK_H: i32 = super::HEIGHT;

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
}

impl DockProgram {
    fn new(gl: &Context, source: &str) -> Result<Self, String> {
        let shader = link_program(gl, VERTEX, source)?;
        unsafe {
            let loc = |name| gl.get_uniform_location(shader, name);
            let (Some(panel), Some(crop), Some(wall_dim)) =
                (loc("panel"), loc("crop"), loc("wallDim"))
            else {
                gl.delete_program(shader);
                return Err("Missing Dock uniform".into());
            };
            if let Some(soft) = loc("softArtwork") {
                let previous = gl.get_parameter_program(glow::CURRENT_PROGRAM);
                gl.use_program(Some(shader));
                gl.uniform_1_i32(Some(&soft), 1);
                gl.use_program(previous);
            }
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
                    let tex = rgba_texture(gl, w, h, data, glow::RGBA)?;
                    textures.push(tex);
                    Ok::<_, String>(tex)
                };
                let output = allocate(DOCK_W, DOCK_H, None)?;
                let art = allocate(1, 1, Some(&DUMMY_ART))?;
                Ok(Self {
                    base: DockProgram::new(gl, &source)?,
                    clear: DockProgram::variant(gl, &source, "DOCK_CLEAR"),
                    soft: DockProgram::variant(gl, &source, "DOCK_SOFT"),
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
            for program in [self.clear, self.soft].into_iter().flatten() {
                gl.delete_program(program.shader);
            }
        }
    }

    pub(super) fn render(&mut self, wall: &BasicWall, ui: &Launcher) -> Result<(), String> {
        let mut scene = Scene::current(ui);
        let [w, h] = scene.size;
        if w <= 0 || h <= 0 || scene.height <= 0. || scene.width <= 0. {
            return Ok(());
        }
        scene.wall = wall.revision;
        scene.wall_dim = ui.get_wall_dim();
        // The shared shader uses scene.a for artwork opacity. Keep hidden brand
        // tint changes out of the cache key while a wallpaper fills the Dock.
        if scene.wall > 0 {
            scene.tint_art = [0., 0., 0., 1.];
            scene.lower = [0.; 3];
        }
        let focus = ui.get_glint();
        if self.last == Some((scene, focus)) {
            return Ok(());
        }
        let gl = &wall.gl;
        render_pass::<2>(gl, self.triangle, self.target, || {
            self.draw(wall, scene, focus)
        })?;
        unsafe {
            if self.last.is_none() {
                ui.set_es2_dock(
                    BorrowedOpenGLTextureBuilder::new_gl_2d_rgba_texture(
                        self.output.0,
                        [DOCK_W as u32, DOCK_H as u32].into(),
                    )
                    .build(),
                );
            }
        }
        self.last = Some((scene, focus));
        Ok(())
    }

    fn draw(&self, wall: &BasicWall, s: Scene, focus: f32) -> Result<(), String> {
        let gl = &wall.gl;
        let aspect = s.size[0] as f32 / s.size[1] as f32;
        let panel_aspect = s.width / (s.height / aspect);
        let program = if s.wall > 0 && s.entrance == 1. {
            // Both soft texture blends in glass.frag are complete at 0.70.
            if s.dimming == 0. {
                self.clear.as_ref()
            } else if s.dimming >= 0.70 {
                self.soft.as_ref()
            } else {
                None
            }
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
            gl.active_texture(glow::TEXTURE1);
            gl.bind_texture(
                glow::TEXTURE_2D,
                if s.wall > 0 {
                    wall.soft_texture.or(wall.texture)
                } else {
                    Some(self.art)
                },
            );
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(
                glow::TEXTURE_2D,
                if s.wall > 0 {
                    wall.texture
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
            if self.last.is_some_and(|(previous, _)| previous == s) {
                draw_rim(gl, panel_aspect);
            } else {
                gl.draw_arrays(glow::TRIANGLES, 0, 3);
            }
        }
        Ok(())
    }
}

// Only the specular rim depends on glint. Preserve the interior in the retained
// texture using dockGlass's early-return rectangle, inset by one pixel for UV
// rounding. render_pass disables scissoring and restores its enable flag.
fn draw_rim(gl: &Context, aspect: f32) {
    const RADIUS: f32 = (184. * 0.24 + 23.) / 230.;
    const BEVEL: f32 = 0.19;
    let (w, h) = (DOCK_W, DOCK_H);
    let x = (w as f32 * RADIUS / aspect).ceil() as i32 + 1;
    let y = (h as f32 * BEVEL).ceil() as i32 + 1;
    unsafe {
        if x >= w / 2 || y >= h / 2 {
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
            return;
        }
        let mut old = [0; 4];
        gl.get_parameter_i32_slice(glow::SCISSOR_BOX, &mut old);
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
        gl.disable(glow::SCISSOR_TEST);
        gl.scissor(old[0], old[1], old[2], old[3]);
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
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(target));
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
