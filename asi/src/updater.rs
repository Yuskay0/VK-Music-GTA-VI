//! Background GitHub Releases update checker and safe in-place self-updater for `vk_radio.asi`.
//!
//! Windows allows renaming a currently loaded DLL (`MoveFileExW` to `vk_radio.asi.old`) and
//! placing the newly downloaded, SHA-256-verified `vk_radio.asi` in its place. On the next
//! launch of GTA VI, the new plugin loads automatically and deletes `vk_radio.asi.old`.
use crate::log;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use windows::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpCrackUrl, WinHttpOpen, WinHttpOpenRequest,
    WinHttpQueryDataAvailable, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse,
    WinHttpSendRequest, WinHttpSetTimeouts, URL_COMPONENTS, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
    WINHTTP_FLAG_SECURE, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
};
use windows_core::{HSTRING, PCWSTR};
use windows_sys::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_REPLACE_EXISTING};

pub const REPO: &str = "Yuskay0/VK-Music-GTA-VI";
pub const RELEASES_PAGE: &str = "https://github.com/Yuskay0/VK-Music-GTA-VI/releases/latest";
const API_LATEST_URL: &str = "https://api.github.com/repos/Yuskay0/VK-Music-GTA-VI/releases/latest";
const MAX_JSON_BYTES: usize = 512 * 1024;
const MAX_ASI_BYTES: usize = 16 * 1024 * 1024;
const MIN_ASI_BYTES: usize = 64 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateInfo {
    pub version: String,
    pub html_url: String,
    pub asi_url: Option<String>,
    pub sha256_url: Option<String>,
}

/// Remove leftover `vk_radio.asi.old` / `vk_radio.asi.new` from a previous in-place update.
pub fn cleanup_old_binaries() {
    let cur = crate::our_path();
    if cur.as_os_str().is_empty() {
        return;
    }
    for suffix in [".old", ".new"] {
        let candidate = append_suffix(&cur, suffix);
        if candidate.is_file() {
            match std::fs::remove_file(&candidate) {
                Ok(()) => log(&format!("updater: removed leftover {}", candidate.display())),
                Err(e) => log(&format!("updater: could not remove {}: {e}", candidate.display())),
            }
        }
    }
}

fn append_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut os = path.as_os_str().to_os_string();
    os.push(suffix);
    PathBuf::from(os)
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

fn is_trusted_github_url(url: &str) -> bool {
    if !url.starts_with("https://") || url.len() > 2048 {
        return false;
    }
    let lower = url.to_ascii_lowercase();
    let Some(host) = crate::adblock::extract_host(&lower) else {
        return false;
    };
    matches!(
        host,
        "github.com"
            | "api.github.com"
            | "objects.githubusercontent.com"
            | "release-assets.githubusercontent.com"
            | "github-releases.githubusercontent.com"
    )
}

