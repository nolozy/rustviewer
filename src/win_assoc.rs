//! Windows per-user (`HKCU`) "Open With" & "Default Apps" registration.
//! Requires NO administrator privileges and notifies Windows Shell immediately.

#[cfg(target_os = "windows")]
mod imp {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use std::ptr;

    const HKEY_CURRENT_USER: isize = -2147483647; // 0x80000001u32 as isize
    const KEY_WRITE: u32 = 0x20006;
    const KEY_READ: u32 = 0x20019;
    const REG_SZ: u32 = 1;
    const REG_OPTION_NON_VOLATILE: u32 = 0;
    const ERROR_SUCCESS: i32 = 0;

    const SHCNE_ASSOCCHANGED: i32 = 0x0800_0000;
    const SHCNF_IDLIST: u32 = 0x0000;
    const SW_SHOWNORMAL: i32 = 1;

    const PROG_ID: &str = "RustViewer.Image";
    const APP_NAME: &str = "RustViewer";
    const IMAGE_EXTS: &[&str] = &[
        ".png", ".jpg", ".jpeg", ".jpe", ".jfif", ".webp", ".gif", ".bmp", ".dib", ".ico", ".tif",
        ".tiff", ".tga", ".avif", ".svg", ".svgz", ".heic", ".heif", ".jxl", ".psd",
        ".cr2", ".cr3", ".nef", ".nrw", ".arw", ".dng", ".raf", ".orf", ".rw2", ".pef", ".srw",
    ];

    #[link(name = "advapi32")]
    extern "system" {
        fn RegCreateKeyExW(
            hkey: isize,
            subkey: *const u16,
            reserved: u32,
            class: *const u16,
            options: u32,
            sam: u32,
            security: *const c_void,
            result: *mut isize,
            disposition: *mut u32,
        ) -> i32;
        fn RegOpenKeyExW(
            hkey: isize,
            subkey: *const u16,
            options: u32,
            sam: u32,
            result: *mut isize,
        ) -> i32;
        fn RegSetValueExW(
            hkey: isize,
            value_name: *const u16,
            reserved: u32,
            val_type: u32,
            data: *const u8,
            cb_data: u32,
        ) -> i32;
        fn RegQueryValueExW(
            hkey: isize,
            value_name: *const u16,
            reserved: *mut u32,
            val_type: *mut u32,
            data: *mut u8,
            cb_data: *mut u32,
        ) -> i32;
        fn RegDeleteValueW(hkey: isize, value_name: *const u16) -> i32;
        fn RegDeleteTreeW(hkey: isize, subkey: *const u16) -> i32;
        fn RegCloseKey(hkey: isize) -> i32;
    }

    #[link(name = "shell32")]
    extern "system" {
        fn SHChangeNotify(event_id: i32, flags: u32, item1: *const c_void, item2: *const c_void);
        fn ShellExecuteW(
            hwnd: isize,
            operation: *const u16,
            file: *const u16,
            params: *const u16,
            dir: *const u16,
            show_cmd: i32,
        ) -> isize;
    }

    fn to_wide(s: &str) -> Vec<u16> {
        std::ffi::OsStr::new(s)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    fn set_sz(subkey: &str, name: Option<&str>, value: &str) -> Result<(), String> {
        let w_sub = to_wide(subkey);
        let mut hkey: isize = 0;
        let rc = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                w_sub.as_ptr(),
                0,
                ptr::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_WRITE,
                ptr::null(),
                &mut hkey,
                ptr::null_mut(),
            )
        };
        if rc != ERROR_SUCCESS {
            return Err(format!("RegCreateKeyExW({subkey}) failed: {rc}"));
        }

