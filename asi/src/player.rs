//! Embedded Win32 STA UI thread hosting:
//! - System Tray icon (`Shell_NotifyIconW`) with context menu & sign-in balloon tip
//! - Native Win32 VK Music player window with top control bar (volume slider, adblock toggle,
//!   VK Mix, VK Music, Extensions folder, 100% mixer reset)
//! - Statically linked Microsoft Edge WebView2 (`webview2-com` / `WebView2LoaderStatic.lib`).
use crate::adblock;
use crate::log;
use crate::updater::UpdateInfo;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;
use webview2_com::Microsoft::Web::WebView2::Win32::{
    CreateCoreWebView2EnvironmentWithOptions, ICoreWebView2, ICoreWebView2Controller,
    ICoreWebView2Environment, ICoreWebView2EnvironmentOptions, ICoreWebView2Profile7,
    ICoreWebView2_13, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
};
use webview2_com::{
    take_pwstr, AddScriptToExecuteOnDocumentCreatedCompletedHandler,
    CoreWebView2EnvironmentOptions, CreateCoreWebView2ControllerCompletedHandler,
    CreateCoreWebView2EnvironmentCompletedHandler, NavigationStartingEventHandler,
    NewWindowRequestedEventHandler, ProcessFailedEventHandler,
    ProfileAddBrowserExtensionCompletedHandler, WebMessageReceivedEventHandler,
    WebResourceRequestedEventHandler,
};
use windows::Win32::Foundation::{HWND as WinHwnd, RECT as WinRect};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows_core::{Interface, HSTRING, PCWSTR, PWSTR};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    CreateFontW, CreateSolidBrush, DeleteObject, GetStockObject, SetBkColor, SetTextColor,
    DEFAULT_GUI_FONT, HBRUSH, HDC, HFONT,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
    SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows_sys::Win32::System::Threading::{
    OpenProcess, WaitForSingleObject, PROCESS_SET_QUOTA, PROCESS_TERMINATE,
};
use windows_sys::Win32::UI::Controls::{
    InitCommonControlsEx, ICC_BAR_CLASSES, INITCOMMONCONTROLSEX, TBM_SETPOS, TBM_SETRANGE,
    TBM_SETTICFREQ,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow;

const TBM_GETPOS: u32 = 0x0400; // WM_USER + 0
use windows_sys::Win32::UI::Shell::{
    ShellExecuteW, Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO,
    NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CheckMenuItem, CreateIconFromResourceEx, CreatePopupMenu, CreateWindowExW,
    DefWindowProcW, DestroyIcon, DestroyMenu, DestroyWindow, DispatchMessageW, GetClientRect,
    GetCursorPos, GetMessageW, GetWindowLongPtrW, IsIconic, IsWindowVisible, MessageBoxW,
    PostMessageW, PostQuitMessage, RegisterClassW, SendMessageW, SetForegroundWindow,
    SetMenuDefaultItem, SetWindowLongPtrW, SetWindowPos, SetWindowTextW, ShowWindow,
    TrackPopupMenu, TranslateMessage, BM_GETCHECK, BM_SETCHECK, BS_AUTOCHECKBOX, BS_PUSHBUTTON,
    CW_USEDEFAULT, GWLP_USERDATA, HICON, ICON_BIG, ICON_SMALL, LR_DEFAULTCOLOR, MB_ICONINFORMATION,
    MB_OK, MF_BYCOMMAND, MF_CHECKED, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, MINMAXINFO, MSG,
    SWP_NOZORDER, SW_HIDE, SW_RESTORE, SW_SHOW, SW_SHOWNORMAL, TPM_BOTTOMALIGN, TPM_LEFTALIGN,
    TPM_RIGHTBUTTON, WM_APP, WM_CLOSE, WM_COMMAND, WM_CTLCOLORBTN, WM_CTLCOLORSTATIC, WM_DESTROY,
    WM_GETMINMAXINFO, WM_HSCROLL, WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_RBUTTONUP, WM_SETFONT,
    WM_SETICON, WM_SIZE, WNDCLASSW, WS_CHILD, WS_CLIPCHILDREN, WS_OVERLAPPEDWINDOW, WS_TABSTOP,
    WS_VISIBLE,
};

const VK_BRIDGE_JS: &str = include_str!("../../assets/vk_bridge.js");
const VK_ICO_BYTES: &[u8] = include_bytes!("../../assets/vk_radio.ico");

const BROWSER_ARGS: &str = "--autoplay-policy=no-user-gesture-required \
    --disable-background-timer-throttling \
    --disable-renderer-backgrounding \
    --disable-backgrounding-occluded-windows";

const TOOLBAR_H: i32 = 42;
const BANNER_H: i32 = 34;
const VOL_MIN_DB: f32 = -20.0;
const VOL_MAX_DB: f32 = 18.0;
const SLIDER_STEPS: i32 = 76; // 0.5 dB per step: -20.0 .. +18.0 dB

const WM_APP_CMD: u32 = WM_APP + 1;
const WM_APP_TRAY: u32 = WM_APP + 2;
const WM_APP_QUIT: u32 = WM_APP + 3;

const ID_SLIDER_VOL: usize = 1001;
const ID_LBL_VOL_VAL: usize = 1002;
const ID_CHK_ADBLOCK: usize = 1003;
const ID_BTN_MIX: usize = 1004;
const ID_BTN_MUSIC: usize = 1005;
const ID_BTN_EXT: usize = 1006;
const ID_BTN_RESET_MIXER: usize = 1007;
const ID_CHK_SHOW_START: usize = 1008;
const ID_UPD_LABEL: usize = 1009;
const ID_BTN_UPD_INSTALL: usize = 1010;
const ID_BTN_UPD_GITHUB: usize = 1011;
const ID_BTN_UPD_CLOSE: usize = 1012;

const IDM_OPEN: usize = 2001;
const IDM_MIX: usize = 2002;
const IDM_NEXT: usize = 2003;
const IDM_PREV: usize = 2004;
const IDM_ADBLOCK: usize = 2005;
const IDM_EXTENSIONS: usize = 2006;
const IDM_RELOAD: usize = 2007;
const IDM_RESET_MIXER: usize = 2008;
const IDM_SHOW_START: usize = 2009;
const IDM_UPDATE: usize = 2010;

const TRAY_UID: u32 = 1;

#[derive(Clone, Debug)]
pub struct PlayerConfig {
    pub initial_volume_db: f32,
    pub album_art: bool,
    pub auto_mix: bool,
    pub check_updates: bool,
}

#[derive(Clone, Debug)]
pub enum PlayerCmd {
    Mode(&'static str),
    Next,
    Prev,
    SyncVolumeDb(f32),
    ToggleWindow,
    UpdateAvailable(UpdateInfo),
    UpdateStatus {
        text: String,
        done: bool,
        busy: bool,
    },
}

#[derive(Clone, Debug)]
pub enum PlayerEvent {
    EnginePid(u32),
    Ready,
    AuthNeeded,
    State {
        playing: bool,
    },
    Track {
        id: String,
        title: String,
        artist: String,
        album: String,
        source: String,
    },
    CoverUrl {
        id: String,
        url: String,
    },
    SliderVolumeDb(f32),
    ResetMixer100,
    Error(String),
}

pub fn data_root_dir() -> PathBuf {
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        if !local.is_empty() {
            return PathBuf::from(local).join("VKRadio");
        }
    }
    crate::our_dir().join("VKRadio")
}

pub fn profile_dir() -> PathBuf {
    data_root_dir().join("Profile")
}

pub fn extensions_dir() -> PathBuf {
    data_root_dir().join("Extensions")
}

pub struct PlayerHandle {
    hwnd: Arc<AtomicIsize>,
    cmds: Arc<Mutex<VecDeque<PlayerCmd>>>,
    thread: Option<JoinHandle<()>>,
}

impl PlayerHandle {
    pub fn spawn(cfg: PlayerConfig, events: mpsc::Sender<PlayerEvent>) -> Result<Self, String> {
        let hwnd = Arc::new(AtomicIsize::new(0));
        let cmds = Arc::new(Mutex::new(VecDeque::new()));
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(), String>>();

        let hwnd_bg = hwnd.clone();
        let cmds_bg = cmds.clone();
        let thread = std::thread::Builder::new()
            .name("vk_radio player".into())
            .spawn(move || {
                run_sta_thread(cfg, events, hwnd_bg, cmds_bg, ready_tx);
            })
            .map_err(|e| format!("spawn player thread: {e}"))?;

        match ready_rx.recv_timeout(Duration::from_secs(10)) {
            Ok(Ok(())) => Ok(Self {
                hwnd,
                cmds,
                thread: Some(thread),
            }),
            Ok(Err(e)) => {
                let _ = thread.join();
                Err(e)
            }
            Err(_) => {
                log("player: UI thread startup timed out after 10 s");
                Ok(Self {
                    hwnd,
                    cmds,
                    thread: Some(thread),
                })
            }
        }
    }

    pub fn send(&self, cmd: PlayerCmd) {
        if let Ok(mut q) = self.cmds.lock() {
            q.push_back(cmd);
        }
        let h = self.hwnd.load(Ordering::Acquire);
        if h != 0 {
            unsafe {
                PostMessageW(h as HWND, WM_APP_CMD, 0, 0);
            }
        }
    }

    pub fn shutdown(mut self) {
        let h = self.hwnd.load(Ordering::Acquire);
        if h != 0 {
            unsafe {
                PostMessageW(h as HWND, WM_APP_QUIT, 0, 0);
            }
        }
        if let Some(t) = self.thread.take() {
            use std::os::windows::io::AsRawHandle;
            let waited = unsafe { WaitForSingleObject(t.as_raw_handle() as _, 5000) };
            if waited == windows_sys::Win32::Foundation::WAIT_OBJECT_0 {
                let _ = t.join();
                log("player: embedded WebView2 UI thread stopped");
            } else {
                log("player: embedded WebView2 UI thread did not stop within 5 s");
            }
        }
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn db_to_slider(db: f32) -> i32 {
    (((db.clamp(VOL_MIN_DB, VOL_MAX_DB) - VOL_MIN_DB) * 2.0).round() as i32).clamp(0, SLIDER_STEPS)
}

fn slider_to_db(pos: i32) -> f32 {
    (VOL_MIN_DB + (pos.clamp(0, SLIDER_STEPS) as f32) * 0.5).clamp(VOL_MIN_DB, VOL_MAX_DB)
}

fn format_db_label(db: f32) -> String {
    let sign = if db > 0.05 { "+" } else { "" };
    format!("{sign}{db:.1} дБ")
}

/// Load a Windows HICON from an embedded `.ico` byte slice without writing any file to disk.
fn load_icon_from_ico(bytes: &[u8], want_size: i32) -> HICON {
    if bytes.len() < 6 {
        return std::ptr::null_mut();
    }
    let count = u16::from_le_bytes([bytes[4], bytes[5]]) as usize;
    if count == 0 || bytes.len() < 6 + count * 16 {
        return std::ptr::null_mut();
    }
    let mut best: Option<(i32, usize, usize)> = None;
    for i in 0..count {
        let base = 6 + i * 16;
        let w = if bytes[base] == 0 { 256 } else { bytes[base] as i32 };
        let size = u32::from_le_bytes([
            bytes[base + 8],
            bytes[base + 9],
            bytes[base + 10],
            bytes[base + 11],
        ]) as usize;
        let off = u32::from_le_bytes([
            bytes[base + 12],
            bytes[base + 13],
            bytes[base + 14],
            bytes[base + 15],
        ]) as usize;
        if off + size > bytes.len() {
            continue;
        }
        let diff = (w - want_size).abs();
        if best.map_or(true, |(bd, _, _)| diff < bd) {
            best = Some((diff, off, size));
        }
    }
    let Some((_, off, size)) = best else {
        return std::ptr::null_mut();
    };
    unsafe {
        CreateIconFromResourceEx(
            bytes[off..off + size].as_ptr(),
            size as u32,
            1, // TRUE = icon
            0x0003_0000,
            want_size,
            want_size,
            LR_DEFAULTCOLOR,
        )
    }
}

fn read_adblock_pref(profile: &Path) -> bool {
    match std::fs::read_to_string(profile.join("adblock.txt")) {
        Ok(s) => {
            let t = s.trim();
            !(t == "0" || t.eq_ignore_ascii_case("false"))
        }
        Err(_) => true,
    }
}

fn save_adblock_pref(profile: &Path, enabled: bool) {
    let _ = std::fs::write(profile.join("adblock.txt"), if enabled { "1" } else { "0" });
}

fn read_show_on_start_pref(profile: &Path) -> bool {
    match std::fs::read_to_string(profile.join("show_on_start.txt")) {
        Ok(s) => {
            let t = s.trim();
            !(t == "0" || t.eq_ignore_ascii_case("false"))
        }
        Err(_) => true,
    }
}

fn save_show_on_start_pref(profile: &Path, enabled: bool) {
    let _ = std::fs::write(
        profile.join("show_on_start.txt"),
        if enabled { "1" } else { "0" },
    );
}

/// Bind the embedded msedgewebview2.exe root process to a KILL_ON_JOB_CLOSE Win32 Job Object so
/// Windows always cleans up WebView2 and releases `%LOCALAPPDATA%\VKRadio\Profile\` even after a
/// game crash or Alt+F4.
fn attach_kill_on_close_job(pid: u32) -> HANDLE {
    if pid == 0 || pid == std::process::id() {
        return std::ptr::null_mut();
    }
    unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() {
            log("player: CreateJobObjectW failed");
            return std::ptr::null_mut();
        }
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const core::ffi::c_void,
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        ) == 0
        {
            log("player: SetInformationJobObject(KILL_ON_JOB_CLOSE) failed");
            CloseHandle(job);
            return std::ptr::null_mut();
        }
        let proc = OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, 0, pid);
        if proc.is_null() {
            log(&format!("player: OpenProcess({pid}) failed for job assignment"));
            CloseHandle(job);
            return std::ptr::null_mut();
        }
        let ok = AssignProcessToJobObject(job, proc) != 0;
        CloseHandle(proc);
        if !ok {
            log(&format!(
                "player: AssignProcessToJobObject({pid}) skipped (nested jobs unavailable)"
            ));
            CloseHandle(job);
            return std::ptr::null_mut();
        }
        log(&format!(
            "player: bound WebView2 browser pid {pid} to KILL_ON_JOB_CLOSE job"
        ));
        job
    }
}

