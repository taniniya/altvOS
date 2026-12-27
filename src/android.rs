use std::{cell::RefCell, ops::Range, rc::Rc, sync::Arc};

use jni::{
    JNIEnv, JavaVM,
    errors::Result as JniResult,
    objects::{GlobalRef, JIntArray, JObject, JObjectArray, JString, JValue},
};
use slint::android::android_activity::{AndroidApp, MainEvent, PollEvent};
use slint::{
    Color, ComponentHandle, Image, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer, VecModel,
};

use crate::grid::Focus;
use crate::visibility::Hidden;

slint::include_modules!();

mod fonts;
mod glass;
mod settings;
mod setup;

mod loader;
use crate::window::{COLUMNS, priority, resident};
use loader::{Job, Loader, Neighbor, Output, Pixels, Poster};
const ICON_SIZE: u32 = 144;

// A model can change in place without replacing its Slint handle.
fn invalidate_grid(ui: &Launcher) {
    if ui.get_optics_ready() {
        ui.set_grid_revision(ui.get_grid_revision().wrapping_add(1));
    }
}

static GEAR: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/gear.rgba"));
static SETTINGS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/settings.rgba"));
static SOFT_SETTINGS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/settings-soft.rgba"));

fn discard_asset(asset: &'static [u8]) {
    // SAFETY: include_bytes! is immutable file-backed .rodata. Only discard
    // complete pages inside this single asset. The mapping remains readable
    // and Android can fault the original bytes back in on the next upload.
    unsafe {
        let page = libc::sysconf(libc::_SC_PAGESIZE);
        if page <= 0 {
            return;
        }
        let page = page as usize;
        let base = asset.as_ptr() as usize;
        let start = base.next_multiple_of(page);
        let end = (base + asset.len()) / page * page;
        if end > start {
            libc::madvise(start as *mut libc::c_void, end - start, libc::MADV_DONTNEED);
        }
    }
}

struct App {
    package: String,
    activity: String,
    category: String,
    title: String,
    icon: Image,
    loaded: bool,
    id: usize,
    entry: GlobalRef,
    revision: i64,
    color: Color,
}

struct Android {
    vm: JavaVM,
    activity: GlobalRef,
}

