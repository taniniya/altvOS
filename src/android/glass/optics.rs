use super::{Launcher, Scene, program, rgb565_texture, texture, upload};
use glow::{Context, HasContext};
use slint::{BorrowedOpenGLTextureBuilder, Image, Model};

// Clock refraction samples up to LOD 1; lens rim refraction samples up to 0.45.
const LAST_MIP: i32 = 2;
const FIELD: [i32; 2] = [280, 320];
const BLUR: [i32; 2] = [128, 128];
// Main controls and headerless submenus share the exact same 4.6 x 5.8 crop.
const CONTROLS: [i32; 2] = [552, 696];
const CROP_OFFSET: i32 = 120;
const CLOCK: [i32; 2] = [256, 96];

#[derive(Clone, Copy, PartialEq)]
struct SheetKey {
    open: bool,
    quick: bool,
    count: usize,
    focus: i32,
    mask: [f32; 4],
    clock_width: f32,
    clock_focus: f32,
}

pub(super) struct Optics {
    lens: glow::Program,
    blur_prog: glow::Program,
    area: glow::UniformLocation,
    shift: glow::UniformLocation,
    material: glow::UniformLocation,
    step_dir: glow::UniformLocation,
    mask_loc: glow::UniformLocation,
    region: glow::UniformLocation,
    card: glow::UniformLocation,
    field: glow::Texture,
    blur_tmp: glow::Texture,
    backdrop: glow::Texture,
    sheet: Option<glow::Texture>,
    clock: glow::Texture,
    poster: Option<Image>,
    poster_tex: Option<(Image, glow::Texture)>,
    last: Option<(Scene, SheetKey)>,
}

