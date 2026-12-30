mod damage;
mod es2;
mod optics;
mod shared;
use super::{Android, Launcher};
use crate::transition::{WallMode, WallTransition};
use glow::{Context, HasContext};
use optics::Optics;
use shared::{
    BackdropMode, DOCK_H as HEIGHT, DOCK_W_ES3 as WIDTH, EXTERNAL, EXTERNAL_BINDING, HOME_SNAP_H,
    HOME_SNAP_W, POP_BLUR_ES3, POP_CARD_H, POP_CARD_W, PopoverDrawParams, PopoverKey, SOFT_LIFT,
    Scene, ScratchTracker, apply_wall_sample, borrow_rgba, borrow_wall, brand_frame,
    delete_tex_pair, desired_backdrop, draw_dock_rim, generate_art_mips, is_home_occluded,
    movie_frame, program_es3, rgb565_texture, spawn_save_home_snapshot, stop_movie, texture,
    wallpaper_frame,
};
use slint::{ComponentHandle, GraphicsAPI, Image, Model, RenderingState};
use std::sync::Arc;

// On GLES 2 the shared backdrop shader renders opaque wallpaper/gradient
// directly into the window framebuffer (with Skia fallback if unavailable).
struct BasicWall {
    backdrop: Option<es2::Backdrop>,
    dock: Option<es2::Dock>,
    dock_failed: bool,
    panel: Option<es2::Panel>,
    panel_failed: bool,
    popover: Option<es2::Popover>,
    popover_failed: bool,
    home_snap: Option<es2::HomeSnap>,
    home_snap_failed: bool,
    launch_captured: bool,
    damage: Option<damage::FrameDamage>,
    scratch: Option<std::rc::Rc<i_slint_renderer_skia::OpaqueBackground>>,
    scratch_tracker: ScratchTracker,
    gl: Context,
    texture: Option<glow::Texture>,
    soft_texture: Option<glow::Texture>,
    prev_texture: Option<glow::Texture>,
    prev_soft_texture: Option<glow::Texture>,
    pending_texture: Option<glow::Texture>,
    pending_soft_texture: Option<glow::Texture>,
    pending_mode: BackdropMode,
    wall_transition: WallTransition,
    last_move_id: i32,
    backdrop_mode: BackdropMode,
    source_rev: i32,
    revision: i32,
    size: [u32; 2],
}

impl BasicWall {
    fn begin_frame(&mut self, ui: &Launcher) {
        if let Some(damage) = self.damage.as_mut() {
            damage.begin_frame(ui);
        } else if let Some(scratch) = self.scratch.as_ref() {
            self.scratch_tracker.update(ui, scratch);
        }
    }

    fn release_popover(&mut self, ui: &Launcher) {
        if let Some(popover) = self.popover.take() {
            ui.set_menu_capturing(false);
            ui.set_menu_progress(0.0);
            ui.set_menu_glass(Image::default());
            popover.release(&self.gl);
        }
    }

    fn release_home_snap(&mut self, ui: &Launcher) {
        if let Some(snap) = self.home_snap.take() {
            ui.set_switcher_home_preview(Image::default());
            snap.release(&self.gl);
        }
    }

    fn park_home_snap(&mut self, ui: &Launcher) {
        if let Some(snap) = self.home_snap.as_mut() {
            snap.park(&self.gl, ui);
        }
    }

    fn capture_home_snap(&mut self, ui: &Launcher, publish_to_ui: bool) {
        if self.home_snap_failed {
            return;
        }
        if self.home_snap.is_none() {
            match es2::HomeSnap::new(&self.gl) {
                Ok(s) => self.home_snap = Some(s),
                Err(error) => {
                    eprintln!("ES2 HomeSnap: {error}");
                    self.home_snap_failed = true;
                    return;
                }
            }
        }
        if let Some(snap) = self.home_snap.as_mut()
            && let Err(error) = snap.capture(&self.gl, ui, publish_to_ui)
        {
            eprintln!("ES2 HomeSnap capture: {error}");
            self.release_home_snap(ui);
            self.home_snap_failed = true;
        }
    }

    fn persist_home_snap(&mut self, android: &Arc<Android>) {
        if let Some(snap) = self.home_snap.as_mut() {
            snap.persist(&self.gl, android);
        }
    }

    fn has_pending_home_persist(&self) -> bool {
        self.home_snap.as_ref().is_some_and(|s| s.persist)
    }

    fn capture_popover(&mut self, ui: &Launcher) {
        if self.popover_failed || !ui.get_enable_glass() {
            ui.set_menu_capturing(false);
            return;
        }
        if self.popover.is_none() {
            match es2::Popover::new(&self.gl) {
                Ok(p) => self.popover = Some(p),
                Err(error) => {
                    eprintln!("ES2 Popover: {error}");
                    self.popover_failed = true;
                    ui.set_menu_capturing(false);
                    return;
                }
            }
        }
        if let Some(popover) = self.popover.as_mut()
            && let Err(error) = popover.capture(&self.gl, ui)
        {
            eprintln!("ES2 Popover capture: {error}");
            self.release_popover(ui);
            self.popover_failed = true;
            return;
        }
        ui.set_menu_capturing(false);
        ui.window().request_redraw();
    }

    fn sync_popover(&mut self, ui: &Launcher) {
        if !ui.get_menu_open() && ui.get_menu_progress() <= 0. {
            if let Some(popover) = self.popover.as_mut() {
                popover.clear(&self.gl, ui);
            }
            return;
        }
        if ui.get_menu_capturing() {
            return;
        }
        if let Some(popover) = self.popover.as_mut() {
            popover.sync(&self.gl, ui);
        }
    }
    fn release_panel(&mut self, ui: &Launcher) {
        if let Some(panel) = self.panel.take() {
            ui.set_es2_panel_ready(false);
            ui.set_panel_glass(Image::default());
            ui.set_panel_backdrop(Image::default());
            panel.release(&self.gl);
        }
    }

    fn render_panel(&mut self, ui: &Launcher) {
        if !ui.get_enable_glass() {
            self.release_panel(ui);
            return;
        }
        if !ui.get_active() {
            self.release_panel(ui);
            return;
        }
        if self.panel_failed {
            return;
        }
        if ui.get_opened() == 0. && ui.get_quick() < 0 {
            if let Some(panel) = self.panel.as_mut() {
                panel.park(&self.gl, ui);
            }
            return;
        }
        let result = self
            .panel
            .take()
            .map_or_else(|| es2::Panel::new(&self.gl), Ok)
            .and_then(|mut panel| {
                let result = panel.render(self, ui);
                self.panel = Some(panel);
                result
            });
        if let Err(error) = result {
            eprintln!("ES2 Control Centre: {error}");
            self.release_panel(ui);
            self.panel_failed = true;
        }
    }

    fn release_backdrop(&mut self, ui: &Launcher) {
        if let Some(backdrop) = self.backdrop.take() {
            ui.set_es2_backdrop_ready(false);
            backdrop.release(&self.gl);
        }
    }

    fn release_dock(&mut self, ui: &Launcher) {
        if let Some(dock) = self.dock.take() {
            ui.set_es2_dock(Image::default());
            dock.release(&self.gl);
        }
    }

    fn render_dock(&mut self, ui: &Launcher, scene: Scene, prewarm: bool) {
        if !ui.get_enable_glass() || !ui.get_active() {
            self.release_dock(ui);
            return;
        }
        if is_home_occluded(ui) && !prewarm {
            return;
        }
        // A failed driver must not retry compilation every frame.
        if self.dock_failed {
            return;
        }
        let result = self
            .dock
            .take()
            .map_or_else(|| es2::Dock::new(&self.gl), Ok)
            .and_then(|mut dock| {
                let result = dock.render(self, ui, scene);
                self.dock = Some(dock);
                result
            });
        if let Err(error) = result {
            eprintln!("ES2 Dock: {error}");
            self.release_dock(ui);
            self.dock_failed = true;
        }
    }

    fn wall_dim(&self, ui: &Launcher) -> f32 {
        if matches!(self.backdrop_mode, BackdropMode::Wallpaper) {
            ui.get_wall_dim()
        } else {
            0.
        }
    }

    fn is_crossfading(&self) -> bool {
        self.wall_transition.is_active()
    }

    fn clear_prev(&mut self, ui: &Launcher) {
        if let Some(texture) = self.prev_texture.take() {
            ui.set_prev_basic_wall(Image::default());
            unsafe { self.gl.delete_texture(texture) };
        }
        if let Some(soft) = self.prev_soft_texture.take() {
            ui.set_prev_basic_soft_wall(Image::default());
            unsafe { self.gl.delete_texture(soft) };
        }
        ui.set_prev_brand_wall_active(false);
    }

    fn clear_pending(&mut self) {
        if let Some(texture) = self.pending_texture.take() {
            unsafe { self.gl.delete_texture(texture) };
        }
        if let Some(soft) = self.pending_soft_texture.take() {
            unsafe { self.gl.delete_texture(soft) };
        }
        self.pending_mode = BackdropMode::None;
    }

    fn borrow_image(tex: glow::Texture, size: [u32; 2], is_brand: bool) -> Image {
        borrow_wall(tex, size, is_brand)
    }

    fn clear(&mut self, ui: &Launcher) {
        self.clear_prev(ui);
        self.clear_pending();
        self.wall_transition.reset();
        ui.set_wall_crossfade(1.0);
        if let Some(texture) = self.texture.take() {
            ui.set_basic_wall(Image::default());
            unsafe { self.gl.delete_texture(texture) };
        }
        if let Some(soft) = self.soft_texture.take() {
            ui.set_basic_soft_wall(Image::default());
            unsafe { self.gl.delete_texture(soft) };
        }
        self.backdrop_mode = BackdropMode::None;
        self.source_rev = -1;
        self.revision = 0;
        ui.set_brand_wall_active(false);
        ui.set_backdrop_resident(false);
        ui.set_loading_wall(false);
        ui.set_loading_brand(false);
    }

    fn sync_fallback_images(&self, ui: &Launcher) {
        if self.backdrop.is_some() {
            return;
        }
        let is_brand = matches!(self.backdrop_mode, BackdropMode::Brand(_));
        ui.set_brand_wall_active(is_brand);
        if let Some(tex) = self.texture {
            ui.set_basic_wall(Self::borrow_image(tex, self.size, is_brand));
        } else {
            ui.set_basic_wall(Image::default());
        }
        if let Some(soft) = self.soft_texture {
            ui.set_basic_soft_wall(Self::borrow_image(soft, [64, 36], is_brand));
        } else {
            ui.set_basic_soft_wall(Image::default());
        }
    }

