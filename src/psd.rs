//! Minimal PSD / PSB reader for the flattened composite preview ("Image Data" section).
//! Supports RGB / Grayscale / CMYK at 8 or 16 bits per channel, raw or PackBits RLE.

pub struct PsdComposite {
    pub width: u32,
    pub height: u32,
    /// Straight (non-premultiplied) RGBA8.
    pub rgba: Vec<u8>,
    pub icc: Option<Vec<u8>>,
    pub mode_label: &'static str,
}

struct Reader<'a> {
    b: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self.pos.checked_add(n).ok_or("PSD: overflow")?;
        let s = self.b.get(self.pos..end).ok_or("PSD: unexpected end of file")?;
        self.pos = end;
        Ok(s)
    }
    fn u16(&mut self) -> Result<u16, String> {
        let s = self.take(2)?;
        Ok(u16::from_be_bytes([s[0], s[1]]))
    }
    fn u32(&mut self) -> Result<u32, String> {
        let s = self.take(4)?;
        Ok(u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
    }
    fn u64(&mut self) -> Result<u64, String> {
        let s = self.take(8)?;
        Ok(u64::from_be_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]]))
    }
}

fn unpack_bits(src: &[u8], out: &mut Vec<u8>, expected: usize) {
    let mut i = 0usize;
    while i < src.len() && out.len() < expected {
        let n = src[i] as i8;
        i += 1;
        if n >= 0 {
            let cnt = n as usize + 1;
            let end = (i + cnt).min(src.len());
            out.extend_from_slice(&src[i..end]);
            i = end;
        } else if n != -128 {
            let cnt = (1 - n as isize) as usize;
            if let Some(&v) = src.get(i) {
                out.extend(std::iter::repeat_n(v, cnt));
            }
            i += 1;
        }
    }
    out.resize(expected, 0);
}

fn find_icc(resources: &[u8]) -> Option<Vec<u8>> {
    let mut r = Reader { b: resources, pos: 0 };
    while r.pos + 12 <= resources.len() {
        if r.take(4).ok()? != b"8BIM" {
            return None;
        }
        let id = r.u16().ok()?;
        let name_len = *r.take(1).ok()?.first()? as usize;
        // Pascal string padded to even total length (including the length byte).
        let pad = if (name_len + 1) % 2 == 1 { 1 } else { 0 };
        r.take(name_len + pad).ok()?;
        let size = r.u32().ok()? as usize;
        let data = r.take(size).ok()?;
        if size % 2 == 1 {
            let _ = r.take(1);
        }
        if id == 1039 {
            return Some(data.to_vec());
        }
    }
    None
}

