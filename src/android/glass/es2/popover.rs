use super::*;

const BLUR_FRAG: &str = include_str!("../../../../ui/menu-blur-es2.frag");
const CARD_FRAG: &str = include_str!("../../../../ui/popover-glass-es2.frag");
const COPY_SIZE: i32 = POP_COPY_ES2;
const BLUR_SIZE: i32 = POP_BLUR_ES2;
const CARD_W: i32 = POP_CARD_W;
const CARD_H: i32 = POP_CARD_H;

struct PopoverTargets {
    raw: glow::Texture,
    tmp: glow::Texture,
    blur: glow::Texture,
    card: glow::Texture,
}

impl PopoverTargets {
    fn new(gl: &Context) -> Result<Self, String> {
        let mut textures = Vec::with_capacity(4);
        let result = (|| {
            let mut make = |w, h| {
                let t = shared::rgba_texture(gl, w, h, None, glow::RGBA)?;
                textures.push(t);
                Ok::<_, String>(t)
            };
            Ok(Self {
                raw: make(BLUR_SIZE, BLUR_SIZE)?,
                tmp: make(BLUR_SIZE, BLUR_SIZE)?,
                blur: make(BLUR_SIZE, BLUR_SIZE)?,
                card: make(CARD_W, CARD_H)?,
            })
        })();
        if result.is_err() {
            for t in textures {
                unsafe { gl.delete_texture(t) };
            }
        }
        result
    }

    fn release(self, gl: &Context) {
        unsafe {
            for t in [self.raw, self.tmp, self.blur, self.card] {
                gl.delete_texture(t);
            }
        }
    }
}

pub(in crate::android::glass) struct Popover {
    blur_prog: glow::Program,
    step_dir: glow::UniformLocation,
    card_prog: glow::Program,
    rect_loc: glow::UniformLocation,
    patch_loc: glow::UniformLocation,
    params_loc: glow::UniformLocation,
    triangle: glow::Buffer,
    target: glow::Framebuffer,
    copy: glow::Texture,
    targets: Option<PopoverTargets>,
    patch_rect: [f32; 4],
    pub(in crate::android::glass) captured: bool,
    last_key: Option<PopoverKey>,
}

impl Popover {
    pub(in crate::android::glass) fn new(gl: &Context) -> Result<Self, String> {
        unsafe {
            let blur_prog = shared::link_program(gl, VERTEX, BLUR_FRAG)?;
            let card_prog = shared::link_program(gl, VERTEX, CARD_FRAG)
                .inspect_err(|_| gl.delete_program(blur_prog))?;
            let mut buffer = None;
            let mut framebuffer = None;
            let mut copy_tex = None;
            let result = (|| {
                let loc = |p, name| {
                    gl.get_uniform_location(p, name)
                        .ok_or_else(|| format!("Missing ES2 popover uniform {name}"))
                };
                let step_dir = loc(blur_prog, "step_dir")?;
                let rect_loc = loc(card_prog, "rect")?;
                let patch_loc = loc(card_prog, "patchRect")?;
                let params_loc = loc(card_prog, "params")?;
                let blur_sampler = loc(card_prog, "blurTex")?;
                let raw_sampler = loc(card_prog, "rawTex")?;
                let prev = gl.get_parameter_program(glow::CURRENT_PROGRAM);
                gl.use_program(Some(card_prog));
                gl.uniform_1_i32(Some(&blur_sampler), 0);
                gl.uniform_1_i32(Some(&raw_sampler), 1);
                gl.use_program(prev);

                let triangle = make_triangle(gl)?;
                buffer = Some(triangle);
                let target = gl.create_framebuffer()?;
                framebuffer = Some(target);
                let copy = shared::rgba_texture(gl, 1, 1, None, glow::RGBA)?;
                copy_tex = Some(copy);
                Ok(Self {
                    blur_prog,
                    step_dir,
                    card_prog,
                    rect_loc,
                    patch_loc,
                    params_loc,
                    triangle,
                    target,
                    copy,
                    targets: None,
                    patch_rect: [0., 0., 1., 1.],
                    captured: false,
                    last_key: None,
                })
            })();
            if result.is_err() {
                if let Some(t) = copy_tex {
                    gl.delete_texture(t);
                }
                if let Some(b) = buffer {
                    gl.delete_buffer(b);
                }
                if let Some(f) = framebuffer {
                    gl.delete_framebuffer(f);
                }
                gl.delete_program(card_prog);
                gl.delete_program(blur_prog);
            }
            result
        }
    }

