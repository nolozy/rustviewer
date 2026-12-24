//! Safe file operations: Recycle Bin (undoable) via `SHFileOperationW`.

use std::path::Path;

#[cfg(target_os = "windows")]
pub fn move_to_recycle_bin(path: &Path) -> Result<(), String> {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;

    const FO_DELETE: u32 = 0x0003;
    const FOF_SILENT: u16 = 0x0004;
    const FOF_ALLOWUNDO: u16 = 0x0040;
    const FOF_WANTNUKEWARNING: u16 = 0x4000;

    #[repr(C)]
    struct ShFileOpStructW {
        hwnd: isize,
        w_func: u32,
        p_from: *const u16,
        p_to: *const u16,
        f_flags: u16,
        f_any_operations_aborted: i32,
        h_name_mappings: *mut c_void,
        lpsz_progress_title: *const u16,
    }

    #[link(name = "shell32")]
    extern "system" {
        fn SHFileOperationW(op: *mut ShFileOpStructW) -> i32;
    }

    // pFrom must be double-NUL terminated.
    let mut from: Vec<u16> = path.as_os_str().encode_wide().collect();
    from.push(0);
    from.push(0);
    let mut op = ShFileOpStructW {
        hwnd: 0,
        w_func: FO_DELETE,
        p_from: from.as_ptr(),
        p_to: std::ptr::null(),
        // ALLOWUNDO = Recycle Bin; Windows' own "confirm delete" preference still applies.
        // WANTNUKEWARNING = warn instead of silently deleting when recycling is impossible.
        f_flags: FOF_ALLOWUNDO | FOF_WANTNUKEWARNING | FOF_SILENT,
        f_any_operations_aborted: 0,
        h_name_mappings: std::ptr::null_mut(),
        lpsz_progress_title: std::ptr::null(),
    };
    let rc = unsafe { SHFileOperationW(&mut op) };
    if rc != 0 {
        return Err(format!("SHFileOperationW failed (0x{rc:X})"));
    }
    if op.f_any_operations_aborted != 0 || path.exists() {
        return Err("cancelled".to_string());
    }
    Ok(())
}

#[cfg(not(target_os = "windows"))]
pub fn move_to_recycle_bin(_path: &Path) -> Result<(), String> {
    Err("Recycle Bin is only supported on Windows".into())
}
