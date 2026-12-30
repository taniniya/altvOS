use super::*;

// Order matches SetupFlow.java. The icon indices reuse the control center symbols.
const KEYS: [&str; 12] = [
    "language",
    "intro",
    "wifi",
    "bluetooth",
    "tv",
    "photo",
    "write",
    "quiet",
    "power",
    "update",
    "home",
    "",
];
const ICONS: [i32; 12] = [-1, -1, 4, 14, 15, 2, 1, 5, 3, 16, 0, -1];

impl State {
    pub(super) fn setup(&mut self, ui: &Launcher, command: i32) {
        if command == 0 && ui.get_setup_page() == 0 {
            self.android.preview_language(ui.get_setup_language());
            self.android.apply_copy(ui);
            self.refresh_settings_title(ui);
        }
        let status = self
            .android
            .call(|env, a| {
                env.call_method(a, "setupAction", "(I)I", &[JValue::Int(command)])?
                    .i()
            })
            .unwrap_or(-1);
        ui.set_setup_waiting(status == -2);
        if status == -2 {
            return;
        }
        let index = status % 100;
        let Some(key) = KEYS.get(index as usize).copied() else {
            if ui.get_setup_page() >= 0 {
                ui.set_setup_page(-1);
                self.android.avatar(ui);
                self.sync_focus_inner(ui, true);
            }
            return;
        };
        let declined = status >= 100;
        if index == 0 {
            fonts::ensure_language_picker(&self.android.language_code());
            ui.set_setup_title(self.android.text("language.title").into());
            ui.set_setup_body(self.android.text("language.body").into());
            ui.set_setup_button(self.android.text("language.continue").into());
            ui.set_setup_languages(ModelRc::new(VecModel::from(
                self.android.language_choices(),
            )));
            ui.set_setup_language(self.android.language_index());
        } else if key.is_empty() {
            ui.set_setup_title("".into());
            ui.set_setup_body("".into());
            ui.set_setup_button("".into());
        } else {
            ui.set_setup_title(self.android.text(&format!("setup.{key}.title")).into());
            ui.set_setup_body(self.android.text(&format!("setup.{key}.body")).into());
            ui.set_setup_button(
                if declined {
                    self.android.text("setup.retry")
                } else {
                    self.android.text(&format!("setup.{key}.button"))
                }
                .into(),
            );
        }
        ui.set_setup_icon(ICONS[index as usize]);
        ui.set_setup_declined(declined);
        ui.set_setup_secondary(declined);
        ui.set_setup_page(index);
        self.android.apply_copy(ui);
    }
}
