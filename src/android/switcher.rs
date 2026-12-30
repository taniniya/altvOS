use super::*;
use crate::switcher::SwitcherState;
use std::collections::HashSet;

pub(super) const HOME_PREVIEW_KEY: &str = "__home__";

#[derive(Default)]
pub(super) struct SwitcherController {
    pub(super) state: Option<SwitcherState>,
    pub(super) epoch: u64,
    pub(super) preview_rev: i32,
    pub(super) previews: HashMap<String, (u32, Image)>,
    pub(super) attempted: HashMap<String, u32>,
    pub(super) icon_attempted: HashSet<String>,
    pub(super) pending_previews: Vec<(u64, String, u32, Option<Pixels>)>,
    pub(super) pending_icons: Vec<(u64, String, Option<(Pixels, [u8; 3])>)>,
    pub(super) launching_pkg: Option<String>,
    pub(super) launch_submitted: bool,
    pub(super) live_home_capture: bool,
    pub(super) opened_at: Option<std::time::Instant>,
    pub(super) home_visit_noted: bool,
}

impl Android {
    pub(super) fn note_home_active(&self) {
        let _ = self.call(|env, a| env.call_method(a, "noteHomeActive", "()V", &[])?.v());
    }

    pub(super) fn set_switcher_active(&self, active: bool) {
        let _ = self.call(|env, a| {
            env.call_method(a, "setSwitcherActive", "(Z)V", &[JValue::Bool(active as u8)])?
                .v()
        });
    }

    pub(super) fn launch_from_switcher(
        &self,
        package: &str,
        activity: &str,
        category: &str,
    ) -> JniResult<bool> {
        self.call(|env, a| {
            let pkg = env.new_string(package)?;
            let act = env.new_string(activity)?;
            let cat = env.new_string(category)?;
            env.call_method(
                a,
                "openAppFromSwitcher",
                "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)Z",
                &[
                    JValue::Object(&pkg),
                    JValue::Object(&act),
                    JValue::Object(&cat),
                ],
            )?
            .z()
        })
    }

    pub(super) fn save_home_snapshot(&self, width: i32, height: i32, rgb565: &[u8]) {
        let _ = self.call(|env, a| {
            let array = env.byte_array_from_slice(rgb565)?;
            env.call_method(
                a,
                "saveHomeSnapshot",
                "(II[B)V",
                &[
                    JValue::Int(width),
                    JValue::Int(height),
                    JValue::Object(&array),
                ],
            )?
            .v()?;
            env.delete_local_ref(array)?;
            Ok(())
        });
    }

    pub(super) fn take_switcher_open(&self) -> Option<(String, String)> {
        let raw = self
            .call(|env, a| {
                let value = JString::from(
                    env.call_method(a, "takeSwitcherOpen", "()Ljava/lang/String;", &[])?
                        .l()?,
                );
                Ok(String::from(env.get_string(&value)?))
            })
            .unwrap_or_default();
        if raw.is_empty() {
            return None;
        }
        let (trigger, from) = raw.split_once('\t').unwrap_or((raw.as_str(), ""));
        Some((trigger.to_string(), from.to_string()))
    }

    pub(super) fn switcher_recent_packages(&self) -> Vec<String> {
        self.call(|env, a| {
            let array = JObjectArray::from(
                env.call_method(a, "switcherRecentPackages", "()[Ljava/lang/String;", &[])?
                    .l()?,
            );
            let len = env.get_array_length(&array)?;
            let mut out = Vec::with_capacity(len as usize);
            for i in 0..len {
                let item = JString::from(env.get_object_array_element(&array, i)?);
                out.push(String::from(env.get_string(&item)?));
            }
            Ok(out)
        })
        .unwrap_or_default()
    }

    pub(super) fn switcher_preview_revision(&self) -> i32 {
        self.call(|env, a| {
            env.call_method(a, "switcherPreviewRevision", "()I", &[])?
                .i()
        })
        .unwrap_or(0)
    }

    pub(super) fn switcher_last_updated_preview(&self) -> String {
        self.call(|env, a| {
            let value = JString::from(
                env.call_method(a, "switcherLastUpdatedPreview", "()Ljava/lang/String;", &[])?
                    .l()?,
            );
            Ok(String::from(env.get_string(&value)?))
        })
        .unwrap_or_default()
    }

