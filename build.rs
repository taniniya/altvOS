#[path = "src/corners.rs"]
mod corners;
#[path = "src/gear.rs"]
mod gear;

use image::{GrayImage, Rgba, RgbaImage, imageops};
use std::path::PathBuf;

fn main() {
    let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    println!("cargo:rerun-if-changed=src/corners.rs");

    // Bake the common surfaces once so focus animation only scales cached textures.
    let tile_hi = GrayImage::from_raw(600, 360, corners::tile(600, 360)).unwrap();
    let tile = GrayImage::from_raw(320, 192, corners::tile(320, 192)).unwrap();
    let banner_mask_raw = corners::tile(270, 162);
    let banner_mask = GrayImage::from_raw(270, 162, banner_mask_raw.clone()).unwrap();
    std::fs::write(out.join("banner.mask"), &banner_mask_raw).unwrap();
    let banner_shine = GrayImage::from_fn(270, 162, |x, y| {
        let alpha = banner_mask[(x, y)][0];
        let inner = if x >= 1 && y >= 1 && x < 269 && y < 161 {
            banner_mask[((x - 1) * 269 / 267, (y - 1) * 161 / 159)][0]
        } else {
            0
        };
        let light = (1.0 - y as f32 / 162.0).powi(3);
        let rim = alpha.saturating_sub(inner) as f32 * (0.12 + 0.29 * light);
        image::Luma([(rim + alpha as f32 * light * 0.042) as u8])
    });
    std::fs::write(out.join("banner-shine.a8"), banner_shine.as_raw()).unwrap();
    println!("cargo:rerun-if-changed=src/gear.rs");
    let gear_hi = gear::render();
    let gear = imageops::resize(&gear_hi, 480, 480, imageops::FilterType::Lanczos3);
    std::fs::write(out.join("gear.rgba"), gear.as_raw()).unwrap();
    let mut settings_hi = RgbaImage::from_fn(600, 360, |x, y| {
        let g = (185 - y * 75 / 360) as u8;
        Rgba([g, g + 1, g + 3, tile_hi[(x, y)][0]])
    });
    let small = imageops::resize(&gear_hi, 312, 312, imageops::FilterType::Lanczos3);
    imageops::overlay(&mut settings_hi, &small, 144, 24);
    let mut settings = imageops::resize(&settings_hi, 320, 192, imageops::FilterType::Lanczos3);
    // Bake resting 0.54x overhead glass sheen directly onto settings.rgba so resting
    // Settings tiles skip the extra masks[5] blended pass while keeping focus boost identical.
    for (x, y, px) in settings.enumerate_pixels_mut() {
        let alpha = tile[(x, y)][0];
        let inner = if x >= 1 && y >= 1 && x < 319 && y < 191 {
            tile[((x - 1) * 319 / 317, (y - 1) * 191 / 189)][0]
        } else {
            0
        };
        let light = (1.0 - y as f32 / 192.0).powi(3);
        let rim = alpha.saturating_sub(inner) as f32 * (0.12 + 0.29 * light);
        let shine = ((rim + alpha as f32 * light * 0.042) * 0.54 / 255.0).clamp(0.0, 1.0);
        if shine > 0.0 && px.0[3] > 0 {
            for c in &mut px.0[..3] {
                *c = (*c as f32 + (255.0 - *c as f32) * shine).round().min(255.0) as u8;
            }
        }
    }
    std::fs::write(out.join("settings.rgba"), settings.as_raw()).unwrap();
    // Match blurred_icon's transparent padding and sigma at half resolution.
    let mut padded = RgbaImage::new(400, 240);
    let mut reduced = imageops::resize(&settings_hi, 300, 180, imageops::FilterType::Lanczos3);
    for pixel in reduced.pixels_mut() {
        let alpha = pixel[3] as u16;
        for c in &mut pixel.0[..3] {
            *c = (*c as u16 * alpha / 255) as u8;
        }
    }
    imageops::overlay(&mut padded, &reduced, 50, 30);
    let mut soft = imageops::blur(&padded, 9.0);
    for pixel in soft.pixels_mut() {
        let alpha = pixel[3].max(1) as u16;
        for c in &mut pixel.0[..3] {
            *c = (*c as u16 * 255 / alpha).min(255) as u8;
        }
    }
    std::fs::write(out.join("settings-soft.rgba"), soft.as_raw()).unwrap();
    let mut shadow = GrayImage::new(840, 600);
    imageops::replace(&mut shadow, &tile_hi, 120, 120);
    let shadow = imageops::resize(
        &imageops::blur(&shadow, 24.0),
        210,
        150,
        imageops::FilterType::Triangle,
    );
    std::fs::write(out.join("shadow.a8"), shadow.as_raw()).unwrap();
    // Blur the 438 × 74 menu highlight once. Scaling the mask along with
    // the text avoids generating a different shadow for every animation frame.
    let pill = GrayImage::from_fn(498, 134, |x, y| {
        let dx = (x as f32 - 248.5).abs() - 182.;
        let dy = y as f32 - 66.5;
        let inside = dx.max(0.).hypot(dy) <= 37.;
        image::Luma([if inside { 255 } else { 0 }])
    });
    let pill = imageops::resize(
        &imageops::blur(&pill, 10.),
        249,
        67,
        imageops::FilterType::Triangle,
    );
    std::fs::write(out.join("menu-shadow.a8"), pill.as_raw()).unwrap();
    std::fs::write(out.join("tile.a8"), tile.as_raw()).unwrap();
    let shine = GrayImage::from_fn(320, 192, |x, y| {
        let alpha = tile[(x, y)][0];
        let inner = if x >= 1 && y >= 1 && x < 319 && y < 191 {
            tile[((x - 1) * 319 / 317, (y - 1) * 191 / 189)][0]
        } else {
            0
        };
        let light = (1.0 - y as f32 / 192.0).powi(3);
        let rim = alpha.saturating_sub(inner) as f32 * (0.12 + 0.29 * light);
        image::Luma([(rim + alpha as f32 * light * 0.042) as u8])
    });
    std::fs::write(out.join("shine.a8"), shine.as_raw()).unwrap();

    // Separate G2 masks keep the controls smooth even without rounded gradient support.
    for (name, w, h) in [("power", 332, 332), ("action", 332, 154)] {
        let mask = corners::control(w, h);
        std::fs::write(out.join(format!("{name}.a8")), &mask).unwrap();
        let edge = GrayImage::from_fn(w, h, |x, y| {
            let a = mask[(y * w + x) as usize];
            let inner = if x >= 2 && y >= 2 && x < w - 2 && y < h - 2 {
                mask[(((y - 2) * (h - 1) / (h - 5)) * w + (x - 2) * (w - 1) / (w - 5)) as usize]
            } else {
                0
            };
            let light = 1. - y as f32 / h as f32;
            image::Luma([(a as f32 * (0.05 + light * 0.06)
                + a.saturating_sub(inner) as f32 * (0.08 + light * 0.25))
                as u8])
        });
        std::fs::write(out.join(format!("{name}-edge.a8")), edge.as_raw()).unwrap();
    }
    // Translucent fallback for renderers without a working Dock shader.
    let dock = GrayImage::from_raw(1600, 200, corners::dock(1600, 200)).unwrap();
    RgbaImage::from_fn(1600, 200, |x, y| {
        let alpha = dock[(x, y)][0];
        let inner = if (2..1598).contains(&x) && (2..198).contains(&y) {
            dock[((x - 2) * 1599 / 1595, (y - 2) * 199 / 195)][0]
        } else {
            0
        };
        let rim = alpha.saturating_sub(inner);
        let light = 98 + rim / 2;
        let reflection = (rim as u32 * (260 - y) / 1024) as u8;
        Rgba([light, light, light, alpha / 6 + reflection])
    })
    .save(out.join("dock.png"))
    .unwrap();
    let mut dock_shadow = GrayImage::new(1720, 320);
    imageops::replace(&mut dock_shadow, &dock, 60, 60);
    let dock_shadow = imageops::blur(&dock_shadow, 16.0);
    let shadow = GrayImage::from_fn(1720, 320, |x, y| {
        let inside = if (60..1660).contains(&x) && (60..260).contains(&y) {
            dock[(x - 60, y - 60)][0]
        } else {
            0
        };
        image::Luma([dock_shadow[(x, y)][0].saturating_sub(inside) / 2])
    });
    let shadow = imageops::resize(&shadow, 430, 80, imageops::FilterType::Triangle);
    std::fs::write(out.join("dock-shadow.a8"), shadow.as_raw()).unwrap();

    // A fixed backdrop lets us bake the frosted panel once, including on GLES 2.
    println!("cargo:rerun-if-changed=ui/setup-mountains.png");
    let mountains = image::open("ui/setup-mountains.png").unwrap().to_rgb8();
    imageops::resize(&mountains, 1280, 720, imageops::FilterType::Lanczos3)
        .save(out.join("setup-mountains-720.png"))
        .unwrap();
    let reduced = imageops::resize(&mountains, 480, 270, imageops::FilterType::Triangle);
    let blurred = imageops::blur(&reduced, 5.5);
    imageops::crop_imm(&blurred, 147, 23, 186, 224)
        .to_image()
        .save(out.join("setup-frost.png"))
        .unwrap();

    let config = slint_build::CompilerConfiguration::new()
        .with_include_paths(vec![out])
        .embed_resources(slint_build::EmbedResourcesKind::EmbedFiles);
    slint_build::compile_with_config("ui/launcher.slint", config)
        .expect("could not compile launcher interface");
}