fn read_start_url(profile: &Path) -> String {
    if let Ok(s) = std::fs::read_to_string(profile.join("last_url.txt")) {
        let u = s.trim();
        if adblock::is_vk_music_url(u) {
            return u.to_string();
        }
    }
    "https://vk.com/music".to_string()
}

fn open_in_shell(target: &str) {
    let verb = wide("open");
    let path = wide(target);
    unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            path.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        );
    }
}

struct UiState {
    hwnd: HWND,
    hwnd_slider: HWND,
    hwnd_vol_val: HWND,
    hwnd_adblock: HWND,
    hwnd_show_start: HWND,
    hwnd_btn_mix: HWND,
    hwnd_btn_music: HWND,
    hwnd_btn_ext: HWND,
    hwnd_btn_reset: HWND,
    hwnd_lbl_vol: HWND,
    hwnd_upd_lbl: HWND,
    hwnd_btn_upd_install: HWND,
    hwnd_btn_upd_github: HWND,
    hwnd_btn_upd_close: HWND,
    font: HFONT,
    bg_brush: HBRUSH,
    banner_brush: HBRUSH,
    icon_big: HICON,
    icon_small: HICON,
    tray_added: bool,
    webview_job: HANDLE,

    profile: PathBuf,
    extensions: PathBuf,
    events: mpsc::Sender<PlayerEvent>,
    cmds: Arc<Mutex<VecDeque<PlayerCmd>>>,
    hwnd_slot: Arc<AtomicIsize>,