    pub(super) fn load_switcher_preview(
        &self,
        pkg: &str,
        width: u32,
        height: u32,
    ) -> Option<Pixels> {
        let mut buffer = Pixels::rgb565(width, height)?;
        let bytes = buffer.bytes_mut();
        let kind = self
            .call(|env, a| {
                let name = env.new_string(pkg)?;
                // SAFETY: loadSwitcherPreview writes synchronously into `direct`,
                // keeps no reference after returning, and we drop the local ref immediately.
                let direct =
                    unsafe { env.new_direct_byte_buffer(bytes.as_mut_ptr(), bytes.len())? };
                let result = env
                    .call_method(
                        a,
                        "loadSwitcherPreview",
                        "(Ljava/lang/String;IILjava/nio/ByteBuffer;)I",
                        &[
                            JValue::Object(&name),
                            JValue::Int(width as i32),
                            JValue::Int(height as i32),
                            JValue::Object(&direct),
                        ],
                    )?
                    .i()?;
                env.delete_local_ref(direct)?;
                Ok(result)
            })
            .unwrap_or(0);
        (kind > 0).then_some(buffer)
    }

    pub(super) fn dismiss_switcher_app(&self, pkg: &str) {
        let _ = self.call(|env, a| {
            let name = env.new_string(pkg)?;
            env.call_method(
                a,
                "dismissSwitcherApp",
                "(Ljava/lang/String;)V",
                &[JValue::Object(&name)],
            )?
            .v()
        });
    }
}

impl State {
    pub(super) fn note_home_interaction_once(&mut self) {
        if !self.switcher.home_visit_noted {
            self.switcher.home_visit_noted = true;
            self.android.note_home_active();
        }
    }

    fn find_app_by_package(&self, pkg: &str) -> Option<&App> {
        for entry in &self.layout.entries {
            match entry {
                Entry::App(app) if app.package == pkg => return Some(app),
                Entry::Folder(folder) => {
                    if let Some(app) = folder.apps.iter().find(|a| a.package == pkg) {
                        return Some(app);
                    }
                }
                _ => (),
            }
        }
        self.layout.hidden_items().find(|a| a.package == pkg)
    }

    fn store_loaded_app_icon(&mut self, pkg: &str, image: Image, color: Color) {
        for entry in &mut self.layout.entries {
            match entry {
                Entry::App(app) if app.package == pkg => {
                    app.icon = image;
                    app.color = color;
                    app.loaded = true;
                    return;
                }
                Entry::Folder(folder) => {
                    if let Some(app) = folder.apps.iter_mut().find(|a| a.package == pkg) {
                        app.icon = image;
                        app.color = color;
                        app.loaded = true;
                        return;
                    }
                }
                _ => (),
            }
        }
        for app in self.layout.hidden_items_mut() {
            if app.package == pkg {
                app.icon = image;
                app.color = color;
                app.loaded = true;
                return;
            }
        }
    }

    fn build_switcher_card(&self, idx: usize, item: &crate::switcher::SwitcherItem) -> SwitcherCard {
        if item.is_home {
            return SwitcherCard {
                package: "".into(),
                title: item.title.as_str().into(),
                icon: Image::default(),
                banner: false,
                is_home: true,
                color: Color::from_rgb_u8(54, 114, 232),
                preview: Image::default(),
                has_preview: false,
                slot: idx as i32,
            };
        }
        let app = self.find_app_by_package(&item.package);
        let icon = app.map(|a| a.icon.clone()).unwrap_or_default();
        let color = app
            .map(|a| a.color)
            .unwrap_or_else(|| Color::from_rgb_u8(46, 62, 86));
        let banner = icon.size().width > icon.size().height;
        let preview = self
            .switcher
            .previews
            .get(&item.package)
            .map(|(_, img)| img.clone())
            .unwrap_or_default();
        let has_preview = preview.size().width > 0;
        SwitcherCard {
            package: item.package.as_str().into(),
            title: item.title.as_str().into(),
            icon,
            banner,
            is_home: false,
            color,
            preview,
            has_preview,
            slot: idx as i32,
        }
    }

