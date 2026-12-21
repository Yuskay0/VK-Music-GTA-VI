//! Rebindable keyboard and controller input (Xbox XInput + DualSense / DualShock 4 HID).
//!
//! - Keyboard: configurable track skip (`key_next`, `key_prev`), volume (`key_vol_up`, `key_vol_down`),
//!   and optional player window toggle (`key_toggle_window`, works globally or while game is focused).
//! - Xbox (XInput): hold D-Pad Left + B (next) / X (prev) / RT (vol +2 dB) / LT (vol -2 dB).
//! - DualSense / DualShock 4 (HID): hold D-Pad Left + Circle (next) / Square (prev).
use crate::log;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{FreeLibrary, HMODULE, WAIT_OBJECT_0};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows_sys::Win32::System::Threading::WaitForSingleObject;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

pub(crate) const DPAD_LEFT: u16 = 0x0004;
pub(crate) const B: u16 = 0x2000;
pub(crate) const X: u16 = 0x4000;

const TRIGGER_THRESHOLD: u8 = 160;
const FRESH: Duration = Duration::from_secs(2);
const POLL: Duration = Duration::from_millis(12);
const SCAN: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    Next,
    Previous,
    VolUp,
    VolDown,
    ToggleWindow,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct KeyBind {
    pub vk: i32,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
}

impl KeyBind {
    pub fn format(&self) -> String {
        let mut parts = Vec::new();
        if self.ctrl { parts.push("Ctrl".to_string()); }
        if self.alt { parts.push("Alt".to_string()); }
        if self.shift { parts.push("Shift".to_string()); }
        parts.push(vk_name(self.vk));
        parts.join("+")
    }
}

#[derive(Clone, Debug)]
pub struct Config {
    pub controller_skip: bool,
    pub keyboard_skip: bool,
    pub keyboard_volume: bool,
    pub key_next: Option<KeyBind>,
    pub key_prev: Option<KeyBind>,
    pub key_vol_up: Option<KeyBind>,
    pub key_vol_down: Option<KeyBind>,
    pub key_toggle_window: Option<KeyBind>,
}

/// Parse a key binding string like `"PageDown"`, `"Ctrl+Up"`, `"Alt+Right"`, `"F9"`, `"Numpad+"`, `"["`, `"none"`.
pub fn parse_keybind(raw: &str) -> Result<Option<KeyBind>, String> {
    let trimmed = raw.trim().trim_matches('"').trim_matches('\'').trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("none") || trimmed.eq_ignore_ascii_case("off") {
        return Ok(None);
    }

    let mut ctrl = false;
    let mut alt = false;
    let mut shift = false;
    let mut main_vk: Option<i32> = None;

    // Handle trailing '+' such as "Numpad+" or "Ctrl++"
    let tokens = split_key_tokens(trimmed);
    for tok in tokens {
        let lower = tok.to_ascii_lowercase();
        match lower.as_str() {
            "ctrl" | "control" => ctrl = true,
            "alt" => alt = true,
            "shift" => shift = true,
            _ => {
                let vk = parse_single_vk(&lower).ok_or_else(|| format!("unknown key '{tok}' in '{trimmed}'"))?;
                if main_vk.is_some() {
                    return Err(format!("multiple main keys in '{trimmed}'"));
                }
                main_vk = Some(vk);
            }
        }
    }

    let Some(vk) = main_vk else {
        return Err(format!("no main key specified in '{trimmed}'"));
    };
    Ok(Some(KeyBind { vk, ctrl, alt, shift }))
}

fn split_key_tokens(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '+' {
            let cur_low = cur.trim().to_ascii_lowercase();
            if cur_low == "numpad" || cur_low == "num" {
                cur.push('+');
                i += 1;
                continue;
            }
            if !cur.trim().is_empty() {
                out.push(cur.trim().to_string());
                cur.clear();
            } else if i + 1 == chars.len() {
                out.push("+".to_string());
            }
        } else {
            cur.push(c);
        }
        i += 1;
    }
    if !cur.trim().is_empty() {
        out.push(cur.trim().to_string());
    }
    out
}

