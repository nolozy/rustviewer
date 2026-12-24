//! Supported formats, magic-byte sniffing, Explorer-style natural sort and sibling scanning.

use std::cmp::Ordering;
use std::path::{Path, PathBuf};

/// Extensions RustViewer browses through in a folder (lowercase, without dot).
pub const IMAGE_EXTS: &[&str] = &[
    "png", "jpg", "jpeg", "jpe", "jfif", "webp", "gif", "bmp", "dib", "ico", "tif", "tiff", "tga",
    "avif", "svg", "svgz", "heic", "heif", "jxl", "psd",
    // Camera RAW (fast embedded JPEG preview + WIC fallback)
    "cr2", "cr3", "nef", "nrw", "arw", "dng", "raf", "orf", "rw2", "pef", "srw",
];

pub const RAW_EXTS: &[&str] = &[
    "cr2", "cr3", "nef", "nrw", "arw", "dng", "raf", "orf", "rw2", "pef", "srw",
];

pub fn is_raw_ext(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| RAW_EXTS.iter().any(|x| e.eq_ignore_ascii_case(x)))
        .unwrap_or(false)
}

pub fn is_supported_ext(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| IMAGE_EXTS.iter().any(|x| e.eq_ignore_ascii_case(x)))
        .unwrap_or(false)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SniffedFormat {
    Png,
    Jpeg,
    Gif,
    WebP,
    Bmp,
    Ico,
    Tiff,
    Tga,
    Svg,
    Psd,
    Avif,
    Heif,
    Jxl,
    Raw,
    Unknown,
}

impl SniffedFormat {
    pub fn label(self) -> &'static str {
        match self {
            Self::Png => "PNG",
            Self::Jpeg => "JPEG",
            Self::Gif => "GIF",
            Self::WebP => "WebP",
            Self::Bmp => "BMP",
            Self::Ico => "ICO",
            Self::Tiff => "TIFF",
            Self::Tga => "TGA",
            Self::Svg => "SVG",
            Self::Psd => "PSD",
            Self::Avif => "AVIF",
            Self::Heif => "HEIC",
            Self::Jxl => "JPEG XL",
            Self::Raw => "RAW",
            Self::Unknown => "IMAGE",
        }
    }
}

/// Identify a format from its first bytes, falling back to the extension for header-less formats.
pub fn sniff(bytes: &[u8], path: &Path) -> SniffedFormat {
    let b = bytes;
    if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        return SniffedFormat::Png;
    }
    if b.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return SniffedFormat::Jpeg;
    }
    if b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a") {
        return SniffedFormat::Gif;
    }
    if b.len() >= 12 && &b[0..4] == b"RIFF" && &b[8..12] == b"WEBP" {
        return SniffedFormat::WebP;
    }
    if b.starts_with(b"BM") {
        return SniffedFormat::Bmp;
    }
    let is_tga_ext = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("tga"));
    // TGA has no magic bytes and its uncompressed header (00 00 02 00) collides with CUR.
    if !is_tga_ext && (b.starts_with(&[0, 0, 1, 0]) || b.starts_with(&[0, 0, 2, 0])) {
        return SniffedFormat::Ico;
    }
    if b.starts_with(b"FUJIFILMCCD-RAW ") {
        return SniffedFormat::Raw;
    }
    if b.len() >= 12 && &b[4..8] == b"ftyp" && &b[8..12] == b"crx " {
        return SniffedFormat::Raw;
    }
    if b.starts_with(b"II*\0") || b.starts_with(b"MM\0*") || b.starts_with(b"IIU\0") || b.starts_with(b"IIRO") || b.starts_with(b"IIRS") {
        if is_raw_ext(path) || b.starts_with(b"IIU\0") || b.starts_with(b"IIRO") || b.starts_with(b"IIRS") {
            return SniffedFormat::Raw;
        }
        return SniffedFormat::Tiff;
    }
    if b.starts_with(b"8BPS") {
        return SniffedFormat::Psd;
    }
    if b.starts_with(&[0xFF, 0x0A]) || b.starts_with(&[0, 0, 0, 0x0C, b'J', b'X', b'L', b' ']) {
        return SniffedFormat::Jxl;
    }
    if b.len() >= 12 && &b[4..8] == b"ftyp" {
        let brand = &b[8..12];
        if brand == b"avif" || brand == b"avis" {
            return SniffedFormat::Avif;
        }
        if matches!(brand, b"heic" | b"heix" | b"hevc" | b"hevx" | b"heim" | b"heis" | b"mif1" | b"msf1") {
            // mif1 may also hold AV1; the compatible brands decide.
            let n = b.len().min(64);
            if b[..n].windows(4).any(|w| w == b"avif") {
                return SniffedFormat::Avif;
            }
            return SniffedFormat::Heif;
        }
    }
    if b.starts_with(&[0x1F, 0x8B]) {
        // gzip: only meaningful for .svgz
        return SniffedFormat::Svg;
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "svg" | "svgz" => SniffedFormat::Svg,
        "tga" => SniffedFormat::Tga,
        _ => {
            let head = String::from_utf8_lossy(&b[..b.len().min(512)]);
            if head.contains("<svg") {
                SniffedFormat::Svg
            } else {
                SniffedFormat::Unknown
            }
        }
    }
}

