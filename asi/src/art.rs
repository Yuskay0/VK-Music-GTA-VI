//! Album cover downloading (WinHTTP) and 256x256 RGBA8 decoding (WinRT WIC BitmapDecoder)
//! for both the embedded VK Music wheel icon and live track cover artwork.
use crate::log;
use windows::Graphics::Imaging::{
    BitmapAlphaMode, BitmapBounds, BitmapDecoder, BitmapInterpolationMode, BitmapPixelFormat,
    BitmapTransform, ColorManagementMode, ExifOrientationMode,
};
use windows::Storage::Streams::{DataWriter, IRandomAccessStream, InMemoryRandomAccessStream};
use windows::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpCrackUrl, WinHttpOpen, WinHttpOpenRequest,
    WinHttpQueryDataAvailable, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse,
    WinHttpSendRequest, WinHttpSetTimeouts, URL_COMPONENTS, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
    WINHTTP_FLAG_SECURE, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
};
use windows_core::{Interface, HSTRING, PCWSTR};

const MAX_COVER_BYTES: usize = 8 << 20; // 8 MiB hard cap for remote cover art
const MAX_SIDE: u32 = 8192;
const SIDE: u32 = crate::icon::W as u32;

/// Fetch an HTTPS cover image via WinHTTP and decode it into a 256x256 opaque RGBA8 pixel buffer.
pub fn fetch_and_decode_cover(url: &str) -> Result<Option<(u64, Vec<u8>)>, String> {
    if !url.starts_with("https://") || url.len() > 2048 {
        return Ok(None);
    }
    let bytes = download_https(url)?;
    if bytes.is_empty() {
        return Ok(None);
    }
    match decode_bytes(&bytes, true) {
        Ok(Some(px)) => {
            let h = hash(&px);
            Ok(Some((h, px)))
        }
        Ok(None) => Ok(None),
        Err(e) => Err(format!("WIC cover decode: {e}")),
    }
}

/// Decode the built-in station PNG on the calling thread, preserving its alpha channel.
pub(crate) fn decode_icon(bytes: &[u8]) -> windows::core::Result<Option<Vec<u8>>> {
    decode_bytes(bytes, false)
}

/// Decode raw image bytes (PNG/JPEG/WebP) into 256x256 RGBA8 via WinRT WIC.
pub(crate) fn decode_bytes(bytes: &[u8], opaque: bool) -> windows::core::Result<Option<Vec<u8>>> {
    use windows::Win32::System::Com::{
        CoIncrementMTAUsage, CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED,
    };
    static KEEP_MTA: std::sync::Once = std::sync::Once::new();
    KEEP_MTA.call_once(|| unsafe {
        let _ = CoIncrementMTAUsage();
    });
    let initialized = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    if initialized == windows::Win32::Foundation::RPC_E_CHANGED_MODE {
        let failed = |message: String| {
            windows::core::Error::new(windows::core::HRESULT(0x80004005u32 as i32), message)
        };
        return std::thread::scope(|scope| {
            let worker = std::thread::Builder::new()
                .name("vk_radio icon decode".to_string())
                .spawn_scoped(scope, || decode_bytes(bytes, opaque))
                .map_err(|e| failed(format!("icon worker: {e}")))?;
            worker
                .join()
                .map_err(|_| failed("icon worker panicked".to_string()))?
        });
    }
    initialized.ok()?;
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { CoUninitialize() };
        }
    }
    let _apartment = Apartment;

    let stream = InMemoryRandomAccessStream::new()?;
    let writer = DataWriter::CreateDataWriter(&stream)?;
    writer.WriteBytes(bytes)?;
    writer.StoreAsync()?.join()?;
    writer.DetachStream()?;
    decode_stream(&stream.cast()?, opaque)
}

fn decode_stream(stream: &IRandomAccessStream, opaque: bool) -> windows::core::Result<Option<Vec<u8>>> {
    stream.Seek(0)?;
    let dec = BitmapDecoder::CreateAsync(stream)?.join()?;
    let (w, h) = (dec.PixelWidth()?, dec.PixelHeight()?);
    if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE || w.max(h) > 4 * w.min(h) {
        return Ok(None);
    }
    let (sw, sh, x, y) = crop(w, h);
    let t = BitmapTransform::new()?;
    t.SetScaledWidth(sw)?;
    t.SetScaledHeight(sh)?;
    t.SetInterpolationMode(BitmapInterpolationMode::Fant)?;
    t.SetBounds(BitmapBounds { X: x, Y: y, Width: SIDE, Height: SIDE })?;
    let data = dec
        .GetPixelDataTransformedAsync(
            BitmapPixelFormat::Rgba8,
            BitmapAlphaMode::Straight,
            &t,
            ExifOrientationMode::IgnoreExifOrientation,
            ColorManagementMode::DoNotColorManage,
        )?
        .join()?
        .DetachPixelData()?;
    if data.len() != crate::icon::PIXELS {
        return Ok(None);
    }
    let mut px = data.to_vec();
    if opaque {
        for a in px.iter_mut().skip(3).step_by(4) {
            *a = 255;
        }
    }
    Ok(Some(px))
}

