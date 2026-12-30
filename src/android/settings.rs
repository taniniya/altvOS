use super::*;

pub(super) const PACKAGE: &str = "com.altvos.settings";

struct Page {
    id: String,
    title: String,
    selected: i32,
}

#[derive(Default)]
pub(super) struct Settings {
    stack: Vec<Page>,
    pub(super) from_tile: bool,
}

impl Android {
    fn settings_rows(&self, page: &str) -> JniResult<Vec<SettingRow>> {
        self.call(|env, activity| {
            let page_is_wifi = page == "panel4";
            let page = env.new_string(page)?;
            let array = env
                .call_method(
                    activity,
                    "settingsRows",
                    "(Ljava/lang/String;)[Lcom/altvos/DeviceSettings$Row;",
                    &[JValue::Object(&page)],
                )?
                .l()?;
            let array = JObjectArray::from(array);
            (0..env.get_array_length(&array)?)
                .map(|i| {
                    env.with_local_frame(10, |env| {
                        let row = env.get_object_array_element(&array, i)?;
                        Ok(SettingRow {
                            signal: if page_is_wifi {
                                env.get_field(&row, "signal", "I")?.i()?
                            } else {
                                0
                            },
                            label: string_field(env, &row, "label")?.into(),
                            value: string_field(env, &row, "value")?.into(),
                            action: string_field(env, &row, "action")?.into(),
                        })
                    })
                })
                .collect()
        })
    }

    pub(super) fn settings_caption(&self, page: &str) -> String {
        self.call(|env, activity| {
            let page = env.new_string(page)?;
            let value = JString::from(
                env.call_method(
                    activity,
                    "settingsCaption",
                    "(Ljava/lang/String;)Ljava/lang/String;",
                    &[JValue::Object(&page)],
                )?
                .l()?,
            );
            Ok(env.get_string(&value)?.into())
        })
        .unwrap_or_default()
    }

    pub(super) fn preferences(&self, ui: &Launcher) {
        let flags = self
            .call(|env, a| env.call_method(a, "settingsFlags", "()I", &[])?.i())
            .unwrap_or(31759);
        ui.set_custom_wall(flags & 32 != 0);
        ui.set_wall_dim(((flags >> 6) & 7) as f32 * 0.1);
        ui.set_check_wall(true);
        ui.window().request_redraw();
        ui.set_enable_shelf(flags & 1 != 0);
        ui.set_lite_mode(flags & 4096 != 0);
        ui.set_touch_remote(flags & 8192 != 0);
        ui.set_enable_glass(flags & 2 != 0);
        ui.set_enable_zoom(flags & 4 != 0);
        ui.set_enable_clock(flags & 8 != 0);
        ui.set_light_theme(flags & 512 != 0);
        ui.set_enable_glow(flags & 1024 != 0);
        ui.set_enable_motion(flags & 2048 != 0);
        // Fork bits: lite 4096 / touch 8192, so upstream brands moves to 16384
        // (DeviceSettings.flags() must emit brands as 16384, not 4096).
        ui.set_enable_brands(flags & 16384 != 0);
    }

    pub(super) fn sync_theme(&self, ui: &Launcher) {
        let flags = self
            .call(|env, a| env.call_method(a, "settingsFlags", "()I", &[])?.i())
            .unwrap_or(543);
        let light = flags & 512 != 0;
        if ui.get_light_theme() != light {
            ui.set_light_theme(light);
        }
    }
}

impl State {
    pub(super) fn relocalize(&mut self, ui: &Launcher) {
        self.android.apply_copy(ui);
        self.refresh_settings_title(ui);
        if self.visible && ui.get_copy_language() != self.shelf_language.as_str() {
            self.sync_focus_inner(ui, true);
        }
        for page in &mut self.settings.stack {
            page.title = self.android.settings_title(&page.id);
        }
        if !self.settings.stack.is_empty() {
            self.show_page(ui, ui.get_setting_index());
        }
        if ui.get_quick() >= 0 {
            self.refresh_quick(ui);
        }
        ui.set_clock(self.android.caption("clockText").unwrap_or_default().into());
        self.loader.refresh_panel(ui);
    }

    pub(super) fn refresh_quick(&self, ui: &Launcher) {
        let id = ui.get_quick();
        if id >= 0 {
            self.refresh_quick_for(ui, id);
        }
    }