/// Windows Explorer-like logical comparison (`StrCmpLogicalW` semantics):
/// case-insensitive, and runs of digits compare by numeric value (`img_2` < `img_10`).
/// Zero heap allocations so sorting folders of 5,000+ images stays sub-millisecond.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let mut ai = a.char_indices().peekable();
    let mut bi = b.char_indices().peekable();
    // Leading-zero difference ("1" vs "01") only decides when everything else is equal.
    let mut zero_tiebreak = Ordering::Equal;

    while let (Some(&(ia, ca)), Some(&(ib, cb))) = (ai.peek(), bi.peek()) {
        if ca.is_ascii_digit() && cb.is_ascii_digit() {
            let mut end_a = ia + ca.len_utf8();
            ai.next();
            while let Some(&(pos, ch)) = ai.peek() {
                if !ch.is_ascii_digit() {
                    break;
                }
                end_a = pos + ch.len_utf8();
                ai.next();
            }
            let mut end_b = ib + cb.len_utf8();
            bi.next();
            while let Some(&(pos, ch)) = bi.peek() {
                if !ch.is_ascii_digit() {
                    break;
                }
                end_b = pos + ch.len_utf8();
                bi.next();
            }
            let ra = &a[ia..end_a];
            let rb = &b[ib..end_b];
            let ta = ra.trim_start_matches('0');
            let tb = rb.trim_start_matches('0');
            let ord = ta.len().cmp(&tb.len()).then_with(|| ta.cmp(tb));
            if ord != Ordering::Equal {
                return ord;
            }
            if zero_tiebreak == Ordering::Equal {
                zero_tiebreak = ra.len().cmp(&rb.len());
            }
            continue;
        }
        ai.next();
        bi.next();
        let la = if ca.is_ascii() {
            ca.to_ascii_lowercase()
        } else {
            ca.to_lowercase().next().unwrap_or(ca)
        };
        let lb = if cb.is_ascii() {
            cb.to_ascii_lowercase()
        } else {
            cb.to_lowercase().next().unwrap_or(cb)
        };
        if la != lb {
            return la.cmp(&lb);
        }
    }
    ai.peek()
        .is_some()
        .cmp(&bi.peek().is_some())
        .then(zero_tiebreak)
        .then_with(|| a.cmp(b))
}

pub fn natural_cmp_paths(a: &Path, b: &Path) -> Ordering {
    let an = a.file_name().map(|s| s.to_string_lossy()).unwrap_or_default();
    let bn = b.file_name().map(|s| s.to_string_lossy()).unwrap_or_default();
    natural_cmp(&an, &bn)
}

/// List supported images in the same folder, naturally sorted.
/// Checks extension from the directory entry's filename BEFORE querying file_type so huge
/// folders with non-image files scan quickly.
pub fn scan_sibling_images(path: &Path) -> Vec<PathBuf> {
    let Some(dir) = path.parent() else {
        return vec![path.to_path_buf()];
    };
    let mut files: Vec<PathBuf> = match std::fs::read_dir(dir) {
        Ok(rd) => rd
            .filter_map(|e| e.ok())
            .filter(|e| {
                let name = e.file_name();
                let p = Path::new(&name);
                is_supported_ext(p) && e.file_type().map(|t| t.is_file()).unwrap_or(false)
            })
            .map(|e| e.path())
            .collect(),
        Err(_) => Vec::new(),
    };
    files.sort_by(|a, b| natural_cmp_paths(a, b));
    if !files.iter().any(|p| same_path(p, path)) {
        files.push(path.to_path_buf());
        files.sort_by(|a, b| natural_cmp_paths(a, b));
    }
    files
}

pub fn same_path(a: &Path, b: &Path) -> bool {
    #[cfg(target_os = "windows")]
    {
        a.as_os_str()
            .to_string_lossy()
            .eq_ignore_ascii_case(&b.as_os_str().to_string_lossy())
    }
    #[cfg(not(target_os = "windows"))]
    {
        a == b
    }
}