    env: Option<ICoreWebView2Environment>,
    controller: Option<ICoreWebView2Controller>,
    webview: Option<ICoreWebView2>,

    bridge_loaded: bool,
    configured: bool,
    adblock: bool,
    show_on_start: bool,
    album_art: bool,
    auto_mix: bool,
    volume_db: f32,
    mode: &'static str,
    syncing_slider: bool,
    exiting: bool,

    update_info: Option<UpdateInfo>,
    banner_visible: bool,
    update_busy: bool,
    update_done: bool,
}

impl UiState {
    fn post_js(&self, msg: &str) {
        if let Some(web) = self.webview.as_ref() {
            let w = HSTRING::from(msg);
            unsafe {
                let _ = web.PostWebMessageAsString(PCWSTR(w.as_ptr()));
            }
        }
    }

    fn show_window(&mut self) {
        unsafe {
            if IsIconic(self.hwnd) != 0 {
                ShowWindow(self.hwnd, SW_RESTORE);
            } else {
                ShowWindow(self.hwnd, SW_SHOW);
            }
            SetForegroundWindow(self.hwnd);
        }
        self.sync_webview_bounds_and_visibility();
    }

    fn hide_window(&mut self) {
        unsafe {
            ShowWindow(self.hwnd, SW_HIDE);
        }
        self.sync_webview_bounds_and_visibility();
    }

    fn toggle_window(&mut self) {
        let visible = unsafe { IsWindowVisible(self.hwnd) != 0 && IsIconic(self.hwnd) == 0 };
        if visible {
            self.hide_window();
        } else {
            self.show_window();
        }
    }

    fn sync_webview_bounds_and_visibility(&self) {
        let Some(ctrl) = self.controller.as_ref() else {
            return;
        };
        unsafe {
            let mut rc: RECT = std::mem::zeroed();
            GetClientRect(self.hwnd, &mut rc);
            let top = if self.banner_visible {
                TOOLBAR_H + BANNER_H
            } else {
                TOOLBAR_H
            };
            let bounds = WinRect {
                left: 0,
                top,
                right: rc.right.max(1),
                bottom: rc.bottom.max(top + 1),
            };
            let _ = ctrl.SetBounds(bounds);
            // Keep WebView2 controller awake even while the parent HWND is hidden via SW_HIDE so
            // vk.com/music finishes loading and WebAudio/WASAPI audio sessions activate reliably on
            // 2nd launch when the user unchecks "Окно при старте".
            let _ = ctrl.SetIsVisible(!self.exiting);
        }
    }

    fn layout_toolbar(&self) {
        unsafe {
            let mut rc: RECT = std::mem::zeroed();
            GetClientRect(self.hwnd, &mut rc);
            let w = rc.right.max(930);
            let y = 9;

            let _ = SetWindowPos(self.hwnd_lbl_vol, std::ptr::null_mut(), 10, y + 3, 72, 22, SWP_NOZORDER);
            let _ = SetWindowPos(self.hwnd_slider, std::ptr::null_mut(), 84, 7, 130, 28, SWP_NOZORDER);
            let _ = SetWindowPos(self.hwnd_vol_val, std::ptr::null_mut(), 218, y + 3, 62, 22, SWP_NOZORDER);
            let _ = SetWindowPos(self.hwnd_adblock, std::ptr::null_mut(), 284, y + 1, 102, 24, SWP_NOZORDER);
            let _ = SetWindowPos(self.hwnd_show_start, std::ptr::null_mut(), 392, y + 1, 144, 24, SWP_NOZORDER);

            // Right-aligned action buttons
            let mut rx = w - 10;
            for (h, bw) in [
                (self.hwnd_btn_reset, 82),
                (self.hwnd_btn_ext, 96),
                (self.hwnd_btn_music, 88),
                (self.hwnd_btn_mix, 90),
            ] {
                rx -= bw;
                let _ = SetWindowPos(h, std::ptr::null_mut(), rx, 7, bw, 28, SWP_NOZORDER);
                rx -= 6;
            }

            // Optional update notification banner directly below toolbar
            let sw = if self.banner_visible { SW_SHOW } else { SW_HIDE };
            if self.banner_visible {
                let by = TOOLBAR_H + 4;
                let bh = BANNER_H - 8;
                let close_w = 28;
                let gh_w = 80;
                let upd_w = 138;
                let close_x = w - 10 - close_w;
                let gh_x = close_x - 6 - gh_w;
                let upd_x = gh_x - 6 - upd_w;
                let lbl_w = (upd_x - 16).max(200);
                let _ = SetWindowPos(self.hwnd_upd_lbl, std::ptr::null_mut(), 10, by + 2, lbl_w, bh, SWP_NOZORDER);
                let _ = SetWindowPos(self.hwnd_btn_upd_install, std::ptr::null_mut(), upd_x, by, upd_w, bh, SWP_NOZORDER);
                let _ = SetWindowPos(self.hwnd_btn_upd_github, std::ptr::null_mut(), gh_x, by, gh_w, bh, SWP_NOZORDER);
                let _ = SetWindowPos(self.hwnd_btn_upd_close, std::ptr::null_mut(), close_x, by, close_w, bh, SWP_NOZORDER);
            }
            for h in [
                self.hwnd_upd_lbl,
                self.hwnd_btn_upd_install,
                self.hwnd_btn_upd_github,
                self.hwnd_btn_upd_close,
            ] {
                ShowWindow(h, sw);
            }
        }
        self.sync_webview_bounds_and_visibility();
    }

    fn update_volume_ui(&mut self, db: f32) {
        self.volume_db = db.clamp(VOL_MIN_DB, VOL_MAX_DB);
        self.syncing_slider = true;
        unsafe {
            SendMessageW(
                self.hwnd_slider,
                TBM_SETPOS,
                1,
                db_to_slider(self.volume_db) as LPARAM,
            );
            let lbl = wide(&format_db_label(self.volume_db));
            SetWindowTextW(self.hwnd_vol_val, lbl.as_ptr());
        }
        self.syncing_slider = false;
    }

    fn set_adblock(&mut self, enabled: bool) {
        self.adblock = enabled;
        save_adblock_pref(&self.profile, enabled);
        unsafe {
            SendMessageW(
                self.hwnd_adblock,
                BM_SETCHECK,
                if enabled { 1 } else { 0 },
                0,
            );
        }
        if self.bridge_loaded {
            self.post_js(if enabled { "adblock_on" } else { "adblock_off" });
        }
    }

    fn set_show_on_start(&mut self, enabled: bool) {
        self.show_on_start = enabled;
        save_show_on_start_pref(&self.profile, enabled);
        unsafe {
            SendMessageW(
                self.hwnd_show_start,
                BM_SETCHECK,
                if enabled { 1 } else { 0 },
                0,
            );
        }
        log(&format!("player: show_on_start -> {enabled}"));
    }

    fn on_update_available(&mut self, info: UpdateInfo) {
        let can_self_update = info.asi_url.is_some();
        let text = format!(
            "  Доступно обновление VK Music {} (у вас v{})",
            info.version,
            env!("CARGO_PKG_VERSION")
        );
        let balloon = format!(
            "Вышла версия {}. Откройте окно VK Music, чтобы обновиться в 1 клик или перейти на GitHub.",
            info.version
        );
        self.update_info = Some(info);
        self.banner_visible = true;
        self.update_busy = false;
        self.update_done = false;
        unsafe {
            let w = wide(&text);
            SetWindowTextW(self.hwnd_upd_lbl, w.as_ptr());
            EnableWindow(self.hwnd_btn_upd_install, if can_self_update { 1 } else { 0 });
        }
        self.layout_toolbar();
        self.show_tray_balloon("VK Music · Доступно обновление", &balloon);
    }