    pub(super) fn refresh_quick_for(&self, ui: &Launcher, id: i32) {
        let rows = self
            .android
            .settings_rows(&format!("panel{id}"))
            .unwrap_or_default();
        let previous = ui.get_quick_rows();
        if previous.row_count() == rows.len() && previous.iter().eq(rows.iter().cloned()) {
            ui.set_quick_index(
                ui.get_quick_index()
                    .clamp(0, rows.len().saturating_sub(1) as i32),
            );
        } else {
            let old = previous.row_data(ui.get_quick_index() as usize);
            let index = old
                .and_then(|r| {
                    rows.iter()
                        .position(|v| !r.action.is_empty() && v.action == r.action)
                })
                .map_or(ui.get_quick_index(), |v| v as i32);
            ui.set_quick_index(index.clamp(0, rows.len().saturating_sub(1) as i32));
            ui.set_quick_rows(ModelRc::new(VecModel::from(rows)));
        }
        ui.set_network(
            self.android
                .caption("connection")
                .unwrap_or_default()
                .into(),
        );
    }

    pub(super) fn prime_menu(&mut self, ui: &Launcher) {
        if !ui.get_settings_title().is_empty() || ui.get_prepare_menu() || ui.get_menu_primed() {
            return;
        }
        match self.android.settings_rows("root") {
            Ok(rows) if !rows.is_empty() => {
                ui.set_menu_prime_title(self.android.settings_title("root").into());
                ui.set_section("root".into());
                ui.set_settings_rows(ModelRc::new(VecModel::from(rows)));
                ui.set_setting_index(0);
                ui.set_menu_prime(0);
                ui.set_prepare_menu(true);
                ui.window().request_redraw();
            }
            _ => ui.set_menu_primed(true),
        }
    }

    pub(super) fn open_settings(&mut self, ui: &Launcher, from_tile: bool) {
        if !from_tile {
            // Collapse Control Center immediately so it never competes with Preferences fade.
            ui.set_panel_instant_close(true);
        }
        ui.set_panel(-1);
        ui.set_prepare_menu(false);
        ui.set_closing(false);
        self.settings.from_tile = from_tile;
        self.settings.stack = vec![Page {
            id: "root".into(),
            title: self.android.settings_title("root"),
            selected: 0,
        }];
        self.show_page(ui, 0);
        if !ui.get_settings_title().is_empty() {
            if from_tile || !ui.get_enable_motion() || !ui.get_frame_notifications() {
                ui.set_menu_fade_mode(0);
                ui.set_settings_open(1.0);
            } else {
                ui.set_settings_open(0.0);
                ui.set_preparing_transition(true);
                ui.set_menu_fade_mode(1);
            }
            ui.set_settings_shown(true);
            ui.window().request_redraw();
        }
    }

    pub(super) fn finish_settings_close(&mut self, ui: &Launcher) {
        self.settings.from_tile = false;
        ui.set_menu_fade_mode(0);
        ui.set_settings_open(0.0);
        ui.set_settings_shown(false);
        ui.set_settings_title("".into());
        ui.set_settings_rows(ModelRc::default());
        ui.set_prepare_menu(false);
        self.prepare_shelf(ui);
        self.sync_focus_inner(ui, true);
    }

    pub(super) fn show_page(&self, ui: &Launcher, selected: i32) {
        let Some(page) = self.settings.stack.last() else {
            return;
        };
        if page.id == "language" {
            fonts::ensure_language_picker(&self.android.language_code());
        }
        match self.android.settings_rows(&page.id) {
            Ok(rows) if !rows.is_empty() => {
                let first_focusable = rows
                    .iter()
                    .position(|row| row.action != "header")
                    .unwrap_or(0) as i32;
                let last = rows.len() as i32 - 1;
                if !ui.get_settings_title().is_empty() && ui.get_section() != page.id.as_str() {
                    // New pages request their initial selection, Back restores a saved index.
                    ui.invoke_begin_page_change(selected >= 0);
                }
                ui.set_settings_title(page.title.as_str().into());
                ui.set_settings_caption(self.android.settings_caption(&page.id).into());
                ui.set_section(page.id.as_str().into());
                let mut target = if selected < 0 && (page.id == "interval" || page.id == "language") {
                    rows.iter().position(|row| row.value == "✓").unwrap_or(first_focusable as usize) as i32
                } else if selected < 0 {
                    first_focusable
                } else {
                    selected.clamp(0, last)
                };
                if rows.get(target as usize).is_some_and(|row| row.action == "header") {
                    target = rows
                        .iter()
                        .enumerate()
                        .skip(target as usize)
                        .find(|(_, row)| row.action != "header")
                        .map_or(first_focusable, |(i, _)| i as i32);
                }
                ui.set_settings_rows(ModelRc::new(VecModel::from(rows)));
                ui.set_setting_index(target);
            }
            _ => ui.set_message(self.android.text("error.settings").into()),
        }
    }

