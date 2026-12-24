//! File -> premultiplied `Color32` frames, with EXIF orientation, ICC -> sRGB, animation,
//! SVG rasterization, PSD composite and WIC fallback.

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Instant;

use egui::Color32;
use image::{AnimationDecoder, ImageDecoder};
use resvg::{tiny_skia, usvg};

use crate::formats::{sniff, SniffedFormat};
use crate::metadata::{self, ImageMeta};

/// Upper bound for decoded animation frames (bytes) so a huge GIF cannot exhaust RAM.
const MAX_ANIM_BYTES: usize = 160 * 1024 * 1024;
/// Base raster for SVG: longest side (crisp re-rasterization happens on demand).
const SVG_BASE_MAX_SIDE: f32 = 2048.0;

pub struct Frame {
    pub pixels: Vec<Color32>,
    pub delay_ms: u32,
}

pub struct DecodedImage {
    pub path: PathBuf,
    /// Logical (already oriented) size in pixels. For SVG: intrinsic size.
    pub width: u32,
    pub height: u32,
    /// Size of every entry of `frames`.
    pub raster_w: u32,
    pub raster_h: u32,
    pub frames: Vec<Frame>,
    pub format: SniffedFormat,
    pub file_size: u64,
    pub meta: ImageMeta,
    pub svg: Option<Arc<usvg::Tree>>,
    pub truncated_anim: bool,
    /// True when a secondary prefetch slot was downscaled to viewport preview size to save RAM.
    pub is_preview: bool,
    /// Any pixel of any frame is not fully opaque.
    pub has_alpha: bool,
    pub decode_ms: f32,
}

impl DecodedImage {
    pub fn byte_size(&self) -> usize {
        self.frames.iter().map(|f| f.pixels.len() * 4).sum::<usize>() + 4096
    }

    pub fn is_animated(&self) -> bool {
        self.frames.len() > 1
    }
}

fn any_transparent(px: &[Color32]) -> bool {
    px.chunks(4096)
        .any(|c| c.iter().fold(255u8, |acc, p| acc & p.a()) != 255)
}

/// Map packed `bpp`-byte pixels to `Color32`, split across threads for big images.
fn par_convert(src: &[u8], bpp: usize, f: impl Fn(&[u8]) -> Color32 + Sync) -> Vec<Color32> {
    let n = src.len() / bpp;
    let mut out: Vec<Color32> = vec![Color32::TRANSPARENT; n];
    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .clamp(1, 8);
    let convert = |src: &[u8], dst: &mut [Color32]| {
        for (d, s) in dst.iter_mut().zip(src.chunks_exact(bpp)) {
            *d = f(s);
        }
    };
    if n < 512 * 512 || threads == 1 {
        convert(src, &mut out);
        return out;
    }
    let per = n.div_ceil(threads);
    std::thread::scope(|s| {
        for (dst, src) in out.chunks_mut(per).zip(src.chunks(per * bpp)) {
            let convert = &convert;
            s.spawn(move || convert(src, dst));
        }
    });
    out
}

/// Premultiply the way browsers and image editors do: on the sRGB values themselves, which is
/// what the canvas shader blends (`Color32::from_rgba_unmultiplied` works in linear light and
/// makes half-transparent pixels too bright there).
#[inline]
fn premultiply_one(r: u8, g: u8, b: u8, a: u8) -> Color32 {
    let m = |c: u8| ((c as u32 * a as u32 + 127) / 255) as u8;
    Color32::from_rgba_premultiplied(m(r), m(g), m(b), a)
}

/// Undo [`premultiply_one`].
#[inline]
pub fn unpremultiply_one(c: Color32) -> [u8; 4] {
    let a = c.a() as u32;
    if a == 0 || a == 255 {
        return c.to_array();
    }
    let u = |v: u8| ((v as u32 * 255 + a / 2) / a).min(255) as u8;
    [u(c.r()), u(c.g()), u(c.b()), c.a()]
}

/// Convert straight RGBA8 into premultiplied `Color32` (multi-threaded for big images).
pub fn premultiply(rgba: &[u8]) -> Vec<Color32> {
    par_convert(rgba, 4, |s| {
        if s[3] == 255 {
            Color32::from_rgb(s[0], s[1], s[2])
        } else {
            premultiply_one(s[0], s[1], s[2], s[3])
        }
    })
}