impl Android {
    fn new(app: &AndroidApp) -> JniResult<Self> {
        // AndroidApp exposes the VM and a global JNI reference for the live NativeActivity.
        let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) }?;
        let activity = {
            let env = vm.attach_current_thread()?;
            let activity = unsafe { JObject::from_raw(app.activity_as_ptr().cast()) };
            env.new_global_ref(&activity)?
        };
        Ok(Self { vm, activity })
    }

    fn call<T>(
        &self,
        f: impl FnOnce(&mut JNIEnv<'_>, &JObject<'_>) -> JniResult<T>,
    ) -> JniResult<T> {
        let mut env = self.vm.attach_current_thread()?;
        let result = env.with_local_frame(16, |env| f(env, self.activity.as_obj()));
        if result.is_err() && env.exception_check()? {
            env.exception_describe()?;
            env.exception_clear()?;
        }
        result
    }

    fn apps(&self) -> JniResult<(Vec<App>, Hidden<App>)> {
        self.call(|env, activity| {
            let entries = env
                .call_method(
                    activity,
                    "installedApps",
                    "()[Lcom/altvos/LauncherActivity$AppEntry;",
                    &[],
                )?
                .l()?;
            let entries = JObjectArray::from(entries);
            let mut apps = Vec::new();
            for index in 0..env.get_array_length(&entries)? {
                let app = env.with_local_frame(12, |env| -> JniResult<App> {
                    let entry = env.get_object_array_element(&entries, index)?;
                    Ok(App {
                        package: string_field(env, &entry, "packageName")?,
                        activity: string_field(env, &entry, "activityName")?,
                        category: string_field(env, &entry, "category")?,
                        title: string_field(env, &entry, "title")?,
                        icon: Image::default(),
                        loaded: false,
                        revision: env.get_field(&entry, "revision", "J")?.j()?,
                        id: 0,
                        entry: env.new_global_ref(entry)?,
                        color: Color::from_rgb_u8(40, 54, 76),
                    })
                })?;
                apps.push(app);
            }
            apps.sort_by_cached_key(|app| (app.title.to_lowercase(), app.package.clone()));
            let order = JString::from(
                env.call_method(activity, "order", "()Ljava/lang/String;", &[])?
                    .l()?,
            );
            let order: String = env.get_string(&order)?.into();
            let (mut visible, hidden) = Hidden::split(apps, &order, |a| &a.package);
            if !order
                .lines()
                .any(|line| line.trim_start_matches('!') == settings::PACKAGE)
                && let Some(i) = visible.iter().position(|a| a.package == settings::PACKAGE)
            {
                let tile = visible.remove(i);
                visible.insert(visible.len().min(COLUMNS - 1), tile);
            }
            // Recent apps row: dock row stays, recents become the second row.
            let recent = JString::from(
                env.call_method(activity, "recentApps", "()Ljava/lang/String;", &[])?
                    .l()?,
            );
            let recent: String = env.get_string(&recent)?.into();
            let dock = COLUMNS.min(visible.len());
            let mut recents: Vec<App> = Vec::new();
            for pkg in recent.lines().take(6) {
                if let Some(i) = visible[dock..].iter().position(|a| a.package == pkg) {
                    recents.push(visible.remove(dock + i));
                }
            }
            let at = dock.min(visible.len());
            for (offset, app) in recents.into_iter().enumerate() {
                visible.insert(at + offset, app);
            }
            Ok((visible, hidden))
        })
    }

    fn caption(&self, method: &str) -> JniResult<String> {
        self.call(|env, activity| {
            let time = JString::from(
                env.call_method(activity, method, "()Ljava/lang/String;", &[])?
                    .l()?,
            );
            Ok(env.get_string(&time)?.into())
        })
    }

    pub(super) fn text(&self, key: &str) -> String {
        self.call(|env, activity| {
            let key = env.new_string(key)?;
            let value = JString::from(
                env.call_method(
                    activity,
                    "text",
                    "(Ljava/lang/String;)Ljava/lang/String;",
                    &[JValue::Object(&key)],
                )?
                .l()?,
            );
            Ok(env.get_string(&value)?.into())
        })
        .unwrap_or_else(|_| key.to_string())
    }

    pub(super) fn rtl(&self) -> bool {
        self.call(|env, activity| env.call_method(activity, "rtl", "()Z", &[])?.z())
            .unwrap_or(false)
    }

    pub(super) fn language_code(&self) -> String {
        self.call(|env, activity| {
            let value = JString::from(
                env.call_method(activity, "languageCode", "()Ljava/lang/String;", &[])?
                    .l()?,
            );
            Ok(env.get_string(&value)?.into())
        })
        .unwrap_or_else(|_| "en".into())
    }

    pub(super) fn language_index(&self) -> i32 {
        self.call(|env, activity| env.call_method(activity, "languageIndex", "()I", &[])?.i())
            .unwrap_or(0)
    }

    pub(super) fn language_choices(&self) -> Vec<slint::SharedString> {
        self.call(|env, activity| {
            let array = JObjectArray::from(
                env.call_method(activity, "languageChoices", "()[Ljava/lang/String;", &[])?
                    .l()?,
            );
            (0..env.get_array_length(&array)?)
                .map(|i| {
                    let value = JString::from(env.get_object_array_element(&array, i)?);
                    let label: String = env.get_string(&value)?.into();
                    Ok(label.into())
                })
                .collect()
        })
        .unwrap_or_default()
    }

    pub(super) fn preview_language(&self, index: i32) {
        let _ = self.call(|env, activity| {
            env.call_method(activity, "previewLanguage", "(I)V", &[JValue::Int(index)])?;
            Ok(())
        });
    }

    pub(super) fn settings_title(&self, page: &str) -> String {
        self.call(|env, activity| {
            let page = env.new_string(page)?;
            let value = JString::from(
                env.call_method(
                    activity,
                    "settingsTitle",
                    "(Ljava/lang/String;)Ljava/lang/String;",
                    &[JValue::Object(&page)],
                )?
                .l()?,
            );
            Ok(env.get_string(&value)?.into())
        })
        .unwrap_or_else(|_| self.text("settings"))
    }

    pub(super) fn apply_copy(&self, ui: &Launcher) {
        let language = self.language_code();
        if ui.get_copy_language() == language.as_str() {
            return;
        }
        fonts::apply(&language);
        ui.set_copy_language(language.into());
        ui.set_rtl(self.rtl());
        ui.set_copy_listings_hint(self.text("hint.listings").into());
        ui.set_copy_watching(self.text("shelf.continue").into());
        ui.set_copy_recommendations(self.text("shelf.recommendations").into());
        ui.set_copy_next_recs(self.text("shelf.next_recs").into());
        ui.set_copy_back_watch(self.text("shelf.back_watch").into());
        ui.set_copy_continue(self.text("shelf.continue_item").into());
        ui.set_copy_hidden_all(self.text("home.hidden_all").into());
        ui.set_copy_no_apps(self.text("home.no_apps").into());
        ui.set_copy_play(self.text("trailer.play").into());
        ui.set_copy_pause(self.text("trailer.pause").into());
        ui.set_copy_details(self.text("trailer.details").into());
        ui.set_copy_hidden(self.text("menu.hidden").into());
        ui.set_copy_move(self.text("menu.move").into());
        ui.set_copy_hide(self.text("menu.hide").into());
        ui.set_copy_restore(self.text("menu.restore").into());
        ui.set_copy_no_hidden(self.text("menu.no_hidden").into());
        ui.set_copy_volume_hint(self.text("hint.volume").into());
        ui.set_copy_sleep_hint(self.text("hint.sleep").into());
        ui.set_copy_sleep_more(self.text("hint.sleep_more").into());
        ui.set_copy_setup_later(self.text("setup.later").into());
        ui.set_copy_setup_skip(self.text("setup.skip").into());
        ui.set_copy_setup_failed(self.text("setup.failed").into());
        ui.set_copy_setup_ok(self.text("setup.ok").into());
        ui.set_copy_no_network(self.text("no_network").into());
        ui.set_copy_parental(self.text("control.parental").into());
        ui.set_copy_recent(self.text("home.recent").into());
        ui.set_control_labels(ModelRc::new(VecModel::from(vec![
            self.text("control.home").into(),
            self.text("control.settings").into(),
            self.text("control.profile").into(),
            self.text("control.power").into(),
            self.text("control.wifi").into(),
            self.text("control.dnd").into(),
            self.text("control.audio").into(),
            self.text("control.sleep").into(),
            self.text("control.gamepads").into(),
            self.text("control.access").into(),
            self.text("control.security").into(),
            self.text("control.muse").into(),
        ])));
        ui.set_quick_titles(ModelRc::new(VecModel::from(vec![
            "".into(),
            "".into(),
            self.text("quick.profile").into(),
            self.text("quick.power").into(),
            "Wi-Fi".into(),
            self.text("quick.dnd").into(),
            self.text("quick.audio").into(),
            self.text("quick.sleep").into(),
            self.text("quick.remotes").into(),
            self.text("quick.access").into(),
            self.text("quick.protect").into(),
            "Muse".into(),
        ])));
        ui.set_setup_languages(ModelRc::new(VecModel::from(self.language_choices())));
        ui.set_setup_language(self.language_index());
    }

    fn avatar(&self, ui: &Launcher) {
        let photo = self.call(|env, a| {
            let pixels = JIntArray::from(env.call_method(a, "profilePhoto", "()[I", &[])?.l()?);
            if pixels.is_null() || env.get_array_length(&pixels)? != 96 * 96 {
                return Ok(Image::default());
            }
            let mut data = vec![0; 96 * 96];
            env.get_int_array_region(&pixels, 0, &mut data)?;
            let mut buffer = SharedPixelBuffer::<Rgba8Pixel>::new(96, 96);
            for (out, pixel) in buffer.make_mut_slice().iter_mut().zip(data) {
                let [a, r, g, b] = pixel.to_be_bytes();
                *out = Rgba8Pixel::new(r, g, b, a);
            }
            Ok(Image::from_rgba8(buffer))
        });
        ui.set_avatar(photo.unwrap_or_default());
    }

    fn entrance(&self, ui: &Launcher) {
        if self
            .call(|env, a| env.call_method(a, "takeEntrance", "()Z", &[])?.z())
            .unwrap_or(false)
            && ui.get_settings_title().is_empty()
        {
            ui.invoke_enter_home();
        }
    }

    fn neighbor(&self, id: u64) -> JniResult<Neighbor> {
        self.call(|env, activity| {
            let item = env
                .call_method(
                    activity,
                    "takeNeighbor",
                    "(J)Lcom/altvos/Shelf$Artwork;",
                    &[JValue::Long(id as i64)],
                )?
                .l()?;
            if item.is_null() {
                return Ok(Neighbor::Pending);
            }
            read_pixels(env, &item).map(Neighbor::Ready)
        })
    }

    fn cards(&self, epoch: u64) -> JniResult<Option<Vec<Poster>>> {
        self.call(|env, activity| {
            let cards = env
                .call_method(
                    activity,
                    "shelfCards",
                    "(J)[Lcom/altvos/Shelf$Card;",
                    &[JValue::Long(epoch as i64)],
                )?
                .l()?;
            if cards.is_null() {
                return Ok(None);
            }
            let cards = JObjectArray::from(cards);
            let mut list = Vec::new();
            for index in 0..env.get_array_length(&cards)? {
                list.push(env.with_local_frame(16, |env| -> JniResult<Poster> {
                    let item = env.get_object_array_element(&cards, index)?;
                    let title = string_field(env, &item, "title")?;
                    let image = read_pixels(env, &item)?;
                    let continuation = env.get_field(&item, "continuation", "Z")?.z()?;
                    Ok(Poster {
                        poster: string_field(env, &item, "poster")?,
                        section: string_field(env, &item, "section")?,
                        link: string_field(env, &item, "link")?,
                        video: string_field(env, &item, "video")?,
                        refreshing: env.get_field(&item, "refreshing", "Z")?.z()?,
                        detail: string_field(env, &item, "detail")?,
                        progress: env.get_field(&item, "progress", "F")?.f()?,
                        title,
                        pixels: image,
                        continuation,
                    })
                })?);
            }
            Ok(Some(list))
        })
    }

    fn launch(&self, package: &str, activity_name: &str, category: &str) -> JniResult<bool> {
        self.call(|env, activity| {
            let package = env.new_string(package)?;
            let target = env.new_string(activity_name)?;
            let category = env.new_string(category)?;
            env.call_method(
                activity,
                "openApp",
                "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)Z",
                &[
                    JValue::Object(&package),
                    JValue::Object(&target),
                    JValue::Object(&category),
                ],
            )?
            .z()
        })
    }
}

fn read_pixels(env: &mut JNIEnv<'_>, item: &JObject<'_>) -> JniResult<Option<Pixels>> {
    if env
        .get_field(item, "pixels", "Landroid/graphics/Bitmap;")?
        .l()?
        .is_null()
    {
        return Ok(None);
    }
    let Some(mut buffer) = Pixels::rgb565(640, 360) else {
        return Ok(None);
    };
    let bytes = buffer.bytes_mut();
    // SAFETY: Artwork.copyPoster writes synchronously, stores no reference,
    // and the local JNI handle is deleted before moving the pixels.
    let direct = unsafe { env.new_direct_byte_buffer(bytes.as_mut_ptr(), bytes.len())? };
    let copied = env
        .call_method(
            item,
            "copyPoster",
            "(Ljava/nio/ByteBuffer;)Z",
            &[JValue::Object(&direct)],
        )?
        .z()?;
    env.delete_local_ref(direct)?;
    Ok(copied.then_some(buffer))
}

fn string_field(env: &mut JNIEnv<'_>, obj: &JObject<'_>, field: &str) -> JniResult<String> {
    let value = env.get_field(obj, field, "Ljava/lang/String;")?.l()?;
    let value = JString::from(value);
    Ok(env.get_string(&value)?.into())
}

