use super::*;

const FRAG: &str = include_str!("../../../../ui/backdrop-es2.frag");
const GL_COLOR_EXT: u32 = 0x1800;

type DiscardFramebuffer = unsafe extern "C" fn(u32, i32, *const u32);

struct ClearProgram {
    shader: glow::Program,
    wall_dim: glow::UniformLocation,
}

struct SlideTailProgram {
    shader: glow::Program,
    wall_dim: glow::UniformLocation,
    wall_offset: glow::UniformLocation,
}

struct SlideCrossProgram {
    shader: glow::Program,
    wall_dim: glow::UniformLocation,
    prev_mix: glow::UniformLocation,
    wall_offset: glow::UniformLocation,
}

struct SoftProgram {
    shader: glow::Program,
    wall_dim: glow::UniformLocation,
    dim_color: glow::UniformLocation,
    layer: glow::UniformLocation,
}

struct EntranceProgram {
    shader: glow::Program,
    wall_dim: glow::UniformLocation,
    entrance: glow::UniformLocation,
    mist_params: glow::UniformLocation,
}

impl SoftProgram {
    fn new(gl: &Context, define: &str) -> Option<Self> {
        let src = FRAG.replacen("#version 100", &format!("#version 100\n#define {define}"), 1);
        let shader = shared::link_program(gl, VERTEX, &src).ok()?;
        unsafe {
            let previous = gl.get_parameter_program(glow::CURRENT_PROGRAM);
            gl.use_program(Some(shader));
            if let Some(loc) = gl.get_uniform_location(shader, "artwork") {
                gl.uniform_1_i32(Some(&loc), 0);
            }
            if let Some(loc) = gl.get_uniform_location(shader, "softArtwork") {
                gl.uniform_1_i32(Some(&loc), 1);
            }
            gl.use_program(previous);
            let (Some(wall_dim), Some(dim_color), Some(layer)) = (
                gl.get_uniform_location(shader, "wallDim"),
                gl.get_uniform_location(shader, "dimColor"),
                gl.get_uniform_location(shader, "layer"),
            ) else {
                gl.delete_program(shader);
                return None;
            };
            Some(Self {
                shader,
                wall_dim,
                dim_color,
                layer,
            })
        }
    }
}

pub(in crate::android::glass) struct Backdrop {
    base: glow::Program,
    clear: Option<ClearProgram>,
    slide_tail: Option<SlideTailProgram>,
    slide_cross: Option<SlideCrossProgram>,
    soft_only: Option<SoftProgram>,
    soft_mix: Option<SoftProgram>,
    entrance_prog: Option<EntranceProgram>,
    triangle: glow::Buffer,
    dummy: glow::Texture,
    discard_fb: Option<DiscardFramebuffer>,
    wall_dim: Option<glow::UniformLocation>,
    prev_mix: Option<glow::UniformLocation>,
    wall_offset: Option<glow::UniformLocation>,
    dim_color: Option<glow::UniformLocation>,
    entrance: Option<glow::UniformLocation>,
    lower: Option<glow::UniformLocation>,
    scene: Option<glow::UniformLocation>,
    layer: Option<glow::UniformLocation>,
}

