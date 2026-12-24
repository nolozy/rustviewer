//! Lightweight Windows Named Pipe IPC for optional single-instance mode.
//! - Zero extra crate dependencies (direct Win32 `kernel32` + `user32` FFI).
//! - 1-byte ACK protocol (`b'A'` accepted / `b'N'` declined) so toggling single-instance
//!   OFF in the running window's `•••` menu takes effect immediately without restarting.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

#[cfg(target_os = "windows")]
mod imp {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use std::ptr;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::thread::JoinHandle;

    const INVALID_HANDLE_VALUE: isize = -1;
    const GENERIC_READ: u32 = 0x8000_0000;
    const GENERIC_WRITE: u32 = 0x4000_0000;
    const OPEN_EXISTING: u32 = 3;
    const PIPE_ACCESS_DUPLEX: u32 = 0x0000_0003;
    const FILE_FLAG_FIRST_PIPE_INSTANCE: u32 = 0x0008_0000;
    const PIPE_TYPE_BYTE: u32 = 0x0000_0000;
    const PIPE_READMODE_BYTE: u32 = 0x0000_0000;
    const PIPE_WAIT: u32 = 0x0000_0000;
    const ERROR_PIPE_CONNECTED: u32 = 535;
    const ERROR_PIPE_BUSY: u32 = 231;
    const ASFW_ANY: u32 = 0xFFFF_FFFF;

