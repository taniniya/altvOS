use super::*;

const FLIP_FRAG: &str = r#"#version 100
precision mediump float;
varying mediump vec2 uv;
uniform sampler2D src;
void main() {
    gl_FragColor = texture2D(src, vec2(uv.x, 1.0 - uv.y));
}
"#;

pub(in crate::android::glass) struct HomeSnap {
    prog: glow::Program,
    triangle: glow::Buffer,
    fbo: glow::Framebuffer,
    copy: glow::Texture,
    output: glow::Texture,
    output_rgba: bool,
    output_sized: bool,
    pub(in crate::android::glass) valid: bool,
    pub(in crate::android::glass) persist: bool,
}

impl HomeSnap {
    pub(in crate::android::glass) fn new(gl: &Context) -> Result<Self, String> {
        unsafe {
            let prog = shared::link_program(gl, VERTEX, FLIP_FRAG)?;
            let mut buffer = None;
            let mut fbo = None;
            let mut textures = Vec::new();
            let result = (|| {
                let prev_prog = gl.get_parameter_program(glow::CURRENT_PROGRAM);
                gl.use_program(Some(prog));
                if let Some(loc) = gl.get_uniform_location(prog, "src") {
                    gl.uniform_1_i32(Some(&loc), 0);
                }
                gl.use_program(prev_prog);

                let triangle = make_triangle(gl)?;
                buffer = Some(triangle);
                let target = gl.create_framebuffer()?;
                fbo = Some(target);
                let copy = shared::rgba_texture(gl, 1, 1, None, glow::RGBA)?;
                textures.push(copy);
                let output = shared::rgba_texture(gl, 1, 1, None, glow::RGBA)?;
                textures.push(output);
                Ok(Self {
                    prog,
                    triangle,
                    fbo: target,
                    copy,
                    output,
                    output_rgba: true,
                    output_sized: false,
                    valid: false,
                    persist: false,
                })
            })();
            if result.is_err() {
                for t in textures {
                    gl.delete_texture(t);
                }
                if let Some(b) = buffer {
                    gl.delete_buffer(b);
                }
                if let Some(f) = fbo {
                    gl.delete_framebuffer(f);
                }
                gl.delete_program(prog);
            }
            result
        }
    }

