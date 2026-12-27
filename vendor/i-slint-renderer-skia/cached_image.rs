// Copyright © SixtyFPS GmbH <info@slint.dev>
// SPDX-License-Identifier: GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0

use crate::PhysicalSize;
use i_slint_core::graphics::{
    Image, ImageCacheKey, ImageInner, IntRect, IntSize, OpaqueImage, OpaqueImageVTable,
    SharedImageBuffer, cache as core_cache,
};
use i_slint_core::items::ImageFit;
use i_slint_core::lengths::{LogicalSize, ScaleFactor};

// A resolution-independent fill. The renderer evaluates its brushes in
// destination coordinates, without a raster image or an intermediate target.
use super::backdrop::BrushStack;

i_slint_core::OpaqueImageVTable_static! {
    static BRUSH_STACK_VT for BrushStack
}

impl OpaqueImage for BrushStack {
    fn size(&self) -> IntSize { IntSize::new(1, 1) }
    fn cache_key(&self) -> ImageCacheKey { ImageCacheKey::Invalid }
}

/// Three smooth linear gradients, opaque base first, for an ImageFit::Fill item.
pub fn brush_stack(layers: [i_slint_core::Brush; 3]) -> Image {
    ImageInner::BackendStorage(vtable::VRc::into_dyn(vtable::VRc::new(BrushStack::new(layers)))).into()
}

pub(super) struct SkiaCachedImage {
    pub(super) image: skia_safe::Image,
    cache_key: ImageCacheKey,
}

i_slint_core::OpaqueImageVTable_static! {
    static SKIA_CACHED_IMAGE_VT for SkiaCachedImage
}

impl OpaqueImage for SkiaCachedImage {
    fn size(&self) -> IntSize {
        IntSize::new(self.image.width() as u32, self.image.height() as u32)
    }

    fn cache_key(&self) -> ImageCacheKey {
        self.cache_key.clone()
    }
}

// Slint's standard borrowed GL image is RGBA-only. Keep opaque RGB565
// wallpapers in their native format instead of expanding them on the CPU.
#[cfg(target_os = "android")]
mod rgb565 {
    use super::*;

    pub(super) struct Texture {
        pub id: core::num::NonZeroU32,
        pub size: IntSize,
    }

    i_slint_core::OpaqueImageVTable_static! {
        static RGB565_TEXTURE_VT for Texture
    }

    impl OpaqueImage for Texture {
        fn size(&self) -> IntSize { self.size }
        fn cache_key(&self) -> ImageCacheKey { ImageCacheKey::Invalid }
    }

    /// # Safety
    /// The caller owns a complete RGB565 GL_TEXTURE_2D in the window's current
    /// context and must keep it alive until the image is detached from the UI.
    pub unsafe fn borrowed_rgb565(id: core::num::NonZeroU32, size: IntSize) -> Image {
        ImageInner::BackendStorage(vtable::VRc::into_dyn(vtable::VRc::new(
            Texture { id, size },
        ))).into()
    }

    impl Texture {
        pub(super) fn import(&self, canvas: &skia_safe::Canvas) -> Option<skia_safe::Image> {
            use skia_safe::gpu;
            let backend = unsafe {
                let mut info = gpu::gl::TextureInfo::from_target_and_id(glow::TEXTURE_2D, self.id.get());
                info.format = glow::RGB565;
                gpu::backend_textures::make_gl(
                    (self.size.width as i32, self.size.height as i32),
                    gpu::Mipmapped::No, info, "Wallpaper",
                )
            };
            gpu::images::borrow_texture_from(
                canvas.recording_context().as_mut()?,
                &backend,
                gpu::SurfaceOrigin::TopLeft,
                skia_safe::ColorType::RGB565,
                skia_safe::AlphaType::Opaque,
                None,
            )
        }
    }
}

#[cfg(target_os = "android")]
pub use rgb565::borrowed_rgb565;

/// Borrow a tightly packed opaque RGBA asset from the mapped executable.
/// Static storage outlives Skia and every image derived from it.
pub fn static_rgba(data: &'static [u8], width: u16, height: u16) -> Image {
    static_pixels(data, width, height, skia_safe::ColorType::RGBA8888, skia_safe::AlphaType::Opaque)
}

