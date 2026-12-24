//! Bit-exact OpenGL canvas renderer for RustViewer.
//!
//! Why a custom `egui_glow` callback instead of `egui::Painter::mesh`?
//! `egui_glow` stores textures in `GL_SRGB8_ALPHA8` and blends in linear space, which rounds
//! roughly 8% of 8-bit sRGB channel values by ±1 even at 100% zoom.
//! Here we upload straight `GL_RGBA8` bytes (zero 33 MB `ColorImage` clone!) and draw with
//! `GL_FRAMEBUFFER_SRGB` and `GL_BLEND` disabled: opaque pixels pass through unmodified
//! (0/256 error across every channel value 0..=255), while transparent pixels composite over
//! `BG_CANVAS` or an 8×8 dark checkerboard directly in the fragment shader.

use std::sync::{Arc, Mutex};

use eframe::glow::{self, HasContext};
use egui::{Color32, Pos2, Rect};

use crate::storage::Interpolation;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TexSlot {
    MainFull = 0,
    MainFit = 1,
    CompareFull = 2,
    CompareFit = 3,
}

const SLOT_COUNT: usize = 4;

struct GlTex {
    handle: glow::NativeTexture,
    w: u32,
    h: u32,
}

pub struct GlCanvas {
    program: glow::NativeProgram,
    vao: glow::NativeVertexArray,
    u_tex: Option<glow::NativeUniformLocation>,
    u_rot: Option<glow::NativeUniformLocation>,
    u_checker: Option<glow::NativeUniformLocation>,
    u_origin: Option<glow::NativeUniformLocation>,
    u_size: Option<glow::NativeUniformLocation>,
    slots: [Option<GlTex>; SLOT_COUNT],
}

#[derive(Debug, Clone, Copy)]
pub struct DrawParams {
    pub slot: TexSlot,
    /// Physical pixel rect of the image (top-left origin, Y down).
    pub phys_rect: Rect,
    /// Physical pixel clip rect (canvas or pane bounds, top-left origin, Y down).
    pub clip_rect: Rect,
    pub rotation: u8,
    pub nearest: bool,
    pub checker: bool,
}

const GLSL_CORE: &str = "#version 330 core\n";
const GLSL_ES: &str = "#version 300 es\nprecision highp float;\n";

const VS_BODY: &str = r#"
void main() {
    // Triangle strip covering the viewport (= the visible part of the image).
    vec2 p = vec2((gl_VertexID & 1) == 0 ? -1.0 : 1.0,
                  (gl_VertexID & 2) == 0 ?  1.0 : -1.0);
    gl_Position = vec4(p, 0.0, 1.0);
}
"#;

/// Texture coordinates come from the framebuffer position, not from vertex interpolation:
/// the viewport never exceeds the canvas, so deep zoom cannot hit `GL_MAX_VIEWPORT_DIMS`
/// (beyond it the driver silently shrinks the viewport and the picture is distorted or lost).
const FS_BODY: &str = r#"
uniform sampler2D u_tex;
uniform int u_rot;
uniform int u_checker;
uniform vec2 u_origin; // bottom-left corner of the whole image, framebuffer px
uniform vec2 u_size;   // size of the whole image, framebuffer px
out vec4 out_color;
void main() {
    // Screen top-left of the image is (0, 0), bottom-right is (1, 1)
    vec2 uv = (gl_FragCoord.xy - u_origin) / u_size;
    uv.y = 1.0 - uv.y;
    if (u_rot == 1) {
        uv = vec2(uv.y, 1.0 - uv.x);
    } else if (u_rot == 2) {
        uv = vec2(1.0 - uv.x, 1.0 - uv.y);
    } else if (u_rot == 3) {
        uv = vec2(1.0 - uv.y, uv.x);
    }
    vec4 tex = texture(u_tex, uv);
    if (tex.a >= 0.999) {
        // Bit-exact passthrough for opaque sRGB pixels.
        out_color = vec4(tex.rgb, 1.0);
    } else {
        vec3 bg = vec3(9.0 / 255.0, 9.0 / 255.0, 11.0 / 255.0);
        if (u_checker != 0) {
            vec2 local = floor((gl_FragCoord.xy - u_origin) / 8.0);
            float parity = mod(local.x + local.y, 2.0);
            bg = parity < 0.5
                ? vec3(46.0 / 255.0, 46.0 / 255.0, 52.0 / 255.0)
                : vec3(30.0 / 255.0, 30.0 / 255.0, 34.0 / 255.0);
        }
        out_color = vec4(clamp(tex.rgb + bg * (1.0 - tex.a), 0.0, 1.0), 1.0);
    }
}
"#;

