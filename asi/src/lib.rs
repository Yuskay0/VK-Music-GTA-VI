//! VK Radio for GTA VI (build 1.0.2.1 · VODKA / Larp / VISE).
//! Single-DLL pure Rust ASI plugin with embedded Win32 tray + Microsoft Edge WebView2 host.
//! Built upon MIT-licensed c4k3ss/GTA-VI-Spotify-Radio and imkyku/gta-vi-soundcloud-radio.
#![allow(clippy::missing_safety_doc)]

use std::fmt::Write as _;
use std::io::Write as _;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use windows_sys::Win32::Foundation::{
    CloseHandle, FreeLibrary, GetLastError, BOOL, ERROR_ALREADY_EXISTS, HANDLE, HINSTANCE, HMODULE,
    TRUE,
};
use windows_sys::Win32::System::LibraryLoader::{
    GetModuleFileNameW, GetModuleHandleExW, GetModuleHandleW,
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
};
use windows_sys::Win32::System::ProcessStatus::{
    EnumProcessModules, GetModuleFileNameExW, GetModuleInformation, MODULEINFO,
};
use windows_sys::Win32::System::SystemServices::{DLL_PROCESS_ATTACH, DLL_PROCESS_DETACH};
use windows_sys::Win32::System::Threading::{CreateMutexW, CreateThread, GetCurrentProcess};

mod adblock;
pub mod art;
pub mod beat;
pub mod dance;
mod game;
mod hidpad;
mod hook;
pub mod icon;
pub mod inject;
pub mod link;
pub mod loud;
pub mod pad;
pub mod player;
pub mod probe;
mod setup;
pub mod silence;
pub mod songs;
pub mod updater;

const GAME_TIMESTAMP: u32 = 0x6af7_83d4;
static BUILD_OK: AtomicBool = AtomicBool::new(false);
pub fn build_ok() -> bool {
    BUILD_OK.load(Ordering::SeqCst)
}

pub(crate) static RUNNING: AtomicBool = AtomicBool::new(false);
pub(crate) static QUIT: AtomicBool = AtomicBool::new(false);

fn nap(secs: u64) -> bool {
    for _ in 0..secs * 10 {
        if QUIT.load(Ordering::SeqCst) {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    !QUIT.load(Ordering::SeqCst)
}

static IMAGE: AtomicUsize = AtomicUsize::new(0);
static mut OUR_MODULE: HMODULE = std::ptr::null_mut();
static ACTIVE: AtomicBool = AtomicBool::new(false);
static mut INSTANCE: HANDLE = std::ptr::null_mut();

pub fn our_hinstance() -> HINSTANCE {
    unsafe { OUR_MODULE as HINSTANCE }
}

pub fn log(msg: &str) {
    let path = our_dir().join("vk_radio.log");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let _ = writeln!(f, "{:>6} {}", t % 100000, msg);
    }
}

pub fn our_dir() -> std::path::PathBuf {
    let p = our_path();
    p.parent()
        .map(|d| d.to_path_buf())
        .unwrap_or_else(|| std::path::PathBuf::from("."))
}

pub fn our_path() -> std::path::PathBuf {
    let mut buf = [0u16; 1024];
    let n = unsafe { GetModuleFileNameW(OUR_MODULE, buf.as_mut_ptr(), buf.len() as u32) } as usize;
    std::path::PathBuf::from(String::from_utf16_lossy(&buf[..n]))
}

fn host_is_rundll32() -> bool {
    let mut buf = [0u16; 1024];
    let n =
        unsafe { GetModuleFileNameW(std::ptr::null_mut(), buf.as_mut_ptr(), buf.len() as u32) }
            as usize;
    String::from_utf16_lossy(&buf[..n])
        .to_ascii_lowercase()
        .ends_with("\\rundll32.exe")
}

unsafe fn signature(base: usize, size: usize) -> (usize, usize) {
    let mut sites: Vec<(usize, Vec<u8>)> = vec![
        (silence::FN_CREATE_STREAM, silence::PROLOGUE.to_vec()),
        (songs::FN_TEXT_RESOLVE, songs::PRO_RESOLVE.to_vec()),
        (songs::FN_TITLE_KEY, songs::PRO_KEY.to_vec()),
        (songs::FN_ARTIST_KEY, songs::PRO_KEY.to_vec()),
    ];
    for s in dance::SITES {
        sites.push((s, hook::rel32_call(base + s, base + dance::FN_STREAM_FOR).to_vec()));
    }
    for s in dance::DIRECT {
        sites.push((s, hook::rel32_call(base + s, base + dance::FN_STATION_STREAM).to_vec()));
    }
    let hits = sites
        .iter()
        .filter(|(rva, want)| {
            rva + want.len() <= size
                && probe::readable(base + rva, want.len())
                && std::slice::from_raw_parts((base + rva) as *const u8, want.len())
                    == want.as_slice()
        })
        .count();
    (hits, sites.len())
}

fn is_game((hits, sites): (usize, usize)) -> bool {
    hits * 4 >= sites * 3
}

enum Scan {
    Game {
        base: usize,
        size: usize,
        name: String,
        sig: (usize, usize),
    },
    Other {
        name: String,
        sig: (usize, usize),
    },
    Nothing,
}

unsafe fn scan_modules() -> Scan {
    let proc = GetCurrentProcess();
    let mut mods = [std::ptr::null_mut::<core::ffi::c_void>(); 1024];
    let mut needed = 0u32;
    if EnumProcessModules(
        proc,
        mods.as_mut_ptr() as *mut HMODULE,
        (mods.len() * 8) as u32,
        &mut needed,
    ) == 0
    {
        return Scan::Nothing;
    }
    let n = (needed as usize / 8).min(mods.len());
    let mut other = Scan::Nothing;
    for &m in &mods[..n] {
        let mut held: HMODULE = std::ptr::null_mut();
        if GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
            m as *const u16,
            &mut held,
        ) == 0
            || held != m as HMODULE
        {
            if !held.is_null() {
                FreeLibrary(held);
            }
            continue;
        }
        let r = look_at(proc, held);
        FreeLibrary(held);
        match r {
            Some(Scan::Game {
                base,
                size,
                name,
                sig,
            }) => {
                return Scan::Game {
                    base,
                    size,
                    name,
                    sig,
                };
            }
            Some(o) => other = o,
            None => {}
        }
    }
    other
}

