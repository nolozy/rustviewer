//! Lightweight metadata helpers: EXIF (orientation + camera info), ICC descriptions,
//! PNG text chunks (AI prompts etc.) and pixel re-orientation.

use exif::{In, Tag, Value};

#[derive(Debug, Clone, Default)]
pub struct ImageMeta {
    /// ICC profile description (e.g. "Display P3"), if embedded.
    pub icc_description: Option<String>,
    /// True when the pixels were converted from the embedded profile into sRGB.
    pub icc_converted: bool,
    /// EXIF orientation that was applied (1..=8).
    pub orientation: u8,
    /// Human readable EXIF rows (label, value).
    pub exif: Vec<(String, String)>,
    /// Text chunks / comments (key, text) such as PNG `parameters` written by AI tools.
    pub text_chunks: Vec<(String, String)>,
    /// Source pixel layout description, e.g. "RGBA 8-bit".
    pub color_type: Option<String>,
    /// Number of animation frames (1 for still images).
    pub frame_count: usize,
    /// Total animation duration in ms (0 for still images).
    pub anim_duration_ms: u64,
    /// Decoder used ("Rust", "WIC", "resvg", "PSD composite").
    pub decoder: &'static str,
}

/// Remove an optional `Exif\0\0` APP1 prefix so the TIFF header comes first.
fn strip_exif_prefix(raw: &[u8]) -> &[u8] {
    if raw.starts_with(b"Exif\0\0") {
        &raw[6..]
    } else {
        raw
    }
}

/// Read the EXIF orientation (1..=8) from a raw EXIF/TIFF block. Defaults to 1.
pub fn exif_orientation(raw: &[u8]) -> u8 {
    let data = strip_exif_prefix(raw).to_vec();
    let Ok(ex) = exif::Reader::new().read_raw(data) else {
        return 1;
    };
    ex.get_field(Tag::Orientation, In::PRIMARY)
        .and_then(|f| f.value.get_uint(0))
        .filter(|v| (1..=8).contains(v))
        .map(|v| v as u8)
        .unwrap_or(1)
}

/// Decode an EXIF `UserComment` (8-byte charset prefix + payload).
fn decode_user_comment(bytes: &[u8], big_endian: bool) -> Option<String> {
    if bytes.len() < 8 {
        return None;
    }
    let (prefix, payload) = bytes.split_at(8);
    let text = if prefix.starts_with(b"UNICODE") {
        // A1111 / ComfyUI write UTF-16 (usually big-endian regardless of TIFF order).
        let be = big_endian || payload.first() == Some(&0);
        let units: Vec<u16> = payload
            .chunks_exact(2)
            .map(|c| {
                if be {
                    u16::from_be_bytes([c[0], c[1]])
                } else {
                    u16::from_le_bytes([c[0], c[1]])
                }
            })
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(payload).to_string()
    };
    let t = text.trim_matches(|c: char| c == '\0' || c.is_whitespace()).to_string();
    if t.is_empty() {
        None
    } else {
        Some(t)
    }
}

/// Parse camera / capture info rows and an optional AI prompt from a raw EXIF block.
pub fn parse_exif_rows(raw: &[u8]) -> (Vec<(String, String)>, Option<String>) {
    let data = strip_exif_prefix(raw).to_vec();
    let big_endian = data.starts_with(b"MM");
    let Ok(ex) = exif::Reader::new().read_raw(data) else {
        return (Vec::new(), None);
    };
    let wanted: &[(Tag, &str)] = &[
        (Tag::Make, "Make"),
        (Tag::Model, "Model"),
        (Tag::LensModel, "Lens"),
        (Tag::FNumber, "F-number"),
        (Tag::ExposureTime, "Exposure"),
        (Tag::PhotographicSensitivity, "ISO"),
        (Tag::FocalLength, "Focal length"),
        (Tag::FocalLengthIn35mmFilm, "Focal (35mm)"),
        (Tag::ExposureBiasValue, "Exposure bias"),
        (Tag::Flash, "Flash"),
        (Tag::WhiteBalance, "White balance"),
        (Tag::DateTimeOriginal, "Date taken"),
        (Tag::Software, "Software"),
        (Tag::Artist, "Artist"),
        (Tag::Copyright, "Copyright"),
        (Tag::ImageDescription, "Description"),
        (Tag::ColorSpace, "EXIF color space"),
        (Tag::GPSLatitude, "GPS latitude"),
        (Tag::GPSLongitude, "GPS longitude"),
    ];
    let mut rows = Vec::new();
    for (tag, label) in wanted {
        if let Some(f) = ex.get_field(*tag, In::PRIMARY) {
            let mut v = f.display_value().with_unit(&ex).to_string();
            v = v.trim_matches('"').trim().to_string();
            if !v.is_empty() {
                rows.push((label.to_string(), v));
            }
        }
    }
    let mut prompt = None;
    if let Some(f) = ex.get_field(Tag::UserComment, In::PRIMARY) {
        if let Value::Undefined(bytes, _) = &f.value {
            prompt = decode_user_comment(bytes, big_endian);
        }
    }
    (rows, prompt)
}