/// Zero-copy view of `Color32` slice as RGBA8 bytes (`Color32` is a 4-byte `[u8; 4]` wrapper).
#[inline]
pub fn color32_as_bytes(pixels: &[Color32]) -> &[u8] {
    const _: () = assert!(std::mem::size_of::<Color32>() == 4);
    const _: () = assert!(std::mem::align_of::<Color32>() == 1);
    unsafe { std::slice::from_raw_parts(pixels.as_ptr() as *const u8, pixels.len() * 4) }
}

unsafe fn compile_shader(gl: &glow::Context, ty: u32, src: &str) -> Result<glow::NativeShader, String> {
    let sh = gl.create_shader(ty).map_err(|e| e.to_string())?;
    gl.shader_source(sh, src);
    gl.compile_shader(sh);
    if !gl.get_shader_compile_status(sh) {
        let log = gl.get_shader_info_log(sh);
        gl.delete_shader(sh);
        return Err(log);
    }
    Ok(sh)
}

impl GlCanvas {
    pub fn new(gl: &glow::Context) -> Result<Self, String> {
        unsafe {
            let header = if gl.version().is_embedded { GLSL_ES } else { GLSL_CORE };
            let vs = compile_shader(gl, glow::VERTEX_SHADER, &format!("{header}{VS_BODY}"))?;
            let fs = match compile_shader(gl, glow::FRAGMENT_SHADER, &format!("{header}{FS_BODY}")) {
                Ok(s) => s,
                Err(e) => {
                    gl.delete_shader(vs);
                    return Err(e);
                }
            };
            let program = gl.create_program().map_err(|e| e.to_string())?;
            gl.attach_shader(program, vs);
            gl.attach_shader(program, fs);
            gl.link_program(program);
            gl.delete_shader(vs);
            gl.delete_shader(fs);
            if !gl.get_program_link_status(program) {
                let log = gl.get_program_info_log(program);
                gl.delete_program(program);
                return Err(log);
            }
            let vao = gl.create_vertex_array().map_err(|e| e.to_string())?;
            let u_tex = gl.get_uniform_location(program, "u_tex");
            let u_rot = gl.get_uniform_location(program, "u_rot");
            let u_checker = gl.get_uniform_location(program, "u_checker");
            let u_origin = gl.get_uniform_location(program, "u_origin");
            let u_size = gl.get_uniform_location(program, "u_size");
            Ok(Self {
                program,
                vao,
                u_tex,
                u_rot,
                u_checker,
                u_origin,
                u_size,
                slots: [None, None, None, None],
            })
        }
    }

    pub fn has_slot(&self, slot: TexSlot) -> bool {
        self.slots[slot as usize].is_some()
    }