/// Straight RGBA8 from premultiplied colors (for clipboard export).
pub fn unpremultiply(px: &[Color32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(px.len() * 4);
    for c in px {
        out.extend_from_slice(&unpremultiply_one(*c));
    }
    out
}

/// Convert RGBA8 pixels from an embedded ICC profile into sRGB in place.
fn convert_icc_to_srgb(rgba: &mut [u8], icc: &[u8], layout: moxcms::Layout) -> bool {
    let Ok(src) = moxcms::ColorProfile::new_from_slice(icc) else {
        return false;
    };
    if src.color_space != moxcms::DataColorSpace::Rgb {
        return false;
    }
    let dst = moxcms::ColorProfile::new_srgb();
    let Ok(t) = src.create_transform_8bit(
        layout,
        &dst,
        layout,
        moxcms::TransformOptions::default(),
    ) else {
        return false;
    };
    let mut out = vec![0u8; rgba.len()];
    if t.transform(rgba, &mut out).is_err() {
        return false;
    }
    rgba.copy_from_slice(&out);
    true
}

fn apply_icc(rgba: &mut [u8], icc: Option<&[u8]>, meta: &mut ImageMeta) {
    apply_icc_layout(rgba, icc, meta, moxcms::Layout::Rgba)
}

fn apply_icc_layout(px: &mut [u8], icc: Option<&[u8]>, meta: &mut ImageMeta, layout: moxcms::Layout) {
    let Some(icc) = icc else {
        return;
    };
    let desc = metadata::icc_description(icc);
    meta.icc_description = desc.clone().or_else(|| Some("ICC".to_string()));
    if metadata::icc_is_srgb(icc, desc.as_deref()) {
        return;
    }
    meta.icc_converted = convert_icc_to_srgb(px, icc, layout);
}

fn color_type_label(ct: image::ColorType) -> String {
    use image::ColorType::*;
    match ct {
        L8 => "Gray 8-bit",
        La8 => "Gray+Alpha 8-bit",
        Rgb8 => "RGB 8-bit",
        Rgba8 => "RGBA 8-bit",
        L16 => "Gray 16-bit",
        La16 => "Gray+Alpha 16-bit",
        Rgb16 => "RGB 16-bit",
        Rgba16 => "RGBA 16-bit",
        Rgb32F => "RGB 32-bit float",
        Rgba32F => "RGBA 32-bit float",
        _ => "Unknown",
    }
    .to_string()
}

fn image_format(fmt: SniffedFormat) -> Option<image::ImageFormat> {
    Some(match fmt {
        SniffedFormat::Png => image::ImageFormat::Png,
        SniffedFormat::Jpeg => image::ImageFormat::Jpeg,
        SniffedFormat::Gif => image::ImageFormat::Gif,
        SniffedFormat::WebP => image::ImageFormat::WebP,
        SniffedFormat::Bmp => image::ImageFormat::Bmp,
        SniffedFormat::Ico => image::ImageFormat::Ico,
        SniffedFormat::Tga => image::ImageFormat::Tga,
        _ => return None,
    })
}

struct Still {
    w: u32,
    h: u32,
    px: Vec<Color32>,
}

impl Still {
    fn oriented(px: Vec<Color32>, w: u32, h: u32, orientation: u8) -> Still {
        if orientation > 1 {
            let (out, ow, oh) = metadata::apply_orientation(&px, w as usize, h as usize, orientation);
            return Still { w: ow as u32, h: oh as u32, px: out };
        }
        Still { w, h, px }
    }
}

fn decode_still_rust(bytes: &[u8], fmt: image::ImageFormat, meta: &mut ImageMeta) -> Result<Still, String> {
    let mut reader = image::ImageReader::with_format(Cursor::new(bytes), fmt);
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(2 * 1024 * 1024 * 1024);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(|e| e.to_string())?;
    meta.color_type = Some(color_type_label(decoder.color_type()));
    let icc = decoder.icc_profile().ok().flatten();
    let exif = decoder.exif_metadata().ok().flatten();
    let img = image::DynamicImage::from_decoder(decoder).map_err(|e| e.to_string())?;
    let (w, h) = (img.width(), img.height());
    // Go straight from the decoder's own layout to Color32: no RGBA8 intermediate copy, and
    // opaque formats skip premultiplication entirely.
    let px = match img {
        image::DynamicImage::ImageRgb8(buf) => {
            let mut raw = buf.into_raw();
            apply_icc_layout(&mut raw, icc.as_deref(), meta, moxcms::Layout::Rgb);
            par_convert(&raw, 3, |s| Color32::from_rgb(s[0], s[1], s[2]))
        }
        image::DynamicImage::ImageLuma8(buf) => {
            let raw = buf.into_raw();
            if let Some(icc) = icc.as_deref() {
                meta.icc_description = metadata::icc_description(icc).or_else(|| Some("ICC".into()));
            }
            par_convert(&raw, 1, |s| Color32::from_gray(s[0]))
        }
        other => {
            let mut raw = other.into_rgba8().into_raw();
            apply_icc(&mut raw, icc.as_deref(), meta);
            premultiply(&raw)
        }
    };

    let mut orientation = 1;
    if let Some(ex) = exif.as_deref() {
        orientation = metadata::exif_orientation(ex);
        let (rows, prompt) = metadata::parse_exif_rows(ex);
        meta.exif = rows;
        if let Some(p) = prompt {
            meta.text_chunks.push(("UserComment".to_string(), p));
        }
    }
    meta.orientation = orientation;
    Ok(Still::oriented(px, w, h, orientation))
}

fn normalize_delay(ms: u32) -> u32 {
    if ms <= 10 {
        100
    } else {
        ms
    }
}

/// Decode animated GIF / WebP / APNG into full-canvas frames (capped by `MAX_ANIM_BYTES`).
fn collect_anim<'a>(
    frames: image::Frames<'a>,
    meta: &mut ImageMeta,
) -> Result<(u32, u32, Vec<Frame>, bool), String> {
    let mut out = Vec::new();
    let mut total = 0usize;
    let mut truncated = false;
    let (mut w, mut h) = (0u32, 0u32);
    for f in frames {
        let f = f.map_err(|e| e.to_string())?;
        let (num, den) = f.delay().numer_denom_ms();
        let delay = normalize_delay(if den == 0 { 100 } else { num / den });
        let buf = f.into_buffer();
        w = buf.width();
        h = buf.height();
        total += buf.len();
        if total > MAX_ANIM_BYTES && !out.is_empty() {
            truncated = true;
            break;
        }
        out.push(Frame {
            pixels: premultiply(buf.as_raw()),
            delay_ms: delay,
        });
    }
    if out.is_empty() {
        return Err("animation has no frames".into());
    }
    meta.frame_count = out.len();
    meta.anim_duration_ms = out.iter().map(|f| f.delay_ms as u64).sum();
    Ok((w, h, out, truncated))
}

