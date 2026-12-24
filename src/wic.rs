//! Windows Imaging Component (windowscodecs.dll) fallback decoder via raw COM vtables.
//! Lets RustViewer open HEIC / HEIF / AVIF / JPEG XL / RAW etc. whenever the matching
//! Windows codec extension is installed — with zero extra crates.

pub struct WicImage {
    pub width: u32,
    pub height: u32,
    /// Straight (non-premultiplied) RGBA8.
    pub rgba: Vec<u8>,
    /// EXIF orientation reported by the WIC metadata reader (1 if unknown).
    pub orientation: u8,
    pub container: &'static str,
    /// Embedded ICC profile, if any (WIC hands out the pixels without applying it).
    pub icc: Option<Vec<u8>>,
}

#[cfg(target_os = "windows")]
mod imp {
    use super::WicImage;
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use std::ptr;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Guid(u32, u16, u16, [u8; 8]);

    const CLSID_WIC_IMAGING_FACTORY: Guid = Guid(
        0xcacaf262,
        0x9370,
        0x4615,
        [0xa1, 0x3b, 0x9f, 0x55, 0x39, 0xda, 0x4c, 0x0a],
    );
    const IID_IWIC_IMAGING_FACTORY: Guid = Guid(
        0xec5ec8a9,
        0xc395,
        0x4314,
        [0x9c, 0x77, 0x54, 0xd7, 0xa9, 0x35, 0xff, 0x70],
    );
    const GUID_PIXEL_32BPP_RGBA: Guid = Guid(
        0xf5c7ad2d,
        0x6a8d,
        0x43dd,
        [0xa7, 0xa8, 0xa2, 0x99, 0x35, 0x26, 0x1a, 0xe9],
    );
    const GUID_CONTAINER_HEIF: Guid = Guid(
        0xe1e62521,
        0x6787,
        0x405b,
        [0xa3, 0x39, 0x50, 0x07, 0x15, 0xb5, 0x76, 0x3f],
    );

    const CLSCTX_INPROC_SERVER: u32 = 0x1;
    const COINIT_MULTITHREADED: u32 = 0x0;
    const GENERIC_READ: u32 = 0x8000_0000;
    const VT_UI2: u16 = 18;

    #[link(name = "ole32")]
    extern "system" {
        fn CoInitializeEx(reserved: *mut c_void, coinit: u32) -> i32;
        fn CoCreateInstance(
            clsid: *const Guid,
            outer: *mut c_void,
            ctx: u32,
            iid: *const Guid,
            out: *mut *mut c_void,
        ) -> i32;
        fn PropVariantClear(pv: *mut PropVariant) -> i32;
    }

    #[repr(C)]
    struct PropVariant {
        vt: u16,
        r1: u16,
        r2: u16,
        r3: u16,
        data: [u64; 2],
    }

    type Vtbl = *const *const c_void;

    unsafe fn vfn(obj: *mut c_void, idx: usize) -> *const c_void {
        let vtbl = *(obj as *const Vtbl);
        *vtbl.add(idx)
    }