/// Extract the expected 64-char hex SHA-256 for `filename` from a `SHA256SUMS.txt` file.
pub fn parse_sha256_for(sums_text: &str, filename: &str) -> Option<String> {
    let target = filename.to_ascii_lowercase();
    for line in sums_text.lines() {
        let trimmed = line.trim().trim_start_matches('\u{feff}');
        if trimmed.is_empty() {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let hash = parts.next()?;
        let name = parts.next()?.trim_start_matches('*');
        if hash.len() == 64
            && hash.bytes().all(|b| b.is_ascii_hexdigit())
            && name.eq_ignore_ascii_case(&target)
        {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

/// Verify that `bytes` looks like a valid 64-bit Windows PE DLL (`MZ` + `PE\0\0`).
pub fn is_valid_pe_dll(bytes: &[u8]) -> bool {
    if bytes.len() < MIN_ASI_BYTES || bytes.len() > MAX_ASI_BYTES {
        return false;
    }
    if &bytes[0..2] != b"MZ" {
        return false;
    }
    let pe_off = u32::from_le_bytes([bytes[0x3c], bytes[0x3d], bytes[0x3e], bytes[0x3f]]) as usize;
    if pe_off + 24 > bytes.len() {
        return false;
    }
    if &bytes[pe_off..pe_off + 4] != b"PE\0\0" {
        return false;
    }
    let machine = u16::from_le_bytes([bytes[pe_off + 4], bytes[pe_off + 5]]);
    let chars = u16::from_le_bytes([bytes[pe_off + 22], bytes[pe_off + 23]]);
    machine == 0x8664 && (chars & 0x2000) != 0 // IMAGE_FILE_MACHINE_AMD64 && IMAGE_FILE_DLL
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(out, "{b:02x}");
    }
    out
}

pub fn parse_release_json(json_bytes: &[u8], current_ver: &str) -> Result<Option<UpdateInfo>, String> {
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
        .filter(|u| is_trusted_github_url(u))
        .unwrap_or(RELEASES_PAGE)
        .to_string();

    let mut asi_url = None;
    let mut sha256_url = None;
    if let Some(assets) = v.get("assets").and_then(|x| x.as_array()) {
        for a in assets {
            let name = a.get("name").and_then(|x| x.as_str()).unwrap_or("");
            let dl = a
                .get("browser_download_url")
                .and_then(|x| x.as_str())
                .filter(|u| is_trusted_github_url(u));
            if let Some(url) = dl {
                if name.eq_ignore_ascii_case("vk_radio.asi") {
                    asi_url = Some(url.to_string());
                } else if name.eq_ignore_ascii_case("SHA256SUMS.txt") {
                    sha256_url = Some(url.to_string());
                }
            }
        }
    }

    Ok(Some(UpdateInfo {
        version: tag.to_string(),
        html_url,
        asi_url,
        sha256_url,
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

/// Download the new `vk_radio.asi`, verify SHA-256 + PE64 DLL header, and atomically swap
/// the running `.asi` to `.old` so the next launch of GTA VI loads the updated binary.
pub fn download_and_stage_update(info: &UpdateInfo) -> Result<String, String> {
    let asi_url = info
        .asi_url
        .as_deref()
        .ok_or_else(|| "В релизе на GitHub не найден файл vk_radio.asi".to_string())?;
    if !is_trusted_github_url(asi_url) {
        return Err("Недоверенный URL загрузки".into());
    }

    // 1. Download expected SHA-256 checksum if published with the release
    let expected_sha = if let Some(sum_url) = info.sha256_url.as_deref() {
        if !is_trusted_github_url(sum_url) {
            return Err("Недоверенный URL SHA256SUMS.txt".into());
        }
        let sum_bytes = https_get(sum_url, None, 64 * 1024, 10000)?;
        let sum_text = String::from_utf8_lossy(&sum_bytes);
        parse_sha256_for(&sum_text, "vk_radio.asi")
    } else {
        None
    };

    // 2. Download new vk_radio.asi
    let asi_bytes = https_get(asi_url, None, MAX_ASI_BYTES, 30000)?;
    if !is_valid_pe_dll(&asi_bytes) {
        return Err("Скачанный файл не прошёл проверку PE64 DLL".into());
    }

    // 3. Verify SHA-256 strictly whenever SHA256SUMS.txt provided one
    let actual_sha = sha256_hex(&asi_bytes);
    if let Some(exp) = expected_sha {
        if actual_sha != exp {
            return Err(format!(
                "Не совпал SHA-256! Ожидалось {}..., получено {}...",
                &exp[..12],
                &actual_sha[..12]
            ));
        }
        log(&format!("updater: SHA-256 verified ({}...)", &actual_sha[..16]));
    } else {
        log(&format!(
            "updater: SHA256SUMS.txt had no vk_radio.asi entry; PE64 verified ({} bytes)",
            asi_bytes.len()
        ));
    }

    // 4. Write to vk_radio.asi.new next to running vk_radio.asi, then swap
    let cur = crate::our_path();
    if cur.as_os_str().is_empty() || !cur.is_file() {
        return Err("Не удалось определить путь к текущему vk_radio.asi".into());
    }
    let new_path = append_suffix(&cur, ".new");
    let old_path = append_suffix(&cur, ".old");

    std::fs::write(&new_path, &asi_bytes)
        .map_err(|e| format!("Не удалось записать {}: {e}", new_path.display()))?;

    if let Err(e) = move_replace(&cur, &old_path) {
        let _ = std::fs::remove_file(&new_path);
        return Err(format!("Не удалось переименовать текущий vk_radio.asi: {e}"));
    }

    if let Err(e) = move_replace(&new_path, &cur) {
        // Roll back immediately so the user is never left without vk_radio.asi
        let _ = move_replace(&old_path, &cur);
        let _ = std::fs::remove_file(&new_path);
        return Err(format!("Не удалось установить новый vk_radio.asi: {e}"));
    }

    log(&format!(
        "updater: staged {} at {} (active on next game launch)",
        info.version,
        cur.display()
    ));
    Ok(info.version.clone())
}

fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    s.encode_wide().chain(Some(0)).collect()
}

fn move_replace(from: &Path, to: &Path) -> Result<(), String> {
    let f = wide(from.as_os_str());
    let t = wide(to.as_os_str());
    let ok = unsafe { MoveFileExW(f.as_ptr(), t.as_ptr(), MOVEFILE_REPLACE_EXISTING) };
    if ok != 0 {
        Ok(())
    } else {
        Err(format!("Win32 error {}", std::io::Error::last_os_error()))
    }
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
                return Err("Ответ сервера превышает лимит размера".into());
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
        assert_eq!(parse_semver("v1.1.4"), Some((1, 1, 4)));
        assert_eq!(parse_semver("1.2.0-beta.1"), Some((1, 2, 0)));
        assert!(is_newer("v1.1.5", "1.1.4"));
        assert!(is_newer("v1.2.0", "1.1.9"));
        assert!(is_newer("v2.0.0", "1.9.9"));
        assert!(!is_newer("v1.1.4", "1.1.4"));
        assert!(!is_newer("v1.1.3", "1.1.4"));
    }

    #[test]
    fn sha256sums_parser_handles_bom_and_asterisk() {
        let hash = "a".repeat(64);
        let text = format!("\u{feff}{hash}  *vk_radio.asi\r\n{}  VK-Radio-win-x64.zip\n", "b".repeat(64));
        assert_eq!(parse_sha256_for(&text, "vk_radio.asi"), Some(hash));
        assert_eq!(parse_sha256_for(&text, "missing.asi"), None);
    }

    #[test]
    fn release_json_detects_newer_version_and_assets() {
        let raw = br#"{
            "tag_name": "v1.2.0",
            "html_url": "https://github.com/Yuskay0/VK-Music-GTA-VI/releases/tag/v1.2.0",
            "assets": [
                {"name": "vk_radio.asi", "browser_download_url": "https://github.com/Yuskay0/VK-Music-GTA-VI/releases/download/v1.2.0/vk_radio.asi"},
                {"name": "SHA256SUMS.txt", "browser_download_url": "https://github.com/Yuskay0/VK-Music-GTA-VI/releases/download/v1.2.0/SHA256SUMS.txt"}
            ]
        }"#;
        let info = parse_release_json(raw, "1.1.4").unwrap().unwrap();
        assert_eq!(info.version, "v1.2.0");
        assert!(info.asi_url.unwrap().ends_with("/vk_radio.asi"));
        assert!(info.sha256_url.unwrap().ends_with("/SHA256SUMS.txt"));
        assert!(parse_release_json(raw, "1.2.0").unwrap().is_none());
    }

    #[test]
    fn rejects_untrusted_download_hosts() {
        assert!(is_trusted_github_url("https://github.com/Yuskay0/VK-Music-GTA-VI/releases/tag/v1.2.0"));
        assert!(is_trusted_github_url("https://objects.githubusercontent.com/file"));
        assert!(!is_trusted_github_url("http://github.com/insecure"));
        assert!(!is_trusted_github_url("https://evil.example.com/vk_radio.asi"));
    }

    #[test]
    fn pe_dll_validator_checks_headers() {
        let mut buf = vec![0u8; MIN_ASI_BYTES];
        buf[0..2].copy_from_slice(b"MZ");
        buf[0x3c..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        buf[0x80..0x84].copy_from_slice(b"PE\0\0");
        buf[0x84..0x86].copy_from_slice(&0x8664u16.to_le_bytes());
        buf[0x96..0x98].copy_from_slice(&0x2000u16.to_le_bytes());
        assert!(is_valid_pe_dll(&buf));
        buf[0x96..0x98].copy_from_slice(&0x0000u16.to_le_bytes()); // not a DLL
        assert!(!is_valid_pe_dll(&buf));
    }
}