fn crop(w: u32, h: u32) -> (u32, u32, u32, u32) {
    let short = w.min(h) as u64;
    let sw = ((w as u64 * SIDE as u64 + short / 2) / short).max(SIDE as u64) as u32;
    let sh = ((h as u64 * SIDE as u64 + short / 2) / short).max(SIDE as u64) as u32;
    (sw, sh, (sw - SIDE) / 2, (sh - SIDE) / 2)
}

pub fn hash(px: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for c in px.chunks_exact(16) {
        for &b in &c[..3] {
            h = (h ^ b as u64).wrapping_mul(0x100000001b3);
        }
    }
    h
}

struct WinHttpGuard(*mut core::ffi::c_void);
impl Drop for WinHttpGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

fn download_https(url: &str) -> Result<Vec<u8>, String> {
    let url_w: Vec<u16> = url.encode_utf16().collect();
    let mut host_buf = vec![0u16; 512];
    let mut path_buf = vec![0u16; 2048];
    let mut comps = URL_COMPONENTS {
        dwStructSize: std::mem::size_of::<URL_COMPONENTS>() as u32,
        lpszHostName: windows_core::PWSTR(host_buf.as_mut_ptr()),
        dwHostNameLength: host_buf.len() as u32,
        lpszUrlPath: windows_core::PWSTR(path_buf.as_mut_ptr()),
        dwUrlPathLength: path_buf.len() as u32,
        ..Default::default()
    };
    unsafe {
        WinHttpCrackUrl(&url_w, 0, &mut comps).map_err(|e| format!("WinHttpCrackUrl: {e}"))?;
        let host = HSTRING::from_wide(&host_buf[..comps.dwHostNameLength as usize]);
        let path = HSTRING::from_wide(&path_buf[..comps.dwUrlPathLength as usize]);
        let ua = HSTRING::from("VKRadio/1.1");

        let session = WinHttpOpen(
            PCWSTR(ua.as_ptr()),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        if session.is_null() {
            return Err("WinHttpOpen failed".into());
        }
        let _s = WinHttpGuard(session);
        let _ = WinHttpSetTimeouts(session, 5000, 5000, 5000, 8000);

        let conn = WinHttpConnect(session, PCWSTR(host.as_ptr()), comps.nPort, 0);
        if conn.is_null() {
            return Err("WinHttpConnect failed".into());
        }
        let _c = WinHttpGuard(conn);

        let verb = HSTRING::from("GET");
        let req = WinHttpOpenRequest(
            conn,
            PCWSTR(verb.as_ptr()),
            PCWSTR(path.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        );
        if req.is_null() {
            return Err("WinHttpOpenRequest failed".into());
        }
        let _r = WinHttpGuard(req);

        WinHttpSendRequest(req, None, None, 0, 0, 0)
            .map_err(|e| format!("WinHttpSendRequest: {e}"))?;
        WinHttpReceiveResponse(req, std::ptr::null_mut())
            .map_err(|e| format!("WinHttpReceiveResponse: {e}"))?;

        let mut status: u32 = 0;
        let mut status_len = std::mem::size_of::<u32>() as u32;
        WinHttpQueryHeaders(
            req,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut status as *mut u32 as *mut core::ffi::c_void),
            &mut status_len,
            std::ptr::null_mut(),
        )
        .map_err(|e| format!("WinHttpQueryHeaders: {e}"))?;
        if status != 200 {
            log(&format!("art: HTTP {status} for cover"));
            return Ok(Vec::new());
        }

        let mut out = Vec::new();
        loop {
            let mut avail: u32 = 0;
            WinHttpQueryDataAvailable(req, &mut avail)
                .map_err(|e| format!("WinHttpQueryDataAvailable: {e}"))?;
            if avail == 0 {
                break;
            }
            let to_read = (avail as usize).min(65536);
            if out.len() + to_read > MAX_COVER_BYTES {
                return Err("cover image exceeds 8 MiB limit".into());
            }
            let start = out.len();
            out.resize(start + to_read, 0);
            let mut read: u32 = 0;
            WinHttpReadData(
                req,
                out[start..].as_mut_ptr() as *mut core::ffi::c_void,
                to_read as u32,
                &mut read,
            )
            .map_err(|e| format!("WinHttpReadData: {e}"))?;
            out.truncate(start + read as usize);
            if read == 0 {
                break;
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crops_to_middle_square() {
        assert_eq!(crop(300, 300), (256, 256, 0, 0));
        assert_eq!(crop(600, 300), (512, 256, 128, 0));
        assert_eq!(crop(300, 400), (256, 341, 0, 42));
    }

    #[test]
    fn hash_distinguishes_images() {
        let a = vec![0u8; crate::icon::PIXELS];
        let mut b = a.clone();
        b[0] = 1;
        assert_ne!(hash(&a), hash(&b));
        assert_eq!(hash(&a), hash(&a.clone()));
    }
}