pub fn decode_composite(bytes: &[u8]) -> Result<PsdComposite, String> {
    let mut r = Reader { b: bytes, pos: 0 };
    if r.take(4)? != b"8BPS" {
        return Err("PSD: bad signature".into());
    }
    let version = r.u16()?;
    if version != 1 && version != 2 {
        return Err("PSD: unsupported version".into());
    }
    let psb = version == 2;
    r.take(6)?;
    let channels = r.u16()? as usize;
    let height = r.u32()? as usize;
    let width = r.u32()? as usize;
    let depth = r.u16()?;
    let mode = r.u16()?;
    if width == 0 || height == 0 || width > 300_000 || height > 300_000 {
        return Err("PSD: invalid dimensions".into());
    }
    if depth != 8 && depth != 16 {
        return Err(format!("PSD: {depth}-bit composite is not supported"));
    }
    let (needed, mode_label) = match mode {
        1 => (1usize, "Grayscale"),
        3 => (3usize, "RGB"),
        4 => (4usize, "CMYK"),
        _ => return Err(format!("PSD: color mode {mode} is not supported")),
    };
    if channels < needed {
        return Err("PSD: missing channels".into());
    }

    let cm_len = r.u32()? as usize;
    r.take(cm_len)?;
    let res_len = r.u32()? as usize;
    let resources = r.take(res_len)?;
    let icc = find_icc(resources);
    let lm_len = if psb { r.u64()? as usize } else { r.u32()? as usize };
    r.take(lm_len)?;

    let compression = r.u16()?;
    let bpc = (depth / 8) as usize;
    let row_bytes = width * bpc;
    let plane_bytes = row_bytes * height;
    let use_channels = channels.min(needed + 1); // + optional alpha
    let mut planes: Vec<Vec<u8>> = Vec::with_capacity(use_channels);

    match compression {
        0 => {
            for _ in 0..use_channels {
                planes.push(r.take(plane_bytes)?.to_vec());
            }
        }
        1 => {
            let rows_total = channels * height;
            let mut counts = Vec::with_capacity(rows_total);
            for _ in 0..rows_total {
                counts.push(if psb { r.u32()? as usize } else { r.u16()? as usize });
            }
            for c in 0..use_channels {
                let mut plane = Vec::with_capacity(plane_bytes);
                for y in 0..height {
                    let n = counts[c * height + y];
                    let src = r.take(n)?;
                    let target = plane.len() + row_bytes;
                    unpack_bits(src, &mut plane, target);
                }
                planes.push(plane);
            }
        }
        _ => return Err(format!("PSD: compression {compression} is not supported")),
    }

    let sample = |plane: &Vec<u8>, i: usize| -> u8 {
        if bpc == 1 {
            plane[i]
        } else {
            plane[i * 2]
        }
    };
    let has_alpha = use_channels > needed;
    let n = width * height;
    let mut rgba = vec![0u8; n * 4];
    for i in 0..n {
        let (rr, gg, bb) = match mode {
            1 => {
                let v = sample(&planes[0], i);
                (v, v, v)
            }
            3 => (sample(&planes[0], i), sample(&planes[1], i), sample(&planes[2], i)),
            _ => {
                // Photoshop stores CMYK inverted (0 = full ink).
                let c = 255 - sample(&planes[0], i) as u32;
                let m = 255 - sample(&planes[1], i) as u32;
                let y = 255 - sample(&planes[2], i) as u32;
                let k = 255 - sample(&planes[3], i) as u32;
                let conv = |x: u32| (((255 - x) * (255 - k)) / 255) as u8;
                (conv(c), conv(m), conv(y))
            }
        };
        let a = if has_alpha { sample(&planes[needed], i) } else { 255 };
        rgba[i * 4..i * 4 + 4].copy_from_slice(&[rr, gg, bb, a]);
    }

    Ok(PsdComposite {
        width: width as u32,
        height: height as u32,
        rgba,
        // ICC transforms only make sense for RGB here.
        icc: if mode == 3 { icc } else { None },
        mode_label,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn psd_header(channels: u16, w: u32, h: u32) -> Vec<u8> {
        let mut v = b"8BPS".to_vec();
        v.extend_from_slice(&1u16.to_be_bytes());
        v.extend_from_slice(&[0; 6]);
        v.extend_from_slice(&channels.to_be_bytes());
        v.extend_from_slice(&h.to_be_bytes());
        v.extend_from_slice(&w.to_be_bytes());
        v.extend_from_slice(&8u16.to_be_bytes());
        v.extend_from_slice(&3u16.to_be_bytes()); // RGB
        v.extend_from_slice(&0u32.to_be_bytes()); // color mode data
        v.extend_from_slice(&0u32.to_be_bytes()); // image resources
        v.extend_from_slice(&0u32.to_be_bytes()); // layer & mask
        v
    }

    #[test]
    fn decodes_raw_and_rle_rgb_composite() {
        // 2x1 raw: red, green
        let mut raw = psd_header(3, 2, 1);
        raw.extend_from_slice(&0u16.to_be_bytes());
        raw.extend_from_slice(&[255, 0, 0, 255, 0, 0]); // R G B planes
        let img = decode_composite(&raw).unwrap();
        assert_eq!((img.width, img.height), (2, 1));
        assert_eq!(img.rgba, vec![255, 0, 0, 255, 0, 255, 0, 255]);

        // 3x1 RLE with alpha: R plane = repeat 200 x3, G = literal 1,2,3, B = 0s, A = 128s
        let mut rle = psd_header(4, 3, 1);
        rle.extend_from_slice(&1u16.to_be_bytes());
        let rows: [&[u8]; 4] = [&[0xFE, 200], &[2, 1, 2, 3], &[0xFE, 0], &[0xFE, 128]];
        for r in rows {
            rle.extend_from_slice(&(r.len() as u16).to_be_bytes());
        }
        for r in rows {
            rle.extend_from_slice(r);
        }
        let img = decode_composite(&rle).unwrap();
        assert_eq!(
            img.rgba,
            vec![200, 1, 0, 128, 200, 2, 0, 128, 200, 3, 0, 128]
        );
        assert!(decode_composite(b"8BPS\0\x09").is_err());
    }
}