    /// Upload straight RGBA8 pixels into `slot` without mipmaps and without CPU cloning.
    pub fn upload(&mut self, gl: &glow::Context, slot: TexSlot, w: u32, h: u32, pixels: &[Color32]) {
        if w == 0 || h == 0 || pixels.len() != (w as usize) * (h as usize) {
            return;
        }
        let idx = slot as usize;
        let bytes = color32_as_bytes(pixels);
        unsafe {
            let prev_unpack = gl.get_parameter_i32(glow::UNPACK_ALIGNMENT);
            gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);

            let reuse = self.slots[idx]
                .as_ref()
                .is_some_and(|t| t.w == w && t.h == h);
            if reuse {
                let handle = self.slots[idx].as_ref().unwrap().handle;
                gl.bind_texture(glow::TEXTURE_2D, Some(handle));
                gl.tex_sub_image_2d(
                    glow::TEXTURE_2D,
                    0,
                    0,
                    0,
                    w as i32,
                    h as i32,
                    glow::RGBA,
                    glow::UNSIGNED_BYTE,
                    glow::PixelUnpackData::Slice(Some(bytes)),
                );
            } else {
                if let Some(old) = self.slots[idx].take() {
                    gl.delete_texture(old.handle);
                }
                if let Ok(handle) = gl.create_texture() {
                    gl.bind_texture(glow::TEXTURE_2D, Some(handle));
                    gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE as i32);
                    gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE as i32);
                    gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_BASE_LEVEL, 0);
                    gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAX_LEVEL, 0);
                    gl.tex_image_2d(
                        glow::TEXTURE_2D,
                        0,
                        glow::RGBA8 as i32,
                        w as i32,
                        h as i32,
                        0,
                        glow::RGBA,
                        glow::UNSIGNED_BYTE,
                        glow::PixelUnpackData::Slice(Some(bytes)),
                    );
                    self.slots[idx] = Some(GlTex { handle, w, h });
                }
            }
            gl.bind_texture(glow::TEXTURE_2D, None);
            gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, prev_unpack);
        }
    }

    /// Release GPU texture memory immediately.
    pub fn clear_slot(&mut self, gl: &glow::Context, slot: TexSlot) {
        if let Some(old) = self.slots[slot as usize].take() {
            unsafe {
                gl.delete_texture(old.handle);
            }
        }
    }

    pub fn draw(&self, gl: &glow::Context, fb_height: i32, p: DrawParams) {
        let Some(tex) = self.slots[p.slot as usize].as_ref() else {
            return;
        };
        let x0 = p.phys_rect.min.x.round() as i32;
        let y0 = p.phys_rect.min.y.round() as i32;
        let dw = p.phys_rect.width().round().max(1.0) as i32;
        let dh = p.phys_rect.height().round().max(1.0) as i32;

        let Some((cx0, cy0, cw, ch)) = visible_px((x0, y0, dw, dh), p.clip_rect) else {
            return;
        };

        // OpenGL viewport / scissor use bottom-left origin.
        let gl_y = fb_height - (y0 + dh);
        let gl_cy = fb_height - (cy0 + ch);

        unsafe {
            let had_srgb = gl.is_enabled(glow::FRAMEBUFFER_SRGB);
            let had_blend = gl.is_enabled(glow::BLEND);
            let had_scissor = gl.is_enabled(glow::SCISSOR_TEST);
            let had_cull = gl.is_enabled(glow::CULL_FACE);

            if had_srgb {
                gl.disable(glow::FRAMEBUFFER_SRGB);
            }
            if had_blend {
                gl.disable(glow::BLEND);
            }
            if had_cull {
                gl.disable(glow::CULL_FACE);
            }
            gl.enable(glow::SCISSOR_TEST);
            gl.scissor(cx0, gl_cy, cw, ch);
            gl.viewport(cx0, gl_cy, cw, ch);

            gl.use_program(Some(self.program));
            gl.bind_vertex_array(Some(self.vao));
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(tex.handle));

            let filter = if p.nearest {
                glow::NEAREST as i32
            } else {
                glow::LINEAR as i32
            };
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, filter);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, filter);

            gl.uniform_1_i32(self.u_tex.as_ref(), 0);
            gl.uniform_1_i32(self.u_rot.as_ref(), (p.rotation % 4) as i32);
            gl.uniform_1_i32(self.u_checker.as_ref(), if p.checker { 1 } else { 0 });
            gl.uniform_2_f32(self.u_origin.as_ref(), x0 as f32, gl_y as f32);
            gl.uniform_2_f32(self.u_size.as_ref(), dw as f32, dh as f32);

            gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);

            gl.bind_texture(glow::TEXTURE_2D, None);
            gl.bind_vertex_array(None);
            gl.use_program(None);

            if had_cull {
                gl.enable(glow::CULL_FACE);
            }
            if !had_scissor {
                gl.disable(glow::SCISSOR_TEST);
            }
            if had_blend {
                gl.enable(glow::BLEND);
            }
            if had_srgb {
                gl.enable(glow::FRAMEBUFFER_SRGB);
            }
        }
    }

    /// Hardware GPU verification: renders all 256 sRGB channel values (0..=255) through our
    /// exact pipeline into an offscreen RGBA8 framebuffer and reads them back with `glReadPixels`.
    /// Returns `(mismatches, max_abs_diff)`.
    pub fn verify_bit_exact_on_gpu(&mut self, gl: &glow::Context) -> Result<(usize, u8), String> {
        let ramp: Vec<Color32> = (0u8..=255)
            .map(|v| Color32::from_rgb(v, 255 - v, v.wrapping_mul(3)))
            .collect();
        self.upload(gl, TexSlot::MainFull, 256, 1, &ramp);

        let mut out = vec![0u8; 256 * 4];
        unsafe {
            let fbo = gl.create_framebuffer().map_err(|e| e.to_string())?;
            let target = gl.create_texture().map_err(|e| e.to_string())?;
            gl.bind_texture(glow::TEXTURE_2D, Some(target));
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::RGBA8 as i32,
                256,
                1,
                0,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(None),
            );
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
            gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(target),
                0,
            );
            let status = gl.check_framebuffer_status(glow::FRAMEBUFFER);
            if status != glow::FRAMEBUFFER_COMPLETE {
                gl.bind_framebuffer(glow::FRAMEBUFFER, None);
                gl.delete_texture(target);
                gl.delete_framebuffer(fbo);
                return Err(format!("FBO incomplete: 0x{status:x}"));
            }

            let rect = Rect::from_min_size(Pos2::ZERO, egui::Vec2::new(256.0, 1.0));
            self.draw(
                gl,
                1,
                DrawParams {
                    slot: TexSlot::MainFull,
                    phys_rect: rect,
                    clip_rect: rect,
                    rotation: 0,
                    nearest: true,
                    checker: false,
                },
            );

            gl.read_pixels(
                0,
                0,
                256,
                1,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelPackData::Slice(Some(&mut out)),
            );

            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            gl.bind_texture(glow::TEXTURE_2D, None);
            gl.delete_texture(target);
            gl.delete_framebuffer(fbo);
        }
        self.clear_slot(gl, TexSlot::MainFull);

        let mut mismatches = 0usize;
        let mut max_diff = 0u8;
        for (i, expected) in ramp.iter().enumerate() {
            let got = [out[i * 4], out[i * 4 + 1], out[i * 4 + 2]];
            let exp = [expected.r(), expected.g(), expected.b()];
            for c in 0..3 {
                let d = got[c].abs_diff(exp[c]);
                if d > 0 {
                    mismatches += 1;
                    max_diff = max_diff.max(d);
                }
            }
        }
        Ok((mismatches, max_diff))
    }

    pub fn destroy(&mut self, gl: &glow::Context) {
        for slot in [
            TexSlot::MainFull,
            TexSlot::MainFit,
            TexSlot::CompareFull,
            TexSlot::CompareFit,
        ] {
            self.clear_slot(gl, slot);
        }
        unsafe {
            gl.delete_vertex_array(self.vao);
            gl.delete_program(self.program);
        }
    }
}

