use std::collections::HashMap;
use std::{cell::RefCell, ops::Range, rc::Rc, sync::Arc};

use jni::{
    JNIEnv, JavaVM,
    errors::Result as JniResult,
    objects::{GlobalRef, JIntArray, JObject, JObjectArray, JString, JValue},
};
use slint::android::android_activity::{AndroidApp, MainEvent, PollEvent};
use slint::{Color, ComponentHandle, Image, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer, VecModel};

use crate::folders::{BACKDROP_H, BACKDROP_W, Entry, Folder, Layout, render_folder_backdrop};
use crate::grid::{EditMode, Focus};

slint::include_modules!();

mod fonts;
mod glass;
mod settings;
mod setup;
mod switcher;

mod loader;
use crate::window::{COLUMNS, priority, resident};
use loader::{Job, Loader, Neighbor, Output, Pixels, Poster};
const ICON_SIZE: u32 = 144;
const FOLDER_COLUMNS: usize = 3;
const FOLDER_PREVIEW: usize = 9;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum EntryKey {
    App(usize),
    Folder(u64),
}

fn entry_key(entry: &Entry<App>) -> EntryKey {
    match entry {
        Entry::App(app) => EntryKey::App(app.id),
        Entry::Folder(folder) => EntryKey::Folder(folder.id),
    }
}

#[derive(Clone, Copy)]
enum MenuTarget {
    HomeApp(usize),
    HomeFolder(u64),
    FolderApp { folder_id: u64, app_index: usize },
}

#[derive(Clone, Copy)]
enum MenuAction {
    EditHome(bool),
    OpenMoveTo,
    Hide,
    RenameFolder(u64),
    UngroupFolder(u64),
    MoveToHome,
    MoveToNewFolder,
    MoveToFolder(u64),
    Uninstall,
}

struct MenuState {
    target: MenuTarget,
    in_move_to: bool,
    actions: Vec<MenuAction>,
}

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