    fn prepare_scene(&mut self, ui: &Launcher, android: &Android, prewarm: bool) -> Scene {
        // Short-circuit completely when an opaque fullscreen overlay covers Home,
        // except when pre-warming the backdrop silently behind App Switcher.
        if is_home_occluded(ui) && !prewarm && !ui.get_check_wall() && !self.is_crossfading() {
            return Scene::current(ui);
        }
        let desired = desired_backdrop(ui);
        let desired_none = desired == BackdropMode::None;
        let move_id = ui.get_shelf_move_id();
        if desired == BackdropMode::None {
            self.clear_pending();
            ui.set_loading_wall(false);
            ui.set_loading_brand(false);
            if self.backdrop_mode != BackdropMode::None {
                let wall_dim = self.wall_dim(ui);
                self.clear_prev(ui);
                self.backdrop_mode = BackdropMode::None;
                self.source_rev = -1;
                self.last_move_id = move_id;
                if ui.get_enable_motion()
                    && ui.get_active()
                    && ui.get_entrance() >= 1.
                    && self.texture.is_some()
                    && self.revision > 0
                {
                    self.wall_transition
                        .start(WallMode::TexToGrad, 0, wall_dim, true);
                } else {
                    self.clear(ui);
                }
            } else if !ui.get_active() {
                self.clear(ui);
            } else {
                self.last_move_id = move_id;
            }
        } else {
            let size = ui.window().size();
            if size.width > 0 && size.height > 0 {
                let width = size.width.min(size.height * 16 / 9).clamp(16, if ui.get_lite_mode() { 1280 } else { 1920 }) / 16 * 16;
                let target = [width, width * 9 / 16];
                let mode_changed = self.backdrop_mode != desired;
                let size_changed = self.size != target;
                if mode_changed || ui.get_check_wall() || self.texture.is_none() || size_changed {
                    ui.set_check_wall(false);
                    let preserve = self.texture.is_some()
                        && self.revision > 0
                        && ui.get_enable_motion()
                        && (mode_changed || !size_changed);
                    let (tex, soft_id, current) = if preserve {
                        if self.pending_texture.is_none() {
                            self.pending_texture = unsafe { self.gl.create_texture().ok() };
                        }
                        if self.pending_soft_texture.is_none() {
                            self.pending_soft_texture = unsafe { self.gl.create_texture().ok() };
                        }
                        let Some(tex) = self.pending_texture else {
                            return Scene::current(ui);
                        };
                        let soft_id = self.pending_soft_texture.map_or(0, |t| t.0.get() as i32);
                        let cur = if mode_changed || self.pending_mode != desired {
                            -1
                        } else {
                            self.source_rev
                        };
                        (tex, soft_id, cur)
                    } else {
                        self.clear_pending();
                        if self.texture.is_none() {
                            self.texture = unsafe { self.gl.create_texture().ok() };
                        }
                        if self.soft_texture.is_none() {
                            self.soft_texture = unsafe { self.gl.create_texture().ok() };
                        }
                        let Some(tex) = self.texture else {
                            return Scene::current(ui);
                        };
                        let soft_id = self.soft_texture.map_or(0, |t| t.0.get() as i32);
                        let cur = if mode_changed || size_changed {
                            -1
                        } else {
                            self.source_rev
                        };
                        (tex, soft_id, cur)
                    };
                    let status = match &desired {
                        BackdropMode::Brand(pkg) => {
                            ui.set_loading_wall(false);
                            brand_frame(
                                android,
                                ui,
                                pkg,
                                current,
                                target[0] as i32,
                                target[1] as i32,
                                tex,
                                soft_id,
                            )
                        }
                        BackdropMode::Wallpaper => {
                            ui.set_loading_brand(false);
                            wallpaper_frame(
                                android,
                                ui,
                                current,
                                target[0] as i32,
                                target[1] as i32,
                                tex,
                                soft_id,
                            )
                        }
                        BackdropMode::None => 0,
                    };
                    if status > 0 && (mode_changed || size_changed || status != self.source_rev) {
                        let dir = if mode_changed && move_id != self.last_move_id {
                            ui.get_shelf_direction().clamp(-1, 1) as i8
                        } else {
                            0
                        };
                        self.last_move_id = move_id;
                        let was_empty = self.texture.is_none() || self.revision == 0;
                        if preserve {
                            self.clear_prev(ui);
                            let was_brand = matches!(self.backdrop_mode, BackdropMode::Brand(_));
                            let prev_wall_dim =
                                if self.wall_transition.mode() == Some(WallMode::TexToGrad) {
                                    self.wall_transition.prev_wall_dim()
                                } else {
                                    self.wall_dim(ui)
                                };
                            self.prev_texture = self.texture.take();
                            self.prev_soft_texture = self.soft_texture.take();
                            if self.backdrop.is_none() {
                                ui.set_prev_brand_wall_active(was_brand);
                                if let Some(prev) = self.prev_texture {
                                    ui.set_prev_basic_wall(Self::borrow_image(
                                        prev, self.size, was_brand,
                                    ));
                                }
                                if let Some(prev_soft) = self.prev_soft_texture {
                                    ui.set_prev_basic_soft_wall(Self::borrow_image(
                                        prev_soft,
                                        [64, 36],
                                        was_brand,
                                    ));
                                }
                            }
                            self.texture = self.pending_texture.take();
                            self.soft_texture = self.pending_soft_texture.take();
                            self.pending_mode = BackdropMode::None;
                            self.wall_transition.start(
                                WallMode::TexToTex,
                                dir,
                                prev_wall_dim,
                                ui.get_enable_motion(),
                            );
                        } else if was_empty
                            && !is_home_occluded(ui)
                            && !ui.get_closing()
                            && ui.get_enable_motion()
                            && ui.get_entrance() >= 1.
                        {
                            self.clear_prev(ui);
                            self.wall_transition
                                .start(WallMode::GradToTex, dir, 0., true);
                        } else {
                            self.clear_prev(ui);
                            self.wall_transition.reset();
                        }
                        self.size = target;
                        self.backdrop_mode = desired;
                        self.source_rev = status;
                        self.revision = self.revision.wrapping_add(1).max(1);
                        self.sync_fallback_images(ui);
                        ui.window().request_redraw();
                    } else if status < 0 && preserve {
                        self.pending_mode = desired;
                    } else if status == 0 && matches!(desired, BackdropMode::Brand(_)) {
                        self.last_move_id = move_id;
                        if preserve {
                            self.clear_pending();
                        } else if !ui.get_custom_wall() {
                            self.clear(ui);
                        }
                    } else if status >= 0 {
                        self.last_move_id = move_id;
                    }
                } else if !mode_changed {
                    self.last_move_id = move_id;
                }
            }
        }

        let sample = self.wall_transition.sample(std::time::Instant::now());
        if sample.fade_done {
            self.clear_prev(ui);
        }
        if sample.finished == Some(WallMode::TexToGrad) {
            if let Some(tex) = self.texture.take() {
                ui.set_basic_wall(Image::default());
                unsafe { self.gl.delete_texture(tex) };
            }
            if let Some(soft) = self.soft_texture.take() {
                ui.set_basic_soft_wall(Image::default());
                unsafe { self.gl.delete_texture(soft) };
            }
            self.revision = 0;
            self.source_rev = -1;
            ui.set_brand_wall_active(false);
        }

        let mut scene = Scene::current(ui);
        apply_wall_sample(
            &mut scene,
            sample,
            self.revision,
            self.wall_dim(ui),
            self.prev_texture.is_some(),
        );
        if self.backdrop.is_none() {
            ui.set_wall_crossfade(if sample.mode.is_none() {
                1.0
            } else {
                sample.alpha
            });
        }
        let resident = desired_none || self.revision > 0;
        if ui.get_backdrop_resident() != resident {
            ui.set_backdrop_resident(resident);
        }
        scene
    }

    fn draw_backdrop(&mut self, ui: &Launcher, mut scene: Scene) {
        if self.backdrop.is_none() {
            return;
        }
        let opaque_overlay = is_home_occluded(ui) && !self.is_crossfading();
        if opaque_overlay {
            if let Some(damage) = self.damage.as_mut() {
                damage.reset();
            }
            return;
        }
        if scene.tint_art[3] == 1. {
            scene.tint_art[..3].fill(0.);
            scene.lower = [0.; 3];
        }
        let clip = self
            .damage
            .as_mut()
            .and_then(|d| d.update(ui, scene, ui.get_glint()));
        if let Some(backdrop) = self.backdrop.as_ref()
            && let Err(error) = backdrop.draw(self, ui, scene, clip)
        {
            eprintln!("ES2 Backdrop: {error}");
            self.release_backdrop(ui);
            self.damage = None;
            self.scratch =
                Some(i_slint_renderer_skia::OpaqueBackground::register_scratch(ui.window()));
            self.sync_fallback_images(ui);
        }
    }
}

#[derive(Default)]
pub(super) struct Resume {
    pub es3: std::cell::Cell<bool>,
    pub pending: std::cell::Cell<bool>,
    pub close_revealed: std::cell::Cell<bool>,
    surface: std::cell::RefCell<Option<Glass>>,
}

impl Resume {
    // Called after the Android adapter has detached its window. Full
    // teardown (including ES2) already removed the surface from this slot.
    pub fn detached(&self, ui: &Launcher, android: &Android) {
        let mut slot = self.surface.borrow_mut();
        let Some(surface) = slot.as_mut() else { return };
        stop_movie(android);
        surface.set_parked(true);
        surface.streaming = false;
        surface.last = None;
        if let Some(damage) = &mut surface.damage {
            damage.reset();
        }
        surface.backdrop_mode = BackdropMode::None;
        surface.pending_mode = BackdropMode::None;
        surface.wall = 0;
        surface.art_serial = 0;
        surface.wall_transition.reset();
        delete_tex_pair(&surface.gl, surface.art.take());
        delete_tex_pair(&surface.gl, surface.prev_art.take());
        delete_tex_pair(&surface.gl, surface.pending_art.take());
        if let Some(optics) = &mut surface.optics {
            optics.clear_sheet(&surface.gl, ui);
            optics.drop_poster_tex(&surface.gl);
            optics.invalidate();
        }
        if let Some(popover) = &mut surface.popover {
            popover.clear_targets(&surface.gl, ui);
        }
        surface.release_home_snap(ui);
        surface.launch_captured = false;
        ui.set_backdrop_resident(false);
        ui.set_switcher_home_capturing(false);
        ui.set_menu_capturing(false);
        ui.set_menu_progress(0.0);
        ui.set_menu_glass(Image::default());
    }
}