pub fn human_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    let b = bytes as f64;
    if b >= KB * KB * KB {
        format!("{:.2} GB", b / (KB * KB * KB))
    } else if b >= KB * KB {
        format!("{:.1} MB", b / (KB * KB))
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natural_sort_matches_explorer_order() {
        let mut names = vec![
            "img_10.png",
            "img_2.png",
            "IMG_1.png",
            "img_1a.png",
            "img_01.png",
            "a.png",
            "img_100.png",
            "Img_3.jpg",
            "z9.png",
            "z10.png",
            "写真 2.jpg",
            "写真 11.jpg",
        ];
        names.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(
            names,
            vec![
                "a.png",
                "IMG_1.png",
                "img_01.png",
                "img_1a.png",
                "img_2.png",
                "Img_3.jpg",
                "img_10.png",
                "img_100.png",
                "z9.png",
                "z10.png",
                "写真 2.jpg",
                "写真 11.jpg",
            ]
        );
        assert_eq!(natural_cmp("img_2.png", "img_10.png"), Ordering::Less);
        assert_eq!(natural_cmp("A.png", "a.png"), Ordering::Less); // stable tie-break
        assert_eq!(
            natural_cmp("frame_99999999999999999999.png", "frame_100000000000000000000.png"),
            Ordering::Less
        );
    }

    #[test]
    fn sniff_detects_by_magic_not_extension() {
        let p = Path::new("x.jpg");
        assert_eq!(sniff(b"\x89PNG\r\n\x1a\n....", p), SniffedFormat::Png);
        assert_eq!(sniff(b"RIFF\0\0\0\0WEBPVP8 ", p), SniffedFormat::WebP);
        assert_eq!(sniff(b"\0\0\0\x1cftypavif\0\0\0\0", p), SniffedFormat::Avif);
        assert_eq!(sniff(b"\0\0\0\x18ftypheic\0\0\0\0", p), SniffedFormat::Heif);
        assert_eq!(sniff(b"8BPS\0\x01", p), SniffedFormat::Psd);
        assert_eq!(
            sniff(b"<?xml version='1.0'?><svg xmlns=", Path::new("a.svg")),
            SniffedFormat::Svg
        );
        assert_eq!(sniff(b"\0\0\x02\0\0\0", Path::new("a.tga")), SniffedFormat::Tga);
        assert_eq!(sniff(b"\0\0\x01\0\x01\0", Path::new("a.ico")), SniffedFormat::Ico);
        assert_eq!(sniff(b"\0\0\x0a\0\0\0", Path::new("a.tga")), SniffedFormat::Tga);
    }

    #[test]
    fn human_size_formats() {
        assert_eq!(human_size(512), "512 B");
        assert_eq!(human_size(4_404_019), "4.2 MB");
    }

    #[test]
    fn raw_magic_and_extensions_sniffed() {
        assert_eq!(sniff(b"FUJIFILMCCD-RAW 0201", Path::new("a.raf")), SniffedFormat::Raw);
        assert_eq!(sniff(b"\0\0\0\x18ftypcrx \0\0\0\0", Path::new("a.cr3")), SniffedFormat::Raw);
        assert_eq!(sniff(b"II*\0\x08\0\0\0", Path::new("shot.nef")), SniffedFormat::Raw);
        assert_eq!(sniff(b"II*\0\x08\0\0\0", Path::new("shot.tif")), SniffedFormat::Tiff);
        assert_eq!(sniff(b"IIU\0\x08\0\0\0", Path::new("shot.rw2")), SniffedFormat::Raw);
        assert!(is_supported_ext(Path::new("photo.CR3")));
        assert!(is_supported_ext(Path::new("photo.dng")));
    }

    #[test]
    fn scan_large_folder_fast_and_naturally_sorted() {
        let dir = std::env::temp_dir().join(format!("rv_bigdir_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // Create 1,200 image stubs + 300 non-image files (fast enough for unit tests, large enough to exercise sort).
        for i in 0..1200 {
            let p = dir.join(format!("写真_{i}.png"));
            std::fs::write(&p, b"").unwrap();
        }
        for i in 0..300 {
            let p = dir.join(format!("notes_{i}.txt"));
            std::fs::write(&p, b"ignore").unwrap();
        }
        let target = dir.join("写真_42.png");
        let t0 = std::time::Instant::now();
        let files = scan_sibling_images(&target);
        let elapsed = t0.elapsed();
        assert_eq!(files.len(), 1200);
        assert_eq!(files[0].file_name().unwrap(), "写真_0.png");
        assert_eq!(files[2].file_name().unwrap(), "写真_2.png");
        assert_eq!(files[10].file_name().unwrap(), "写真_10.png");
        assert_eq!(files[1199].file_name().unwrap(), "写真_1199.png");
        assert!(elapsed.as_secs() < 5, "scan took too long: {elapsed:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