fn load_icon(android: &Android, entry: &GlobalRef) -> JniResult<Option<(Pixels, [u8; 3])>> {
    android.call(|env, activity| {
        let pixels = JIntArray::from(
            env.call_method(
                activity,
                "loadIcon",
                "(Lcom/altvos/LauncherActivity$AppEntry;I)[I",
                &[
                    JValue::Object(entry.as_obj()),
                    JValue::Int(ICON_SIZE as i32),
                ],
            )?
            .l()?,
        );
        let count = env.get_array_length(&pixels)? as usize;
        let height = ICON_SIZE * 9 / 8;
        let width = height * 5 / 3;
        let (width, height) = if count == (width * height) as usize {
            (width, height)
        } else if count == (ICON_SIZE * ICON_SIZE) as usize {
            (ICON_SIZE, ICON_SIZE)
        } else {
            return Ok(None);
        };
        let mut argb = vec![0; count];
        env.get_int_array_region(&pixels, 0, &mut argb)?;

        let Some(mut image) = Pixels::rgba(width, height, false) else {
            return Ok(None);
        };
        let mask = include_bytes!(concat!(env!("OUT_DIR"), "/banner.mask"));
        for (index, (out, pixel)) in image.bytes_mut().chunks_exact_mut(4).zip(argb).enumerate() {
            let [alpha, red, green, blue] = pixel.to_be_bytes();
            let alpha = if width > height {
                (alpha as u16 * mask[index] as u16 / 255) as u8
            } else {
                alpha
            };
            out.copy_from_slice(&[red, green, blue, alpha]);
        }
        let mut total = [0u32; 3];
        let mut weights = 0;
        for &[r, g, b, a] in image.bytes().as_chunks::<4>().0.iter().step_by(19) {
            if a <= 128 {
                continue;
            }
            let w = 1 + (r.max(g).max(b) - r.min(g).min(b)) as u32;
            weights += w;
            for (sum, c) in total.iter_mut().zip([r, g, b]) {
                *sum += c as u32 * w;
            }
        }
        let [r, g, b] = total.map(|sum| (sum / weights.max(1)) as u8);
        Ok(Some((image, [r, g, b])))
    })
}

impl App {
    fn tile(&self, slot: usize) -> AppTile {
        AppTile {
            slot: slot as i32,
            title: self.title.as_str().into(),
            icon: self.icon.clone(),
            color: self.color,
            settings: self.package == settings::PACKAGE,
            banner: self.icon.size().width > self.icon.size().height,
        }
    }
}

// Two broad pools of colour from the poster, dark enough for the shelf captions.
fn poster_tint(image: &Pixels, right: bool) -> Color {
    let mut rgb = [0u32; 3];
    let mut count = 0;
    for row in image
        .bytes()
        .as_chunks::<2>()
        .0
        .chunks_exact(640)
        .step_by(12)
    {
        let half = if right { &row[320..] } else { &row[..320] };
        for &[lo, hi] in half.iter().step_by(12) {
            let px = u16::from_le_bytes([lo, hi]);
            let r = (((px >> 11) & 31) as u32 * 255 + 15) / 31;
            let g = (((px >> 5) & 63) as u32 * 255 + 31) / 63;
            let b = ((px & 31) as u32 * 255 + 15) / 31;
            rgb[0] += r;
            rgb[1] += g;
            rgb[2] += b;
            count += 1;
        }
    }
    let [r, g, b] = rgb.map(|v| (13 + v / (count * 4)) as u8);
    Color::from_rgb_u8(r, g, b)
}

fn select_trailer(ui: &Launcher) {
    ui.set_expanded(false);
    ui.set_playing(false);
    ui.set_paused(false);
    let first = ui
        .get_stories()
        .iter()
        .position(|row| !row.video.is_empty());
    ui.set_trailer(first.map_or(-1, |i| i as i32));
}

struct CachedShelf {
    package: String,
    stories: ModelRc<Story>,
    continues: i32,
    fetched: std::time::Instant,
}

fn share_art(row: &mut Story, source: &Story) {
    row.image = source.image.clone();
    row.left = source.left;
    row.right = source.right;
    row.unavailable = source.unavailable;
}

fn set_art(row: &mut Story, pixels: Pixels) {
    row.left = poster_tint(&pixels, false);
    row.right = poster_tint(&pixels, true);
    row.image = pixels.into_image();
}

struct State {
    android: Arc<Android>,
    loader: Loader,
    catalogue: u64,
    settings: settings::Settings,
    shelf_epoch: u64,
    window: Range<usize>,
    focus: Focus,
    apps: Vec<App>,
    hidden: Hidden<App>,
    shelf: String,
    cached_shelf: Option<CachedShelf>,
    shelf_language: String,
    neighbor_id: u64,
    neighbor: String,
    selected: usize,
    visible: bool,
    origin: Option<usize>,
    launched_app: Option<String>,
}

impl State {
    fn refresh(&mut self, ui: &Launcher) {
        self.cancel(ui);
        ui.invoke_close_menus();
        self.visible = true;
        ui.set_active(true);
        self.android.preferences(ui);
        self.android.avatar(ui);
        self.show_page(ui, ui.get_setting_index());
        self.refresh_quick(ui);

        match self.android.apps() {
            Ok((mut apps, hidden)) => {
                let retained = match self.focus {
                    Focus::App(index) => self.apps.get(index).and_then(|selected| {
                        apps.iter().position(|app| app.package == selected.package)
                    }),
                    _ => None,
                };
                self.focus = self.focus.after_refresh(retained, apps.len(), true);
                let row = match self.focus {
                    Focus::App(i) => i / COLUMNS,
                    _ => 0,
                };
                let previous: std::collections::HashMap<_, _> =
                    self.apps.iter().map(|a| (a.package.as_str(), a)).collect();
                let range = resident(row, apps.len());
                for slot in (0..range.start.min(COLUMNS)).chain(range) {
                    let app = &mut apps[slot];
                    if let Some(old) = previous
                        .get(app.package.as_str())
                        .filter(|old| old.revision == app.revision && old.title == app.title)
                    {
                        app.icon = old.icon.clone();
                        app.loaded = old.loaded;
                        app.color = old.color;
                    }
                }
                self.apps = apps;
                self.hidden = hidden;
                self.rebuild(ui);
                let _ = self.save();
            }
            Err(error) => {
                eprintln!("Could not query installed apps: {error}");
                let retained = match self.focus {
                    Focus::App(index) => Some(index),
                    _ => None,
                };
                self.focus = self.focus.after_refresh(retained, self.apps.len(), true);
                ui.set_message(self.android.text("error.apps").into());
            }
        }
        ui.set_clock(self.android.caption("clockText").unwrap_or_default().into());

        // A permission dialog can pause and resume the activity without a Stop.
        self.sync_focus_inner(ui, true);
        self.loader.refresh_panel(ui);
    }

    fn rebuild(&mut self, ui: &Launcher) {
        // Old image jobs refer to the previous model's row IDs.
        self.catalogue += 1;
        self.window = 0..0;
        self.selected = self.selected.min(self.apps.len().saturating_sub(1));
        let row = match self.focus {
            Focus::App(i) => i / COLUMNS,
            _ => 0,
        };
        let keep = resident(row, self.apps.len());
        let tiles: Vec<_> = self
            .apps
            .iter_mut()
            .enumerate()
            .map(|(i, a)| {
                a.id = i;
                if i >= COLUMNS && !keep.contains(&i) {
                    a.icon = Image::default();
                    a.loaded = false;
                }
                a.tile(i)
            })
            .collect();
        invalidate_grid(ui);
        ui.set_applications(ModelRc::new(VecModel::from(tiles)));
        self.prepare_shelf(ui);
        for app in self.hidden.items_mut() {
            app.icon = Image::default();
            app.loaded = false;
        }
        let names: Vec<slint::SharedString> = self
            .hidden
            .items()
            .map(|a| a.title.as_str().into())
            .collect();
        ui.set_hidden_names(ModelRc::new(VecModel::from(names)));
        if self.apps.is_empty() {
            ui.set_brand(Color::from_rgb_u8(68, 102, 120));
        }
    }

