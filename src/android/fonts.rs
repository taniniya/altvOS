use slint::fontique_08::fontique::{self, FallbackKey, FamilyId, Script};

// Haier's fonts.xml lists CJK and Arabic fallbacks by file name only.
// Fontique maps Android fallbacks solely from postScriptName, so those
// families never enter the script fallback lists and the UI shows tofu.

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
    let bytes = std::fs::read(&path).ok()?;
    collection.register_fonts(bytes.into(), None);
    names.iter().find_map(|name| collection.family_id(name))
}

fn families(collection: &mut fontique::Collection) -> [Option<FamilyId>; 6] {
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
        }),
    ]
}

fn set_script(collection: &mut fontique::Collection, script: Script, ids: &[FamilyId]) {
    if ids.is_empty() {
        return;
    }
    collection.set_fallbacks(FallbackKey::new(script, None), ids.iter().copied());
}

pub(super) fn apply(code: &str) {
    let mut collection = slint::fontique_08::shared_collection();
    let [sc, tc, hk, jp, kr, arabic] = families(&mut collection);
    let mut han = Vec::new();
    let order = if code == "zh-Hant" {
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
        set_script(&mut collection, Script::from_bytes(*b"Hani"), &han);
        set_script(&mut collection, Script::from_bytes(*b"Hans"), &han);
        set_script(&mut collection, Script::from_bytes(*b"Hant"), &han);
        set_script(&mut collection, Script::from_bytes(*b"Bopo"), &han);
    }
    if let Some(id) = arabic {
        set_script(&mut collection, Script::from_bytes(*b"Arab"), &[id]);
    } else {
        eprintln!("altvOS fonts: no Arabic fallback on this device");
    }
}