fn fontdb() -> Arc<usvg::fontdb::Database> {
    static DB: OnceLock<Arc<usvg::fontdb::Database>> = OnceLock::new();
    DB.get_or_init(|| {
        let mut db = usvg::fontdb::Database::new();
        db.load_system_fonts();
        db.set_sans_serif_family("Segoe UI");
        Arc::new(db)
    })
    .clone()
}

pub fn parse_svg(bytes: &[u8], path: &Path) -> Result<usvg::Tree, String> {
    let mut opt = usvg::Options {
        resources_dir: path.parent().map(|p| p.to_path_buf()),
        ..Default::default()
    };
    let needs_text = bytes.windows(5).any(|w| w == b"<text") || bytes.starts_with(&[0x1F, 0x8B]);
    if needs_text {
        opt.fontdb = fontdb();
    }
    usvg::Tree::from_data(bytes, &opt).map_err(|e| format!("SVG: {e}"))
}

/// Rasterize an SVG tree into exactly `w`×`h` premultiplied pixels.
pub fn rasterize_svg(tree: &usvg::Tree, w: u32, h: u32) -> Vec<Color32> {
    let w = w.max(1);
    let h = h.max(1);
    let Some(mut pixmap) = tiny_skia::Pixmap::new(w, h) else {
        return vec![Color32::TRANSPARENT; (w * h) as usize];
    };
    let size = tree.size();
    let t = tiny_skia::Transform::from_scale(w as f32 / size.width(), h as f32 / size.height());
    resvg::render(tree, t, &mut pixmap.as_mut());
    pixmap
        .pixels()
        .iter()
        .map(|p| Color32::from_rgba_premultiplied(p.red(), p.green(), p.blue(), p.alpha()))
        .collect()
}

