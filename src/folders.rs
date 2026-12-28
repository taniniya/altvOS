//! Home screen folders, backwards-compatible order serialization, and Dock invariants.
//!
//! Order format (one entry per line):
//! - `<package>`                           visible standalone app
//! - `!<package>`                          hidden app (keeps its slot)
//! - `@<id>\t<name>\t<pkg1>,<pkg2>,...`    folder containing ordered packages
//!
//! Neither `!` nor `@` can start a valid Android package name.
use std::collections::{BTreeMap, HashMap, HashSet};

use crate::grid::relocate;

pub(crate) struct Folder<T> {
    pub id: u64,
    pub name: String,
    pub apps: Vec<T>,
}

pub(crate) enum Entry<T> {
    App(T),
    Folder(Folder<T>),
}

impl<T> Entry<T> {
    pub fn is_folder(&self) -> bool {
        matches!(self, Self::Folder(_))
    }

    pub fn as_app(&self) -> Option<&T> {
        match self {
            Self::App(app) => Some(app),
            Self::Folder(_) => None,
        }
    }

    pub fn as_app_mut(&mut self) -> Option<&mut T> {
        match self {
            Self::App(app) => Some(app),
            Self::Folder(_) => None,
        }
    }

    pub fn as_folder(&self) -> Option<&Folder<T>> {
        match self {
            Self::Folder(folder) => Some(folder),
            Self::App(_) => None,
        }
    }

    pub fn as_folder_mut(&mut self) -> Option<&mut Folder<T>> {
        match self {
            Self::Folder(folder) => Some(folder),
            Self::App(_) => None,
        }
    }
}

pub(crate) struct Layout<T> {
    pub entries: Vec<Entry<T>>,
    hidden: BTreeMap<usize, T>,
    next_id: u64,
}

fn sanitize_name(name: &str) -> String {
    name.replace(['\t', '\r', '\n'], " ").trim().to_string()
}

enum SavedLine<'a> {
    App(&'a str),
    Hidden(&'a str),
    Folder {
        id: u64,
        name: &'a str,
        packages: Vec<&'a str>,
    },
}

fn parse_line(line: &str) -> Option<SavedLine<'_>> {
    if line.is_empty() {
        return None;
    }
    if let Some(pkg) = line.strip_prefix('!') {
        return (!pkg.is_empty()).then_some(SavedLine::Hidden(pkg));
    }
    if let Some(rest) = line.strip_prefix('@') {
        let mut parts = rest.splitn(3, '\t');
        let id = parts.next()?.parse::<u64>().ok()?;
        let name = parts.next()?;
        let list = parts.next().unwrap_or("");
        let packages = list.split(',').filter(|s| !s.is_empty()).collect();
        return Some(SavedLine::Folder { id, name, packages });
    }
    Some(SavedLine::App(line))
}

