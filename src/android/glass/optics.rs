use super::{Launcher, Scene, program, texture, upload};
use glow::{Context, HasContext};
use slint::{BorrowedOpenGLTextureBuilder, Image, Model};

// lenses.frag samples at most LOD 2.55 on the sheet and 1 on the clock.
const LAST_MIP: i32 = 3;
const FIELD: [i32; 2] = [280, 320];
// Keep the full field for refraction, but allocate only the visible output.
// Main controls occupy x=1..5.6, y=0..5.8 including the hidden-apps row.
const CONTROLS: [i32; 2] = [552, 696];
const LIST: [i32; 2] = [672, 768];
const CLOCK: [i32; 2] = [256, 96];

pub(super) struct Optics {
    lens: glow::Program,
    area: glow::UniformLocation,
    shift: glow::UniformLocation,
    material: glow::UniformLocation,
    region: glow::UniformLocation,
    card: glow::UniformLocation,
    field: glow::Texture,
    sheet: Option<(glow::Texture, [i32; 2])>,
    clock: glow::Texture,
    poster: Option<Image>,
    poster_tex: Option<(Image, glow::Texture)>,
    last: Option<(Scene, f32, i32, f32, f32)>,
}

impl Optics {
    pub fn new(gl: &Context, bg: glow::Program) -> Result<Self, String> {
        let source = include_str!("../../../ui/lenses.frag");
        let lens = program(gl, source)?;
        let mut allocated = Vec::new();
        let mut target = |[w, h]: [i32; 2]| {
            let t = texture(gl, w, h, None)?;
            allocated.push(t);
            Ok::<_, String>(t)
        };
        let result = (|| unsafe {
            let uniform = |p, name| {
                gl.get_uniform_location(p, name)
                    .ok_or_else(|| format!("Missing {name}"))
            };
            let sampler = uniform(bg, "poster")?;
            let current = gl.get_parameter_program(glow::CURRENT_PROGRAM);
            gl.use_program(Some(bg));
            gl.uniform_1_i32(Some(&sampler), 2);
            gl.use_program(current);
            Ok(Self {
                lens,
                area: uniform(lens, "box")?,
                shift: uniform(lens, "shift")?,
                material: uniform(lens, "material")?,
                region: uniform(bg, "region")?,
                card: uniform(bg, "card")?,
                field: target(FIELD)?,
                sheet: None,
                clock: target(CLOCK)?,
                poster: None,
                poster_tex: None,
                last: None,
            })
        })();
        if result.is_err() {
            unsafe {
                for t in allocated {
                    gl.delete_texture(t);
                }
                gl.delete_program(lens);
            }
        }
        result
    }

    fn borrow(t: glow::Texture, [w, h]: [i32; 2]) -> Image {
        unsafe {
            BorrowedOpenGLTextureBuilder::new_gl_2d_rgba_texture(t.0, [w as u32, h as u32].into())
                .build()
        }
    }

    pub fn install(&self, ui: &Launcher) {
        ui.set_clock_glass(Self::borrow(self.clock, CLOCK));
        ui.set_optics_ready(true);
    }

    pub fn detach(ui: &Launcher) {
        ui.set_optics_ready(false);
        ui.set_clock_glass(Image::default());
        ui.set_panel_glass(Image::default());
    }

    pub fn resize_targets(&self, resize: impl Fn(glow::Texture, [i32; 2], i32)) {
        resize(self.field, FIELD, LAST_MIP + 1);
        resize(self.clock, CLOCK, 1);
    }

    pub fn invalidate(&mut self) {
        self.poster = None;
        self.last = None;
    }

    pub(super) fn drop_poster_tex(&mut self, gl: &Context) {
        if let Some((_, texture)) = self.poster_tex.take() {
            unsafe {
                gl.delete_texture(texture);
            }
        }
    }

    fn poster_texture(&mut self, gl: &Context) -> Option<glow::Texture> {
        let image = self.poster.clone()?;
        if let Some((cached, texture)) = &self.poster_tex
            && *cached == image
        {
            return Some(*texture);
        }
        self.drop_poster_tex(gl);
        let texture = upload(gl, image.clone()).ok()?;
        self.poster_tex = Some((image, texture));
        Some(texture)
    }