    pub(super) fn poll_switcher(&mut self, ui: &Launcher) -> bool {
        if let Some((trigger, from_pkg)) = self.android.take_switcher_open() {
            // If recents_window just re-surfaced LauncherActivity over Android's RecentsActivity
            // for the same double-Home gesture that already opened our switcher < 1s ago,
            // keep the current switcher smoothly in place instead of restarting its enter animation.
            if trigger == "recents_window"
                && self.switcher.state.is_some()
                && ui.get_switcher_open()
                && self
                    .switcher
                    .opened_at
                    .is_some_and(|t| t.elapsed().as_millis() < 1000)
            {
                ui.window().request_redraw();
                return true;
            }
            self.open_switcher(ui, &from_pkg);
            return true;
        }
        if self.switcher.state.is_some() {
            let rev = self.android.switcher_preview_revision();
            if rev != self.switcher.preview_rev {
                self.switcher.preview_rev = rev;
                let updated_pkg = self.android.switcher_last_updated_preview();
                if updated_pkg.is_empty() {
                    self.switcher.attempted.clear();
                    self.switcher.previews.clear();
                    if !self.switcher.live_home_capture {
                        ui.set_switcher_home_preview(Image::default());
                    }
                } else if updated_pkg == HOME_PREVIEW_KEY {
                    // Preserve the live GPU Home Screen texture when opened from Home.
                    if !self.switcher.live_home_capture {
                        self.switcher.attempted.remove(HOME_PREVIEW_KEY);
                        self.switcher.previews.remove(HOME_PREVIEW_KEY);
                        ui.set_switcher_home_preview(Image::default());
                    }
                } else {
                    // Only reload the single newly captured package — never clear other cards.
                    self.switcher.attempted.remove(&updated_pkg);
                    self.switcher.previews.remove(&updated_pkg);
                }
            }
            self.flush_pending_switcher_assets(ui);
            self.load_next_switcher_preview(ui);
        }
        false
    }

    fn flush_pending_switcher_assets(&mut self, ui: &Launcher) {
        if ui.get_switcher_animating() || ui.get_switcher_launching() {
            return;
        }
        // Pace deferred GPU texture uploads (1 preview or up to 2 icons per frame)
        // so settling from Switcher ENTER never stalls a single frame.
        if !self.switcher.pending_previews.is_empty() {
            let (epoch, pkg, width, pixels) = self.switcher.pending_previews.remove(0);
            self.apply_switcher_preview_now(ui, epoch, pkg, width, pixels);
        } else {
            let take = self.switcher.pending_icons.len().min(2);
            for (epoch, pkg, icon) in self.switcher.pending_icons.drain(..take).collect::<Vec<_>>()
            {
                self.apply_switcher_icon_now(ui, epoch, pkg, icon);
            }
        }
        if !self.switcher.pending_previews.is_empty() || !self.switcher.pending_icons.is_empty() {
            let weak = ui.as_weak();
            slint::Timer::single_shot(std::time::Duration::from_millis(16), move || {
                if let Some(ui) = weak.upgrade() {
                    ui.invoke_switcher_poll();
                }
            });
        }
    }

