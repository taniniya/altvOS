use super::*;

const BLUR_FRAG: &str = include_str!("../../../../ui/menu-blur-es2.frag");
const CARD_FRAG: &str = include_str!("../../../../ui/popover-glass-es2.frag");
const COPY_SIZE: i32 = 512;
const BLUR_SIZE: i32 = 128;
const CARD_W: i32 = 512;
const CARD_H: i32 = 384;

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
    raw: glow::Texture,
    tmp: glow::Texture,
    blur: glow::Texture,
    card: glow::Texture,
    patch_rect: [f32; 4],
    pub(in crate::android::glass) captured: bool,
    last_key: Option<([i32; 7], bool)>,
}

impl Popover {
    pub(in crate::android::glass) fn new(gl: &Context) -> Result<Self, String> {
        unsafe {
            let blur_prog = link_program(gl, VERTEX, BLUR_FRAG)?;
            let card_prog = link_program(gl, VERTEX, CARD_FRAG)
                .inspect_err(|_| gl.delete_program(blur_prog))?;
            let mut buffer = None;
            let mut framebuffer = None;
            let mut textures = Vec::new();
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
                let mut allocate = |w, h| {
                    let t = rgba_texture(gl, w, h, None, glow::RGBA)?;
                    textures.push(t);
                    Ok::<_, String>(t)
                };
                // `copy` starts at 1x1 and only allocates 512x512 transiently during capture.
                let copy = allocate(1, 1)?;
                let raw = allocate(BLUR_SIZE, BLUR_SIZE)?;
                let tmp = allocate(BLUR_SIZE, BLUR_SIZE)?;
                let blur = allocate(BLUR_SIZE, BLUR_SIZE)?;
                let card = allocate(CARD_W, CARD_H)?;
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
                    raw,
                    tmp,
                    blur,
                    card,
                    patch_rect: [0., 0., 1., 1.],
                    captured: false,
                    last_key: None,
                })
            })();
            if result.is_err() {
                for t in textures {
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

    pub(in crate::android::glass) fn release(self, gl: &Context) {
        unsafe {
            for t in [self.copy, self.raw, self.tmp, self.blur, self.card] {
                gl.delete_texture(t);
            }
            gl.delete_framebuffer(self.target);
            gl.delete_buffer(self.triangle);
            gl.delete_program(self.card_prog);
            gl.delete_program(self.blur_prog);
        }
    }

    fn key(ui: &Launcher) -> ([i32; 7], bool) {
        let q = |v: f32| (v * 10000.).round() as i32;
        (
            [
                q(ui.get_menu_box_x()),
                q(ui.get_menu_box_y()),
                q(ui.get_menu_box_w()),
                q(ui.get_menu_box_h()),
                q(ui.get_menu_box_r()),
                ui.get_menu_glass_w(),
                ui.get_menu_glass_h(),
            ],
            ui.get_light_theme(),
        )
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

        // Center the 512x512 capture patch around the full settled menu rect, leaving
        // vertical headroom for up to 6-row "Move to..." submenus without re-capturing.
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

        // 1. Copy 512x512 live backbuffer patch directly on GPU via core GLES 2.0.
        // Use GL_RGB (spec Table 3.9: valid on both RGB565/RGB888 and RGBA8888 surfaces;
        // GL_RGBA fails with GL_INVALID_OPERATION when the EGL window has no alpha channel).
        unsafe {
            let old_fbo = gl.get_parameter_framebuffer(glow::FRAMEBUFFER_BINDING);
            let old_unit = gl.get_parameter_i32(glow::ACTIVE_TEXTURE);
            gl.active_texture(glow::TEXTURE0);
            let old_tex = gl.get_parameter_texture(glow::TEXTURE_BINDING_2D);

            // Drain any stale error before our copy call.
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

        // 2. Downsample 512->128 (`raw`), run 3-round separable blur (`blur`), render `card`.
        let result = render_pass::<2>(gl, self.triangle, self.target, || unsafe {
            gl.viewport(0, 0, BLUR_SIZE, BLUR_SIZE);
            gl.use_program(Some(self.blur_prog));
            gl.active_texture(glow::TEXTURE0);

            // Downsample 512x512 -> 128x128 (`raw`) with light anti-alias pre-filter.
            gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(self.raw),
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

            // Two light separable passes at 128x128 (4px/texel) match ES 3's single
            // 1.12x pass at 240x135 (8px/texel) -> ~12.5px radius, keeping banners distinct.
            let passes = [
                (self.raw, self.tmp, 1.2 / BLUR_SIZE as f32, 0.0),
                (self.tmp, self.blur, 0.0, 1.2 / BLUR_SIZE as f32),
                (self.blur, self.tmp, 1.9 / BLUR_SIZE as f32, 0.0),
                (self.tmp, self.blur, 0.0, 1.9 / BLUR_SIZE as f32),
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

            // Release the transient 512x512 copy storage immediately to keep Mali-450 RAM lean.
            gl.bind_texture(glow::TEXTURE_2D, Some(self.copy));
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
            Ok(())
        });

        result?;
        // The first visible geometry is shaded in next BeforeRendering via sync().
        self.last_key = None;
        self.captured = true;
        let image = unsafe {
            BorrowedOpenGLTextureBuilder::new_gl_2d_rgba_texture(
                self.card.0,
                [CARD_W as u32, CARD_H as u32].into(),
            )
            .build()
        };
        ui.set_menu_glass(image);
        Ok(())
    }

    pub(in crate::android::glass) fn sync(&mut self, gl: &Context, ui: &Launcher) {
        if !self.captured {
            return;
        }
        let key = Self::key(ui);
        if self.last_key == Some(key) {
            return;
        }
        let _ = render_pass::<2>(gl, self.triangle, self.target, || {
            unsafe { self.draw_card_inner(gl, ui) };
            Ok(())
        });
    }

    pub(in crate::android::glass) fn clear(&mut self, ui: &Launcher) {
        if self.captured {
            self.captured = false;
            self.last_key = None;
            ui.set_menu_glass(Image::default());
        }
    }

    unsafe fn draw_card_inner(&mut self, gl: &Context, ui: &Launcher) {
        let size = ui.window().size();
        let rw = ui.get_menu_box_w();
        let rh = ui.get_menu_box_h();
        if rw <= 0. || rh <= 0. || size.width == 0 || size.height == 0 {
            return;
        }
        let rx = ui.get_menu_box_x();
        let ry = ui.get_menu_box_y();
        let rr = ui.get_menu_box_r();
        let gw = ui.get_menu_glass_w().clamp(1, CARD_W);
        let gh = ui.get_menu_glass_h().clamp(1, CARD_H);
        let aspect = (rw * size.width as f32) / (rh * size.height as f32).max(1.);
        let light = if ui.get_light_theme() { 1. } else { 0. };
        unsafe {
            gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(self.card),
                0,
            );
            // Clear the backing texture so linear filtering beyond the live subrectangle
            // samples transparent zero, then shade only the live display-resolution rect.
            gl.viewport(0, 0, CARD_W, CARD_H);
            gl.clear_color(0., 0., 0., 0.);
            gl.clear(glow::COLOR_BUFFER_BIT);
            gl.viewport(0, 0, gw, gh);
            gl.active_texture(glow::TEXTURE1);
            gl.bind_texture(glow::TEXTURE_2D, Some(self.raw));
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(self.blur));
            gl.use_program(Some(self.card_prog));
            gl.uniform_4_f32(Some(&self.rect_loc), rx, ry, rw, rh);
            gl.uniform_4_f32_slice(Some(&self.patch_loc), &self.patch_rect);
            gl.uniform_4_f32(Some(&self.params_loc), aspect, rr, light, 1.0 / gh as f32);
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
        }
        self.last_key = Some(Self::key(ui));
    }
}