    pub fn clear_sheet(&mut self, gl: &Context, ui: &Launcher) {
        if let Some((sheet, _)) = self.sheet.take() {
            ui.set_panel_glass(Image::default());
            unsafe {
                gl.delete_texture(sheet);
            }
            // The field survives. A change of progress or menu already invalidates the output.
        }
    }

    // Runs with the background program, wallpaper and soft wallpaper already bound.
    pub fn draw(
        &mut self,
        gl: &Context,
        ui: &Launcher,
        scene: Scene,
        framebuffer: glow::Framebuffer,
    ) {
        let progress = ui.get_opened();
        let quick = ui.get_quick() >= 0;
        let size = if quick { LIST } else { CONTROLS };
        let offset = LIST[0] - size[0];
        // Keep the full-size targets only during the slide and while open.
        // The small field and clock survive changes of panel visibility.
        if progress == 0. || self.sheet.is_some_and(|(_, prev)| prev != size) {
            self.clear_sheet(gl, ui);
        }
        if progress > 0. && self.sheet.is_none() {
            let Ok(sheet) = texture(gl, size[0], size[1], None) else {
                ui.set_optics_ready(false);
                return;
            };
            self.sheet = Some((sheet, size));
            ui.set_panel_glass(Self::borrow(sheet, size));
            ui.set_optics_ready(true);
        }
        // Match the visibility of the clock in launcher.slint. Retain the
        // cached field while the grid scrolls, and revalidate it on return.
        if progress == 0. && (ui.get_expanded() || ui.get_focused_row() != 0) {
            return;
        }
        let panel = if quick {
            ui.get_quick_index() - ui.get_quick_start()
        } else {
            ui.get_sheet_focus()
        };
        let width = ui.get_clock_width();
        let focus = ui.get_clock_focus();
        // The field uses backgroundAt and the poster, never Dock geometry.
        let field_scene = Scene {
            top: 0.,
            width: 0.,
            height: 0.,
            ..scene
        };
        let key = (
            field_scene,
            progress,
            if quick {
                100 + 10 * ui.get_quick_count() + panel
            } else {
                panel
            },
            // The clock is hidden while the control sheet is visible.
            if progress > 0. { 0. } else { width },
            if progress > 0. { 0. } else { focus },
        );
        // Clock refraction stays above y=1.65, the top of the poster.
        // Only the sheet can sample it. Its opening invalidates the field
        // through the image key before the first visible lens is drawn.
        let image = (progress > 0. && ui.get_has_poster()).then(|| ui.get_overlay_poster());
        if image.is_none() {
            self.drop_poster_tex(gl);
        }
        let changed = self.poster != image;
        if !changed && self.last == Some(key) {
            return;
        }
        unsafe {
            self.poster = image;
            // Capture in screen coordinates. Sliding the sheet changes the
            // lookup offset, not the backdrop or its mip chain.
            let capture = changed || self.last.is_none_or(|(prev, ..)| prev != field_scene);
            let opening = progress > 0. && self.last.is_some_and(|(_, p, ..)| p == 0.);
            // Focus moves the highlights on every lens, but leaves the veil
            // untouched when the same set of controls remains visible.
            let keep_veil = !capture
                && progress == 1.
                && self.last.is_some_and(|(_, prev, id, ..)| {
                    prev == progress
                        && if quick {
                            id / 10 == key.2 / 10
                        } else {
                            id < 100 && (id < 8) == (panel < 8)
                        }
                });
            self.last = Some(key);
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(framebuffer));
            let attach = |t| {
                gl.framebuffer_texture_2d(
                    glow::DRAW_FRAMEBUFFER,
                    glow::COLOR_ATTACHMENT0,
                    glow::TEXTURE_2D,
                    Some(t),
                    0,
                )
            };
            if capture {
                // Render just the right-hand crop. At rest the second 16:9 shelf
                // poster is the only one under the controls, at (8.28,1.65).
                attach(self.field);
                gl.active_texture(glow::TEXTURE2);
                // The overlay poster stays stories[1] while the shelf scrolls.
                // Reuse the uploaded texture until that image itself changes.
                let poster = self.poster_texture(gl);
                if let Some(t) = poster {
                    gl.bind_texture(glow::TEXTURE_2D, Some(t));
                    gl.uniform_4_f32(Some(&self.card), 8.28, 1.65, 6.92, 3.8925);
                } else {
                    gl.uniform_4_f32(Some(&self.card), 0., 0., 0., 0.);
                }
                gl.active_texture(glow::TEXTURE0);
                gl.uniform_4_f32(Some(&self.region), 10.4, 0., 5.6, 6.4);
                gl.viewport(0, 0, FIELD[0], FIELD[1]);
                gl.draw_arrays(glow::TRIANGLES, 0, 3);
                gl.uniform_4_f32(Some(&self.region), 0., 0., 0., 0.);
            }
            let output = self.sheet.map_or(self.clock, |(t, _)| t);
            attach(output);
            if !keep_veil {
                gl.invalidate_framebuffer(glow::DRAW_FRAMEBUFFER, &[glow::COLOR_ATTACHMENT0]);
            }
            gl.bind_texture(glow::TEXTURE_2D, Some(self.field));
            if capture || opening {
                let level = if progress > 0. { LAST_MIP } else { 1 };
                gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAX_LEVEL, level);
                gl.tex_parameter_i32(
                    glow::TEXTURE_2D,
                    glow::TEXTURE_MIN_FILTER,
                    glow::LINEAR_MIPMAP_LINEAR as i32,
                );
                gl.generate_mipmap(glow::TEXTURE_2D);
            }
            gl.use_program(Some(self.lens));
            let shift = if progress > 0. {
                0.8 * (1. - progress)
            } else {
                0.
            };
            gl.uniform_1_f32(Some(&self.shift), shift);
            let lenses = ui.get_lenses();
            let light = lenses
                .row_data(panel as usize)
                .map(|r| (r.x + r.w * 0.5, r.y + r.h * 0.5))
                .unwrap_or((3., 0.));
            let light_y_or_bottom = if quick {
                lenses
                    .row_data(ui.get_quick_count().saturating_sub(1) as usize)
                    .map_or(0., |r| (r.y + r.h + 0.38).min(6.4))
            } else {
                light.1
            };
            let draw = |rect: &[f32; 4], mode, highlight| {
                gl.uniform_4_f32_slice(Some(&self.area), rect);
                gl.uniform_4_f32(
                    Some(&self.material),
                    mode,
                    highlight,
                    light.0,
                    light_y_or_bottom,
                );
                gl.draw_arrays(glow::TRIANGLES, 0, 3);
            };
            if progress > 0. {
                if !keep_veil {
                    gl.viewport(0, 0, size[0], size[1]);
                    if quick {
                        draw(&[0., 0., 5.6, 6.4], 0., 0.);
                    } else {
                        // The feathered backdrop also clears the transparent margins.
                        draw(&[1., 0., 4.6, 5.8], -1., 0.);
                    }
                }
                for (i, r) in lenses.iter().enumerate() {
                    if (quick && i >= ui.get_quick_count() as usize)
                        || (!quick && (i == 0 || i == 2 || (i == 12 && panel < 8)))
                    {
                        continue;
                    }
                    gl.viewport(
                        (r.x * 120.).round() as i32 - offset,
                        (r.y * 120.).round() as i32,
                        (r.w * 120.).round() as i32,
                        (r.h * 120.).round() as i32,
                    );
                    let mode = match i {
                        _ if quick => 5.,
                        1 => 4.,
                        3 => 2.,
                        _ => 1.,
                    };
                    draw(
                        &[r.x, r.y, r.w, r.h],
                        mode,
                        if panel == i as i32 { 1. } else { 0. },
                    );
                }
            } else {
                gl.viewport(0, 0, CLOCK[0], CLOCK[1]);
                draw(
                    &[5.18 - width, 0.445, width, ui.get_clock_height()],
                    3.,
                    focus,
                );
            }
        }
    }

    pub fn release(self, gl: &Context) {
        unsafe {
            for t in [self.clock, self.field]
                .into_iter()
                .chain(self.sheet.map(|(t, _)| t))
                .chain(self.poster_tex.map(|(_, t)| t))
            {
                gl.delete_texture(t);
            }
            gl.delete_program(self.lens);
        }
    }
}