    const ACK_ACCEPT: u8 = b'A';
    const ACK_DECLINE: u8 = b'N';

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateNamedPipeW(
            name: *const u16,
            open_mode: u32,
            pipe_mode: u32,
            max_instances: u32,
            out_buf_size: u32,
            in_buf_size: u32,
            default_timeout: u32,
            security_attrs: *const c_void,
        ) -> isize;
        fn ConnectNamedPipe(pipe: isize, overlapped: *mut c_void) -> i32;
        fn DisconnectNamedPipe(pipe: isize) -> i32;
        fn WaitNamedPipeW(name: *const u16, timeout_ms: u32) -> i32;
        fn CreateFileW(
            file_name: *const u16,
            desired_access: u32,
            share_mode: u32,
            security_attrs: *const c_void,
            creation_disposition: u32,
            flags_and_attrs: u32,
            template_file: isize,
        ) -> isize;
        fn ReadFile(
            file: isize,
            buf: *mut u8,
            bytes_to_read: u32,
            bytes_read: *mut u32,
            overlapped: *mut c_void,
        ) -> i32;
        fn WriteFile(
            file: isize,
            buf: *const u8,
            bytes_to_write: u32,
            bytes_written: *mut u32,
            overlapped: *mut c_void,
        ) -> i32;
        fn FlushFileBuffers(file: isize) -> i32;
        fn CloseHandle(handle: isize) -> i32;
        fn GetLastError() -> u32;
    }

    #[link(name = "user32")]
    extern "system" {
        fn AllowSetForegroundWindow(process_id: u32) -> i32;
    }

    fn to_wide(s: &str) -> Vec<u16> {
        std::ffi::OsStr::new(s)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    pub fn default_pipe_name() -> String {
        let user = std::env::var("USERNAME").unwrap_or_else(|_| "user".to_string());
        let safe_user: String = user
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .take(32)
            .collect();
        format!(r"\\.\pipe\RustViewer.SingleInstance.v1.{safe_user}")
    }

    fn absolutize_path(path: &Path) -> PathBuf {
        if path.is_absolute() {
            path.to_path_buf()
        } else if let Ok(cwd) = std::env::current_dir() {
            cwd.join(path)
        } else {
            path.to_path_buf()
        }
    }

    fn encode_request(file: Option<&Path>) -> Vec<u8> {
        match file {
            Some(p) => {
                let abs = absolutize_path(p);
                format!("OPEN:{}\n", abs.to_string_lossy()).into_bytes()
            }
            None => b"FOCUS\n".to_vec(),
        }
    }

    enum ParsedRequest {
        Stop,
        Focus,
        Open(PathBuf),
    }

    fn parse_request(raw: &[u8]) -> Option<ParsedRequest> {
        let text = std::str::from_utf8(raw).ok()?.trim_end_matches(&['\r', '\n'][..]);
        if text == "STOP" {
            Some(ParsedRequest::Stop)
        } else if text == "FOCUS" {
            Some(ParsedRequest::Focus)
        } else if let Some(rest) = text.strip_prefix("OPEN:") {
            if rest.is_empty() {
                Some(ParsedRequest::Focus)
            } else {
                Some(ParsedRequest::Open(PathBuf::from(rest)))
            }
        } else {
            None
        }
    }

    /// Try to forward the launch request to an already running RustViewer instance.
    /// Returns `true` ONLY when an existing instance accepted the handoff.
    pub fn try_forward_to_pipe(pipe_name: &str, file: Option<&Path>) -> bool {
        let wide = to_wide(pipe_name);
        unsafe {
            // Allow the existing RustViewer instance to bring its window to the foreground.
            AllowSetForegroundWindow(ASFW_ANY);

            let mut handle = CreateFileW(
                wide.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                0,
                ptr::null(),
                OPEN_EXISTING,
                0,
                0,
            );
            if handle == INVALID_HANDLE_VALUE && GetLastError() == ERROR_PIPE_BUSY {
                if WaitNamedPipeW(wide.as_ptr(), 500) != 0 {
                    handle = CreateFileW(
                        wide.as_ptr(),
                        GENERIC_READ | GENERIC_WRITE,
                        0,
                        ptr::null(),
                        OPEN_EXISTING,
                        0,
                        0,
                    );
                }
            }
            if handle == INVALID_HANDLE_VALUE {
                return false;
            }

            let payload = encode_request(file);
            let mut written: u32 = 0;
            let write_ok = WriteFile(
                handle,
                payload.as_ptr(),
                payload.len() as u32,
                &mut written,
                ptr::null_mut(),
            ) != 0
                && written as usize == payload.len();
            if write_ok {
                FlushFileBuffers(handle);
            }

            let mut ack = [0u8; 1];
            let mut read_n: u32 = 0;
            let read_ok = write_ok
                && ReadFile(handle, ack.as_mut_ptr(), 1, &mut read_n, ptr::null_mut()) != 0
                && read_n == 1;

            CloseHandle(handle);
            read_ok && ack[0] == ACK_ACCEPT
        }
    }

    pub struct SingleInstanceServer {
        pipe_name: String,
        stop: Arc<AtomicBool>,
        thread: Option<JoinHandle<()>>,
    }

    impl SingleInstanceServer {
        pub fn start_on_pipe<F>(
            pipe_name: String,
            enabled: Arc<AtomicBool>,
            on_request: F,
        ) -> Option<Self>
        where
            F: Fn(Option<PathBuf>) + Send + 'static,
        {
            let wide = to_wide(&pipe_name);
            let pipe_handle = unsafe {
                CreateNamedPipeW(
                    wide.as_ptr(),
                    PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
                    PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                    1,
                    4096,
                    4096,
                    0,
                    ptr::null(),
                )
            };
            if pipe_handle == INVALID_HANDLE_VALUE {
                // Another instance already owns the pipe (e.g. second window when multi-window enabled).
                return None;
            }

            let stop = Arc::new(AtomicBool::new(false));
            let stop_bg = Arc::clone(&stop);

            let thread = std::thread::spawn(move || {
                let mut buf = [0u8; 8192];
                loop {
                    let connected = unsafe {
                        let ok = ConnectNamedPipe(pipe_handle, ptr::null_mut());
                        ok != 0 || GetLastError() == ERROR_PIPE_CONNECTED
                    };
                    if !connected {
                        if stop_bg.load(Ordering::Relaxed) {
                            break;
                        }
                        continue;
                    }

                    // Read until newline or EOF
                    let mut total = 0usize;
                    while total < buf.len() {
                        let mut n: u32 = 0;
                        let ok = unsafe {
                            ReadFile(
                                pipe_handle,
                                buf[total..].as_mut_ptr(),
                                (buf.len() - total) as u32,
                                &mut n,
                                ptr::null_mut(),
                            ) != 0
                        };
                        if !ok || n == 0 {
                            break;
                        }
                        total += n as usize;
                        if buf[..total].contains(&b'\n') {
                            break;
                        }
                    }

                    let parsed = parse_request(&buf[..total]);
                    if stop_bg.load(Ordering::Relaxed)
                        || matches!(parsed, Some(ParsedRequest::Stop))
                    {
                        unsafe {
                            let ack = [ACK_DECLINE];
                            let mut w: u32 = 0;
                            WriteFile(pipe_handle, ack.as_ptr(), 1, &mut w, ptr::null_mut());
                            FlushFileBuffers(pipe_handle);
                            DisconnectNamedPipe(pipe_handle);
                        }
                        break;
                    }

                    let allow = enabled.load(Ordering::Relaxed);
                    let ack = if allow && parsed.is_some() {
                        ACK_ACCEPT
                    } else {
                        ACK_DECLINE
                    };
                    unsafe {
                        let mut w: u32 = 0;
                        WriteFile(pipe_handle, &ack, 1, &mut w, ptr::null_mut());
                        FlushFileBuffers(pipe_handle);
                        DisconnectNamedPipe(pipe_handle);
                    }

                    if allow {
                        match parsed {
                            Some(ParsedRequest::Open(path)) => on_request(Some(path)),
                            Some(ParsedRequest::Focus) => on_request(None),
                            _ => {}
                        }
                    }
                }
                unsafe {
                    CloseHandle(pipe_handle);
                }
            });

            Some(Self {
                pipe_name,
                stop,
                thread: Some(thread),
            })
        }
    }

    impl Drop for SingleInstanceServer {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            // Unblock ConnectNamedPipe with a tiny STOP handshake so the listener thread exits cleanly.
            // The single pipe instance is briefly not listening between DisconnectNamedPipe and the
            // next ConnectNamedPipe (CreateFileW then fails with ERROR_PIPE_BUSY), so retry for a
            // short while; if the handshake never lands, detach the thread instead of hanging.
            let wide = to_wide(&self.pipe_name);
            let mut delivered = false;
            unsafe {
                for _ in 0..50 {
                    let h = CreateFileW(
                        wide.as_ptr(),
                        GENERIC_READ | GENERIC_WRITE,
                        0,
                        ptr::null(),
                        OPEN_EXISTING,
                        0,
                        0,
                    );
                    if h != INVALID_HANDLE_VALUE {
                        let msg = b"STOP\n";
                        let mut w: u32 = 0;
                        WriteFile(h, msg.as_ptr(), msg.len() as u32, &mut w, ptr::null_mut());
                        FlushFileBuffers(h);
                        CloseHandle(h);
                        delivered = true;
                        break;
                    }
                    if GetLastError() == ERROR_PIPE_BUSY {
                        WaitNamedPipeW(wide.as_ptr(), 20);
                    } else {
                        std::thread::sleep(std::time::Duration::from_millis(2));
                    }
                }
            }
            if let Some(t) = self.thread.take() {
                if delivered {
                    let _ = t.join();
                }
            }
        }
    }
}

