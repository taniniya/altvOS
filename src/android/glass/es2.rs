mod panel;
pub(super) use panel::Panel;
// GLES 2 only. The window and the Control Centre continue to belong to Skia.
use super::*;
use std::ffi::c_void;

const VERTEX: &str = include_str!("../../../ui/dock-es2.vert");
const LENS: &str = include_str!("../../../ui/dock-es2.frag");
const DUMMY_ART: [u8; 4] = [0, 0, 0, 255];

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
    lens: glow::Program,
    triangle: glow::Buffer,
    target: glow::Framebuffer,
    output: glow::Texture,
    art: glow::Texture,
    panel: glow::UniformLocation,
    tint: glow::UniformLocation,
    lower: glow::UniformLocation,
    crop: glow::UniformLocation,
    layer: glow::UniformLocation,
    dim_color: Option<glow::UniformLocation>,
    last: Option<(Scene, f32)>,
}

impl Dock {
    pub(super) fn new(gl: &Context) -> Result<Self, String> {
        unsafe {
            let lens = link_program(gl, VERTEX, LENS)?;
            let mut buffer = None;
            let mut framebuffer = None;
            let mut textures = Vec::new();
            let result = (|| {
                let loc = |program, name| {
                    gl.get_uniform_location(program, name)
                        .ok_or_else(|| format!("Missing Dock uniform {name}"))
                };
                let artwork = loc(lens, "artwork")?;
                let previous = gl.get_parameter_program(glow::CURRENT_PROGRAM);
                gl.use_program(Some(lens));
                gl.uniform_1_i32(Some(&artwork), 1);
                gl.use_program(previous);
                let triangle = make_triangle(gl)?;
                buffer = Some(triangle);
                let target = gl.create_framebuffer()?;
                framebuffer = Some(target);
                let mut allocate = |w, h, data| {
                    let tex = rgba_texture(gl, w, h, data, glow::RGBA)?;
                    textures.push(tex);
                    Ok::<_, String>(tex)
                };
                let output = allocate(WIDTH, HEIGHT, None)?;
                let art = allocate(1, 1, Some(&DUMMY_ART))?;
                Ok(Self {
                    lens,
                    triangle,
                    target,
                    output,
                    art,
                    panel: loc(lens, "panel")?,
                    tint: loc(lens, "tint")?,
                    lower: loc(lens, "lower")?,
                    crop: loc(lens, "crop")?,
                    layer: loc(lens, "layer")?,
                    dim_color: gl.get_uniform_location(lens, "dimColor"),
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
                gl.delete_program(lens);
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
            gl.delete_program(self.lens);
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
                        [WIDTH as u32, HEIGHT as u32].into(),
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
        let x = s.height / aspect;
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
            gl.viewport(0, 0, WIDTH, HEIGHT);
            gl.use_program(Some(self.lens));
            gl.active_texture(glow::TEXTURE1);
            gl.bind_texture(glow::TEXTURE_2D, Some(self.art));
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(
                glow::TEXTURE_2D,
                if s.wall > 0 {
                    wall.texture
                } else {
                    Some(self.art)
                },
            );
            gl.uniform_4_f32_slice(Some(&self.tint), &s.tint_art);
            gl.uniform_3_f32_slice(Some(&self.lower), &s.lower);
            gl.uniform_4_f32(
                Some(&self.crop),
                (1. - s.width) * 0.5,
                s.top,
                s.width,
                s.height,
            );
            gl.uniform_4_f32(
                Some(&self.layer),
                0.76 + 0.24 * s.entrance,
                if s.wall > 0 { 1. - s.wall_dim } else { -1. },
                s.dimming,
                aspect,
            );
            gl.uniform_4_f32(Some(&self.panel), s.width / x, focus, s.dimming, s.top);
            gl.uniform_3_f32_slice(self.dim_color.as_ref(), &s.dim_color());
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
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