pub(super) fn install(
    ui: &Launcher,
    android: Arc<Android>,
    resume: std::rc::Rc<Resume>,
    state_ref: std::rc::Weak<std::cell::RefCell<super::State>>,
) {
    let weak = ui.as_weak();

    let mut prepare = false;
    let mut menu_prime_pending = true;
    let mut transition = crate::transition::Transition::default();
    let mut folder_transition = crate::transition::FolderTransition::default();
    let mut switcher_transition = crate::transition::SwitcherTransition::default();
    let mut menu_transition = crate::transition::MenuTransition::default();
    let mut panel_transition = crate::transition::PanelTransition::default();
    let mut page_transition = crate::transition::PageTransition::default();
    let mut entrance_transition = crate::transition::EntranceTransition::default();
    let mut gear_transition = WallTransition::default();
    let mut gear_shown = false;
    let mut gear_move_id = 0i32;
    let mut basic: Option<BasicWall> = None;
    let result = ui.window().set_rendering_notifier(move |state, api| {
        let Some(ui) = weak.upgrade() else { return };
        // Apply the menu and Settings gear poses before both the GL pass and the Slint traversal.
        // Back now paints the first release step immediately, without submitting
        // a duplicate settled frame. Capture still reads the clean grid below.
        if matches!(state, RenderingState::BeforeRendering) {
            let now = std::time::Instant::now();
            let want_gear = ui.get_settled_gear();
            let move_id = ui.get_shelf_move_id();
            if want_gear != gear_shown {
                let dir = if move_id != gear_move_id {
                    gear_move_id = move_id;
                    ui.get_shelf_direction().clamp(-1, 1) as i8
                } else {
                    0
                };
                gear_shown = want_gear;
                let animate = ui.get_enable_motion() && ui.get_active() && ui.get_entrance() >= 1.;
                if want_gear {
                    gear_transition.start(WallMode::GradToTex, dir, 0., animate);
                    if !animate {
                        ui.set_gear_alpha(1.);
                        ui.set_gear_slide(0.);
                    }
                } else {
                    gear_transition.start(WallMode::TexToGrad, 0, 0., animate);
                    if !animate {
                        ui.set_gear_alpha(0.);
                        ui.set_gear_slide(0.);
                    }
                }
            } else if move_id != gear_move_id {
                gear_move_id = move_id;
            }
            if gear_transition.is_active() {
                let sample = gear_transition.sample(now);
                ui.set_gear_alpha(sample.alpha);
                ui.set_gear_slide(sample.offset);
                if sample.active {
                    ui.window().request_redraw();
                }
            }
            let has_menu = ui.get_menu_items().row_count() > 0;
            let mstep = menu_transition.step(
                ui.get_menu_open(),
                ui.get_menu_capturing(),
                has_menu,
                ui.get_enable_motion(),
                now,
            );
            if let Some(progress) = mstep.progress {
                ui.set_menu_release(mstep.release);
                ui.set_menu_progress(progress);
            }
            if mstep.closed {
                let weak = ui.as_weak();
                slint::Timer::single_shot(std::time::Duration::ZERO, move || {
                    if let Some(ui) = weak.upgrade() {
                        ui.invoke_menu_closed();
                    }
                });
            }
            if mstep.redraw {
                ui.window().request_redraw();
            }
        }
        if matches!(state, RenderingState::AfterRendering) {
            // Run deferred post-Stop refresh once the return animation finishes or
            // while App Switcher is settled/opaque so Home tiles never flicker on close.
            let switcher_ready_for_refresh = !ui.get_switcher_home_capturing()
                && !ui.get_switcher_animating()
                && !ui.get_switcher_launching();
            let entrance_ready_for_refresh = !ui.get_starting() && ui.get_entrance() >= 1.0;
            if resume.pending.get()
                && !ui.get_closing()
                && !ui.get_launching()
                && entrance_ready_for_refresh
                && switcher_ready_for_refresh
            {
                resume.pending.set(false);
                let weak = ui.as_weak();
                let state = state_ref.clone();
                slint::Timer::single_shot(std::time::Duration::ZERO, move || {
                    if let Some(ui) = weak.upgrade()
                        && let Some(state) = state.upgrade()
                    {
                        let mut state = state.borrow_mut();
                        if state.visible {
                            state.relocalize(&ui);
                            state.refresh_async(&ui);
                        }
                    }
                });
            }
            if ui.get_prepare_controls() {
                ui.set_prepare_controls(false);
            } else if prepare && (ui.get_optics_ready() || ui.get_es2_dock().size().width > 0) {
                prepare = false;
                ui.set_prepare_controls(true);
            }
            if ui.get_await_frame() {
                ui.set_await_frame(false);
            }
            if !ui.get_settings_title().is_empty() {
                menu_prime_pending = true;
            } else if ui.get_prepare_menu() {
                // Use the existing post-entrance preparation frames. Link once
                // per GL context, away from the first user-triggered capture.
                if ui.get_menu_prime() == 0
                    && ui.get_active()
                    && !ui.get_menu_open()
                    && !ui.get_menu_visible()
                    && let Some(surface) = resume.surface.borrow_mut().as_mut()
                {
                    surface.prepare_popover();
                }
                if ui.get_menu_prime() < 2 {
                    ui.set_menu_prime(ui.get_menu_prime() + 1);
                    ui.window().request_redraw();
                } else {
                    ui.set_prepare_menu(false);
                    ui.set_menu_primed(true);
                }
            } else if menu_prime_pending
                && !ui.get_await_frame()
                && ui.get_entrance() >= 1.
                && ui.get_active()
                && !ui.get_launching()
                && !ui.get_closing()
            {
                menu_prime_pending = false;
                let weak = ui.as_weak();
                let state = state_ref.clone();
                slint::Timer::single_shot(std::time::Duration::ZERO, move || {
                    if let Some(ui) = weak.upgrade()
                        && let Some(state) = state.upgrade()
                    {
                        state.borrow_mut().prime_menu(&ui);
                    }
                });
            }
            // Advance transition time strictly after painting each frame so
            // cache uploads, InitWindow or Binder IPC never compress the curve.
            let menu_fade = ui.get_menu_fade_mode();
            let desired = if ui.get_launching() {
                if ui.get_settings_title().is_empty() {
                    crate::transition::Mode::OpenApp
                } else {
                    crate::transition::Mode::OpenMenu
                }
            } else if ui.get_closing() {
                if ui.get_settings_title().is_empty() {
                    crate::transition::Mode::CloseApp
                } else {
                    crate::transition::Mode::CloseMenu
                }
            } else if menu_fade == 1 {
                crate::transition::Mode::FadeOpenMenu
            } else if menu_fade == 2 {
                crate::transition::Mode::FadeCloseMenu
            } else {
                crate::transition::Mode::Idle
            };
            let is_fade_menu = matches!(
                desired,
                crate::transition::Mode::FadeOpenMenu | crate::transition::Mode::FadeCloseMenu
            );
            let step = transition.step(
                desired,
                if is_fade_menu { true } else { ui.get_captured() },
                ui.get_menu_primed(),
                resume.close_revealed.get(),
                std::time::Instant::now(),
            );
            if let Some(preparing) = step.preparing {
                ui.set_preparing_transition(preparing);
            }
            if let Some(progress) = step.progress {
                if is_fade_menu {
                    ui.set_settings_open(progress);
                    if (desired == crate::transition::Mode::FadeOpenMenu && progress >= 1.0)
                        || (desired == crate::transition::Mode::FadeCloseMenu && progress <= 0.0)
                    {
                        ui.set_menu_fade_mode(0);
                        ui.set_preparing_transition(false);
                    }
                } else {
                    ui.set_transition_progress(progress);
                }
            }
            if step.redraw {
                ui.window().request_redraw();
            }
            let has_folder = ui.get_folder_applications().row_count() > 0;
            let fstep = folder_transition.step(
                ui.get_folder_open(),
                has_folder,
                ui.get_enable_motion(),
                std::time::Instant::now(),
            );
            if let Some(preparing) = fstep.preparing {
                ui.set_folder_preparing(preparing);
            }
            if let Some(progress) = fstep.progress {
                ui.set_folder_progress(progress);
            }
            if fstep.closed {
                let weak = ui.as_weak();
                slint::Timer::single_shot(std::time::Duration::ZERO, move || {
                    if let Some(ui) = weak.upgrade() {
                        ui.invoke_folder_closed();
                    }
                });
            }
            if fstep.redraw {
                ui.window().request_redraw();
            }
            let has_switcher = ui.get_switcher_cards().row_count() > 0;
            let sstep = switcher_transition.step(
                ui.get_switcher_epoch(),
                ui.get_switcher_open(),
                ui.get_switcher_home_capturing(),
                has_switcher,
                ui.get_switcher_launching(),
                ui.get_switcher_focused() as f32,
                ui.get_switcher_dismissing(),
                ui.get_switcher_bump_seq(),
                ui.get_enable_motion(),
                std::time::Instant::now(),
            );
            let was_animating = ui.get_switcher_animating();
            if (ui.get_switcher_open_p() - sstep.open_p).abs() > 1e-5 {
                ui.set_switcher_open_p(sstep.open_p);
            }
            if (ui.get_switcher_launch_p() - sstep.launch_p).abs() > 1e-5 {
                ui.set_switcher_launch_p(sstep.launch_p);
            }
            if (ui.get_switcher_scroll_pos() - sstep.scroll_pos).abs() > 1e-5 {
                ui.set_switcher_scroll_pos(sstep.scroll_pos);
            }
            if (ui.get_switcher_dismiss_p() - sstep.dismiss_p).abs() > 1e-5 {
                ui.set_switcher_dismiss_p(sstep.dismiss_p);
            }
            if (ui.get_switcher_home_bump() - sstep.home_bump).abs() > 1e-5 {
                ui.set_switcher_home_bump(sstep.home_bump);
            }
            if was_animating != sstep.animating {
                ui.set_switcher_animating(sstep.animating);
            }
            if sstep.closed {
                let weak = ui.as_weak();
                slint::Timer::single_shot(std::time::Duration::ZERO, move || {
                    if let Some(ui) = weak.upgrade() {
                        ui.invoke_switcher_closed();
                    }
                });
            }
            if sstep.launch_ready {
                let weak = ui.as_weak();
                slint::Timer::single_shot(std::time::Duration::ZERO, move || {
                    if let Some(ui) = weak.upgrade() {
                        ui.invoke_switcher_launch_ready();
                    }
                });
            }
            if sstep.dismiss_done {
                let weak = ui.as_weak();
                slint::Timer::single_shot(std::time::Duration::ZERO, move || {
                    if let Some(ui) = weak.upgrade() {
                        ui.invoke_switcher_dismiss_finished();
                    }
                });
            }
            if was_animating && !sstep.animating && has_switcher {
                let weak = ui.as_weak();
                slint::Timer::single_shot(std::time::Duration::ZERO, move || {
                    if let Some(ui) = weak.upgrade() {
                        ui.invoke_switcher_poll();
                    }
                });
            }
            if sstep.redraw {
                ui.window().request_redraw();
            }
            let pstep = panel_transition.step(
                ui.get_panel() >= 0,
                ui.get_panel_instant_close(),
                ui.get_enable_motion(),
                std::time::Instant::now(),
            );
            if let Some(progress) = pstep.progress {
                ui.set_panel_progress(progress);
            }
            if pstep.redraw {
                ui.window().request_redraw();
            }
            let pgstep = page_transition.step(
                ui.get_page_seq(),
                ui.get_has_outgoing(),
                ui.get_enable_motion(),
                std::time::Instant::now(),
            );
            if let Some(progress) = pgstep.progress {
                ui.set_page_progress_value(progress);
            }
            if pgstep.redraw {
                ui.window().request_redraw();
            }
            let estep = entrance_transition.step(
                ui.get_starting(),
                ui.get_enable_motion(),
                std::time::Instant::now(),
            );
            if let Some(progress) = estep.progress {
                ui.set_entrance_progress(progress);
            }
            if estep.redraw {
                ui.window().request_redraw();
            }
            let crossfading = basic.as_ref().is_some_and(BasicWall::is_crossfading)
                || resume
                    .surface
                    .borrow()
                    .as_ref()
                    .is_some_and(Glass::is_crossfading);
            if crossfading {
                ui.window().request_redraw();
            }
            if ui.get_menu_capturing() {
                if let Some(wall) = basic.as_mut() {
                    wall.capture_popover(&ui);
                } else {
                    let mut slot = resume.surface.borrow_mut();
                    if let Some(surface) = slot.as_mut() {
                        surface.capture_popover(&ui);
                    } else {
                        ui.set_menu_capturing(false);
                    }
                }
            }
            // Capture the real live altvOS Home Screen framebuffer for the App Switcher:
            // 1) Frame 0 when opening App Switcher from Home (live GPU texture, < 0.5 ms),
            // 2) Frame 0 when launching an app from Home (persisted to _home.jpg once settled).
            if ui.get_switcher_home_capturing() {
                if let Some(wall) = basic.as_mut() {
                    wall.capture_home_snap(&ui, true);
                } else if let Some(surface) = resume.surface.borrow_mut().as_mut() {
                    surface.capture_home_snap(&ui, true);
                }
                ui.set_switcher_home_capturing(false);
                ui.window().request_redraw();
            }
            let launching_app = ui.get_launching() && ui.get_settings_title().is_empty();
            if launching_app && ui.get_transition_progress() <= 0.001 && !ui.get_switcher_open() {
                if let Some(wall) = basic.as_mut() {
                    if !wall.launch_captured {
                        wall.launch_captured = true;
                        wall.capture_home_snap(&ui, false);
                    }
                } else if let Some(surface) = resume.surface.borrow_mut().as_mut()
                    && !surface.launch_captured
                {
                    surface.launch_captured = true;
                    surface.capture_home_snap(&ui, false);
                }
            } else if !launching_app {
                if let Some(wall) = basic.as_mut() {
                    wall.launch_captured = false;
                } else if let Some(surface) = resume.surface.borrow_mut().as_mut() {
                    surface.launch_captured = false;
                }
            }
            // Only persist _home.jpg when leaving altvOS for an external app;
            // while inside App Switcher the Home card displays the live GPU texture
            // directly, so glReadPixels never stalls open/scroll animations.
            let can_persist_home = (launching_app && ui.get_transition_progress() >= 0.96)
                || (ui.get_switcher_launching() && ui.get_switcher_launch_p() >= 0.97);
            if can_persist_home {
                if let Some(wall) = basic.as_mut() {
                    wall.persist_home_snap(&android);
                } else if let Some(surface) = resume.surface.borrow_mut().as_mut() {
                    surface.persist_home_snap(&android);
                }
            }
            if !ui.get_switcher_open()
                && ui.get_switcher_cards().row_count() == 0
                && !ui.get_switcher_home_capturing()
                && !launching_app
            {
                if let Some(wall) = basic.as_mut() {
                    if wall.home_snap.is_some() && !wall.has_pending_home_persist() {
                        wall.park_home_snap(&ui);
                    }
                } else if let Some(surface) = resume.surface.borrow_mut().as_mut()
                    && surface.home_snap.is_some()
                    && !surface.home_snap_persist
                {
                    surface.release_home_snap(&ui);
                }
            }
        }
        let GraphicsAPI::NativeOpenGL { get_proc_address } = api else {
            return;
        };
        let mut slot = resume.surface.borrow_mut();
        let glass = &mut *slot;
        // Slint makes this window's GL context current for these callbacks.
        match state {
            RenderingState::RenderingSetup => {
                let gl = unsafe { Context::from_loader_function_cstr(get_proc_address) };
                resume.es3.set(gl.version().major >= 3);
                if gl.version().major < 3 {
                    let backdrop = match es2::Backdrop::new(&gl) {
                        Ok(b) => Some(b),
                        Err(error) => {
                            eprintln!("ES2 Backdrop: {error}");
                            None
                        }
                    };
                    let has_backdrop = backdrop.is_some();
                    ui.set_es2_backdrop_ready(has_backdrop);
                    let damage = has_backdrop
                        .then(|| damage::FrameDamage::new(&ui))
                        .flatten();
                    let scratch = if damage.is_some() {
                        None
                    } else if has_backdrop {
                        Some(i_slint_renderer_skia::OpaqueBackground::register(
                            ui.window(),
                        ))
                    } else {
                        Some(i_slint_renderer_skia::OpaqueBackground::register_scratch(
                            ui.window(),
                        ))
                    };
                    let (dock, dock_failed, panel, panel_failed) = if ui.get_enable_glass() {
                        let (dock, dock_failed) = match es2::Dock::new(&gl) {
                            Ok(d) => (Some(d), false),
                            Err(error) => {
                                eprintln!("ES2 Dock: {error}");
                                (None, true)
                            }
                        };
                        let (panel, panel_failed) = match es2::Panel::new(&gl) {
                            Ok(p) => (Some(p), false),
                            Err(error) => {
                                eprintln!("ES2 Control Centre: {error}");
                                (None, true)
                            }
                        };
                        (dock, dock_failed, panel, panel_failed)
                    } else {
                        (None, false, None, false)
                    };
                    let (home_snap, home_snap_failed) = match es2::HomeSnap::new(&gl) {
                        Ok(s) => (Some(s), false),
                        Err(error) => {
                            eprintln!("ES2 HomeSnap: {error}");
                            (None, true)
                        }
                    };
                    prepare = panel.is_some();
                    basic = Some(BasicWall {
                        backdrop,
                        dock,
                        dock_failed,
                        panel,
                        panel_failed,
                        popover: None,
                        popover_failed: false,
                        home_snap,
                        home_snap_failed,
                        launch_captured: false,
                        damage,
                        scratch,
                        scratch_tracker: ScratchTracker::default(),
                        gl,
                        texture: None,
                        soft_texture: None,
                        prev_texture: None,
                        prev_soft_texture: None,
                        pending_texture: None,
                        pending_soft_texture: None,
                        pending_mode: BackdropMode::None,
                        wall_transition: WallTransition::default(),
                        last_move_id: ui.get_shelf_move_id(),
                        backdrop_mode: BackdropMode::None,
                        source_rev: -1,
                        revision: 0,
                        size: [0; 2],
                    });
                    return;
                }
                match Glass::new(gl, &ui) {
                    Ok(surface) => {
                        prepare = surface.optics.is_some();
                        // The texture belongs to this window and stays alive until teardown.
                        let image = borrow_rgba(surface.output, [WIDTH as u32, HEIGHT as u32]);
                        if let Some(lenses) = &surface.optics {
                            lenses.install(&ui);
                        }
                        ui.set_glass(image);
                        ui.set_glass_ready(true);
                        *glass = Some(surface);
                    }
                    Err(error) => eprintln!("Dock shader: {error}"),
                }
            }
            RenderingState::BeforeRendering => {
                let switcher_prewarm = !ui.get_switcher_home_capturing()
                    && ui.get_switcher_cards().row_count() > 0
                    && (!ui.get_switcher_open()
                        || (!ui.get_switcher_animating() && !ui.get_switcher_launching()));
                if let Some(wall) = &mut basic {
                    wall.begin_frame(&ui);
                    wall.sync_popover(&ui);
                    let dock_unready = ui.get_enable_glass()
                        && !wall.dock_failed
                        && wall.dock.as_ref().is_none_or(|d| !d.is_ready());
                    let prewarm = switcher_prewarm && (!ui.get_backdrop_resident() || dock_unready);
                    let occluded = is_home_occluded(&ui)
                        && !prewarm
                        && !ui.get_check_wall()
                        && !wall.is_crossfading();
                    if !occluded {
                        // Finish all offscreen FBO work (Dock + Control Center) BEFORE
                        // writing to framebuffer 0 so Mali-470 never flushes/reloads tiles mid-frame.
                        let scene = wall.prepare_scene(&ui, &android, prewarm);
                        wall.render_dock(&ui, scene, prewarm);
                        wall.render_panel(&ui);
                        wall.draw_backdrop(&ui, scene);
                    } else {
                        wall.render_panel(&ui);
                        if let Some(damage) = wall.damage.as_mut() {
                            damage.reset();
                        }
                    }
                }
                if let Some(surface) = glass.as_mut() {
                    surface.sync_popover(&ui);
                    if let Err(error) = surface.render(&ui, &android, switcher_prewarm) {
                        eprintln!("Dock rendering: {error}");
                        Optics::detach(&ui);
                        ui.set_menu_capturing(false);
                        ui.set_menu_glass(Image::default());
                        ui.set_glass_ready(false);
                        ui.set_glass(Image::default());
                        if let Some(surface) = glass.take() {
                            stop_movie(&android);
                            surface.release();
                        }
                    }
                }
            }
            RenderingState::RenderingTeardown => {
                if let Some(mut wall) = basic.take() {
                    wall.release_backdrop(&ui);
                    wall.release_popover(&ui);
                    wall.release_home_snap(&ui);
                    wall.release_panel(&ui);
                    wall.release_dock(&ui);
                    wall.clear(&ui);
                }
                Optics::detach(&ui);
                ui.set_backdrop_resident(false);
                ui.set_switcher_home_capturing(false);
                ui.set_switcher_home_preview(Image::default());
                ui.set_menu_capturing(false);
                ui.set_menu_progress(0.0);
                ui.set_menu_glass(Image::default());
                ui.set_glass_ready(false);
                ui.set_glass(Image::default());
                if let Some(surface) = glass.take() {
                    stop_movie(&android);
                    surface.release();
                }
            }
            _ => {}
        }
    });
    ui.set_frame_notifications(result.is_ok());
    if let Err(error) = result {
        eprintln!("Dock renderer: {error:?}");
    }
}