pub fn svg_base_size(tree: &usvg::Tree) -> (u32, u32) {
    let s = tree.size();
    let longest = s.width().max(s.height()).max(1.0);
    let scale = (SVG_BASE_MAX_SIDE / longest).min(4.0);
    (
        (s.width() * scale).round().max(1.0) as u32,
        (s.height() * scale).round().max(1.0) as u32,
    )
}

fn from_wic(path: &Path, meta: &mut ImageMeta) -> Result<Still, String> {
    let mut img = crate::wic::decode(path)?;
    meta.decoder = if img.container == "HEIF" { "WIC · HEIF" } else { "WIC" };
    meta.color_type = Some("RGBA 8-bit".into());
    meta.orientation = img.orientation;
    apply_icc(&mut img.rgba, img.icc.as_deref(), meta);
    let px = premultiply(&img.rgba);
    drop(img.rgba);
    Ok(Still::oriented(px, img.width, img.height, img.orientation))
}

pub fn decode_file(path: &Path) -> Result<DecodedImage, String> {
    decode_impl(path, None)
}

/// Decode `path` for a prefetch slot. A large still raster (> 2x the preview pixel count) that
/// needs more than `full_if_within` bytes is immediately Lanczos3-downscaled to fit
/// `preview_max` inside the worker thread, so it uses ~3–5 MB instead of 33+ MB (4K).
pub fn decode_file_with_limit(
    path: &Path,
    preview_max: (u32, u32),
    full_if_within: usize,
) -> Result<DecodedImage, String> {
    decode_impl(path, Some((preview_max, full_if_within)))
}