    pub(in crate::android::glass) fn release(mut self, gl: &Context) {
        if let Some(targets) = self.targets.take() {
            targets.release(gl);
        }
        unsafe {
            gl.delete_texture(self.copy);
            gl.delete_framebuffer(self.target);
            gl.delete_buffer(self.triangle);
            gl.delete_program(self.card_prog);
            gl.delete_program(self.blur_prog);
        }
    }

    pub(in crate::android::glass) fn capture(
        &mut self,
        gl: &Context,
        ui: &Launcher,
    ) -> Result<(), String> {
        let size = ui.window().size();
        let [w, h] = [size.width as i32, size.height as i32];
        if w < COPY_SIZE || h < COPY_SIZE {
            return Err("Viewport smaller than ES2 popover capture patch".into());
        }
        if self.targets.is_none() {
            self.targets = Some(PopoverTargets::new(gl)?);
        }
        let targets = self.targets.as_ref().unwrap();

        let full_x = ui.get_menu_full_box_x() * w as f32;
        let full_y = ui.get_menu_full_box_y() * h as f32;
        let full_w = ui.get_menu_full_box_w() * w as f32;
        let full_h = ui.get_menu_full_box_h() * h as f32;
        let from_bottom = ui.get_menu_anchored_bottom();

        let patch_x = ((full_x + full_w * 0.5 - COPY_SIZE as f32 * 0.5).round() as i32)
            .clamp(0, w - COPY_SIZE);
        let patch_y_top = if from_bottom {
            ((full_y + full_h + 24. - COPY_SIZE as f32).round() as i32).clamp(0, h - COPY_SIZE)
        } else {
            ((full_y - 24.).round() as i32).clamp(0, h - COPY_SIZE)
        };
        let patch_y_gl = h - (patch_y_top + COPY_SIZE);
        self.patch_rect = [
            patch_x as f32 / w as f32,
            patch_y_top as f32 / h as f32,
            COPY_SIZE as f32 / w as f32,
            COPY_SIZE as f32 / h as f32,
        ];

        // Core GLES 2.0 GL_RGB works on both RGB565/RGB888 and RGBA8888 surfaces.
        unsafe {
            let old_fbo = gl.get_parameter_framebuffer(glow::FRAMEBUFFER_BINDING);
            let old_unit = gl.get_parameter_i32(glow::ACTIVE_TEXTURE);
            gl.active_texture(glow::TEXTURE0);
            let old_tex = gl.get_parameter_texture(glow::TEXTURE_BINDING_2D);

            while gl.get_error() != glow::NO_ERROR {}
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            gl.bind_texture(glow::TEXTURE_2D, Some(self.copy));
            gl.copy_tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::RGB,
                patch_x,
                patch_y_gl,
                COPY_SIZE,
                COPY_SIZE,
                0,
            );
            let copy_err = gl.get_error();

            gl.bind_texture(glow::TEXTURE_2D, old_tex);
            gl.active_texture(old_unit as u32);
            gl.bind_framebuffer(glow::FRAMEBUFFER, old_fbo);
            if copy_err != glow::NO_ERROR {
                return Err(format!("glCopyTexImage2D(GL_RGB) failed: {copy_err:#x}"));
            }
        }