// Full-screen colour field with optional artwork crossfade. Keep the
// general program as fallback on drivers that reject this specialization.
struct Gradient {
    shader: glow::Program,
    start: glow::UniformLocation,
    end: glow::UniformLocation,
    dim_color: Option<glow::UniformLocation>,
}

impl Gradient {
    fn new(gl: &Context, artwork: bool) -> Option<Self> {
        let source = include_str!("../../ui/gradient.frag");
        let shader = if artwork {
            program_es3(
                gl,
                &source.replacen("#version 300 es", "#version 300 es\n#define ARTWORK", 1),
            )
        } else {
            program_es3(gl, source)
        }
        .ok()?;
        unsafe {
            match (
                gl.get_uniform_location(shader, "first"),
                gl.get_uniform_location(shader, "last"),
            ) {
                (Some(start), Some(end)) => Some(Self {
                    shader,
                    start,
                    end,
                    dim_color: gl.get_uniform_location(shader, "dimColor"),
                }),
                _ => {
                    gl.delete_program(shader);
                    None
                }
            }
        }
    }
}

struct WallProgram {
    shader: glow::Program,
    mix: glow::UniformLocation,
    dim_color: Option<glow::UniformLocation>,
    prev_mix: Option<glow::UniformLocation>,
    wall_offset: Option<glow::UniformLocation>,
}

impl WallProgram {
    fn new(gl: &Context, source: &str) -> Option<Self> {
        let shader = program_es3(gl, source).ok()?;
        unsafe {
            let Some(mix) = gl.get_uniform_location(shader, "layer") else {
                gl.delete_program(shader);
                return None;
            };
            let old = gl.get_parameter_program(glow::CURRENT_PROGRAM);
            gl.use_program(Some(shader));
            for (name, unit) in [("softArtwork", 1), ("prevArtwork", 4), ("prevSoftArtwork", 5)] {
                if let Some(loc) = gl.get_uniform_location(shader, name) {
                    gl.uniform_1_i32(Some(&loc), unit);
                }
            }
            gl.use_program(old);
            Some(Self {
                shader,
                mix,
                dim_color: gl.get_uniform_location(shader, "dimColor"),
                prev_mix: gl.get_uniform_location(shader, "prevMix"),
                wall_offset: gl.get_uniform_location(shader, "wallOffset"),
            })
        }
    }
}

// Full-screen wallpaper animation has no need for the video, poster or
// refraction branches. Specialized Dock-row variants avoid unused samplers.
struct WallPass {
    base: WallProgram,
    slide: Option<WallProgram>,
    shift: Option<WallProgram>,
    soft_only: Option<WallProgram>,
    soft_mix: Option<WallProgram>,
    entrance: Option<WallProgram>,
}

impl WallPass {
    fn new(gl: &Context) -> Option<Self> {
        let source = include_str!("../../ui/wall.frag");
        let base = WallProgram::new(gl, source)?;
        let slide = WallProgram::new(
            gl,
            &source.replacen("#version 300 es", "#version 300 es\n#define WALL_SLIDE", 1),
        );
        let shift = WallProgram::new(
            gl,
            &source.replacen("#version 300 es", "#version 300 es\n#define WALL_SHIFT", 1),
        );
        let soft_only = WallProgram::new(
            gl,
            &source.replacen("#version 300 es", "#version 300 es\n#define WALL_SOFT_ONLY", 1),
        );
        let soft_mix = WallProgram::new(
            gl,
            &source.replacen("#version 300 es", "#version 300 es\n#define WALL_SOFT_MIX", 1),
        );
        let entrance = WallProgram::new(
            gl,
            &source.replacen("#version 300 es", "#version 300 es\n#define WALL_ENTRANCE", 1),
        );
        Some(Self {
            base,
            slide,
            shift,
            soft_only,
            soft_mix,
            entrance,
        })
    }

    fn release(self, gl: &Context) {
        unsafe {
            gl.delete_program(self.base.shader);
            for p in [
                self.slide,
                self.shift,
                self.soft_only,
                self.soft_mix,
                self.entrance,
            ]
            .into_iter()
            .flatten()
            {
                gl.delete_program(p.shader);
            }
        }
    }
}

struct DockProgramEs3 {
    shader: glow::Program,
    panel: glow::UniformLocation,
    crop: glow::UniformLocation,
    wall_dim: glow::UniformLocation,
    dim_color: Option<glow::UniformLocation>,
    entrance: Option<glow::UniformLocation>,
    layer: Option<glow::UniformLocation>,
    prev_mix: Option<glow::UniformLocation>,
    wall_offset: Option<glow::UniformLocation>,
}

impl DockProgramEs3 {
    fn variant(gl: &Context, source: &str, name: &str) -> Option<Self> {
        let src = source.replacen("#version 300 es", &format!("#version 300 es\n#define {name}"), 1);
        let shader = program_es3(gl, &src).ok()?;
        unsafe {
            let loc = |k| gl.get_uniform_location(shader, k);
            let (Some(panel), Some(crop), Some(wall_dim)) =
                (loc("panel"), loc("crop"), loc("wallDim"))
            else {
                gl.delete_program(shader);
                return None;
            };
            let old = gl.get_parameter_program(glow::CURRENT_PROGRAM);
            gl.use_program(Some(shader));
            for (u, unit) in [("softArtwork", 1), ("prevArtwork", 4), ("prevSoftArtwork", 5)] {
                if let Some(l) = loc(u) {
                    gl.uniform_1_i32(Some(&l), unit);
                }
            }
            gl.use_program(old);
            Some(Self {
                shader,
                panel,
                crop,
                wall_dim,
                dim_color: loc("dimColor"),
                entrance: loc("entrance"),
                layer: loc("layer"),
                prev_mix: loc("prevMix"),
                wall_offset: loc("wallOffset"),
            })
        }
    }
}

// Specialized ES 3 Dock programs mirroring ES 2 Dock variants: compile out VIDEO,
// poster, backgroundAt() and unused samplers from Mali-G31's register file.
struct DockPass {
    clear: Option<DockProgramEs3>,
    soft: Option<DockProgramEs3>,
    lift: Option<DockProgramEs3>,
    slide: Option<DockProgramEs3>,
    entrance: Option<DockProgramEs3>,
}

impl DockPass {
    fn new(gl: &Context) -> Self {
        let source = include_str!("../../ui/dock-es3.frag");
        Self {
            clear: DockProgramEs3::variant(gl, source, "DOCK_CLEAR"),
            soft: DockProgramEs3::variant(gl, source, "DOCK_SOFT"),
            lift: DockProgramEs3::variant(gl, source, "DOCK_LIFT"),
            slide: DockProgramEs3::variant(gl, source, "DOCK_SLIDE"),
            entrance: DockProgramEs3::variant(gl, source, "DOCK_ENTRANCE"),
        }
    }

    fn release(self, gl: &Context) {
        unsafe {
            for p in [self.clear, self.soft, self.lift, self.slide, self.entrance]
                .into_iter()
                .flatten()
            {
                gl.delete_program(p.shader);
            }
        }
    }
}

const POP_BLUR_W: i32 = POP_BLUR_ES3[0];
const POP_BLUR_H: i32 = POP_BLUR_ES3[1];