pub(super) struct RawApp {
    pub package: String,
    pub activity: String,
    pub category: String,
    pub title: String,
    pub revision: i64,
    pub entry: GlobalRef,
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

fn layout_from_raw(raw: Vec<RawApp>, order: &str) -> Layout<App> {
    let mut apps: Vec<App> = raw
        .into_iter()
        .map(|r| App {
            package: r.package,
            activity: r.activity,
            category: r.category,
            title: r.title,
            icon: Image::default(),
            loaded: false,
            id: 0,
            entry: r.entry,
            revision: r.revision,
            color: Color::from_rgb_u8(40, 54, 76),
        })
        .collect();
    apps.sort_by_cached_key(|app| (app.title.to_lowercase(), app.package.clone()));
    Layout::split(apps, order, COLUMNS, Some(settings::PACKAGE), |a| &a.package)
}

fn apply_recent_order(layout: &mut Layout<App>, recent: &str) {
    let dock = COLUMNS.min(layout.entries.len());
    let mut recents: Vec<Entry<App>> = Vec::new();
    for pkg in recent.lines().take(6) {
        if let Some(i) = layout.entries[dock..]
            .iter()
            .position(|e| e.as_app().is_some_and(|a| a.package == pkg))
        {
            recents.push(layout.entries.remove(dock + i));
        }
    }
    let at = dock.min(layout.entries.len());
    for (offset, entry) in recents.into_iter().enumerate() {
        layout.entries.insert(at + offset, entry);
    }
}

fn app_matches(a: &App, b: &App) -> bool {
    a.package == b.package
        && a.activity == b.activity
        && a.category == b.category
        && a.title == b.title
        && a.revision == b.revision
}

fn layout_matches(a: &Layout<App>, b: &Layout<App>) -> bool {
    a.entries.len() == b.entries.len()
        && a.entries.iter().zip(&b.entries).all(|(x, y)| match (x, y) {
            (Entry::App(ax), Entry::App(by)) => app_matches(ax, by),
            (Entry::Folder(fx), Entry::Folder(fy)) => {
                fx.id == fy.id
                    && fx.name == fy.name
                    && fx.apps.len() == fy.apps.len()
                    && fx
                        .apps
                        .iter()
                        .zip(&fy.apps)
                        .all(|(ax, by)| app_matches(ax, by))
            }
            _ => false,
        })
        && a.hidden_items().count() == b.hidden_items().count()
        && a.hidden_items()
            .zip(b.hidden_items())
            .all(|(ax, by)| app_matches(ax, by))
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

    pub(super) fn raw_apps(&self) -> JniResult<(Vec<RawApp>, String)> {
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
                let app = env.with_local_frame(12, |env| -> JniResult<RawApp> {
                    let entry = env.get_object_array_element(&entries, index)?;
                    Ok(RawApp {
                        package: string_field(env, &entry, "packageName")?,
                        activity: string_field(env, &entry, "activityName")?,
                        category: string_field(env, &entry, "category")?,
                        title: string_field(env, &entry, "title")?,
                        revision: env.get_field(&entry, "revision", "J")?.j()?,
                        entry: env.new_global_ref(entry)?,
                    })
                })?;
                apps.push(app);
            }
            let order = JString::from(
                env.call_method(activity, "order", "()Ljava/lang/String;", &[])?
                    .l()?,
            );
            let order: String = env.get_string(&order)?.into();
            Ok((apps, order))
        })
    }

    pub(super) fn recent_apps(&self) -> String {
        self.call(|env, activity| {
            let value = JString::from(
                env.call_method(activity, "recentApps", "()Ljava/lang/String;", &[])?.l()?,
            );
            Ok(env.get_string(&value)?.to_string_lossy().into_owned())
        }).unwrap_or_default()
    }

    fn apps(&self) -> JniResult<Layout<App>> {
        let (raw, order) = self.raw_apps()?;
        let mut layout = layout_from_raw(raw, &order);
        apply_recent_order(&mut layout, &self.recent_apps());
        Ok(layout)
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

    pub(super) fn brand_backdrop_packages(&self) -> std::collections::HashSet<String> {
        self.call(|env, activity| {
            let array = JObjectArray::from(
                env.call_method(
                    activity,
                    "brandBackdropPackages",
                    "()[Ljava/lang/String;",
                    &[],
                )?
                .l()?,
            );
            let len = env.get_array_length(&array)?;
            let mut out = std::collections::HashSet::with_capacity(len as usize);
            for i in 0..len {
                let value = JString::from(env.get_object_array_element(&array, i)?);
                out.insert(String::from(env.get_string(&value)?));
            }
            Ok(out)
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

    pub(super) fn can_uninstall(&self, package: &str) -> bool {
        self.call(|env, a| {
            let pkg = env.new_string(package)?;
            env.call_method(a, "canUninstall", "(Ljava/lang/String;)Z",
                &[JValue::Object(&pkg)])?.z()
        }).unwrap_or(false)
    }

    pub(super) fn uninstall_app(&self, package: &str) {
        let _ = self.call(|env, a| {
            let pkg = env.new_string(package)?;
            env.call_method(a, "uninstallApp", "(Ljava/lang/String;)Z",
                &[JValue::Object(&pkg)])?.z()
        });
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
        ui.set_copy_menu_move(self.text("menu.move").into());
        ui.set_copy_hidden(self.text("menu.hidden").into());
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
        ui.set_copy_switcher_hint(self.text("switcher.hint").into());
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
            let Some(mut buffer) = Pixels::rgba(96, 96, false) else {
                return Ok(Image::default());
            };
            for (out, pixel) in buffer.bytes_mut().chunks_exact_mut(4).zip(data) {
                let [a, r, g, b] = pixel.to_be_bytes();
                out.copy_from_slice(&[r, g, b, a]);
            }
            Ok(buffer.into_image())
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

    fn return_reveal_state(&self) -> i32 {
        self.call(|env, a| env.call_method(a, "returnRevealState", "()I", &[])?.i())
            .unwrap_or(0)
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
        let shine = include_bytes!(concat!(env!("OUT_DIR"), "/banner-shine.a8"));
        let is_banner = width > height;
        let mut total = [0u32; 3];
        let mut weights = 0u32;
        for (index, &pixel) in argb.iter().enumerate().step_by(19) {
            let [alpha, r, g, b] = pixel.to_be_bytes();
            let eff_a = if is_banner {
                (alpha as u16 * mask[index] as u16 / 255) as u8
            } else {
                alpha
            };
            if eff_a <= 128 {
                continue;
            }
            let w = 1 + (r.max(g).max(b) - r.min(g).min(b)) as u32;
            weights += w;
            for (sum, c) in total.iter_mut().zip([r, g, b]) {
                *sum += c as u32 * w;
            }
        }
        let [cr, cg, cb] = total.map(|sum| (sum / weights.max(1)) as u8);
        for (index, (out, pixel)) in image.bytes_mut().chunks_exact_mut(4).zip(argb).enumerate() {
            let [alpha, mut red, mut green, mut blue] = pixel.to_be_bytes();
            if is_banner {
                let a = alpha as u16;
                if a < 255 {
                    let inv = 255 - a;
                    red = ((red as u16 * a + cr as u16 * inv + 127) / 255) as u8;
                    green = ((green as u16 * a + cg as u16 * inv + 127) / 255) as u8;
                    blue = ((blue as u16 * a + cb as u16 * inv + 127) / 255) as u8;
                }
                let m = mask[index];
                if m > 0 {
                    let sh = shine[index] as f32 * (0.54 / 255.0);
                    if sh > 0.0 {
                        red = (red as f32 + (255.0 - red as f32) * sh).round().min(255.0) as u8;
                        green = (green as f32 + (255.0 - green as f32) * sh)
                            .round()
                            .min(255.0) as u8;
                        blue = (blue as f32 + (255.0 - blue as f32) * sh)
                            .round()
                            .min(255.0) as u8;
                    }
                }
                out.copy_from_slice(&[red, green, blue, m]);
            } else {
                out.copy_from_slice(&[red, green, blue, alpha]);
            }
        }
        Ok(Some((image, [cr, cg, cb])))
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
            folder: false,
            ..Default::default()
        }
    }
}

fn folder_tile(folder: &Folder<App>, slot: usize) -> AppTile {
    let minis: Vec<MiniTile> = folder
        .apps
        .iter()
        .take(FOLDER_PREVIEW)
        .map(|app| MiniTile {
            icon: app.icon.clone(),
            color: app.color,
            banner: app.icon.size().width > app.icon.size().height,
            settings: app.package == settings::PACKAGE,
        })
        .collect();
    AppTile {
        slot: slot as i32,
        title: folder.name.as_str().into(),
        folder: true,
        color: Color::from_rgb_u8(180, 186, 198),
        minis: ModelRc::new(VecModel::from(minis)),
        ..Default::default()
    }
}

fn entry_tile(entry: &Entry<App>, slot: usize) -> AppTile {
    match entry {
        Entry::App(app) => app.tile(slot),
        Entry::Folder(folder) => folder_tile(folder, slot),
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
    layout: Layout<App>,
    entry_rows: HashMap<EntryKey, usize>,
    open_folder: Option<u64>,
    closing_folder: Option<u64>,
    folder_focus: usize,
    folder_title_focused: bool,
    folder_rows: HashMap<usize, usize>,
    folder_edit_mode: EditMode,
    menu: Option<MenuState>,
    shelf: String,
    shelf_active: bool,
    pending_shelf_query: bool,
    cached_shelf: Option<CachedShelf>,
    shelf_language: String,
    neighbor_id: u64,
    neighbor: String,
    selected: usize,
    visible: bool,
    edit_mode: EditMode,
    order_dirty: bool,
    launched_app: Option<String>,
    return_hold: Option<ReturnHold>,
    last_nav: Option<std::time::Instant>,
    brand_packages: std::collections::HashSet<String>,
    switcher: switcher::SwitcherController,
}

struct ReturnHold {
    package: String,
    started: std::time::Instant,
    focused_at: Option<std::time::Instant>,
    revealed: bool,
}

impl State {
    pub(super) fn focused_app(&self) -> Option<&App> {
        if let Some(fid) = self.open_folder {
            return self
                .layout
                .folder_by_id(fid)
                .and_then(|f| f.apps.get(self.folder_focus));
        }
        let Focus::App(index) = self.focus else {
            return None;
        };
        self.layout.entries.get(index).and_then(Entry::as_app)
    }

    fn focused_app_mut(&mut self) -> Option<&mut App> {
        if let Some(fid) = self.open_folder {
            let idx = self.folder_focus;
            return self
                .layout
                .folder_by_id_mut(fid)
                .and_then(|f| f.apps.get_mut(idx));
        }
        let Focus::App(index) = self.focus else {
            return None;
        };
        self.layout.entries.get_mut(index).and_then(Entry::as_app_mut)
    }

    fn sync_entry_row(&self, ui: &Launcher, slot: usize) {
        if let Some(entry) = self.layout.entries.get(slot)
            && let Some(&row) = self.entry_rows.get(&entry_key(entry))
        {
            ui.get_applications()
                .set_row_data(row, entry_tile(entry, slot));
        }
    }

    pub(super) fn refresh_settings_title(&mut self, ui: &Launcher) {
        let title = self.android.text("settings");
        let mut updated_slot = None;
        for (slot, entry) in self.layout.entries.iter_mut().enumerate() {
            match entry {
                Entry::App(app) if app.package == settings::PACKAGE => {
                    if app.title != title {
                        app.title = title.clone();
                        updated_slot = Some(slot);
                    }
                    break;
                }
                Entry::Folder(folder) => {
                    if let Some((idx, app)) = folder
                        .apps
                        .iter_mut()
                        .enumerate()
                        .find(|(_, a)| a.package == settings::PACKAGE)
                    {
                        if app.title != title {
                            app.title = title.clone();
                            if self.open_folder == Some(folder.id)
                                && let Some(&frow) = self.folder_rows.get(&app.id)
                            {
                                ui.get_folder_applications()
                                    .set_row_data(frow, app.tile(idx));
                            }
                        }
                        break;
                    }
                }
                _ => {}
            }
        }
        if let Some(slot) = updated_slot {
            self.sync_entry_row(ui, slot);
        }
        for app in self.layout.hidden_items_mut() {
            if app.package == settings::PACKAGE {
                app.title = title;
                break;
            }
        }
    }

    fn clear_entry_icons(entry: &mut Entry<App>, keep_folder_preview: bool) {
        match entry {
            Entry::App(app) => {
                app.icon = Image::default();
                app.loaded = false;
            }
            Entry::Folder(folder) => {
                let skip = if keep_folder_preview {
                    FOLDER_PREVIEW
                } else {
                    0
                };
                for app in folder.apps.iter_mut().skip(skip) {
                    app.icon = Image::default();
                    app.loaded = false;
                }
            }
        }
    }

    fn apply_layout(&mut self, ui: &Launcher, mut layout: Layout<App>) {
        let retained = match self.focus {
            Focus::App(index) => self.layout.entries.get(index).and_then(|selected| {
                match selected {
                    Entry::App(a) => layout
                        .entries
                        .iter()
                        .position(|e| e.as_app().is_some_and(|x| x.package == a.package)),
                    Entry::Folder(f) => layout.folder_index(f.id),
                }
            }),
            _ => None,
        };
        self.focus = self.focus.after_refresh(retained, layout.entries.len(), true);
        let row = match self.focus {
            Focus::App(i) => i / COLUMNS,
            _ => 0,
        };
        let mut previous: HashMap<String, (Image, bool, Color, i64, String)> = HashMap::new();
        for entry in &self.layout.entries {
            match entry {
                Entry::App(a) => {
                    previous.insert(
                        a.package.clone(),
                        (a.icon.clone(), a.loaded, a.color, a.revision, a.title.clone()),
                    );
                }
                Entry::Folder(f) => {
                    for a in &f.apps {
                        previous.insert(
                            a.package.clone(),
                            (a.icon.clone(), a.loaded, a.color, a.revision, a.title.clone()),
                        );
                    }
                }
            }
        }
        let reuse = |app: &mut App| {
            if let Some((icon, loaded, color, rev, title)) = previous.get(&app.package)
                && *rev == app.revision
                && *title == app.title
            {
                app.icon = icon.clone();
                app.loaded = *loaded;
                app.color = *color;
            }
        };
        let range = resident(row, layout.entries.len());
        for slot in (0..range.start.min(COLUMNS)).chain(range) {
            match &mut layout.entries[slot] {
                Entry::App(app) => reuse(app),
                Entry::Folder(folder) => {
                    let limit = if self.open_folder == Some(folder.id) {
                        folder.apps.len()
                    } else {
                        FOLDER_PREVIEW
                    };
                    for app in folder.apps.iter_mut().take(limit) {
                        reuse(app);
                    }
                }
            }
        }
        if let Some(fid) = self.open_folder
            && let Some(folder) = layout.folder_by_id_mut(fid)
        {
            for app in &mut folder.apps {
                reuse(app);
            }
        }
        self.layout = layout;
        self.rebuild(ui);
        let _ = self.save();
    }

    fn refresh(&mut self, ui: &Launcher) {
        self.exit_edit(ui);
        self.menu = None;
        ui.invoke_close_menus();
        self.visible = true;
        ui.set_active(true);
        self.android.preferences(ui);
        self.android.avatar(ui);
        self.brand_packages = self.android.brand_backdrop_packages();
        self.show_page(ui, ui.get_setting_index());
        self.refresh_quick(ui);

        match self.android.apps() {
            Ok(layout) => self.apply_layout(ui, layout),
            Err(error) => {
                eprintln!("Could not query installed apps: {error}");
                let retained = match self.focus {
                    Focus::App(index) => Some(index),
                    _ => None,
                };
                self.focus = self
                    .focus
                    .after_refresh(retained, self.layout.entries.len(), true);
                ui.set_message(self.android.text("error.apps").into());
            }
        }
        ui.set_clock(self.android.caption("clockText").unwrap_or_default().into());

        // A permission dialog can pause and resume the activity without a Stop.
        self.sync_focus_inner(ui, true);
        self.loader.refresh_panel(ui);
    }

    /// Lightweight post-Resume refresh: updates prefs/clock/focus immediately on the UI
    /// thread and runs PackageManager catalogue scanning off-thread via `Loader`, avoiding
    /// 60–150 ms main-thread stalls and redundant grid rebuilds when apps have not changed.
    pub(super) fn refresh_async(&mut self, ui: &Launcher) {
        self.exit_edit(ui);
        self.menu = None;
        ui.invoke_close_menus();
        self.visible = true;
        ui.set_active(true);
        self.android.preferences(ui);
        if ui.get_avatar().size().width == 0 {
            self.android.avatar(ui);
        }
        self.brand_packages = self.android.brand_backdrop_packages();
        self.show_page(ui, ui.get_setting_index());
        self.refresh_quick(ui);
        if let Ok(time) = self.android.caption("clockText")
            && ui.get_clock() != time.as_str()
        {
            ui.set_clock(time.into());
        }
        self.sync_focus_inner(ui, true);
        self.loader.refresh_panel(ui);
        self.loader.refresh_catalogue(ui);
    }

    fn rebuild(&mut self, ui: &Launcher) {
        // Old image jobs refer to the previous model's icon IDs.
        self.catalogue += 1;
        self.window = 0..0;
        self.selected = self.selected.min(self.layout.entries.len().saturating_sub(1));
        let row = match self.focus {
            Focus::App(i) => i / COLUMNS,
            _ => 0,
        };
        let keep = resident(row, self.layout.entries.len());
        let mut next_icon_id = 0usize;
        self.entry_rows.clear();
        let mut tiles = Vec::with_capacity(self.layout.entries.len());
        let open_id = self.open_folder;
        for (i, entry) in self.layout.entries.iter_mut().enumerate() {
            let resident_slot = i < COLUMNS || keep.contains(&i);
            match entry {
                Entry::App(app) => {
                    app.id = next_icon_id;
                    next_icon_id += 1;
                    if !resident_slot {
                        app.icon = Image::default();
                        app.loaded = false;
                    }
                }
                Entry::Folder(folder) => {
                    let is_open = open_id == Some(folder.id);
                    for (k, app) in folder.apps.iter_mut().enumerate() {
                        app.id = next_icon_id;
                        next_icon_id += 1;
                        if !is_open && (!resident_slot || k >= FOLDER_PREVIEW) {
                            app.icon = Image::default();
                            app.loaded = false;
                        }
                    }
                }
            }
            self.entry_rows.insert(entry_key(entry), i);
            tiles.push(entry_tile(entry, i));
        }
        invalidate_grid(ui);
        ui.set_applications(ModelRc::new(VecModel::from(tiles)));
        self.prepare_shelf(ui);
        for app in self.layout.hidden_items_mut() {
            app.icon = Image::default();
            app.loaded = false;
        }
        let names: Vec<slint::SharedString> = self
            .layout
            .hidden_items()
            .map(|a| a.title.as_str().into())
            .collect();
        ui.set_hidden_names(ModelRc::new(VecModel::from(names)));
        if self.layout.entries.is_empty() {
            ui.set_brand(Color::from_rgb_u8(68, 102, 120));
        }
        if let Some(fid) = self.open_folder {
            if self.layout.folder_by_id(fid).is_some() {
                self.rebuild_folder(ui);
            } else {
                self.clear_folder_immediately(ui);
            }
        }
    }

    fn rebuild_folder(&mut self, ui: &Launcher) {
        let Some(fid) = self.open_folder else {
            return;
        };
        let Some(folder) = self.layout.folder_by_id(fid) else {
            return;
        };
        self.folder_rows.clear();
        let mut tiles = Vec::with_capacity(folder.apps.len());
        for (i, app) in folder.apps.iter().enumerate() {
            self.folder_rows.insert(app.id, i);
            tiles.push(app.tile(i));
        }
        self.folder_focus = self.folder_focus.min(folder.apps.len().saturating_sub(1));
        ui.set_folder_title(folder.name.as_str().into());
        ui.set_folder_applications(ModelRc::new(VecModel::from(tiles)));
        ui.set_folder_open(true);
        self.sync_folder_focus(ui);
        self.load_next(ui);
    }

    fn sync_folder_focus(&self, ui: &Launcher) {
        let Some(fid) = self.open_folder else {
            ui.set_folder_focused(-1);
            return;
        };
        let Some(folder) = self.layout.folder_by_id(fid) else {
            ui.set_folder_focused(-1);
            return;
        };
        if folder.apps.is_empty() {
            ui.set_folder_focused(-1);
            return;
        }
        let idx = self.folder_focus.min(folder.apps.len() - 1);
        ui.set_folder_focused(idx as i32);
        let hero = self
            .folder_rows
            .get(&folder.apps[idx].id)
            .copied()
            .unwrap_or(0);
        ui.set_folder_hero(hero as i32);
    }

    fn update_folder_backdrop(&self, ui: &Launcher) {
        let tiles: Vec<(usize, [u8; 3], bool)> = self
            .layout
            .entries
            .iter()
            .enumerate()
            .map(|(slot, entry)| match entry {
                Entry::App(app) => {
                    let c = if app.package == settings::PACKAGE {
                        Color::from_rgb_u8(168, 174, 184)
                    } else {
                        app.color
                    };
                    (slot, [c.red(), c.green(), c.blue()], false)
                }
                Entry::Folder(_) => (slot, [176, 182, 194], true),
            })
            .collect();
        let row = match self.focus {
            Focus::App(i) => i / COLUMNS,
            _ => 0,
        };
        let t = ui.get_tint();
        let b = ui.get_lower_tint();
        let bytes = render_folder_backdrop(
            &tiles,
            row,
            [t.red(), t.green(), t.blue()],
            [b.red(), b.green(), b.blue()],
            ui.get_light_theme(),
        );
        if let Some(mut buf) = Pixels::rgba(BACKDROP_W, BACKDROP_H, false) {
            let len = buf.bytes_mut().len().min(bytes.len());
            buf.bytes_mut()[..len].copy_from_slice(&bytes[..len]);
            ui.set_folder_backdrop(buf.into_image());
        } else {
            ui.set_folder_backdrop(Image::default());
        }
    }

    fn clear_folder_immediately(&mut self, ui: &Launcher) {
        self.open_folder = None;
        self.closing_folder = None;
        self.folder_rows.clear();
        self.folder_title_focused = false;
        self.folder_edit_mode = EditMode::Off;
        self.sync_edit(ui);
        ui.set_folder_title_focused(false);
        ui.set_folder_open(false);
        ui.set_folder_preparing(false);
        ui.set_folder_progress(0.0);
        ui.set_folder_home_slot(-1);
        ui.set_folder_focused(-1);
        ui.set_folder_backdrop(Image::default());
        ui.set_folder_applications(ModelRc::default());
    }

    fn open_folder_by_id(&mut self, ui: &Launcher, fid: u64) {
        let Some(slot) = self.layout.folder_index(fid) else {
            return;
        };
        let reopening_same = self.closing_folder == Some(fid) && ui.get_folder_progress() > 0.0;
        if let Some(old) = self.closing_folder.take()
            && old != fid
            && let Some(folder) = self.layout.folder_by_id_mut(old)
        {
            for app in folder.apps.iter_mut().skip(FOLDER_PREVIEW) {
                app.icon = Image::default();
                app.loaded = false;
            }
        }
        self.open_folder = Some(fid);
        self.folder_focus = 0;
        self.folder_title_focused = false;
        self.folder_edit_mode = EditMode::Off;
        if !reopening_same {
            ui.set_folder_progress(0.0);
        }
        ui.set_folder_preparing(true);
        ui.set_folder_home_slot(slot as i32);
        ui.set_folder_title_focused(false);
        self.sync_edit(ui);
        self.update_folder_backdrop(ui);
        self.rebuild_folder(ui);
    }

    fn close_folder(&mut self, ui: &Launcher) {
        let Some(fid) = self.open_folder.take() else {
            return;
        };
        self.folder_title_focused = false;
        ui.set_folder_title_focused(false);
        if self.folder_edit_mode.active() {
            let _ = self.commit_order(ui);
            self.folder_edit_mode = EditMode::Off;
            self.sync_edit(ui);
        }
        if let Some(slot) = self.layout.folder_index(fid) {
            self.focus = Focus::App(slot);
            ui.set_folder_home_slot(slot as i32);
        }
        // Snap scroll back to the top 3×3 page before caching the closing snapshot
        // so the collapsing grid lines up with the folder tile's 3×3 preview.
        self.folder_focus = 0;
        ui.set_folder_focused(0);
        // Keep folder_applications and folder_backdrop alive while the closing
        // zoom-collapse animation plays; finish_folder_close releases them at p=0.
        self.closing_folder = Some(fid);
        ui.set_folder_preparing(true);
        ui.set_folder_open(false);
        self.sync_focus(ui);
    }

    fn finish_folder_close(&mut self, ui: &Launcher) {
        if self.open_folder.is_some() {
            return;
        }
        if let Some(fid) = self.closing_folder.take()
            && let Some(folder) = self.layout.folder_by_id_mut(fid)
        {
            for app in folder.apps.iter_mut().skip(FOLDER_PREVIEW) {
                app.icon = Image::default();
                app.loaded = false;
            }
        }
        self.folder_rows.clear();
        ui.set_folder_backdrop(Image::default());
        ui.set_folder_applications(ModelRc::default());
        ui.set_folder_focused(-1);
        ui.set_folder_home_slot(-1);
        ui.set_folder_preparing(false);
        ui.set_folder_progress(0.0);
    }

    fn prepare_shelf(&mut self, ui: &Launcher) {
        let dock: Vec<_> = self
            .layout
            .entries
            .iter()
            .take(COLUMNS)
            .filter(|_| ui.get_enable_shelf())
            .filter_map(|e| e.as_app().map(|a| a.package.as_str()))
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

    fn default_folder_name(&self) -> String {
        let base = self.android.text("folder.default_name");
        let exists = |candidate: &str| {
            self.layout
                .folders()
                .any(|(_, f)| f.name.eq_ignore_ascii_case(candidate))
        };
        if !exists(&base) {
            return base;
        }
        for n in 2..=99 {
            let candidate = format!("{base} {n}");
            if !exists(&candidate) {
                return candidate;
            }
        }
        base
    }

    fn prompt_rename_folder(&self, ui: &Launcher, fid: u64) {
        if let Some(folder) = self.layout.folder_by_id(fid) {
            let current = folder.name.clone();
            let sent = self.android.call(|env, a| {
                let name = env.new_string(&current)?;
                env.call_method(
                    a,
                    "promptRenameFolder",
                    "(JLjava/lang/String;)V",
                    &[JValue::Long(fid as i64), JValue::Object(&name)],
                )?
                .v()
            });
            if sent.is_ok() {
                ui.set_rename_waiting(true);
            }
        }
    }

    fn open_menu(&mut self, ui: &Launcher) {
        let target = if let Some(fid) = self.open_folder {
            if self.folder_title_focused {
                self.prompt_rename_folder(ui, fid);
                return;
            }
            let Some(folder) = self.layout.folder_by_id(fid) else {
                return;
            };
            if folder.apps.is_empty() {
                return;
            }
            MenuTarget::FolderApp {
                folder_id: fid,
                app_index: self.folder_focus.min(folder.apps.len() - 1),
            }
        } else {
            let Focus::App(slot) = self.focus else {
                return;
            };
            match self.layout.entries.get(slot) {
                Some(Entry::App(_)) => MenuTarget::HomeApp(slot),
                Some(Entry::Folder(f)) => MenuTarget::HomeFolder(f.id),
                None => return,
            }
        };
        let anchor_slot = match target {
            MenuTarget::HomeApp(slot) => slot as i32,
            MenuTarget::HomeFolder(_) => match self.focus {
                Focus::App(slot) => slot as i32,
                _ => 0,
            },
            MenuTarget::FolderApp { app_index, .. } => app_index as i32,
        };
        // The model keeps its row order while editing rearranges grid slots.
        let tiles = if self.open_folder.is_some() {
            ui.get_folder_applications()
        } else {
            ui.get_applications()
        };
        let Some(row) = tiles.iter().position(|tile| tile.slot == anchor_slot) else {
            return;
        };
        ui.set_menu_anchor_row(row as i32);
        ui.set_menu_anchor_slot(anchor_slot);
        self.menu = Some(MenuState {
            target,
            in_move_to: false,
            actions: Vec::new(),
        });
        self.render_menu(ui, 0);
    }

    fn render_menu(&mut self, ui: &Launcher, selected: usize) {
        let Some(menu) = self.menu.as_ref() else {
            ui.set_menu_open(false);
            return;
        };
        let target = menu.target;
        let in_move_to = menu.in_move_to;
        let mut items: Vec<MenuEntry> = Vec::new();
        let mut actions: Vec<MenuAction> = Vec::new();
        let title: String;

        if in_move_to {
            title = self
                .android
                .text("menu.move_to")
                .trim_end_matches('…')
                .to_string();
            let current_folder = match target {
                MenuTarget::FolderApp { folder_id, .. } => {
                    items.push(MenuEntry {
                        label: self.android.text("menu.home_screen").into(),
                        submenu: false,
                        icon: 7,
                        destructive: false,
                    });
                    actions.push(MenuAction::MoveToHome);
                    Some(folder_id)
                }
                _ => None,
            };
            items.push(MenuEntry {
                label: self.android.text("menu.new_folder").into(),
                submenu: false,
                icon: 5,
                destructive: false,
            });
            actions.push(MenuAction::MoveToNewFolder);
            for (_, folder) in self.layout.folders() {
                if Some(folder.id) == current_folder {
                    continue;
                }
                items.push(MenuEntry {
                    label: folder.name.as_str().into(),
                    submenu: false,
                    icon: 6,
                    destructive: false,
                });
                actions.push(MenuAction::MoveToFolder(folder.id));
            }
        } else {
            match target {
                MenuTarget::HomeApp(slot) => {
                    let Some(app) = self.layout.entries.get(slot).and_then(Entry::as_app) else {
                        self.menu = None;
                        ui.set_menu_open(false);
                        return;
                    };
                    title = app.title.clone();
                    let edit_active = self.edit_mode.active();
                    items.push(MenuEntry {
                        label: self
                            .android
                            .text(if edit_active {
                                "menu.done_editing"
                            } else {
                                "menu.move"
                            })
                            .into(),
                        submenu: false,
                        icon: if edit_active { 2 } else { 1 },
                        destructive: false,
                    });
                    actions.push(MenuAction::EditHome(!edit_active));
                    items.push(MenuEntry {
                        label: self.android.text("menu.move_to").into(),
                        submenu: true,
                        icon: 0,
                        destructive: false,
                    });
                    actions.push(MenuAction::OpenMoveTo);
                    items.push(MenuEntry {
                        label: self.android.text("menu.hide").into(),
                        submenu: false,
                        icon: 3,
                        destructive: true,
                    });
                    actions.push(MenuAction::Hide);
                    if self.android.can_uninstall(&app.package) {
                        items.push(MenuEntry {
                            label: self.android.text("menu.uninstall").into(),
                            submenu: false,
                            icon: 8,
                            destructive: true,
                        });
                        actions.push(MenuAction::Uninstall);
                    }
                }
                MenuTarget::HomeFolder(fid) => {
                    let Some(folder) = self.layout.folder_by_id(fid) else {
                        self.menu = None;
                        ui.set_menu_open(false);
                        return;
                    };
                    title = folder.name.clone();
                    let edit_active = self.edit_mode.active();
                    items.push(MenuEntry {
                        label: self
                            .android
                            .text(if edit_active {
                                "menu.done_editing"
                            } else {
                                "menu.move"
                            })
                            .into(),
                        submenu: false,
                        icon: if edit_active { 2 } else { 1 },
                        destructive: false,
                    });
                    actions.push(MenuAction::EditHome(!edit_active));
                    items.push(MenuEntry {
                        label: self.android.text("menu.rename_folder").into(),
                        submenu: false,
                        icon: 4,
                        destructive: false,
                    });
                    actions.push(MenuAction::RenameFolder(fid));
                    items.push(MenuEntry {
                        label: self.android.text("menu.ungroup_folder").into(),
                        submenu: false,
                        icon: 3,
                        destructive: true,
                    });
                    actions.push(MenuAction::UngroupFolder(fid));
                }
                MenuTarget::FolderApp {
                    folder_id,
                    app_index,
                } => {
                    let Some(app) = self
                        .layout
                        .folder_by_id(folder_id)
                        .and_then(|f| f.apps.get(app_index))
                    else {
                        self.menu = None;
                        ui.set_menu_open(false);
                        return;
                    };
                    title = app.title.clone();
                    let edit_active = self.folder_edit_mode.active();
                    items.push(MenuEntry {
                        label: self
                            .android
                            .text(if edit_active {
                                "menu.done_editing"
                            } else {
                                "menu.move"
                            })
                            .into(),
                        submenu: false,
                        icon: if edit_active { 2 } else { 1 },
                        destructive: false,
                    });
                    actions.push(MenuAction::EditHome(!edit_active));
                    items.push(MenuEntry {
                        label: self.android.text("menu.move_to").into(),
                        submenu: true,
                        icon: 0,
                        destructive: false,
                    });
                    actions.push(MenuAction::OpenMoveTo);
                    items.push(MenuEntry {
                        label: self.android.text("menu.rename_folder").into(),
                        submenu: false,
                        icon: 4,
                        destructive: false,
                    });
                    actions.push(MenuAction::RenameFolder(folder_id));
                    items.push(MenuEntry {
                        label: self.android.text("menu.hide").into(),
                        submenu: false,
                        icon: 3,
                        destructive: true,
                    });
                    actions.push(MenuAction::Hide);
                    if self.android.can_uninstall(&app.package) {
                        items.push(MenuEntry {
                            label: self.android.text("menu.uninstall").into(),
                            submenu: false,
                            icon: 8,
                            destructive: true,
                        });
                        actions.push(MenuAction::Uninstall);
                    }
                }
            }
        }

        if let Some(menu) = self.menu.as_mut() {
            menu.actions = actions;
        }
        let max_idx = items.len().saturating_sub(1);
        let fresh = !ui.get_menu_open();
        ui.set_menu_title(title.into());
        ui.set_menu_has_back(in_move_to);
        ui.set_menu_items(ModelRc::new(VecModel::from(items)));
        ui.set_menu_index(selected.min(max_idx) as i32);
        if fresh && (ui.get_glass_ready() || ui.get_enable_glass()) && ui.get_menu_progress() == 0.0 {
            ui.set_menu_capturing(true);
        }
        ui.set_menu_open(true);
        ui.window().request_redraw();
    }

    fn dismiss_menu(&mut self, ui: &Launcher) {
        self.menu = None;
        ui.invoke_close_menus();
        ui.window().request_redraw();
    }

    fn clear_menu_immediately(&mut self, ui: &Launcher) {
        self.menu = None;
        ui.set_menu_items(ModelRc::new(VecModel::from(Vec::<MenuEntry>::new())));
        ui.set_menu_progress(0.0);
        ui.set_menu_glass(Image::default());
        ui.invoke_close_menus();
    }

    fn finish_menu_close(&mut self, ui: &Launcher) {
        if !ui.get_menu_open() {
            ui.set_menu_items(ModelRc::new(VecModel::from(Vec::<MenuEntry>::new())));
            ui.set_menu_glass(Image::default());
        }
    }

    fn menu_back(&mut self, ui: &Launcher) {
        if let Some(menu) = self.menu.as_mut()
            && menu.in_move_to
        {
            menu.in_move_to = false;
            self.render_menu(ui, 1);
            return;
        }
        self.dismiss_menu(ui);
    }

    fn menu_choose(&mut self, ui: &Launcher, index: usize) {
        let Some((target, action)) = self
            .menu
            .as_ref()
            .and_then(|m| m.actions.get(index).copied().map(|a| (m.target, a)))
        else {
            self.clear_menu_immediately(ui);
            return;
        };

        if matches!(action, MenuAction::OpenMoveTo) {
            if let Some(menu) = self.menu.as_mut() {
                menu.in_move_to = true;
            }
            self.render_menu(ui, 0);
            return;
        }

        self.clear_menu_immediately(ui);
        ui.set_message("".into());

        match action {
            MenuAction::OpenMoveTo => (),
            MenuAction::EditHome(begin) => {
                if self.open_folder.is_some() {
                    if begin {
                        self.folder_edit_mode = EditMode::Grabbed;
                        self.sync_edit(ui);
                    } else {
                        self.exit_folder_edit(ui);
                    }
                } else if begin {
                    if matches!(self.focus, Focus::App(_)) {
                        self.edit_mode = EditMode::Grabbed;
                        self.sync_edit(ui);
                    }
                } else {
                    self.exit_edit(ui);
                    self.sync_focus(ui);
                }
            }
            MenuAction::Hide => match target {
                MenuTarget::HomeApp(slot) => self.hide_home(ui, slot),
                MenuTarget::FolderApp {
                    folder_id,
                    app_index,
                } => self.hide_in_folder(ui, folder_id, app_index),
                MenuTarget::HomeFolder(_) => (),
            },
            MenuAction::Uninstall => {
                let package = match target {
                    MenuTarget::HomeApp(slot) => self
                        .layout
                        .entries
                        .get(slot)
                        .and_then(Entry::as_app)
                        .map(|app| app.package.clone()),
                    MenuTarget::FolderApp {
                        folder_id,
                        app_index,
                    } => self
                        .layout
                        .folder_by_id(folder_id)
                        .and_then(|f| f.apps.get(app_index))
                        .map(|app| app.package.clone()),
                    MenuTarget::HomeFolder(_) => None,
                };
                if let Some(package) = package {
                    self.android.uninstall_app(&package);
                }
            }
            MenuAction::RenameFolder(fid) => self.prompt_rename_folder(ui, fid),
            MenuAction::UngroupFolder(fid) => {
                if let Some(slot) = self.layout.ungroup_folder(fid, COLUMNS) {
                    if self.open_folder == Some(fid) {
                        self.clear_folder_immediately(ui);
                    }
                    if self.edit_mode.active() {
                        self.edit_mode = EditMode::Browsing;
                    }
                    self.sync_edit(ui);
                    self.focus = Focus::App(slot);
                    self.order_dirty = true;
                    let _ = self.commit_order(ui);
                    self.rebuild(ui);
                    self.sync_focus(ui);
                }
            }
            MenuAction::MoveToNewFolder => {
                let name = self.default_folder_name();
                match target {
                    MenuTarget::HomeApp(slot) => {
                        if let Some((_fid, folder_slot)) =
                            self.layout.create_folder_from_home(slot, name, COLUMNS)
                        {
                            if self.edit_mode.active() {
                                self.edit_mode = EditMode::Browsing;
                                self.sync_edit(ui);
                            }
                            self.focus = Focus::App(folder_slot);
                            self.order_dirty = true;
                            let _ = self.commit_order(ui);
                            self.rebuild(ui);
                            self.sync_focus(ui);
                        }
                    }
                    MenuTarget::FolderApp {
                        folder_id,
                        app_index,
                    } => {
                        if let Some((new_fid, dissolved)) = self
                            .layout
                            .move_folder_app_to_new_folder(folder_id, app_index, name, COLUMNS)
                        {
                            if dissolved {
                                self.clear_folder_immediately(ui);
                                if let Some(slot) = self.layout.folder_index(new_fid) {
                                    self.focus = Focus::App(slot);
                                }
                            } else if self.folder_edit_mode.active() {
                                self.folder_edit_mode = EditMode::Browsing;
                                self.sync_edit(ui);
                            }
                            self.order_dirty = true;
                            let _ = self.commit_order(ui);
                            self.rebuild(ui);
                            self.sync_focus(ui);
                        }
                    }
                    MenuTarget::HomeFolder(_) => (),
                }
            }
            MenuAction::MoveToFolder(dst_fid) => match target {
                MenuTarget::HomeApp(slot) => {
                    if let Some(folder_slot) =
                        self.layout.move_home_app_to_folder(slot, dst_fid, COLUMNS)
                    {
                        if self.edit_mode.active() {
                            self.edit_mode = EditMode::Browsing;
                            self.sync_edit(ui);
                        }
                        self.focus = Focus::App(folder_slot);
                        self.order_dirty = true;
                        let _ = self.commit_order(ui);
                        self.rebuild(ui);
                        self.sync_focus(ui);
                    }
                }
                MenuTarget::FolderApp {
                    folder_id,
                    app_index,
                } => {
                    if let Some(dissolved) =
                        self.layout
                            .move_folder_app_to_folder(folder_id, app_index, dst_fid)
                    {
                        if dissolved {
                            self.clear_folder_immediately(ui);
                            if let Some(slot) = self.layout.folder_index(dst_fid) {
                                self.focus = Focus::App(slot);
                            }
                        } else if self.folder_edit_mode.active() {
                            self.folder_edit_mode = EditMode::Browsing;
                            self.sync_edit(ui);
                        }
                        self.order_dirty = true;
                        let _ = self.commit_order(ui);
                        self.rebuild(ui);
                        self.sync_focus(ui);
                    }
                }
                MenuTarget::HomeFolder(_) => (),
            },
            MenuAction::MoveToHome => {
                if let MenuTarget::FolderApp {
                    folder_id,
                    app_index,
                } = target
                    && let Some((home_slot, dissolved)) = self
                        .layout
                        .move_folder_app_to_home(folder_id, app_index, COLUMNS)
                {
                    if dissolved {
                        self.clear_folder_immediately(ui);
                        self.focus = Focus::App(home_slot);
                    } else if self.folder_edit_mode.active() {
                        self.folder_edit_mode = EditMode::Browsing;
                        self.sync_edit(ui);
                    }
                    self.order_dirty = true;
                    let _ = self.commit_order(ui);
                    self.rebuild(ui);
                    self.sync_focus(ui);
                }
            }
        }
    }

    fn poll_rename(&mut self, ui: &Launcher) {
        let renamed = self
            .android
            .call(|env, a| {
                let value = JString::from(
                    env.call_method(a, "takeRenamedFolder", "()Ljava/lang/String;", &[])?
                        .l()?,
                );
                Ok(String::from(env.get_string(&value)?))
            })
            .unwrap_or_default();
        if let Some((id_str, new_name)) = renamed.split_once('\t')
            && let Ok(fid) = id_str.parse::<u64>()
            && self.layout.rename_folder(fid, new_name)
        {
            self.order_dirty = true;
            let _ = self.commit_order(ui);
            if let Some(slot) = self.layout.folder_index(fid) {
                invalidate_grid(ui);
                self.sync_entry_row(ui, slot);
            }
            if self.open_folder == Some(fid)
                && let Some(folder) = self.layout.folder_by_id(fid)
            {
                ui.set_folder_title(folder.name.as_str().into());
            }
        }
        let active = self
            .android
            .call(|env, a| env.call_method(a, "renameActive", "()Z", &[])?.z())
            .unwrap_or(false);
        ui.set_rename_waiting(active);
    }

    fn hide_home(&mut self, ui: &Launcher, index: usize) {
        let Some(hidden_index) = self.layout.hide_home_app(index, COLUMNS) else {
            return;
        };
        if self.save().is_err() {
            self.layout.restore_hidden(hidden_index, COLUMNS);
            ui.set_message(self.android.text("error.hide").into());
            return;
        }
        self.order_dirty = false;
        self.focus = if self.layout.entries.is_empty() {
            if self.edit_mode.active() {
                self.edit_mode = EditMode::Off;
                self.sync_edit(ui);
            }
            Focus::Profile
        } else {
            if self.edit_mode.active() {
                self.edit_mode = EditMode::Browsing;
                self.sync_edit(ui);
            }
            Focus::App(index.min(self.layout.entries.len() - 1))
        };
        self.rebuild(ui);
        self.sync_focus(ui);
    }

    fn hide_in_folder(&mut self, ui: &Launcher, folder_id: u64, app_index: usize) {
        let Some((hidden_index, dissolved)) = self.layout.hide_folder_app(folder_id, app_index)
        else {
            return;
        };
        if self.save().is_err() {
            self.layout.restore_hidden(hidden_index, COLUMNS);
            ui.set_message(self.android.text("error.hide").into());
            return;
        }
        self.order_dirty = false;
        if dissolved {
            self.clear_folder_immediately(ui);
            self.focus = if self.layout.entries.is_empty() {
                Focus::Profile
            } else {
                Focus::App(self.selected.min(self.layout.entries.len() - 1))
            };
        } else if self.folder_edit_mode.active() {
            self.folder_edit_mode = EditMode::Browsing;
            self.sync_edit(ui);
        }
        self.rebuild(ui);
        self.sync_focus(ui);
    }

    fn restore(&mut self, ui: &Launcher, index: usize) {
        let Some(slot) = self.layout.restore_hidden(index, COLUMNS) else {
            return;
        };
        if self.save().is_err() {
            self.layout.hide_home_app(slot, COLUMNS);
            ui.set_message(self.android.text("error.restore").into());
            return;
        }
        // Keep the same Dock selection while the list is open.
        if slot <= self.selected {
            self.selected = (self.selected + 1).min(COLUMNS - 1);
        }
        self.rebuild(ui);
        ui.set_hidden_index(
            index.min(self.layout.hidden_items().len().saturating_sub(1)) as i32,
        );
        self.sync_focus(ui);
    }

    fn load_next(&mut self, ui: &Launcher) {
        if self.loader.busy || !self.visible {
            return;
        }
        // Keep deep-grid scrolling batches small (2 icons/frame) so GPU uploads stay under 16ms.
        let batch_limit = if self.window.start > 0 { 2 } else { 3 };
        let mut entries: Vec<(usize, GlobalRef)> = Vec::with_capacity(batch_limit);
        if let Some(fid) = self.open_folder
            && let Some(folder) = self.layout.folder_by_id(fid)
        {
            for app in &folder.apps {
                if entries.len() >= batch_limit {
                    break;
                }
                if !app.loaded && app.package != settings::PACKAGE {
                    entries.push((app.id, app.entry.clone()));
                }
            }
        }
        if entries.len() < batch_limit {
            'outer: for slot in
                priority(self.window.clone(), self.selected).chain(0..self.window.start.min(COLUMNS))
            {
                let Some(entry) = self.layout.entries.get(slot) else {
                    continue;
                };
                match entry {
                    Entry::App(app) => {
                        if !app.loaded && app.package != settings::PACKAGE {
                            entries.push((app.id, app.entry.clone()));
                            if entries.len() >= batch_limit {
                                break 'outer;
                            }
                        }
                    }
                    Entry::Folder(folder) => {
                        for app in folder.apps.iter().take(FOLDER_PREVIEW) {
                            if !app.loaded && app.package != settings::PACKAGE {
                                entries.push((app.id, app.entry.clone()));
                                if entries.len() >= batch_limit {
                                    break 'outer;
                                }
                            }
                        }
                    }
                }
            }
        }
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
        if let Some(cat_res) = self.loader.completed_catalogue()
            && self.visible
            && !self.edit_mode.active()
            && !self.folder_edit_mode.active()
            && !self.order_dirty
        {
            match cat_res {
                Ok((raw, order)) => {
                    let mut fresh = layout_from_raw(raw, &order);
                    apply_recent_order(&mut fresh, &self.android.recent_apps());
                    self.brand_packages = self.android.brand_backdrop_packages();
                    if !layout_matches(&self.layout, &fresh) {
                        self.apply_layout(ui, fresh);
                        self.sync_focus_inner(ui, true);
                    }
                }
                Err(error) => eprintln!("Async catalogue refresh failed: {error}"),
            }
        }
        let Some((epoch, result)) = self.loader.completed() else {
            return;
        };
        if !self.visible {
            return;
        }
        match result {
            Output::Icons(batch) if self.catalogue == epoch => {
                let model = ui.get_applications();
                let folder_model = ui.get_folder_applications();
                let open_id = self.open_folder;
                invalidate_grid(ui);
                for (id, mut icon) in batch {
                    for slot in 0..self.layout.entries.len() {
                        let key = entry_key(&self.layout.entries[slot]);
                        let row = self.entry_rows.get(&key).copied();
                        let mut matched = false;
                        let mut brand_update = None;
                        let mut folder_app_update = None;
                        let mut refresh_home = false;
                        match &mut self.layout.entries[slot] {
                            Entry::App(app) if app.id == id => {
                                matched = true;
                                if !app.loaded {
                                    app.loaded = true;
                                    if let Some((pixels, [r, g, b])) = icon.take() {
                                        app.icon = pixels.into_image();
                                        app.color = Color::from_rgb_u8(r, g, b);
                                        refresh_home = true;
                                        if app.package == self.shelf {
                                            brand_update = Some(app.color);
                                        }
                                    }
                                }
                            }
                            Entry::Folder(folder) => {
                                if let Some((k, app)) = folder
                                    .apps
                                    .iter_mut()
                                    .enumerate()
                                    .find(|(_, a)| a.id == id)
                                {
                                    matched = true;
                                    if !app.loaded {
                                        app.loaded = true;
                                        if let Some((pixels, [r, g, b])) = icon.take() {
                                            app.icon = pixels.into_image();
                                            app.color = Color::from_rgb_u8(r, g, b);
                                            if k < FOLDER_PREVIEW {
                                                refresh_home = true;
                                            }
                                            if open_id == Some(folder.id) {
                                                folder_app_update = Some((app.id, k, app.tile(k)));
                                            }
                                        }
                                    }
                                }
                            }
                            _ => (),
                        }
                        if matched {
                            if refresh_home && let Some(r) = row {
                                model.set_row_data(r, entry_tile(&self.layout.entries[slot], slot));
                            }
                            if let Some(color) = brand_update {
                                ui.set_brand(color);
                            }
                            if let Some((app_id, _k, tile)) = folder_app_update
                                && let Some(&frow) = self.folder_rows.get(&app_id)
                            {
                                folder_model.set_row_data(frow, tile);
                            }
                            break;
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
            Output::SwitcherPreview {
                package,
                width,
                pixels,
            } => {
                self.apply_switcher_preview(ui, epoch, package, width, pixels);
                if self.loader.busy {
                    return;
                }
            }
            Output::SwitcherIcon { package, icon } => {
                self.apply_switcher_icon(ui, epoch, package, icon);
                if self.loader.busy {
                    return;
                }
            }
            _ => (),
        }
        if self.switcher.state.is_some() {
            self.load_next_switcher_preview(ui);
        }
        self.load_next(ui);
    }

    fn relocate_home_ui(&mut self, ui: &Launcher, from: usize, to: usize) -> Option<usize> {
        let next = self.layout.relocate_home(from, to, COLUMNS)?;
        invalidate_grid(ui);
        let model = ui.get_applications();
        for i in 0..self.layout.entries.len() {
            if i >= COLUMNS && !self.window.contains(&i) {
                Self::clear_entry_icons(&mut self.layout.entries[i], false);
            }
            if let Some(&row) = self.entry_rows.get(&entry_key(&self.layout.entries[i])) {
                model.set_row_data(row, entry_tile(&self.layout.entries[i], i));
            }
        }
        Some(next)
    }

    fn relocate_folder_ui(&mut self, ui: &Launcher, from: usize, to: usize) {
        let Some(fid) = self.open_folder else {
            return;
        };
        let Some(folder_slot) = self.layout.folder_index(fid) else {
            return;
        };
        let Some(folder) = self.layout.entries[folder_slot].as_folder_mut() else {
            return;
        };
        crate::grid::relocate(&mut folder.apps, from, to);
        let fmodel = ui.get_folder_applications();
        for i in from.min(to)..=from.max(to) {
            let app = &folder.apps[i];
            if let Some(&row) = self.folder_rows.get(&app.id) {
                fmodel.set_row_data(row, app.tile(i));
            }
        }
        if from.min(to) < FOLDER_PREVIEW {
            invalidate_grid(ui);
            self.sync_entry_row(ui, folder_slot);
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
            resident(row, self.layout.entries.len())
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
                for slot in 0..self.layout.entries.len().min(COLUMNS) {
                    Self::clear_entry_icons(&mut self.layout.entries[slot], false);
                    if let Some(&r) = self
                        .entry_rows
                        .get(&entry_key(&self.layout.entries[slot]))
                    {
                        model.set_row_data(r, entry_tile(&self.layout.entries[slot], slot));
                    }
                }
            }
            let entry_len = self.layout.entries.len();
            for slot in self
                .window
                .clone()
                .filter(|i| *i >= COLUMNS && !next.contains(i) && *i < entry_len)
            {
                let is_open_folder = self.layout.entries[slot]
                    .as_folder()
                    .is_some_and(|f| self.open_folder == Some(f.id));
                if !is_open_folder {
                    Self::clear_entry_icons(&mut self.layout.entries[slot], false);
                    if let Some(&r) = self
                        .entry_rows
                        .get(&entry_key(&self.layout.entries[slot]))
                    {
                        model.set_row_data(r, entry_tile(&self.layout.entries[slot], slot));
                    }
                }
            }
            self.window = next;
        }
        if let Focus::App(i) = self.focus {
            self.selected = i;
        }
        let selected_entry = self.layout.entries.get(self.selected);
        let app = selected_entry.and_then(Entry::as_app);
        // Recent-apps row (row 1) also reflects the focused app's color in
        // the background tint, like the Dock row does.
        if self.visible && row == 1 {
            if let Some(app) = app {
                ui.set_brand(if app.package == settings::PACKAGE {
                    Color::from_rgb_u8(185, 194, 187)
                } else {
                    app.color
                });
            }
        }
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
        if row == 0 || resumed {
            let brand_pkg = if !pkg.is_empty() && pkg != settings::PACKAGE {
                pkg
            } else {
                ""
            };
            let available = !brand_pkg.is_empty() && self.brand_packages.contains(brand_pkg);
            if ui.get_brand_package().as_str() != brand_pkg || ui.get_brand_available() != available
            {
                ui.set_brand_package(brand_pkg.into());
                ui.set_brand_available(available);
                // Only force an immediate wallpaper re-check when already settled or resumed;
                // during rapid Dock navigation the 220 ms settle timer commits the target.
                if resumed || ui.get_settled_brand_package().as_str() == brand_pkg {
                    ui.set_check_wall(true);
                }
                ui.window().request_redraw();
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
            let defer_jni =
                row == 0 && !resumed && ui.get_enable_motion() && ui.get_entrance() >= 1.0;
            if defer_jni && (query || self.shelf_active) {
                // Defer JNI requestShelf until the 220ms Dock focus settle finishes so
                // rapid Dock Left/Right steps never block the first animation frame.
                self.pending_shelf_query = true;
                ui.set_offer_listings(false);
                if !allowed && !pkg.is_empty() {
                    self.cached_shelf = None;
                }
                ui.set_pending(false);
            } else {
                self.pending_shelf_query = false;
                let permission_needed = if query || self.shelf_active {
                    self.shelf_active = query;
                    self.android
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
                        .ok()
                } else {
                    Some(false)
                };
                ui.set_offer_listings(permission_needed == Some(true));
                if !allowed && !pkg.is_empty() {
                    self.cached_shelf = None;
                }
                ui.set_pending(query && permission_needed == Some(false));
            }
            if !pkg.is_empty() {
                ui.set_brand(if pkg == settings::PACKAGE {
                    Color::from_rgb_u8(185, 194, 187)
                } else {
                    app.unwrap().color
                });
            }
        }
        let hero_row = selected_entry
            .and_then(|e| self.entry_rows.get(&entry_key(e)).copied())
            .unwrap_or(0);
        ui.set_hero(hero_row as i32);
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
        if window_changed || row > 0 {
            self.load_next(ui);
        }
    }

    fn commit_shelf_query(&mut self, ui: &Launcher) {
        if !self.pending_shelf_query || !self.visible {
            return;
        }
        self.pending_shelf_query = false;
        let pkg = self.shelf.as_str();
        let allowed = !pkg.is_empty() && pkg != settings::PACKAGE && ui.get_enable_shelf();
        let cached = self
            .cached_shelf
            .as_ref()
            .filter(|m| allowed && m.package == pkg);
        let query = allowed && cached.is_none_or(|m| m.fetched.elapsed().as_secs() >= 60);
        let permission_needed = if query || self.shelf_active {
            self.shelf_active = query;
            self.android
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
                            JValue::Bool(0u8),
                        ],
                    )?
                    .z()
                })
                .ok()
        } else {
            Some(false)
        };
        ui.set_offer_listings(permission_needed == Some(true));
        ui.set_pending(query && permission_needed == Some(false));
    }

    fn save(&self) -> JniResult<()> {
        let order = self.layout.serialize(|a| &a.package);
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

    fn sync_edit(&self, ui: &Launcher) {
        ui.set_editing(self.edit_mode.active());
        ui.set_moving(self.edit_mode.grabbed());
        ui.set_folder_editing(self.folder_edit_mode.active());
        ui.set_folder_moving(self.folder_edit_mode.grabbed());
    }

    fn commit_order(&mut self, ui: &Launcher) -> bool {
        if !self.order_dirty {
            return true;
        }
        if self.save().is_ok() {
            self.order_dirty = false;
            self.prepare_shelf(ui);
            true
        } else {
            ui.set_message(self.android.text("error.order").into());
            false
        }
    }

    fn exit_edit(&mut self, ui: &Launcher) {
        let mut changed = false;
        if self.edit_mode.active() {
            let _ = self.commit_order(ui);
            self.edit_mode = EditMode::Off;
            changed = true;
        }
        if self.folder_edit_mode.active() {
            let _ = self.commit_order(ui);
            self.folder_edit_mode = EditMode::Off;
            changed = true;
        }
        if changed {
            self.sync_edit(ui);
        }
    }

    fn exit_folder_edit(&mut self, ui: &Launcher) {
        if self.folder_edit_mode.active() {
            let _ = self.commit_order(ui);
            self.folder_edit_mode = EditMode::Off;
            self.sync_edit(ui);
        }
    }

    fn finish_close(&mut self, ui: &Launcher) {
        let was_menu = ui.get_closing() && !ui.get_settings_title().is_empty();
        self.return_hold = None;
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
        let end = ((row + 1) * COLUMNS).min(self.layout.entries.len());
        let model = ui.get_applications();
        for slot in start..end {
            let key = entry_key(&self.layout.entries[slot]);
            let mut updated = false;
            let mut brand_update = None;
            match &mut self.layout.entries[slot] {
                Entry::App(app) => {
                    if !app.loaded && app.package != settings::PACKAGE {
                        if let Ok(Some((pixels, [r, g, b]))) = load_icon(&self.android, &app.entry)
                        {
                            app.icon = pixels.into_image();
                            app.color = Color::from_rgb_u8(r, g, b);
                            app.loaded = true;
                            updated = true;
                            if app.package == self.shelf {
                                brand_update = Some(app.color);
                            }
                        }
                    }
                }
                Entry::Folder(folder) => {
                    for app in folder.apps.iter_mut().take(FOLDER_PREVIEW) {
                        if !app.loaded && app.package != settings::PACKAGE {
                            if let Ok(Some((pixels, [r, g, b]))) =
                                load_icon(&self.android, &app.entry)
                            {
                                app.icon = pixels.into_image();
                                app.color = Color::from_rgb_u8(r, g, b);
                                app.loaded = true;
                                updated = true;
                            }
                        }
                    }
                }
            }
            if updated && let Some(&r) = self.entry_rows.get(&key) {
                model.set_row_data(r, entry_tile(&self.layout.entries[slot], slot));
            }
            if let Some(color) = brand_update {
                ui.set_brand(color);
            }
        }
        self.window = start..end;
    }

    fn begin_app_return(&mut self, ui: &Launcher, resume: &glass::Resume) -> bool {
        let Some(package) = self.launched_app.take() else {
            return false;
        };
        if !ui.get_enable_motion()
            || ui.get_starting()
            || ui.get_setup_page() >= 0
            || !ui.get_settings_title().is_empty()
            || ui.get_panel() >= 0
            || ui.get_quick() >= 0
        {
            return false;
        }
        let open_id = self.open_folder;
        let folder_idx = self.folder_focus;
        let home_idx = match self.focus {
            Focus::App(i) => Some(i),
            _ => None,
        };
        let android = self.android.clone();
        let shelf = self.shelf.clone();
        let Some(app) = self.focused_app_mut() else {
            return false;
        };
        if app.package != package || app.package == settings::PACKAGE {
            return false;
        }
        // Flush any pending 220ms shelf-settle debounce so Frame 1 restores the
        // returning app's exact backdrop instead of the previously focused icon's.
        ui.invoke_commit_shelf_target();
        let mut reloaded = false;
        let mut brand_update = None;
        if !app.loaded {
            if let Ok(Some((pixels, [r, g, b]))) = load_icon(&android, &app.entry) {
                app.icon = pixels.into_image();
                app.color = Color::from_rgb_u8(r, g, b);
                app.loaded = true;
                reloaded = true;
                if app.package == shelf {
                    brand_update = Some(app.color);
                }
            }
        }
        let icon = app.icon.clone();
        let app_id = app.id;
        let tile = app.tile(if open_id.is_some() {
            folder_idx
        } else {
            home_idx.unwrap_or(0)
        });
        if reloaded {
            if open_id.is_some() {
                if let Some(&frow) = self.folder_rows.get(&app_id) {
                    ui.get_folder_applications().set_row_data(frow, tile);
                }
            } else if let Some(slot) = home_idx {
                self.sync_entry_row(ui, slot);
            }
            if let Some(c) = brand_update {
                ui.set_brand(c);
            }
        }
        // Flush any deferred shelf query now that `app` is no longer borrowed
        // (invoke_commit_shelf_target above defers when State is already borrowed).
        self.commit_shelf_query(ui);
        // Wide banner icons already carry baked dominant fill, resting sheen, and G2
        // alpha corners from load_icon(); pass directly to avoid square corners & CPU copy.
        ui.set_launch_face(if icon.size().width > icon.size().height {
            icon
        } else {
            Image::default()
        });
        let now = std::time::Instant::now();
        let bits = self.android.return_reveal_state();
        let revealed = (bits & 2) != 0;
        resume.close_revealed.set(revealed);
        self.return_hold = Some(ReturnHold {
            package,
            started: now,
            focused_at: ((bits & 1) != 0).then_some(now),
            revealed,
        });
        ui.set_transition_progress(1.0);
        ui.set_preparing_transition(true);
        ui.set_captured(false);
        ui.set_closing(true);
        !revealed
    }

    fn poll_return_reveal(&mut self, ui: &Launcher, resume: &glass::Resume, from_focus: bool) -> bool {
        if !ui.get_closing() || !ui.get_settings_title().is_empty() {
            self.return_hold = None;
            resume.close_revealed.set(false);
            return true;
        }
        let Some(hold) = self.return_hold.as_mut() else {
            return true;
        };
        if hold.revealed {
            return true;
        }
        let now = std::time::Instant::now();
        let bits = self.android.return_reveal_state();
        if from_focus || (bits & 1) != 0 {
            hold.focused_at.get_or_insert(now);
        }
        let total_ms = now.saturating_duration_since(hold.started).as_millis();
        let focus_ms = hold
            .focused_at
            .map_or(0, |t| now.saturating_duration_since(t).as_millis());
        if (bits & 2) != 0 || focus_ms >= 180 || total_ms >= 320 {
            hold.revealed = true;
            resume.close_revealed.set(true);
            ui.window().request_redraw();
            return true;
        }
        false
    }

    fn activate(&mut self, ui: &Launcher) {
        if ui.get_closing() {
            self.finish_close(ui);
        }
        if let Some(fid) = self.open_folder {
            if self.folder_title_focused {
                self.prompt_rename_folder(ui, fid);
                return;
            }
            if self.folder_edit_mode.active() {
                if self.folder_edit_mode.grabbed() {
                    if self.commit_order(ui) {
                        self.folder_edit_mode = self.folder_edit_mode.toggle_grab();
                        self.sync_edit(ui);
                    }
                } else {
                    self.folder_edit_mode = self.folder_edit_mode.toggle_grab();
                    self.sync_edit(ui);
                }
                return;
            }
            ui.set_message("".into());
            let app = self
                .layout
                .folder_by_id(fid)
                .and_then(|f| f.apps.get(self.folder_focus));
            if let Some(app) = app {
                if app.package == settings::PACKAGE {
                    self.open_settings(ui, true);
                    if ui.get_settings_title().is_empty() {
                        return;
                    }
                } else {
                    ui.set_launch_face(if app.icon.size().width > app.icon.size().height {
                        app.icon.clone()
                    } else {
                        Image::default()
                    });
                }
                ui.set_transition_progress(0.0);
                ui.set_preparing_transition(true);
                ui.set_captured(false);
                ui.set_launching(true);
                return;
            }
            return;
        }
        if self.edit_mode.active() {
            if self.edit_mode.grabbed() {
                if self.commit_order(ui) {
                    self.edit_mode = self.edit_mode.toggle_grab();
                    self.sync_edit(ui);
                }
            } else if matches!(self.focus, Focus::App(_)) {
                self.edit_mode = self.edit_mode.toggle_grab();
                self.sync_edit(ui);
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
            } else if !self.shelf.is_empty() {
                self.launched_app = Some(self.shelf.clone());
            }
            return;
        }
        match self.focus {
            Focus::App(index) => {
                match self.layout.entries.get(index) {
                    Some(Entry::Folder(folder)) => {
                        let fid = folder.id;
                        self.open_folder_by_id(ui, fid);
                        return;
                    }
                    Some(Entry::App(app)) => {
                        let is_settings = app.package == settings::PACKAGE;
                        if is_settings {
                            self.open_settings(ui, true);
                            if ui.get_settings_title().is_empty() {
                                return;
                            }
                            // Never commit a pending brand-backdrop switch mid-Settings zoom.
                            ui.invoke_cancel_shelf_settle();
                        } else {
                            ui.set_launch_face(if app.icon.size().width > app.icon.size().height {
                                app.icon.clone()
                            } else {
                                Image::default()
                            });
                            // Never trigger a Brand Backdrop slide underneath the expanding app card.
                            ui.invoke_cancel_shelf_settle();
                        }
                        ui.set_transition_progress(0.0);
                        ui.set_preparing_transition(true);
                        ui.set_captured(false);
                        ui.set_launching(true);
                        return;
                    }
                    None => (),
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
        layout: Layout::new(),
        entry_rows: HashMap::new(),
        open_folder: None,
        closing_folder: None,
        folder_focus: 0,
        folder_title_focused: false,
        folder_rows: HashMap::new(),
        folder_edit_mode: EditMode::Off,
        menu: None,
        shelf: String::new(),
        shelf_active: false,
        pending_shelf_query: false,
        cached_shelf: None,
        shelf_language: String::new(),
        neighbor_id: 0,
        neighbor: String::new(),
        selected: 0,
        visible: false,
        edit_mode: EditMode::Off,
        order_dirty: false,
        launched_app: None,
        return_hold: None,
        last_nav: None,
        brand_packages: std::collections::HashSet::new(),
        switcher: switcher::SwitcherController::default(),
    }));

    let resume = Rc::new(glass::Resume::default());
    let reveal_timer = Rc::new(slint::Timer::default());
    let ui_for_resume = Rc::new(RefCell::new(slint::Weak::<Launcher>::default()));
    slint::android::init_with_event_listener(app, {
        let state = state.clone();
        let ui_for_resume = ui_for_resume.clone();
        let resume = resume.clone();
        let reveal_timer = reveal_timer.clone();
        move |event| {
            if matches!(event, PollEvent::Main(MainEvent::Pause))
                && let Some(ui) = ui_for_resume.borrow().upgrade()
            {
                ui.invoke_cancel_press();
                state.borrow_mut().switcher.home_visit_noted = false;
                if !ui.get_submitted() {
                    ui.set_launching(false);
                }
                if ui.get_closing() {
                    reveal_timer.stop();
                    resume.close_revealed.set(false);
                    let mut s = state.borrow_mut();
                    // Transient Pause before the close animation ever became visible:
                    // preserve the package so the immediate Resume still animates it.
                    if let Some(hold) = s.return_hold.take()
                        && !hold.revealed
                    {
                        s.launched_app = Some(hold.package);
                    }
                    s.finish_close(&ui);
                }
            }
            if matches!(event, PollEvent::Main(MainEvent::TerminateWindow { .. }))
                && let Some(ui) = ui_for_resume.borrow().upgrade()
            {
                resume.detached(&ui, &state.borrow().android);
            }
            if matches!(event, PollEvent::Main(MainEvent::Stop)) {
                if let Some(ui) = ui_for_resume.borrow().upgrade() {
                    reveal_timer.stop();
                    resume.close_revealed.set(false);
                    ui.invoke_cancel_press();
                    let mut state = state.borrow_mut();
                    state.switcher.home_visit_noted = false;
                    state.return_hold = None;
                    ui.set_launching(false);
                    ui.set_closing(false);
                    if !ui.get_settings_shown() && !ui.get_settings_title().is_empty() {
                        state.settings.from_tile = false;
                        ui.set_settings_title("".into());
                        ui.set_settings_rows(ModelRc::default());
                        ui.set_prepare_menu(false);
                    }
                    state.exit_edit(&ui);
                    if state.switcher.state.is_some() || ui.get_switcher_open() {
                        state.finish_switcher_close(&ui);
                    }
                    if state.closing_folder.is_some() {
                        state.finish_folder_close(&ui);
                    }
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
                        // Keep the 4-row resident CPU icon buffers intact across Stop/Resume:
                        // detach_window() already frees 100% of GPU VRAM, and retaining the
                        // ~2 MiB CPU buffers avoids re-decoding APKs and mid-scroll grid
                        // invalidation right after returning from an app.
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
                    let mut s = state.borrow_mut();
                    s.poll_rename(&ui);
                    s.poll_switcher(&ui);
                    s.android.entrance(&ui);
                    s.refresh_quick(&ui);
                    if s.poll_return_reveal(&ui, &resume, true) {
                        reveal_timer.stop();
                    }
                }
            }
            if matches!(event, PollEvent::Main(MainEvent::Resume { .. })) {
                if let Some(ui) = ui_for_resume.borrow().upgrade() {
                    ui.invoke_cancel_press();
                    ui.set_message("".into());
                    ui.set_launching(false);
                    reveal_timer.stop();
                    resume.close_revealed.set(false);
                    state.borrow_mut().finish_close(&ui);
                    let returning_app = state.borrow().launched_app.is_some();
                    if (!state.borrow().visible || returning_app)
                        && !state.borrow().layout.entries.is_empty()
                    {
                        // Reuse CPU-side images (ES 3) or reload only the visible row (ES 2)
                        // while Android recreates the window. Defer relocalize + PackageManager
                        // until after Frame 1 / close animation completes.
                        {
                            let mut s = state.borrow_mut();
                            let was_hidden = !s.visible;
                            s.visible = true;
                            ui.set_active(true);
                            if was_hidden && !resume.es3.get() {
                                s.reload_visible_row(&ui);
                            }
                        }
                        resume.pending.set(true);
                        ui.window().request_redraw();
                    } else if !state.borrow().layout.entries.is_empty() {
                        state.borrow_mut().relocalize(&ui);
                        state.borrow_mut().refresh_async(&ui);
                    } else {
                        state.borrow_mut().relocalize(&ui);
                        state.borrow_mut().refresh(&ui);
                    }
                    state.borrow().android.entrance(&ui);
                    let opening_switcher = state.borrow_mut().poll_switcher(&ui);
                    let wait_reveal = if opening_switcher {
                        false
                    } else {
                        state.borrow_mut().begin_app_return(&ui, &resume)
                    };
                    if wait_reveal {
                        let weak = ui.as_weak();
                        let state = state.clone();
                        let resume = resume.clone();
                        let timer_stop = reveal_timer.clone();
                        reveal_timer.start(
                            slint::TimerMode::Repeated,
                            std::time::Duration::from_millis(16),
                            move || {
                                let Some(ui) = weak.upgrade() else {
                                    timer_stop.stop();
                                    return;
                                };
                                if state.borrow_mut().poll_return_reveal(&ui, &resume, false) {
                                    timer_stop.stop();
                                }
                            },
                        );
                    }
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
        static_mask(
            include_bytes!(concat!(env!("OUT_DIR"), "/menu-shadow.a8")),
            249,
            67,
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
                if let Ok(mut s) = state.try_borrow_mut() {
                    s.finish_settings_close(&ui);
                } else {
                    let weak = weak.clone();
                    let state = state.clone();
                    slint::Timer::single_shot(std::time::Duration::ZERO, move || {
                        if let Some(ui) = weak.upgrade() {
                            state.borrow_mut().finish_settings_close(&ui);
                        }
                    });
                }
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
                if ui.get_menu_progress() > 0. && !ui.get_menu_open() {
                    state.clear_menu_immediately(&ui);
                }
                if ui.get_panel() >= 0 {
                    ui.set_panel(crate::grid::panel_move(ui.get_panel(), dx, dy));
                    return;
                }
                if let Some(fid) = state.open_folder {
                    if state.folder_title_focused {
                        if dy > 0 {
                            state.folder_title_focused = false;
                            ui.set_folder_title_focused(false);
                        }
                        return;
                    }
                    let count = state
                        .layout
                        .folder_by_id(fid)
                        .map_or(0, |f| f.apps.len());
                    if count == 0 {
                        return;
                    }
                    if dy < 0
                        && state.folder_focus < FOLDER_COLUMNS
                        && !state.folder_edit_mode.active()
                    {
                        state.folder_title_focused = true;
                        ui.set_folder_title_focused(true);
                        return;
                    }
                    let start = Focus::App(state.folder_focus.min(count - 1));
                    let next = start.move_by(dx, dy, FOLDER_COLUMNS, count, false);
                    if let (Focus::App(from), Focus::App(to)) = (start, next)
                        && from != to
                    {
                        if state.folder_edit_mode.grabbed() {
                            state.relocate_folder_ui(&ui, from, to);
                            state.order_dirty = true;
                        }
                        state.folder_focus = to;
                        state.sync_folder_focus(&ui);
                    }
                    return;
                }
                if dy < 0
                    && ui.get_offer_listings()
                    && matches!(state.focus, Focus::App(_))
                    && !state.edit_mode.active()
                {
                    ui.set_offer_listings(false);
                    let _ = state.android.call(|env, activity| {
                        env.call_method(activity, "enableShelf", "()V", &[])?.v()
                    });
                    return;
                }
                let start = state.focus;
                let next = start.move_by(
                    dx,
                    dy,
                    COLUMNS,
                    state.layout.entries.len(),
                    !state.edit_mode.active(),
                );
                if start == next {
                    return;
                }
                let grabbed = state.edit_mode.grabbed();
                state.focus = match (start, next) {
                    (Focus::Profile, Focus::App(_)) => {
                        Focus::App(state.selected.min(state.layout.entries.len() - 1))
                    }
                    (Focus::App(from), Focus::App(to)) if grabbed => {
                        let Some(final_slot) = state.relocate_home_ui(&ui, from, to) else {
                            return;
                        };
                        state.order_dirty = true;
                        Focus::App(final_slot)
                    }
                    _ => next,
                };
                state.last_nav = Some(std::time::Instant::now());
                state.note_home_interaction_once();
                state.sync_focus(&ui);
            }
        }
    });
    ui.on_open_menu({
        let weak = ui.as_weak();
        let state = state.clone();
        move || {
            if let Some(ui) = weak.upgrade() {
                state.borrow_mut().open_menu(&ui);
            }
        }
    });
    ui.on_menu_choose({
        let weak = ui.as_weak();
        let state = state.clone();
        move |i| {
            if let Some(ui) = weak.upgrade() {
                state.borrow_mut().menu_choose(&ui, i as usize);
            }
        }
    });
    ui.on_menu_back({
        let weak = ui.as_weak();
        let state = state.clone();
        move || {
            if let Some(ui) = weak.upgrade() {
                state.borrow_mut().menu_back(&ui);
            }
        }
    });
    ui.on_dismiss_menu({
        let weak = ui.as_weak();
        let state = state.clone();
        move || {
            if let Some(ui) = weak.upgrade() {
                state.borrow_mut().dismiss_menu(&ui);
            }
        }
    });
    ui.on_menu_closed({
        let weak = ui.as_weak();
        let state = state.clone();
        move || {
            if let Some(ui) = weak.upgrade() {
                state.borrow_mut().finish_menu_close(&ui);
            }
        }
    });
    ui.on_close_folder({
        let weak = ui.as_weak();
        let state = state.clone();
        move || {
            if let Some(ui) = weak.upgrade() {
                state.borrow_mut().close_folder(&ui);
            }
        }
    });
    ui.on_folder_closed({
        let weak = ui.as_weak();
        let state = state.clone();
        move || {
            if let Some(ui) = weak.upgrade() {
                state.borrow_mut().finish_folder_close(&ui);
            }
        }
    });
    ui.on_rename_open_folder({
        let weak = ui.as_weak();
        let state = state.clone();
        move || {
            if let Some(ui) = weak.upgrade() {
                let s = state.borrow();
                if let Some(fid) = s.open_folder {
                    s.prompt_rename_folder(&ui, fid);
                }
            }
        }
    });
    ui.on_open_folder_app({
        let weak = ui.as_weak();
        let state = state.clone();
        move |index| {
            if let Some(ui) = weak.upgrade() {
                let mut s = state.borrow_mut();
                if s.open_folder.is_none() {
                    return;
                }
                if s.folder_edit_mode.active() {
                    if !s.folder_edit_mode.grabbed() {
                        s.folder_focus = index as usize;
                        s.sync_folder_focus(&ui);
                    }
                    s.activate(&ui);
                    return;
                }
                s.folder_focus = index as usize;
                s.sync_folder_focus(&ui);
                s.activate(&ui);
            }
        }
    });
    ui.on_poll_rename({
        let weak = ui.as_weak();
        let state = state.clone();
        move || {
            if let Some(ui) = weak.upgrade() {
                state.borrow_mut().poll_rename(&ui);
            }
        }
    });
    ui.on_switcher_move({
        let weak = ui.as_weak();
        let state = state.clone();
        move |delta| {
            if let Some(ui) = weak.upgrade() {
                state.borrow_mut().switcher_move(&ui, delta);
            }
        }
    });
    ui.on_switcher_dismiss({
        let weak = ui.as_weak();
        let state = state.clone();
        move || {
            if let Some(ui) = weak.upgrade() {
                state.borrow_mut().switcher_dismiss(&ui);
            }
        }
    });
    ui.on_switcher_activate({
        let weak = ui.as_weak();
        let state = state.clone();
        move || {
            if let Some(ui) = weak.upgrade() {
                state.borrow_mut().switcher_activate(&ui);
            }
        }
    });
    ui.on_switcher_close({
        let weak = ui.as_weak();
        let state = state.clone();
        move || {
            if let Some(ui) = weak.upgrade() {
                state.borrow_mut().close_switcher(&ui);
            }
        }
    });
    ui.on_switcher_closed({
        let weak = ui.as_weak();
        let state = state.clone();
        move || {
            if let Some(ui) = weak.upgrade() {
                state.borrow_mut().finish_switcher_close(&ui);
            }
        }
    });
    ui.on_switcher_launch_ready({
        let weak = ui.as_weak();
        let state = state.clone();
        move || {
            if let Some(ui) = weak.upgrade() {
                state.borrow_mut().switcher_launch_ready(&ui);
            }
        }
    });
    ui.on_switcher_dismiss_finished({
        let weak = ui.as_weak();
        let state = state.clone();
        move || {
            if let Some(ui) = weak.upgrade() {
                state.borrow_mut().finish_switcher_dismiss(&ui);
            }
        }
    });
    ui.on_switcher_select({
        let weak = ui.as_weak();
        let state = state.clone();
        move |idx| {
            if let Some(ui) = weak.upgrade() {
                state.borrow_mut().switcher_select(&ui, idx as usize);
            }
        }
    });
    ui.on_switcher_poll({
        let weak = ui.as_weak();
        let state = state.clone();
        move || {
            if let Some(ui) = weak.upgrade() {
                state.borrow_mut().poll_switcher(&ui);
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
                if s.open_folder.is_some() {
                    if begin {
                        s.folder_edit_mode = EditMode::Grabbed;
                        s.sync_edit(&ui);
                    } else {
                        s.exit_folder_edit(&ui);
                    }
                } else if begin {
                    if matches!(s.focus, Focus::App(_)) {
                        s.edit_mode = EditMode::Grabbed;
                        s.sync_edit(&ui);
                    }
                } else {
                    s.exit_edit(&ui);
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
                if let Ok(mut s) = state.try_borrow_mut() {
                    s.update_posters(&ui, settled);
                } else {
                    let weak = weak.clone();
                    let state = state.clone();
                    slint::Timer::single_shot(std::time::Duration::ZERO, move || {
                        if let Some(ui) = weak.upgrade() {
                            state.borrow_mut().update_posters(&ui, settled);
                        }
                    });
                }
            }
        }
    });
    ui.on_shelf_settled({
        let weak = ui.as_weak();
        let state = state.clone();
        move || {
            if let Some(ui) = weak.upgrade() {
                if let Ok(mut s) = state.try_borrow_mut() {
                    s.commit_shelf_query(&ui);
                } else {
                    let weak = weak.clone();
                    let state = state.clone();
                    slint::Timer::single_shot(std::time::Duration::ZERO, move || {
                        if let Some(ui) = weak.upgrade() {
                            state.borrow_mut().commit_shelf_query(&ui);
                        }
                    });
                }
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
                    if !s.layout.entries.is_empty() {
                        s.focus = Focus::App(s.selected.min(s.layout.entries.len() - 1));
                    }
                    s.sync_focus(&ui);
                } else if i == 1 {
                    s.open_settings(&ui, false);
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
            let Ok(mut state_guard) = state.try_borrow_mut() else {
                let weak = weak.clone();
                let state = state.clone();
                slint::Timer::single_shot(std::time::Duration::ZERO, move || {
                    if let Some(ui) = weak.upgrade() {
                        let _ = &state;
                        ui.invoke_launch_started();
                    }
                });
                return;
            };
            if let Some(app) = state_guard.focused_app() {
                let android = state_guard.android.clone();
                let package = app.package.clone();
                let activity = app.activity.clone();
                let category = app.category.clone();
                state_guard.switcher.home_visit_noted = false;
                state_guard.launched_app = Some(package.clone());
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
                state_guard.launched_app = None;
            }
            ui.set_launching(false);
            state_guard.refresh(&ui);
            ui.set_message(state_guard.android.text("error.launch").into());
        }
    });
    ui.on_activate({
        let state = state.clone();
        let ui = ui.as_weak();
        move || {
            if let Some(ui) = ui.upgrade() {
                if ui.get_menu_progress() > 0. && !ui.get_menu_open() {
                    state.borrow_mut().clear_menu_immediately(&ui);
                }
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
                if state.edit_mode.active() {
                    if !state.edit_mode.grabbed() {
                        state.focus = Focus::App(index as usize);
                        state.sync_focus(&ui);
                    }
                    state.activate(&ui);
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
                let dock_lift = ui.get_dock_lift();
                let nav_recent = state
                    .borrow()
                    .last_nav
                    .is_some_and(|t| t.elapsed() < std::time::Duration::from_millis(350));
                let busy = ui.get_launching()
                    || ui.get_closing()
                    || ui.get_switcher_animating()
                    || ui.get_folder_animating()
                    || ui.get_menu_cached()
                    || (dock_lift > 0. && dock_lift < 1.)
                    || nav_recent;
                let bits = state
                    .borrow()
                    .android
                    .call(|env, a| env.call_method(a, "pollTickStatus", "()I", &[])?.i())
                    .unwrap_or(0);
                if bits & 8 != 0 {
                    state.borrow_mut().poll_switcher(&ui);
                }
                if busy {
                    return;
                }
                let mut s = state.borrow_mut();
                if bits & 16 != 0 {
                    s.poll_rename(&ui);
                }
                if s.switcher.state.is_some() {
                    s.poll_switcher(&ui);
                }
                if bits & 2 != 0 {
                    s.android.preferences(&ui);
                    s.brand_packages = s.android.brand_backdrop_packages();
                    s.show_page(&ui, ui.get_setting_index());
                    s.sync_focus_inner(&ui, true);
                } else if bits & 1 != 0 {
                    s.brand_packages = s.android.brand_backdrop_packages();
                    let pkg = ui.get_brand_package().to_string();
                    if !pkg.is_empty() {
                        let available = s.brand_packages.contains(&pkg);
                        if ui.get_brand_available() != available {
                            ui.set_brand_available(available);
                        }
                    }
                    ui.set_check_wall(true);
                    ui.window().request_redraw();
                }
                if bits & 4 != 0 {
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
                if state.edit_mode.active() {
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