    fn ensure_output(&mut self, gl: &Context) -> Result<(), String> {
        if self.output_sized {
            return Ok(());
        }
        unsafe {
            let old_fbo = gl.get_parameter_framebuffer(glow::FRAMEBUFFER_BINDING);
            let old_tex = gl.get_parameter_texture(glow::TEXTURE_BINDING_2D);
            let old_align = gl.get_parameter_i32(glow::UNPACK_ALIGNMENT);
            gl.bind_texture(glow::TEXTURE_2D, Some(self.output));
            gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 2);
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::RGB as i32,
                HOME_SNAP_W,
                HOME_SNAP_H,
                0,
                glow::RGB,
                glow::UNSIGNED_SHORT_5_6_5,
                glow::PixelUnpackData::Slice(None),
            );
            gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, old_align);
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.fbo));
            gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(self.output),
                0,
            );
            if gl.check_framebuffer_status(glow::FRAMEBUFFER) == glow::FRAMEBUFFER_COMPLETE {
                self.output_rgba = false;
            } else {
                gl.tex_image_2d(
                    glow::TEXTURE_2D,
                    0,
                    glow::RGBA as i32,
                    HOME_SNAP_W,
                    HOME_SNAP_H,
                    0,
                    glow::RGBA,
                    glow::UNSIGNED_BYTE,
                    glow::PixelUnpackData::Slice(None),
                );
                if gl.check_framebuffer_status(glow::FRAMEBUFFER) != glow::FRAMEBUFFER_COMPLETE {
                    gl.bind_texture(glow::TEXTURE_2D, old_tex);
                    gl.bind_framebuffer(glow::FRAMEBUFFER, old_fbo);
                    return Err("Incomplete ES2 Home capture FBO".into());
                }
                self.output_rgba = true;
            }
            gl.bind_texture(glow::TEXTURE_2D, old_tex);
            gl.bind_framebuffer(glow::FRAMEBUFFER, old_fbo);
        }
        self.output_sized = true;
        Ok(())
    }

    /// Shrink the 960×540 snapshot texture back to 1×1 while keeping the compiled
    /// program, FBO, and triangle buffer warm so App Switcher never recompiles shaders.
    pub(in crate::android::glass) fn park(&mut self, gl: &Context, ui: &Launcher) {
        if self.output_sized || self.valid {
            ui.set_switcher_home_preview(Image::default());
            shared::shrink_texture_1x1(gl, self.output);
            self.output_sized = false;
            self.valid = false;
            self.persist = false;
        }
    }

    pub(in crate::android::glass) fn capture(
        &mut self,
        gl: &Context,
        ui: &Launcher,
        publish_to_ui: bool,
    ) -> Result<(), String> {
        let size = ui.window().size();
        let [w, h] = [size.width as i32, size.height as i32];
        if w <= 0 || h <= 0 {
            return Err("Empty viewport for ES2 Home capture".into());
        }
        self.ensure_output(gl)?;
        unsafe {
            let old_fbo = gl.get_parameter_framebuffer(glow::FRAMEBUFFER_BINDING);
            let old_unit = gl.get_parameter_i32(glow::ACTIVE_TEXTURE);
            gl.active_texture(glow::TEXTURE0);
            let old_tex = gl.get_parameter_texture(glow::TEXTURE_BINDING_2D);

            while gl.get_error() != glow::NO_ERROR {}
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            gl.bind_texture(glow::TEXTURE_2D, Some(self.copy));
            gl.copy_tex_image_2d(glow::TEXTURE_2D, 0, glow::RGB, 0, 0, w, h, 0);
            let copy_err = gl.get_error();

            gl.bind_texture(glow::TEXTURE_2D, old_tex);
            gl.active_texture(old_unit as u32);
            gl.bind_framebuffer(glow::FRAMEBUFFER, old_fbo);
            if copy_err != glow::NO_ERROR {
                return Err(format!("ES2 Home glCopyTexImage2D failed: {copy_err:#x}"));
            }
        }

        render_pass::<1>(gl, self.triangle, self.fbo, || unsafe {
            gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(self.output),
                0,
            );
            if gl.check_framebuffer_status(glow::FRAMEBUFFER) != glow::FRAMEBUFFER_COMPLETE {
                return Err("Incomplete ES2 Home capture FBO".into());
            }
            gl.viewport(0, 0, HOME_SNAP_W, HOME_SNAP_H);
            gl.use_program(Some(self.prog));
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(self.copy));
            gl.draw_arrays(glow::TRIANGLES, 0, 3);

            // Release transient full-screen copy immediately to keep ES2 RAM lean.
            shared::shrink_texture_1x1(gl, self.copy);
            Ok(())
        })?;

        self.valid = true;
        self.persist = true;
        if publish_to_ui {
            let image = shared::borrow_wall(
                self.output,
                [HOME_SNAP_W as u32, HOME_SNAP_H as u32],
                self.output_rgba,
            );
            ui.set_switcher_home_preview(image);
        }
        Ok(())
    }

    pub(in crate::android::glass) fn persist(&mut self, gl: &Context, android: &Arc<Android>) {
        if !self.valid || !self.persist {
            return;
        }
        self.persist = false;
        let mut rgba = vec![0u8; (HOME_SNAP_W * HOME_SNAP_H * 4) as usize];
        unsafe {
            let old_fbo = gl.get_parameter_framebuffer(glow::FRAMEBUFFER_BINDING);
            let old_pack = gl.get_parameter_i32(glow::PACK_ALIGNMENT);
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.fbo));
            gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(self.output),
                0,
            );
            gl.pixel_store_i32(glow::PACK_ALIGNMENT, 4);
            gl.read_pixels(
                0,
                0,
                HOME_SNAP_W,
                HOME_SNAP_H,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelPackData::Slice(Some(&mut rgba)),
            );
            gl.pixel_store_i32(glow::PACK_ALIGNMENT, old_pack);
            gl.bind_framebuffer(glow::FRAMEBUFFER, old_fbo);
        }
        shared::spawn_save_home_snapshot(android.clone(), HOME_SNAP_W, HOME_SNAP_H, rgba);
    }

    pub(in crate::android::glass) fn release(self, gl: &Context) {
        unsafe {
            gl.delete_texture(self.copy);
            gl.delete_texture(self.output);
            gl.delete_framebuffer(self.fbo);
            gl.delete_buffer(self.triangle);
            gl.delete_program(self.prog);
        }
    }
}