fn parse_single_vk(low: &str) -> Option<i32> {
    if low.len() == 1 {
        let b = low.as_bytes()[0];
        if b.is_ascii_alphabetic() {
            return Some(b.to_ascii_uppercase() as i32);
        }
        if b.is_ascii_digit() {
            return Some(b as i32);
        }
    }
    if let Some(num) = low.strip_prefix('f') {
        if let Ok(n) = num.parse::<i32>() {
            if (1..=24).contains(&n) {
                return Some(0x70 + (n - 1)); // VK_F1..VK_F24
            }
        }
    }
    if let Some(d) = low.strip_prefix("numpad").or_else(|| low.strip_prefix("num")) {
        if d.len() == 1 && d.as_bytes()[0].is_ascii_digit() {
            return Some(0x60 + (d.as_bytes()[0] - b'0') as i32);
        }
        match d {
            "+" | "plus" | "add" => return Some(0x6B),
            "-" | "minus" | "sub" | "subtract" => return Some(0x6D),
            "*" | "mul" | "multiply" => return Some(0x6A),
            "/" | "div" | "divide" => return Some(0x6F),
            "." | "dot" | "decimal" => return Some(0x6E),
            _ => {}
        }
    }
    match low {
        "pageup" | "pgup" | "prior" => Some(0x21),
        "pagedown" | "pgdn" | "next" => Some(0x22),
        "end" => Some(0x23),
        "home" => Some(0x24),
        "left" | "arrowleft" => Some(0x25),
        "up" | "arrowup" => Some(0x26),
        "right" | "arrowright" => Some(0x27),
        "down" | "arrowdown" => Some(0x28),
        "insert" | "ins" => Some(0x2D),
        "delete" | "del" => Some(0x2E),
        "space" => Some(0x20),
        "tab" => Some(0x09),
        "enter" | "return" => Some(0x0D),
        "backspace" | "bs" => Some(0x08),
        "medianext" | "media_next" => Some(0xB0),
        "mediaprev" | "media_prev" => Some(0xB1),
        "mediastop" | "media_stop" => Some(0xB2),
        "mediaplaypause" | "media_play_pause" => Some(0xB3),
        "[" | "lbracket" | "oem_4" => Some(0xDB),
        "]" | "rbracket" | "oem_6" => Some(0xDD),
        ";" | "semicolon" | "oem_1" => Some(0xBA),
        "'" | "quote" | "oem_7" => Some(0xDE),
        "," | "comma" | "oem_comma" => Some(0xBC),
        "." | "period" | "oem_period" => Some(0xBE),
        "/" | "slash" | "oem_2" => Some(0xBF),
        "\\" | "backslash" | "oem_5" => Some(0xDC),
        "-" | "minus" | "oem_minus" => Some(0xBD),
        "=" | "+" | "plus" | "equals" | "oem_plus" => Some(0xBB),
        "`" | "tilde" | "grave" | "oem_3" => Some(0xC0),
        _ => None,
    }
}

fn vk_name(vk: i32) -> String {
    match vk {
        0x21 => "PageUp".into(),
        0x22 => "PageDown".into(),
        0x23 => "End".into(),
        0x24 => "Home".into(),
        0x25 => "Left".into(),
        0x26 => "Up".into(),
        0x27 => "Right".into(),
        0x28 => "Down".into(),
        0x6B => "Numpad+".into(),
        0x6D => "Numpad-".into(),
        0xB0 => "MediaNext".into(),
        0xB1 => "MediaPrev".into(),
        0xDB => "[".into(),
        0xDD => "]".into(),
        0xBD => "-".into(),
        0xBB => "=".into(),
        0x70..=0x87 => format!("F{}", vk - 0x70 + 1),
        0x30..=0x39 | 0x41..=0x5A => (vk as u8 as char).to_string(),
        _ => format!("VK_{vk:#X}"),
    }
}

static STOP: AtomicBool = AtomicBool::new(false);
static THREAD: Mutex<Option<JoinHandle<()>>> = Mutex::new(None);
static ACTIONS: Mutex<Vec<(Instant, Action)>> = Mutex::new(Vec::new());

#[repr(C)]
#[derive(Default)]
struct XInputState {
    packet: u32,
    buttons: u16,
    lt: u8,
    rt: u8,
    lx: i16,
    ly: i16,
    rx: i16,
    ry: i16,
}
type GetState = unsafe extern "system" fn(u32, *mut XInputState) -> u32;

fn queue() -> std::sync::MutexGuard<'static, Vec<(Instant, Action)>> {
    ACTIONS.lock().unwrap_or_else(|p| p.into_inner())
}

fn push_action(a: Action) {
    let mut q = queue();
    q.retain(|(t, _)| t.elapsed() < FRESH);
    q.push((Instant::now(), a));
}

