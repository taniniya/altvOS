// Copyright © SixtyFPS GmbH <info@slint.dev>
// SPDX-License-Identifier: GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0

use clru::CLruCache;
use i_slint_common::sharedfontique::HashedBlob;
use i_slint_core::textlayout::sharedparley::{fontique, parley};
use std::cell::RefCell;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::num::NonZeroUsize;

const FONT_CACHE_CAPACITY: NonZeroUsize = NonZeroUsize::new(64).unwrap();

pub struct FontCache {
    font_mgr: std::cell::OnceCell<skia_safe::FontMgr>,
    #[cfg(target_os = "android")]
    emoji: std::cell::OnceCell<Option<skia_safe::Typeface>>,
    // Use HashedBlob in key to keep strong reference to font data blob,
    // preventing eviction from fontique's shared cache (see commit 30a03cf).
    // The u64 is a hash of variation settings (0 for base typefaces).
    fonts: CLruCache<(HashedBlob, u32, u64), Option<skia_safe::Typeface>>,
}

impl Default for FontCache {
    fn default() -> Self {
        Self {
            font_mgr: Default::default(),
            #[cfg(target_os = "android")]
            emoji: Default::default(),
            fonts: CLruCache::new(FONT_CACHE_CAPACITY),
        }
    }
}

impl FontCache {
    // Parley already selected the font. Skia only needs the system manager
    // on a cache miss to create a standalone face from Parley's bytes.
    // Keep the faces, release mappings for unrelated Android fonts at idle.
    #[cfg(target_os = "android")]
    pub(crate) fn release_manager(&mut self) {
        if self.font_mgr.get().is_some() {
            let _ = self.system_emoji();
            self.font_mgr.take();
        }
    }

    #[cfg(target_os = "android")]
    fn system_emoji(&self) -> Option<&skia_safe::Typeface> {
        self.emoji.get_or_init(|| {
            self.font_mgr.get_or_init(skia_safe::FontMgr::new).match_family_style_character(
                "sans-serif", skia_safe::FontStyle::normal(), &["und-Zsye"], 0x1f600,
            )
        }).as_ref()
    }

    #[cfg(target_os = "android")]
    fn match_system_face(
        &self,
        source: &i_slint_common::sharedfontique::skrifa::FontRef<'_>,
    ) -> Option<skia_safe::Typeface> {
        use i_slint_common::sharedfontique::skrifa::MetadataProvider;
        let manager = self.font_mgr.get_or_init(skia_safe::FontMgr::new);
        let style = skia_style(source);
        let normal = skia_safe::FontStyle::normal();
        let charmap = source.charmap();

        if charmap.map(0x4e00u32).is_some() {
            for bcp47 in [
                &["zh-Hans"][..],
                &["zh-CN"][..],
                &["zh-Hant"][..],
                &["zh-TW"][..],
                &["zh-HK"][..],
                &["ja"][..],
                &["ko"][..],
                &[][..],
            ] {
                for candidate_style in [style, normal] {
                    if let Some(face) = manager.match_family_style_character(
                        "sans-serif",
                        candidate_style,
                        bcp47,
                        0x4e00,
                    ) && matches_source(source, &face)
                    {
                        return Some(face);
                    }
                    if candidate_style == normal {
                        break;
                    }
                }
            }
        }

        if charmap.map(0x0627u32).is_some() {
            for bcp47 in [&["ar"][..], &["und-Arab"][..], &[][..]] {
                for candidate_style in [style, normal] {
                    if let Some(face) = manager.match_family_style_character(
                        "sans-serif",
                        candidate_style,
                        bcp47,
                        0x0627,
                    ) && matches_source(source, &face)
                    {
                        return Some(face);
                    }
                    if candidate_style == normal {
                        break;
                    }
                }
            }
        }

        if charmap.map(b'A' as u32).is_some() {
            for family in ["sans-serif", "Roboto"] {
                if let Some(face) = manager.match_family_style(family, style)
                    && matches_source(source, &face)
                {
                    return Some(face);
                }
            }
        }

        None
    }