    fn start_self_update(&mut self) {
        if self.update_busy || self.update_done {
            return;
        }
        let Some(info) = self.update_info.clone() else {
            return;
        };
        self.update_busy = true;
        unsafe {
            let w = wide(&format!(
                "  Скачиваю VK Music {} и проверяю SHA-256...",
                info.version
            ));
            SetWindowTextW(self.hwnd_upd_lbl, w.as_ptr());
            EnableWindow(self.hwnd_btn_upd_install, 0);
        }
        let cmds = self.cmds.clone();
        let hwnd_slot = self.hwnd_slot.clone();
        let _ = std::thread::Builder::new()
            .name("vk_radio updater".into())
            .spawn(move || {
                let cmd = match crate::updater::download_and_stage_update(&info) {
                    Ok(ver) => PlayerCmd::UpdateStatus {
                        text: format!("  Обновлено до {ver}! Перезапустите GTA VI, чтобы применить."),
                        done: true,
                        busy: false,
                    },
                    Err(e) => {
                        log(&format!("updater: self-update failed: {e}"));
                        PlayerCmd::UpdateStatus {
                            text: format!("  Ошибка обновления ({e}) — нажмите «GitHub» для ручной загрузки."),
                            done: false,
                            busy: false,
                        }
                    }
                };
                if let Ok(mut q) = cmds.lock() {
                    q.push_back(cmd);
                }
                let h = hwnd_slot.load(Ordering::Acquire);
                if h != 0 {
                    unsafe {
                        PostMessageW(h as HWND, WM_APP_CMD, 0, 0);
                    }
                }
            });
    }

    fn on_update_status(&mut self, text: String, done: bool, busy: bool) {
        self.update_busy = busy;
        self.update_done = done;
        self.banner_visible = true;
        unsafe {
            let w = wide(&text);
            SetWindowTextW(self.hwnd_upd_lbl, w.as_ptr());
            let can_retry = !busy
                && !done
                && self
                    .update_info
                    .as_ref()
                    .and_then(|u| u.asi_url.as_ref())
                    .is_some();
            EnableWindow(self.hwnd_btn_upd_install, if can_retry { 1 } else { 0 });
        }
        self.layout_toolbar();
        if done {
            let title = wide("VK Music · Обновление установлено");
            let msg = wide(
                "Новая версия vk_radio.asi скачана, проверена по SHA-256 и установлена.\n\n\
                 Ваши настройки (vk_radio.toml) и вход в VK сохранены.\n\
                 Перезапустите GTA VI, чтобы новая версия вступила в силу.",
            );
            unsafe {
                MessageBoxW(self.hwnd, msg.as_ptr(), title.as_ptr(), MB_OK | MB_ICONINFORMATION);
            }
        }
    }

    fn open_update_github(&self) {
        let url = self
            .update_info
            .as_ref()
            .map(|u| u.html_url.as_str())
            .unwrap_or(crate::updater::RELEASES_PAGE);
        open_in_shell(url);
    }

    fn dismiss_banner(&mut self) {
        self.banner_visible = false;
        self.layout_toolbar();
    }

    fn open_extensions_folder(&self) {
        let _ = std::fs::create_dir_all(&self.extensions);
        let has_any = std::fs::read_dir(&self.extensions)
            .ok()
            .into_iter()
            .flatten()
            .flatten()
            .any(|e| e.path().join("manifest.json").is_file());
        open_in_shell(&self.extensions.to_string_lossy());
        if !has_any {
            let title = wide("VK Music · Расширения браузера");
            let msg = wide(
                "Положите распакованную папку любого расширения Chrome/Edge (с файлом manifest.json) \
                 в открывшуюся папку и перезапустите игру — оно автоматически подключится к встроенному VK плееру.\n\n\
                 Встроенная «Антиреклама» уже работает без сторонних расширений.",
            );
            unsafe {
                MessageBoxW(self.hwnd, msg.as_ptr(), title.as_ptr(), MB_OK | MB_ICONINFORMATION);
            }
        }
    }