/// Static RGBA artwork with independent alpha, as decoded from a PNG.
pub fn static_art(data: &'static [u8], width: u16, height: u16) -> Image {
    static_pixels(data, width, height, skia_safe::ColorType::RGBA8888, skia_safe::AlphaType::Unpremul)
}

/// File-backed coverage for white control masks. The renderer applies the tint.
pub fn static_mask(data: &'static [u8], width: u16, height: u16) -> Image {
    static_pixels(data, width, height, skia_safe::ColorType::Alpha8, skia_safe::AlphaType::Premul)
}

fn static_pixels(data: &'static [u8], width: u16, height: u16,
                 color: skia_safe::ColorType, alpha: skia_safe::AlphaType) -> Image {
    let stride = usize::from(width) * color.bytes_per_pixel();
    assert_eq!(data.len(), stride * usize::from(height));
    let info = skia_safe::ImageInfo::new(
        (i32::from(width), i32::from(height)),
        color,
        alpha,
        None,
    );
    // SAFETY: immutable bytes with static lifetime, never unmapped by the app.
    let bytes = unsafe { skia_safe::Data::new_bytes(data) };
    let image = skia_safe::images::raster_from_data(&info, bytes, stride).unwrap();
    ImageInner::BackendStorage(vtable::VRc::into_dyn(vtable::VRc::new(
        SkiaCachedImage { image, cache_key: ImageCacheKey::Invalid },
    ))).into()
}

/// A uniquely owned CPU bitmap. Fill on the loader, then consume on the UI
/// thread. No GPU handle or Slint object crosses the thread boundary.
#[cfg(target_os = "android")]
pub struct RasterBuffer(skia_safe::Bitmap);

// SAFETY: SkBitmap's fields must not be shared between threads. The only
// constructor allocates private pixels. No clone, PixelRef or mutable alias
// escapes, and the conversion to an immutable image consumes the owner.
#[cfg(target_os = "android")]
unsafe impl Send for RasterBuffer {}

#[cfg(target_os = "android")]
impl RasterBuffer {
    pub fn rgba(width: u32, height: u32, premultiplied: bool) -> Option<Self> {
        use skia_safe::{AlphaType, ColorType, ImageInfo};
        let alpha = if premultiplied { AlphaType::Premul } else { AlphaType::Unpremul };
        let info = ImageInfo::new(
            (width.try_into().ok()?, height.try_into().ok()?),
            ColorType::RGBA8888, alpha, None,
        );
        let mut bitmap = skia_safe::Bitmap::new();
        if width == 0 || height == 0 || !bitmap.try_alloc_pixels_info(&info, None) {
            return None;
        }
        bitmap.erase_color(skia_safe::Color::TRANSPARENT);
        Some(Self(bitmap))
    }

    pub fn rgb565(width: u32, height: u32) -> Option<Self> {
        use skia_safe::{AlphaType, ColorType, ImageInfo};
        let info = ImageInfo::new(
            (width.try_into().ok()?, height.try_into().ok()?),
            ColorType::RGB565,
            AlphaType::Opaque,
            None,
        );
        let mut bitmap = skia_safe::Bitmap::new();
        if width == 0 || height == 0 || !bitmap.try_alloc_pixels_info(&info, None) {
            return None;
        }
        Some(Self(bitmap))
    }

    pub fn bytes_mut(&mut self) -> &mut [u8] {
        self.0.peek_pixels().unwrap().bytes_mut().unwrap()
    }

    pub fn bytes(&self) -> &[u8] {
        self.0.pixmap().bytes().unwrap()
    }

    pub fn into_image(mut self) -> Image {
        self.0.set_immutable();
        let image = self.0.as_image();
        ImageInner::BackendStorage(vtable::VRc::into_dyn(vtable::VRc::new(
            SkiaCachedImage { image, cache_key: ImageCacheKey::Invalid },
        ))).into()
    }
}