/// Extract the human readable description (`desc` tag) of an ICC profile.
pub fn icc_description(icc: &[u8]) -> Option<String> {
    if icc.len() < 132 {
        return None;
    }
    let be32 = |o: usize| -> Option<u32> {
        icc.get(o..o + 4)
            .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    };
    let count = be32(128)? as usize;
    for i in 0..count.min(256) {
        let base = 132 + i * 12;
        let sig = icc.get(base..base + 4)?;
        if sig != b"desc" {
            continue;
        }
        let off = be32(base + 4)? as usize;
        let len = be32(base + 8)? as usize;
        let tag = icc.get(off..off.checked_add(len)?)?;
        if tag.len() < 12 {
            return None;
        }
        let ty = &tag[0..4];
        if ty == b"desc" {
            let n = u32::from_be_bytes([tag[8], tag[9], tag[10], tag[11]]) as usize;
            let s = tag.get(12..12 + n)?;
            let text = String::from_utf8_lossy(s).trim_matches('\0').trim().to_string();
            return (!text.is_empty()).then_some(text);
        }
        if ty == b"mluc" {
            let recs = u32::from_be_bytes([tag[8], tag[9], tag[10], tag[11]]) as usize;
            if recs == 0 || tag.len() < 28 {
                return None;
            }
            let slen = u32::from_be_bytes([tag[20], tag[21], tag[22], tag[23]]) as usize;
            let soff = u32::from_be_bytes([tag[24], tag[25], tag[26], tag[27]]) as usize;
            let s = tag.get(soff..soff + slen)?;
            let units: Vec<u16> = s
                .chunks_exact(2)
                .map(|c| u16::from_be_bytes([c[0], c[1]]))
                .collect();
            let text = String::from_utf16_lossy(&units).trim_matches('\0').trim().to_string();
            return (!text.is_empty()).then_some(text);
        }
        return None;
    }
    None
}

/// True when an ICC profile is (close enough to) plain sRGB that no conversion is required.
pub fn icc_is_srgb(icc: &[u8], description: Option<&str>) -> bool {
    if let Some(d) = description {
        let l = d.to_ascii_lowercase();
        if l.contains("srgb") || l.contains("iec61966-2.1") || l.contains("iec 61966-2-1") {
            return true;
        }
    }
    icc.len() < 132
}

const MAX_TEXT_CHUNK: usize = 4 * 1024 * 1024;

fn inflate(data: &[u8]) -> Option<Vec<u8>> {
    miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(data, MAX_TEXT_CHUNK).ok()
}

fn latin1(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| b as char).collect()
}

/// Read `tEXt` / `zTXt` / `iTXt` chunks from a PNG file (AI generation parameters, comments ...).
pub fn png_text_chunks(png: &[u8]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    if !png.starts_with(b"\x89PNG\r\n\x1a\n") {
        return out;
    }
    let mut pos = 8usize;
    while pos + 8 <= png.len() {
        let len = u32::from_be_bytes([png[pos], png[pos + 1], png[pos + 2], png[pos + 3]]) as usize;
        let ty = &png[pos + 4..pos + 8];
        let data_start = pos + 8;
        let Some(data_end) = data_start.checked_add(len) else {
            break;
        };
        if data_end + 4 > png.len() {
            break;
        }
        let data = &png[data_start..data_end];
        match ty {
            b"tEXt" => {
                if let Some(nul) = data.iter().position(|&b| b == 0) {
                    let key = latin1(&data[..nul]);
                    // Many tools (A1111) actually write UTF-8 into tEXt.
                    let raw = &data[nul + 1..];
                    let text = String::from_utf8(raw.to_vec()).unwrap_or_else(|_| latin1(raw));
                    out.push((key, text));
                }
            }
            b"zTXt" => {
                if let Some(nul) = data.iter().position(|&b| b == 0) {
                    let key = latin1(&data[..nul]);
                    if let Some(dec) = data.get(nul + 2..).and_then(inflate) {
                        let text = String::from_utf8(dec.clone()).unwrap_or_else(|_| latin1(&dec));
                        out.push((key, text));
                    }
                }
            }
            b"iTXt" => {
                if let Some(nul) = data.iter().position(|&b| b == 0) {
                    let key = String::from_utf8_lossy(&data[..nul]).to_string();
                    let rest = &data[nul + 1..];
                    if rest.len() >= 2 {
                        let compressed = rest[0] == 1;
                        let rest = &rest[2..];
                        // language tag \0 translated keyword \0 text
                        if let Some(l_end) = rest.iter().position(|&b| b == 0) {
                            let rest = &rest[l_end + 1..];
                            if let Some(t_end) = rest.iter().position(|&b| b == 0) {
                                let body = &rest[t_end + 1..];
                                let bytes = if compressed {
                                    inflate(body)
                                } else {
                                    Some(body.to_vec())
                                };
                                if let Some(b) = bytes {
                                    out.push((key, String::from_utf8_lossy(&b).to_string()));
                                }
                            }
                        }
                    }
                }
            }
            b"IEND" => break,
            _ => {}
        }
        pos = data_end + 4;
    }
    out.retain(|(k, v)| !(k.is_empty() && v.trim().is_empty()));
    out
}