#[cfg(not(target_os = "windows"))]
mod imp {
    use std::path::{Path, PathBuf};
    use std::sync::atomic::AtomicBool;
    use std::sync::Arc;

    pub fn default_pipe_name() -> String {
        String::new()
    }
    pub fn try_forward_to_pipe(_pipe_name: &str, _file: Option<&Path>) -> bool {
        false
    }
    pub struct SingleInstanceServer;
    impl SingleInstanceServer {
        pub fn start_on_pipe<F>(
            _pipe_name: String,
            _enabled: Arc<AtomicBool>,
            _on_request: F,
        ) -> Option<Self>
        where
            F: Fn(Option<PathBuf>) + Send + 'static,
        {
            None
        }
    }
}

pub use imp::SingleInstanceServer;

/// Attempt to forward the launch request to an already-running instance on the default pipe.
pub fn try_forward_to_existing(file: Option<&Path>) -> bool {
    imp::try_forward_to_pipe(&imp::default_pipe_name(), file)
}

/// Start listening for forwarded open/focus requests from newly launched processes.
pub fn start_server<F>(enabled: Arc<AtomicBool>, on_request: F) -> Option<SingleInstanceServer>
where
    F: Fn(Option<PathBuf>) + Send + 'static,
{
    SingleInstanceServer::start_on_pipe(imp::default_pipe_name(), enabled, on_request)
}

#[cfg(all(test, target_os = "windows"))]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;
    use std::sync::mpsc;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    #[test]
    fn named_pipe_forwards_when_enabled_and_declines_when_disabled() {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let pipe = format!(r"\\.\pipe\RustViewer.Test.{}.{nonce}", std::process::id());
        let enabled = Arc::new(AtomicBool::new(true));
        let (tx, rx) = mpsc::channel();

        let _server = SingleInstanceServer::start_on_pipe(
            pipe.clone(),
            Arc::clone(&enabled),
            move |req| {
                let _ = tx.send(req);
            },
        )
        .expect("pipe server should bind");

        // 1. Enabled + video path -> accepted and delivered
        let sample = Path::new(r"D:\video\日本語テスト.png");
        assert!(imp::try_forward_to_pipe(&pipe, Some(sample)));
        let got = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(got, Some(sample.to_path_buf()));

        // 2. Enabled + focus only -> accepted and delivered as None
        assert!(imp::try_forward_to_pipe(&pipe, None));
        let got2 = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(got2, None);

        // 3. Disabled -> server declines with 'N' so client opens a new window
        enabled.store(false, Ordering::Relaxed);
        assert!(!imp::try_forward_to_pipe(&pipe, Some(sample)));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn named_pipe_stress_50_rapid_cycles() {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        for round in 0..50u32 {
            let pipe = format!(
                r"\\.\pipe\RustViewer.Stress.{}.{nonce}.{round}",
                std::process::id()
            );
            let enabled = Arc::new(AtomicBool::new(true));
            let (tx, rx) = mpsc::channel();
            let server = SingleInstanceServer::start_on_pipe(
                pipe.clone(),
                Arc::clone(&enabled),
                move |req| {
                    let _ = tx.send(req);
                },
            )
            .expect("bind stress pipe");
            let p = PathBuf::from(format!(r"D:\test\img_{round}.png"));
            assert!(imp::try_forward_to_pipe(&pipe, Some(&p)));
            let got = rx.recv_timeout(Duration::from_secs(2)).unwrap();
            assert_eq!(got, Some(p));
            drop(server);
        }
    }
}