impl Backdrop {
    pub(in crate::android::glass) fn new(gl: &Context) -> Result<Self, String> {
        unsafe {
            let base = shared::link_program(gl, VERTEX, FRAG)?;
            let clear = {
                let clear_src = FRAG.replacen("#version 100", "#version 100\n#define WALL_CLEAR", 1);
                shared::link_program(gl, VERTEX, &clear_src)
                    .ok()
                    .and_then(|shader| {
                        let Some(wall_dim) = gl.get_uniform_location(shader, "wallDim") else {
                            gl.delete_program(shader);
                            return None;
                        };
                        Some(ClearProgram { shader, wall_dim })
                    })
            };
            let slide_tail = {
                let src = FRAG.replacen("#version 100", "#version 100\n#define WALL_SLIDE_TAIL", 1);
                shared::link_program(gl, VERTEX, &src)
                    .ok()
                    .and_then(|shader| {
                        let (Some(wall_dim), Some(wall_offset)) = (
                            gl.get_uniform_location(shader, "wallDim"),
                            gl.get_uniform_location(shader, "wallOffset"),
                        ) else {
                            gl.delete_program(shader);
                            return None;
                        };
                        let previous = gl.get_parameter_program(glow::CURRENT_PROGRAM);
                        gl.use_program(Some(shader));
                        if let Some(loc) = gl.get_uniform_location(shader, "artwork") {
                            gl.uniform_1_i32(Some(&loc), 0);
                        }
                        gl.use_program(previous);
                        Some(SlideTailProgram {
                            shader,
                            wall_dim,
                            wall_offset,
                        })
                    })
            };
            let slide_cross = {
                let src =
                    FRAG.replacen("#version 100", "#version 100\n#define WALL_SLIDE_CROSS", 1);
                shared::link_program(gl, VERTEX, &src)
                    .ok()
                    .and_then(|shader| {
                        let (Some(wall_dim), Some(prev_mix), Some(wall_offset)) = (
                            gl.get_uniform_location(shader, "wallDim"),
                            gl.get_uniform_location(shader, "prevMix"),
                            gl.get_uniform_location(shader, "wallOffset"),
                        ) else {
                            gl.delete_program(shader);
                            return None;
                        };
                        let previous = gl.get_parameter_program(glow::CURRENT_PROGRAM);
                        gl.use_program(Some(shader));
                        for (name, unit) in [("artwork", 0), ("prevArtwork", 2)] {
                            if let Some(loc) = gl.get_uniform_location(shader, name) {
                                gl.uniform_1_i32(Some(&loc), unit);
                            }
                        }
                        gl.use_program(previous);
                        Some(SlideCrossProgram {
                            shader,
                            wall_dim,
                            prev_mix,
                            wall_offset,
                        })
                    })
            };
            let soft_only = SoftProgram::new(gl, "WALL_SOFT_ONLY");
            let soft_mix = SoftProgram::new(gl, "WALL_SOFT_MIX");
            let entrance_prog = {
                let src = FRAG.replacen("#version 100", "#version 100\n#define WALL_ENTRANCE", 1);
                shared::link_program(gl, VERTEX, &src)
                    .ok()
                    .and_then(|shader| {
                        let previous = gl.get_parameter_program(glow::CURRENT_PROGRAM);
                        gl.use_program(Some(shader));
                        if let Some(loc) = gl.get_uniform_location(shader, "artwork") {
                            gl.uniform_1_i32(Some(&loc), 0);
                        }
                        gl.use_program(previous);
                        let (Some(wall_dim), Some(entrance), Some(mist_params)) = (
                            gl.get_uniform_location(shader, "wallDim"),
                            gl.get_uniform_location(shader, "entrance"),
                            gl.get_uniform_location(shader, "mistParams"),
                        ) else {
                            gl.delete_program(shader);
                            return None;
                        };
                        Some(EntranceProgram {
                            shader,
                            wall_dim,
                            entrance,
                            mist_params,
                        })
                    })
            };
            let cleanup = || {
                gl.delete_program(base);
                if let Some(c) = &clear {
                    gl.delete_program(c.shader);
                }
                if let Some(s) = &slide_tail {
                    gl.delete_program(s.shader);
                }
                if let Some(s) = &slide_cross {
                    gl.delete_program(s.shader);
                }
                if let Some(s) = &soft_only {
                    gl.delete_program(s.shader);
                }
                if let Some(s) = &soft_mix {
                    gl.delete_program(s.shader);
                }
                if let Some(e) = &entrance_prog {
                    gl.delete_program(e.shader);
                }
            };
            let triangle = make_triangle(gl).inspect_err(|_| cleanup())?;
            let dummy = shared::rgba_texture(gl, 1, 1, Some(&DUMMY_ART), glow::RGBA).inspect_err(
                |_| {
                    gl.delete_buffer(triangle);
                    cleanup();
                },
            )?;
            let previous = gl.get_parameter_program(glow::CURRENT_PROGRAM);
            gl.use_program(Some(base));
            for (name, unit) in [
                ("artwork", 0),
                ("softArtwork", 1),
                ("prevArtwork", 2),
                ("prevSoftArtwork", 3),
            ] {
                if let Some(loc) = gl.get_uniform_location(base, name) {
                    gl.uniform_1_i32(Some(&loc), unit);
                }
            }
            gl.use_program(previous);
            let discard_fb = if gl
                .supported_extensions()
                .contains("GL_EXT_discard_framebuffer")
            {
                let ptr = shared::egl_get_proc_address(c"glDiscardFramebufferEXT".as_ptr());
                (!ptr.is_null()).then(|| std::mem::transmute::<*const c_void, DiscardFramebuffer>(ptr))
            } else {
                None
            };
            Ok(Self {
                base,
                clear,
                slide_tail,
                slide_cross,
                soft_only,
                soft_mix,
                entrance_prog,
                triangle,
                dummy,
                discard_fb,
                wall_dim: gl.get_uniform_location(base, "wallDim"),
                prev_mix: gl.get_uniform_location(base, "prevMix"),
                wall_offset: gl.get_uniform_location(base, "wallOffset"),
                dim_color: gl.get_uniform_location(base, "dimColor"),
                entrance: gl.get_uniform_location(base, "entrance"),
                lower: gl.get_uniform_location(base, "lower"),
                scene: gl.get_uniform_location(base, "scene"),
                layer: gl.get_uniform_location(base, "layer"),
            })
        }
    }

