use std::path::Path;

use egui::{Context, FontData, FontDefinitions, FontFamily};

type FontBytes = &'static [u8];

/// Font files are memory-mapped read-only instead of read into the heap: only the glyph
/// tables actually touched become resident, the pages are shared with other processes, and
/// egui borrows the slice (an owned `Vec` would be cloned once more inside epaint).
/// The mapping is intentionally kept for the life of the process.
#[cfg(windows)]
fn map_font(path: &Path) -> Option<FontBytes> {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    extern "system" {
        fn CreateFileW(
            file_name: *const u16,
            desired_access: u32,
            share_mode: u32,
            security_attrs: *const c_void,
            creation_disposition: u32,
            flags_and_attrs: u32,
            template_file: isize,
        ) -> isize;
        fn GetFileSizeEx(file: isize, size: *mut i64) -> i32;
        fn CreateFileMappingW(
            file: isize,
            sa: *mut c_void,
            protect: u32,
            size_hi: u32,
            size_lo: u32,
            name: *const u16,
        ) -> isize;
        fn MapViewOfFile(map: isize, access: u32, off_hi: u32, off_lo: u32, len: usize) -> *mut c_void;
        fn CloseHandle(handle: isize) -> i32;
    }
    const GENERIC_READ: u32 = 0x8000_0000;
    const FILE_SHARE_READ: u32 = 1;
    const FILE_SHARE_DELETE: u32 = 4;
    const OPEN_EXISTING: u32 = 3;
    const PAGE_READONLY: u32 = 2;
    const FILE_MAP_READ: u32 = 4;
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    unsafe {
        let file = CreateFileW(
            wide.as_ptr(),
            GENERIC_READ,
            FILE_SHARE_READ | FILE_SHARE_DELETE,
            std::ptr::null(),
            OPEN_EXISTING,
            0,
            0,
        );
        if file == 0 || file == -1 {
            return None;
        }
        let mut size = 0i64;
        if GetFileSizeEx(file, &mut size) == 0 || size <= 0 {
            CloseHandle(file);
            return None;
        }
        let map = CreateFileMappingW(file, std::ptr::null_mut(), PAGE_READONLY, 0, 0, std::ptr::null());
        CloseHandle(file);
        if map == 0 {
            return None;
        }
        let view = MapViewOfFile(map, FILE_MAP_READ, 0, 0, 0);
        // The view keeps the section alive after its handle is closed.
        CloseHandle(map);
        if view.is_null() {
            return None;
        }
        Some(std::slice::from_raw_parts(view as *const u8, size as usize))
    }
}

#[cfg(not(windows))]
fn map_font(path: &Path) -> Option<FontBytes> {
    std::fs::read(path).ok().map(|v| &*Box::leak(v.into_boxed_slice()))
}

/// Font files opened (mapped) in parallel with Win32/OpenGL window startup.
pub struct PreloadedFonts {
    win_ui: Option<FontBytes>,
    /// Segoe UI Symbol: arrows / check marks / bullets (egui's bundled fonts are not compiled in).
    symbols: Option<FontBytes>,
    jp_sans: Option<FontBytes>,
    sys_mono: Option<FontBytes>,
}

impl PreloadedFonts {
    pub fn load() -> Self {
        #[cfg(target_os = "windows")]
        let win_ui = map_font(Path::new(r"C:\Windows\Fonts\segoeui.ttf"));
        #[cfg(not(target_os = "windows"))]
        let win_ui = None;
        #[cfg(target_os = "windows")]
        let symbols = map_font(Path::new(r"C:\Windows\Fonts\seguisym.ttf"));
        #[cfg(not(target_os = "windows"))]
        let symbols = None;

        #[cfg(target_os = "windows")]
        let jp_candidates: &[&str] = &[
            r"C:\Windows\Fonts\BIZ-UDGothicR.ttc",
            r"C:\Windows\Fonts\meiryo.ttc",
            r"C:\Windows\Fonts\msgothic.ttc",
            r"C:\Windows\Fonts\YuGothM.ttc",
        ];
        #[cfg(target_os = "macos")]
        let jp_candidates: &[&str] = &[
            "/System/Library/Fonts/ヒラギノ角ゴシック W4.ttc",
            "/System/Library/Fonts/Hiragino Sans GB.ttc",
            "/Library/Fonts/Arial Unicode.ttf",
        ];
        #[cfg(target_os = "linux")]
        let jp_candidates: &[&str] = &[
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/truetype/takao-gothic/TakaoPGothic.ttf",
        ];
        let jp_sans = jp_candidates.iter().find_map(|p| map_font(Path::new(p)));

        #[cfg(target_os = "windows")]
        let mono_candidates: &[&str] = &[
            r"C:\Windows\Fonts\CascadiaMono.ttf",
            r"C:\Windows\Fonts\consola.ttf",
        ];
        #[cfg(target_os = "macos")]
        let mono_candidates: &[&str] = &[
            "/System/Library/Fonts/SFNSMono.ttf",
            "/System/Library/Fonts/Menlo.ttc",
        ];
        #[cfg(target_os = "linux")]
        let mono_candidates: &[&str] = &["/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf"];
        let sys_mono = mono_candidates.iter().find_map(|p| map_font(Path::new(p)));

        Self {
            win_ui,
            symbols,
            jp_sans,
            sys_mono,
        }
    }
}

/// Configure clean, properly centered UI & Japanese fonts from preloaded bytes.
/// On Windows, Segoe UI + BIZ UDGothic avoids YuGothic's large top-ascent offset inside buttons.
pub fn configure_japanese_fonts_from_preloaded(ctx: &Context, pre: PreloadedFonts) {
    let mut fonts = FontDefinitions::default();
    fonts.families.entry(FontFamily::Proportional).or_default();
    fonts.families.entry(FontFamily::Monospace).or_default();

    if let Some(bytes) = pre.win_ui {
        fonts
            .font_data
            .insert("win_ui".to_owned(), FontData::from_static(bytes).into());
        if let Some(family) = fonts.families.get_mut(&FontFamily::Proportional) {
            family.insert(0, "win_ui".to_owned());
        }
    }

    if let Some(bytes) = pre.jp_sans {
        let font_name = "jp_sans".to_owned();
        fonts
            .font_data
            .insert(font_name.clone(), FontData::from_static(bytes).into());
        if let Some(family) = fonts.families.get_mut(&FontFamily::Proportional) {
            let idx = if family.first().map(|s| s.as_str()) == Some("win_ui") {
                1
            } else {
                0
            };
            family.insert(idx, font_name.clone());
        }
        if let Some(family) = fonts.families.get_mut(&FontFamily::Monospace) {
            family.push(font_name);
        }
    }

    if let Some(bytes) = pre.sys_mono {
        let font_name = "sys_mono".to_owned();
        fonts
            .font_data
            .insert(font_name.clone(), FontData::from_static(bytes).into());
        if let Some(family) = fonts.families.get_mut(&FontFamily::Monospace) {
            family.insert(0, font_name);
        }
    }

    if let Some(bytes) = pre.symbols {
        fonts
            .font_data
            .insert("symbols".to_owned(), FontData::from_static(bytes).into());
        for fam in [FontFamily::Proportional, FontFamily::Monospace] {
            if let Some(family) = fonts.families.get_mut(&fam) {
                family.push("symbols".to_owned());
            }
        }
    }

    ctx.set_fonts(fonts);
}
