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
    let tile = GrayImage::from_raw(600, 360, corners::tile(600, 360)).unwrap();
    std::fs::write(out.join("banner.mask"), corners::tile(300, 180)).unwrap();
    println!("cargo:rerun-if-changed=src/gear.rs");
    let gear = gear::render();
    std::fs::write(out.join("gear.rgba"), gear.as_raw()).unwrap();
    let mut settings = RgbaImage::from_fn(600, 360, |x, y| {
        let g = (185 - y * 75 / 360) as u8;
        Rgba([g, g + 1, g + 3, tile[(x, y)][0]])
    });
    let small = imageops::resize(&gear, 312, 312, imageops::FilterType::Lanczos3);
    imageops::overlay(&mut settings, &small, 144, 24);
    std::fs::write(out.join("settings.rgba"), settings.as_raw()).unwrap();
    // Match blurred_icon's transparent padding and sigma at half resolution.
    let mut padded = RgbaImage::new(400, 240);
    let mut reduced = imageops::resize(&settings, 300, 180, imageops::FilterType::Lanczos3);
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
    imageops::replace(&mut shadow, &tile, 120, 120);
    let shadow = imageops::resize(
        &imageops::blur(&shadow, 24.0),
        210,
        150,
        imageops::FilterType::Triangle,
    );
    std::fs::write(out.join("shadow.a8"), shadow.as_raw()).unwrap();
    std::fs::write(out.join("tile.a8"), tile.as_raw()).unwrap();
    let shine = GrayImage::from_fn(600, 360, |x, y| {
        let alpha = tile[(x, y)][0];
        let inner = if x >= 2 && y >= 2 && x < 598 && y < 358 {
            tile[((x - 2) * 599 / 595, (y - 2) * 359 / 355)][0]
        } else {
            0
        };
        let light = (1.0 - y as f32 / 360.0).powi(3);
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
    // Pack the full scene as directly addressable, file-backed pixels.
    println!("cargo:rerun-if-changed=ui/youtube-reference.png");
    let source = image::open("ui/youtube-reference.png")
        .unwrap()
        .into_rgba8();
    // Sample the supplied 2880-wide artwork above the Dock. Extend the green
    // corner behind our own live clock and let the colours fall off below it.
    let scene = RgbaImage::from_fn(1280, 720, |x, y| {
        let u = x * 9 / 4;
        let v = 2 + y * 9 / 4;
        let sample_y = if u > 2540 && v < 185 {
            186 + (185 - v) / 2
        } else {
            v.min(1168)
        };
        let pixel = source[(u, sample_y)];
        let fade = ((y as f32 - 519.) / 96.).clamp(0., 1.);
        let fade = fade * fade * (3. - 2. * fade);
        let mut out = Rgba([19, 22, 20, 255]);
        for c in 0..3 {
            out[c] = (pixel[c] as f32 * (1. - fade) + out[c] as f32 * fade) as u8;
        }
        out
    });
    let blur = imageops::blur(
        &imageops::resize(&scene, 256, 144, imageops::FilterType::Triangle),
        4.0,
    );
    // Keep detail for refraction on GLES 2 without a second full-size upload.
    let dock_art = imageops::resize(&scene, 512, 288, imageops::FilterType::Triangle);
    std::fs::write(out.join("dock-yt.rgba"), dock_art.as_raw()).unwrap();
    blur.save(out.join("blur.png")).unwrap();
    // Keep the wallpaper sharp. Frost belongs to the Dock capture only.
    std::fs::write(out.join("youtube.rgba"), scene.as_raw()).unwrap();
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
    // Software renderer has no framebuffer sampling. Pre-blur the same strip
    // of the YouTube scene at its resting position, under the translucent rim.
    let strip = imageops::resize(&blur, 960, 540, imageops::FilterType::Triangle);
    let corners_alpha = GrayImage::from_raw(915, 115, corners::dock(915, 115)).unwrap();
    RgbaImage::from_fn(915, 115, |x, y| {
        let [r, g, b, _] = strip[(x + 22, y + 392)].0;
        let lift = |v: u8| v.saturating_add(21);
        Rgba([lift(r), lift(g), lift(b), corners_alpha[(x, y)][0]])
    })
    .save(out.join("dock-art.png"))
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