    pub(in crate::android::glass) fn release(self, gl: &Context) {
        unsafe {
            gl.delete_texture(self.dummy);
            gl.delete_buffer(self.triangle);
            gl.delete_program(self.base);
            if let Some(c) = self.clear {
                gl.delete_program(c.shader);
            }
            if let Some(s) = self.slide_tail {
                gl.delete_program(s.shader);
            }
            if let Some(s) = self.slide_cross {
                gl.delete_program(s.shader);
            }
            if let Some(s) = self.soft_only {
                gl.delete_program(s.shader);
            }
            if let Some(s) = self.soft_mix {
                gl.delete_program(s.shader);
            }
            if let Some(e) = self.entrance_prog {
                gl.delete_program(e.shader);
            }
        }
    }

    pub(in crate::android::glass) fn draw(
        &self,
        wall: &BasicWall,
        ui: &Launcher,
        s: Scene,
        clip: Option<[i32; 4]>,
    ) -> Result<(), String> {
        let [w, h] = s.size;
        if w <= 0 || h <= 0 {
            return Ok(());
        }
        let gl = &wall.gl;
        let soft = ui.get_backdrop_soft().clamp(0., 1.);
        let softness = s.softness.max(soft);
        let wall_dim = s.wall_dim;
        let prev_wall_dim = s.prev_mix[1];
        let static_tex =
            s.entrance == 1. && s.tint_art[3] == 1. && s.prev_mix[0] == 0. && s.wall_offset[0] == 0.;
        let sharp_slide = s.entrance == 1. && s.tint_art[3] == 1. && softness == 0. && s.dimming == 0.;
        let dim_rgb = s.dim_color();
        render_pass_target::<4>(gl, self.triangle, None, || unsafe {
            gl.viewport(0, 0, w, h);
            if static_tex && softness == 0. && s.dimming == 0. && let Some(clear) = &self.clear {
                gl.use_program(Some(clear.shader));
                gl.active_texture(glow::TEXTURE0);
                gl.bind_texture(glow::TEXTURE_2D, wall.texture.or(Some(self.dummy)));
                gl.uniform_1_f32(Some(&clear.wall_dim), wall_dim);
            } else if s.entrance < 1.
                && s.tint_art[3] == 1.
                && s.prev_mix[0] == 0.
                && s.wall_offset[0] == 0.
                && softness == 0.
                && s.dimming == 0.
                && let Some(p) = &self.entrance_prog
            {
                // Single-tap zoomed wallpaper + upper-screen entrance mist in one opaque pass.
                let mist_alpha = if ui.get_entrance_veil_in_shader() {
                    (1. - s.entrance) * 0.84
                } else {
                    0.
                };
                let split_y = ui.get_entrance_mist_split().clamp(0., 1.);
                let is_light = if s.light { 1. } else { 0. };
                gl.use_program(Some(p.shader));
                gl.active_texture(glow::TEXTURE0);
                gl.bind_texture(glow::TEXTURE_2D, wall.texture.or(Some(self.dummy)));
                gl.uniform_1_f32(Some(&p.wall_dim), wall_dim);
                gl.uniform_1_f32(Some(&p.entrance), s.entrance);
                gl.uniform_3_f32(Some(&p.mist_params), mist_alpha, split_y, is_light);
            } else if sharp_slide
                && s.prev_mix[0] == 0.
                && s.wall_offset[0] != 0.
                && let Some(p) = &self.slide_tail
            {
                gl.use_program(Some(p.shader));
                gl.active_texture(glow::TEXTURE0);
                gl.bind_texture(glow::TEXTURE_2D, wall.texture.or(Some(self.dummy)));
                gl.uniform_1_f32(Some(&p.wall_dim), wall_dim);
                gl.uniform_2_f32(Some(&p.wall_offset), s.wall_offset[0], s.wall_offset[1]);
            } else if sharp_slide
                && s.prev_mix[0] >= 0.9999
                && wall.prev_texture.is_some()
                && s.wall_offset[1] == 0.
                && let Some(clear) = &self.clear
            {
                // Frame 0 of TexToTex is 100% previous texture: draw prev_texture alone so
                // the freshly uploaded 1080p wall.texture never stalls Frame 0 on Mali-470.
                gl.use_program(Some(clear.shader));
                gl.active_texture(glow::TEXTURE0);
                gl.bind_texture(glow::TEXTURE_2D, wall.prev_texture);
                gl.uniform_1_f32(Some(&clear.wall_dim), prev_wall_dim);
            } else if sharp_slide
                && s.prev_mix[0] >= 0.9999
                && wall.prev_texture.is_some()
                && let Some(p) = &self.slide_tail
            {
                gl.use_program(Some(p.shader));
                gl.active_texture(glow::TEXTURE0);
                gl.bind_texture(glow::TEXTURE_2D, wall.prev_texture);
                gl.uniform_1_f32(Some(&p.wall_dim), prev_wall_dim);
                gl.uniform_2_f32(Some(&p.wall_offset), s.wall_offset[1], 0.);
            } else if sharp_slide && s.prev_mix[0] > 0. && let Some(p) = &self.slide_cross {
                gl.use_program(Some(p.shader));
                gl.active_texture(glow::TEXTURE0);
                gl.bind_texture(glow::TEXTURE_2D, wall.texture.or(Some(self.dummy)));
                gl.active_texture(glow::TEXTURE2);
                gl.bind_texture(glow::TEXTURE_2D, wall.prev_texture.or(Some(self.dummy)));
                gl.active_texture(glow::TEXTURE0);
                gl.uniform_1_f32(Some(&p.wall_dim), wall_dim);
                gl.uniform_2_f32(Some(&p.prev_mix), s.prev_mix[0], prev_wall_dim);
                gl.uniform_2_f32(Some(&p.wall_offset), s.wall_offset[0], s.wall_offset[1]);
            } else if static_tex && softness >= 0.999 && let Some(p) = &self.soft_only {
                // Zero 1080p reads when fully softened (grid rows > 0 & zoom p >= 0.32).
                gl.use_program(Some(p.shader));
                gl.active_texture(glow::TEXTURE1);
                gl.bind_texture(
                    glow::TEXTURE_2D,
                    wall.soft_texture.or(wall.texture).or(Some(self.dummy)),
                );
                gl.active_texture(glow::TEXTURE0);
                gl.uniform_1_f32(Some(&p.wall_dim), wall_dim);
                gl.uniform_3_f32_slice(Some(&p.dim_color), &dim_rgb);
                gl.uniform_2_f32(Some(&p.layer), softness, s.dimming);
            } else if static_tex && let Some(p) = &self.soft_mix {
                // Lightweight 2-tap mix during dock-lift/descend and early zoom.
                gl.use_program(Some(p.shader));
                gl.active_texture(glow::TEXTURE1);
                gl.bind_texture(
                    glow::TEXTURE_2D,
                    wall.soft_texture.or(wall.texture).or(Some(self.dummy)),
                );
                gl.active_texture(glow::TEXTURE0);
                gl.bind_texture(glow::TEXTURE_2D, wall.texture.or(Some(self.dummy)));
                gl.uniform_1_f32(Some(&p.wall_dim), wall_dim);
                gl.uniform_3_f32_slice(Some(&p.dim_color), &dim_rgb);
                gl.uniform_2_f32(Some(&p.layer), softness, s.dimming);
            } else {
                gl.use_program(Some(self.base));
                let binds = [
                    wall.texture,
                    wall.soft_texture.or(wall.texture),
                    wall.prev_texture,
                    wall.prev_soft_texture.or(wall.prev_texture),
                ];
                for (i, tex) in binds.into_iter().enumerate() {
                    gl.active_texture(glow::TEXTURE0 + i as u32);
                    gl.bind_texture(glow::TEXTURE_2D, tex.or(Some(self.dummy)));
                }
                gl.active_texture(glow::TEXTURE0);
                gl.uniform_1_f32(self.wall_dim.as_ref(), wall_dim);
                gl.uniform_2_f32(self.prev_mix.as_ref(), s.prev_mix[0], prev_wall_dim);
                gl.uniform_2_f32(self.wall_offset.as_ref(), s.wall_offset[0], s.wall_offset[1]);
                gl.uniform_3_f32_slice(self.dim_color.as_ref(), &dim_rgb);
                gl.uniform_1_f32(self.entrance.as_ref(), s.entrance);
                gl.uniform_3_f32_slice(self.lower.as_ref(), &s.lower);
                gl.uniform_4_f32_slice(self.scene.as_ref(), &s.tint_art);
                gl.uniform_2_f32(self.layer.as_ref(), softness, s.dimming);
            }
            if let Some([x, y, cw, ch]) = clip {
                let mut old = [0; 4];
                gl.get_parameter_i32_slice(glow::SCISSOR_BOX, &mut old);
                gl.enable(glow::SCISSOR_TEST);
                gl.scissor(x, y, cw, ch);
                gl.draw_arrays(glow::TRIANGLES, 0, 3);
                gl.scissor(old[0], old[1], old[2], old[3]);
                gl.disable(glow::SCISSOR_TEST);
            } else {
                if let Some(discard) = self.discard_fb {
                    discard(glow::FRAMEBUFFER, 1, &GL_COLOR_EXT);
                }
                gl.draw_arrays(glow::TRIANGLES, 0, 3);
            }
            Ok(())
        })
    }
}