/// Read JPEG `COM` comment segments.
pub fn jpeg_comments(jpeg: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    if !jpeg.starts_with(&[0xFF, 0xD8]) {
        return out;
    }
    let mut pos = 2usize;
    while pos + 4 <= jpeg.len() {
        if jpeg[pos] != 0xFF {
            break;
        }
        let marker = jpeg[pos + 1];
        if marker == 0xDA || marker == 0xD9 {
            break; // start of scan / end of image
        }
        let len = u16::from_be_bytes([jpeg[pos + 2], jpeg[pos + 3]]) as usize;
        if len < 2 || pos + 2 + len > jpeg.len() {
            break;
        }
        if marker == 0xFE {
            let body = &jpeg[pos + 4..pos + 2 + len];
            let t = String::from_utf8_lossy(body).trim().to_string();
            if !t.is_empty() {
                out.push(t);
            }
        }
        pos += 2 + len;
    }
    out
}

/// Re-orient a row-major pixel buffer according to an EXIF orientation value (1..=8).
/// Returns the new buffer with its (width, height).
pub fn apply_orientation<T: Copy>(src: &[T], w: usize, h: usize, orientation: u8) -> (Vec<T>, usize, usize) {
    if orientation <= 1 || orientation > 8 || src.len() != w * h {
        return (src.to_vec(), w, h);
    }
    let swap = orientation >= 5;
    let (ow, oh) = if swap { (h, w) } else { (w, h) };
    let mut out = Vec::with_capacity(ow * oh);
    // SAFETY: every element is written exactly once below before use.
    #[allow(clippy::uninit_vec)]
    unsafe {
        out.set_len(ow * oh);
    }
    for y in 0..h {
        let row = &src[y * w..(y + 1) * w];
        for (x, &px) in row.iter().enumerate() {
            let (ox, oy) = match orientation {
                2 => (w - 1 - x, y),
                3 => (w - 1 - x, h - 1 - y),
                4 => (x, h - 1 - y),
                5 => (y, x),
                6 => (h - 1 - y, x),
                7 => (h - 1 - y, w - 1 - x),
                _ => (y, w - 1 - x), // 8
            };
            out[oy * ow + ox] = px;
        }
    }
    (out, ow, oh)
}

#[cfg(test)]
mod tests {
    use super::*;

    // 3x2 source:
    //  a b c
    //  d e f
    const SRC: [char; 6] = ['a', 'b', 'c', 'd', 'e', 'f'];

    fn rows(v: &[char], w: usize) -> Vec<String> {
        v.chunks(w).map(|r| r.iter().collect()).collect()
    }

    #[test]
    fn exif_orientation_all_eight_cases() {
        let cases: [(u8, &[&str]); 8] = [
            (1, &["abc", "def"]),
            (2, &["cba", "fed"]),
            (3, &["fed", "cba"]),
            (4, &["def", "abc"]),
            (5, &["ad", "be", "cf"]),
            (6, &["da", "eb", "fc"]),
            (7, &["fc", "eb", "da"]),
            (8, &["cf", "be", "ad"]),
        ];
        for (o, expected) in cases {
            let (out, w, h) = apply_orientation(&SRC, 3, 2, o);
            assert_eq!(rows(&out, w), expected.to_vec(), "orientation {o}");
            assert_eq!(w * h, 6);
            if o >= 5 {
                assert_eq!((w, h), (2, 3));
            }
        }
    }