        let result = render_pass::<2>(gl, self.triangle, self.target, || unsafe {
            gl.viewport(0, 0, BLUR_SIZE, BLUR_SIZE);
            gl.use_program(Some(self.blur_prog));
            gl.active_texture(glow::TEXTURE0);

            gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(targets.raw),
                0,
            );
            if gl.check_framebuffer_status(glow::FRAMEBUFFER) != glow::FRAMEBUFFER_COMPLETE {
                return Err("Incomplete ES2 popover framebuffer".into());
            }
            gl.bind_texture(glow::TEXTURE_2D, Some(self.copy));
            gl.uniform_2_f32(
                Some(&self.step_dir),
                0.65 / COPY_SIZE as f32,
                0.65 / COPY_SIZE as f32,
            );
            gl.draw_arrays(glow::TRIANGLES, 0, 3);

            let passes = [
                (targets.raw, targets.tmp, 1.2 / BLUR_SIZE as f32, 0.0),
                (targets.tmp, targets.blur, 0.0, 1.2 / BLUR_SIZE as f32),
                (targets.blur, targets.tmp, 1.9 / BLUR_SIZE as f32, 0.0),
                (targets.tmp, targets.blur, 0.0, 1.9 / BLUR_SIZE as f32),
            ];
            for (src, dst, sx, sy) in passes {
                gl.framebuffer_texture_2d(
                    glow::FRAMEBUFFER,
                    glow::COLOR_ATTACHMENT0,
                    glow::TEXTURE_2D,
                    Some(dst),
                    0,
                );
                gl.bind_texture(glow::TEXTURE_2D, Some(src));
                gl.uniform_2_f32(Some(&self.step_dir), sx, sy);
                gl.draw_arrays(glow::TRIANGLES, 0, 3);
            }
            Ok(())
        });

        shared::shrink_texture_1x1(gl, self.copy);
        result?;
        self.last_key = None;
        self.captured = true;
        ui.set_menu_glass(shared::borrow_rgba(
            targets.card,
            [CARD_W as u32, CARD_H as u32],
        ));
        Ok(())
    }

    pub(in crate::android::glass) fn sync(&mut self, gl: &Context, ui: &Launcher) {
        if !self.captured || self.targets.is_none() {
            return;
        }
        let key = PopoverKey::from_ui(ui);
        if self.last_key == Some(key) {
            return;
        }
        let _ = render_pass::<2>(gl, self.triangle, self.target, || {
            unsafe { self.draw_card_inner(gl, ui) };
            Ok(())
        });
    }

    pub(in crate::android::glass) fn clear(&mut self, gl: &Context, ui: &Launcher) {
        if self.captured {
            self.captured = false;
            self.last_key = None;
            ui.set_menu_glass(Image::default());
        }
        if let Some(targets) = self.targets.take() {
            targets.release(gl);
        }
    }

    unsafe fn draw_card_inner(&mut self, gl: &Context, ui: &Launcher) {
        let Some(targets) = self.targets.as_ref() else {
            return;
        };
        let Some(p) = PopoverDrawParams::from_ui(ui) else {
            return;
        };
        unsafe {
            gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(targets.card),
                0,
            );
            gl.viewport(0, 0, CARD_W, CARD_H);
            gl.clear_color(0., 0., 0., 0.);
            gl.clear(glow::COLOR_BUFFER_BIT);
            gl.viewport(0, 0, p.glass_w, p.glass_h);
            gl.active_texture(glow::TEXTURE1);
            gl.bind_texture(glow::TEXTURE_2D, Some(targets.raw));
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(targets.blur));
            gl.use_program(Some(self.card_prog));
            gl.uniform_4_f32_slice(Some(&self.rect_loc), &p.rect);
            gl.uniform_4_f32_slice(Some(&self.patch_loc), &self.patch_rect);
            gl.uniform_4_f32(
                Some(&self.params_loc),
                p.aspect,
                p.radius,
                p.light,
                1.0 / p.glass_h as f32,
            );
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
        }
        self.last_key = Some(PopoverKey::from_ui(ui));
    }
}