    pub(super) fn open_switcher(&mut self, ui: &Launcher, from_package: &str) {
        if self.layout.entries.is_empty() {
            self.refresh(ui);
        }
        // Dismiss any active launcher overlays so the Home Screen / App Switcher is clean.
        self.exit_edit(ui);
        self.clear_menu_immediately(ui);
        if self.open_folder.is_some() || self.closing_folder.is_some() {
            self.clear_folder_immediately(ui);
        }
        if !ui.get_settings_title().is_empty() || ui.get_settings_shown() {
            self.finish_settings_close(ui);
        }
        ui.set_panel_instant_close(true);
        ui.set_panel_progress(0.0);
        ui.set_panel(-1);
        ui.set_quick(-1);
        ui.set_card(-1);
        ui.set_expanded(false);
        ui.set_paused(false);
        ui.set_launching(false);
        ui.set_closing(false);
        self.launched_app = None;
        self.return_hold = None;

        // Non-blocking memory read (< 0.1 ms); entries are chronological newest-first
        // with "" representing the Home Screen at its real visited timestamp.
        let mut entries = self.android.switcher_recent_packages();
        if !from_package.is_empty()
            && !entries.iter().any(|p| p == from_package)
            && self.find_app_by_package(from_package).is_some()
        {
            entries.insert(0, from_package.to_string());
        }

        let home_title = self.android.text("switcher.home");
        let mut resolved: Vec<(String, String)> = Vec::new();
        let mut app_count = 0usize;
        for entry in entries {
            if entry.is_empty() {
                if !resolved.iter().any(|(p, _)| p.is_empty()) {
                    resolved.push((String::new(), home_title.clone()));
                }
                continue;
            }
            if entry == settings::PACKAGE || resolved.iter().any(|(p, _)| p == &entry) {
                continue;
            }
            if let Some(app) = self.find_app_by_package(&entry) {
                resolved.push((entry, app.title.clone()));
                app_count += 1;
            }
            if app_count >= 12 {
                break;
            }
        }

        let state = SwitcherState::build(resolved, home_title, from_package);
        // Capture the live altvOS Home Screen directly on GPU when invoked from Home
        // and the current backdrop texture is already resident (never snapshot an unloaded gradient).
        let backdrop_ready =
            ui.get_backdrop_resident() || (!ui.get_custom_wall() && !ui.get_brand_active());
        let capture_live_home =
            from_package.is_empty() && self.visible && ui.get_active() && backdrop_ready;

        self.switcher.epoch = self.switcher.epoch.wrapping_add(1);
        self.switcher.preview_rev = self.android.switcher_preview_revision();
        self.switcher.previews.clear();
        self.switcher.attempted.clear();
        self.switcher.icon_attempted.clear();
        self.switcher.pending_previews.clear();
        self.switcher.pending_icons.clear();
        self.switcher.launching_pkg = None;
        self.switcher.launch_submitted = false;
        self.switcher.live_home_capture = capture_live_home;
        self.switcher.opened_at = Some(std::time::Instant::now());
        self.switcher.home_visit_noted = false;
        self.switcher.state = Some(state);
        self.android.set_switcher_active(true);

        let cards: Vec<SwitcherCard> = self
            .switcher
            .state
            .as_ref()
            .unwrap()
            .items
            .iter()
            .enumerate()
            .map(|(i, item)| self.build_switcher_card(i, item))
            .collect();
        ui.set_switcher_epoch(ui.get_switcher_epoch().wrapping_add(1));
        ui.set_switcher_home_preview(Image::default());
        ui.set_switcher_home_capturing(capture_live_home);
        ui.set_switcher_cards(ModelRc::new(VecModel::from(cards)));
        ui.set_switcher_open_p(0.0);
        ui.set_switcher_launch_p(0.0);
        ui.set_switcher_dismiss_p(0.0);
        ui.set_switcher_scroll_pos(self.switcher.state.as_ref().unwrap().focus as f32);
        ui.set_switcher_animating(true);
        ui.set_switcher_dismissing(false);
        ui.set_switcher_dismiss_card(SwitcherCard::default());
        ui.set_switcher_home_bump(0.0);
        ui.set_switcher_launching(false);
        ui.set_switcher_open(true);
        self.sync_switcher_focus(ui);
        ui.window().request_redraw();
    }

    pub(super) fn sync_switcher_focus(&mut self, ui: &Launcher) {
        let Some(state) = self.switcher.state.as_ref() else {
            return;
        };
        let focus = state.focus;
        let window = state.preview_window();
        let (title, is_home, accent) = match state.focused() {
            Some(item) if item.is_home => (item.title.clone(), true, ui.get_tint()),
            Some(item) => {
                let color = self
                    .find_app_by_package(&item.package)
                    .map(|a| a.color)
                    .unwrap_or_else(|| Color::from_rgb_u8(46, 62, 86));
                (item.title.clone(), false, color)
            }
            None => (String::new(), true, ui.get_tint()),
        };

        // Evict app previews outside the bounded 5-card visible window to keep RAM tight.
        let keep_pkgs: Vec<String> = state.items[window.clone()]
            .iter()
            .filter(|i| !i.is_home)
            .map(|i| i.package.clone())
            .collect();
        self.switcher
            .previews
            .retain(|pkg, _| pkg == HOME_PREVIEW_KEY || keep_pkgs.iter().any(|k| k == pkg));
        self.switcher
            .attempted
            .retain(|pkg, _| pkg == HOME_PREVIEW_KEY || keep_pkgs.iter().any(|k| k == pkg));

        let model = ui.get_switcher_cards();
        if let Some(state) = self.switcher.state.as_ref() {
            for (i, _item) in state.items.iter().enumerate() {
                if !window.contains(&i)
                    && let Some(mut row) = model.row_data(i)
                    && row.has_preview
                {
                    row.preview = Image::default();
                    row.has_preview = false;
                    model.set_row_data(i, row);
                }
            }
        }

        if let Some(card) = model.row_data(focus) {
            ui.set_switcher_active_card(card);
        }
        ui.set_switcher_focused(focus as i32);
        ui.set_switcher_title(title.into());
        ui.set_switcher_active_is_home(is_home);
        ui.set_switcher_accent(accent);
        ui.window().request_redraw();
        self.load_next_switcher_preview(ui);
    }