impl<T> Layout<T> {
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
            hidden: BTreeMap::new(),
            next_id: 1,
        }
    }

    pub fn split(
        apps: Vec<T>,
        order: &str,
        columns: usize,
        default_dock_pkg: Option<&str>,
        package: impl Fn(&T) -> &str,
    ) -> Self {
        let mut by_pkg: HashMap<String, T> = HashMap::with_capacity(apps.len());
        let mut sorted_keys: Vec<String> = Vec::with_capacity(apps.len());
        for app in apps {
            let key = package(&app).to_owned();
            if !by_pkg.contains_key(&key) {
                sorted_keys.push(key.clone());
                by_pkg.insert(key, app);
            }
        }

        let mut entries: Vec<Entry<T>> = Vec::new();
        let mut hidden: BTreeMap<usize, T> = BTreeMap::new();
        let mut seen_in_order: HashSet<String> = HashSet::new();
        let mut max_id = 0u64;
        let mut slot = 0usize;

        for raw in order.lines() {
            let Some(parsed) = parse_line(raw) else {
                continue;
            };
            match parsed {
                SavedLine::App(pkg) => {
                    seen_in_order.insert(pkg.to_owned());
                    if let Some(app) = by_pkg.remove(pkg) {
                        entries.push(Entry::App(app));
                        slot += 1;
                    }
                }
                SavedLine::Hidden(pkg) => {
                    seen_in_order.insert(pkg.to_owned());
                    if let Some(app) = by_pkg.remove(pkg) {
                        hidden.insert(slot, app);
                        slot += 1;
                    }
                }
                SavedLine::Folder { id, name, packages } => {
                    max_id = max_id.max(id);
                    let mut folder_apps = Vec::new();
                    for pkg in packages {
                        seen_in_order.insert(pkg.to_owned());
                        if let Some(app) = by_pkg.remove(pkg) {
                            folder_apps.push(app);
                        }
                    }
                    if !folder_apps.is_empty() {
                        entries.push(Entry::Folder(Folder {
                            id,
                            name: sanitize_name(name),
                            apps: folder_apps,
                        }));
                        slot += 1;
                    }
                }
            }
        }

        for key in sorted_keys {
            if let Some(app) = by_pkg.remove(&key) {
                entries.push(Entry::App(app));
            }
        }

        if let Some(special) = default_dock_pkg
            && !seen_in_order.contains(special)
            && let Some(pos) = entries
                .iter()
                .position(|e| e.as_app().is_some_and(|a| package(a) == special))
        {
            let tile = entries.remove(pos);
            let target = entries.len().min(columns.saturating_sub(1));
            entries.insert(target, tile);
        }

        enforce_dock_invariant(&mut entries, columns);

        Self {
            entries,
            hidden,
            next_id: max_id + 1,
        }
    }

    pub fn serialize(&self, package: impl Fn(&T) -> &str) -> String {
        let mut result = String::new();
        let mut entries = self.entries.iter();
        let total = self.entries.len() + self.hidden.len();
        for slot in 0..total {
            if slot > 0 {
                result.push('\n');
            }
            if let Some(app) = self.hidden.get(&slot) {
                result.push('!');
                result.push_str(package(app));
            } else if let Some(entry) = entries.next() {
                match entry {
                    Entry::App(app) => result.push_str(package(app)),
                    Entry::Folder(folder) => {
                        result.push('@');
                        result.push_str(&folder.id.to_string());
                        result.push('\t');
                        result.push_str(&sanitize_name(&folder.name));
                        result.push('\t');
                        for (i, app) in folder.apps.iter().enumerate() {
                            if i > 0 {
                                result.push(',');
                            }
                            result.push_str(package(app));
                        }
                    }
                }
            }
        }
        result
    }

    pub fn hidden_items(&self) -> impl ExactSizeIterator<Item = &T> {
        self.hidden.values()
    }

    pub fn hidden_items_mut(&mut self) -> impl Iterator<Item = &mut T> {
        self.hidden.values_mut()
    }

    pub fn folders(&self) -> impl Iterator<Item = (usize, &Folder<T>)> {
        self.entries
            .iter()
            .enumerate()
            .filter_map(|(i, e)| e.as_folder().map(|f| (i, f)))
    }

    pub fn folder_index(&self, folder_id: u64) -> Option<usize> {
        self.entries
            .iter()
            .position(|e| e.as_folder().is_some_and(|f| f.id == folder_id))
    }

    pub fn folder_by_id(&self, folder_id: u64) -> Option<&Folder<T>> {
        self.entries
            .iter()
            .find_map(|e| e.as_folder().filter(|f| f.id == folder_id))
    }

    pub fn folder_by_id_mut(&mut self, folder_id: u64) -> Option<&mut Folder<T>> {
        self.entries
            .iter_mut()
            .find_map(|e| e.as_folder_mut().filter(|f| f.id == folder_id))
    }

    /// Relocate a Home screen entry while preserving the Dock invariant
    /// (folders are never allowed in slots `0..columns`).
    /// Returns the new index of the moved item, or `None` if the move is forbidden.
    pub fn relocate_home(&mut self, from: usize, to: usize, columns: usize) -> Option<usize> {
        if from >= self.entries.len() || to >= self.entries.len() || from == to {
            return None;
        }
        if self.entries[from].is_folder() && to < columns {
            return None;
        }
        relocate(&mut self.entries, from, to);
        // Ensure moving a Dock app down past a folder at slot `columns` never pulls
        // that folder into the Dock row.
        let mut tracked = to;
        let mut i = 0;
        while i < columns.min(self.entries.len()) {
            if self.entries[i].is_folder() {
                if let Some(app_pos) = self.entries[columns..]
                    .iter()
                    .position(|e| !e.is_folder())
                    .map(|off| columns + off)
                {
                    let folder = self.entries.remove(i);
                    let app = self.entries.remove(app_pos - 1);
                    self.entries.insert(i, app);
                    self.entries.insert(columns.min(self.entries.len()), folder);
                    // Update tracked index for the moved item.
                    if tracked == app_pos {
                        tracked = i;
                    } else if tracked >= columns && tracked < app_pos {
                        tracked += 1;
                    }
                    continue;
                } else {
                    break;
                }
            }
            i += 1;
        }
        Some(tracked)
    }

    /// Create a new folder containing the standalone app at `app_slot`.
    /// Returns `(folder_id, folder_slot)` on success.
    pub fn create_folder_from_home(
        &mut self,
        app_slot: usize,
        name: String,
        columns: usize,
    ) -> Option<(u64, usize)> {
        if app_slot >= self.entries.len() || self.entries[app_slot].is_folder() {
            return None;
        }
        let Entry::App(app) = self.entries.remove(app_slot) else {
            return None;
        };
        let id = self.next_id;
        self.next_id += 1;
        let folder = Entry::Folder(Folder {
            id,
            name: sanitize_name(&name),
            apps: vec![app],
        });
        let insert_at = if app_slot < columns {
            columns.min(self.entries.len())
        } else {
            app_slot.min(self.entries.len())
        };
        self.entries.insert(insert_at, folder);
        enforce_dock_invariant(&mut self.entries, columns);
        let final_slot = self.folder_index(id)?;
        Some((id, final_slot))
    }

    /// Move a standalone app at `app_slot` into an existing folder with `target_folder_id`.
    /// Returns the new folder slot on success.
    pub fn move_home_app_to_folder(
        &mut self,
        app_slot: usize,
        target_folder_id: u64,
        columns: usize,
    ) -> Option<usize> {
        if app_slot >= self.entries.len() || self.entries[app_slot].is_folder() {
            return None;
        }
        if self.folder_index(target_folder_id).is_none() {
            return None;
        }
        let Entry::App(app) = self.entries.remove(app_slot) else {
            return None;
        };
        let folder_slot = self.folder_index(target_folder_id)?;
        if let Some(folder) = self.entries[folder_slot].as_folder_mut() {
            folder.apps.push(app);
        }
        enforce_dock_invariant(&mut self.entries, columns);
        self.folder_index(target_folder_id)
    }

    /// Move an app inside `folder_id` at `app_index` out onto the Home screen.
    /// Dissolves the folder automatically if it becomes empty.
    /// Returns `(inserted_home_slot, folder_dissolved)`.
    pub fn move_folder_app_to_home(
        &mut self,
        folder_id: u64,
        app_index: usize,
        columns: usize,
    ) -> Option<(usize, bool)> {
        let folder_slot = self.folder_index(folder_id)?;
        let (app, empty) = {
            let folder = self.entries[folder_slot].as_folder_mut()?;
            if app_index >= folder.apps.len() {
                return None;
            }
            let app = folder.apps.remove(app_index);
            (app, folder.apps.is_empty())
        };
        let insert_at = if empty {
            self.entries.remove(folder_slot);
            folder_slot.min(self.entries.len())
        } else {
            (folder_slot + 1).min(self.entries.len())
        };
        self.entries.insert(insert_at, Entry::App(app));
        enforce_dock_invariant(&mut self.entries, columns);
        Some((insert_at, empty))
    }

    /// Move an app inside `src_folder_id` at `app_index` into `dst_folder_id` (existing).
    /// Dissolves `src_folder_id` if it becomes empty. Returns `src_dissolved`.
    pub fn move_folder_app_to_folder(
        &mut self,
        src_folder_id: u64,
        app_index: usize,
        dst_folder_id: u64,
    ) -> Option<bool> {
        if src_folder_id == dst_folder_id {
            return None;
        }
        let src_slot = self.folder_index(src_folder_id)?;
        if self.folder_index(dst_folder_id).is_none() {
            return None;
        }
        let (app, empty) = {
            let folder = self.entries[src_slot].as_folder_mut()?;
            if app_index >= folder.apps.len() {
                return None;
            }
            let app = folder.apps.remove(app_index);
            (app, folder.apps.is_empty())
        };
        if empty {
            self.entries.remove(src_slot);
        }
        let dst_slot = self.folder_index(dst_folder_id)?;
        self.entries[dst_slot].as_folder_mut()?.apps.push(app);
        Some(empty)
    }

    /// Move an app inside `src_folder_id` at `app_index` into a brand-new folder.
    /// Dissolves `src_folder_id` if empty. Returns `(new_folder_id, src_dissolved)`.
    pub fn move_folder_app_to_new_folder(
        &mut self,
        src_folder_id: u64,
        app_index: usize,
        name: String,
        columns: usize,
    ) -> Option<(u64, bool)> {
        let src_slot = self.folder_index(src_folder_id)?;
        let (app, empty) = {
            let folder = self.entries[src_slot].as_folder_mut()?;
            if app_index >= folder.apps.len() {
                return None;
            }
            let app = folder.apps.remove(app_index);
            (app, folder.apps.is_empty())
        };
        let insert_at = if empty {
            self.entries.remove(src_slot);
            src_slot.min(self.entries.len())
        } else {
            (src_slot + 1).min(self.entries.len())
        };
        let id = self.next_id;
        self.next_id += 1;
        self.entries.insert(
            insert_at,
            Entry::Folder(Folder {
                id,
                name: sanitize_name(&name),
                apps: vec![app],
            }),
        );
        enforce_dock_invariant(&mut self.entries, columns);
        Some((id, empty))
    }

    /// Dissolve a folder, placing all of its apps onto the Home screen at the folder's slot.
    pub fn ungroup_folder(&mut self, folder_id: u64, columns: usize) -> Option<usize> {
        let slot = self.folder_index(folder_id)?;
        let Entry::Folder(folder) = self.entries.remove(slot) else {
            return None;
        };
        for (offset, app) in folder.apps.into_iter().enumerate() {
            self.entries.insert(slot + offset, Entry::App(app));
        }
        enforce_dock_invariant(&mut self.entries, columns);
        Some(slot.min(self.entries.len().saturating_sub(1)))
    }

    pub fn rename_folder(&mut self, folder_id: u64, new_name: &str) -> bool {
        let cleaned = sanitize_name(new_name);
        if cleaned.is_empty() {
            return false;
        }
        let Some(folder) = self.folder_by_id_mut(folder_id) else {
            return false;
        };
        folder.name = cleaned;
        true
    }

    /// Hide a standalone app at `index` on the Home screen.
    /// Returns the index in the hidden list.
    pub fn hide_home_app(&mut self, index: usize, columns: usize) -> Option<usize> {
        if index >= self.entries.len() || self.entries[index].is_folder() {
            return None;
        }
        let Entry::App(app) = self.entries.remove(index) else {
            return None;
        };
        let hidden_idx = self.insert_hidden(index, app);
        enforce_dock_invariant(&mut self.entries, columns);
        Some(hidden_idx)
    }

    /// Hide an app inside `folder_id` at `app_index`.
    /// Returns `(hidden_index, folder_dissolved)`.
    pub fn hide_folder_app(&mut self, folder_id: u64, app_index: usize) -> Option<(usize, bool)> {
        let folder_slot = self.folder_index(folder_id)?;
        let (app, empty) = {
            let folder = self.entries[folder_slot].as_folder_mut()?;
            if app_index >= folder.apps.len() {
                return None;
            }
            let app = folder.apps.remove(app_index);
            (app, folder.apps.is_empty())
        };
        if empty {
            self.entries.remove(folder_slot);
        }
        let hidden_idx = self.insert_hidden(folder_slot, app);
        Some((hidden_idx, empty))
    }

    fn insert_hidden(&mut self, visible_index: usize, app: T) -> usize {
        let mut slot = visible_index;
        for &reserved in self.hidden.keys() {
            if reserved > slot {
                break;
            }
            slot += 1;
        }
        self.hidden.insert(slot, app);
        slot - visible_index
    }

    pub fn restore_hidden(&mut self, index: usize, columns: usize) -> Option<usize> {
        let slot = *self.hidden.keys().nth(index)?;
        let position = (slot - index).min(self.entries.len());
        let app = self.hidden.remove(&slot)?;
        self.entries.insert(position, Entry::App(app));
        enforce_dock_invariant(&mut self.entries, columns);
        Some(position)
    }
}

