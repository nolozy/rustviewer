//! Fast pure-Rust embedded JPEG preview extractor for camera RAW formats.
//!
//! Supports:
//! - Canon CR2 / CR3
//! - Nikon NEF / NRW
//! - Sony ARW
//! - Adobe / generic DNG
//! - Fujifilm RAF
//! - Olympus / OM System ORF
//! - Panasonic RW2
//! - Pentax PEF / Samsung SRW
//!
//! Finds the embedded JPEG previews, largest first, without any heavy RAW demosaicing crate,
//! keeping startup fast and `RustViewer.exe` well within the 5–7 MB budget.

use std::collections::HashSet;

pub struct RawPreview<'a> {
    /// Embedded JPEGs, largest first (never empty). The first one that decodes is shown.
    pub jpegs: Vec<&'a [u8]>,
    /// Orientation read from the RAW container's IFD0 (1..=8), if present.
    pub container_orientation: Option<u8>,
}

const MIN_PREVIEW_LEN: usize = 512;

fn is_jpeg_slice(s: &[u8]) -> bool {
    s.len() >= MIN_PREVIEW_LEN && s[0] == 0xFF && s[1] == 0xD8 && s[2] == 0xFF && !is_lossless_jpeg(s)
}

/// CR2 and many DNGs store the sensor data itself as lossless JPEG (SOF3 ...). It starts like
/// a normal JPEG and is far larger than the preview, but it is not a viewable picture.
fn is_lossless_jpeg(s: &[u8]) -> bool {
    let mut pos = 2;
    while let Some(&[0xFF, marker]) = s.get(pos..pos + 2) {
        match marker {
            0xFF => pos += 1, // fill byte
            0xC3 | 0xC7 | 0xCB | 0xCF => return true,
            0xC0..=0xC2 | 0xDA => return false,
            _ => match read_u16(s, pos + 2, false) {
                Some(len) if len >= 2 => pos += 2 + len as usize,
                _ => return false,
            },
        }
    }
    false
}

/// Wrap the candidates found, largest first.
fn preview_of<'a>(mut jpegs: Vec<&'a [u8]>, container_orientation: Option<u8>) -> Option<RawPreview<'a>> {
    jpegs.sort_by_key(|j| std::cmp::Reverse(j.len()));
    jpegs.dedup_by_key(|j| (j.as_ptr(), j.len()));
    (!jpegs.is_empty()).then_some(RawPreview {
        jpegs,
        container_orientation,
    })
}

fn read_u16(b: &[u8], off: usize, le: bool) -> Option<u16> {
    let s: [u8; 2] = b.get(off..off + 2)?.try_into().ok()?;
    Some(if le { u16::from_le_bytes(s) } else { u16::from_be_bytes(s) })
}

fn read_u32(b: &[u8], off: usize, le: bool) -> Option<u32> {
    let s: [u8; 4] = b.get(off..off + 4)?.try_into().ok()?;
    Some(if le { u32::from_le_bytes(s) } else { u32::from_be_bytes(s) })
}

fn read_u64_be(b: &[u8], off: usize) -> Option<u64> {
    let s: [u8; 8] = b.get(off..off + 8)?.try_into().ok()?;
    Some(u64::from_be_bytes(s))
}

/// Find the embedded JPEG previews in a camera RAW file.
pub fn extract_embedded_jpegs(bytes: &[u8]) -> Option<RawPreview<'_>> {
    // 1. Fujifilm RAF
    if bytes.starts_with(b"FUJIFILMCCD-RAW ") {
        let off = read_u32(bytes, 84, false)? as usize;
        let len = read_u32(bytes, 88, false)? as usize;
        let jpeg = bytes.get(off..off.checked_add(len)?)?;
        return if is_jpeg_slice(jpeg) { preview_of(vec![jpeg], None) } else { None };
    }

    // 2. Canon CR3 (ISO BMFF with `ftypcrx `)
    if bytes.len() >= 12 && &bytes[4..8] == b"ftyp" && &bytes[8..12] == b"crx " {
        return extract_cr3(bytes);
    }

    // 3. TIFF / IFD-based RAW (CR2, NEF, NRW, ARW, DNG, ORF, RW2, PEF, SRW)
    extract_tiff_raw(bytes)
}