// altvOS: store one immutable SkImage instead of keeping both the input RGBA
// vector and Skia's copy in separate caches. Use only for display-only images.
pub fn into_raster_image(image: Image) -> Image {
    let inner: &ImageInner = (&image).into();
    if let ImageInner::EmbeddedImage { buffer, cache_key } = inner
        && let Some(raster) = image_buffer_to_skia_image(buffer)
    {
        return ImageInner::BackendStorage(vtable::VRc::into_dyn(vtable::VRc::new(
            SkiaCachedImage { image: raster, cache_key: cache_key.clone() },
        ))).into();
    }
    image
}

/// Composite a banner icon onto an opaque card surface at native icon
/// resolution (270x162). Filling the masked G2 corners with the banner's own
/// edge colour lets the expanding rounded card clip cleanly at every scale
/// without dark corner triangles or per-frame FBOs.
pub fn composite_banner(icon: &Image, _mask: &Image, color: i_slint_core::Color) -> Option<Image> {
    let icon_inner: &ImageInner = icon.into();
    let ImageInner::BackendStorage(icon_storage) = icon_inner else { return None };
    let icon_obj = vtable::VRc::borrow(icon_storage);
    let source = &icon_obj.downcast::<SkiaCachedImage>()?.image;
    let (w, h) = (source.width(), source.height());
    if w <= h || w <= 0 || h <= 0 {
        return None;
    }

    // Sample a pixel just inside the straight top edge (guaranteed opaque in
    // banner.mask) so white/dark banners keep their true corner fill colour.
    let fill = source
        .peek_pixels()
        .and_then(|pm| {
            let px = pm.get_color((w / 2, (h / 16).clamp(1, h - 1)));
            (px.a() > 200).then_some(skia_safe::Color::from_rgb(px.r(), px.g(), px.b()))
        })
        .unwrap_or_else(|| skia_safe::Color::from_rgb(color.red(), color.green(), color.blue()));

    let info = skia_safe::ImageInfo::new(
        (w, h),
        skia_safe::ColorType::RGBA8888,
        skia_safe::AlphaType::Opaque,
        None,
    );
    let mut surface = skia_safe::surfaces::raster(&info, None, None)?;
    let canvas = surface.canvas();
    canvas.clear(fill);
    canvas.draw_image(source, (0., 0.), None);
    let image = surface.image_snapshot();
    Some(ImageInner::BackendStorage(vtable::VRc::into_dyn(vtable::VRc::new(
        SkiaCachedImage { image, cache_key: ImageCacheKey::Invalid },
    ))).into())
}

/// Blur a small launcher asset once at half resolution. Leave a transparent
/// margin of one sixth on each side so the softened edges are not clipped.
pub fn blurred_icon(icon: &Image) -> Option<Image> {
    let inner: &ImageInner = icon.into();
    let ImageInner::BackendStorage(storage) = inner else { return None };
    let object = vtable::VRc::borrow(storage);
    let source = &object.downcast::<SkiaCachedImage>()?.image;
    let (w, h) = (source.width(), source.height());
    if w <= 0 || h <= 0 {
        return None;
    }
    let (dw, dh) = ((w / 2).max(1), (h / 2).max(1));
    let mut surface = skia_safe::surfaces::raster_n32_premul(((dw + dw / 3).max(1), (dh + dh / 3).max(1)))?;
    let sigma = dh as f32 * 0.05;
    let mut paint = skia_safe::Paint::default();
    paint.set_image_filter(skia_safe::image_filters::blur((sigma, sigma), None, None, None)?);
    let dst = skia_safe::Rect::from_xywh(dw as f32 / 6., dh as f32 / 6., dw as f32, dh as f32);
    surface.canvas().draw_image_rect_with_sampling_options(
        source,
        None,
        dst,
        skia_safe::FilterMode::Linear,
        &paint,
    );
    let image = surface.image_snapshot();
    Some(ImageInner::BackendStorage(vtable::VRc::into_dyn(vtable::VRc::new(
        SkiaCachedImage { image, cache_key: ImageCacheKey::Invalid },
    ))).into())
}