fn enforce_dock_invariant<T>(entries: &mut Vec<Entry<T>>, columns: usize) {
    let mut displaced = Vec::new();
    let mut i = 0;
    while i < columns.min(entries.len()) {
        if entries[i].is_folder() {
            displaced.push(entries.remove(i));
        } else {
            i += 1;
        }
    }
    if !displaced.is_empty() {
        let insert_at = columns.min(entries.len());
        for (offset, folder) in displaced.into_iter().enumerate() {
            entries.insert(insert_at + offset, folder);
        }
    }
}

pub(crate) const BACKDROP_W: u32 = 64;
pub(crate) const BACKDROP_H: u32 = 36;

/// Synthesize a lightweight 64×36 Gaussian-blurred snapshot of the Home Screen grid
/// (9 KB RAM, < 0.2 ms CPU) so open tvOS 27 folders show real blurred icon bokeh
/// shining through their translucent Liquid Glass surface and top title capsule.
pub(crate) fn render_folder_backdrop(
    tiles: &[(usize, [u8; 3], bool)],
    focused_row: usize,
    base_top: [u8; 3],
    base_bottom: [u8; 3],
    light: bool,
) -> Vec<u8> {
    const W: usize = BACKDROP_W as usize;
    const H: usize = BACKDROP_H as usize;
    let mut buf = vec![[0f32; 3]; W * H];

    for y in 0..H {
        let ty = y as f32 / (H - 1) as f32;
        for x in 0..W {
            let tx = x as f32 / (W - 1) as f32;
            let mix = (ty * 0.7 + tx * 0.3).clamp(0.0, 1.0);
            let mut c = [0f32; 3];
            for ch in 0..3 {
                let b = base_top[ch] as f32 * (1.0 - mix) + base_bottom[ch] as f32 * mix;
                c[ch] = if light {
                    (b * 0.72 + 228.0 * 0.28).clamp(0.0, 255.0)
                } else {
                    (b * 0.65 + 48.0 * 0.35).clamp(0.0, 255.0)
                };
            }
            buf[y * W + x] = c;
        }
    }

    let grid_top = if focused_row == 0 {
        1080.0 - 256.0
    } else {
        100.0 - 260.0 * focused_row.saturating_sub(2) as f32
    };
    let pitch = if focused_row == 0 { 230.0 } else { 260.0 };
    let scale = 1.0 / 30.0; // 1920x1080 -> 64x36

    // Soft luminous Dock glass strip behind row 0.
    let dy0 = ((grid_top - 40.0) * scale).floor() as isize;
    let dy1 = ((grid_top + 190.0) * scale).ceil() as isize;
    let dock_tint = if light { 244.0 } else { 188.0 };
    for y in dy0.max(0)..dy1.min(H as isize) {
        for x in 2..(W - 2) {
            let p = &mut buf[y as usize * W + x];
            for c in p.iter_mut() {
                *c = *c * 0.78 + dock_tint * 0.22;
            }
        }
    }

    // Paint each visible tile's color rectangle at its screen position.
    for &(slot, rgb, is_folder) in tiles {
        let col = (slot % 6) as f32;
        let row = (slot / 6) as f32;
        let px0 = 90.0 + col * 298.0;
        let py0 = grid_top + row * pitch;
        let x0 = (px0 * scale).floor() as isize;
        let y0 = (py0 * scale).floor() as isize;
        let x1 = ((px0 + 250.0) * scale).ceil() as isize;
        let y1 = ((py0 + 150.0) * scale).ceil() as isize;
        if x1 <= 0 || x0 >= W as isize || y1 <= 0 || y0 >= H as isize {
            continue;
        }
        let color = if is_folder {
            [176.0, 182.0, 194.0]
        } else {
            // Gently boost vibrancy so dark/muted averages still produce lively bokeh.
            let r = rgb[0] as f32;
            let g = rgb[1] as f32;
            let b = rgb[2] as f32;
            let avg = (r + g + b) / 3.0;
            let boost = |v: f32| ((avg + (v - avg) * 1.25) * 1.08 + 14.0).clamp(0.0, 255.0);
            [boost(r), boost(g), boost(b)]
        };
        let alpha = 0.86;
        for y in y0.max(0)..y1.min(H as isize) {
            for x in x0.max(0)..x1.min(W as isize) {
                let p = &mut buf[y as usize * W + x as usize];
                for ch in 0..3 {
                    p[ch] = p[ch] * (1.0 - alpha) + color[ch] * alpha;
                }
            }
        }
    }

    // 3-pass separable box blur (radius 3) -> smooth wide Gaussian bokeh.
    let mut tmp = vec![[0f32; 3]; W * H];
    const R: isize = 3;
    const INV: f32 = 1.0 / (2 * R + 1) as f32;
    for _ in 0..3 {
        for y in 0..H {
            for x in 0..W {
                let mut sum = [0f32; 3];
                for d in -R..=R {
                    let sx = (x as isize + d).clamp(0, (W - 1) as isize) as usize;
                    let s = buf[y * W + sx];
                    sum[0] += s[0];
                    sum[1] += s[1];
                    sum[2] += s[2];
                }
                tmp[y * W + x] = [sum[0] * INV, sum[1] * INV, sum[2] * INV];
            }
        }
        for y in 0..H {
            for x in 0..W {
                let mut sum = [0f32; 3];
                for d in -R..=R {
                    let sy = (y as isize + d).clamp(0, (H - 1) as isize) as usize;
                    let s = tmp[sy * W + x];
                    sum[0] += s[0];
                    sum[1] += s[1];
                    sum[2] += s[2];
                }
                buf[y * W + x] = [sum[0] * INV, sum[1] * INV, sum[2] * INV];
            }
        }
    }

    // Bake the subtle 14% atmospheric veil directly into the 64×36 texture so
    // the GPU draws only one fullscreen quad instead of two alpha-blended passes.
    let (veil_r, veil_g, veil_b) = if light {
        (242.0f32, 244.0f32, 250.0f32)
    } else {
        (13.0f32, 16.0f32, 24.0f32)
    };
    const VEIL: f32 = 0.14;
    let mut rgba = Vec::with_capacity(W * H * 4);
    for [r, g, b] in buf {
        let rr = r * (1.0 - VEIL) + veil_r * VEIL;
        let gg = g * (1.0 - VEIL) + veil_g * VEIL;
        let bb = b * (1.0 - VEIL) + veil_b * VEIL;
        rgba.push(rr.round().clamp(0.0, 255.0) as u8);
        rgba.push(gg.round().clamp(0.0, 255.0) as u8);
        rgba.push(bb.round().clamp(0.0, 255.0) as u8);
        rgba.push(255);
    }
    rgba
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(layout: &Layout<&'static str>) -> Vec<String> {
        layout
            .entries
            .iter()
            .map(|e| match e {
                Entry::App(a) => (*a).to_string(),
                Entry::Folder(f) => format!("@{}[{}]:{}", f.id, f.name, f.apps.join(",")),
            })
            .collect()
    }

    #[test]
    fn migrates_legacy_flat_order_and_hidden_apps() {
        let layout = Layout::split(vec!["a", "b", "c", "d"], "b\n!a\nd\nc", 6, None, |s| *s);
        assert_eq!(names(&layout), vec!["b", "d", "c"]);
        assert_eq!(layout.serialize(|s| *s), "b\n!a\nd\nc");
    }

    #[test]
    fn creates_folder_from_dock_places_below_dock_and_persists() {
        let apps = vec!["a", "b", "c", "d", "e", "f", "g", "h"];
        let mut layout = Layout::split(apps.clone(), "", 6, None, |s| *s);
        let (fid, slot) = layout
            .create_folder_from_home(1, "Media".into(), 6)
            .unwrap();
        assert_eq!(slot, 6);
        assert!(layout.entries[..6].iter().all(|e| !e.is_folder()));
        assert_eq!(
            names(&layout),
            vec!["a", "c", "d", "e", "f", "g", "@1[Media]:b", "h"]
        );

        let saved = layout.serialize(|s| *s);
        let reloaded = Layout::split(apps, &saved, 6, None, |s| *s);
        assert_eq!(names(&reloaded), names(&layout));
        assert_eq!(reloaded.folder_index(fid), Some(6));
    }

    #[test]
    fn dragging_dock_app_down_never_pulls_folder_into_dock() {
        let apps = vec!["a", "b", "c", "d", "e", "f", "g", "h"];
        let mut layout = Layout::split(apps, "", 6, None, |s| *s);
        let (fid, _) = layout
            .create_folder_from_home(6, "Games".into(), 6)
            .unwrap();
        // Now slots 0..6 are a..f, slot 6 is @1[Games]:g, slot 7 is h.
        // Moving folder into Dock must be refused.
        assert_eq!(layout.relocate_home(6, 5, 6), None);
        // Moving Dock app `a` (slot 0) down to slot 6 must NOT pull folder into slot 5!
        let moved = layout.relocate_home(0, 6, 6);
        assert!(moved.is_some());
        assert!(layout.entries[..6].iter().all(|e| !e.is_folder()));
        assert!(layout.folder_index(fid).unwrap() >= 6);
    }

    #[test]
    fn move_between_folders_rename_ungroup_and_auto_dissolve() {
        let apps = vec!["a", "b", "c", "d", "e", "f", "g", "h", "i"];
        let mut layout = Layout::split(apps.clone(), "", 6, None, |s| *s);
        let (f1, _) = layout
            .create_folder_from_home(6, "One".into(), 6)
            .unwrap();
        assert!(layout.move_home_app_to_folder(7, f1, 6).is_some());
        assert!(layout.rename_folder(f1, "Streaming\t\nApps"));
        assert_eq!(layout.folder_by_id(f1).unwrap().name, "Streaming  Apps");

        // Move one app to a new folder, then the last app out to home -> f1 auto-dissolves.
        let (f2, dissolved) = layout
            .move_folder_app_to_new_folder(f1, 0, "Two".into(), 6)
            .unwrap();
        assert!(!dissolved);
        let (_, dissolved2) = layout.move_folder_app_to_home(f1, 0, 6).unwrap();
        assert!(dissolved2);
        assert!(layout.folder_by_id(f1).is_none());

        // Ungroup f2 restores its app onto Home.
        assert!(layout.ungroup_folder(f2, 6).is_some());
        assert!(layout.folder_by_id(f2).is_none());
        assert_eq!(layout.entries.len(), 9);
    }

    #[test]
    fn uninstalled_apps_dissolve_empty_folder_on_reload() {
        let saved = "a\nb\nc\nd\ne\nf\n@3\tGames\tx,y\ng";
        let layout = Layout::split(vec!["a", "b", "c", "d", "e", "f", "g"], saved, 6, None, |s| *s);
        assert_eq!(names(&layout), vec!["a", "b", "c", "d", "e", "f", "g"]);
        assert_eq!(layout.next_id, 4);
    }

    #[test]
    fn hide_inside_folder_dissolves_empty_folder_and_restores() {
        let apps = vec!["a", "b", "c", "d", "e", "f", "g"];
        let mut layout = Layout::split(apps, "", 6, None, |s| *s);
        let (f1, _) = layout
            .create_folder_from_home(6, "Tools".into(), 6)
            .unwrap();
        let (hidden_idx, dissolved) = layout.hide_folder_app(f1, 0).unwrap();
        assert!(dissolved);
        assert_eq!(hidden_idx, 0);
        assert_eq!(layout.hidden_items().len(), 1);
        assert!(layout.restore_hidden(0, 6).is_some());
        assert_eq!(layout.entries.len(), 7);
    }

    #[test]
    fn move_between_existing_folders_and_hide_home_app() {
        let mut empty_layout: Layout<&'static str> = Layout::new();
        assert!(empty_layout.entries.is_empty());
        assert_eq!(empty_layout.hidden_items_mut().count(), 0);
        let apps = vec!["a", "b", "c", "d", "e", "f", "g", "h", "i"];
        let mut layout = Layout::split(apps, "", 6, None, |s| *s);
        let (f1, _) = layout.create_folder_from_home(6, "F1".into(), 6).unwrap();
        let (f2, _) = layout.create_folder_from_home(7, "F2".into(), 6).unwrap();
        assert_eq!(layout.folders().count(), 2);
        assert_eq!(layout.move_folder_app_to_folder(f1, 0, f2), Some(true));
        assert!(layout.folder_by_id(f1).is_none());
        assert_eq!(layout.folder_by_id(f2).unwrap().apps, vec!["h", "g"]);
        assert!(layout.entries[0].as_app_mut().is_some());
        assert_eq!(layout.hide_home_app(0, 6), Some(0));
        assert!(layout.entries[..6].iter().all(|e| !e.is_folder()));
    }

    #[test]
    fn folder_backdrop_generates_blurred_rgba_with_tile_colors() {
        let tiles = vec![
            (0, [240, 30, 30], false),
            (6, [30, 120, 240], false),
            (7, [160, 160, 160], true),
        ];
        let rgba = render_folder_backdrop(&tiles, 1, [30, 35, 45], [16, 18, 24], false);
        assert_eq!(rgba.len(), (BACKDROP_W * BACKDROP_H * 4) as usize);
        // Top-left area near slot 0 should be reddish, row 1 left near slot 6 bluish.
        let top_left = &rgba[(5 * BACKDROP_W as usize + 6) * 4..];
        let mid_left = &rgba[(15 * BACKDROP_W as usize + 6) * 4..];
        assert!(top_left[0] > top_left[2]);
        assert!(mid_left[2] > mid_left[0]);
        assert_eq!(top_left[3], 255);
    }
}