fn decode_impl(path: &Path, limit: Option<((u32, u32), usize)>) -> Result<DecodedImage, String> {
    let t0 = Instant::now();
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let file_size = bytes.len() as u64;
    let format = sniff(&bytes, path);
    let mut meta = ImageMeta {
        orientation: 1,
        frame_count: 1,
        decoder: "Rust",
        ..Default::default()
    };

    let finish = |w: u32,
                  h: u32,
                  frames: Vec<Frame>,
                  meta: ImageMeta,
                  svg: Option<Arc<usvg::Tree>>,
                  truncated: bool,
                  logical: (u32, u32)| {
        let has_alpha = frames.iter().any(|f| any_transparent(&f.pixels));
        let mut out = DecodedImage {
            path: path.to_path_buf(),
            width: logical.0,
            height: logical.1,
            raster_w: w,
            raster_h: h,
            frames,
            format,
            file_size,
            meta,
            svg,
            truncated_anim: truncated,
            is_preview: false,
            has_alpha,
            decode_ms: t0.elapsed().as_secs_f32() * 1000.0,
        };
        if let Some(((mw, mh), full_if_within)) = limit {
            if out.byte_size() > full_if_within
                && !out.is_animated()
                && out.svg.is_none()
                && mw > 0
                && mh > 0
                && (out.raster_w as u64) * (out.raster_h as u64) > (mw as u64) * (mh as u64) * 2
            {
                let (tw, th) = crate::resample::fit_within(out.raster_w, out.raster_h, mw, mh);
                if (tw < out.raster_w || th < out.raster_h) && tw > 0 && th > 0 {
                    if let Some(f) = out.frames.first_mut() {
                        if let Some(small) =
                            crate::resample::lanczos3(&f.pixels, out.raster_w, out.raster_h, tw, th)
                        {
                            f.pixels = small;
                            out.raster_w = tw;
                            out.raster_h = th;
                            out.is_preview = true;
                        }
                    }
                }
            }
        }
        out
    };

    // --- Text metadata that lives outside pixel decoders ---
    match format {
        SniffedFormat::Png => meta.text_chunks.extend(metadata::png_text_chunks(&bytes)),
        SniffedFormat::Jpeg => {
            for c in metadata::jpeg_comments(&bytes) {
                meta.text_chunks.push(("Comment".into(), c));
            }
        }
        _ => {}
    }

    // --- SVG ---
    if format == SniffedFormat::Svg {
        let tree = parse_svg(&bytes, path)?;
        let s = tree.size();
        let logical = (s.width().ceil().max(1.0) as u32, s.height().ceil().max(1.0) as u32);
        let (bw, bh) = svg_base_size(&tree);
        let pixels = rasterize_svg(&tree, bw, bh);
        meta.decoder = "resvg";
        meta.color_type = Some("Vector".into());
        return Ok(finish(
            bw,
            bh,
            vec![Frame { pixels, delay_ms: 0 }],
            meta,
            Some(Arc::new(tree)),
            false,
            logical,
        ));
    }

    // --- Camera RAW embedded JPEG preview (fast path) with WIC fallback ---
    if format == SniffedFormat::Raw {
        if let Some(raw) = crate::raw::extract_embedded_jpegs(&bytes) {
            let decoded = raw.jpegs.iter().find_map(|jpeg| {
                let mut m = meta.clone();
                let still = decode_still_rust(jpeg, image::ImageFormat::Jpeg, &mut m).ok()?;
                Some((still, m))
            });
            if let Some((mut still, m)) = decoded {
                meta = m;
                if meta.orientation == 1 {
                    if let Some(o) = raw.container_orientation.filter(|&o| o > 1) {
                        still = Still::oriented(still.px, still.w, still.h, o);
                        meta.orientation = o;
                    }
                }
                if meta.exif.is_empty() {
                    let (rows, prompt) = metadata::parse_exif_rows(&bytes);
                    meta.exif = rows;
                    if let Some(p) = prompt {
                        meta.text_chunks.push(("UserComment".to_string(), p));
                    }
                }
                meta.decoder = "RAW preview";
                return Ok(finish(
                    still.w,
                    still.h,
                    vec![Frame { pixels: still.px, delay_ms: 0 }],
                    meta,
                    None,
                    false,
                    (still.w, still.h),
                ));
            }
        }
        let still = from_wic(path, &mut meta)?;
        return Ok(finish(
            still.w,
            still.h,
            vec![Frame { pixels: still.px, delay_ms: 0 }],
            meta,
            None,
            false,
            (still.w, still.h),
        ));
    }

    // --- PSD composite ---
    if format == SniffedFormat::Psd {
        match crate::psd::decode_composite(&bytes) {
            Ok(mut psd) => {
                meta.decoder = "PSD composite";
                meta.color_type = Some(format!("{} composite", psd.mode_label));
                apply_icc(&mut psd.rgba, psd.icc.as_deref(), &mut meta);
                let px = premultiply(&psd.rgba);
                return Ok(finish(
                    psd.width,
                    psd.height,
                    vec![Frame { pixels: px, delay_ms: 0 }],
                    meta,
                    None,
                    false,
                    (psd.width, psd.height),
                ));
            }
            Err(e) => {
                // Some codecs (e.g. installed PSD WIC codecs) may still manage.
                let s = from_wic(path, &mut meta).map_err(|_| e)?;
                return Ok(finish(s.w, s.h, vec![Frame { pixels: s.px, delay_ms: 0 }], meta, None, false, (s.w, s.h)));
            }
        }
    }

    // --- Animations ---
    let anim = match format {
        SniffedFormat::Gif => image::codecs::gif::GifDecoder::new(Cursor::new(&bytes))
            .ok()
            .map(|d| d.into_frames()),
        SniffedFormat::WebP => image::codecs::webp::WebPDecoder::new(Cursor::new(&bytes))
            .ok()
            .filter(|d| d.has_animation())
            .map(|d| d.into_frames()),
        SniffedFormat::Png => image::codecs::png::PngDecoder::new(Cursor::new(&bytes))
            .ok()
            .filter(|d| d.is_apng().unwrap_or(false))
            .and_then(|d| d.apng().ok())
            .map(|d| d.into_frames()),
        _ => None,
    };
    if let Some(frames) = anim {
        meta.color_type = Some("RGBA 8-bit".into());
        let (w, h, frames, truncated) = collect_anim(frames, &mut meta)?;
        if frames.len() > 1 {
            return Ok(finish(w, h, frames, meta, None, truncated, (w, h)));
        }
        // Single-frame GIF etc: fall through to the still path is unnecessary; reuse frame.
        meta.frame_count = 1;
        meta.anim_duration_ms = 0;
        return Ok(finish(w, h, frames, meta, None, false, (w, h)));
    }

    // --- Stills via pure-Rust decoders, WIC as fallback ---
    let rust_format = match format {
        // TIFF / AVIF / HEIF / JPEG XL go straight to the Windows codecs (WIC).
        SniffedFormat::Tiff | SniffedFormat::Avif | SniffedFormat::Heif | SniffedFormat::Jxl => None,
        _ => image_format(format).or_else(|| image::guess_format(&bytes).ok()),
    };
    let still = match rust_format {
        Some(fmt) => match decode_still_rust(&bytes, fmt, &mut meta) {
            Ok(s) => s,
            Err(rust_err) => from_wic(path, &mut meta)
                .map_err(|wic_err| format!("{rust_err} / {wic_err}"))?,
        },
        None => from_wic(path, &mut meta)?,
    };
    Ok(finish(
        still.w,
        still.h,
        vec![Frame { pixels: still.px, delay_ms: 0 }],
        meta,
        None,
        false,
        (still.w, still.h),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn premultiply_roundtrip_opaque_and_transparent() {
        let rgba = [10u8, 20, 30, 255, 200, 100, 50, 0, 255, 255, 255, 128];
        let px = premultiply(&rgba);
        assert_eq!(px[0], Color32::from_rgb(10, 20, 30));
        assert_eq!(px[1], Color32::TRANSPARENT);
        assert_eq!(px[2].a(), 128);
        let back = unpremultiply(&px);
        assert_eq!(&back[0..4], &[10, 20, 30, 255]);
        assert_eq!(back[11], 128);
        assert_eq!(&back[8..12], &[255, 255, 255, 128]);
    }

    #[test]
    fn half_transparent_pixels_blend_like_a_browser() {
        for (c, a) in [([255u8, 255, 255], 128u8), ([200, 100, 50], 128), ([10, 20, 30], 200), ([128, 128, 128], 64)] {
            let px = premultiply_one(c[0], c[1], c[2], a);
            for (i, bg) in [9.0f32, 9.0, 11.0].into_iter().enumerate() {
                let alpha = a as f32 / 255.0;
                let shown = px[i] as f32 + bg * (1.0 - alpha); // what the shader does
                let expected = c[i] as f32 * alpha + bg * (1.0 - alpha);
                assert!((shown - expected).abs() <= 0.51, "{c:?} a={a}: {shown} vs {expected}");
            }
        }
        // Half-transparent and up: the picker / clipboard get the original value back to ±1.
        for a in 128..=255u8 {
            for v in 0..=255u8 {
                let back = unpremultiply_one(premultiply_one(v, v, v, a));
                assert!(back[0].abs_diff(v) <= 1 && back[3] == a);
            }
        }
    }

    #[test]
    fn a_single_transparent_pixel_is_noticed() {
        let mut px = vec![Color32::from_rgb(1, 2, 3); 10_000];
        assert!(!any_transparent(&px));
        px[9_998] = Color32::from_rgba_premultiplied(0, 0, 0, 254);
        assert!(any_transparent(&px));
    }

    #[test]
    fn decodes_png_with_text_and_exif_orientation() {
        // Build a 2x1 PNG (red, blue) via the image crate, then splice in tEXt + eXIf.
        let img = image::RgbaImage::from_raw(2, 1, vec![255, 0, 0, 255, 0, 0, 255, 255]).unwrap();
        let mut png = Vec::new();
        img.write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        // Insert chunks right after IHDR (8 sig + 25 IHDR).
        let mut out = png[..33].to_vec();
        let push_chunk = |out: &mut Vec<u8>, ty: &[u8], data: &[u8]| {
            out.extend_from_slice(&(data.len() as u32).to_be_bytes());
            let mut crc_data = ty.to_vec();
            crc_data.extend_from_slice(data);
            out.extend_from_slice(ty);
            out.extend_from_slice(data);
            out.extend_from_slice(&crc32(&crc_data).to_be_bytes());
        };
        push_chunk(&mut out, b"tEXt", b"parameters\0a cat, best quality");
        // Little-endian TIFF with Orientation = 6 (rotate 90 CW)
        let mut tiff = b"II*\0".to_vec();
        tiff.extend_from_slice(&8u32.to_le_bytes());
        tiff.extend_from_slice(&1u16.to_le_bytes());
        tiff.extend_from_slice(&0x0112u16.to_le_bytes());
        tiff.extend_from_slice(&3u16.to_le_bytes());
        tiff.extend_from_slice(&1u32.to_le_bytes());
        tiff.extend_from_slice(&6u16.to_le_bytes());
        tiff.extend_from_slice(&[0, 0, 0, 0, 0, 0]);
        push_chunk(&mut out, b"eXIf", &tiff);
        out.extend_from_slice(&png[33..]);

        let dir = std::env::temp_dir().join(format!("rv_decode_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("t.png");
        std::fs::write(&p, &out).unwrap();
        let d = decode_file(&p).unwrap();
        let _ = std::fs::remove_dir_all(&dir);

        assert_eq!(d.format, SniffedFormat::Png);
        assert_eq!(d.meta.orientation, 6);
        assert_eq!((d.width, d.height), (1, 2)); // rotated
        assert_eq!(d.frames[0].pixels[0], Color32::from_rgb(255, 0, 0));
        assert_eq!(d.frames[0].pixels[1], Color32::from_rgb(0, 0, 255));
        assert_eq!(d.meta.text_chunks[0].0, "parameters");
    }

    fn crc32(data: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFFu32;
        for &b in data {
            crc ^= b as u32;
            for _ in 0..8 {
                crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
            }
        }
        !crc
    }

    #[test]
    fn rasterizes_svg_at_requested_size() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="5"><rect width="10" height="5" fill="#ff0000"/></svg>"##;
        let tree = parse_svg(svg, Path::new("a.svg")).unwrap();
        let px = rasterize_svg(&tree, 40, 20);
        assert_eq!(px.len(), 800);
        assert_eq!(px[0], Color32::from_rgb(255, 0, 0));
        assert_eq!(svg_base_size(&tree), (40, 20)); // small icons upscale x4
    }

    #[test]
    fn decodes_multiple_formats_unicode_paths_and_animations() {
        let dir = std::env::temp_dir().join(format!("rv_dec_fmt_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let rgba = image::RgbaImage::from_fn(12, 8, |x, y| {
            image::Rgba([(x * 20) as u8, (y * 30) as u8, 128, if x == 0 { 128 } else { 255 }])
        });
        let rgb = image::RgbImage::from_fn(12, 8, |x, y| {
            image::Rgb([(x * 20) as u8, (y * 30) as u8, 200])
        });

        let p_png = dir.join("日本語_透過.png");
        rgba.save(&p_png).unwrap();
        let d_png = decode_file(&p_png).unwrap();
        assert_eq!((d_png.width, d_png.height), (12, 8));
        assert!(d_png.has_alpha);
        assert_eq!(d_png.format, SniffedFormat::Png);

        let p_jpg = dir.join("写真.jpg");
        rgb.save(&p_jpg).unwrap();
        let d_jpg = decode_file(&p_jpg).unwrap();
        assert_eq!((d_jpg.width, d_jpg.height), (12, 8));
        assert_eq!(d_jpg.format, SniffedFormat::Jpeg);

        let p_bmp = dir.join("img.bmp");
        rgb.save(&p_bmp).unwrap();
        assert_eq!(decode_file(&p_bmp).unwrap().format, SniffedFormat::Bmp);

        let p_tga = dir.join("img.tga");
        rgba.save(&p_tga).unwrap();
        assert_eq!(decode_file(&p_tga).unwrap().format, SniffedFormat::Tga);

        let p_ico = dir.join("img.ico");
        rgba.save(&p_ico).unwrap();
        assert_eq!(decode_file(&p_ico).unwrap().format, SniffedFormat::Ico);

        let p_webp = dir.join("img.webp");
        rgba.save(&p_webp).unwrap();
        assert_eq!(decode_file(&p_webp).unwrap().format, SniffedFormat::WebP);

        // 2-frame animated GIF
        let p_gif = dir.join("anim.gif");
        {
            let f = std::fs::File::create(&p_gif).unwrap();
            let mut enc = image::codecs::gif::GifEncoder::new(f);
            let f1 = image::Frame::new(image::RgbaImage::from_pixel(6, 4, image::Rgba([255, 0, 0, 255])));
            let f2 = image::Frame::new(image::RgbaImage::from_pixel(6, 4, image::Rgba([0, 0, 255, 255])));
            enc.encode_frames([f1, f2]).unwrap();
        }
        let d_gif = decode_file(&p_gif).unwrap();
        assert!(d_gif.is_animated());
        assert_eq!(d_gif.frames.len(), 2);

        // Synthetic TIFF RAW (.nef) with real embedded 12x8 JPEG + container orientation 6 (90° CW -> 8x12)
        let jpeg_bytes = std::fs::read(&p_jpg).unwrap();
        let mut raw = Vec::new();
        raw.extend_from_slice(b"II");
        raw.extend_from_slice(&42u16.to_le_bytes());
        raw.extend_from_slice(&8u32.to_le_bytes());
        raw.extend_from_slice(&3u16.to_le_bytes());
        let data_off = 8u32 + 2 + 3 * 12 + 4;
        // Orientation = 6
        raw.extend_from_slice(&0x0112u16.to_le_bytes());
        raw.extend_from_slice(&3u16.to_le_bytes());
        raw.extend_from_slice(&1u32.to_le_bytes());
        raw.extend_from_slice(&6u32.to_le_bytes());
        // JPEGInterchangeFormat
        raw.extend_from_slice(&0x0201u16.to_le_bytes());
        raw.extend_from_slice(&4u16.to_le_bytes());
        raw.extend_from_slice(&1u32.to_le_bytes());
        raw.extend_from_slice(&data_off.to_le_bytes());
        // JPEGInterchangeFormatLength
        raw.extend_from_slice(&0x0202u16.to_le_bytes());
        raw.extend_from_slice(&4u16.to_le_bytes());
        raw.extend_from_slice(&1u32.to_le_bytes());
        raw.extend_from_slice(&(jpeg_bytes.len() as u32).to_le_bytes());
        raw.extend_from_slice(&0u32.to_le_bytes());
        raw.extend_from_slice(&jpeg_bytes);

        let p_nef = dir.join("camera.nef");
        std::fs::write(&p_nef, &raw).unwrap();
        let d_raw = decode_file(&p_nef).unwrap();
        assert_eq!(d_raw.format, SniffedFormat::Raw);
        assert_eq!(d_raw.meta.decoder, "RAW preview");
        assert_eq!(d_raw.meta.orientation, 6);
        assert_eq!((d_raw.width, d_raw.height), (8, 12));

        // CR2 style: IFD0 strip = real preview, IFD1 strip = larger lossless sensor data.
        let mut sensor = vec![0xFFu8, 0xD8, 0xFF, 0xC4, 0, 4, 0, 0, 0xFF, 0xC3];
        sensor.resize(200_000, 0x55);
        let mut preview = Vec::new();
        image::RgbImage::from_fn(300, 200, |x, y| image::Rgb([x as u8, y as u8, 99]))
            .write_to(&mut Cursor::new(&mut preview), image::ImageFormat::Jpeg)
            .unwrap();
        let (ifd1, preview_off) = (46u32, 76u32);
        let mut cr2 = b"II*\0\x10\0\0\0CR\x02\0\0\0\0\0".to_vec();
        for (off, len, next) in [
            (preview_off, preview.len() as u32, ifd1),
            (preview_off + preview.len() as u32, sensor.len() as u32, 0),
        ] {
            cr2.extend_from_slice(&2u16.to_le_bytes());
            for (tag, v) in [(0x0111u16, off), (0x0117, len)] {
                cr2.extend_from_slice(&tag.to_le_bytes());
                cr2.extend_from_slice(&4u16.to_le_bytes());
                cr2.extend_from_slice(&1u32.to_le_bytes());
                cr2.extend_from_slice(&v.to_le_bytes());
            }
            cr2.extend_from_slice(&next.to_le_bytes());
        }
        cr2.extend_from_slice(&preview);
        cr2.extend_from_slice(&sensor);
        let p_cr2 = dir.join("camera.cr2");
        std::fs::write(&p_cr2, &cr2).unwrap();
        let d_cr2 = decode_file(&p_cr2).unwrap();
        assert_eq!((d_cr2.width, d_cr2.height), (300, 200));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_and_truncated_files_fail_without_panicking() {
        let dir = std::env::temp_dir().join(format!("rv_corrupt_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let cases: &[(&str, &[u8])] = &[
            ("empty.png", b""),
            ("trunc.png", b"\x89PNG\r\n\x1a\n\0\0\0"),
            ("trunc.jpg", b"\xFF\xD8\xFF\xE0\0\x10JFIF"),
            ("trunc.gif", b"GIF89a\x01\0"),
            ("trunc.webp", b"RIFF\x10\0\0\0WEBP"),
            ("trunc.psd", b"8BPS\0\x01\0\0\0"),
            ("trunc.svg", b"<svg xmlns='http://www.w3.org/2000/svg'><rect"),
            ("trunc.nef", b"II*\0\x08\0\0\0\x01\0"),
        ];
        for (name, data) in cases {
            let p = dir.join(name);
            std::fs::write(&p, data).unwrap();
            assert!(decode_file(&p).is_err(), "{name} should return Err");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
