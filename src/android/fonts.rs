use std::os::fd::AsRawFd;
use std::sync::Arc;

use slint::fontique_08::fontique::{self, Blob, FallbackKey, FamilyId, Script};

// Haier's fonts.xml lists CJK and Arabic fallbacks by file name only.
// Fontique maps Android fallbacks solely from postScriptName, so those
// families never enter the script fallback lists and the UI shows tofu.

struct MmapFile {
    ptr: *const u8,
    len: usize,
}

// SAFETY: The mapping is PROT_READ | MAP_PRIVATE and immutable for its lifetime.
unsafe impl Send for MmapFile {}
unsafe impl Sync for MmapFile {}

impl MmapFile {
    fn open(path: &str) -> Option<Self> {
        let file = std::fs::File::open(path).ok()?;
        let len = usize::try_from(file.metadata().ok()?.len()).ok()?;
        if len == 0 {
            return None;
        }
        // SAFETY: Valid file descriptor, non-zero length, read-only private mapping.
        let ptr = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ,
                libc::MAP_PRIVATE,
                file.as_raw_fd(),
                0,
            )
        };
        if ptr == libc::MAP_FAILED {
            return None;
        }
        Some(Self {
            ptr: ptr.cast(),
            len,
        })
    }
}

impl AsRef<[u8]> for MmapFile {
    fn as_ref(&self) -> &[u8] {
        // SAFETY: ptr is valid for len bytes until Drop unmaps it.
        unsafe { std::slice::from_raw_parts(self.ptr, self.len) }
    }
}

impl Drop for MmapFile {
    fn drop(&mut self) {
        // SAFETY: ptr and len came directly from a successful mmap call.
        unsafe {
            libc::munmap(self.ptr as *mut libc::c_void, self.len);
        }
    }
}

fn android_root() -> String {
    std::env::var("ANDROID_ROOT").unwrap_or_else(|_| "/system".into())
}

fn family(
    collection: &mut fontique::Collection,
    names: &[&str],
    relative: &'static str,
) -> Option<FamilyId> {
    for name in names {
        if let Some(id) = collection.family_id(name) {
            return Some(id);
        }
    }
    // A TTC can contain several families. Probe each file once per UI thread,
    // including devices where only a subset of the regional names exists.
    thread_local! {
        static TRIED: std::cell::RefCell<std::collections::HashSet<&'static str>> = Default::default();
    }
    if !TRIED.with(|files| files.borrow_mut().insert(relative)) {
        return None;
    }
    let path = format!("{}/{relative}", android_root());
    let mapped = MmapFile::open(&path)?;
    collection.register_fonts(Blob::new(Arc::new(mapped)), None);
    names.iter().find_map(|name| collection.family_id(name))
}

fn cjk_families(collection: &mut fontique::Collection) -> [Option<FamilyId>; 5] {
    [
        family(
            collection,
            &["Noto Sans CJK SC", "Noto Sans SC"],
            "fonts/NotoSansCJK-Regular.ttc",
        ),
        family(
            collection,
            &["Noto Sans CJK TC", "Noto Sans TC"],
            "fonts/NotoSansCJK-Regular.ttc",
        ),
        family(
            collection,
            &["Noto Sans CJK HK", "Noto Sans HK"],
            "fonts/NotoSansCJK-Regular.ttc",
        ),
        family(
            collection,
            &["Noto Sans CJK JP", "Noto Sans JP"],
            "fonts/NotoSansCJK-Regular.ttc",
        ),
        family(
            collection,
            &["Noto Sans CJK KR", "Noto Sans KR"],
            "fonts/NotoSansCJK-Regular.ttc",
        ),
    ]
}

fn arabic_family(collection: &mut fontique::Collection) -> Option<FamilyId> {
    family(
        collection,
        &[
            "Noto Naskh Arabic UI",
            "Noto Naskh Arabic",
            "Noto Sans Arabic",
        ],
        "fonts/NotoNaskhArabicUI-Regular.ttf",
    )
    .or_else(|| {
        family(
            collection,
            &["Noto Naskh Arabic", "Noto Sans Arabic"],
            "fonts/NotoNaskhArabic-Regular.ttf",
        )
    })
}

fn set_script(collection: &mut fontique::Collection, script: Script, ids: &[FamilyId]) {
    if ids.is_empty() {
        return;
    }
    collection.set_fallbacks(FallbackKey::new(script, None), ids.iter().copied());
}

fn apply_cjk(collection: &mut fontique::Collection, traditional: bool) {
    let [sc, tc, hk, jp, kr] = cjk_families(collection);
    let mut han = Vec::new();
    let order = if traditional {
        [tc, hk, sc, jp, kr]
    } else {
        [sc, tc, hk, jp, kr]
    };
    for id in order.into_iter().flatten() {
        if !han.contains(&id) {
            han.push(id);
        }
    }
    if han.is_empty() {
        eprintln!("altvOS fonts: no CJK fallback on this device");
    } else {
        set_script(collection, Script::from_bytes(*b"Hani"), &han);
        set_script(collection, Script::from_bytes(*b"Hans"), &han);
        set_script(collection, Script::from_bytes(*b"Hant"), &han);
        set_script(collection, Script::from_bytes(*b"Bopo"), &han);
    }
}

fn apply_arabic(collection: &mut fontique::Collection) {
    if let Some(id) = arabic_family(collection) {
        set_script(collection, Script::from_bytes(*b"Arab"), &[id]);
    } else {
        eprintln!("altvOS fonts: no Arabic fallback on this device");
    }
}

pub(super) fn apply(code: &str) {
    match code {
        "zh-Hans" | "zh-Hant" => {
            let mut collection = slint::fontique_08::shared_collection();
            apply_cjk(&mut collection, code == "zh-Hant");
        }
        "ar" => {
            let mut collection = slint::fontique_08::shared_collection();
            apply_arabic(&mut collection);
        }
        _ => {}
    }
}

pub(super) fn ensure_language_picker(code: &str) {
    let mut collection = slint::fontique_08::shared_collection();
    apply_cjk(&mut collection, code == "zh-Hant");
    apply_arabic(&mut collection);
}