unsafe fn look_at(proc: HANDLE, m: HMODULE) -> Option<Scan> {
    let mut info = MODULEINFO {
        lpBaseOfDll: std::ptr::null_mut(),
        SizeOfImage: 0,
        EntryPoint: std::ptr::null_mut(),
    };
    if GetModuleInformation(proc, m, &mut info, std::mem::size_of::<MODULEINFO>() as u32) == 0 {
        return None;
    }
    let (base, size) = (info.lpBaseOfDll as usize, info.SizeOfImage as usize);
    if size < 0x100_0000 {
        return None;
    }
    let mut buf = [0u16; 512];
    let len = GetModuleFileNameExW(proc, m, buf.as_mut_ptr(), buf.len() as u32) as usize;
    let path = String::from_utf16_lossy(&buf[..len]);
    let name = path.rsplit(['\\', '/']).next().unwrap_or(&path).to_string();
    let sig = signature(base, size);
    if is_game(sig) {
        return Some(Scan::Game {
            base,
            size,
            name,
            sig,
        });
    }
    if name.to_ascii_lowercase().contains("-image-") {
        Some(Scan::Other { name, sig })
    } else {
        None
    }
}

static FOUND: std::sync::Mutex<Option<(usize, usize)>> = std::sync::Mutex::new(None);

pub fn find_image() -> Option<(usize, usize)> {
    let found = FOUND.lock().ok().and_then(|f| *f);
    if found.is_some() {
        return found;
    }
    match unsafe { scan_modules() } {
        Scan::Game { base, size, .. } => {
            if let Ok(mut f) = FOUND.lock() {
                *f = Some((base, size));
            }
            Some((base, size))
        }
        _ => None,
    }
}

unsafe fn pe_timestamp(base: usize) -> u32 {
    if !probe::readable(base, 0x40) || core::ptr::read_unaligned(base as *const u16) != 0x5a4d {
        return 0;
    }
    let e = core::ptr::read_unaligned((base + 0x3c) as *const u32) as usize;
    if e > 0x1000
        || !probe::readable(base + e, 0x18)
        || core::ptr::read_unaligned((base + e) as *const u32) != 0x4550
    {
        return 0;
    }
    core::ptr::read_unaligned((base + e + 8) as *const u32)
}

pub fn image_base() -> usize {
    IMAGE.load(Ordering::SeqCst)
}

