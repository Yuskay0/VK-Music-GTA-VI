//! Read-only background GitHub Releases update checker for `vk_radio.asi`.
//! Never downloads or modifies binaries: only checks `/releases/latest` JSON and lets
//! the user open the GitHub Releases page in their browser if they choose to update.
use windows::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpCrackUrl, WinHttpOpen, WinHttpOpenRequest,
    WinHttpQueryDataAvailable, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse,
    WinHttpSendRequest, WinHttpSetTimeouts, URL_COMPONENTS, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
    WINHTTP_FLAG_SECURE, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
};
use windows_core::{HSTRING, PCWSTR};

pub const RELEASES_PAGE: &str = "https://github.com/Yuskay0/VK-Music-GTA-VI/releases/latest";
const API_LATEST_URL: &str = "https://api.github.com/repos/Yuskay0/VK-Music-GTA-VI/releases/latest";
const MAX_JSON_BYTES: usize = 512 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateInfo {
    pub version: String,
    pub html_url: String,
}

/// Parse a `v1.2.3` or `1.2.3` version string into `(major, minor, patch)`.
pub fn parse_semver(raw: &str) -> Option<(u32, u32, u32)> {
    let s = raw.trim().trim_start_matches(['v', 'V']);
    let core = s.split(['-', '+']).next()?.trim();
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u32>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u32>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u32>().ok()?;
    Some((major, minor, patch))
}

pub fn is_newer(remote_tag: &str, current_ver: &str) -> bool {
    match (parse_semver(remote_tag), parse_semver(current_ver)) {
        (Some(r), Some(c)) => r > c,
        _ => false,
    }
}

fn is_trusted_github_page(url: &str) -> bool {
    if !url.starts_with("https://") || url.len() > 2048 {
        return false;
    }
    let lower = url.to_ascii_lowercase();
    let Some(host) = crate::adblock::extract_host(&lower) else {
        return false;
    };
    host == "github.com"
}

pub fn parse_release_json(
    json_bytes: &[u8],
    current_ver: &str,
) -> Result<Option<UpdateInfo>, String> {
    let v: serde_json::Value =
        serde_json::from_slice(json_bytes).map_err(|e| format!("release json: {e}"))?;
    let tag = v
        .get("tag_name")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim();
    if tag.is_empty() || !is_newer(tag, current_ver) {
        return Ok(None);
    }

    let html_url = v
        .get("html_url")
        .and_then(|x| x.as_str())
        .filter(|u| is_trusted_github_page(u))
        .unwrap_or(RELEASES_PAGE)
        .to_string();

    Ok(Some(UpdateInfo {
        version: tag.to_string(),
        html_url,
    }))
}

/// Query GitHub Releases for a newer version than `env!("CARGO_PKG_VERSION")`.
pub fn check_latest() -> Result<Option<UpdateInfo>, String> {
    let bytes = https_get(
        API_LATEST_URL,
        Some("Accept: application/vnd.github+json\r\n"),
        MAX_JSON_BYTES,
        8000,
    )?;
    parse_release_json(&bytes, env!("CARGO_PKG_VERSION"))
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

fn https_get(
    url: &str,
    extra_headers: Option<&str>,
    max_bytes: usize,
    recv_timeout_ms: i32,
) -> Result<Vec<u8>, String> {
    let url_w: Vec<u16> = url.encode_utf16().collect();
    let mut host_buf = vec![0u16; 512];
    let mut path_buf = vec![0u16; 2048];
    let mut extra_buf = vec![0u16; 2048];
    let mut comps = URL_COMPONENTS {
        dwStructSize: std::mem::size_of::<URL_COMPONENTS>() as u32,
        lpszHostName: windows_core::PWSTR(host_buf.as_mut_ptr()),
        dwHostNameLength: host_buf.len() as u32,
        lpszUrlPath: windows_core::PWSTR(path_buf.as_mut_ptr()),
        dwUrlPathLength: path_buf.len() as u32,
        lpszExtraInfo: windows_core::PWSTR(extra_buf.as_mut_ptr()),
        dwExtraInfoLength: extra_buf.len() as u32,
        ..Default::default()
    };

    unsafe {
        WinHttpCrackUrl(&url_w, 0, &mut comps).map_err(|e| format!("WinHttpCrackUrl: {e}"))?;
        let host = HSTRING::from_wide(&host_buf[..comps.dwHostNameLength as usize]);
        let mut full_path = Vec::with_capacity(
            comps.dwUrlPathLength as usize + comps.dwExtraInfoLength as usize,
        );
        full_path.extend_from_slice(&path_buf[..comps.dwUrlPathLength as usize]);
        full_path.extend_from_slice(&extra_buf[..comps.dwExtraInfoLength as usize]);
        let path = HSTRING::from_wide(&full_path);

        let ua = HSTRING::from(format!("VK-Music-GTA-VI/{}", env!("CARGO_PKG_VERSION")));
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
        let _ = WinHttpSetTimeouts(session, 5000, 6000, 6000, recv_timeout_ms);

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

        let hdr_w: Option<Vec<u16>> = extra_headers.map(|h| h.encode_utf16().collect());
        WinHttpSendRequest(req, hdr_w.as_deref(), None, 0, 0, 0)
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
            return Err(format!("HTTP {status}"));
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
            if out.len() + to_read > max_bytes {
                return Err("response exceeded size limit".into());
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
    fn semver_parsing_and_comparison() {
        assert_eq!(parse_semver("v1.1.3"), Some((1, 1, 3)));
        assert_eq!(parse_semver("1.2.0-beta.1"), Some((1, 2, 0)));
        assert!(is_newer("v1.1.4", "1.1.3"));
        assert!(is_newer("v1.2.0", "1.1.9"));
        assert!(is_newer("v2.0.0", "1.9.9"));
        assert!(!is_newer("v1.1.3", "1.1.3"));
        assert!(!is_newer("v1.1.2", "1.1.3"));
    }

    #[test]
    fn release_json_detects_newer_version() {
        let raw = br#"{
            "tag_name": "v1.2.0",
            "html_url": "https://github.com/Yuskay0/VK-Music-GTA-VI/releases/tag/v1.2.0"
        }"#;
        let info = parse_release_json(raw, "1.1.3").unwrap().unwrap();
        assert_eq!(info.version, "v1.2.0");
        assert_eq!(
            info.html_url,
            "https://github.com/Yuskay0/VK-Music-GTA-VI/releases/tag/v1.2.0"
        );
        assert!(parse_release_json(raw, "1.2.0").unwrap().is_none());
    }

    #[test]
    fn falls_back_to_canonical_page_for_untrusted_html_url() {
        let raw = br#"{
            "tag_name": "v1.2.0",
            "html_url": "https://evil.example.com/fake"
        }"#;
        let info = parse_release_json(raw, "1.1.3").unwrap().unwrap();
        assert_eq!(info.html_url, RELEASES_PAGE);
    }
}
