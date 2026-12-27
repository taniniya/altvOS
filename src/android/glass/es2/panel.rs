use super::*;

const FIELD_FRAG: &str = include_str!("../../../../ui/panel-field-es2.frag");
const BLUR_FRAG: &str = include_str!("../../../../ui/panel-blur-es2.frag");
const LENS_FRAG: &str = include_str!("../../../../ui/panel-es2.frag");
const SCALE: f32 = 100.;
const FIELD_SIZE: i32 = 256;
const BLUR_SIZE: i32 = 128;
const CONTROLS: [i32; 2] = [460, 580];
const CROP_OFFSET: i32 = 100;

#[derive(Clone, Copy, PartialEq)]
struct Layout {
    focus: i32,
    rows: Option<usize>,
    mask: [f32; 4],
}

pub(in crate::android::glass) struct Panel {
    background: glow::Program,
    blur_prog: glow::Program,
    lens: glow::Program,
    triangle: glow::Buffer,
    target: glow::Framebuffer,
    field: glow::Texture,
    blur_tmp: glow::Texture,
    backdrop: glow::Texture,
    output: Option<(glow::Texture, [i32; 2])>,
    art: glow::Texture,
    step_dir: glow::UniformLocation,
    mask_loc: glow::UniformLocation,
    rect: glow::UniformLocation,
    material: glow::UniformLocation,
    last: Option<(Scene, Option<Image>, Layout)>,
    backdrop_bound: bool,
}