    fn prepare_shelf(&mut self, ui: &Launcher) {
        let dock: Vec<_> = self
            .apps
            .iter()
            .take(COLUMNS)
            .filter(|_| ui.get_enable_shelf())
            .map(|a| a.package.as_str())
            .collect();
        if self
            .cached_shelf
            .as_ref()
            .is_some_and(|m| !dock.contains(&m.package.as_str()))
        {
            self.cached_shelf = None;
        }
        let _ = self.android.call(|env, a| {
            let list = env.new_string(dock.join(","))?;
            env.call_method(
                a,
                "prepareShelf",
                "(Ljava/lang/String;)V",
                &[JValue::Object(&list)],
            )?
            .v()
        });
    }

    fn hide(&mut self, ui: &Launcher) {
        let Focus::App(index) = self.focus else {
            return;
        };
        if self.origin.is_some() {
            return;
        }
        let Some(hidden_index) = self.hidden.hide(&mut self.apps, index) else {
            return;
        };
        if self.save().is_err() {
            self.hidden.restore(&mut self.apps, hidden_index);
            ui.set_message(self.android.text("error.hide").into());
            return;
        }
        self.focus = if self.apps.is_empty() {
            Focus::Profile
        } else {
            Focus::App(index.min(self.apps.len() - 1))
        };
        self.rebuild(ui);
        self.sync_focus(ui);
    }

    fn restore(&mut self, ui: &Launcher, index: usize) {
        let Some(slot) = self.hidden.restore(&mut self.apps, index) else {
            return;
        };
        if self.save().is_err() {
            self.hidden.hide(&mut self.apps, slot);
            ui.set_message(self.android.text("error.restore").into());
            return;
        }
        // Keep the same Dock selection while the list is open.
        if slot <= self.selected {
            self.selected = (self.selected + 1).min(COLUMNS - 1);
        }
        self.rebuild(ui);
        ui.set_hidden_index(index.min(self.hidden.items().len().saturating_sub(1)) as i32);
        self.sync_focus(ui);
    }

    fn load_next(&mut self, ui: &Launcher) {
        if self.loader.busy || !self.visible {
            return;
        }
        let entries: Vec<_> = priority(self.window.clone(), self.selected)
            .chain(0..self.window.start.min(COLUMNS))
            .map(|slot| &self.apps[slot])
            .filter(|app| !app.loaded && app.package != settings::PACKAGE)
            .take(3)
            .map(|a| (a.id, a.entry.clone()))
            .collect();
        if !entries.is_empty() {
            self.loader.submit(ui, self.catalogue, Job::Icons(entries));
        }
    }

    fn reset_neighbor(&mut self, ui: &Launcher) {
        self.neighbor_id += 1;
        self.neighbor.clear();
        ui.set_fetching_poster(false);
    }

    fn update_posters(&mut self, ui: &Launcher, settled: bool) {
        if !self.visible || self.shelf.is_empty() {
            return;
        }
        let model = ui.get_stories();
        let card = ui.get_card();
        let mut next = String::new();
        for (i, mut row) in model.iter().enumerate() {
            if crate::window::poster_resident(card, i) {
                if !row.unavailable && row.image.size().width == 0 {
                    // A matching URI can still be pinned for the return to Dock.
                    if let Some(same) = model
                        .iter()
                        .find(|r| r.poster == row.poster && r.image.size().width != 0)
                    {
                        share_art(&mut row, &same);
                        model.set_row_data(i, row);
                    } else if next.is_empty() {
                        next = row.poster.to_string();
                    }
                }
            } else if settled && row.image.size().width != 0 {
                row.image = Image::default();
                model.set_row_data(i, row);
            }
        }
        if next == self.neighbor {
            return;
        }
        self.reset_neighbor(ui);
        let sent = self.android.call(|env, activity| {
            let path = env.new_string(&next)?;
            env.call_method(
                activity,
                "requestNeighbor",
                "(Ljava/lang/String;J)V",
                &[JValue::Object(&path), JValue::Long(self.neighbor_id as i64)],
            )?
            .v()
        });
        if sent.is_ok() {
            self.neighbor = next;
            ui.set_fetching_poster(!self.neighbor.is_empty());
        }
    }

    fn images_ready(&mut self, ui: &Launcher) {
        let Some((epoch, result)) = self.loader.completed() else {
            return;
        };
        if !self.visible {
            return;
        }
        match result {
            Output::Icons(batch) if self.catalogue == epoch => {
                let model = ui.get_applications();
                invalidate_grid(ui);
                for (id, icon) in batch {
                    // Dragging can move an app between submission and completion.
                    let Some(slot) = self
                        .window
                        .clone()
                        .chain(0..self.window.start.min(COLUMNS))
                        .find(|&i| self.apps[i].id == id)
                    else {
                        continue;
                    };
                    let app = &mut self.apps[slot];
                    if app.loaded {
                        continue;
                    }
                    app.loaded = true;
                    if let Some((pixels, [r, g, b])) = icon {
                        app.icon = pixels.into_image();
                        app.color = Color::from_rgb_u8(r, g, b);
                        model.set_row_data(id, app.tile(slot));
                        if app.package == self.shelf {
                            ui.set_brand(app.color);
                        }
                    }
                }
            }
            Output::Cards(Some(cards)) if self.shelf_epoch == epoch => {
                let refreshing = cards.first().is_some_and(|c| c.refreshing);
                let count = cards.iter().take_while(|c| c.continuation).count() as i32;
                let mut stories: Vec<Story> = Vec::with_capacity(cards.len());
                for c in cards {
                    let mut row = Story {
                        title: c.title.into(),
                        section: c.section.into(),
                        link: c.link.into(),
                        video: c.video.into(),
                        detail: c.detail.into(),
                        progress: c.progress,
                        left: ui.get_brand(),
                        right: ui.get_brand(),
                        continuation: c.continuation,
                        poster: c.poster.into(),
                        ..Default::default()
                    };
                    if let Some(pixels) = c.pixels {
                        set_art(&mut row, pixels);
                    } else if let Some(same) = stories.iter().find(|r| r.poster == row.poster) {
                        share_art(&mut row, same);
                    } else {
                        row.unavailable = row.poster.is_empty()
                            || crate::window::poster_resident(-1, stories.len());
                    }
                    stories.push(row);
                }
                let model = ModelRc::new(VecModel::from(stories));
                // Never reorder the row under a moving focus.
                if ui.get_card() < 0 && !ui.get_playing() {
                    ui.set_continues(count);
                    ui.set_stories(model.clone());
                    select_trailer(ui);
                }
                // Other Dock rows remain encoded in Shelf's disk cache.
                self.cached_shelf = (!refreshing).then(|| CachedShelf {
                    package: self.shelf.clone(),
                    stories: model,
                    continues: count,
                    fetched: std::time::Instant::now(),
                });
                ui.set_pending(refreshing);
                self.update_posters(ui, false);
            }
            Output::Neighbor(Neighbor::Ready(pixels)) if self.neighbor_id == epoch => {
                let key = std::mem::take(&mut self.neighbor);
                ui.set_fetching_poster(false);
                let model = ui.get_stories();
                let mut pixels = pixels;
                let mut shared = None;
                for (i, mut row) in model.iter().enumerate() {
                    if row.poster != key.as_str()
                        || !crate::window::poster_resident(ui.get_card(), i)
                    {
                        continue;
                    }
                    if let Some(source) = &shared {
                        share_art(&mut row, source);
                    } else if let Some(buffer) = pixels.take() {
                        set_art(&mut row, buffer);
                        shared = Some(row.clone());
                    } else {
                        row.unavailable = true;
                    }
                    model.set_row_data(i, row);
                }
                self.update_posters(ui, false);
            }
            _ => (),
        }
        self.load_next(ui);
    }

    fn relocate(&mut self, ui: &Launcher, from: usize, to: usize) {
        invalidate_grid(ui);
        crate::grid::relocate(&mut self.apps, from, to);
        let model = ui.get_applications();
        for i in from.min(to)..=from.max(to) {
            let app = &mut self.apps[i];
            if i >= COLUMNS && !self.window.contains(&i) {
                app.loaded = false;
                app.icon = Image::default();
            }
            model.set_row_data(app.id, app.tile(i));
        }
    }

    fn sync_focus(&mut self, ui: &Launcher) {
        self.sync_focus_inner(ui, false);
    }