    fn show_tray_balloon(&self, title: &str, body: &str) {
        if !self.tray_added {
            return;
        }
        unsafe {
            let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
            nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
            nid.hWnd = self.hwnd;
            nid.uID = TRAY_UID;
            nid.uFlags = NIF_INFO;
            nid.dwInfoFlags = NIIF_INFO;
            copy_wide_fixed(&mut nid.szInfoTitle, title);
            copy_wide_fixed(&mut nid.szInfo, body);
            Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }

    fn show_tray_menu(&self) {
        unsafe {
            let menu = CreatePopupMenu();
            if menu.is_null() {
                return;
            }
            let add = |id: usize, text: &str, flags: u32| {
                let w = wide(text);
                AppendMenuW(menu, flags, id, w.as_ptr());
            };
            add(IDM_OPEN, "Открыть VK Музыку", MF_STRING);
            SetMenuDefaultItem(menu, IDM_OPEN as u32, 0);
            if let Some(info) = self.update_info.as_ref() {
                add(
                    IDM_UPDATE,
                    &format!("Доступно обновление {} (GitHub)", info.version),
                    MF_STRING,
                );
            }
            AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
            add(IDM_MIX, "Запустить VK Микс («Моя волна»)", MF_STRING);
            add(IDM_NEXT, "Следующий трек", MF_STRING);
            add(IDM_PREV, "Предыдущий трек", MF_STRING);
            AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
            add(
                IDM_ADBLOCK,
                "Антиреклама",
                MF_STRING | if self.adblock { MF_CHECKED } else { MF_UNCHECKED },
            );
            CheckMenuItem(
                menu,
                IDM_ADBLOCK as u32,
                MF_BYCOMMAND | if self.adblock { MF_CHECKED } else { MF_UNCHECKED },
            );
            add(
                IDM_SHOW_START,
                "Открывать окно при запуске игры",
                MF_STRING | if self.show_on_start { MF_CHECKED } else { MF_UNCHECKED },
            );
            CheckMenuItem(
                menu,
                IDM_SHOW_START as u32,
                MF_BYCOMMAND | if self.show_on_start { MF_CHECKED } else { MF_UNCHECKED },
            );
            add(IDM_EXTENSIONS, "Папка расширений…", MF_STRING);
            add(IDM_RELOAD, "Обновить страницу", MF_STRING);
            add(IDM_RESET_MIXER, "Сбросить громкость микшера (100%)", MF_STRING);

            let mut pt = POINT { x: 0, y: 0 };
            GetCursorPos(&mut pt);
            SetForegroundWindow(self.hwnd);
            TrackPopupMenu(
                menu,
                TPM_RIGHTBUTTON | TPM_LEFTALIGN | TPM_BOTTOMALIGN,
                pt.x,
                pt.y,
                0,
                self.hwnd,
                std::ptr::null(),
            );
            PostMessageW(self.hwnd, 0, 0, 0); // WM_NULL: ensures tray menu dismisses cleanly on outside click
            DestroyMenu(menu);
        }
    }

    fn drain_commands(&mut self) {
        let items: Vec<PlayerCmd> = match self.cmds.lock() {
            Ok(mut q) => q.drain(..).collect(),
            Err(_) => return,
        };
        for cmd in items {
            match cmd {
                PlayerCmd::Mode(m) => {
                    self.mode = m;
                    if self.bridge_loaded {
                        self.post_js(m);
                    }
                }
                PlayerCmd::Next => {
                    if self.bridge_loaded {
                        self.post_js("next");
                    }
                }
                PlayerCmd::Prev => {
                    if self.bridge_loaded {
                        self.post_js("prev");
                    }
                }
                PlayerCmd::SyncVolumeDb(db) => {
                    self.update_volume_ui(db);
                }
                PlayerCmd::ToggleWindow => {
                    self.toggle_window();
                }
                PlayerCmd::UpdateAvailable(info) => {
                    self.on_update_available(info);
                }
                PlayerCmd::UpdateStatus { text, done, busy } => {
                    self.on_update_status(text, done, busy);
                }
            }
        }
    }

    fn handle_web_message(&mut self, json: &str) {
        let Ok(obj) = serde_json::from_str::<serde_json::Value>(json) else {
            return;
        };
        let field = |k: &str| obj.get(k).and_then(|v| v.as_str()).unwrap_or("");
        match field("kind") {
            "boot" => {
                self.bridge_loaded = true;
                self.post_js("radio");
                if self.album_art {
                    self.post_js("art");
                }
                self.post_js(if self.auto_mix { "auto_mix_on" } else { "auto_mix_off" });
                self.post_js(if self.adblock { "adblock_on" } else { "adblock_off" });
                self.post_js(self.mode);
            }
            "ready" => {
                let _ = self.events.send(PlayerEvent::Ready);
            }
            "logged_in" => {
                let url = field("url");
                if adblock::is_vk_music_url(url) {
                    let _ = std::fs::write(self.profile.join("last_url.txt"), url);
                }
                if !self.configured {
                    self.configured = true;
                    let _ = std::fs::write(self.profile.join("configured"), "1");
                    let title = wide("VK Music · GTA VI");
                    unsafe { SetWindowTextW(self.hwnd, title.as_ptr()) };
                    log("player: VK account signed in; session saved to profile");
                }
            }
            "auth_needed" => {
                let title = wide("VK Music · Требуется вход в VK");
                unsafe { SetWindowTextW(self.hwnd, title.as_ptr()) };
                let _ = self.events.send(PlayerEvent::AuthNeeded);
                self.show_tray_balloon(
                    "VK Music · Требуется вход",
                    "Нажмите на значок VK Music в трее, чтобы войти в аккаунт VK.",
                );
                if !self.configured {
                    self.show_window();
                }
            }
            "state" => {
                let playing = obj.get("playing").and_then(|v| v.as_bool()).unwrap_or(false);
                let _ = self.events.send(PlayerEvent::State { playing });
            }
            "track" => {
                let _ = self.events.send(PlayerEvent::Track {
                    id: field("id").to_string(),
                    title: field("title").to_string(),
                    artist: field("artist").to_string(),
                    album: field("album").to_string(),
                    source: field("source").to_string(),
                });
            }
            "cover_url" => {
                let id = field("id").to_string();
                let url = field("url").to_string();
                if !id.is_empty() && !url.is_empty() {
                    let _ = self.events.send(PlayerEvent::CoverUrl { id, url });
                }
            }
            "error" => {
                let _ = self.events.send(PlayerEvent::Error(field("message").to_string()));
            }
            _ => {}
        }
    }

    fn cleanup(&mut self) {
        self.exiting = true;
        if let Some(ctrl) = self.controller.take() {
            unsafe {
                let _ = ctrl.SetIsVisible(false);
                let _ = ctrl.Close();
            }
        }
        self.webview = None;
        self.env = None;
        if !self.webview_job.is_null() {
            unsafe {
                CloseHandle(self.webview_job);
            }
            self.webview_job = std::ptr::null_mut();
        }
        if self.tray_added {
            unsafe {
                let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
                nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
                nid.hWnd = self.hwnd;
                nid.uID = TRAY_UID;
                Shell_NotifyIconW(NIM_DELETE, &nid);
            }
            self.tray_added = false;
        }
        unsafe {
            if !self.font.is_null() {
                DeleteObject(self.font as _);
                self.font = std::ptr::null_mut();
            }
            if !self.bg_brush.is_null() {
                DeleteObject(self.bg_brush as _);
                self.bg_brush = std::ptr::null_mut();
            }
            if !self.banner_brush.is_null() {
                DeleteObject(self.banner_brush as _);
                self.banner_brush = std::ptr::null_mut();
            }
            if !self.icon_big.is_null() {
                DestroyIcon(self.icon_big);
                self.icon_big = std::ptr::null_mut();
            }
            if !self.icon_small.is_null() {
                DestroyIcon(self.icon_small);
                self.icon_small = std::ptr::null_mut();
            }
        }
    }
}

fn copy_wide_fixed<const N: usize>(dst: &mut [u16; N], s: &str) {
    dst.fill(0);
    for (slot, ch) in dst.iter_mut().take(N.saturating_sub(1)).zip(s.encode_utf16()) {
        *slot = ch;
    }
}

fn init_webview2(state_rc: Rc<RefCell<UiState>>) {
    let (hwnd, profile_str) = {
        let st = state_rc.borrow();
        (st.hwnd, st.profile.to_string_lossy().to_string())
    };

    let options = CoreWebView2EnvironmentOptions::default();
    unsafe {
        options.set_additional_browser_arguments(BROWSER_ARGS.to_string());
        options.set_are_browser_extensions_enabled(true);
    }
    let options_iface: ICoreWebView2EnvironmentOptions = options.into();
    let user_data = HSTRING::from(profile_str);

    let st_env = state_rc.clone();
    let env_handler = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(
        move |hr, env_opt| {
            if let Err(e) = hr {
                log(&format!("player: WebView2 environment creation failed: {e}"));
                let _ = st_env.borrow().events.send(PlayerEvent::Error(format!(
                    "WebView2 startup failed ({e}). Ensure Microsoft Edge WebView2 Runtime is installed."
                )));
                return Ok(());
            }
            let Some(env) = env_opt else {
                log("player: WebView2 environment returned null");
                return Ok(());
            };
            st_env.borrow_mut().env = Some(env.clone());

            let st_ctrl = st_env.clone();
            let ctrl_handler = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(
                move |hr, ctrl_opt| {
                    if let Err(e) = hr {
                        log(&format!("player: WebView2 controller creation failed: {e}"));
                        return Ok(());
                    }
                    let Some(ctrl) = ctrl_opt else {
                        log("player: WebView2 controller returned null");
                        return Ok(());
                    };
                    if let Err(e) = configure_webview(&st_ctrl, ctrl) {
                        log(&format!("player: WebView2 configure failed: {e}"));
                    }
                    Ok(())
                },
            ));

            unsafe {
                let _ = env.CreateCoreWebView2Controller(
                    WinHwnd(hwnd as *mut core::ffi::c_void),
                    &ctrl_handler,
                );
            }
            Ok(())
        },
    ));

    let res = unsafe {
        CreateCoreWebView2EnvironmentWithOptions(
            PCWSTR::null(),
            PCWSTR(user_data.as_ptr()),
            &options_iface,
            &env_handler,
        )
    };
    if let Err(e) = res {
        log(&format!("player: CreateCoreWebView2EnvironmentWithOptions failed: {e}"));
        let _ = state_rc.borrow().events.send(PlayerEvent::Error(format!(
            "WebView2 Runtime not available: {e}"
        )));
    }
}