    pub(super) fn switcher_move(&mut self, ui: &Launcher, delta: i32) {
        if self
            .switcher
            .state
            .as_mut()
            .is_some_and(|s| s.move_focus(delta))
        {
            self.sync_switcher_focus(ui);
        }
    }

    pub(super) fn switcher_select(&mut self, ui: &Launcher, idx: usize) {
        let Some(state) = self.switcher.state.as_mut() else {
            return;
        };
        if idx >= state.items.len() {
            return;
        }
        if state.focus == idx {
            self.switcher_activate(ui);
        } else {
            state.focus = idx;
            self.sync_switcher_focus(ui);
        }
    }

    pub(super) fn switcher_dismiss(&mut self, ui: &Launcher) {
        let is_home = self
            .switcher
            .state
            .as_ref()
            .and_then(SwitcherState::focused)
            .is_some_and(|item| item.is_home);
        if is_home {
            ui.set_switcher_bump_seq(ui.get_switcher_bump_seq().wrapping_add(1));
            ui.window().request_redraw();
            return;
        }
        let Some(focus) = self.switcher.state.as_ref().map(|s| s.focus) else {
            return;
        };
        if let Some(card) = ui.get_switcher_cards().row_data(focus) {
            ui.set_switcher_dismiss_card(card);
            ui.set_switcher_dismissing(true);
        }
        let Some((_removed_idx, removed)) = self
            .switcher
            .state
            .as_mut()
            .and_then(SwitcherState::dismiss_focused)
        else {
            return;
        };
        self.android.dismiss_switcher_app(&removed.package);
        self.switcher.previews.remove(&removed.package);
        self.switcher.attempted.remove(&removed.package);

        let cards: Vec<SwitcherCard> = self
            .switcher
            .state
            .as_ref()
            .unwrap()
            .items
            .iter()
            .enumerate()
            .map(|(i, item)| self.build_switcher_card(i, item))
            .collect();
        ui.set_switcher_cards(ModelRc::new(VecModel::from(cards)));
        self.sync_switcher_focus(ui);
    }

    pub(super) fn finish_switcher_dismiss(&mut self, ui: &Launcher) {
        ui.set_switcher_dismissing(false);
        ui.set_switcher_dismiss_card(SwitcherCard::default());
    }

    pub(super) fn switcher_activate(&mut self, ui: &Launcher) {
        let Some(item) = self
            .switcher
            .state
            .as_ref()
            .and_then(SwitcherState::focused)
            .cloned()
        else {
            self.close_switcher(ui);
            return;
        };
        if item.is_home {
            self.android.note_home_active();
            self.close_switcher(ui);
            return;
        }
        self.switcher.launching_pkg = Some(item.package);
        self.switcher.launch_submitted = false;
        ui.set_switcher_launching(true);
        ui.window().request_redraw();
        if !ui.get_enable_motion() {
            self.switcher_launch_ready(ui);
        }
    }

    pub(super) fn switcher_launch_ready(&mut self, ui: &Launcher) {
        if self.switcher.launch_submitted {
            return;
        }
        let Some(pkg) = self.switcher.launching_pkg.clone() else {
            return;
        };
        let Some((package, activity, category)) = self
            .find_app_by_package(&pkg)
            .map(|app| (app.package.clone(), app.activity.clone(), app.category.clone()))
        else {
            self.close_switcher(ui);
            ui.set_message(self.android.text("error.launch").into());
            return;
        };
        self.switcher.launch_submitted = true;
        let android = self.android.clone();
        self.launched_app = Some(package.clone());
        let weak = ui.as_weak();
        if std::thread::Builder::new()
            .name("altvos-switcher-launch".into())
            .spawn(move || {
                let ok = android
                    .launch_from_switcher(&package, &activity, &category)
                    .unwrap_or(false);
                if !ok {
                    let _ = weak.upgrade_in_event_loop(|ui| {
                        ui.set_switcher_launching(false);
                        ui.invoke_switcher_close();
                    });
                }
            })
            .is_err()
        {
            self.launched_app = None;
            self.close_switcher(ui);
            ui.set_message(self.android.text("error.launch").into());
        }
    }