    fn sync_focus_inner(&mut self, ui: &Launcher, resumed: bool) {
        let row = match self.focus {
            Focus::App(i) => i / COLUMNS,
            _ => 0,
        };
        let next = if self.visible {
            resident(row, self.apps.len())
        } else {
            0..0
        };
        let window_changed = next != self.window;
        if window_changed {
            invalidate_grid(ui);
            let model = ui.get_applications();
            // Keep the six Dock textures through the full scroll animation.
            // Stop still releases every texture, including the pinned row.
            if !self.visible {
                for app in self.apps.iter_mut().take(COLUMNS) {
                    app.icon = Image::default();
                    app.loaded = false;
                    model.set_row_data(app.id, app.tile(app.id));
                }
            }
            for slot in self
                .window
                .clone()
                .filter(|i| *i >= COLUMNS && !next.contains(i))
            {
                let app = &mut self.apps[slot];
                app.icon = Image::default();
                app.loaded = false;
                model.set_row_data(app.id, app.tile(slot));
            }
            self.window = next;
        }
        if let Focus::App(i) = self.focus {
            self.selected = i;
        }
        let app = self.apps.get(self.selected);
        let pkg = app
            .filter(|_| self.visible && row == 0)
            .map(|a| a.package.as_str())
            .unwrap_or("");
        let mut changed = self.shelf != pkg;
        if resumed || self.shelf_language.is_empty() {
            let language = self.android.language_code();
            if self.shelf_language != language {
                self.shelf_language = language;
                self.cached_shelf = None;
                changed = true;
            }
        }
        if changed || (resumed && !pkg.is_empty()) {
            if !pkg.is_empty() {
                ui.set_gear(pkg == settings::PACKAGE);
            }
            if pkg.is_empty() && self.visible {
                ui.set_retained_left(ui.get_tint());
                ui.set_retained_right(ui.get_lower_tint());
            }
            self.shelf_epoch += 1;
            self.shelf = pkg.to_owned();
            let allowed = !pkg.is_empty() && pkg != settings::PACKAGE && ui.get_enable_shelf();
            let cached = self
                .cached_shelf
                .as_ref()
                .filter(|m| allowed && m.package == pkg);
            // The grid hides the shelf. Keep the existing model while its
            // package remains cached so the return need not rasterize it again.
            let keep_hidden = row > 0 && self.visible && self.cached_shelf.is_some();
            if !keep_hidden && (changed || ui.get_card() < 0 || !allowed || cached.is_none()) {
                ui.set_continues(cached.map_or(0, |m| m.continues));
                ui.set_stories(cached.map(|m| m.stories.clone()).unwrap_or_default());
                ui.set_card(-1);
                select_trailer(ui);
            }
            let query =
                allowed && (resumed || cached.is_none_or(|m| m.fetched.elapsed().as_secs() >= 60));
            let permission_needed = self
                .android
                .call(|env, activity| {
                    let name = env.new_string(if query { pkg } else { "" })?;
                    env.call_method(
                        activity,
                        "requestShelf",
                        "(Ljava/lang/String;JZZ)Z",
                        &[
                            JValue::Object(&name),
                            JValue::Long(self.shelf_epoch as i64),
                            JValue::Bool(cached.is_some() as u8),
                            JValue::Bool(resumed as u8),
                        ],
                    )?
                    .z()
                })
                .ok();
            ui.set_offer_listings(permission_needed == Some(true));
            if !allowed && !pkg.is_empty() {
                self.cached_shelf = None;
            }
            ui.set_pending(query && permission_needed == Some(false));
            if !pkg.is_empty() {
                ui.set_brand(if pkg == settings::PACKAGE {
                    Color::from_rgb_u8(185, 194, 187)
                } else {
                    app.unwrap().color
                });
                if changed {
                    ui.invoke_reveal();
                }
            }
        }
        ui.set_hero(app.map_or(0, |a| a.id as i32));
        if row == 0 {
            ui.set_column(self.selected as i32);
        }
        ui.set_profile_focused(self.focus == Focus::Profile);
        ui.set_focused_index(match self.focus {
            Focus::App(index) => index as i32,
            _ => -1,
        });
        if changed || resumed {
            self.reset_neighbor(ui);
            self.update_posters(ui, true);
        }
        if window_changed {
            self.load_next(ui);
        }
    }

    fn save(&self) -> JniResult<()> {
        let order = self.hidden.order(&self.apps, |a| &a.package);
        self.android.call(|env, a| {
            let value = env.new_string(order)?;
            env.call_method(
                a,
                "saveOrder",
                "(Ljava/lang/String;)V",
                &[JValue::Object(&value)],
            )?
            .v()
        })
    }

    fn cancel(&mut self, ui: &Launcher) {
        if let (Some(from), Focus::App(i)) = (self.origin.take(), self.focus) {
            self.relocate(ui, i, from);
            self.focus = Focus::App(from);
        }
        ui.set_moving(false);
    }

    fn finish_close(&mut self, ui: &Launcher) {
        let was_menu = ui.get_closing() && !ui.get_settings_title().is_empty();
        ui.set_closing(false);
        if was_menu || (!ui.get_settings_shown() && !ui.get_settings_title().is_empty()) {
            self.finish_settings_close(ui);
        }
    }

    fn reload_visible_row(&mut self, ui: &Launcher) {
        let row = match self.focus {
            Focus::App(i) => i / COLUMNS,
            _ => 0,
        };
        let start = row * COLUMNS;
        let end = ((row + 1) * COLUMNS).min(self.apps.len());
        let model = ui.get_applications();
        for slot in start..end {
            let app = &mut self.apps[slot];
            if !app.loaded && app.package != settings::PACKAGE {
                if let Ok(Some((pixels, [r, g, b]))) = load_icon(&self.android, &app.entry) {
                    app.icon = pixels.into_image();
                    app.color = Color::from_rgb_u8(r, g, b);
                    app.loaded = true;
                    model.set_row_data(app.id, app.tile(slot));
                    if app.package == self.shelf {
                        ui.set_brand(app.color);
                    }
                }
            }
        }
        self.window = start..end;
    }

    fn begin_app_return(&mut self, ui: &Launcher) {
        let Some(package) = self.launched_app.take() else {
            return;
        };
        if ui.get_starting()
            || ui.get_setup_page() >= 0
            || !ui.get_settings_title().is_empty()
            || ui.get_panel() >= 0
            || ui.get_quick() >= 0
        {
            return;
        }
        let Focus::App(index) = self.focus else {
            return;
        };
        let Some(app) = self.apps.get_mut(index) else {
            return;
        };
        if app.package != package || app.package == settings::PACKAGE {
            return;
        }
        // On ES 2, Stop cleared all tile icons to save background RAM.
        // Reload only the returning tile's icon so Frame 1 shows it immediately.
        if !app.loaded {
            if let Ok(Some((pixels, [r, g, b]))) = load_icon(&self.android, &app.entry) {
                app.icon = pixels.into_image();
                app.color = Color::from_rgb_u8(r, g, b);
                app.loaded = true;
                let model = ui.get_applications();
                model.set_row_data(app.id, app.tile(index));
                if app.package == self.shelf {
                    ui.set_brand(app.color);
                }
            }
        }
        ui.set_launch_face(
            ui.get_masks()
                .row_data(4)
                .and_then(|mask| {
                    i_slint_renderer_skia::composite_banner(&app.icon, &mask, app.color)
                })
                .unwrap_or_default(),
        );
        ui.set_transition_progress(0.85);
        ui.set_preparing_transition(true);
        ui.set_captured(false);
        ui.set_closing(true);
    }