struct PopoverGlass {
    blur_prog: glow::Program,
    step_dir: glow::UniformLocation,
    card_prog: glow::Program,
    rect_loc: glow::UniformLocation,
    params_loc: glow::UniformLocation,
    targets: Option<PopoverTargets>,
    captured: bool,
    last_key: Option<PopoverKey>,
}

// Keep the full-size targets lazy even when the programs are already linked.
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
                let t = texture(gl, w, h, None)?;
                textures.push(t);
                Ok::<_, String>(t)
            };
            Ok(Self {
                raw: make(POP_BLUR_W, POP_BLUR_H)?,
                tmp: make(POP_BLUR_W, POP_BLUR_H)?,
                blur: make(POP_BLUR_W, POP_BLUR_H)?,
                card: make(POP_CARD_W, POP_CARD_H)?,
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
            for texture in [self.raw, self.tmp, self.blur, self.card] {
                gl.delete_texture(texture);
            }
        }
    }
}

impl PopoverGlass {
    fn new(gl: &Context) -> Result<Self, String> {
        let blur_prog = program_es3(gl, include_str!("../../ui/menu-blur.frag"))?;
        let card_prog = program_es3(gl, include_str!("../../ui/popover-glass.frag"))
            .inspect_err(|_| unsafe { gl.delete_program(blur_prog) })?;
        let result = (|| unsafe {
            let uniform = |p, name| {
                gl.get_uniform_location(p, name)
                    .ok_or_else(|| format!("Missing popover uniform {name}"))
            };
            let step_dir = uniform(blur_prog, "step_dir")?;
            let rect_loc = uniform(card_prog, "rect")?;
            let params_loc = uniform(card_prog, "params")?;
            let current = gl.get_parameter_program(glow::CURRENT_PROGRAM);
            gl.use_program(Some(card_prog));
            gl.uniform_1_i32(gl.get_uniform_location(card_prog, "blurTex").as_ref(), 0);
            gl.uniform_1_i32(gl.get_uniform_location(card_prog, "rawTex").as_ref(), 1);
            gl.use_program(current);
            Ok(Self {
                blur_prog,
                step_dir,
                card_prog,
                rect_loc,
                params_loc,
                targets: None,
                captured: false,
                last_key: None,
            })
        })();
        if result.is_err() {
            unsafe {
                gl.delete_program(card_prog);
                gl.delete_program(blur_prog);
            }
        }
        result
    }

    fn clear_targets(&mut self, gl: &Context, ui: &Launcher) {
        self.captured = false;
        self.last_key = None;
        ui.set_menu_glass(Image::default());
        if let Some(targets) = self.targets.take() {
            targets.release(gl);
        }
    }

    unsafe fn draw_card(&mut self, gl: &Context, fbo: glow::Framebuffer, ui: &Launcher) {
        let Some(targets) = &self.targets else { return };
        let Some(p) = PopoverDrawParams::from_ui(ui) else {
            return;
        };
        unsafe {
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(fbo));
            gl.framebuffer_texture_2d(
                glow::DRAW_FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(targets.card),
                0,
            );
            // The capsule often covers only a fraction of the backing texture.
            // Shade at display resolution, keeping the allocation stable.
            gl.viewport(0, 0, p.glass_w, p.glass_h);
            gl.active_texture(glow::TEXTURE1);
            gl.bind_texture(glow::TEXTURE_2D, Some(targets.raw));
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(targets.blur));
            gl.use_program(Some(self.card_prog));
            gl.uniform_4_f32_slice(Some(&self.rect_loc), &p.rect);
            gl.uniform_4_f32(Some(&self.params_loc), p.aspect, p.radius, p.light, 0.);
            // Linear filtering may sample one texel beyond the clipped edge.
            gl.clear_buffer_f32_slice(glow::COLOR, 0, &[0.; 4]);
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
        }
        self.last_key = Some(PopoverKey::from_ui(ui));
    }

    fn release(mut self, gl: &Context) {
        if let Some(t) = self.targets.take() {
            t.release(gl);
        }
        unsafe {
            gl.delete_program(self.blur_prog);
            gl.delete_program(self.card_prog);
        }
    }
}

struct Glass {
    parked: bool,
    movie: Option<glow::Texture>,
    streaming: bool,
    serial: u32,
    optics: Option<Optics>,
    popover: Option<PopoverGlass>,
    popover_failed: bool,
    home_snap: Option<glow::Texture>,
    home_snap_rgba: bool,
    home_snap_valid: bool,
    home_snap_persist: bool,
    launch_captured: bool,
    damage: Option<damage::FrameDamage>,
    gl: Context,
    background: glow::Program,
    playing: Option<glow::UniformLocation>,
    transform: Option<glow::UniformLocation>,
    wall_dim: Option<glow::UniformLocation>,
    dim_color: Option<glow::UniformLocation>,
    prev_mix: Option<glow::UniformLocation>,
    wall_offset: Option<glow::UniformLocation>,
    gradient: Option<Gradient>,
    artwork: Option<Gradient>,
    wall_pass: Option<WallPass>,
    dock_pass: DockPass,
    panel: glow::UniformLocation,
    crop: glow::UniformLocation,
    scene: glow::UniformLocation,
    lower: glow::UniformLocation,
    entrance: glow::UniformLocation,
    layer: glow::UniformLocation,
    backdrop_mode: BackdropMode,
    pending_mode: BackdropMode,
    wall: i32,
    art_serial: i32,
    art: Option<[glow::Texture; 2]>,
    prev_art: Option<[glow::Texture; 2]>,
    pending_art: Option<[glow::Texture; 2]>,
    wall_transition: WallTransition,
    last_move_id: i32,
    output: glow::Texture,
    framebuffer: glow::Framebuffer,
    last: Option<(Scene, f32)>,
}