fn extract_cr3(bytes: &[u8]) -> Option<RawPreview<'_>> {
    let mut found = Vec::new();
    let mut orient: Option<u8> = None;
    walk_bmff(bytes, 0, bytes.len(), 0, &mut found, &mut orient);
    preview_of(found, orient)
}

/// Canon CR3 `uuid` container GUID for metadata/previews: `85c0b687-820f-11e0-8111-f4ce462b6a48`
const CR3_UUID_META: [u8; 16] = [
    0x85, 0xc0, 0xb6, 0x87, 0x82, 0x0f, 0x11, 0xe0, 0x81, 0x11, 0xf4, 0xce, 0x46, 0x2b, 0x6a, 0x48,
];
/// Canon CR3 `uuid` preview box GUID: `eaf42b5e-1c98-4b88-b9fb-b7dc406e4d16`
const CR3_UUID_PRVW: [u8; 16] = [
    0xea, 0xf4, 0x2b, 0x5e, 0x1c, 0x98, 0x4b, 0x88, 0xb9, 0xfb, 0xb7, 0xdc, 0x40, 0x6e, 0x4d, 0x16,
];

fn walk_bmff<'a>(
    bytes: &'a [u8],
    start: usize,
    end: usize,
    depth: u8,
    found: &mut Vec<&'a [u8]>,
    orient: &mut Option<u8>,
) {
    if depth > 6 || start >= end {
        return;
    }
    let mut pos = start;
    while pos + 8 <= end {
        let size32 = match read_u32(bytes, pos, false) {
            Some(v) => v as u64,
            None => break,
        };
        let box_type = &bytes[pos + 4..pos + 8];
        let (hdr, box_size) = if size32 == 1 {
            let Some(sz64) = read_u64_be(bytes, pos + 8) else {
                break;
            };
            (16usize, sz64)
        } else if size32 == 0 {
            (8usize, (end - pos) as u64)
        } else {
            (8usize, size32)
        };
        if box_size < hdr as u64 {
            break;
        }
        let next = pos.saturating_add(box_size.min((end - pos) as u64) as usize);
        let payload_start = pos + hdr;
        if payload_start > next || next > end {
            break;
        }

        match box_type {
            b"moov" | b"trak" | b"mdia" | b"minf" | b"stbl" => {
                walk_bmff(bytes, payload_start, next, depth + 1, found, orient);
            }
            b"uuid" if next - payload_start >= 16 => {
                let uuid = &bytes[payload_start..payload_start + 16];
                if uuid == CR3_UUID_META {
                    walk_bmff(bytes, payload_start + 16, next, depth + 1, found, orient);
                } else if uuid == CR3_UUID_PRVW {
                    // Canon CR3 PRVW container starts 8 bytes after UUID (flags/padding)
                    if payload_start + 24 <= next {
                        walk_bmff(bytes, payload_start + 24, next, depth + 1, found, orient);
                    }
                    walk_bmff(bytes, payload_start + 16, next, depth + 1, found, orient);
                }
            }
            b"PRVW" | b"THMB" => {
                // 16-byte header (flags, w, h, reserved, jpeg_size) + JPEG payload.
                if next - payload_start > 16 {
                    let candidate = &bytes[payload_start + 16..next];
                    if is_jpeg_slice(candidate) {
                        found.push(candidate);
                    }
                }
            }
            b"CMT1" => {
                // Canon CR3 TIFF IFD0 metadata box (holds container EXIF orientation).
                if orient.is_none() {
                    if let Some(o) = read_tiff_orientation(&bytes[payload_start..next]) {
                        *orient = Some(o);
                    }
                }
            }
            _ => {}
        }
        if next <= pos {
            break;
        }
        pos = next;
    }
}

