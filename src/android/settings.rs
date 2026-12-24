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

    pub(super) fn preferences(&self, ui: &Launcher) {
        let flags = self
            .call(|env, a| env.call_method(a, "settingsFlags", "()I", &[])?.i())
            .unwrap_or(31);
        ui.set_custom_wall(flags & 32 != 0);
        ui.set_wall_dim(((flags >> 6) & 7) as f32 * 0.1);
        ui.set_check_wall(true);
        ui.window().request_redraw();
        ui.set_enable_shelf(flags & 1 != 0);
        ui.set_lite_mode(flags & 512 != 0);
        ui.set_touch_remote(flags & 1024 != 0);
        ui.set_enable_glass(flags & 2 != 0);
        ui.set_enable_zoom(flags & 4 != 0);
        ui.set_enable_clock(flags & 8 != 0);
        ui.set_enable_youtube(flags & 16 != 0);
    }
}

impl State {
    pub(super) fn relocalize(&mut self, ui: &Launcher) {
        self.android.apply_copy(ui);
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
        if ui.get_quick() < 0 {
            return;
        }
        let prefix = if ui.get_optics_ready() {
            "panel"
        } else {
            "quick"
        };
        let rows = self
            .android
            .settings_rows(&format!("{prefix}{}", ui.get_quick()))
            .unwrap_or_default();
        let previous = ui.get_quick_rows();
        if ui.get_optics_ready()
            && previous.row_count() == rows.len()
            && previous.iter().eq(rows.iter().cloned())
        {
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

    pub(super) fn open_settings(&mut self, ui: &Launcher) {
        ui.set_panel(-1);
        ui.set_prepare_menu(false);
        if ui.get_menu_primed() {
            ui.set_menu_warmup(2);
        }
        self.settings.stack = vec![Page {
            id: "root".into(),
            title: self.android.settings_title("root"),
            selected: 0,
        }];
        self.show_page(ui, 0);
    }

    pub(super) fn show_page(&self, ui: &Launcher, selected: i32) {
        let Some(page) = self.settings.stack.last() else {
            return;
        };
        match self.android.settings_rows(&page.id) {
            Ok(rows) if !rows.is_empty() => {
                let last = rows.len() as i32 - 1;
                if !ui.get_settings_title().is_empty() && ui.get_section() != page.id.as_str() {
                    // New pages request their initial selection, Back restores a saved index.
                    ui.invoke_begin_page_change(selected >= 0);
                }
                ui.set_settings_title(page.title.as_str().into());
                ui.set_section(page.id.as_str().into());
                let selected = if selected < 0 && (page.id == "interval" || page.id == "language") {
                    rows.iter().position(|row| row.value == "✓").unwrap_or(0) as i32
                } else {
                    selected
                };
                ui.set_settings_rows(ModelRc::new(VecModel::from(rows)));
                ui.set_setting_index(selected.clamp(0, last));
            }
            _ => ui.set_message(self.android.text("error.settings").into()),
        }
    }

    pub(super) fn setting(&mut self, ui: &Launcher, index: i32, direction: i32) {
        ui.set_message("".into());
        if index < 0 {
            self.settings.stack.pop();
            if let Some(page) = self.settings.stack.last() {
                self.show_page(ui, page.selected);
            } else {
                ui.set_settings_title("".into());
                ui.set_settings_rows(ModelRc::default());
                ui.set_prepare_menu(false);
                self.prepare_shelf(ui);
                self.sync_focus_inner(ui, true);
            }
            return;
        }
        let Some(row) = ui.get_settings_rows().row_data(index as usize) else {
            return;
        };
        // A horizontal gesture can adjust a control or navigate, never confirm an action.
        let adjustable = matches!(
            row.action.as_str(),
            "volume" | "wall:category" | "wall:interval" | "wall:dim" | "wall:source"
        );
        if direction != 0 && !adjustable {
            if direction < 0 {
                return self.setting(ui, -1, 0);
            }
            if !row.action.starts_with("page:") {
                return;
            }
        }
        if row.action == "setup" {
            self.settings.stack.clear();
            ui.set_settings_title("".into());
            ui.set_settings_rows(ModelRc::default());
            self.setup(ui, 3);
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
            } else if row.action.starts_with("toggle:")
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