impl Glass {
    fn new(gl: Context, ui: &Launcher) -> Result<Self, String> {
        unsafe {
            let src = include_str!("../../ui/backdrop.frag");
            let bg = if gl
                .supported_extensions()
                .contains("GL_OES_EGL_image_external_essl3")
            {
                program_es3(
                    &gl,
                    &src.replacen("#version 300 es", "#version 300 es\n#define VIDEO", 1),
                )
                .or_else(|_| program_es3(&gl, src))?
            } else {
                program_es3(&gl, src)?
            };
            let cleanup = || gl.delete_program(bg);
            let (Some(panel), Some(crop), Some(scene), Some(lower), Some(entrance), Some(layer)) = (
                gl.get_uniform_location(bg, "panel"),
                gl.get_uniform_location(bg, "crop"),
                gl.get_uniform_location(bg, "scene"),
                gl.get_uniform_location(bg, "lower"),
                gl.get_uniform_location(bg, "entrance"),
                gl.get_uniform_location(bg, "layer"),
            ) else {
                cleanup();
                return Err("Missing background or glass uniforms".into());
            };
            let output = texture(&gl, WIDTH, HEIGHT, None).inspect_err(|_| {
                cleanup();
            })?;
            let framebuffer = gl.create_framebuffer().inspect_err(|_| {
                gl.delete_texture(output);
                cleanup();
            })?;
            let previous = gl.get_parameter_framebuffer(glow::DRAW_FRAMEBUFFER_BINDING);
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(framebuffer));
            let complete = {
                gl.framebuffer_texture_2d(
                    glow::DRAW_FRAMEBUFFER,
                    glow::COLOR_ATTACHMENT0,
                    glow::TEXTURE_2D,
                    Some(output),
                    0,
                );
                gl.check_framebuffer_status(glow::DRAW_FRAMEBUFFER) == glow::FRAMEBUFFER_COMPLETE
            };
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, previous);
            let current = gl.get_parameter_program(glow::CURRENT_PROGRAM);
            gl.use_program(Some(bg));
            gl.uniform_1_i32(gl.get_uniform_location(bg, "softArtwork").as_ref(), 1);
            gl.uniform_1_i32(gl.get_uniform_location(bg, "prevArtwork").as_ref(), 4);
            gl.uniform_1_i32(gl.get_uniform_location(bg, "prevSoftArtwork").as_ref(), 5);
            let movie = gl.get_uniform_location(bg, "movie").and_then(|loc| {
                gl.uniform_1_i32(Some(&loc), 3);
                gl.create_texture().ok()
            });
            gl.use_program(current);
            let surface = Self {
                movie,
                streaming: false,
                serial: 0,
                damage: damage::FrameDamage::new(ui),
                optics: Optics::new(&gl, bg)
                    .map_err(|e| eprintln!("Control glass: {e}"))
                    .ok(),
                popover: None,
                popover_failed: false,
                home_snap: None,
                home_snap_rgba: false,
                home_snap_valid: false,
                home_snap_persist: false,
                launch_captured: false,
                background: bg,
                playing: gl.get_uniform_location(bg, "playing"),
                transform: gl.get_uniform_location(bg, "transform"),
                wall_dim: gl.get_uniform_location(bg, "wallDim"),
                dim_color: gl.get_uniform_location(bg, "dimColor"),
                prev_mix: gl.get_uniform_location(bg, "prevMix"),
                wall_offset: gl.get_uniform_location(bg, "wallOffset"),
                gradient: Gradient::new(&gl, false),
                artwork: Gradient::new(&gl, true),
                wall_pass: WallPass::new(&gl),
                dock_pass: DockPass::new(&gl),
                gl,
                panel,
                crop,
                scene,
                lower,
                entrance,
                layer,
                backdrop_mode: BackdropMode::None,
                pending_mode: BackdropMode::None,
                wall: 0,
                art_serial: 0,
                art: None,
                prev_art: None,
                pending_art: None,
                wall_transition: WallTransition::default(),
                last_move_id: ui.get_shelf_move_id(),
                parked: false,
                output,
                framebuffer,
                last: None,
            };
            if !complete {
                surface.release();
                return Err("Incomplete dock framebuffer".into());
            }
            Ok(surface)
        }
    }

    // Keep borrowed texture names valid across EGL window changes. Drop
    // their storage while hidden and restore it before the first draw.
    fn set_parked(&mut self, parked: bool) {
        if self.parked == parked {
            return;
        }
        self.parked = parked;
        let gl = &self.gl;
        unsafe {
            let previous = gl.get_parameter_texture(glow::TEXTURE_BINDING_2D);
            let resize = |texture, [w, h]: [i32; 2], levels, rgb565: bool| {
                let (internal, format, ty) = if rgb565 {
                    (glow::RGB565 as i32, glow::RGB, glow::UNSIGNED_SHORT_5_6_5)
                } else {
                    (glow::RGBA8 as i32, glow::RGBA, glow::UNSIGNED_BYTE)
                };
                gl.bind_texture(glow::TEXTURE_2D, Some(texture));
                for level in 0..if parked { levels } else { 1 } {
                    let [w, h] = if parked { [0, 0] } else { [w, h] };
                    gl.tex_image_2d(
                        glow::TEXTURE_2D,
                        level,
                        internal,
                        w,
                        h,
                        0,
                        format,
                        ty,
                        glow::PixelUnpackData::Slice(None),
                    );
                }
            };
            resize(self.output, [WIDTH, HEIGHT], 1, false);
            if let Some(optics) = &self.optics {
                optics.resize_targets(resize);
            }
            gl.bind_texture(glow::TEXTURE_2D, previous);
        }
    }

    fn is_crossfading(&self) -> bool {
        self.wall_transition.is_active()
    }

    fn render(
        &mut self,
        ui: &Launcher,
        android: &Android,
        switcher_prewarm: bool,
    ) -> Result<(), String> {
        self.set_parked(false);
        if let Some(damage) = &mut self.damage {
            damage.begin_frame(ui);
        }
        let occluded = is_home_occluded(ui);
        let needs_prewarm =
            switcher_prewarm && (!ui.get_backdrop_resident() || self.last.is_none());
        // Keep processing wallpaper uploads and video shutdown even under opaque overlays,
        // and silently pre-warm the wallpaper + Dock/Clock FBOs behind App Switcher so
        // returning Home never flashes an unloaded gradient.
        if occluded
            && !needs_prewarm
            && !ui.get_check_wall()
            && !self.streaming
            && !self.is_crossfading()
        {
            if let Some(damage) = &mut self.damage {
                damage.reset();
            }
            return Ok(());
        }
        let mut scene = Scene::current(ui);
        let [w, h] = scene.size;
        if w <= 0 || h <= 0 {
            return Ok(());
        }
        let gl = &self.gl;
        let desired = desired_backdrop(ui);
        let desired_none = desired == BackdropMode::None;
        let move_id = ui.get_shelf_move_id();
        if desired == BackdropMode::None {
            delete_tex_pair(gl, self.pending_art.take());
            self.pending_mode = BackdropMode::None;
            ui.set_loading_wall(false);
            ui.set_loading_brand(false);
            if self.backdrop_mode != BackdropMode::None {
                let wall_dim = if matches!(self.backdrop_mode, BackdropMode::Wallpaper) {
                    ui.get_wall_dim()
                } else {
                    0.
                };
                delete_tex_pair(gl, self.prev_art.take());
                self.backdrop_mode = BackdropMode::None;
                self.wall = 0;
                self.last_move_id = move_id;
                if ui.get_enable_motion()
                    && ui.get_active()
                    && ui.get_entrance() >= 1.
                    && self.art.is_some()
                    && self.art_serial > 0
                {
                    self.wall_transition
                        .start(WallMode::TexToGrad, 0, wall_dim, true);
                } else {
                    delete_tex_pair(gl, self.art.take());
                    self.art_serial = 0;
                    self.wall_transition.reset();
                }
            } else if !ui.get_active() {
                delete_tex_pair(gl, self.prev_art.take());
                delete_tex_pair(gl, self.art.take());
                self.art_serial = 0;
                self.wall_transition.reset();
            } else {
                self.last_move_id = move_id;
            }
        } else {
            let mode_changed = self.backdrop_mode != desired;
            let size_changed = self.last.is_none_or(|(last, _)| last.size != scene.size);
            if mode_changed || ui.get_check_wall() || self.art.is_none() || size_changed {
                ui.set_check_wall(false);
                let preserve = self.art.is_some()
                    && self.art_serial > 0
                    && ui.get_enable_motion()
                    && (mode_changed || !size_changed);
                if preserve {
                    if self.pending_art.is_none() {
                        let art = texture(gl, 1, 1, None)?;
                        let soft = texture(gl, 1, 1, None)
                            .inspect_err(|_| unsafe { gl.delete_texture(art) })?;
                        self.pending_art = Some([art, soft]);
                    }
                    let [art, soft] = self.pending_art.unwrap();
                    let current = if mode_changed || self.pending_mode != desired {
                        -1
                    } else {
                        self.wall
                    };
                    let status = match &desired {
                        BackdropMode::Brand(pkg) => {
                            ui.set_loading_wall(false);
                            brand_frame(android, ui, pkg, current, w, h, art, soft.0.get() as i32)
                        }
                        BackdropMode::Wallpaper => {
                            ui.set_loading_brand(false);
                            wallpaper_frame(android, ui, current, w, h, art, soft.0.get() as i32)
                        }
                        BackdropMode::None => 0,
                    };
                    if status > 0 && (mode_changed || status != self.wall) {
                        let dir = if mode_changed && move_id != self.last_move_id {
                            ui.get_shelf_direction().clamp(-1, 1) as i8
                        } else {
                            0
                        };
                        self.last_move_id = move_id;
                        generate_art_mips(gl, art);
                        delete_tex_pair(gl, self.prev_art.take());
                        let prev_wall_dim =
                            if self.wall_transition.mode() == Some(WallMode::TexToGrad) {
                                self.wall_transition.prev_wall_dim()
                            } else if matches!(self.backdrop_mode, BackdropMode::Wallpaper) {
                                ui.get_wall_dim()
                            } else {
                                0.
                            };
                        self.prev_art = self.art.take();
                        self.art = self.pending_art.take();
                        self.backdrop_mode = desired;
                        self.pending_mode = BackdropMode::None;
                        self.wall = status;
                        self.art_serial = self.art_serial.wrapping_add(1).max(1);
                        self.wall_transition.start(
                            WallMode::TexToTex,
                            dir,
                            prev_wall_dim,
                            ui.get_enable_motion(),
                        );
                    } else if status < 0 {
                        self.pending_mode = desired;
                    } else if status == 0 && matches!(desired, BackdropMode::Brand(_)) {
                        self.last_move_id = move_id;
                        delete_tex_pair(gl, self.pending_art.take());
                        self.pending_mode = BackdropMode::None;
                    } else if status >= 0 {
                        self.last_move_id = move_id;
                    }
                } else {
                    delete_tex_pair(gl, self.pending_art.take());
                    self.pending_mode = BackdropMode::None;
                    if self.art.is_none() {
                        let art = texture(gl, 1, 1, None)?;
                        let soft = texture(gl, 1, 1, None)
                            .inspect_err(|_| unsafe { gl.delete_texture(art) })?;
                        self.art = Some([art, soft]);
                        self.wall = -1;
                    }
                    let [art, soft] = self.art.unwrap();
                    let current = if mode_changed || size_changed {
                        -1
                    } else {
                        self.wall
                    };
                    let status = match &desired {
                        BackdropMode::Brand(pkg) => {
                            ui.set_loading_wall(false);
                            brand_frame(android, ui, pkg, current, w, h, art, soft.0.get() as i32)
                        }
                        BackdropMode::Wallpaper => {
                            ui.set_loading_brand(false);
                            wallpaper_frame(android, ui, current, w, h, art, soft.0.get() as i32)
                        }
                        BackdropMode::None => 0,
                    };
                    if status > 0 && (mode_changed || size_changed || status != self.wall) {
                        let dir = if mode_changed && move_id != self.last_move_id {
                            ui.get_shelf_direction().clamp(-1, 1) as i8
                        } else {
                            0
                        };
                        self.last_move_id = move_id;
                        let was_empty = self.art_serial == 0;
                        generate_art_mips(gl, art);
                        delete_tex_pair(gl, self.prev_art.take());
                        self.backdrop_mode = desired;
                        self.wall = status;
                        self.art_serial = self.art_serial.wrapping_add(1).max(1);
                        if was_empty
                            && !occluded
                            && !ui.get_closing()
                            && ui.get_enable_motion()
                            && ui.get_entrance() >= 1.
                        {
                            self.wall_transition
                                .start(WallMode::GradToTex, dir, 0., true);
                        } else {
                            self.wall_transition.reset();
                        }
                    } else if status == 0 && matches!(desired, BackdropMode::Brand(_)) {
                        self.last_move_id = move_id;
                        delete_tex_pair(gl, self.prev_art.take());
                        delete_tex_pair(gl, self.art.take());
                        self.backdrop_mode = BackdropMode::None;
                        self.wall = 0;
                        self.art_serial = 0;
                        self.wall_transition.reset();
                    } else if status >= 0 {
                        self.last_move_id = move_id;
                    }
                }
            } else if !mode_changed {
                self.last_move_id = move_id;
            }
        }

        let sample = self.wall_transition.sample(std::time::Instant::now());
        if sample.fade_done {
            delete_tex_pair(gl, self.prev_art.take());
        }
        if sample.finished == Some(WallMode::TexToGrad) {
            delete_tex_pair(gl, self.art.take());
            self.art_serial = 0;
        }
        let resident = desired_none || self.wall > 0;
        if ui.get_backdrop_resident() != resident {
            ui.set_backdrop_resident(resident);
        }
        let cur_wall_dim = if matches!(self.backdrop_mode, BackdropMode::Wallpaper) {
            ui.get_wall_dim()
        } else {
            0.
        };
        apply_wall_sample(
            &mut scene,
            sample,
            self.art_serial,
            cur_wall_dim,
            self.prev_art.is_some(),
        );
        // An opaque wallpaper masks the animated app tint. Keep it out
        // of the dock and lens cache keys until the crossfade starts.
        if scene.tint_art[3] == 1. {
            scene.tint_art[..3].fill(0.);
            scene.lower = [0.; 3];
        }
        let focus = ui.get_glint();
        // BeforeRendering owns the opaque window background. Save both
        // framebuffer bindings, the three 2D textures and the external video sampler.
        unsafe {
            let mut viewport = [0; 4];
            gl.get_parameter_i32_slice(glow::VIEWPORT, &mut viewport);
            let draw = gl.get_parameter_framebuffer(glow::DRAW_FRAMEBUFFER_BINDING);
            let read = gl.get_parameter_framebuffer(glow::READ_FRAMEBUFFER_BINDING);
            let program = gl.get_parameter_program(glow::CURRENT_PROGRAM);
            let unit = gl.get_parameter_i32(glow::ACTIVE_TEXTURE);
            let mut matrix = [0f32; 16];
            let mut active = false;
            let mut old_external = None;
            let mut old_sampler = None;
            if let Some(tex) = self.movie {
                gl.active_texture(glow::TEXTURE3);
                old_external = gl.get_parameter_texture(EXTERNAL_BINDING);
                old_sampler = gl.get_parameter_sampler(glow::SAMPLER_BINDING);
                gl.bind_sampler(3, None);
                gl.bind_texture(EXTERNAL, Some(tex));
                if !ui.get_preview_url().is_empty() {
                    self.streaming = true;
                    active = movie_frame(android, ui, tex, &mut matrix);
                    gl.bind_texture(EXTERNAL, Some(tex));
                    if active {
                        self.serial = self.serial.wrapping_add(1);
                        scene.frame = self.serial;
                    }
                } else if self.streaming {
                    stop_movie(android);
                    self.streaming = false;
                }
            } else if ui.get_trailer() >= 0 {
                ui.set_trailer(-1);
            }
            if ui.get_playing() != active {
                ui.set_playing(active);
            }
            // The Dock output must never be its own sampler input.
            let images = self.art.map_or([None; 2], |pair| pair.map(Some));
            let prev_images = self.prev_art.map_or([None; 2], |pair| pair.map(Some));
            let bindings = [0u32, 1, 2, 4, 5].map(|i| {
                gl.active_texture(glow::TEXTURE0 + i);
                let old = (
                    gl.get_parameter_texture(glow::TEXTURE_BINDING_2D),
                    gl.get_parameter_sampler(glow::SAMPLER_BINDING),
                );
                gl.bind_sampler(i, None);
                let tex = match i {
                    0 => images[0],
                    1 | 2 => images[1],
                    4 => prev_images[0],
                    _ => prev_images[1],
                };
                gl.bind_texture(glow::TEXTURE_2D, tex);
                (i, old)
            });
            gl.active_texture(glow::TEXTURE0);
            let mask = gl.get_parameter_bool_array::<4>(glow::COLOR_WRITEMASK);
            let flags = [
                glow::BLEND,
                glow::SCISSOR_TEST,
                glow::DEPTH_TEST,
                glow::STENCIL_TEST,
                glow::CULL_FACE,
            ]
            .map(|flag| (flag, gl.is_enabled(flag)));
            for (flag, enabled) in flags {
                if enabled {
                    gl.disable(flag);
                }
            }
            gl.color_mask(true, true, true, true);
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            gl.viewport(0, 0, w, h);
            gl.use_program(Some(self.background));
            if self.movie.is_some() {
                gl.uniform_1_i32(self.playing.as_ref(), active as i32);
                if active {
                    gl.uniform_matrix_4_f32_slice(self.transform.as_ref(), false, &matrix);
                }
            }
            gl.uniform_1_f32(self.wall_dim.as_ref(), scene.wall_dim);
            gl.uniform_2_f32(self.prev_mix.as_ref(), scene.prev_mix[0], scene.prev_mix[1]);
            gl.uniform_2_f32(
                self.wall_offset.as_ref(),
                scene.wall_offset[0],
                scene.wall_offset[1],
            );
            let dim_rgb = scene.dim_color();
            gl.uniform_3_f32_slice(self.dim_color.as_ref(), &dim_rgb);
            gl.uniform_1_f32(Some(&self.entrance), scene.entrance);
            gl.uniform_3_f32_slice(Some(&self.lower), &scene.lower);
            gl.uniform_4_f32_slice(Some(&self.scene), &scene.tint_art);
            gl.uniform_2_f32(Some(&self.layer), scene.softness, scene.dimming);
            // Finish offscreen work before starting the window render pass.
            // Switching targets mid-frame forces a tile store on mobile GPUs.
            if let Some(lenses) = &mut self.optics {
                // Keep the clock field and mipmap chain settled at final entrance == 1.0
                // so the 720 ms entrance zoom never rebuilds 6 mipmap levels every frame.
                let normalize_entrance = ui.get_opened() == 0. && scene.entrance < 1.;
                let optics_scene = if normalize_entrance {
                    gl.uniform_1_f32(Some(&self.entrance), 1.);
                    Scene {
                        entrance: 1.,
                        ..scene
                    }
                } else {
                    scene
                };
                lenses.draw(gl, ui, optics_scene, self.framebuffer);
                if normalize_entrance {
                    gl.uniform_1_f32(Some(&self.entrance), scene.entrance);
                }
                gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, None);
                gl.viewport(0, 0, w, h);
                gl.use_program(Some(self.background));
                gl.bind_texture(glow::TEXTURE_2D, images[0]);
            }
            let dock_scene = scene.quantize_for_dock();
            let dock_pure_prev = dock_scene.prev_mix[0] >= 0.9999
                && self.last.is_some_and(|(prev, prev_focus)| {
                    prev_focus == focus
                        && prev.prev_mix[0] == 0.
                        && prev.size == dock_scene.size
                        && prev.top == dock_scene.top
                        && prev.dimming == dock_scene.dimming
                        && prev.wall_offset[0] == dock_scene.wall_offset[1]
                        && prev.wall_dim == dock_scene.prev_mix[1]
                });
            if scene.width > 0.
                && scene.height > 0.
                && scene.top + scene.height > 0.
                && scene.top < 1.
                && !dock_pure_prev
                && self.last != Some((dock_scene, focus))
            {
                let rim_only = self.last.is_some_and(|(prev, _)| prev == dock_scene);
                self.draw_panel(dock_scene, focus, rim_only, active);
                self.last = Some((dock_scene, focus));
                gl.use_program(Some(self.background));
                gl.uniform_1_f32(Some(&self.entrance), scene.entrance);
                gl.uniform_2_f32(
                    self.wall_offset.as_ref(),
                    scene.wall_offset[0],
                    scene.wall_offset[1],
                );
                gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, None);
                gl.viewport(0, 0, w, h);
            }
            if !occluded {
            // The Dock crossfade needs just one artwork sample per screen
            // pixel. Keep video, zoom, softened and dimmed art on the general path.
            let soft = ui.get_backdrop_soft().clamp(0., 1.);
            let softness = scene.softness.max(soft);
            let crossfading = scene.prev_mix[0] > 0.;
            let sliding = scene.wall_offset[0] != 0. || scene.wall_offset[1] != 0.;
            let plain = scene.tint_art[3] == 0. && !crossfading;
            let pass = if crossfading || sliding {
                None
            } else if plain {
                self.gradient.as_ref()
            } else if softness == 0. && scene.wall_dim == 0. && scene.dimming == 0. {
                self.artwork.as_ref()
            } else {
                None
            };
            if !active
                && scene.entrance == 1.
                && let Some(g) = pass
            {
                gl.use_program(Some(g.shader));
                let [r, g0, b, amount] = scene.tint_art;
                gl.uniform_4_f32(
                    Some(&g.start),
                    r,
                    g0,
                    b,
                    if plain { scene.dimming } else { amount },
                );
                gl.uniform_3_f32_slice(Some(&g.end), &scene.lower);
                gl.uniform_3_f32_slice(g.dim_color.as_ref(), &dim_rgb);
            }
            if !active
                && scene.entrance < 1.
                && scene.tint_art[3] == 1.
                && !crossfading
                && !sliding
                && softness == 0.
                && scene.dimming == 0.
                && let Some(ent) = self.wall_pass.as_ref().and_then(|w| w.entrance.as_ref())
            {
                // Single-tap zoomed wallpaper + upper-screen entrance mist in one opaque pass.
                let gain = 1. - scene.wall_dim;
                let inv_scale = 1. / (0.76 + 0.24 * scene.entrance);
                let mist_alpha = if ui.get_entrance_veil_in_shader() {
                    (1. - scene.entrance) * 0.84
                } else {
                    0.
                };
                let split_y = ui.get_entrance_mist_split().clamp(0., 1.);
                let is_light = if scene.light { 1. } else { 0. };
                gl.use_program(Some(ent.shader));
                gl.uniform_3_f32(Some(&ent.mix), gain, inv_scale, mist_alpha);
                gl.uniform_2_f32(ent.wall_offset.as_ref(), split_y, is_light);
            } else if !active
                && scene.entrance == 1.
                && scene.tint_art[3] == 1.
                && pass.is_none()
                && let Some(wall) = &self.wall_pass
            {
                let veil = if scene.light { 0.32 } else { 0.24 };
                let dim = scene.dimming * veil;
                let gain = (1. - dim) * (1. - scene.wall_dim);
                let prev_gain = (1. - dim) * (1. - scene.prev_mix[1]);
                let pure_prev =
                    crossfading && scene.prev_mix[0] >= 0.9999 && prev_images[0].is_some();
                if pure_prev && softness == 0. && dim == 0. && let Some(shift) = &wall.shift {
                    // Frame 0 of TexToTex is 100% previous texture: read prev_art alone so
                    // the freshly uploaded 8.3 MiB art + mipmap generation never stalls Frame 0.
                    gl.use_program(Some(shift.shader));
                    gl.active_texture(glow::TEXTURE0);
                    gl.bind_texture(glow::TEXTURE_2D, prev_images[0]);
                    gl.uniform_3_f32(Some(&shift.mix), prev_gain, 0., 0.);
                    gl.uniform_2_f32(shift.wall_offset.as_ref(), scene.wall_offset[1], 0.);
                } else {
                    let prog = if softness == 0. && dim == 0. {
                        if crossfading {
                            wall.slide.as_ref().unwrap_or(&wall.base)
                        } else {
                            wall.shift.as_ref().unwrap_or(&wall.base)
                        }
                    } else if !crossfading && !sliding {
                        if softness >= 0.999 {
                            wall.soft_only.as_ref().unwrap_or(&wall.base)
                        } else {
                            wall.soft_mix.as_ref().unwrap_or(&wall.base)
                        }
                    } else {
                        &wall.base
                    };
                    gl.use_program(Some(prog.shader));
                    gl.uniform_3_f32(
                        Some(&prog.mix),
                        gain * (1. - softness),
                        gain * softness,
                        dim,
                    );
                    gl.uniform_3_f32_slice(prog.dim_color.as_ref(), &dim_rgb);
                    gl.uniform_2_f32(prog.prev_mix.as_ref(), scene.prev_mix[0], prev_gain);
                    gl.uniform_2_f32(
                        prog.wall_offset.as_ref(),
                        scene.wall_offset[0],
                        scene.wall_offset[1],
                    );
                }
            } else if soft > 0. && pass.is_none() {
                gl.uniform_2_f32(Some(&self.layer), softness, scene.dimming);
            }
            let clip = self
                .damage
                .as_mut()
                .and_then(|d| d.update(ui, scene, focus));
            if let Some([x, y, width, height]) = clip {
                let mut old = [0; 4];
                gl.get_parameter_i32_slice(glow::SCISSOR_BOX, &mut old);
                gl.enable(glow::SCISSOR_TEST);
                gl.scissor(x, y, width, height);
                gl.draw_arrays(glow::TRIANGLES, 0, 3);
                gl.scissor(old[0], old[1], old[2], old[3]);
                gl.disable(glow::SCISSOR_TEST);
            } else {
                gl.invalidate_framebuffer(glow::DRAW_FRAMEBUFFER, &[glow::COLOR]);
                gl.draw_arrays(glow::TRIANGLES, 0, 3);
            }
            } else if let Some(damage) = &mut self.damage {
                damage.reset();
            }
            gl.use_program(program);
            gl.viewport(viewport[0], viewport[1], viewport[2], viewport[3]);
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, draw);
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, read);
            for (i, (texture, sampler)) in bindings {
                gl.active_texture(glow::TEXTURE0 + i);
                gl.bind_texture(glow::TEXTURE_2D, texture);
                gl.bind_sampler(i, sampler);
            }
            if self.movie.is_some() {
                gl.active_texture(glow::TEXTURE3);
                gl.bind_texture(EXTERNAL, old_external);
                gl.bind_sampler(3, old_sampler);
            }
            gl.active_texture(unit as u32);
            gl.color_mask(mask[0], mask[1], mask[2], mask[3]);
            for (flag, enabled) in flags {
                if enabled {
                    gl.enable(flag);
                }
            }
        }
        Ok(())
    }

    fn draw_panel(&self, scene: Scene, focus: f32, rim_only: bool, video_active: bool) {
        let gl = &self.gl;
        let [w, h] = scene.size;
        let panel_aspect = scene.width * w as f32 / (scene.height * h as f32);
        let fast = if !video_active && scene.wall > 0 && scene.tint_art[3] == 1. {
            if scene.entrance < 1. && scene.dimming == 0. && scene.prev_mix[0] == 0. && scene.wall_offset[0] == 0. {
                self.dock_pass.entrance.as_ref()
            } else if scene.entrance == 1. && scene.prev_mix[0] == 0. && scene.wall_offset[0] == 0. {
                if scene.dimming == 0. {
                    self.dock_pass.clear.as_ref()
                } else if scene.dimming >= SOFT_LIFT {
                    self.dock_pass.soft.as_ref()
                } else {
                    self.dock_pass.lift.as_ref()
                }
            } else if scene.entrance == 1. && scene.dimming == 0. && (scene.prev_mix[0] > 0. || scene.wall_offset[0] != 0.) {
                self.dock_pass.slide.as_ref()
            } else {
                None
            }
        } else {
            None
        };
        unsafe {
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(self.framebuffer));
            gl.framebuffer_texture_2d(
                glow::DRAW_FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(self.output),
                0,
            );
            gl.viewport(0, 0, WIDTH, HEIGHT);
            if let Some(p) = fast {
                gl.use_program(Some(p.shader));
                gl.uniform_4_f32(
                    Some(&p.crop),
                    (1. - scene.width) * 0.5,
                    scene.top,
                    scene.width,
                    scene.height,
                );
                gl.uniform_4_f32(
                    Some(&p.panel),
                    panel_aspect,
                    focus,
                    scene.dimming,
                    scene.top,
                );
                gl.uniform_1_f32(Some(&p.wall_dim), scene.wall_dim);
                gl.uniform_3_f32_slice(p.dim_color.as_ref(), &scene.dim_color());
                gl.uniform_1_f32(p.entrance.as_ref(), scene.entrance);
                gl.uniform_2_f32(p.layer.as_ref(), scene.softness, scene.dimming);
                gl.uniform_2_f32(p.prev_mix.as_ref(), scene.prev_mix[0], scene.prev_mix[1]);
                gl.uniform_2_f32(
                    p.wall_offset.as_ref(),
                    scene.wall_offset[0],
                    scene.wall_offset[1],
                );
            } else {
                gl.use_program(Some(self.background));
                gl.uniform_1_f32(Some(&self.entrance), scene.entrance);
                gl.uniform_2_f32(
                    self.wall_offset.as_ref(),
                    scene.wall_offset[0],
                    scene.wall_offset[1],
                );
                gl.uniform_4_f32(
                    Some(&self.crop),
                    (1. - scene.width) * 0.5,
                    scene.top,
                    scene.width,
                    scene.height,
                );
                gl.uniform_4_f32(
                    Some(&self.panel),
                    panel_aspect,
                    focus,
                    scene.dimming,
                    scene.top,
                );
            }
            if rim_only {
                draw_dock_rim(gl, WIDTH, HEIGHT, panel_aspect);
            } else {
                gl.invalidate_framebuffer(glow::DRAW_FRAMEBUFFER, &[glow::COLOR_ATTACHMENT0]);
                gl.draw_arrays(glow::TRIANGLES, 0, 3);
            }
            if fast.is_none() {
                gl.uniform_4_f32(Some(&self.crop), 0., 0., 0., 0.);
            }
        }
    }

    fn prepare_popover(&mut self) {
        if self.popover.is_some() || self.popover_failed {
            return;
        }
        match PopoverGlass::new(&self.gl) {
            Ok(p) => self.popover = Some(p),
            Err(error) => {
                eprintln!("Popover glass: {error}");
                self.popover_failed = true;
            }
        }
    }

    fn capture_popover(&mut self, ui: &Launcher) {
        let size = ui.window().size();
        let [w, h] = [size.width as i32, size.height as i32];
        if w <= 0 || h <= 0 || self.popover_failed {
            ui.set_menu_capturing(false);
            return;
        }
        // Opening during entrance or without Settings priming must still work.
        self.prepare_popover();
        let Some(popover) = self.popover.as_mut() else {
            ui.set_menu_capturing(false);
            return;
        };
        let gl = &self.gl;
        let targets = match &mut popover.targets {
            Some(targets) => targets,
            slot @ None => match PopoverTargets::new(gl) {
                Ok(targets) => slot.insert(targets),
                Err(error) => {
                    eprintln!("Popover targets: {error}");
                    self.popover_failed = true;
                    ui.set_menu_capturing(false);
                    return;
                }
            },
        };
        unsafe {
            let mut viewport = [0; 4];
            gl.get_parameter_i32_slice(glow::VIEWPORT, &mut viewport);
            let draw = gl.get_parameter_framebuffer(glow::DRAW_FRAMEBUFFER_BINDING);
            let read = gl.get_parameter_framebuffer(glow::READ_FRAMEBUFFER_BINDING);
            let program = gl.get_parameter_program(glow::CURRENT_PROGRAM);
            let vao = gl.get_parameter_vertex_array(glow::VERTEX_ARRAY_BINDING);
            let unit = gl.get_parameter_i32(glow::ACTIVE_TEXTURE);
            let old_bindings = [0u32, 1u32].map(|i| {
                gl.active_texture(glow::TEXTURE0 + i);
                let old = (
                    gl.get_parameter_texture(glow::TEXTURE_BINDING_2D),
                    gl.get_parameter_sampler(glow::SAMPLER_BINDING),
                );
                gl.bind_sampler(i, None);
                old
            });
            gl.active_texture(glow::TEXTURE0);
            let mask = gl.get_parameter_bool_array::<4>(glow::COLOR_WRITEMASK);
            let flags = [
                glow::BLEND,
                glow::SCISSOR_TEST,
                glow::DEPTH_TEST,
                glow::STENCIL_TEST,
                glow::CULL_FACE,
            ]
            .map(|flag| (flag, gl.is_enabled(flag)));
            for (flag, enabled) in flags {
                if enabled {
                    gl.disable(flag);
                }
            }
            gl.color_mask(true, true, true, true);
            gl.bind_vertex_array(None);

            // 1. Blit live backbuffer (default framebuffer 0) into 240x135 raw texture.
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, None);
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(self.framebuffer));
            gl.framebuffer_texture_2d(
                glow::DRAW_FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(targets.raw),
                0,
            );
            gl.blit_framebuffer(
                0,
                0,
                w,
                h,
                0,
                0,
                POP_BLUR_W,
                POP_BLUR_H,
                glow::COLOR_BUFFER_BIT,
                glow::LINEAR,
            );

            // One separable blur at 1/8 resolution keeps neighboring banners
            // distinct under the glass; the rim still samples the raw capture.
            gl.viewport(0, 0, POP_BLUR_W, POP_BLUR_H);
            gl.use_program(Some(popover.blur_prog));
            let passes = [
                (targets.raw, targets.tmp, 1.12 / POP_BLUR_W as f32, 0.0),
                (targets.tmp, targets.blur, 0.0, 1.12 / POP_BLUR_H as f32),
            ];
            for (src, dst, sx, sy) in passes {
                gl.framebuffer_texture_2d(
                    glow::DRAW_FRAMEBUFFER,
                    glow::COLOR_ATTACHMENT0,
                    glow::TEXTURE_2D,
                    Some(dst),
                    0,
                );
                gl.bind_texture(glow::TEXTURE_2D, Some(src));
                gl.uniform_2_f32(Some(&popover.step_dir), sx, sy);
                gl.invalidate_framebuffer(glow::DRAW_FRAMEBUFFER, &[glow::COLOR_ATTACHMENT0]);
                gl.draw_arrays(glow::TRIANGLES, 0, 3);
            }

            // The first visible geometry is only known next BeforeRendering.
            popover.last_key = None;
            popover.captured = true;

            // Restore GL state completely before Slint swaps buffers.
            gl.bind_vertex_array(vao);
            gl.use_program(program);
            gl.viewport(viewport[0], viewport[1], viewport[2], viewport[3]);
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, draw);
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, read);
            for (i, (tex, samp)) in old_bindings.into_iter().enumerate() {
                gl.active_texture(glow::TEXTURE0 + i as u32);
                gl.bind_texture(glow::TEXTURE_2D, tex);
                gl.bind_sampler(i as u32, samp);
            }
            gl.active_texture(unit as u32);
            gl.color_mask(mask[0], mask[1], mask[2], mask[3]);
            for (flag, enabled) in flags {
                if enabled {
                    gl.enable(flag);
                }
            }
        }
        let image = borrow_rgba(targets.card, [POP_CARD_W as u32, POP_CARD_H as u32]);
        ui.set_menu_glass(image);
        ui.set_menu_capturing(false);
        ui.window().request_redraw();
    }

    fn sync_popover(&mut self, ui: &Launcher) {
        if !ui.get_menu_open() && ui.get_menu_progress() <= 0. {
            if let Some(popover) = self.popover.as_mut()
                && (popover.captured || popover.targets.is_some())
            {
                popover.clear_targets(&self.gl, ui);
            }
            return;
        }
        if ui.get_menu_capturing() {
            return;
        }
        let Some(popover) = self.popover.as_mut() else {
            return;
        };
        if !popover.captured {
            return;
        }
        let key = PopoverKey::from_ui(ui);
        if popover.last_key == Some(key) {
            return;
        }
        let gl = &self.gl;
        unsafe {
            let mut viewport = [0; 4];
            gl.get_parameter_i32_slice(glow::VIEWPORT, &mut viewport);
            let draw = gl.get_parameter_framebuffer(glow::DRAW_FRAMEBUFFER_BINDING);
            let program = gl.get_parameter_program(glow::CURRENT_PROGRAM);
            let vao = gl.get_parameter_vertex_array(glow::VERTEX_ARRAY_BINDING);
            let unit = gl.get_parameter_i32(glow::ACTIVE_TEXTURE);
            let old_bindings = [0u32, 1u32].map(|i| {
                gl.active_texture(glow::TEXTURE0 + i);
                let old = (
                    gl.get_parameter_texture(glow::TEXTURE_BINDING_2D),
                    gl.get_parameter_sampler(glow::SAMPLER_BINDING),
                );
                gl.bind_sampler(i, None);
                old
            });
            let mask = gl.get_parameter_bool_array::<4>(glow::COLOR_WRITEMASK);
            let flags = [
                glow::BLEND,
                glow::SCISSOR_TEST,
                glow::DEPTH_TEST,
                glow::STENCIL_TEST,
                glow::CULL_FACE,
            ]
            .map(|flag| (flag, gl.is_enabled(flag)));
            for (flag, enabled) in flags {
                if enabled {
                    gl.disable(flag);
                }
            }
            gl.color_mask(true, true, true, true);
            gl.bind_vertex_array(None);
            popover.draw_card(gl, self.framebuffer, ui);
            gl.bind_vertex_array(vao);
            gl.use_program(program);
            gl.viewport(viewport[0], viewport[1], viewport[2], viewport[3]);
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, draw);
            for (i, (tex, samp)) in old_bindings.into_iter().enumerate() {
                gl.active_texture(glow::TEXTURE0 + i as u32);
                gl.bind_texture(glow::TEXTURE_2D, tex);
                gl.bind_sampler(i as u32, samp);
            }
            gl.active_texture(unit as u32);
            gl.color_mask(mask[0], mask[1], mask[2], mask[3]);
            for (flag, enabled) in flags {
                if enabled {
                    gl.enable(flag);
                }
            }
        }
    }

    fn capture_home_snap(&mut self, ui: &Launcher, publish_to_ui: bool) {
        let size = ui.window().size();
        let [w, h] = [size.width as i32, size.height as i32];
        if w <= 0 || h <= 0 {
            return;
        }
        let gl = &self.gl;
        let tex = match self.home_snap {
            Some(t) => t,
            None => unsafe {
                let draw = gl.get_parameter_framebuffer(glow::DRAW_FRAMEBUFFER_BINDING);
                let mut is_rgba = false;
                let created = match rgb565_texture(gl, HOME_SNAP_W, HOME_SNAP_H, None) {
                    Ok(t) => {
                        gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(self.framebuffer));
                        gl.framebuffer_texture_2d(
                            glow::DRAW_FRAMEBUFFER,
                            glow::COLOR_ATTACHMENT0,
                            glow::TEXTURE_2D,
                            Some(t),
                            0,
                        );
                        if gl.check_framebuffer_status(glow::DRAW_FRAMEBUFFER)
                            == glow::FRAMEBUFFER_COMPLETE
                        {
                            Ok(t)
                        } else {
                            gl.delete_texture(t);
                            is_rgba = true;
                            texture(gl, HOME_SNAP_W, HOME_SNAP_H, None)
                        }
                    }
                    Err(_) => {
                        is_rgba = true;
                        texture(gl, HOME_SNAP_W, HOME_SNAP_H, None)
                    }
                };
                gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, draw);
                match created {
                    Ok(t) => {
                        self.home_snap = Some(t);
                        self.home_snap_rgba = is_rgba;
                        t
                    }
                    Err(error) => {
                        eprintln!("Home snap texture: {error}");
                        return;
                    }
                }
            },
        };
        let ok = unsafe {
            let draw = gl.get_parameter_framebuffer(glow::DRAW_FRAMEBUFFER_BINDING);
            let read = gl.get_parameter_framebuffer(glow::READ_FRAMEBUFFER_BINDING);
            let scissor = gl.is_enabled(glow::SCISSOR_TEST);
            let mask = gl.get_parameter_bool_array::<4>(glow::COLOR_WRITEMASK);
            if scissor {
                gl.disable(glow::SCISSOR_TEST);
            }
            gl.color_mask(true, true, true, true);
            while gl.get_error() != glow::NO_ERROR {}
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, None);
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(self.framebuffer));
            gl.framebuffer_texture_2d(
                glow::DRAW_FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(tex),
                0,
            );
            // Flip Y on GPU (0..h -> 0..540) so row 0 is screen top for both
            // Skia SurfaceOrigin::TopLeft and Android Bitmap glReadPixels.
            gl.blit_framebuffer(
                0,
                h,
                w,
                0,
                0,
                0,
                HOME_SNAP_W,
                HOME_SNAP_H,
                glow::COLOR_BUFFER_BIT,
                glow::LINEAR,
            );
            let err = gl.get_error();
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, draw);
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, read);
            gl.color_mask(mask[0], mask[1], mask[2], mask[3]);
            if scissor {
                gl.enable(glow::SCISSOR_TEST);
            }
            err == glow::NO_ERROR
        };
        if !ok {
            self.release_home_snap(ui);
            return;
        }
        self.home_snap_valid = true;
        self.home_snap_persist = true;
        if publish_to_ui {
            ui.set_switcher_home_preview(borrow_wall(
                tex,
                [HOME_SNAP_W as u32, HOME_SNAP_H as u32],
                self.home_snap_rgba,
            ));
        }
    }

    fn persist_home_snap(&mut self, android: &Arc<Android>) {
        if !self.home_snap_valid || !self.home_snap_persist {
            return;
        }
        let Some(tex) = self.home_snap else {
            return;
        };
        self.home_snap_persist = false;
        let gl = &self.gl;
        let mut rgba = vec![0u8; (HOME_SNAP_W * HOME_SNAP_H * 4) as usize];
        unsafe {
            let draw = gl.get_parameter_framebuffer(glow::DRAW_FRAMEBUFFER_BINDING);
            let read = gl.get_parameter_framebuffer(glow::READ_FRAMEBUFFER_BINDING);
            let pack = gl.get_parameter_i32(glow::PACK_ALIGNMENT);
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.framebuffer));
            gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(tex),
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
            gl.pixel_store_i32(glow::PACK_ALIGNMENT, pack);
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, draw);
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, read);
        }
        spawn_save_home_snapshot(android.clone(), HOME_SNAP_W, HOME_SNAP_H, rgba);
    }

    fn release_home_snap(&mut self, ui: &Launcher) {
        if let Some(tex) = self.home_snap.take() {
            ui.set_switcher_home_preview(Image::default());
            unsafe { self.gl.delete_texture(tex) };
        }
        self.home_snap_rgba = false;
        self.home_snap_valid = false;
        self.home_snap_persist = false;
    }

    fn release(self) {
        unsafe {
            self.gl.delete_framebuffer(self.framebuffer);
            if let Some(lenses) = self.optics {
                lenses.release(&self.gl);
            }
            if let Some(popover) = self.popover {
                popover.release(&self.gl);
            }
            if let Some(t) = self.home_snap {
                self.gl.delete_texture(t);
            }
            if let Some(t) = self.movie {
                self.gl.delete_texture(t);
            }
            self.gl.delete_texture(self.output);
            delete_tex_pair(&self.gl, self.art);
            delete_tex_pair(&self.gl, self.prev_art);
            delete_tex_pair(&self.gl, self.pending_art);
            if let Some(wall) = self.wall_pass {
                wall.release(&self.gl);
            }
            self.dock_pass.release(&self.gl);
            for g in self.gradient.into_iter().chain(self.artwork) {
                self.gl.delete_program(g.shader);
            }
            self.gl.delete_program(self.background);
        }
    }
}