/// Integer pixel area where the image `(x, y, w, h)` is visible through `clip` (top-left origin).
fn visible_px((x, y, w, h): (i32, i32, i32, i32), clip: Rect) -> Option<(i32, i32, i32, i32)> {
    let x0 = x.max(clip.min.x.floor().max(0.0) as i32);
    let y0 = y.max(clip.min.y.floor().max(0.0) as i32);
    let x1 = x.saturating_add(w).min(clip.max.x.ceil().max(0.0) as i32);
    let y1 = y.saturating_add(h).min(clip.max.y.ceil().max(0.0) as i32);
    (x1 > x0 && y1 > y0).then_some((x0, y0, x1 - x0, y1 - y0))
}

/// Build an `egui::PaintCallback` that draws `params` through `gl_canvas`.
pub fn make_paint_callback(
    canvas: Arc<Mutex<GlCanvas>>,
    paint_rect_logical: Rect,
    params: DrawParams,
) -> egui::PaintCallback {
    egui::PaintCallback {
        rect: paint_rect_logical,
        callback: Arc::new(eframe::egui_glow::CallbackFn::new(move |info, painter| {
            let fb_h = info.screen_size_px[1] as i32;
            if let Ok(guard) = canvas.lock() {
                guard.draw(painter.gl(), fb_h, params);
            }
        })),
    }
}

/// Choose nearest vs linear sampling for the active draw call.
/// At exact 1:1 (or when Nearest upscaling is selected), `GL_NEAREST` avoids any fractional
/// filter taps so every pixel is bit-exact.
pub fn should_use_nearest(
    interp: Interpolation,
    using_fit: bool,
    dw: u32,
    dh: u32,
    src_w: u32,
    src_h: u32,
    rotation: u8,
) -> bool {
    let (rot_w, rot_h) = if rotation % 2 == 1 {
        (src_h, src_w)
    } else {
        (src_w, src_h)
    };
    if dw == rot_w && dh == rot_h {
        return true;
    }
    !using_fit && interp == Interpolation::Nearest
}