fn configure_webview(
    state_rc: &Rc<RefCell<UiState>>,
    ctrl: ICoreWebView2Controller,
) -> windows_core::Result<()> {
    let web: ICoreWebView2 = unsafe { ctrl.CoreWebView2()? };

    // Notify link.rs immediately of the isolated msedgewebview2.exe PID for WASAPI Process Loopback
    // and bind it to a KILL_ON_JOB_CLOSE job so crashes/Alt+F4 never leave a locked profile behind.
    let mut browser_pid: u32 = 0;
    unsafe {
        let _ = web.BrowserProcessId(&mut browser_pid);
    }
    if browser_pid != 0 {
        let job = attach_kill_on_close_job(browser_pid);
        if !job.is_null() {
            let old = std::mem::replace(&mut state_rc.borrow_mut().webview_job, job);
            if !old.is_null() {
                unsafe { CloseHandle(old) };
            }
        }
        let _ = state_rc.borrow().events.send(PlayerEvent::EnginePid(browser_pid));
    }

    // Security & UX settings
    unsafe {
        if let Ok(settings) = web.Settings() {
            let _ = settings.SetAreHostObjectsAllowed(false);
            let _ = settings.SetAreDevToolsEnabled(false);
            let _ = settings.SetIsStatusBarEnabled(false);
            let _ = settings.SetAreDefaultScriptDialogsEnabled(false);
        }
    }

    // Auto-load unpacked browser extensions from %LOCALAPPDATA%\VKRadio\Extensions\*
    load_profile_extensions(&web, &state_rc.borrow().extensions);

    // Network-level adblocker via WebResourceRequested
    unsafe {
        let star = HSTRING::from("*");
        let _ = web.AddWebResourceRequestedFilter(
            PCWSTR(star.as_ptr()),
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
        );
    }
    let st_req = state_rc.clone();
    let req_handler = WebResourceRequestedEventHandler::create(Box::new(move |_sender, args| {
        let Some(args) = args else { return Ok(()) };
        let adblock_on = st_req.borrow().adblock;
        if !adblock_on {
            return Ok(());
        }
        unsafe {
            let Ok(req) = args.Request() else { return Ok(()) };
            let mut uri_raw = PWSTR::null();
            if req.Uri(&mut uri_raw).is_err() {
                return Ok(());
            }
            let uri = take_pwstr(uri_raw);
            if !adblock::should_block(&uri) {
                return Ok(());
            }
            let env_opt = st_req.borrow().env.clone();
            if let Some(env) = env_opt {
                let body = b"{}";
                if let Some(stream) = SHCreateMemStream(Some(body)) {
                    let reason = HSTRING::from("OK");
                    let headers = HSTRING::from(
                        "Content-Type: application/json; charset=utf-8\r\nAccess-Control-Allow-Origin: *",
                    );
                    if let Ok(resp) = env.CreateWebResourceResponse(
                        &stream,
                        200,
                        PCWSTR(reason.as_ptr()),
                        PCWSTR(headers.as_ptr()),
                    ) {
                        let _ = args.SetResponse(&resp);
                    }
                }
            }
        }
        Ok(())
    }));
    let mut tok = 0i64;
    unsafe {
        let _ = web.add_WebResourceRequested(&req_handler, &mut tok);
    }

    // Navigation guard: keep VK/VK ID inside WebView2, open external URLs in default browser
    let st_nav = state_rc.clone();
    let nav_handler = NavigationStartingEventHandler::create(Box::new(move |_sender, args| {
        let Some(args) = args else { return Ok(()) };
        unsafe {
            let mut uri_raw = PWSTR::null();
            if args.Uri(&mut uri_raw).is_err() {
                return Ok(());
            }
            let uri = take_pwstr(uri_raw);
            if adblock::is_vk_navigation_host(&uri) {
                if adblock::is_vk_music_url(&uri) {
                    let prof = st_nav.borrow().profile.clone();
                    let _ = std::fs::write(prof.join("last_url.txt"), &uri);
                }
            } else {
                let _ = args.SetCancel(true);
                if uri.starts_with("https://") || uri.starts_with("http://") {
                    open_in_shell(&uri);
                }
            }
        }
        Ok(())
    }));
    unsafe {
        let _ = web.add_NavigationStarting(&nav_handler, &mut tok);
    }

    // NewWindowRequested: navigate in-place for VK auth popups, default browser for external links
    let web_for_nw = web.clone();
    let nw_handler = NewWindowRequestedEventHandler::create(Box::new(move |_sender, args| {
        let Some(args) = args else { return Ok(()) };
        unsafe {
            let mut uri_raw = PWSTR::null();
            if args.Uri(&mut uri_raw).is_ok() {
                let uri = take_pwstr(uri_raw);
                let _ = args.SetHandled(true);
                if adblock::is_vk_navigation_host(&uri) {
                    let w = HSTRING::from(uri);
                    let _ = web_for_nw.Navigate(PCWSTR(w.as_ptr()));
                } else if uri.starts_with("https://") || uri.starts_with("http://") {
                    open_in_shell(&uri);
                }
            }
        }
        Ok(())
    }));
    unsafe {
        let _ = web.add_NewWindowRequested(&nw_handler, &mut tok);
    }

    // ProcessFailed diagnostics
    let st_pf = state_rc.clone();
    let pf_handler = ProcessFailedEventHandler::create(Box::new(move |_sender, args| {
        if let Some(args) = args {
            let mut kind = Default::default();
            unsafe {
                let _ = args.ProcessFailedKind(&mut kind);
            }
            let _ = st_pf
                .borrow()
                .events
                .send(PlayerEvent::Error(format!("WebView2 process failed: {kind:?}")));
        }
        Ok(())
    }));
    unsafe {
        let _ = web.add_ProcessFailed(&pf_handler, &mut tok);
    }

    // WebMessageReceived -> bridge events
    let st_msg = state_rc.clone();
    let msg_handler = WebMessageReceivedEventHandler::create(Box::new(move |_sender, args| {
        let Some(args) = args else { return Ok(()) };
        unsafe {
            let mut json_raw = PWSTR::null();
            if args.WebMessageAsJson(&mut json_raw).is_ok() {
                let json = take_pwstr(json_raw);
                if json.len() <= 65536 {
                    st_msg.borrow_mut().handle_web_message(&json);
                }
            }
        }
        Ok(())
    }));
    unsafe {
        let _ = web.add_WebMessageReceived(&msg_handler, &mut tok);
    }

    // Inject vk_bridge.js on every document created, then navigate to VK Music
    let start_url = read_start_url(&state_rc.borrow().profile);
    let web_nav = web.clone();
    let script_handler = AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(
        move |hr, _id| {
            if let Err(e) = hr {
                log(&format!("player: AddScriptToExecuteOnDocumentCreated failed: {e}"));
            }
            let w = HSTRING::from(start_url.as_str());
            unsafe {
                let _ = web_nav.Navigate(PCWSTR(w.as_ptr()));
            }
            Ok(())
        },
    ));

    {
        let mut st = state_rc.borrow_mut();
        st.controller = Some(ctrl);
        st.webview = Some(web.clone());
        st.sync_webview_bounds_and_visibility();
    }

    let js_w = HSTRING::from(VK_BRIDGE_JS);
    unsafe {
        web.AddScriptToExecuteOnDocumentCreated(PCWSTR(js_w.as_ptr()), &script_handler)?;
    }
    Ok(())
}

fn load_profile_extensions(web: &ICoreWebView2, ext_dir: &Path) {
    let Ok(entries) = std::fs::read_dir(ext_dir) else {
        return;
    };
    let Ok(web13) = web.cast::<ICoreWebView2_13>() else {
        return;
    };
    let Ok(profile) = (unsafe { web13.Profile() }) else {
        return;
    };
    let Ok(profile7) = profile.cast::<ICoreWebView2Profile7>() else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() && path.join("manifest.json").is_file() {
            let folder_name = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            let path_w = HSTRING::from(path.to_string_lossy().as_ref());
            let handler = ProfileAddBrowserExtensionCompletedHandler::create(Box::new(
                move |hr, _ext| {
                    match hr {
                        Ok(()) => log(&format!("player: loaded browser extension '{folder_name}'")),
                        Err(e) => log(&format!(
                            "player: failed to load browser extension '{folder_name}': {e}"
                        )),
                    }
                    Ok(())
                },
            ));
            unsafe {
                let _ = profile7.AddBrowserExtension(PCWSTR(path_w.as_ptr()), &handler);
            }
        }
    }
}