    struct Com(*mut c_void);
    impl Drop for Com {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    let release: extern "system" fn(*mut c_void) -> u32 =
                        std::mem::transmute(vfn(self.0, 2));
                    release(self.0);
                }
            }
        }
    }

    fn hr(code: i32, what: &str) -> Result<(), String> {
        if code < 0 {
            Err(format!("WIC {what} failed (0x{:08X})", code as u32))
        } else {
            Ok(())
        }
    }

    fn wide(s: &str) -> Vec<u16> {
        std::ffi::OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
    }

    pub fn decode(path: &Path) -> Result<WicImage, String> {
        unsafe {
            // S_FALSE / RPC_E_CHANGED_MODE are both fine for our purposes.
            let _ = CoInitializeEx(ptr::null_mut(), COINIT_MULTITHREADED);

            let mut factory: *mut c_void = ptr::null_mut();
            hr(
                CoCreateInstance(
                    &CLSID_WIC_IMAGING_FACTORY,
                    ptr::null_mut(),
                    CLSCTX_INPROC_SERVER,
                    &IID_IWIC_IMAGING_FACTORY,
                    &mut factory,
                ),
                "CoCreateInstance",
            )?;
            let factory = Com(factory);

            // IWICImagingFactory::CreateDecoderFromFilename (slot 3)
            let wpath: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
            let create_decoder: extern "system" fn(
                *mut c_void,
                *const u16,
                *const Guid,
                u32,
                u32,
                *mut *mut c_void,
            ) -> i32 = std::mem::transmute(vfn(factory.0, 3));
            let mut decoder: *mut c_void = ptr::null_mut();
            hr(
                create_decoder(factory.0, wpath.as_ptr(), ptr::null(), GENERIC_READ, 0, &mut decoder),
                "CreateDecoderFromFilename (codec not installed?)",
            )?;
            let decoder = Com(decoder);

            // IWICBitmapDecoder::GetContainerFormat (slot 5)
            let get_container: extern "system" fn(*mut c_void, *mut Guid) -> i32 =
                std::mem::transmute(vfn(decoder.0, 5));
            let mut container = Guid(0, 0, 0, [0; 8]);
            let _ = get_container(decoder.0, &mut container);
            let is_heif = container.0 == GUID_CONTAINER_HEIF.0
                && container.1 == GUID_CONTAINER_HEIF.1
                && container.3 == GUID_CONTAINER_HEIF.3;

            // IWICBitmapDecoder::GetFrame (slot 13)
            let get_frame: extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32 =
                std::mem::transmute(vfn(decoder.0, 13));
            let mut frame: *mut c_void = ptr::null_mut();
            hr(get_frame(decoder.0, 0, &mut frame), "GetFrame")?;
            let frame = Com(frame);

            let orientation = read_orientation(frame.0);
            let icc = read_icc(factory.0, frame.0);

            // IWICImagingFactory::CreateFormatConverter (slot 10)
            let create_conv: extern "system" fn(*mut c_void, *mut *mut c_void) -> i32 =
                std::mem::transmute(vfn(factory.0, 10));
            let mut conv: *mut c_void = ptr::null_mut();
            hr(create_conv(factory.0, &mut conv), "CreateFormatConverter")?;
            let conv = Com(conv);

            // IWICFormatConverter::Initialize (slot 8)
            let init: extern "system" fn(
                *mut c_void,
                *mut c_void,
                *const Guid,
                u32,
                *mut c_void,
                f64,
                u32,
            ) -> i32 = std::mem::transmute(vfn(conv.0, 8));
            hr(
                init(conv.0, frame.0, &GUID_PIXEL_32BPP_RGBA, 0, ptr::null_mut(), 0.0, 0),
                "FormatConverter::Initialize",
            )?;

            // IWICBitmapSource::GetSize (slot 3) / CopyPixels (slot 7)
            let get_size: extern "system" fn(*mut c_void, *mut u32, *mut u32) -> i32 =
                std::mem::transmute(vfn(conv.0, 3));
            let (mut w, mut h) = (0u32, 0u32);
            hr(get_size(conv.0, &mut w, &mut h), "GetSize")?;
            if w == 0 || h == 0 || (w as u64) * (h as u64) > 400_000_000 {
                return Err("WIC: invalid image size".into());
            }
            let stride = w * 4;
            let mut buf = vec![0u8; (stride as usize) * (h as usize)];
            let copy: extern "system" fn(*mut c_void, *const c_void, u32, u32, *mut u8) -> i32 =
                std::mem::transmute(vfn(conv.0, 7));
            hr(
                copy(conv.0, ptr::null(), stride, buf.len() as u32, buf.as_mut_ptr()),
                "CopyPixels",
            )?;

            Ok(WicImage {
                width: w,
                height: h,
                rgba: buf,
                // HEIF containers carry their own rotation (irot); avoid double-rotating.
                orientation: if is_heif { 1 } else { orientation },
                container: if is_heif { "HEIF" } else { "WIC" },
                icc,
            })
        }
    }

    /// First embedded ICC profile of the frame.
    unsafe fn read_icc(factory: *mut c_void, frame: *mut c_void) -> Option<Vec<u8>> {
        const PROFILE: i32 = 1; // WICColorContextProfile
        // IWICBitmapFrameDecode::GetColorContexts (slot 9)
        let get_contexts: extern "system" fn(*mut c_void, u32, *mut *mut c_void, *mut u32) -> i32 =
            std::mem::transmute(vfn(frame, 9));
        let mut count = 0u32;
        if get_contexts(frame, 0, ptr::null_mut(), &mut count) < 0 || count == 0 {
            return None;
        }
        // IWICImagingFactory::CreateColorContext (slot 15)
        let create: extern "system" fn(*mut c_void, *mut *mut c_void) -> i32 =
            std::mem::transmute(vfn(factory, 15));
        let mut contexts = Vec::new();
        for _ in 0..count.min(8) {
            let mut c: *mut c_void = ptr::null_mut();
            if create(factory, &mut c) < 0 || c.is_null() {
                return None;
            }
            contexts.push(Com(c));
        }
        let mut raw: Vec<*mut c_void> = contexts.iter().map(|c| c.0).collect();
        if get_contexts(frame, raw.len() as u32, raw.as_mut_ptr(), &mut count) < 0 {
            return None;
        }
        contexts.iter().find_map(|c| {
            // IWICColorContext::GetType (slot 6) / GetProfileBytes (slot 7)
            let get_type: extern "system" fn(*mut c_void, *mut i32) -> i32 =
                std::mem::transmute(vfn(c.0, 6));
            let get_bytes: extern "system" fn(*mut c_void, u32, *mut u8, *mut u32) -> i32 =
                std::mem::transmute(vfn(c.0, 7));
            let (mut ty, mut len) = (0i32, 0u32);
            if get_type(c.0, &mut ty) < 0 || ty != PROFILE {
                return None;
            }
            if get_bytes(c.0, 0, ptr::null_mut(), &mut len) < 0 || len == 0 || len > 16 * 1024 * 1024 {
                return None;
            }
            let mut buf = vec![0u8; len as usize];
            (get_bytes(c.0, len, buf.as_mut_ptr(), &mut len) >= 0).then_some(buf)
        })
    }

    unsafe fn read_orientation(frame: *mut c_void) -> u8 {
        // IWICBitmapFrameDecode::GetMetadataQueryReader (slot 8)
        let get_reader: extern "system" fn(*mut c_void, *mut *mut c_void) -> i32 =
            std::mem::transmute(vfn(frame, 8));
        let mut reader: *mut c_void = ptr::null_mut();
        if get_reader(frame, &mut reader) < 0 || reader.is_null() {
            return 1;
        }
        let reader = Com(reader);
        // IWICMetadataQueryReader::GetMetadataByName (slot 5)
        let get_by_name: extern "system" fn(*mut c_void, *const u16, *mut PropVariant) -> i32 =
            std::mem::transmute(vfn(reader.0, 5));
        let name = wide("System.Photo.Orientation");
        let mut pv = PropVariant {
            vt: 0,
            r1: 0,
            r2: 0,
            r3: 0,
            data: [0; 2],
        };
        let mut o = 1u8;
        if get_by_name(reader.0, name.as_ptr(), &mut pv) >= 0 {
            if pv.vt == VT_UI2 {
                let v = (pv.data[0] & 0xFFFF) as u16;
                if (1..=8).contains(&v) {
                    o = v as u8;
                }
            }
            PropVariantClear(&mut pv);
        }
        o
    }
}

#[cfg(target_os = "windows")]
pub use imp::decode;

#[cfg(not(target_os = "windows"))]
pub fn decode(_path: &std::path::Path) -> Result<WicImage, String> {
    Err("WIC is only available on Windows".into())
}