    fn tiff_with_orientation(o: u16) -> Vec<u8> {
        // Little-endian TIFF, one IFD with a single Orientation entry.
        let mut v = b"II*\0".to_vec();
        v.extend_from_slice(&8u32.to_le_bytes());
        v.extend_from_slice(&1u16.to_le_bytes()); // entry count
        v.extend_from_slice(&0x0112u16.to_le_bytes()); // Orientation
        v.extend_from_slice(&3u16.to_le_bytes()); // SHORT
        v.extend_from_slice(&1u32.to_le_bytes());
        v.extend_from_slice(&o.to_le_bytes());
        v.extend_from_slice(&[0, 0]);
        v.extend_from_slice(&0u32.to_le_bytes()); // next IFD
        v
    }

    #[test]
    fn reads_exif_orientation_with_and_without_app1_prefix() {
        assert_eq!(exif_orientation(&tiff_with_orientation(6)), 6);
        let mut prefixed = b"Exif\0\0".to_vec();
        prefixed.extend(tiff_with_orientation(8));
        assert_eq!(exif_orientation(&prefixed), 8);
        assert_eq!(exif_orientation(b"garbage"), 1);
    }

    fn png_chunk(ty: &[u8], data: &[u8]) -> Vec<u8> {
        let mut v = (data.len() as u32).to_be_bytes().to_vec();
        v.extend_from_slice(ty);
        v.extend_from_slice(data);
        v.extend_from_slice(&[0, 0, 0, 0]); // CRC (not validated)
        v
    }

    #[test]
    fn png_text_chunks_extracts_text_ztxt_itxt() {
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        png.extend(png_chunk(b"IHDR", &[0; 13]));
        png.extend(png_chunk(
            b"tEXt",
            "parameters\0masterpiece, 1girl, 夕焼け\nSteps: 28".as_bytes(),
        ));
        let comp = miniz_oxide::deflate::compress_to_vec_zlib(b"{\"prompt\": 42}", 6);
        let mut z = b"workflow\0\0".to_vec();
        z.extend(comp.clone());
        png.extend(png_chunk(b"zTXt", &z));
        let mut it = b"Comment\0\x01\0ja\0\0".to_vec();
        it.extend(miniz_oxide::deflate::compress_to_vec_zlib("日本語コメント".as_bytes(), 6));
        png.extend(png_chunk(b"iTXt", &it));
        png.extend(png_chunk(b"IEND", &[]));
        png.extend(png_chunk(b"tEXt", b"after\0ignored"));

        let chunks = png_text_chunks(&png);
        assert_eq!(chunks.len(), 3);
        assert_eq!(chunks[0].0, "parameters");
        assert!(chunks[0].1.contains("夕焼け"));
        assert_eq!(chunks[1], ("workflow".into(), "{\"prompt\": 42}".into()));
        assert_eq!(chunks[2], ("Comment".into(), "日本語コメント".into()));
    }

    #[test]
    fn png_text_chunks_survives_truncated_files() {
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        png.extend_from_slice(&[0, 0, 0xFF, 0xFF, b't', b'E', b'X', b't', b'a']);
        assert!(png_text_chunks(&png).is_empty());
    }

    #[test]
    fn user_comment_unicode_is_decoded() {
        let mut b = b"UNICODE\0".to_vec();
        for u in "steps: 20".encode_utf16() {
            b.extend_from_slice(&u.to_be_bytes());
        }
        assert_eq!(decode_user_comment(&b, false).as_deref(), Some("steps: 20"));
        let mut a = b"ASCII\0\0\0".to_vec();
        a.extend_from_slice(b"hello");
        assert_eq!(decode_user_comment(&a, false).as_deref(), Some("hello"));
    }

    #[test]
    fn icc_desc_parses_v2_desc_tag() {
        let mut icc = vec![0u8; 128];
        icc.extend_from_slice(&1u32.to_be_bytes());
        let tag_off = 128 + 4 + 12;
        let text = b"Display P3\0";
        let mut tag = b"desc\0\0\0\0".to_vec();
        tag.extend_from_slice(&(text.len() as u32).to_be_bytes());
        tag.extend_from_slice(text);
        icc.extend_from_slice(b"desc");
        icc.extend_from_slice(&(tag_off as u32).to_be_bytes());
        icc.extend_from_slice(&(tag.len() as u32).to_be_bytes());
        icc.extend(tag);
        assert_eq!(icc_description(&icc).as_deref(), Some("Display P3"));
        assert!(!icc_is_srgb(&icc, Some("Display P3")));
        assert!(icc_is_srgb(&icc, Some("sRGB IEC61966-2.1")));
    }
}