pub fn take() -> Vec<(Instant, Action)> {
    queue().drain(..).filter(|(t, _)| t.elapsed() < FRESH).collect()
}

pub fn start(cfg: Config) {
    let mut t = match THREAD.lock() {
        Ok(t) => t,
        Err(_) => return,
    };
    if t.is_some() || crate::QUIT.load(Ordering::SeqCst) {
        return;
    }
    STOP.store(false, Ordering::SeqCst);
    match std::thread::Builder::new()
        .name("vk_radio pad".into())
        .spawn(move || run(cfg))
    {
        Ok(h) => *t = Some(h),
        Err(e) => log(&format!("pad: thread spawn failed: {e}")),
    }
}

pub fn stop() -> bool {
    STOP.store(true, Ordering::SeqCst);
    let h = match THREAD.lock() {
        Ok(mut t) => t.take(),
        Err(_) => return false,
    };
    let Some(h) = h else { return true };
    use std::os::windows::io::AsRawHandle;
    if unsafe { WaitForSingleObject(h.as_raw_handle() as _, 5000) } != WAIT_OBJECT_0 {
        log("pad: thread did not stop within 5 s");
        if let Ok(mut t) = THREAD.lock() {
            *t = Some(h);
        }
        return false;
    }
    let _ = h.join();
    true
}

fn xinput() -> Option<(HMODULE, GetState)> {
    for name in ["xinput1_4.dll", "xinput9_1_0.dll"] {
        let w: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
        unsafe {
            let m = LoadLibraryW(w.as_ptr());
            if m.is_null() {
                continue;
            }
            if let Some(f) = GetProcAddress(m, b"XInputGetState\0".as_ptr()) {
                return Some((
                    m,
                    std::mem::transmute::<unsafe extern "system" fn() -> isize, GetState>(f),
                ));
            }
            FreeLibrary(m);
        }
    }
    None
}