/// Borrow packed poster pixels for a synchronous GL upload, without a second
/// Slint copy or GPU readback. The callback cannot retain the borrowed slice.
pub fn with_raster_rgba<T>(
    image: &Image,
    read: impl FnOnce(i32, i32, &[u8]) -> T,
) -> Option<T> {
    let inner: &ImageInner = image.into();
    let ImageInner::BackendStorage(storage) = inner else { return None };
    let object = vtable::VRc::borrow(storage);
    let raster = &object.downcast::<SkiaCachedImage>()?.image;
    let pixels = raster.peek_pixels()?;
    if pixels.color_type() != skia_safe::ColorType::RGBA8888
        || pixels.alpha_type() != skia_safe::AlphaType::Premul
        || pixels.row_bytes() != raster.width() as usize * 4
    {
        return None;
    }
    Some(read(raster.width(), raster.height(), pixels.bytes()?))
}

pub fn with_raster_rgb565<T>(
    image: &Image,
    read: impl FnOnce(i32, i32, &[u8]) -> T,
) -> Option<T> {
    let inner: &ImageInner = image.into();
    let ImageInner::BackendStorage(storage) = inner else { return None };
    let object = vtable::VRc::borrow(storage);
    let raster = &object.downcast::<SkiaCachedImage>()?.image;
    let pixels = raster.peek_pixels()?;
    if pixels.color_type() != skia_safe::ColorType::RGB565
        || pixels.row_bytes() != raster.width() as usize * 2
    {
        return None;
    }
    Some(read(raster.width(), raster.height(), pixels.bytes()?))
}

// Many repeated items already hold the same embedded PNG before the first
// paint. Their item caches must share the raster and its GPU cache key.
thread_local! {
    static SHARED: std::cell::RefCell<std::collections::HashMap<usize, skia_safe::Image>> =
        Default::default();
}

pub(crate) fn clear_shared_assets() {
    SHARED.with_borrow_mut(|m| m.clear());
}

pub(crate) fn as_skia_image(
    image: Image,
    target_size_fn: &dyn Fn() -> LogicalSize,
    image_fit: ImageFit,
    scale_factor: ScaleFactor,
    canvas: &skia_safe::Canvas,
    surface: Option<&dyn crate::Surface>,
) -> Option<skia_safe::Image> {
    let image_inner: &ImageInner = (&image).into();
    match image_inner {
        ImageInner::None => None,
        ImageInner::EmbeddedImage { buffer, cache_key } => {
            let result = if let ImageCacheKey::EmbeddedData(id) = cache_key {
                SHARED.with_borrow_mut(|m| {
                    if let Some(img) = m.get(id) {
                        return Some(img.clone());
                    }
                    let img = white_mask(buffer).or_else(|| image_buffer_to_skia_image(buffer))?;
                    if m.len() < 12 && img.width() * img.height() <= 600 * 360 {
                        m.insert(*id, img.clone());
                    }
                    Some(img)
                })
            } else {
                image_buffer_to_skia_image(buffer)
            };
            if let Some(img) = result.as_ref() {
                core_cache::replace_cached_image(
                    cache_key.clone(),
                    ImageInner::BackendStorage(vtable::VRc::into_dyn(vtable::VRc::new(
                        SkiaCachedImage { image: img.clone(), cache_key: cache_key.clone() },
                    ))),
                )
            }
            result
        }
        ImageInner::Svg(svg) => {
            // Query target_width/height here again to ensure that changes will invalidate the item rendering cache.
            let svg_size = svg.size();
            let fit = i_slint_core::graphics::fit(
                image_fit,
                target_size_fn() * scale_factor,
                IntRect::from_size(svg_size.cast()),
                scale_factor,
                Default::default(), // We only care about the size, so alignments don't matter
                Default::default(),
            );
            let target_size = PhysicalSize::new(
                svg_size.cast::<f32>().width * fit.source_to_target_x,
                svg_size.cast::<f32>().height * fit.source_to_target_y,
            );
            let pixels = match svg.render(Some(target_size.cast())).ok()? {
                SharedImageBuffer::RGB8(_) => unreachable!(),
                SharedImageBuffer::RGBA8(_) => unreachable!(),
                SharedImageBuffer::RGBA8Premultiplied(pixels) => pixels,
            };

            let image_info = skia_safe::ImageInfo::new(
                skia_safe::ISize::new(pixels.width() as i32, pixels.height() as i32),
                skia_safe::ColorType::RGBA8888,
                skia_safe::AlphaType::Premul,
                None,
            );

            skia_safe::images::raster_from_data(
                &image_info,
                skia_safe::Data::new_copy(pixels.as_bytes()),
                pixels.width() as usize * 4,
            )
        }
        ImageInner::StaticTextures(_) => todo!(),
        ImageInner::BackendStorage(x) => {
            let object = vtable::VRc::borrow(x);
            #[cfg(target_os = "android")]
            if let Some(texture) = object.downcast::<rgb565::Texture>() {
                return texture.import(canvas);
            }
            object.downcast::<SkiaCachedImage>().map(|x| x.image.clone())
        }
        ImageInner::BorrowedOpenGLTexture(texture) => {
            surface.and_then(|surface| surface.import_opengl_texture(canvas, texture))
        }
        ImageInner::NineSlice(n) => as_skia_image(
            n.image(),
            target_size_fn,
            ImageFit::Preserve,
            scale_factor,
            canvas,
            surface,
        ),
        #[cfg(any(feature = "unstable-wgpu-27", feature = "unstable-wgpu-28"))]
        ImageInner::WGPUTexture(any_wgpu_texture) => {
            surface.and_then(|surface| surface.import_wgpu_texture(canvas, any_wgpu_texture))
        }
        #[allow(unreachable_patterns)]
        _ => None,
    }
}