impl Panel {
    pub(in crate::android::glass) fn new(gl: &Context) -> Result<Self, String> {
        unsafe {
            let background = link_program(gl, VERTEX, FIELD_FRAG)?;
            let blur_prog = link_program(gl, VERTEX, BLUR_FRAG)
                .inspect_err(|_| gl.delete_program(background))?;
            let lens = link_program(gl, VERTEX, LENS_FRAG).inspect_err(|_| {
                gl.delete_program(blur_prog);
                gl.delete_program(background);
            })?;
            let mut buffer = None;
            let mut framebuffer = None;
            let mut textures = Vec::new();
            let result = (|| {
                let loc = |p, name| {
                    gl.get_uniform_location(p, name)
                        .ok_or_else(|| format!("Missing panel uniform {name}"))
                };
                let art_sampler = loc(background, "artwork")?;
                let poster = loc(background, "poster")?;
                let blur_sampler = loc(lens, "blur")?;
                let previous = gl.get_parameter_program(glow::CURRENT_PROGRAM);
                gl.use_program(Some(background));
                gl.uniform_1_i32(Some(&art_sampler), 1);
                gl.uniform_1_i32(Some(&poster), 2);
                gl.use_program(Some(lens));
                gl.uniform_1_i32(Some(&blur_sampler), 1);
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
                Ok(Self {
                    background,
                    blur_prog,
                    lens,
                    triangle,
                    target,
                    field: allocate(FIELD_SIZE, FIELD_SIZE, None)?,
                    blur_tmp: allocate(BLUR_SIZE, BLUR_SIZE, None)?,
                    backdrop: allocate(BLUR_SIZE, BLUR_SIZE, None)?,
                    output: None,
                    art: allocate(1, 1, Some(&DUMMY_ART))?,
                    step_dir: loc(blur_prog, "step_dir")?,
                    mask_loc: loc(blur_prog, "mask")?,
                    rect: loc(lens, "rect")?,
                    material: loc(lens, "material")?,
                    last: None,
                    backdrop_bound: false,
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
                gl.delete_program(background);
                gl.delete_program(blur_prog);
                gl.delete_program(lens);
            }
            result
        }
    }

    pub(in crate::android::glass) fn clear_sheet(&mut self, gl: &Context, ui: &Launcher) {
        if let Some((sheet, _)) = self.output.take() {
            ui.set_es2_panel_ready(false);
            ui.set_panel_glass(Image::default());
            unsafe {
                gl.delete_texture(sheet);
            }
        }
    }

    pub(in crate::android::glass) fn release(self, gl: &Context) {
        unsafe {
            for t in [self.field, self.blur_tmp, self.backdrop, self.art]
                .into_iter()
                .chain(self.output.map(|(t, _)| t))
            {
                gl.delete_texture(t);
            }
            gl.delete_framebuffer(self.target);
            gl.delete_buffer(self.triangle);
            gl.delete_program(self.lens);
            gl.delete_program(self.blur_prog);
            gl.delete_program(self.background);
        }
    }

    pub(in crate::android::glass) fn render(
        &mut self,
        wall: &BasicWall,
        ui: &Launcher,
    ) -> Result<(), String> {
        let mut scene = Scene::current(ui);
        scene.wall = wall.revision;
        scene.wall_dim = ui.get_wall_dim();
        let field_scene = Scene {
            top: 0.,
            width: 0.,
            height: 0.,
            ..scene
        };
        let quick = ui.get_quick_open() >= 0.45;
        let size = CONTROLS;
        let focus = if quick {
            ui.get_quick_index() - ui.get_quick_start()
        } else {
            ui.get_sheet_focus()
        };
        let rows = quick.then(|| ui.get_quick_count() as usize);
        let lenses = ui.get_lenses();
        let mask = if let Some(count) = rows {
            let bottom = lenses
                .row_data(count.saturating_sub(1))
                .map_or(1.85, |r| (r.y + r.h + 0.14).clamp(1.75, 5.65));
            [1.46, bottom, 1.25, 0.85]
        } else if focus >= 8 {
            [1.46, 5.65, 1.25, 0.72]
        } else {
            [1.46, 4.66, 1.25, 1.15]
        };
        let layout = Layout { focus, rows, mask };
        let poster = ui.get_has_poster().then(|| ui.get_overlay_poster());
        let gl = &wall.gl;

        if self.output.is_some_and(|(_, prev)| prev != size) {
            self.clear_sheet(gl, ui);
        }
        let allocated = if self.output.is_none() {
            let sheet = rgba_texture(gl, size[0], size[1], None, glow::RGBA)?;
            self.output = Some((sheet, size));
            ui.set_panel_glass(unsafe {
                BorrowedOpenGLTextureBuilder::new_gl_2d_rgba_texture(
                    sheet.0,
                    [size[0] as u32, size[1] as u32].into(),
                )
                .build()
            });
            true
        } else {
            false
        };
        if !self.backdrop_bound {
            ui.set_panel_backdrop(unsafe {
                BorrowedOpenGLTextureBuilder::new_gl_2d_rgba_texture(
                    self.backdrop.0,
                    [BLUR_SIZE as u32, BLUR_SIZE as u32].into(),
                )
                .build()
            });
            self.backdrop_bound = true;
        }
        if !ui.get_es2_panel_ready() {
            ui.set_es2_panel_ready(true);
        }

        let capture = self
            .last
            .as_ref()
            .is_none_or(|(s, img, _)| *s != field_scene || *img != poster);
        let reblur_mask = capture
            || self
                .last
                .as_ref()
                .is_none_or(|(_, _, prev)| prev.mask != layout.mask);
        let redraw_lenses = allocated
            || capture
            || self.last.as_ref().is_none_or(|(_, _, prev)| *prev != layout);
        if !capture && !reblur_mask && !redraw_lenses {
            return Ok(());
        }

        let Some((sheet, _)) = self.output else {
            return Ok(());
        };
        render_pass::<3>(gl, self.triangle, self.target, || {
            if capture {
                self.capture(wall, field_scene, poster.as_ref())?;
                self.blur_horizontal(gl)?;
            }
            if reblur_mask {
                self.blur_vertical(gl, layout.mask)?;
            }
            if redraw_lenses {
                self.draw(gl, ui, sheet, size, &layout)?;
            }
            Ok(())
        })?;
        self.last = Some((field_scene, poster, layout));
        Ok(())
    }

    fn attach(&self, gl: &Context, tex: glow::Texture) -> Result<(), String> {
        unsafe {
            gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(tex),
                0,
            );
            if gl.check_framebuffer_status(glow::FRAMEBUFFER) != glow::FRAMEBUFFER_COMPLETE {
                return Err("Incomplete control panel framebuffer".into());
            }
        }
        Ok(())
    }

    fn capture(&self, wall: &BasicWall, s: Scene, image: Option<&Image>) -> Result<(), String> {
        let gl = &wall.gl;
        self.attach(gl, self.field)?;
        unsafe {
            gl.viewport(0, 0, FIELD_SIZE, FIELD_SIZE);
            gl.use_program(Some(self.background));
            gl.active_texture(glow::TEXTURE2);
            let poster = image
                .and_then(|img| {
                    i_slint_renderer_skia::with_raster_rgb565(img, |w, h, data| {
                        rgb565_texture(gl, w, h, Some(data))
                    })
                    .or_else(|| {
                        i_slint_renderer_skia::with_raster_rgba(img, |w, h, data| {
                            rgba_texture(gl, w, h, Some(data), glow::RGBA)
                        })
                    })
                })
                .transpose()?;
            gl.bind_texture(glow::TEXTURE_2D, Some(poster.unwrap_or(self.art)));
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
            let loc = |name| gl.get_uniform_location(self.background, name);
            gl.uniform_4_f32_slice(loc("tint").as_ref(), &s.tint_art);
            gl.uniform_3_f32_slice(loc("lower").as_ref(), &s.lower);
            gl.uniform_3_f32_slice(loc("dimColor").as_ref(), &s.dim_color());
            gl.uniform_4_f32(
                loc("layer").as_ref(),
                0.76 + 0.24 * s.entrance,
                if s.wall > 0 { 1. - s.wall_dim } else { -1. },
                s.dimming,
                if poster.is_some() { 1. } else { 0. },
            );
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
            if let Some(t) = poster {
                gl.delete_texture(t);
            }
            gl.bind_texture(glow::TEXTURE_2D, Some(self.field));
            gl.generate_mipmap(glow::TEXTURE_2D);
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_MIN_FILTER,
                glow::LINEAR_MIPMAP_LINEAR as i32,
            );
        }
        Ok(())
    }

    fn blur_horizontal(&self, gl: &Context) -> Result<(), String> {
        self.attach(gl, self.blur_tmp)?;
        unsafe {
            gl.viewport(0, 0, BLUR_SIZE, BLUR_SIZE);
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(self.field));
            gl.use_program(Some(self.blur_prog));
            gl.uniform_4_f32(Some(&self.step_dir), 1.0 / BLUR_SIZE as f32, 0.0, 0.0, 0.0);
            gl.uniform_4_f32(Some(&self.mask_loc), 0.0, 0.0, 1.0, 1.0);
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
        }
        Ok(())
    }

