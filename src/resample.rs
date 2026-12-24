//! High-quality SIMD downscaling (Lanczos3) for crisp fit-to-window display.

use egui::Color32;
use fast_image_resize::images::{Image, ImageRef};
use fast_image_resize::{FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer};

/// Resample premultiplied pixels from `sw`×`sh` to exactly `dw`×`dh` using Lanczos3.
/// Works directly on premultiplied data (which is the correct space for filtering alpha).
pub fn lanczos3(src: &[Color32], sw: u32, sh: u32, dw: u32, dh: u32) -> Option<Vec<Color32>> {
    if sw == 0 || sh == 0 || dw == 0 || dh == 0 || src.len() != (sw * sh) as usize {
        return None;
    }
    if sw == dw && sh == dh {
        return Some(src.to_vec());
    }
    // SAFETY: Color32 is #[repr(C)] [u8; 4] with alignment 1.
    let bytes: &[u8] =
        unsafe { std::slice::from_raw_parts(src.as_ptr() as *const u8, src.len() * 4) };
    let src_img = ImageRef::new(sw, sh, bytes, PixelType::U8x4).ok()?;
    let mut dst = Image::new(dw, dh, PixelType::U8x4);
    let mut resizer = Resizer::new();
    let opts = ResizeOptions::new()
        .resize_alg(ResizeAlg::Convolution(FilterType::Lanczos3))
        .use_alpha(false);
    resizer.resize(&src_img, &mut dst, &opts).ok()?;
    // Lanczos ringing can push color above alpha in premultiplied space: clamp.
    Some(
        dst.buffer()
            .chunks_exact(4)
            .map(|c| {
                let a = c[3];
                Color32::from_rgba_premultiplied(c[0].min(a), c[1].min(a), c[2].min(a), a)
            })
            .collect(),
    )
}

/// Fit `w`×`h` inside `max_w`×`max_h` keeping aspect (never upscales).
pub fn fit_within(w: u32, h: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    if w <= max_w && h <= max_h {
        return (w, h);
    }
    let s = (max_w as f64 / w as f64).min(max_h as f64 / h as f64);
    (
        ((w as f64 * s).round() as u32).max(1),
        ((h as f64 * s).round() as u32).max(1),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lanczos_downscale_keeps_flat_color_and_size() {
        let src = vec![Color32::from_rgb(40, 120, 200); 64 * 32];
        let out = lanczos3(&src, 64, 32, 16, 8).unwrap();
        assert_eq!(out.len(), 128);
        for c in out {
            assert_eq!(c, Color32::from_rgb(40, 120, 200));
        }
        assert_eq!(fit_within(8000, 2000, 4000, 4000), (4000, 1000));
        assert_eq!(fit_within(100, 50, 4000, 4000), (100, 50));
    }
}