/// Map a physical screen position `(px, py)` inside `phys_rect` back to original unrotated
/// source pixel coordinates `(ix, iy)` for the Color Picker.
pub fn screen_to_source_pixel(
    px: f32,
    py: f32,
    phys_rect: Rect,
    rotation: u8,
    src_w: u32,
    src_h: u32,
) -> Option<(u32, u32)> {
    if src_w == 0 || src_h == 0 || phys_rect.width() <= 0.0 || phys_rect.height() <= 0.0 {
        return None;
    }
    if !phys_rect.contains(Pos2::new(px, py)) {
        return None;
    }
    let u = ((px - phys_rect.min.x) / phys_rect.width()).clamp(0.0, 0.999_999);
    let v = ((py - phys_rect.min.y) / phys_rect.height()).clamp(0.0, 0.999_999);
    let (su, sv) = match rotation % 4 {
        1 => (v, 1.0 - u),
        2 => (1.0 - u, 1.0 - v),
        3 => (1.0 - v, u),
        _ => (u, v),
    };
    let ix = ((su * src_w as f32).floor() as i64).clamp(0, src_w as i64 - 1) as u32;
    let iy = ((sv * src_h as f32).floor() as i64).clamp(0, src_h as i64 - 1) as u32;
    Some((ix, iy))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color32_bytes_are_bit_exact_for_all_256_levels() {
        let px: Vec<Color32> = (0u8..=255)
            .map(|v| Color32::from_rgb(v, 255 - v, v.wrapping_mul(7)))
            .collect();
        let bytes = color32_as_bytes(&px);
        assert_eq!(bytes.len(), 256 * 4);
        for v in 0u8..=255 {
            let i = v as usize * 4;
            assert_eq!(bytes[i], v);
            assert_eq!(bytes[i + 1], 255 - v);
            assert_eq!(bytes[i + 2], v.wrapping_mul(7));
            assert_eq!(bytes[i + 3], 255);
        }
    }

    #[test]
    fn screen_to_source_pixel_handles_all_four_rotations() {
        // Source image is 100 x 50.
        let r0 = Rect::from_min_size(Pos2::new(10.0, 20.0), egui::Vec2::new(100.0, 50.0));
        // Top-left pixel (10.5, 20.5) at rot=0 -> (0, 0)
        assert_eq!(screen_to_source_pixel(10.5, 20.5, r0, 0, 100, 50), Some((0, 0)));
        // Bottom-right pixel (109.5, 69.5) at rot=0 -> (99, 49)
        assert_eq!(screen_to_source_pixel(109.5, 69.5, r0, 0, 100, 50), Some((99, 49)));
        // Rot=2 (180°): top-left maps to original bottom-right (99, 49)
        assert_eq!(screen_to_source_pixel(10.5, 20.5, r0, 2, 100, 50), Some((99, 49)));

        // Rot=1 (90° CW): displayed rect is 50 x 100.
        let r1 = Rect::from_min_size(Pos2::new(0.0, 0.0), egui::Vec2::new(50.0, 100.0));
        // Top-left on screen = original bottom-left (0, 49)
        assert_eq!(screen_to_source_pixel(0.5, 0.5, r1, 1, 100, 50), Some((0, 49)));
        // Top-right on screen = original top-left (0, 0)
        assert_eq!(screen_to_source_pixel(49.5, 0.5, r1, 1, 100, 50), Some((0, 0)));
        // Rot=3 (270° CW): top-left on screen = original top-right (99, 0)
        assert_eq!(screen_to_source_pixel(0.5, 0.5, r1, 3, 100, 50), Some((99, 0)));
        // Outside rect -> None
        assert_eq!(screen_to_source_pixel(-1.0, 5.0, r1, 0, 100, 50), None);
    }

    #[test]
    fn visible_area_never_exceeds_the_canvas_at_max_zoom() {
        let clip = Rect::from_min_size(Pos2::ZERO, egui::Vec2::new(1280.0, 740.0));
        // 4K at 6400%: 245760 x 138240 px, far beyond GL_MAX_VIEWPORT_DIMS (32768).
        assert_eq!(visible_px((-122_240, -68_750, 245_760, 138_240), clip), Some((0, 0, 1280, 740)));
        // Smaller than the canvas: exactly the image.
        assert_eq!(visible_px((100, 50, 300, 200), clip), Some((100, 50, 300, 200)));
        // Fully outside the pane.
        assert_eq!(visible_px((1300, 0, 50, 50), clip), None);
    }

    #[test]
    fn nearest_selection_snaps_on_exact_1to1() {
        assert!(should_use_nearest(Interpolation::Smooth, false, 1920, 1080, 1920, 1080, 0));
        assert!(should_use_nearest(Interpolation::Smooth, false, 1080, 1920, 1920, 1080, 1));
        assert!(!should_use_nearest(Interpolation::Smooth, false, 3840, 2160, 1920, 1080, 0));
        assert!(should_use_nearest(Interpolation::Nearest, false, 3840, 2160, 1920, 1080, 0));
        assert!(!should_use_nearest(Interpolation::Nearest, true, 1280, 720, 1920, 1080, 0));
    }
}