    pub fn font_with_variations(
        &mut self,
        font: &parley::FontData,
        synthesis: &fontique::Synthesis,
    ) -> Option<skia_safe::Typeface> {
        let variation_settings = synthesis.variation_settings();

        let mut variations_hash = 0u64;
        if !variation_settings.is_empty() {
            let mut hasher = DefaultHasher::new();
            for &(tag, value) in variation_settings {
                tag.to_be_bytes().hash(&mut hasher);
                value.to_bits().hash(&mut hasher);
            }
            variations_hash = hasher.finish();
        }

        let key = (font.data.clone().into(), font.index, variations_hash);

        if let Some(cached) = self.fonts.get(&key) {
            return cached.clone();
        }

        let mut typeface = self.load_typeface_internal(font);

        if !variation_settings.is_empty() {
            typeface = typeface.and_then(|base| {
                let coords: Vec<skia_safe::font_arguments::variation_position::Coordinate> =
                    variation_settings
                        .iter()
                        .map(|&(tag, value)| {
                            skia_safe::font_arguments::variation_position::Coordinate {
                                axis: skia_safe::FourByteTag::new(u32::from_be_bytes(
                                    tag.to_be_bytes(),
                                )),
                                value,
                            }
                        })
                        .collect();
                let position =
                    skia_safe::font_arguments::VariationPosition { coordinates: &coords };
                let args = skia_safe::FontArguments::new().set_variation_design_position(position);
                base.clone_with_arguments(&args).or(Some(base))
            });
        }

        self.fonts.put(key, typeface.clone());
        typeface
    }

    fn load_typeface_internal(&self, font: &parley::FontData) -> Option<skia_safe::Typeface> {
        // new_from_data copies the complete file into a SkStream. Android
        // already maps system fonts (Roboto, CJK TTC, Arabic, colour emoji).
        // Reuse the system face whenever its SFNT identity and glyph mapping
        // match the face chosen by Parley, avoiding multi-MiB heap copies.
        #[cfg(target_os = "android")]
        if let Ok(source) = i_slint_common::sharedfontique::skrifa::FontRef::from_index(
            font.data.as_ref(),
            font.index,
        ) {
            if source
                .table_data(i_slint_common::sharedfontique::skrifa::Tag::new(b"CBDT"))
                .is_some()
                && let Some(face) = self.system_emoji()
                && matches_source(&source, face)
            {
                return Some(face.clone());
            }
            if let Some(face) = self.match_system_face(&source) {
                return Some(face);
            }
        }
        let manager = self.font_mgr.get_or_init(skia_safe::FontMgr::new);
        let typeface = manager.new_from_data(
            font.data.as_ref(),
            if font.index > 0 { Some(font.index as _) } else { None },
        );

        // Due to  https://issues.skia.org/issues/310510989, fonts from true type collections
        // with an index > 0 fail to load on macOS. As a workaround, we manually extract the font from the
        // collection and load it as a single font.
        #[cfg(target_vendor = "apple")]
        if font.index > 0
            && typeface.is_none()
            && let Some(typeface) = read_fonts::CollectionRef::new(font.data.as_ref())
                .ok()
                .and_then(|ttc| ttc.get(font.index).ok())
                .map(|ttf| write_fonts::FontBuilder::new().copy_missing_tables(ttf).build())
                .and_then(|new_ttf| manager.new_from_data(&new_ttf, None))
        {
            return Some(typeface);
        }

        typeface
    }
}

#[cfg(target_os = "android")]
fn matches_source(
    source: &i_slint_common::sharedfontique::skrifa::FontRef<'_>,
    face: &skia_safe::Typeface,
) -> bool {
    [b"head", b"maxp", b"cmap"].iter().all(|tag| {
        let Some(table) = source.table_data(i_slint_common::sharedfontique::skrifa::Tag::new(*tag))
        else {
            return false;
        };
        face.copy_table_data(u32::from_be_bytes(**tag))
            .is_some_and(|data| data.as_bytes() == table.as_bytes())
    })
}

#[cfg(target_os = "android")]
fn skia_style(
    source: &i_slint_common::sharedfontique::skrifa::FontRef<'_>,
) -> skia_safe::FontStyle {
    use i_slint_common::sharedfontique::skrifa::MetadataProvider;
    use i_slint_common::sharedfontique::skrifa::attribute::Style;
    let attrs = source.attributes();
    let weight = skia_safe::font_style::Weight::from(attrs.weight.value().round() as i32);
    let slant = match attrs.style {
        Style::Italic => skia_safe::font_style::Slant::Italic,
        Style::Oblique(_) => skia_safe::font_style::Slant::Oblique,
        Style::Normal => skia_safe::font_style::Slant::Upright,
    };
    skia_safe::FontStyle::new(weight, skia_safe::font_style::Width::NORMAL, slant)
}

thread_local! {
    pub static FONT_CACHE: RefCell<FontCache> = RefCell::new(Default::default())
}