    pub(super) fn close_switcher(&mut self, ui: &Launcher) {
        self.switcher.launching_pkg = None;
        self.switcher.launch_submitted = false;
        ui.set_switcher_home_capturing(false);
        ui.set_switcher_launching(false);
        ui.set_switcher_open(false);
        ui.window().request_redraw();
        if !ui.get_enable_motion() {
            self.finish_switcher_close(ui);
        }
    }

    pub(super) fn finish_switcher_close(&mut self, ui: &Launcher) {
        let returning_to_home = self.switcher.launching_pkg.is_none() && self.visible;
        self.switcher.state = None;
        self.switcher.epoch = self.switcher.epoch.wrapping_add(1);
        self.switcher.previews.clear();
        self.switcher.attempted.clear();
        self.switcher.icon_attempted.clear();
        self.switcher.pending_previews.clear();
        self.switcher.pending_icons.clear();
        self.switcher.launching_pkg = None;
        self.switcher.launch_submitted = false;
        self.switcher.live_home_capture = false;
        self.switcher.opened_at = None;
        self.android.set_switcher_active(false);
        if returning_to_home {
            self.switcher.home_visit_noted = true;
            self.android.note_home_active();
        }
        ui.set_switcher_open(false);
        ui.set_switcher_home_capturing(false);
        ui.set_switcher_launching(false);
        ui.set_switcher_animating(false);
        ui.set_switcher_open_p(0.0);
        ui.set_switcher_launch_p(0.0);
        ui.set_switcher_dismiss_p(0.0);
        ui.set_switcher_dismissing(false);
        ui.set_switcher_dismiss_card(SwitcherCard::default());
        ui.set_switcher_home_bump(0.0);
        ui.set_switcher_home_preview(Image::default());
        ui.set_switcher_active_card(SwitcherCard::default());
        ui.set_switcher_cards(ModelRc::default());
        if returning_to_home {
            self.load_next(ui);
        }
    }

    pub(super) fn load_next_switcher_preview(&mut self, ui: &Launcher) {
        if !self.visible
            || self.loader.busy
            || ui.get_switcher_launching()
            || ui.get_switcher_home_capturing()
        {
            return;
        }
        let Some(state) = self.switcher.state.as_ref() else {
            return;
        };
        // Never decode or upload texture upgrades while cards are actively moving:
        // peeking cards already have 640x360 textures in VRAM, and upgrading to
        // 960x540 waits until the scroll spring settles so every frame stays 60 FPS.
        let busy_anim = ui.get_switcher_animating();
        let focus = state.focus;
        let window = state.preview_window();

        let mut candidates: Vec<(usize, usize)> =
            window.map(|i| (i.abs_diff(focus), i)).collect();
        candidates.sort_by_key(|&(dist, idx)| (dist, idx));

        for (dist, idx) in &candidates {
            let item = &state.items[*idx];
            let (pkg_key, is_live_home) = if item.is_home {
                (HOME_PREVIEW_KEY, self.switcher.live_home_capture)
            } else {
                (item.package.as_str(), false)
            };
            if is_live_home {
                continue;
            }
            let (target_w, target_h) = SwitcherState::preview_resolution(*dist);
            let have_w = self
                .switcher
                .previews
                .get(pkg_key)
                .map_or(0, |(w, _)| *w);
            let tried_w = self.switcher.attempted.get(pkg_key).copied().unwrap_or(0);
            if have_w >= target_w || tried_w >= target_w {
                continue;
            }
            // During active animation, allow loading ONLY if the focused card has no preview yet.
            if busy_anim && (*dist > 0 || have_w > 0) {
                continue;
            }
            self.loader.submit(
                ui,
                self.switcher.epoch,
                Job::SwitcherPreview {
                    package: pkg_key.to_string(),
                    width: target_w,
                    height: target_h,
                },
            );
            return;
        }

        // Load missing app icons asynchronously off the UI thread when settled.
        if !busy_anim {
            for (_dist, idx) in candidates {
                let item = &state.items[idx];
                if item.is_home || self.switcher.icon_attempted.contains(&item.package) {
                    continue;
                }
                if let Some(app) = self.find_app_by_package(&item.package)
                    && !app.loaded
                    && app.package != settings::PACKAGE
                {
                    let pkg = item.package.clone();
                    let entry = app.entry.clone();
                    self.switcher.icon_attempted.insert(pkg.clone());
                    self.loader.submit(
                        ui,
                        self.switcher.epoch,
                        Job::SwitcherIcon {
                            package: pkg,
                            entry,
                        },
                    );
                    return;
                }
            }
        }
    }