fn run_sta_thread(
    cfg: PlayerConfig,
    events: mpsc::Sender<PlayerEvent>,
    hwnd_slot: Arc<AtomicIsize>,
    cmds: Arc<Mutex<VecDeque<PlayerCmd>>>,
    ready_tx: mpsc::Sender<Result<(), String>>,
) {
    unsafe {
        if let Err(e) = CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok() {
            let _ = ready_tx.send(Err(format!("STA CoInitializeEx failed: {e}")));
            return;
        }
    }
    struct StaGuard;
    impl Drop for StaGuard {
        fn drop(&mut self) {
            unsafe { CoUninitialize() };
        }
    }
    let _sta = StaGuard;

    let profile = profile_dir();
    let extensions = extensions_dir();
    let _ = std::fs::create_dir_all(&profile);
    let _ = std::fs::create_dir_all(&extensions);
    let configured = profile.join("configured").is_file();
    let adblock_on = read_adblock_pref(&profile);
    let show_on_start = read_show_on_start_pref(&profile);

    unsafe {
        let icc = INITCOMMONCONTROLSEX {
            dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_BAR_CLASSES,
        };
        InitCommonControlsEx(&icc);
    }

    let hinst = crate::our_hinstance();
    let icon_big = load_icon_from_ico(VK_ICO_BYTES, 32);
    let icon_small = load_icon_from_ico(VK_ICO_BYTES, 16);
    let bg_brush = unsafe { CreateSolidBrush(0x001E_1C1A) }; // BGR dark slate #1A1C1E
    let banner_brush = unsafe { CreateSolidBrush(0x0052_3014) }; // BGR VK blue-slate #143052

    let class_name = wide("VKRadioEmbeddedHostWnd");
    let wc = WNDCLASSW {
        style: 0,
        lpfnWndProc: Some(wnd_proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hinst,
        hIcon: icon_big,
        hCursor: std::ptr::null_mut(),
        hbrBackground: bg_brush,
        lpszMenuName: std::ptr::null(),
        lpszClassName: class_name.as_ptr(),
    };
    unsafe {
        RegisterClassW(&wc);
    }

    let title = wide(if configured {
        "VK Music · GTA VI"
    } else {
        "VK Music · Вход и настройка"
    });
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            1100,
            760,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinst,
            std::ptr::null(),
        )
    };
    if hwnd.is_null() {
        let _ = ready_tx.send(Err("CreateWindowExW failed".into()));
        return;
    }

    unsafe {
        if !icon_big.is_null() {
            SendMessageW(hwnd, WM_SETICON, ICON_BIG as WPARAM, icon_big as LPARAM);
        }
        if !icon_small.is_null() {
            SendMessageW(hwnd, WM_SETICON, ICON_SMALL as WPARAM, icon_small as LPARAM);
        }
    }

    let font = unsafe {
        let face = wide("Segoe UI");
        let f = CreateFontW(
            -14, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, face.as_ptr(),
        );
        if f.is_null() {
            GetStockObject(DEFAULT_GUI_FONT) as HFONT
        } else {
            f
        }
    };

    let make_ctrl = |cls: &str, text: &str, style: u32, id: usize| -> HWND {
        let c = wide(cls);
        let t = wide(text);
        unsafe {
            let h = CreateWindowExW(
                0,
                c.as_ptr(),
                t.as_ptr(),
                WS_CHILD | WS_VISIBLE | style,
                0,
                0,
                10,
                10,
                hwnd,
                id as _,
                hinst,
                std::ptr::null(),
            );
            SendMessageW(h, WM_SETFONT, font as WPARAM, 1);
            h
        }
    };

    let hwnd_lbl_vol = make_ctrl("STATIC", "Громкость:", 0, 0);
    let hwnd_slider = make_ctrl("msctls_trackbar32", "", WS_TABSTOP, ID_SLIDER_VOL);
    let hwnd_vol_val = make_ctrl("STATIC", &format_db_label(cfg.initial_volume_db), 0, ID_LBL_VOL_VAL);
    let hwnd_adblock = make_ctrl(
        "BUTTON",
        "Антиреклама",
        WS_TABSTOP | BS_AUTOCHECKBOX as u32,
        ID_CHK_ADBLOCK,
    );
    let hwnd_show_start = make_ctrl(
        "BUTTON",
        "Окно при старте",
        WS_TABSTOP | BS_AUTOCHECKBOX as u32,
        ID_CHK_SHOW_START,
    );
    let hwnd_btn_mix = make_ctrl("BUTTON", "Моя волна", WS_TABSTOP | BS_PUSHBUTTON as u32, ID_BTN_MIX);
    let hwnd_btn_music = make_ctrl("BUTTON", "VK Музыка", WS_TABSTOP | BS_PUSHBUTTON as u32, ID_BTN_MUSIC);
    let hwnd_btn_ext = make_ctrl("BUTTON", "Расширения", WS_TABSTOP | BS_PUSHBUTTON as u32, ID_BTN_EXT);
    let hwnd_btn_reset = make_ctrl("BUTTON", "Звук 100%", WS_TABSTOP | BS_PUSHBUTTON as u32, ID_BTN_RESET_MIXER);

    let make_hidden_ctrl = |cls: &str, text: &str, style: u32, id: usize| -> HWND {
        let c = wide(cls);
        let t = wide(text);
        unsafe {
            let h = CreateWindowExW(
                0,
                c.as_ptr(),
                t.as_ptr(),
                WS_CHILD | style,
                0,
                0,
                10,
                10,
                hwnd,
                id as _,
                hinst,
                std::ptr::null(),
            );
            SendMessageW(h, WM_SETFONT, font as WPARAM, 1);
            h
        }
    };
    let hwnd_upd_lbl = make_hidden_ctrl("STATIC", "", 0, ID_UPD_LABEL);
    let hwnd_btn_upd_install = make_hidden_ctrl(
        "BUTTON",
        "Обновить сейчас",
        WS_TABSTOP | BS_PUSHBUTTON as u32,
        ID_BTN_UPD_INSTALL,
    );
    let hwnd_btn_upd_github = make_hidden_ctrl(
        "BUTTON",
        "GitHub",
        WS_TABSTOP | BS_PUSHBUTTON as u32,
        ID_BTN_UPD_GITHUB,
    );
    let hwnd_btn_upd_close = make_hidden_ctrl(
        "BUTTON",
        "×",
        WS_TABSTOP | BS_PUSHBUTTON as u32,
        ID_BTN_UPD_CLOSE,
    );

    unsafe {
        SendMessageW(hwnd_slider, TBM_SETRANGE, 1, ((SLIDER_STEPS as u32) << 16) as LPARAM);
        SendMessageW(hwnd_slider, TBM_SETTICFREQ, 8, 0);
        SendMessageW(
            hwnd_slider,
            TBM_SETPOS,
            1,
            db_to_slider(cfg.initial_volume_db) as LPARAM,
        );
        SendMessageW(
            hwnd_adblock,
            BM_SETCHECK,
            if adblock_on { 1 } else { 0 },
            0,
        );
        SendMessageW(
            hwnd_show_start,
            BM_SETCHECK,
            if show_on_start { 1 } else { 0 },
            0,
        );
    }

    // Add System Tray Icon
    let tray_added = unsafe {
        let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = TRAY_UID;
        nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
        nid.uCallbackMessage = WM_APP_TRAY;
        nid.hIcon = if !icon_small.is_null() { icon_small } else { icon_big };
        copy_wide_fixed(&mut nid.szTip, "VK Music · GTA VI (нажмите, чтобы открыть)");
        Shell_NotifyIconW(NIM_ADD, &nid) != 0
    };

    let state_rc = Rc::new(RefCell::new(UiState {
        hwnd,
        hwnd_slider,
        hwnd_vol_val,
        hwnd_adblock,
        hwnd_show_start,
        hwnd_btn_mix,
        hwnd_btn_music,
        hwnd_btn_ext,
        hwnd_btn_reset,
        hwnd_lbl_vol,
        hwnd_upd_lbl,
        hwnd_btn_upd_install,
        hwnd_btn_upd_github,
        hwnd_btn_upd_close,
        font,
        bg_brush,
        banner_brush,
        icon_big,
        icon_small,
        tray_added,
        webview_job: std::ptr::null_mut(),
        profile,
        extensions,
        events,
        cmds: cmds.clone(),
        hwnd_slot: hwnd_slot.clone(),
        env: None,
        controller: None,
        webview: None,
        bridge_loaded: false,
        configured,
        adblock: adblock_on,
        show_on_start,
        album_art: cfg.album_art,
        auto_mix: cfg.auto_mix,
        volume_db: cfg.initial_volume_db,
        mode: "off",
        syncing_slider: false,
        exiting: false,
        update_info: None,
        banner_visible: false,
        update_busy: false,
        update_done: false,
    }));

    // Store raw Rc pointer in GWLP_USERDATA (reclaimed after the message loop exits)
    let state_ptr = Rc::into_raw(state_rc.clone()) as isize;
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr);
    }

    state_rc.borrow().layout_toolbar();

    // Open the VK Music window on startup by default (or until the user unchecks "Окно при старте").
    if !configured || show_on_start {
        state_rc.borrow_mut().show_window();
    } else {
        state_rc.borrow().show_tray_balloon(
            "VK Music · Запущен в трее",
            "Нажмите на значок VK Music в трее, чтобы открыть окно плеера.",
        );
    }

    hwnd_slot.store(hwnd as isize, Ordering::Release);
    let _ = ready_tx.send(Ok(()));

    init_webview2(state_rc.clone());

    if cfg.check_updates {
        let cmds_upd = cmds;
        let hwnd_upd = hwnd_slot.clone();
        let _ = std::thread::Builder::new()
            .name("vk_radio update-check".into())
            .spawn(move || {
                std::thread::sleep(Duration::from_secs(3));
                if hwnd_upd.load(Ordering::Acquire) == 0 {
                    return;
                }
                match crate::updater::check_latest() {
                    Ok(Some(info)) => {
                        log(&format!(
                            "updater: newer release {} available (current v{})",
                            info.version,
                            env!("CARGO_PKG_VERSION")
                        ));
                        if let Ok(mut q) = cmds_upd.lock() {
                            q.push_back(PlayerCmd::UpdateAvailable(info));
                        }
                        let h = hwnd_upd.load(Ordering::Acquire);
                        if h != 0 {
                            unsafe {
                                PostMessageW(h as HWND, WM_APP_CMD, 0, 0);
                            }
                        }
                    }
                    Ok(None) => {
                        log(&format!(
                            "updater: v{} is up to date",
                            env!("CARGO_PKG_VERSION")
                        ));
                    }
                    Err(e) => {
                        log(&format!("updater: check skipped ({e})"));
                    }
                }
            });
    }

    unsafe {
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        let _ = Rc::from_raw(state_ptr as *const RefCell<UiState>);
    }

    hwnd_slot.store(0, Ordering::Release);
    state_rc.borrow_mut().cleanup();
}