    pub(super) fn move_setting(&self, ui: &Launcher, delta: i32) {
        if delta == 0 {
            return;
        }
        let rows = ui.get_settings_rows();
        let count = rows.row_count() as i32;
        if count <= 0 {
            return;
        }
        let step = if delta > 0 { 1 } else { -1 };
        let mut next = ui.get_setting_index() + step;
        while next >= 0 && next < count {
            if rows.row_data(next as usize).is_some_and(|r| r.action != "header") {
                ui.set_setting_index(next);
                ui.set_setting_focus_early(true);
                return;
            }
            next += step;
        }
    }

    pub(super) fn setting(&mut self, ui: &Launcher, index: i32, direction: i32) {
        ui.set_message("".into());
        if index < 0 {
            self.settings.stack.pop();
            if let Some(page) = self.settings.stack.last() {
                self.show_page(ui, page.selected);
            } else if ui.get_launching() {
                self.finish_settings_close(ui);
            } else if self.settings.from_tile
                && self.focused_app().is_some_and(|a| a.package == PACKAGE)
            {
                ui.set_menu_fade_mode(0);
                ui.set_settings_shown(false);
                ui.set_transition_progress(1.0);
                ui.set_preparing_transition(true);
                ui.set_captured(false);
                ui.set_closing(true);
            } else {
                ui.set_settings_shown(false);
                if ui.get_enable_motion() && ui.get_frame_notifications() {
                    ui.set_preparing_transition(true);
                    ui.set_menu_fade_mode(2);
                    ui.window().request_redraw();
                } else {
                    self.finish_settings_close(ui);
                }
            }
            return;
        }
        let Some(row) = ui.get_settings_rows().row_data(index as usize) else {
            return;
        };
        if row.action.is_empty() || row.action == "header" {
            return;
        }
        // Like tvOS Siri Remote, Left/Right only adjust inline value controls
        // and never pop pages or close Settings (Back always handles going back).
        let adjustable = matches!(
            row.action.as_str(),
            "volume" | "theme" | "wall:category" | "wall:interval" | "wall:dim" | "wall:source"
        );
        if direction != 0 && !adjustable {
            return;
        }
        if row.action == "setup" {
            self.settings.stack.clear();
            self.settings.from_tile = false;
            ui.set_closing(false);
            ui.set_settings_shown(false);
            ui.set_settings_title("".into());
            ui.set_settings_rows(ModelRc::default());
            self.setup(ui, 3);
        } else if row.action == "switcher:open" {
            self.settings.stack.clear();
            self.settings.from_tile = false;
            ui.set_closing(false);
            ui.set_settings_shown(false);
            ui.set_settings_title("".into());
            ui.set_settings_rows(ModelRc::default());
            self.open_switcher(ui, "");
        } else if let Some(id) = row.action.strip_prefix("page:") {
            if let Some(page) = self.settings.stack.last_mut() {
                page.selected = index;
            }
            self.settings.stack.push(Page {
                id: id.into(),
                title: row.label.to_string(),
                selected: 0,
            });
            self.show_page(ui, -1);
        } else if !row.action.is_empty() {
            let ok = self
                .android
                .call(|env, a| {
                    let action = env.new_string(row.action.as_str())?;
                    env.call_method(
                        a,
                        "settingsApply",
                        "(Ljava/lang/String;I)Z",
                        &[JValue::Object(&action), JValue::Int(direction)],
                    )?
                    .z()
                })
                .unwrap_or(false);
            if !ok {
                ui.set_message(self.android.text("error.unavailable").into());
            } else if row.action.starts_with("timeout:") && ui.get_section() == "interval" {
                self.setting(ui, -1, 0);
            } else if row.action == "theme"
                || row.action == "switcher:clear"
                || row.action.starts_with("toggle:")
                || row.action == "mouse:toggle"
                || row.action.starts_with("wall:")
                || row.action.starts_with("timeout:")
                || row.action.starts_with("language:")
                || (row.action == "volume" && direction != 0)
            {
                self.android.preferences(ui);
                if row.action == "toggle:photo" {
                    self.android.avatar(ui);
                }
                if row.action.starts_with("language:") {
                    self.relocalize(ui);
                }
                self.show_page(ui, index);
            }
        }
    }
}