// Single-colour embedded masks only need one byte per pixel in both
// raster and GPU storage. Never scan user icons, posters or the wallpaper.
fn white_mask(buffer: &SharedImageBuffer) -> Option<skia_safe::Image> {
    let (pixels, premul) = match buffer {
        SharedImageBuffer::RGBA8(pixels) => (pixels, false),
        SharedImageBuffer::RGBA8Premultiplied(pixels) => (pixels, true),
        _ => return None,
    };
    let bytes = pixels.as_bytes();
    if bytes.len() > 600 * 360 * 4 || !bytes.chunks_exact(4).all(|p| {
        let white = if premul { p[3] } else { 255 };
        p[3] == 0 || p[..3] == [white; 3]
    }) {
        return None;
    }
    let alpha = bytes.chunks_exact(4).map(|p| p[3]).collect::<Vec<_>>();
    let info = skia_safe::ImageInfo::new(
        (pixels.width() as i32, pixels.height() as i32),
        skia_safe::ColorType::Alpha8,
        skia_safe::AlphaType::Premul,
        None,
    );
    skia_safe::images::raster_from_data(
        &info, skia_safe::Data::new_copy(&alpha), pixels.width() as usize,
    )
}

fn image_buffer_to_skia_image(buffer: &SharedImageBuffer) -> Option<skia_safe::Image> {
    let (data, bpl, size, color_type, alpha_type) = match buffer {
        SharedImageBuffer::RGB8(pixels) => {
            // RGB888 with one byte per component is not supported by Skia right now. Convert once to RGBA8 :-(
            let rgba = pixels
                .as_bytes()
                .chunks(3)
                .flat_map(|rgb| IntoIterator::into_iter([rgb[0], rgb[1], rgb[2], 255]))
                .collect::<Vec<u8>>();
            (
                skia_safe::Data::new_copy(&rgba),
                pixels.width() as usize * 4,
                pixels.size(),
                skia_safe::ColorType::RGBA8888,
                skia_safe::AlphaType::Unpremul,
            )
        }
        SharedImageBuffer::RGBA8(pixels) => (
            skia_safe::Data::new_copy(pixels.as_bytes()),
            pixels.width() as usize * 4,
            pixels.size(),
            skia_safe::ColorType::RGBA8888,
            skia_safe::AlphaType::Unpremul,
        ),
        SharedImageBuffer::RGBA8Premultiplied(pixels) => (
            skia_safe::Data::new_copy(pixels.as_bytes()),
            pixels.width() as usize * 4,
            pixels.size(),
            skia_safe::ColorType::RGBA8888,
            skia_safe::AlphaType::Premul,
        ),
    };
    let image_info = skia_safe::ImageInfo::new(
        skia_safe::ISize::new(size.width as i32, size.height as i32),
        color_type,
        alpha_type,
        None,
    );
    skia_safe::images::raster_from_data(&image_info, data, bpl)
}