        let w_name = name.map(to_wide);
        let name_ptr = w_name.as_ref().map_or(ptr::null(), |v| v.as_ptr());
        let w_val = to_wide(value);
        let cb = (w_val.len() * 2) as u32;
        let rc2 = unsafe {
            RegSetValueExW(
                hkey,
                name_ptr,
                0,
                REG_SZ,
                w_val.as_ptr() as *const u8,
                cb,
            )
        };
        unsafe {
            RegCloseKey(hkey);
        }
        if rc2 != ERROR_SUCCESS {
            return Err(format!("RegSetValueExW({subkey}) failed: {rc2}"));
        }
        Ok(())
    }

    fn read_default_sz(subkey: &str) -> Option<String> {
        let w_sub = to_wide(subkey);
        let mut hkey: isize = 0;
        let rc = unsafe {
            RegOpenKeyExW(HKEY_CURRENT_USER, w_sub.as_ptr(), 0, KEY_READ, &mut hkey)
        };
        if rc != ERROR_SUCCESS {
            return None;
        }
        let mut cb: u32 = 0;
        let mut vtype: u32 = 0;
        let q1 = unsafe {
            RegQueryValueExW(
                hkey,
                ptr::null(),
                ptr::null_mut(),
                &mut vtype,
                ptr::null_mut(),
                &mut cb,
            )
        };
        if q1 != ERROR_SUCCESS || cb < 2 || vtype != REG_SZ {
            unsafe { RegCloseKey(hkey) };
            return None;
        }
        let mut buf = vec![0u16; (cb as usize + 1) / 2];
        let q2 = unsafe {
            RegQueryValueExW(
                hkey,
                ptr::null(),
                ptr::null_mut(),
                &mut vtype,
                buf.as_mut_ptr() as *mut u8,
                &mut cb,
            )
        };
        unsafe { RegCloseKey(hkey) };
        if q2 != ERROR_SUCCESS {
            return None;
        }
        while buf.last() == Some(&0) {
            buf.pop();
        }
        Some(String::from_utf16_lossy(&buf))
    }

    fn delete_tree(subkey: &str) {
        let w_sub = to_wide(subkey);
        unsafe {
            RegDeleteTreeW(HKEY_CURRENT_USER, w_sub.as_ptr());
        }
    }

    fn delete_value(subkey: &str, name: &str) {
        let w_sub = to_wide(subkey);
        let mut hkey: isize = 0;
        let rc = unsafe {
            RegOpenKeyExW(HKEY_CURRENT_USER, w_sub.as_ptr(), 0, KEY_WRITE, &mut hkey)
        };
        if rc == ERROR_SUCCESS {
            let w_name = to_wide(name);
            unsafe {
                RegDeleteValueW(hkey, w_name.as_ptr());
                RegCloseKey(hkey);
            }
        }
    }

    fn notify_shell() {
        unsafe {
            SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, ptr::null(), ptr::null());
        }
    }

    pub fn register_for_exe(exe_path: &Path) -> Result<(), String> {
        let exe_str = exe_path.to_string_lossy().to_string();
        let exe_name = exe_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("RustViewer.exe");
        let cmd = format!("\"{exe_str}\" \"%1\"");
        let icon = format!("{exe_str},0");

        // 1. Applications\RustViewer.exe ("Open With" menu in Explorer & rustyfiles)
        let app_key = format!(r"Software\Classes\Applications\{exe_name}");
        set_sz(&app_key, None, APP_NAME)?;
        set_sz(&app_key, Some("FriendlyAppName"), APP_NAME)?;
        set_sz(&format!(r"{app_key}\DefaultIcon"), None, &icon)?;
        set_sz(&format!(r"{app_key}\shell\open"), Some("FriendlyAppName"), APP_NAME)?;
        set_sz(&format!(r"{app_key}\shell\open\command"), None, &cmd)?;
        for ext in IMAGE_EXTS {
            set_sz(&format!(r"{app_key}\SupportedTypes"), Some(ext), "")?;
        }

        // 2. ProgID (RustViewer.Image)
        let prog_key = format!(r"Software\Classes\{PROG_ID}");
        set_sz(&prog_key, None, "RustViewer Image")?;
        set_sz(&prog_key, Some("FriendlyTypeName"), "RustViewer Image")?;
        set_sz(&format!(r"{prog_key}\DefaultIcon"), None, &icon)?;
        set_sz(&format!(r"{prog_key}\shell\open"), Some("FriendlyAppName"), APP_NAME)?;
        set_sz(&format!(r"{prog_key}\shell\open\command"), None, &cmd)?;

        // 3. Capabilities + RegisteredApplications (Windows 10/11 "Default Apps" Settings)
        let cap_key = r"Software\RustViewer\Capabilities";
        set_sz(cap_key, Some("ApplicationName"), APP_NAME)?;
        set_sz(
            cap_key,
            Some("ApplicationDescription"),
            "超軽量・高速な Rust 製ネイティブ画像ビューワー",
        )?;
        set_sz(cap_key, Some("ApplicationIcon"), &icon)?;
        for ext in IMAGE_EXTS {
            set_sz(&format!(r"{cap_key}\FileAssociations"), Some(ext), PROG_ID)?;
        }
        set_sz(r"Software\RegisteredApplications", Some(APP_NAME), cap_key)?;

        // 4. Per-extension OpenWithProgids & OpenWithList (Explorer + rustyfiles right-click menu)
        for ext in IMAGE_EXTS {
            set_sz(
                &format!(r"Software\Classes\{ext}\OpenWithProgids"),
                Some(PROG_ID),
                "",
            )?;
        }

        notify_shell();
        Ok(())
    }

    pub fn register_current_exe() -> Result<(), String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        register_for_exe(&exe)
    }

    pub fn unregister() {
        delete_value(r"Software\RegisteredApplications", APP_NAME);
        delete_tree(r"Software\RustViewer");
        delete_tree(&format!(r"Software\Classes\{PROG_ID}"));
        delete_tree(r"Software\Classes\Applications\RustViewer.exe");
        for ext in IMAGE_EXTS {
            delete_value(&format!(r"Software\Classes\{ext}\OpenWithProgids"), PROG_ID);
        }
        notify_shell();
    }

    pub fn is_registered_for_current_exe() -> bool {
        let Ok(exe) = std::env::current_exe() else {
            return false;
        };
        let expected = format!("\"{}\" \"%1\"", exe.to_string_lossy());
        read_default_sz(&format!(r"Software\Classes\{PROG_ID}\shell\open\command"))
            .map(|v| v.eq_ignore_ascii_case(&expected))
            .unwrap_or(false)
    }

    pub fn open_default_apps_settings() {
        let op = to_wide("open");
        let uri = to_wide("ms-settings:defaultapps?registeredAppUser=RustViewer");
        unsafe {
            ShellExecuteW(
                0,
                op.as_ptr(),
                uri.as_ptr(),
                ptr::null(),
                ptr::null(),
                SW_SHOWNORMAL,
            );
        }
    }
}

#[cfg(target_os = "windows")]
pub use imp::{
    is_registered_for_current_exe, open_default_apps_settings, register_current_exe, unregister,
};

#[cfg(not(target_os = "windows"))]
pub fn register_current_exe() -> Result<(), String> {
    Ok(())
}
#[cfg(not(target_os = "windows"))]
pub fn unregister() {}
#[cfg(not(target_os = "windows"))]
pub fn is_registered_for_current_exe() -> bool {
    false
}
#[cfg(not(target_os = "windows"))]
pub fn open_default_apps_settings() {}