unsafe fn with_state<R>(hwnd: HWND, f: impl FnOnce(&mut UiState) -> R) -> Option<R> {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<UiState>;
    if ptr.is_null() {
        return None;
    }
    let cell = &*ptr;
    cell.try_borrow_mut().ok().map(|mut st| f(&mut st))
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_SIZE => {
            with_state(hwnd, |st| st.layout_toolbar());
            0
        }
        WM_GETMINMAXINFO => {
            let mmi = &mut *(lparam as *mut MINMAXINFO);
            mmi.ptMinTrackSize.x = 930;
            mmi.ptMinTrackSize.y = 480;
            0
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
            let hdc = wparam as HDC;
            let ctrl = lparam as HWND;
            with_state(hwnd, |st| {
                if ctrl == st.hwnd_upd_lbl {
                    SetTextColor(hdc, 0x00FF_FFFF);
                    SetBkColor(hdc, 0x0052_3014);
                    st.banner_brush as LRESULT
                } else {
                    SetTextColor(hdc, 0x00F0_F0F0);
                    SetBkColor(hdc, 0x001E_1C1A);
                    st.bg_brush as LRESULT
                }
            })
            .unwrap_or(0)
        }
        WM_HSCROLL => {
            with_state(hwnd, |st| {
                if !st.syncing_slider && lparam as HWND == st.hwnd_slider {
                    let pos = SendMessageW(st.hwnd_slider, TBM_GETPOS, 0, 0) as i32;
                    let db = slider_to_db(pos);
                    if (db - st.volume_db).abs() > 0.05 {
                        st.volume_db = db;
                        let lbl = wide(&format_db_label(db));
                        SetWindowTextW(st.hwnd_vol_val, lbl.as_ptr());
                        let _ = st.events.send(PlayerEvent::SliderVolumeDb(db));
                    }
                }
            });
            0
        }
        WM_COMMAND => {
            let id = (wparam & 0xFFFF) as usize;
            with_state(hwnd, |st| match id {
                ID_CHK_ADBLOCK => {
                    let checked = SendMessageW(st.hwnd_adblock, BM_GETCHECK, 0, 0) != 0;
                    st.set_adblock(checked);
                }
                ID_CHK_SHOW_START => {
                    let checked = SendMessageW(st.hwnd_show_start, BM_GETCHECK, 0, 0) != 0;
                    st.set_show_on_start(checked);
                }
                ID_BTN_MIX | IDM_MIX => {
                    if st.bridge_loaded {
                        st.post_js("start_mix");
                    }
                }
                ID_BTN_MUSIC => {
                    if let Some(web) = st.webview.as_ref() {
                        let w = HSTRING::from("https://vk.com/music");
                        let _ = web.Navigate(PCWSTR(w.as_ptr()));
                    }
                }
                ID_BTN_EXT | IDM_EXTENSIONS => {
                    st.open_extensions_folder();
                }
                ID_BTN_RESET_MIXER | IDM_RESET_MIXER => {
                    let _ = st.events.send(PlayerEvent::ResetMixer100);
                    if st.bridge_loaded {
                        st.post_js("volume_max");
                    }
                }
                ID_BTN_UPD_INSTALL => {
                    st.start_self_update();
                }
                ID_BTN_UPD_GITHUB | IDM_UPDATE => {
                    st.open_update_github();
                }
                ID_BTN_UPD_CLOSE => {
                    st.dismiss_banner();
                }
                IDM_OPEN => {
                    st.show_window();
                }
                IDM_NEXT => {
                    if st.bridge_loaded {
                        st.post_js("force_next");
                    }
                }
                IDM_PREV => {
                    if st.bridge_loaded {
                        st.post_js("force_prev");
                    }
                }
                IDM_ADBLOCK => {
                    let next = !st.adblock;
                    st.set_adblock(next);
                }
                IDM_SHOW_START => {
                    let next = !st.show_on_start;
                    st.set_show_on_start(next);
                }
                IDM_RELOAD => {
                    if let Some(web) = st.webview.as_ref() {
                        let _ = web.Reload();
                    }
                }
                _ => {}
            });
            0
        }
        WM_APP_TRAY => {
            let ev = (lparam & 0xFFFF) as u32;
            match ev {
                WM_LBUTTONUP | WM_LBUTTONDBLCLK => {
                    with_state(hwnd, |st| st.show_window());
                }
                WM_RBUTTONUP => {
                    with_state(hwnd, |st| st.show_tray_menu());
                }
                _ => {}
            }
            0
        }
        WM_APP_CMD => {
            with_state(hwnd, |st| st.drain_commands());
            0
        }
        WM_APP_QUIT => {
            with_state(hwnd, |st| st.cleanup());
            DestroyWindow(hwnd);
            0
        }
        WM_CLOSE => {
            let exiting = with_state(hwnd, |st| {
                if !st.exiting {
                    st.hide_window();
                }
                st.exiting
            })
            .unwrap_or(true);
            if exiting {
                DestroyWindow(hwnd);
            }
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slider_db_roundtrip() {
        for db in [-20.0, -5.5, 0.0, 4.0, 12.5, 18.0] {
            let s = db_to_slider(db);
            assert!((slider_to_db(s) - db).abs() < 1e-4, "{db} -> {s}");
        }
    }

    #[test]
    fn embedded_assets_are_non_empty() {
        assert!(VK_BRIDGE_JS.len() > 20_000);
        assert!(VK_ICO_BYTES.len() > 10_000);
        assert_eq!(&VK_ICO_BYTES[0..4], &[0, 0, 1, 0]);
    }

    #[test]
    fn show_on_start_pref_defaults_true_and_roundtrips() {
        let dir = std::env::temp_dir().join(format!("vk_radio_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert!(read_show_on_start_pref(&dir));
        save_show_on_start_pref(&dir, false);
        assert!(!read_show_on_start_pref(&dir));
        save_show_on_start_pref(&dir, true);
        assert!(read_show_on_start_pref(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