    fn activate(&mut self, ui: &Launcher) {
        if ui.get_closing() {
            self.finish_close(ui);
        }
        if self.origin.is_some() {
            if self.save().is_ok() {
                self.prepare_shelf(ui);
                self.origin = None;
                ui.set_moving(false);
            } else {
                ui.set_message(self.android.text("error.order").into());
            }
            return;
        }
        ui.set_message("".into());
        let chosen = if ui.get_expanded() {
            ui.get_trailer()
        } else {
            ui.get_card()
        };
        if let Some(row) = ui.get_stories().row_data(chosen as usize) {
            if !self
                .android
                .call(|env, a| {
                    let pkg = env.new_string(&self.shelf)?;
                    let link = env.new_string(row.link.as_str())?;
                    env.call_method(
                        a,
                        "openCard",
                        "(Ljava/lang/String;Ljava/lang/String;)Z",
                        &[JValue::Object(&pkg), JValue::Object(&link)],
                    )?
                    .z()
                })
                .unwrap_or(false)
            {
                ui.set_message(self.android.text("error.card").into());
            }
            return;
        }
        match self.focus {
            Focus::App(index) => {
                if let Some(app) = self.apps.get(index) {
                    if app.package == settings::PACKAGE {
                        // Resolve the menu before the transition starts. It shares
                        // the launcher window and needs no Android intent.
                        self.open_settings(ui, true);
                        if ui.get_settings_title().is_empty() {
                            return;
                        }
                    } else {
                        ui.set_launch_face(
                            ui.get_masks()
                                .row_data(4)
                                .and_then(|mask| {
                                    i_slint_renderer_skia::composite_banner(
                                        &app.icon, &mask, app.color,
                                    )
                                })
                                .unwrap_or_default(),
                        );
                    }
                    ui.set_transition_progress(0.0);
                    ui.set_preparing_transition(true);
                    ui.set_captured(false);
                    ui.set_launching(true);
                    return;
                }
                self.refresh(ui);
                ui.set_message(self.android.text("error.launch").into());
            }
            Focus::Profile => {
                self.loader.refresh_panel(ui);
                ui.set_panel(1);
            }
            Focus::None => (),
        }
    }
}

#[unsafe(no_mangle)]
fn android_main(app: AndroidApp) {
    if let Err(error) = run(app) {
        eprintln!("altvOS could not start: {error}");
    }
}