unsafe fn wait_ready(image: usize) -> Option<usize> {
    let t0 = std::time::Instant::now();
    let mut last = String::new();
    loop {
        let r = game::radio_object(image);
        let missing: Vec<&str> = if r == 0 {
            vec!["radio object"]
        } else {
            [
                ("stations", setup::template_ready(r)),
                ("wheel UI table", setup::ui_ready(r)),
                ("icon slots", icon::ready(image)),
            ]
            .iter()
            .filter(|p| !p.1)
            .map(|p| p.0)
            .collect()
        };
        if missing.is_empty() {
            let waited = t0.elapsed().as_secs();
            if waited >= 2 {
                log(&format!("ready after {waited} s; settling 5 s"));
                if !nap(5) {
                    return None;
                }
            }
            let r = game::radio_object(image);
            return if r != 0 { Some(r) } else { None };
        }
        let m = missing.join(", ");
        if m != last {
            log(&format!("ready: waiting for {m} ({} s)", t0.elapsed().as_secs()));
            last = m;
        }
        if !nap(2) {
            return None;
        }
    }
}

fn retry<T>(what: &str, tries: u32, secs: u64, mut f: impl FnMut() -> Result<T, String>) -> Option<T> {
    let mut last = String::new();
    for i in 0..tries {
        match f() {
            Ok(v) => {
                if i > 0 {
                    log(&format!("{what}: ok on try {}", i + 1));
                }
                return Some(v);
            }
            Err(e) => {
                if e != last {
                    log(&format!("{what}: {e} (try {}/{tries})", i + 1));
                    last = e;
                }
            }
        }
        if i + 1 < tries && !nap(secs) {
            log(&format!("{what}: unload requested, stopping"));
            return None;
        }
    }
    log(&format!("{what}: gave up after {tries} tries"));
    None
}

fn log_panics() {
    let print = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let name = std::thread::current().name().unwrap_or("start-up").to_string();
        log(&format!("BUG (attach vk_radio.log): the {name} thread panicked: {info}"));
        print(info);
    }));
}

unsafe extern "system" fn main_thread(_: *mut core::ffi::c_void) -> u32 {
    log_panics();
    match std::panic::catch_unwind(start_up) {
        Ok(rc) => rc,
        Err(_) => {
            RUNNING.store(false, Ordering::SeqCst);
            1
        }
    }
}