    fn blur_vertical(&self, gl: &Context, mask: [f32; 4]) -> Result<(), String> {
        self.attach(gl, self.backdrop)?;
        unsafe {
            gl.viewport(0, 0, BLUR_SIZE, BLUR_SIZE);
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(self.blur_tmp));
            gl.use_program(Some(self.blur_prog));
            gl.uniform_4_f32(Some(&self.step_dir), 0.0, 1.0 / BLUR_SIZE as f32, 0.0, 1.0);
            gl.uniform_4_f32_slice(Some(&self.mask_loc), &mask);
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
        }
        Ok(())
    }

    fn draw(
        &self,
        gl: &Context,
        ui: &Launcher,
        sheet: glow::Texture,
        size: [i32; 2],
        layout: &Layout,
    ) -> Result<(), String> {
        self.attach(gl, sheet)?;
        let lenses = ui.get_lenses();
        let light = lenses
            .row_data(layout.focus as usize)
            .map(|r| (r.x + r.w * 0.5, r.y + r.h * 0.5))
            .unwrap_or((3., 0.));
        let offset = CROP_OFFSET;
        unsafe {
            gl.viewport(0, 0, size[0], size[1]);
            gl.clear_color(0., 0., 0., 0.);
            gl.clear(glow::COLOR_BUFFER_BIT);
            gl.active_texture(glow::TEXTURE1);
            gl.bind_texture(glow::TEXTURE_2D, Some(self.backdrop));
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(self.field));
            gl.use_program(Some(self.lens));
            for (i, r) in lenses.iter().enumerate() {
                if let Some(count) = layout.rows {
                    if i >= count {
                        break;
                    }
                } else if i < 3 || (i == 12 && layout.focus < 8) {
                    continue;
                }
                gl.viewport(
                    (r.x * SCALE).round() as i32 - offset,
                    (r.y * SCALE).round() as i32,
                    (r.w * SCALE).round() as i32,
                    (r.h * SCALE).round() as i32,
                );
                let mode = match i {
                    _ if layout.rows.is_some() => 5.,
                    1 => 4.,
                    3 => 2.,
                    _ => 1.,
                };
                gl.uniform_4_f32(Some(&self.rect), r.x, r.y, r.w, r.h);
                gl.uniform_4_f32(
                    Some(&self.material),
                    mode,
                    if layout.focus == i as i32 { 1. } else { 0. },
                    light.0,
                    light.1,
                );
                gl.draw_arrays(glow::TRIANGLES, 0, 3);
            }
        }
        Ok(())
    }
}