impl Optics {
    pub fn new(gl: &Context, bg: glow::Program) -> Result<Self, String> {
        let lens = program(gl, include_str!("../../../ui/lenses.frag"))?;
        let blur_prog = program(gl, include_str!("../../../ui/panel-blur.frag")).inspect_err(|_| {
            unsafe { gl.delete_program(lens) };
        })?;
        let mut allocated = Vec::new();
        let mut target = |[w, h]: [i32; 2], rgb565: bool| {
            let t = if rgb565 {
                rgb565_texture(gl, w, h, None)?
            } else {
                texture(gl, w, h, None)?
            };
            allocated.push(t);
            Ok::<_, String>(t)
        };
        let result = (|| unsafe {
            let uniform = |p, name| {
                gl.get_uniform_location(p, name)
                    .ok_or_else(|| format!("Missing {name}"))
            };
            let sampler = uniform(bg, "poster")?;
            let blur_sampler = uniform(lens, "blur")?;
            let current = gl.get_parameter_program(glow::CURRENT_PROGRAM);
            gl.use_program(Some(bg));
            gl.uniform_1_i32(Some(&sampler), 2);
            gl.use_program(Some(lens));
            gl.uniform_1_i32(Some(&blur_sampler), 1);
            gl.use_program(current);
            Ok(Self {
                lens,
                blur_prog,
                area: uniform(lens, "box")?,
                shift: uniform(lens, "shift")?,
                material: uniform(lens, "material")?,
                step_dir: uniform(blur_prog, "step_dir")?,
                mask_loc: uniform(blur_prog, "mask")?,
                region: uniform(bg, "region")?,
                card: uniform(bg, "card")?,
                field: target(FIELD, true)?,
                blur_tmp: target(BLUR, false)?,
                backdrop: target(BLUR, false)?,
                sheet: None,
                clock: target(CLOCK, false)?,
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
                gl.delete_program(blur_prog);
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
        ui.set_panel_backdrop(Self::borrow(self.backdrop, BLUR));
        ui.set_optics_ready(true);
    }

    pub fn detach(ui: &Launcher) {
        ui.set_optics_ready(false);
        ui.set_clock_glass(Image::default());
        ui.set_panel_glass(Image::default());
        ui.set_panel_backdrop(Image::default());
    }

    pub fn resize_targets(&self, resize: impl Fn(glow::Texture, [i32; 2], i32, bool)) {
        resize(self.field, FIELD, LAST_MIP + 1, true);
        resize(self.blur_tmp, BLUR, 1, false);
        resize(self.backdrop, BLUR, 1, false);
        resize(self.clock, CLOCK, 1, false);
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
        if let Some(sheet) = self.sheet.take() {
            ui.set_panel_glass(Image::default());
            unsafe {
                gl.delete_texture(sheet);
            }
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
        let open = ui.get_opened() > 0.;
        let quick = ui.get_quick_open() >= 0.45;
        if !open {
            self.clear_sheet(gl, ui);
        }
        let allocated = if open && self.sheet.is_none() {
            let Ok(sheet) = texture(gl, CONTROLS[0], CONTROLS[1], None) else {
                ui.set_optics_ready(false);
                return;
            };
            self.sheet = Some(sheet);
            ui.set_panel_glass(Self::borrow(sheet, CONTROLS));
            ui.set_optics_ready(true);
            true
        } else {
            false
        };
        // Match the visibility of the clock in launcher.slint. Retain the
        // cached field while the grid scrolls or Dock descends back down,
        // avoiding redundant field + mipmap + clock redraws on every lift frame.
        if !open
            && (ui.get_expanded()
                || ui.get_focused_row() != 0
                || (ui.get_dock_lift() > 0. && self.last.is_some()))
        {
            return;
        }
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
        let field_scene = Scene {
            top: 0.,
            width: 0.,
            height: 0.,
            ..scene
        };
        let key = SheetKey {
            open,
            quick,
            count,
            focus: if open { focus } else { -1 },
            mask: if open { mask } else { [0.; 4] },
            clock_width: if open { 0. } else { ui.get_clock_width() },
            clock_focus: if open { 0. } else { ui.get_clock_focus() },
        };
        let image = (open && ui.get_has_poster()).then(|| ui.get_overlay_poster());
        if image.is_none() {
            self.drop_poster_tex(gl);
        }
        let changed = self.poster != image;
        if !allocated && !changed && self.last == Some((field_scene, key)) {
            return;
        }
        unsafe {
            self.poster = image;
            let capture = changed || self.last.is_none_or(|(prev, _)| prev != field_scene);
            let need_blur = open
                && (capture
                    || self
                        .last
                        .is_none_or(|(_, prev)| !prev.open || prev.mask != key.mask));
            let need_hblur = open && (capture || self.last.is_none_or(|(_, prev)| !prev.open));
            self.last = Some((field_scene, key));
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
                attach(self.field);
                gl.active_texture(glow::TEXTURE2);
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
                gl.bind_texture(glow::TEXTURE_2D, Some(self.field));
                gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAX_LEVEL, LAST_MIP);
                gl.tex_parameter_i32(
                    glow::TEXTURE_2D,
                    glow::TEXTURE_MIN_FILTER,
                    glow::LINEAR_MIPMAP_LINEAR as i32,
                );
                gl.generate_mipmap(glow::TEXTURE_2D);
            }
            if need_hblur {
                attach(self.blur_tmp);
                gl.viewport(0, 0, BLUR[0], BLUR[1]);
                gl.active_texture(glow::TEXTURE0);
                gl.bind_texture(glow::TEXTURE_2D, Some(self.field));
                gl.use_program(Some(self.blur_prog));
                gl.uniform_4_f32(Some(&self.step_dir), 1.0 / BLUR[0] as f32, 0., 0., 0.);
                gl.uniform_4_f32(Some(&self.mask_loc), 0., 0., 1., 1.);
                gl.draw_arrays(glow::TRIANGLES, 0, 3);
            }
            if need_blur {
                attach(self.backdrop);
                gl.viewport(0, 0, BLUR[0], BLUR[1]);
                gl.active_texture(glow::TEXTURE0);
                gl.bind_texture(glow::TEXTURE_2D, Some(self.blur_tmp));
                gl.use_program(Some(self.blur_prog));
                gl.uniform_4_f32(Some(&self.step_dir), 0., 1.0 / BLUR[1] as f32, 0., 1.);
                gl.uniform_4_f32_slice(Some(&self.mask_loc), &mask);
                gl.draw_arrays(glow::TRIANGLES, 0, 3);
            }

            let output = self.sheet.unwrap_or(self.clock);
            attach(output);
            gl.use_program(Some(self.lens));
            gl.uniform_1_f32(Some(&self.shift), 0.);
            let prev_tex1 = {
                gl.active_texture(glow::TEXTURE1);
                let old = gl.get_parameter_texture(glow::TEXTURE_BINDING_2D);
                gl.bind_texture(glow::TEXTURE_2D, Some(self.backdrop));
                old
            };
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(self.field));

            if open {
                let mut clear_color = [0.0f32; 4];
                gl.get_parameter_f32_slice(glow::COLOR_CLEAR_VALUE, &mut clear_color);
                gl.viewport(0, 0, CONTROLS[0], CONTROLS[1]);
                gl.clear_color(0., 0., 0., 0.);
                gl.clear(glow::COLOR_BUFFER_BIT);
                gl.clear_color(
                    clear_color[0],
                    clear_color[1],
                    clear_color[2],
                    clear_color[3],
                );
                let light = lenses
                    .row_data(focus as usize)
                    .map(|r| (r.x + r.w * 0.5, r.y + r.h * 0.5))
                    .unwrap_or((3., 0.));
                for (i, r) in lenses.iter().enumerate() {
                    if (quick && i >= count) || (!quick && (i < 3 || i == 11 || (i == 12 && focus < 8))) {
                        continue;
                    }
                    gl.viewport(
                        (r.x * 120.).round() as i32 - CROP_OFFSET,
                        (r.y * 120.).round() as i32,
                        (r.w * 120.).round() as i32,
                        (r.h * 120.).round() as i32,
                    );
                    let mode = match i {
                        _ if quick => 5.,
                        3 => 2.,
                        _ => 1.,
                    };
                    gl.uniform_4_f32(Some(&self.area), r.x, r.y, r.w, r.h);
                    gl.uniform_4_f32(
                        Some(&self.material),
                        mode,
                        if focus == i as i32 { 1. } else { 0. },
                        light.0,
                        light.1,
                    );
                    gl.draw_arrays(glow::TRIANGLES, 0, 3);
                }
            } else {
                gl.invalidate_framebuffer(glow::DRAW_FRAMEBUFFER, &[glow::COLOR_ATTACHMENT0]);
                gl.viewport(0, 0, CLOCK[0], CLOCK[1]);
                let width = ui.get_clock_width();
                let height = ui.get_clock_height();
                gl.uniform_4_f32(
                    Some(&self.area),
                    5.18 - width,
                    0.670 - height * 0.5,
                    width,
                    height,
                );
                gl.uniform_4_f32(Some(&self.material), 3., ui.get_clock_focus(), 3., 0.);
                gl.draw_arrays(glow::TRIANGLES, 0, 3);
            }
            gl.active_texture(glow::TEXTURE1);
            gl.bind_texture(glow::TEXTURE_2D, prev_tex1);
            gl.active_texture(glow::TEXTURE0);
        }
    }

    pub fn release(self, gl: &Context) {
        unsafe {
            for t in [self.clock, self.field, self.blur_tmp, self.backdrop]
                .into_iter()
                .chain(self.sheet)
                .chain(self.poster_tex.map(|(_, t)| t))
            {
                gl.delete_texture(t);
            }
            gl.delete_program(self.blur_prog);
            gl.delete_program(self.lens);
        }
    }
}