fn game_in_front() -> bool {
    unsafe {
        let w = GetForegroundWindow();
        if w.is_null() {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(w, &mut pid);
        pid == std::process::id()
    }
}

fn is_down(vk: i32) -> bool {
    unsafe { (GetAsyncKeyState(vk) as u16) & 0x8000 != 0 }
}

fn bind_down(b: KeyBind) -> bool {
    if !is_down(b.vk) {
        return false;
    }
    let ctrl = is_down(0x11); // VK_CONTROL
    let alt = is_down(0x12); // VK_MENU
    let shift = is_down(0x10); // VK_SHIFT
    if b.ctrl && !ctrl { return false; }
    if b.alt && !alt { return false; }
    if b.shift && !shift { return false; }
    // Avoid firing bare keys (e.g. PageDown) when Ctrl/Alt is held for another shortcut
    if !b.ctrl && ctrl { return false; }
    if !b.alt && alt { return false; }
    true
}

fn run(cfg: Config) {
    let xi = if cfg.controller_skip { xinput() } else { None };
    if cfg.controller_skip {
        match xi {
            Some(_) => log("pad: controller: hold D-pad Left + B/X = skip, RT/LT = volume +/- 2 dB"),
            None => log("pad: XInput not found (DualSense / DualShock 4 still read over HID)"),
        }
        log("pad: DualSense / DualShock 4: hold D-pad Left + Circle = next, Square = previous");
    }

    let fmt_opt = |k: Option<KeyBind>| k.map_or_else(|| "none".to_string(), |b| b.format());
    log(&format!(
        "pad: keyboard bindings: next={}, prev={}, vol_up={}, vol_down={}, window={}",
        fmt_opt(cfg.key_next),
        fmt_opt(cfg.key_prev),
        fmt_opt(cfg.key_vol_up),
        fmt_opt(cfg.key_vol_down),
        fmt_opt(cfg.key_toggle_window),
    ));

    let mut last_btn = [0u16; 4];
    let mut last_rt = [false; 4];
    let mut last_lt = [false; 4];
    let mut connected = [false; 4];
    let mut hid: Option<crate::hidpad::Hid> = None;
    let mut hid_last: Option<u16> = None;
    let mut hid_err = String::new();
    let mut next_scan = Instant::now();

    let mut key_prev_down = [false; 5];

    while !STOP.load(Ordering::SeqCst) {
        let scan = Instant::now() >= next_scan;
        if scan {
            next_scan = Instant::now() + SCAN;
        }
        let front = game_in_front();

        // Keyboard checks
        let kb_slots: [(Option<KeyBind>, Action, bool); 5] = [
            (cfg.keyboard_skip.then_some(cfg.key_next).flatten(), Action::Next, false),
            (cfg.keyboard_skip.then_some(cfg.key_prev).flatten(), Action::Previous, false),
            (cfg.keyboard_volume.then_some(cfg.key_vol_up).flatten(), Action::VolUp, false),
            (cfg.keyboard_volume.then_some(cfg.key_vol_down).flatten(), Action::VolDown, false),
            (cfg.key_toggle_window, Action::ToggleWindow, true),
        ];
        for (idx, (bind, act, allow_global)) in kb_slots.into_iter().enumerate() {
            let down = bind.is_some_and(bind_down);
            if down && !key_prev_down[idx] && (front || allow_global) {
                push_action(act);
            }
            key_prev_down[idx] = down;
        }

        // Controller checks
        if cfg.controller_skip {
            if let Some((_, get)) = xi {
                for i in 0..4 {
                    if !connected[i] && !scan {
                        continue;
                    }
                    let mut s = XInputState::default();
                    let ok = unsafe { get(i as u32, &mut s) } == 0;
                    let now = if ok { s.buttons } else { 0 };
                    let rt = ok && s.rt >= TRIGGER_THRESHOLD;
                    let lt = ok && s.lt >= TRIGGER_THRESHOLD;
                    if ok != connected[i] {
                        log(&format!(
                            "pad: controller {} {}",
                            i + 1,
                            if ok { "connected" } else { "gone" }
                        ));
                        connected[i] = ok;
                        last_btn[i] = now;
                        last_rt[i] = rt;
                        last_lt[i] = lt;
                        continue;
                    }
                    if front && (now & DPAD_LEFT != 0) {
                        let down = now & !last_btn[i];
                        if down & B != 0 {
                            push_action(Action::Next);
                        }
                        if down & X != 0 {
                            push_action(Action::Previous);
                        }
                        if rt && !last_rt[i] {
                            push_action(Action::VolUp);
                        }
                        if lt && !last_lt[i] {
                            push_action(Action::VolDown);
                        }
                    }
                    last_btn[i] = now;
                    last_rt[i] = rt;
                    last_lt[i] = lt;
                }
            }

            if connected.iter().any(|&c| c) {
                if let Some(h) = hid.take() {
                    log(&format!(
                        "pad: XInput controller active; stopping HID read on {}",
                        h.name()
                    ));
                }
            } else {
                if hid.is_none() && scan {
                    match crate::hidpad::Hid::open() {
                        Ok(Some(h)) => {
                            hid = Some(h);
                            hid_last = None;
                            hid_err.clear();
                        }
                        Ok(None) => hid_err.clear(),
                        Err(e) => {
                            if e != hid_err {
                                log(&format!("pad: HID controller not readable: {e}"));
                                hid_err = e;
                            }
                        }
                    }
                }
                if let Some(h) = hid.as_mut() {
                    match h.poll() {
                        Ok(Some(now)) => {
                            if let Some(prev) = hid_last {
                                if front && (now & DPAD_LEFT != 0) {
                                    let down = now & !prev;
                                    if down & B != 0 {
                                        push_action(Action::Next);
                                    }
                                    if down & X != 0 {
                                        push_action(Action::Previous);
                                    }
                                }
                            }
                            hid_last = Some(now);
                        }
                        Ok(None) => {}
                        Err(()) => {
                            log(&format!("pad: {} disconnected", h.name()));
                            hid = None;
                        }
                    }
                }
            }
        }

        std::thread::sleep(POLL);
    }

    drop(hid);
    if let Some((module, _)) = xi {
        unsafe { FreeLibrary(module) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_keybindings() {
        assert_eq!(parse_keybind("PageDown").unwrap(), Some(KeyBind { vk: 0x22, ctrl: false, alt: false, shift: false }));
        assert_eq!(parse_keybind("Ctrl+Up").unwrap(), Some(KeyBind { vk: 0x26, ctrl: true, alt: false, shift: false }));
        assert_eq!(parse_keybind("Alt+Shift+F9").unwrap(), Some(KeyBind { vk: 0x78, ctrl: false, alt: true, shift: true }));
        assert_eq!(parse_keybind("Numpad+").unwrap(), Some(KeyBind { vk: 0x6B, ctrl: false, alt: false, shift: false }));
        assert_eq!(parse_keybind("none").unwrap(), None);
        assert!(parse_keybind("Ctrl+BogusKey").is_err());
    }
}