    pub(super) fn apply_switcher_preview(
        &mut self,
        ui: &Launcher,
        epoch: u64,
        package: String,
        width: u32,
        pixels: Option<Pixels>,
    ) {
        if epoch != self.switcher.epoch || self.switcher.state.is_none() {
            return;
        }
        // Defer GPU texture uploads while cards are scrolling or launching so
        // mid-animation frame pacing stays locked at 60 FPS; allow the initial
        // focused card only on frame 0 (open_p == 0) when it has no preview yet.
        let focused_missing = ui.get_switcher_open_p() <= 0.001
            && self
                .switcher
                .state
                .as_ref()
                .and_then(SwitcherState::focused)
                .is_some_and(|item| {
                    let key = if item.is_home {
                        HOME_PREVIEW_KEY
                    } else {
                        item.package.as_str()
                    };
                    key == package && !self.switcher.previews.contains_key(key)
                });
        if (ui.get_switcher_animating() || ui.get_switcher_launching()) && !focused_missing {
            self.switcher
                .pending_previews
                .push((epoch, package, width, pixels));
            return;
        }
        self.apply_switcher_preview_now(ui, epoch, package, width, pixels);
        self.load_next_switcher_preview(ui);
    }

    fn apply_switcher_preview_now(
        &mut self,
        ui: &Launcher,
        epoch: u64,
        package: String,
        width: u32,
        pixels: Option<Pixels>,
    ) {
        if epoch != self.switcher.epoch || self.switcher.state.is_none() {
            return;
        }
        self.switcher.attempted.insert(package.clone(), width);
        if let Some(pixels) = pixels {
            if package == HOME_PREVIEW_KEY {
                if !self.switcher.live_home_capture {
                    let image = pixels.into_image();
                    self.switcher
                        .previews
                        .insert(HOME_PREVIEW_KEY.to_string(), (width, image.clone()));
                    ui.set_switcher_home_preview(image);
                }
                return;
            }
            let state = self.switcher.state.as_ref().unwrap();
            let window = state.preview_window();
            let focus = state.focus;
            let pos = state
                .items
                .iter()
                .position(|item| !item.is_home && item.package == package);
            if let Some(idx) = pos
                && window.contains(&idx)
            {
                let image = pixels.into_image();
                self.switcher
                    .previews
                    .insert(package, (width, image.clone()));
                let model = ui.get_switcher_cards();
                if let Some(mut row) = model.row_data(idx) {
                    row.preview = image;
                    row.has_preview = true;
                    model.set_row_data(idx, row.clone());
                    if idx == focus {
                        ui.set_switcher_active_card(row);
                    }
                }
            }
        }
    }

    pub(super) fn apply_switcher_icon(
        &mut self,
        ui: &Launcher,
        epoch: u64,
        package: String,
        icon: Option<(Pixels, [u8; 3])>,
    ) {
        if ui.get_switcher_animating() || ui.get_switcher_launching() {
            self.switcher.pending_icons.push((epoch, package, icon));
            return;
        }
        self.apply_switcher_icon_now(ui, epoch, package, icon);
        self.load_next_switcher_preview(ui);
    }

    fn apply_switcher_icon_now(
        &mut self,
        ui: &Launcher,
        epoch: u64,
        package: String,
        icon: Option<(Pixels, [u8; 3])>,
    ) {
        if let Some((pixels, [r, g, b])) = icon {
            let image = pixels.into_image();
            let color = Color::from_rgb_u8(r, g, b);
            self.store_loaded_app_icon(&package, image.clone(), color);
            if epoch == self.switcher.epoch
                && let Some(state) = self.switcher.state.as_ref()
                && let Some(idx) = state
                    .items
                    .iter()
                    .position(|item| !item.is_home && item.package == package)
            {
                let focus = state.focus;
                let model = ui.get_switcher_cards();
                if let Some(mut row) = model.row_data(idx) {
                    row.banner = image.size().width > image.size().height;
                    row.icon = image;
                    row.color = color;
                    model.set_row_data(idx, row.clone());
                    if idx == focus {
                        ui.set_switcher_active_card(row);
                        ui.set_switcher_accent(color);
                    }
                }
            }
        }
    }
}