fn run(app: AndroidApp) -> Result<(), Box<dyn std::error::Error>> {
    let android = Arc::new(Android::new(&app)?);
    let state = Rc::new(RefCell::new(State {
        loader: Loader::new(android.clone())?,
        android,
        catalogue: 0,
        settings: settings::Settings::default(),
        shelf_epoch: 0,
        window: 0..0,
        focus: Focus::None,
        apps: Vec::new(),
        hidden: Hidden::new(),
        shelf: String::new(),
        cached_shelf: None,
        shelf_language: String::new(),
        neighbor_id: 0,
        neighbor: String::new(),
        selected: 0,
        visible: false,
        origin: None,
        launched_app: None,
    }));

    let resume = Rc::new(glass::Resume::default());
    let ui_for_resume = Rc::new(RefCell::new(slint::Weak::<Launcher>::default()));
    slint::android::init_with_event_listener(app, {
        let state = state.clone();
        let ui_for_resume = ui_for_resume.clone();
        let resume = resume.clone();
        move |event| {
            if matches!(event, PollEvent::Main(MainEvent::Pause))
                && let Some(ui) = ui_for_resume.borrow().upgrade()
            {
                if !ui.get_submitted() {
                    ui.set_launching(false);
                }
                if ui.get_closing() {
                    state.borrow_mut().finish_close(&ui);
                }
            }
            if matches!(event, PollEvent::Main(MainEvent::TerminateWindow { .. }))
                && let Some(ui) = ui_for_resume.borrow().upgrade()
            {
                resume.detached(&ui, &state.borrow().android);
            }
            if matches!(event, PollEvent::Main(MainEvent::Stop)) {
                if let Some(ui) = ui_for_resume.borrow().upgrade() {
                    let mut state = state.borrow_mut();
                    ui.set_launching(false);
                    ui.set_closing(false);
                    if !ui.get_settings_shown() && !ui.get_settings_title().is_empty() {
                        state.settings.from_tile = false;
                        ui.set_settings_title("".into());
                        ui.set_settings_rows(ModelRc::default());
                        ui.set_prepare_menu(false);
                    }
                    state.cancel(&ui);
                    state.visible = false;
                    // Files in the read-only library mapping remain immediately
                    // addressable. No PNG decode or upload is needed until drawn.
                    for asset in [GEAR, SETTINGS, SOFT_SETTINGS] {
                        discard_asset(asset);
                    }
                    resume.pending.set(false);
                    state.reset_neighbor(&ui);
                    if resume.es3.get() {
                        // Only the currently visible shelf is needed for the first frame.
                        if state
                            .cached_shelf
                            .as_ref()
                            .is_some_and(|m| m.package != state.shelf)
                        {
                            state.cached_shelf = None;
                            ui.set_stories(Default::default());
                            ui.set_continues(0);
                        }
                        state.shelf_epoch += 1;
                        // The Dock and the clipped row below it must be ready on
                        // the first frame. Defer the hidden row to refresh().
                        if matches!(state.focus, Focus::App(i) if i < COLUMNS) {
                            let end = state.window.end.min(2 * COLUMNS);
                            let model = ui.get_applications();
                            for slot in end..state.window.end {
                                let app = &mut state.apps[slot];
                                app.icon = Image::default();
                                app.loaded = false;
                                model.set_row_data(app.id, app.tile(slot));
                            }
                            state.window.end = end;
                        }
                        ui.set_pending(false);
                        ui.set_expanded(false);
                        ui.set_playing(false);
                        ui.set_trailer(-1);
                    } else {
                        state.cached_shelf = None;
                    }
                    ui.set_active(false);
                    ui.invoke_close_menus();
                    state.catalogue += 1;
                    if ui.get_quick() < 0 {
                        ui.set_panel(-1);
                    }
                    if !resume.es3.get() {
                        state.sync_focus(&ui);
                    }
                }
            }
            if matches!(event, PollEvent::Main(MainEvent::GainedFocus)) {
                if let Some(ui) = ui_for_resume.borrow().upgrade() {
                    state.borrow().android.entrance(&ui);
                    state.borrow().refresh_quick(&ui);
                }
            }
            if matches!(event, PollEvent::Main(MainEvent::Resume { .. })) {
                if let Some(ui) = ui_for_resume.borrow().upgrade() {
                    ui.set_message("".into());
                    ui.set_launching(false);
                    state.borrow_mut().finish_close(&ui);
                    if !state.borrow().visible
                        && !state.borrow().apps.is_empty()
                    {
                        // Reuse CPU-side images (ES 3) or reload only the visible row (ES 2)
                        // while Android recreates the window. Defer relocalize + PackageManager
                        // until after Frame 1 / close animation completes.
                        {
                            let mut s = state.borrow_mut();
                            s.visible = true;
                            ui.set_active(true);
                            if !resume.es3.get() {
                                s.reload_visible_row(&ui);
                            }
                        }
                        resume.pending.set(true);
                        ui.window().request_redraw();
                    } else {
                        state.borrow_mut().relocalize(&ui);
                        state.borrow_mut().refresh(&ui);
                    }
                    state.borrow().android.entrance(&ui);
                    state.borrow_mut().begin_app_return(&ui);
                }
            }
        }
    })?;

    let ui = Launcher::new()?;
    state.borrow().android.preferences(&ui);
    state.borrow().android.apply_copy(&ui);
    state.borrow_mut().setup(&ui, -1);
    ui.on_setup_action({
        let state = state.clone();
        let ui = ui.as_weak();
        move |command| {
            if let Some(ui) = ui.upgrade() {
                state.borrow_mut().setup(&ui, command);
            }
        }
    });
    ui.on_setup_preview({
        let state = state.clone();
        let ui = ui.as_weak();
        move |index| {
            if let Some(ui) = ui.upgrade() {
                let state = state.borrow();
                state.android.preview_language(index);
                state.android.apply_copy(&ui);
                ui.set_setup_title(state.android.text("language.title").into());
                ui.set_setup_body(state.android.text("language.body").into());
                ui.set_setup_button(state.android.text("language.continue").into());
                ui.set_setup_languages(ModelRc::new(VecModel::from(
                    state.android.language_choices(),
                )));
            }
        }
    });
    use i_slint_renderer_skia::{static_art, static_mask};
    ui.on_compose_background(|a, b, c| i_slint_renderer_skia::brush_stack([a, b, c]));
    ui.set_gear_art(static_art(GEAR, 480, 480));
    ui.set_settings_art(static_art(SETTINGS, 320, 192));
    ui.set_soft_settings(static_art(SOFT_SETTINGS, 400, 240));
    ui.set_masks(ModelRc::new(VecModel::from(vec![
        static_mask(
            include_bytes!(concat!(env!("OUT_DIR"), "/power.a8")),
            332,
            332,
        ),
        static_mask(
            include_bytes!(concat!(env!("OUT_DIR"), "/power-edge.a8")),
            332,
            332,
        ),
        static_mask(
            include_bytes!(concat!(env!("OUT_DIR"), "/action.a8")),
            332,
            154,
        ),
        static_mask(
            include_bytes!(concat!(env!("OUT_DIR"), "/action-edge.a8")),
            332,
            154,
        ),
        static_mask(
            include_bytes!(concat!(env!("OUT_DIR"), "/tile.a8")),
            320,
            192,
        ),
        static_mask(
            include_bytes!(concat!(env!("OUT_DIR"), "/shine.a8")),
            320,
            192,
        ),
        static_mask(
            include_bytes!(concat!(env!("OUT_DIR"), "/shadow.a8")),
            210,
            150,
        ),
        static_mask(
            include_bytes!(concat!(env!("OUT_DIR"), "/dock-shadow.a8")),
            430,
            80,
        ),
    ])));
    glass::install(
        &ui,
        state.borrow().android.clone(),
        resume,
        Rc::downgrade(&state),
    );
    ui.on_frame({
        let weak = ui.as_weak();
        move || {
            if let Some(ui) = weak.upgrade() {
                ui.window().request_redraw();
            }
        }
    });
    ui.set_columns(COLUMNS as i32);
    *ui_for_resume.borrow_mut() = ui.as_weak();

    ui.on_setting({
        let weak = ui.as_weak();
        let state = state.clone();
        move |i, dir| {
            if let Some(ui) = weak.upgrade() {
                state.borrow_mut().setting(&ui, i, dir);
            }
        }
    });
    ui.on_cursor_click({
        let state = state.clone();
        move || {
            let android = state.borrow().android.clone();
            let _ = android.call(|env, a| {
                env.call_method(a, "playCursorClick", "()V", &[])?;
                Ok(())
            });
        }
    });
    ui.on_move_setting({
        let weak = ui.as_weak();
        let state = state.clone();
        move |delta| {
            if let Some(ui) = weak.upgrade() {
                state.borrow().move_setting(&ui, delta);
            }
        }
    });
    ui.on_settings_closed({
        let weak = ui.as_weak();
        let state = state.clone();
        move || {
            if let Some(ui) = weak.upgrade() {
                state.borrow_mut().finish_settings_close(&ui);
            }
        }
    });
    ui.on_move_focus({
        let state = state.clone();
        let ui = ui.as_weak();
        move |dx, dy| {
            if let Some(ui) = ui.upgrade() {
                let mut state = state.borrow_mut();
                ui.set_message("".into());
                if ui.get_panel() >= 0 {
                    ui.set_panel(crate::grid::panel_move(ui.get_panel(), dx, dy));
                    return;
                }
                if dy < 0
                    && ui.get_offer_listings()
                    && matches!(state.focus, Focus::App(_))
                    && state.origin.is_none()
                {
                    ui.set_offer_listings(false);
                    let _ = state.android.call(|env, activity| {
                        env.call_method(activity, "enableShelf", "()V", &[])?.v()
                    });
                    return;
                }
                let start = state.focus;
                let next = start.move_by(dx, dy, COLUMNS, state.apps.len(), state.origin.is_none());
                if start == next {
                    return;
                }
                state.focus = match (start, next) {
                    (Focus::Profile, Focus::App(_)) => {
                        Focus::App(state.selected.min(state.apps.len() - 1))
                    }
                    (Focus::App(from), Focus::App(to)) if state.origin.is_some() => {
                        state.relocate(&ui, from, to);
                        next
                    }
                    _ => next,
                };
                state.sync_focus(&ui);
            }
        }
    });
    ui.on_hide_app({
        let weak = ui.as_weak();
        let state = state.clone();
        move || {
            if let Some(ui) = weak.upgrade() {
                ui.set_message("".into());
                state.borrow_mut().hide(&ui);
            }
        }
    });
    ui.on_restore_app({
        let weak = ui.as_weak();
        let state = state.clone();
        move |i| {
            if let Some(ui) = weak.upgrade() {
                ui.set_message("".into());
                state.borrow_mut().restore(&ui, i as usize);
            }
        }
    });
    ui.on_edit({
        let weak = ui.as_weak();
        let state = state.clone();
        move |begin| {
            if let Some(ui) = weak.upgrade() {
                let mut s = state.borrow_mut();
                if begin {
                    if let Focus::App(i) = s.focus {
                        s.origin = Some(i);
                        ui.set_moving(true);
                    }
                } else {
                    s.cancel(&ui);
                    s.sync_focus(&ui);
                }
            }
        }
    });
    ui.on_images_ready({
        let weak = ui.as_weak();
        let state = state.clone();
        move || {
            if let Some(ui) = weak.upgrade() {
                state.borrow_mut().images_ready(&ui);
            }
        }
    });
    ui.on_update_posters({
        let weak = ui.as_weak();
        let state = state.clone();
        move |settled| {
            if let Some(ui) = weak.upgrade() {
                state.borrow_mut().update_posters(&ui, settled);
            }
        }
    });
    ui.on_fetch({
        let state = state.clone();
        let weak = ui.as_weak();
        move || {
            if let Some(ui) = weak.upgrade() {
                let mut s = state.borrow_mut();
                if !s.visible || s.loader.busy {
                    return;
                }
                if ui.get_fetching_poster() {
                    let id = s.neighbor_id;
                    s.loader.submit(&ui, id, Job::Neighbor);
                } else if ui.get_pending() {
                    let epoch = s.shelf_epoch;
                    s.loader.submit(&ui, epoch, Job::Cards);
                }
            }
        }
    });
    ui.on_dismiss({
        let weak = ui.as_weak();
        move || {
            if let Some(ui) = weak.upgrade() {
                ui.set_message("".into());
            }
        }
    });
    ui.on_quick_apply({
        let weak = ui.as_weak();
        let state = state.clone();
        move |dir| {
            if let Some(ui) = weak.upgrade() {
                let s = state.borrow();
                if let Some(row) = ui.get_quick_rows().row_data(ui.get_quick_index() as usize) {
                    ui.set_message("".into());
                    if !row.action.is_empty() {
                        let ok = s
                            .android
                            .call(|env, a| {
                                let action = env.new_string(row.action.as_str())?;
                                env.call_method(
                                    a,
                                    "settingsApply",
                                    "(Ljava/lang/String;I)Z",
                                    &[JValue::Object(&action), JValue::Int(dir)],
                                )?
                                .z()
                            })
                            .unwrap_or(false);
                        if !ok {
                            ui.set_message(s.android.text("error.unavailable").into());
                        }
                        if row.action == "toggle:photo" {
                            s.android.avatar(&ui);
                        }
                        s.refresh_quick(&ui);
                    }
                }
            }
        }
    });
    ui.on_control({
        let weak = ui.as_weak();
        let state = state.clone();
        move |i| {
            if let Some(ui) = weak.upgrade() {
                let mut s = state.borrow_mut();
                ui.set_message("".into());
                if i == 12 {
                    ui.set_panel(12);
                    ui.set_hidden_index(0);
                } else if i == 0 {
                    ui.set_panel(-1);
                    if !s.apps.is_empty() {
                        s.focus = Focus::App(s.selected.min(s.apps.len() - 1));
                    }
                    s.sync_focus(&ui);
                } else if i == 1 {
                    s.open_settings(&ui, false);
                } else if i == 11 {
                    ui.set_panel(-1);
                    let _ = s.android.call(|env, a| {
                        let action = env.new_string("muse-open")?;
                        env.call_method(a, "featureAction", "(Ljava/lang/String;)V",
                            &[JValue::Object(&action)])?.v()
                    });
                } else if (2..=10).contains(&i) {
                    ui.set_panel(i);
                    if i == 4 {
                        let _ = s
                            .android
                            .call(|env, a| env.call_method(a, "enterWifi", "()V", &[])?.v());
                    }
                    ui.set_quick_index(0);
                    s.refresh_quick_for(&ui, i);
                    ui.set_quick(i);
                }
            }
        }
    });
    ui.on_launch_failed({
        let state = state.clone();
        let weak = ui.as_weak();
        move || {
            let Some(ui) = weak.upgrade() else { return };
            let mut state = state.borrow_mut();
            state.launched_app = None;
            ui.set_launching(false);
            state.refresh(&ui);
            ui.set_message(state.android.text("error.launch").into());
        }
    });
    ui.on_launch_started({
        let state = state.clone();
        let weak = ui.as_weak();
        move || {
            let Some(ui) = weak.upgrade() else { return };
            let mut state = state.borrow_mut();
            if let Focus::App(index) = state.focus
                && let Some(app) = state.apps.get(index)
            {
                let android = state.android.clone();
                let package = app.package.clone();
                let activity = app.activity.clone();
                let category = app.category.clone();
                state.launched_app = Some(package.clone());
                let weak = ui.as_weak();
                // Dispatch startActivity off the UI thread so Binder IPC does not
                // stall the opening zoom animation.
                if std::thread::Builder::new()
                    .name("altvos-launch".into())
                    .spawn(move || {
                        let ok = match android.launch(&package, &activity, &category) {
                            Ok(ok) => ok,
                            Err(error) => {
                                eprintln!("Could not launch {package}: {error}");
                                false
                            }
                        };
                        if !ok {
                            let _ = weak.upgrade_in_event_loop(|ui| ui.invoke_launch_failed());
                        }
                    })
                    .is_ok()
                {
                    return;
                }
                state.launched_app = None;
            }
            ui.set_launching(false);
            state.refresh(&ui);
            ui.set_message(state.android.text("error.launch").into());
        }
    });
    ui.on_activate({
        let state = state.clone();
        let ui = ui.as_weak();
        move || {
            if let Some(ui) = ui.upgrade() {
                if ui.get_panel() >= 0 {
                    ui.invoke_control(ui.get_panel());
                } else {
                    state.borrow_mut().activate(&ui);
                }
            }
        }
    });
    ui.on_open_app({
        let state = state.clone();
        let ui = ui.as_weak();
        move |index| {
            if let Some(ui) = ui.upgrade() {
                let mut state = state.borrow_mut();
                if state.origin.is_some() {
                    return;
                }
                state.focus = Focus::App(index as usize);
                state.sync_focus(&ui);
                state.activate(&ui);
            }
        }
    });
    ui.on_tick({
        let weak = ui.as_weak();
        let state = state.clone();
        move || {
            if let Some(ui) = weak.upgrade() {
                let mut s = state.borrow_mut();
                let wall = s
                    .android
                    .call(|env, a| env.call_method(a, "wallpaperChanged", "()I", &[])?.i())
                    .unwrap_or(0);
                if wall == 2 {
                    s.android.preferences(&ui);
                    s.show_page(&ui, ui.get_setting_index());
                    s.sync_focus_inner(&ui, true);
                } else if wall == 1 {
                    ui.set_check_wall(true);
                    ui.window().request_redraw();
                }
                if s.android
                    .call(|env, a| env.call_method(a, "photoChanged", "()Z", &[])?.z())
                    .unwrap_or(false)
                {
                    s.android.avatar(&ui);
                    if ui.get_section() == "accounts" {
                        s.show_page(&ui, ui.get_setting_index());
                    }
                }
                if ui.get_quick() >= 0 {
                    s.refresh_quick(&ui);
                }
                if !ui.get_playing()
                    && !ui.get_pending()
                    && ui.get_card() < 0
                    && ui.get_panel() < 0
                    && ui.get_settings_title().is_empty()
                    && s.cached_shelf.as_ref().is_some_and(|m| {
                        m.package == s.shelf && m.fetched.elapsed().as_secs() >= 60
                    })
                {
                    s.sync_focus_inner(&ui, true);
                }
                drop(s);
                if let Ok(time) = state.borrow().android.caption("clockText") {
                    if ui.get_clock() != time.as_str() {
                        ui.set_clock(time.into());
                        state.borrow().android.sync_theme(&ui);
                        ui.set_today(
                            state
                                .borrow()
                                .android
                                .caption("dateText")
                                .unwrap_or_default()
                                .into(),
                        );
                    }
                }
            }
        }
    });
    ui.on_open_profile({
        let ui = ui.as_weak();
        let state = state.clone();
        move || {
            if let Some(ui) = ui.upgrade() {
                let mut state = state.borrow_mut();
                if state.origin.is_some() {
                    return;
                }
                state.focus = Focus::Profile;
                state.sync_focus(&ui);
                state.activate(&ui);
            }
        }
    });

    ui.on_feature_action({
        let state = state.clone();
        move |action| {
            let s = state.borrow();
            let _ = s.android.call(|env, a| {
                let action = env.new_string(action.as_str())?;
                env.call_method(a, "featureAction", "(Ljava/lang/String;)V",
                    &[JValue::Object(&action)])?.v()
            });
        }
    });
    ui.on_feature_tick({
        let weak = ui.as_weak();
        let state = state.clone();
        move || {
            let Some(ui) = weak.upgrade() else { return };
            let s = state.borrow();
            let state_text = s
                .android
                .call(|env, a| {
                    let value = JString::from(
                        env.call_method(a, "featureState", "()Ljava/lang/String;", &[])?
                            .l()?,
                    );
                    Ok(env.get_string(&value)?.to_string_lossy().into_owned())
                })
                .unwrap_or_default();
            let f: Vec<&str> = state_text.split('\t').collect();
            if f.len() >= 10 {
                ui.set_muse_open(f[0] == "1");
                ui.set_muse_user(f[1].into());
                ui.set_muse_reply(f[2].into());
                ui.set_muse_listening(f[3] == "1");
                let media = f[4] == "1";
                if media && !ui.get_media_has() {
                    // Fetch artwork once when a session appears.
                    if let Ok(pixels) = s.android.call(|env, a| {
                        let array = JIntArray::from(
                            env.call_method(a, "mediaArt", "()[I", &[])?.l()?,
                        );
                        if array.is_null() || env.get_array_length(&array)? != 96 * 96 {
                            return Ok(Image::default());
                        }
                        let mut data = vec![0; 96 * 96];
                        env.get_int_array_region(&array, 0, &mut data)?;
                        let mut buffer = SharedPixelBuffer::<Rgba8Pixel>::new(96, 96);
                        for (out, pixel) in buffer.make_mut_slice().iter_mut().zip(data) {
                            let [a, r, g, b] = pixel.to_be_bytes();
                            *out = Rgba8Pixel::new(r, g, b, a);
                        }
                        Ok(Image::from_rgba8(buffer))
                    }) {
                        ui.set_media_art(pixels);
                    }
                }
                if !media {
                    ui.set_media_art(Image::default());
                }
                ui.set_media_has(media);
                ui.set_media_title(f[5].into());
                ui.set_media_artist(f[6].into());
                ui.set_media_playing(f[7] == "1");
                ui.set_saver_on(f[8] == "1");
                ui.set_speaker_status(f[9].into());
                if f.len() >= 14 {
                    ui.set_mic_open(f[10] == "1");
                    ui.set_mic_level(f[11].parse::<f32>().unwrap_or(0.0) / 1000.0);
                    ui.set_mic_peak(f[12].parse::<f32>().unwrap_or(0.0) / 1000.0);
                    ui.set_mic_status(f[13].into());
                }
                if f.len() >= 16 {
                    ui.set_muse_phase(f[14].into());
                    ui.set_muse_level(f[15].parse::<f32>().unwrap_or(0.0) / 1000.0);
                }
            }
            // Recent row size for the section label.
            let recent = s
                .android
                .call(|env, a| {
                    let value = JString::from(
                        env.call_method(a, "recentApps", "()Ljava/lang/String;", &[])?
                            .l()?,
                    );
                    Ok(env.get_string(&value)?.to_string_lossy().into_owned())
                })
                .unwrap_or_default();
            ui.set_recent_count(recent.lines().filter(|l| !l.is_empty()).count() as i32);
        }
    });

    ui.run()?;
    Ok(())
}