fn start_up() -> u32 {
    unsafe {
        log(&format!(
            "vk_radio v{} (single-DLL embedded WebView2) loaded from {}",
            env!("CARGO_PKG_VERSION"),
            our_dir().display()
        ));
        updater::cleanup_old_binaries();
        let name: Vec<u16> = format!("Local\\vk_radio_{}", std::process::id())
            .encode_utf16()
            .chain(Some(0))
            .collect();
        let h = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
        if h.is_null() || GetLastError() == ERROR_ALREADY_EXISTS {
            log("another vk_radio.asi is already active in this game; this copy stays idle");
            if !h.is_null() {
                CloseHandle(h);
            }
            RUNNING.store(false, Ordering::SeqCst);
            return 1;
        }
        INSTANCE = h;
        ACTIVE.store(true, Ordering::SeqCst);

        let mut other_since: Option<std::time::Instant> = None;
        let mut waited_logged = false;
        let t0 = std::time::Instant::now();
        let (base, _size) = loop {
            match scan_modules() {
                Scan::Game {
                    base,
                    size,
                    name,
                    sig,
                } => {
                    log(&format!(
                        "game image {name} at {base:#x} size {size:#x}: build 1.0.2.1 ({}/{} sites)",
                        sig.0, sig.1
                    ));
                    if let Ok(mut f) = FOUND.lock() {
                        *f = Some((base, size));
                    }
                    break (base, size);
                }
                Scan::Other { name, sig } => {
                    let since = *other_since.get_or_insert_with(std::time::Instant::now);
                    if since.elapsed().as_secs() >= 60 {
                        log(&format!(
                            "unsupported game build: {name} ({}/{} sites of Xbox build 1.0.2.1); leaving radio untouched",
                            sig.0, sig.1
                        ));
                        RUNNING.store(false, Ordering::SeqCst);
                        return 1;
                    }
                }
                Scan::Nothing => other_since = None,
            }
            if !waited_logged && t0.elapsed().as_secs() >= 60 {
                log("waiting for GTA VI 1.0.2.1 game image");
                waited_logged = true;
            }
            if !nap(1) {
                RUNNING.store(false, Ordering::SeqCst);
                return 1;
            }
        };

        let ts = pe_timestamp(base);
        log(&format!(
            "image header timestamp {ts:#x}{}",
            if ts == GAME_TIMESTAMP { "" } else { " (edited by runtime?)" }
        ));
        BUILD_OK.store(true, Ordering::SeqCst);

        let Some(r) = wait_ready(base) else {
            log("start-up stopped (unload requested or radio object gone)");
            RUNNING.store(false, Ordering::SeqCst);
            return 1;
        };

        let mut s = String::new();
        let _ = write!(
            s,
            "radio object {r:#x}: stations {} wheel {} current {:#x} radio_on {}",
            game::station_count(r),
            game::wheel_count(r),
            game::current_station(r),
            game::radio_on(r)
        );
        log(&s);

        IMAGE.store(base, Ordering::SeqCst);

        let Some(clone) = retry("add_station", 30, 2, || setup::add_station(r)) else {
            RUNNING.store(false, Ordering::SeqCst);
            return 1;
        };
        if let Err(e) = silence::install(base, clone) {
            log(&format!("silence: {e}"));
        }

        let name_buf = clone + setup::NAME_OFF;
        setup::write_name(name_buf, "VK Music");

        let row_ok = retry("row", 30, 2, || setup::install_row(base, r)).unwrap_or(false);
        if let Err(e) = songs::install(base, name_buf) {
            log(&format!("songs: {e}; station plays without wheel song text"));
        }

        let settings = std::fs::read_to_string(our_dir().join("vk_radio.toml")).unwrap_or_default();
        let beat_tracking = link::toml_bool(&settings, "beat_tracking").unwrap_or(true);
        let custom_icon = link::toml_bool(&settings, "custom_icon").unwrap_or(true);

        if beat_tracking {
            if let Err(e) = dance::install(base, clone) {
                log(&format!("dance: {e}"));
            }
        }
        if let Err(e) = inject::install(base, clone) {
            log(&format!("inject: {e}"));
        }

        beat::start(beat_tracking);

        let custom_icon_ready = if row_ok && custom_icon {
            retry("icon", 24, 5, || match icon::vi_icon_install(std::ptr::null()) {
                0 => Ok(true),
                rc @ (1 | 2 | 8) => Err(format!("install returned {rc}")),
                rc => {
                    log(&format!("icon install failed: {rc} (not retried)"));
                    Ok(false)
                }
            })
            .unwrap_or(false)
        } else {
            log(&format!("icon: skipped (row={row_ok}, custom_icon={custom_icon})"));
            false
        };

        log(&format!("setup done: clone {clone:#x}, starting embedded WebView2 VK Music player"));
        link::start(settings, custom_icon_ready);

        while !QUIT.load(Ordering::SeqCst) {
            if custom_icon_ready {
                icon::keep(base);
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        RUNNING.store(false, Ordering::SeqCst);
        0
    }
}

#[no_mangle]
pub unsafe extern "system" fn DllMain(
    hinst: HINSTANCE,
    reason: u32,
    reserved: *mut core::ffi::c_void,
) -> BOOL {
    if reason == DLL_PROCESS_ATTACH {
        OUR_MODULE = hinst as HMODULE;
        if host_is_rundll32() {
            return TRUE;
        }
        if !RUNNING.swap(true, Ordering::SeqCst) {
            let _ = CreateThread(
                std::ptr::null(),
                0,
                Some(main_thread),
                std::ptr::null(),
                0,
                std::ptr::null_mut(),
            );
        }
    } else if reason == DLL_PROCESS_DETACH {
        if !ACTIVE.load(Ordering::SeqCst) || !reserved.is_null() {
            return TRUE;
        }
        if !INSTANCE.is_null() {
            CloseHandle(INSTANCE);
            INSTANCE = std::ptr::null_mut();
        }
        link::on_detach();
        setup::teardown_row();
        songs::teardown();
        dance::teardown(IMAGE.load(Ordering::SeqCst));
        inject::teardown();
        silence::teardown();
        icon::vi_icon_remove(std::ptr::null());
    }
    TRUE
}

#[allow(dead_code)]
fn _unused() {
    let _ = unsafe { GetModuleHandleW(std::ptr::null()) };
}