fn read_tiff_orientation(bytes: &[u8]) -> Option<u8> {
    if bytes.len() < 8 {
        return None;
    }
    let le = match &bytes[0..2] {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let ifd0 = read_u32(bytes, 4, le)? as usize;
    let count = read_u16(bytes, ifd0, le)? as usize;
    for i in 0..count.min(256) {
        let e = ifd0 + 2 + i * 12;
        if e + 12 > bytes.len() {
            break;
        }
        let tag = read_u16(bytes, e, le)?;
        if tag == 0x0112 {
            let val = read_u16(bytes, e + 8, le)?;
            if (1..=8).contains(&val) {
                return Some(val as u8);
            }
        }
    }
    None
}

fn extract_tiff_raw(bytes: &[u8]) -> Option<RawPreview<'_>> {
    if bytes.len() < 8 {
        return None;
    }
    let le = match &bytes[0..2] {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let magic = read_u16(bytes, 2, le)?;
    // Standard TIFF (42), Panasonic RW2 (0x0055), Olympus ORF (0x4F52 / 0x5352).
    if !matches!(magic, 42 | 0x0055 | 0x4F52 | 0x5352) {
        return None;
    }
    let ifd0 = read_u32(bytes, 4, le)? as usize;
    let mut visited = HashSet::new();
    let mut found = Vec::new();
    let mut orient: Option<u8> = None;
    scan_ifd(bytes, ifd0, le, true, &mut visited, &mut found, &mut orient);
    preview_of(found, orient)
}

fn scan_ifd<'a>(
    bytes: &'a [u8],
    mut ifd_off: usize,
    le: bool,
    is_root: bool,
    visited: &mut HashSet<usize>,
    found: &mut Vec<&'a [u8]>,
    orient: &mut Option<u8>,
) {
    let mut first = is_root;
    while ifd_off > 0 && ifd_off + 2 <= bytes.len() && visited.len() < 64 {
        if !visited.insert(ifd_off) {
            break;
        }
        let Some(count) = read_u16(bytes, ifd_off, le).map(|n| n as usize) else {
            break;
        };
        let mut jpeg_off: Option<usize> = None;
        let mut jpeg_len: Option<usize> = None;
        let mut strip_off: Option<usize> = None;
        let mut strip_len: Option<usize> = None;
        let mut sub_ifds: Vec<usize> = Vec::new();

        for i in 0..count.min(512) {
            let e = ifd_off + 2 + i * 12;
            if e + 12 > bytes.len() {
                break;
            }
            let Some(tag) = read_u16(bytes, e, le) else { break };
            let Some(ty) = read_u16(bytes, e + 2, le) else { break };
            let Some(cnt) = read_u32(bytes, e + 4, le) else { break };
            let val32 = read_u32(bytes, e + 8, le).unwrap_or(0) as usize;
            let val16 = read_u16(bytes, e + 8, le).unwrap_or(0) as usize;

            match tag {
                // Orientation (IFD0)
                0x0112 if first && orient.is_none() => {
                    if (1..=8).contains(&val16) {
                        *orient = Some(val16 as u8);
                    }
                }
                // Panasonic RW2 JpgFromRaw (UNDEFINED array of JPEG bytes)
                0x002E if cnt as usize >= MIN_PREVIEW_LEN => {
                    if let Some(cand) = bytes.get(val32..val32.saturating_add(cnt as usize)) {
                        if is_jpeg_slice(cand) {
                            found.push(cand);
                        }
                    }
                }
                // JPEGInterchangeFormat / Length
                0x0201 => jpeg_off = Some(if ty == 3 { val16 } else { val32 }),
                0x0202 => jpeg_len = Some(if ty == 3 { val16 } else { val32 }),
                // StripOffsets / StripByteCounts (single-strip embedded preview)
                0x0111 if cnt == 1 => strip_off = Some(if ty == 3 { val16 } else { val32 }),
                0x0117 if cnt == 1 => strip_len = Some(if ty == 3 { val16 } else { val32 }),
                // SubIFDs (tag 0x014A): may hold full-size JPEG preview (NEF, DNG, ARW)
                0x014A => {
                    if cnt == 1 {
                        sub_ifds.push(val32);
                    } else if cnt > 1 && cnt <= 16 {
                        for k in 0..cnt as usize {
                            if let Some(sub) = read_u32(bytes, val32 + k * 4, le) {
                                sub_ifds.push(sub as usize);
                            }
                        }
                    }
                }
                // ExifIFD (rarely holds maker preview pointers)
                0x8769 if first => {
                    sub_ifds.push(val32);
                }
                _ => {}
            }
        }

        for (off_opt, len_opt) in [(jpeg_off, jpeg_len), (strip_off, strip_len)] {
            if let (Some(o), Some(l)) = (off_opt, len_opt) {
                if let Some(end) = o.checked_add(l) {
                    if let Some(cand) = bytes.get(o..end) {
                        if is_jpeg_slice(cand) {
                            found.push(cand);
                        }
                    }
                }
            }
        }

        for sub in sub_ifds {
            scan_ifd(bytes, sub, le, false, visited, found, orient);
        }

        let next_pos = ifd_off + 2 + count * 12;
        ifd_off = read_u32(bytes, next_pos, le).unwrap_or(0) as usize;
        first = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_fake_jpeg(len: usize) -> Vec<u8> {
        let mut v = vec![0xAA; len.max(600)];
        v[0] = 0xFF;
        v[1] = 0xD8;
        v[2] = 0xFF;
        v[3] = 0xE0;
        let n = v.len();
        v[n - 2] = 0xFF;
        v[n - 1] = 0xD9;
        v
    }

    #[test]
    fn extracts_raf_embedded_jpeg() {
        let jpeg = make_fake_jpeg(1024);
        let mut raf = vec![0u8; 160];
        raf[0..16].copy_from_slice(b"FUJIFILMCCD-RAW ");
        let off = 160u32;
        raf[84..88].copy_from_slice(&off.to_be_bytes());
        raf[88..92].copy_from_slice(&(jpeg.len() as u32).to_be_bytes());
        raf.extend_from_slice(&jpeg);

        let p = extract_embedded_jpegs(&raf).expect("raf preview");
        assert_eq!(p.jpegs[0], jpeg.as_slice());
    }

    #[test]
    fn extracts_largest_tiff_ifd_preview_and_orientation() {
        let small = make_fake_jpeg(700);
        let large = make_fake_jpeg(2400);

        // Build little-endian TIFF with IFD0 (orientation=6 + small JPEG) -> IFD1 (large JPEG).
        let mut buf = Vec::new();
        buf.extend_from_slice(b"II");
        buf.extend_from_slice(&42u16.to_le_bytes());
        buf.extend_from_slice(&8u32.to_le_bytes()); // IFD0 at 8

        let ifd0_entries = 3u16;
        let ifd1_off = 8 + 2 + 3 * 12 + 4; // 50
        let small_off = ifd1_off + 2 + 2 * 12 + 4; // 80
        let large_off = small_off + small.len();

        // IFD0
        buf.extend_from_slice(&ifd0_entries.to_le_bytes());
        // Tag 0x0112 Orientation = 6
        buf.extend_from_slice(&0x0112u16.to_le_bytes());
        buf.extend_from_slice(&3u16.to_le_bytes());
        buf.extend_from_slice(&1u32.to_le_bytes());
        buf.extend_from_slice(&6u32.to_le_bytes());
        // Tag 0x0201 JPEGInterchangeFormat = small_off
        buf.extend_from_slice(&0x0201u16.to_le_bytes());
        buf.extend_from_slice(&4u16.to_le_bytes());
        buf.extend_from_slice(&1u32.to_le_bytes());
        buf.extend_from_slice(&(small_off as u32).to_le_bytes());
        // Tag 0x0202 JPEGInterchangeFormatLength = small.len()
        buf.extend_from_slice(&0x0202u16.to_le_bytes());
        buf.extend_from_slice(&4u16.to_le_bytes());
        buf.extend_from_slice(&1u32.to_le_bytes());
        buf.extend_from_slice(&(small.len() as u32).to_le_bytes());
        // Next IFD -> ifd1_off
        buf.extend_from_slice(&(ifd1_off as u32).to_le_bytes());

        // IFD1
        assert_eq!(buf.len(), ifd1_off);
        buf.extend_from_slice(&2u16.to_le_bytes());
        buf.extend_from_slice(&0x0201u16.to_le_bytes());
        buf.extend_from_slice(&4u16.to_le_bytes());
        buf.extend_from_slice(&1u32.to_le_bytes());
        buf.extend_from_slice(&(large_off as u32).to_le_bytes());
        buf.extend_from_slice(&0x0202u16.to_le_bytes());
        buf.extend_from_slice(&4u16.to_le_bytes());
        buf.extend_from_slice(&1u32.to_le_bytes());
        buf.extend_from_slice(&(large.len() as u32).to_le_bytes());
        buf.extend_from_slice(&0u32.to_le_bytes());

        assert_eq!(buf.len(), small_off);
        buf.extend_from_slice(&small);
        assert_eq!(buf.len(), large_off);
        buf.extend_from_slice(&large);

        let p = extract_embedded_jpegs(&buf).expect("tiff raw preview");
        assert_eq!(p.jpegs[0].len(), large.len());
        assert_eq!(p.container_orientation, Some(6));
    }

    #[test]
    fn lossless_sensor_data_is_never_taken_for_a_preview() {
        // SOI, DHT (4-byte segment), SOF3 ...
        let mut sensor = make_fake_jpeg(9000);
        sensor[..10].copy_from_slice(&[0xFF, 0xD8, 0xFF, 0xC4, 0x00, 0x04, 0, 0, 0xFF, 0xC3]);
        assert!(!is_jpeg_slice(&sensor));
        let mut baseline = sensor.clone();
        baseline[9] = 0xC0;
        assert!(is_jpeg_slice(&baseline));
        // Cut off in the middle of the markers.
        assert!(!is_lossless_jpeg(&sensor[..7]));
    }

    #[test]
    fn extracts_cr3_prvw_box() {
        let jpeg = make_fake_jpeg(1500);
        let mut prvw = Vec::new();
        let prvw_sz = (8 + 16 + jpeg.len()) as u32;
        prvw.extend_from_slice(&prvw_sz.to_be_bytes());
        prvw.extend_from_slice(b"PRVW");
        prvw.extend_from_slice(&[0u8; 16]);
        prvw.extend_from_slice(&jpeg);

        let mut uuid_box = Vec::new();
        let uuid_sz = (8 + 16 + 8 + prvw.len()) as u32;
        uuid_box.extend_from_slice(&uuid_sz.to_be_bytes());
        uuid_box.extend_from_slice(b"uuid");
        uuid_box.extend_from_slice(&CR3_UUID_PRVW);
        uuid_box.extend_from_slice(&[0u8; 8]);
        uuid_box.extend_from_slice(&prvw);

        let mut cr3 = Vec::new();
        cr3.extend_from_slice(&16u32.to_be_bytes());
        cr3.extend_from_slice(b"ftypcrx \0\0\0\0");
        cr3.extend_from_slice(&uuid_box);

        let p = extract_embedded_jpegs(&cr3).expect("cr3 preview");
        assert_eq!(p.jpegs[0], jpeg.as_slice());
    }

    #[test]
    fn survives_cyclic_and_truncated_raws() {
        // Cyclic IFD0 pointing to itself must terminate immediately without looping.
        let mut cyc = Vec::new();
        cyc.extend_from_slice(b"II");
        cyc.extend_from_slice(&42u16.to_le_bytes());
        cyc.extend_from_slice(&8u32.to_le_bytes());
        cyc.extend_from_slice(&0u16.to_le_bytes());
        cyc.extend_from_slice(&8u32.to_le_bytes());
        assert!(extract_embedded_jpegs(&cyc).is_none());

        // Truncated headers must never panic.
        assert!(extract_embedded_jpegs(b"").is_none());
        assert!(extract_embedded_jpegs(b"FUJIFILMCCD-RAW ").is_none());
        assert!(extract_embedded_jpegs(b"\0\0\0\x10ftypcrx ").is_none());
    }
}
