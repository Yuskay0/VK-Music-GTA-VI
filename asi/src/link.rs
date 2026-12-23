//! Main link thread connecting GTA VI's radio state to the embedded WebView2 VK Music player,
//! audio mixer routing (`inject`), live BS.1770 loudness (`loud`), album art worker (`art`),
//! and keyboard/controller controls (`pad`).
use crate::game::*;
use crate::player::{PlayerCmd, PlayerConfig, PlayerEvent, PlayerHandle};
use crate::{log, songs};
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{mpsc, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
use windows_sys::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Threading::WaitForSingleObject;

static STOP: AtomicBool = AtomicBool::new(false);
static THREAD: Mutex<Option<JoinHandle<()>>> = Mutex::new(None);
static ROOT: AtomicU32 = AtomicU32::new(0);

const GRACE: Duration = Duration::from_secs(5);
const GAME_PLAYS_WINDOW_MS: u64 = 600;
const OWN_GAP_MS: u64 = GRACE.as_millis() as u64;
const VOL_MIN_DB: f32 = -20.0;
const VOL_MAX_DB: f32 = 18.0;
const VOL_STEP_DB: f32 = 2.0;
const VOL_TOAST_DURATION: Duration = Duration::from_millis(1600);

static HITS_SEEN: AtomicU64 = AtomicU64::new(0);
static HITS_AT_MS: AtomicU64 = AtomicU64::new(0);
static GAME_PLAYS: AtomicBool = AtomicBool::new(false);
static WORLD_RADIOS: AtomicBool = AtomicBool::new(false);
static OWN_AT_MS: AtomicU64 = AtomicU64::new(0);
static TICK_AT_MS: AtomicU64 = AtomicU64::new(0);

/// WebView2 browser root PID (guaranteed != current game PID). Used by `beat.rs` for WASAPI loopback.
pub fn player_root() -> Option<u32> {
    let pid = ROOT.load(Ordering::Acquire);
    (pid != 0 && pid != std::process::id()).then_some(pid)
}

fn family(root: u32, table: &[(u32, u32)], exclude_pid: u32) -> Vec<u32> {
    if root == 0 || root == exclude_pid {
        return Vec::new();
    }
    let mut ids = vec![root];
    loop {
        let before = ids.len();
        for &(id, parent) in table {
            if id != 0 && id != exclude_pid && ids.contains(&parent) && !ids.contains(&id) {
                ids.push(id);
            }
        }
        if ids.len() == before {
            return ids;
        }
    }
}

/// Every PID belonging to the embedded WebView2 browser process tree (strictly excluding GTA VI itself).
pub fn player_pids() -> Vec<u32> {
    let Some(pid) = player_root() else {
        return Vec::new();
    };
    let me = std::process::id();
    let mut table = Vec::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap as isize == -1 {
            return Vec::new();
        }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(snap, &mut e);
        while more != 0 {
            table.push((e.th32ProcessID, e.th32ParentProcessID));
            more = Process32NextW(snap, &mut e);
        }
        CloseHandle(snap);
    }
    family(pid, &table, me)
}

pub fn start(settings: String, custom_icon_ready: bool) {
    let mut t = match THREAD.lock() {
        Ok(t) => t,
        Err(_) => return,
    };
    if t.is_some() {
        return;
    }
    STOP.store(false, Ordering::SeqCst);
    match std::thread::Builder::new()
        .name("vk_radio link".into())
        .spawn(move || run(settings, custom_icon_ready))
    {
        Ok(h) => {
            *t = Some(h);
            log("link: thread started");
        }
        Err(e) => log(&format!("link: thread spawn failed: {e}")),
    }
}

#[no_mangle]
pub unsafe extern "system" fn vi_link_stop(_: *const u64) -> u32 {
    crate::QUIT.store(true, Ordering::SeqCst);
    let t0 = Instant::now();
    while crate::RUNNING.load(Ordering::SeqCst) {
        if t0.elapsed() > Duration::from_secs(10) {
            log("link: start-up thread did not stop within 10 s");
            return 1;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    std::thread::sleep(Duration::from_millis(100));
    if !crate::pad::stop() {
        return 1;
    }
    if !crate::beat::stop() {
        return 1;
    }
    STOP.store(true, Ordering::SeqCst);
    let h = match THREAD.lock() {
        Ok(mut t) => t.take(),
        Err(_) => return 1,
    };
    let Some(h) = h else {
        return if crate::pad::stop() { 0 } else { 1 };
    };
    use std::os::windows::io::AsRawHandle;
    if WaitForSingleObject(h.as_raw_handle() as _, 5000) != WAIT_OBJECT_0 {
        log("link: thread did not stop within 5 s");
        if let Ok(mut t) = THREAD.lock() {
            *t = Some(h);
        }
        return 1;
    }
    let _ = h.join();
    log("link: thread stopped");
    if crate::pad::stop() { 0 } else { 1 }
}

pub fn on_detach() {
    STOP.store(true, Ordering::SeqCst);
    if let Ok(t) = THREAD.try_lock() {
        if t.is_some() {
            log("link: unloading while link thread is running");
        }
    }
}

fn own_credit(by_radio: bool, other: bool, plays: bool, at_ms: u64, prev_ms: u64, now_ms: u64) -> u64 {
    if by_radio || (plays && !other && own_alive(at_ms, prev_ms, now_ms)) {
        now_ms
    } else {
        at_ms
    }
}

fn own_alive(at_ms: u64, prev_ms: u64, now_ms: u64) -> bool {
    at_ms != 0 && (at_ms == prev_ms || now_ms.saturating_sub(at_ms) <= OWN_GAP_MS)
}

fn game_counts(plays: bool, own: bool, world: bool) -> bool {
    plays && (own || world)
}

fn uptime_ms() -> u64 {
    static T0: OnceLock<Instant> = OnceLock::new();
    T0.get_or_init(Instant::now).elapsed().as_millis() as u64 + 1
}

fn game_plays_us() -> bool {
    let hits = crate::inject::HITS.load(Ordering::Relaxed);
    let now = uptime_ms();
    if HITS_SEEN.swap(hits, Ordering::Relaxed) != hits {
        HITS_AT_MS.store(now, Ordering::Relaxed);
    }
    let at = HITS_AT_MS.load(Ordering::Relaxed);
    let plays = at != 0 && now - at < GAME_PLAYS_WINDOW_MS;
    if GAME_PLAYS.swap(plays, Ordering::Relaxed) != plays {
        log(&format!(
            "link: game {} our station (wave player hits {hits})",
            if plays { "plays" } else { "stopped playing" }
        ));
    }
    plays
}

fn station_state() -> (bool, bool) {
    let image = crate::image_base();
    let r = if image != 0 { radio_object(image) } else { 0 };
    let clone = crate::setup::CLONE.load(Ordering::Relaxed);
    let (cur, on) = if r != 0 {
        (unsafe { player_station(image, r) }, radio_on(r))
    } else {
        (0, false)
    };
    let by_radio = clone != 0 && cur == clone && on;
    let plays = clone != 0 && game_plays_us();
    let other = on && cur != 0 && cur != clone;
    let (now, prev) = (uptime_ms(), TICK_AT_MS.load(Ordering::Relaxed));
    let own_at = own_credit(by_radio, other, plays, OWN_AT_MS.load(Ordering::Relaxed), prev, now);
    OWN_AT_MS.store(own_at, Ordering::Relaxed);
    TICK_AT_MS.store(now, Ordering::Relaxed);
    let own = plays && own_alive(own_at, prev, now);
    let by_game = game_counts(plays, own, WORLD_RADIOS.load(Ordering::Relaxed));
    (by_radio || by_game, by_radio)
}

pub(crate) fn toml_bool(toml: &str, key: &str) -> Option<bool> {
    match toml_value(toml, key)?.to_ascii_lowercase().as_str() {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

fn toml_num(toml: &str, key: &str) -> Option<f64> {
    toml_value(toml, key)?.parse::<f64>().ok().filter(|v| v.is_finite())
}

fn toml_value(toml: &str, key: &str) -> Option<String> {
    let target = key.to_ascii_lowercase();
    toml.lines().rev().find_map(|line| {
        let code = line.split('#').next().unwrap_or("").trim();
        let (k, v) = code.split_once('=')?;
        if k.trim().eq_ignore_ascii_case(&target) {
            Some(v.trim().trim_matches('"').trim_matches('\'').trim().to_string())
        } else {
            None
        }
    })
}

fn parse_key_setting(toml: &str, key: &str, default_str: &str) -> Option<crate::pad::KeyBind> {
    match toml_value(toml, key) {
        Some(raw) => match crate::pad::parse_keybind(&raw) {
            Ok(kb) => kb,
            Err(e) => {
                log(&format!("config: invalid {key} ({e}), using default {default_str}"));
                crate::pad::parse_keybind(default_str).ok().flatten()
            }
        },
        None => crate::pad::parse_keybind(default_str).ok().flatten(),
    }
}

fn clean_label(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control() && *c != '~')
        .take(180)
        .collect::<String>()
        .trim()
        .to_owned()
}

fn saved_volume_path() -> std::path::PathBuf {
    crate::player::profile_dir().join("volume_db.txt")
}

fn read_saved_volume_db() -> Option<f32> {
    let text = std::fs::read_to_string(saved_volume_path())
        .or_else(|_| std::fs::read_to_string(crate::our_dir().join("vk_radio_volume.txt")))
        .ok()?;
    text.trim()
        .parse::<f32>()
        .ok()
        .filter(|v| v.is_finite())
        .map(|v| v.clamp(VOL_MIN_DB, VOL_MAX_DB))
}

fn persist_volume_db(db: f32) {
    let dir = crate::player::profile_dir();
    let _ = std::fs::create_dir_all(&dir);
    let s = format!("{db:.1}");
    let _ = std::fs::write(dir.join("volume_db.txt"), &s);
}

fn format_db_toast(db: f32) -> String {
    let sign = if db > 0.05 { "+" } else { "" };
    format!("Громкость: {sign}{db:.1} дБ")
}

struct CoverResult {
    track_id: String,
    hash: u64,
    pixels: Vec<u8>,
}

fn spawn_cover_worker(
    rx: mpsc::Receiver<(String, String)>,
    tx: mpsc::Sender<CoverResult>,
) -> Option<JoinHandle<()>> {
    std::thread::Builder::new()
        .name("vk_radio cover".into())
        .spawn(move || {
            let mut failed_urls: HashSet<String> = HashSet::new();
            while let Ok((track_id, url)) = rx.recv() {
                // Drain to latest queued cover request so rapid skips don't pile up
                let (mut cur_id, mut cur_url) = (track_id, url);
                while let Ok(next) = rx.try_recv() {
                    cur_id = next.0;
                    cur_url = next.1;
                }
                if failed_urls.contains(&cur_url) {
                    continue;
                }
                match crate::art::fetch_and_decode_cover(&cur_url) {
                    Ok(Some((hash, pixels))) => {
                        let _ = tx.send(CoverResult {
                            track_id: cur_id,
                            hash,
                            pixels,
                        });
                    }
                    Ok(None) => {}
                    Err(e) => {
                        log(&format!("art: {e}"));
                        if failed_urls.len() < 256 {
                            failed_urls.insert(cur_url);
                        }
                    }
                }
            }
        })
        .ok()
}

fn run(toml: String, custom_icon_ready: bool) {
    let initialized = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    if initialized.is_err() {
        log("link: COM initialization failed");
        return;
    }

    let config_vol = toml_num(&toml, "volume_db")
        .unwrap_or(4.0)
        .clamp(VOL_MIN_DB as f64, VOL_MAX_DB as f64) as f32;
    let mut volume_db = read_saved_volume_db().unwrap_or(config_vol);
    let normalize = toml_bool(&toml, "normalize_loudness").unwrap_or(true);
    let target_lufs = toml_num(&toml, "target_lufs").unwrap_or(-14.0).clamp(-23.0, -6.0);
    let album_art = custom_icon_ready && toml_bool(&toml, "album_art").unwrap_or(true);
    let auto_mix = toml_bool(&toml, "auto_mix").unwrap_or(true);
    let continuous = toml_bool(&toml, "continuous_playback").unwrap_or(false);
    let world_radios = toml_bool(&toml, "world_radios").unwrap_or(false);
    let check_updates = toml_bool(&toml, "check_updates").unwrap_or(true);

    WORLD_RADIOS.store(world_radios, Ordering::Relaxed);
    crate::inject::set_volume_db(volume_db);

    log(&format!(
        "link: config volume_db={volume_db:+.1}, normalize={normalize}, target_lufs={target_lufs:.1}, album_art={album_art}, auto_mix={auto_mix}, continuous={continuous}, world_radios={world_radios}"
    ));

    let pad_cfg = crate::pad::Config {
        controller_skip: toml_bool(&toml, "controller_skip").unwrap_or(true),
        keyboard_skip: toml_bool(&toml, "keyboard_skip").unwrap_or(true),
        keyboard_volume: toml_bool(&toml, "keyboard_volume").unwrap_or(true),
        key_next: parse_key_setting(&toml, "key_next", "PageDown"),
        key_prev: parse_key_setting(&toml, "key_prev", "PageUp"),
        key_vol_up: parse_key_setting(&toml, "key_vol_up", "Ctrl+Up"),
        key_vol_down: parse_key_setting(&toml, "key_vol_down", "Ctrl+Down"),
        key_toggle_window: parse_key_setting(&toml, "key_toggle_window", "none"),
    };
    crate::pad::start(pad_cfg);

    let (ev_tx, ev_rx) = mpsc::channel::<PlayerEvent>();
    let player_cfg = PlayerConfig {
        initial_volume_db: volume_db,
        album_art,
        auto_mix,
        check_updates,
    };

    let player = match PlayerHandle::spawn(player_cfg, ev_tx) {
        Ok(p) => p,
        Err(e) => {
            log(&format!("link: embedded WebView2 player failed to start: {e}"));
            crate::pad::stop();
            unsafe { CoUninitialize() };
            return;
        }
    };

    let (art_req_tx, art_req_rx) = mpsc::channel::<(String, String)>();
    let (art_res_tx, art_res_rx) = mpsc::channel::<CoverResult>();
    let art_worker = if album_art {
        spawn_cover_worker(art_req_rx, art_res_tx)
    } else {
        drop(art_req_rx);
        drop(art_res_tx);
        None
    };

    let mut loud = crate::loud::Loud::new(normalize, target_lufs);
    let mut mixer = crate::inject::Output::default();
    let mut playing = false;
    let mut cur_track_id = String::new();
    let mut cur_title = String::from("VK Music");
    let mut cur_artist = String::new();
    let mut toast_until: Option<Instant> = None;

    let mut ready = false;
    let mut manual_unmuted = false;
    let mut next_prepare = Instant::now();
    let mut next_duck_guard = Instant::now();
    let mut sent_mode = "";
    let mut mode_since = Instant::now();
    let mut last_want = false;
    let mut grace_until: Option<Instant> = None;

    while !STOP.load(Ordering::Acquire) {
        // 1. Drain embedded player events
        while let Ok(ev) = ev_rx.try_recv() {
            match ev {
                PlayerEvent::EnginePid(pid) => {
                    if pid > 0 && pid != std::process::id() {
                        ROOT.store(pid, Ordering::Release);
                        log(&format!("player: WebView2 browser pid {pid}"));
                    }
                }
                PlayerEvent::Ready => {
                    log("player: VK Music bridge ready");
                }
                PlayerEvent::AuthNeeded => {
                    log("player: VK sign-in required; open VK Radio from the system tray to sign in");
                }
                PlayerEvent::State { playing: p } => {
                    playing = p;
                }
                PlayerEvent::Track { id, title, artist, album, source } => {
                    let t = clean_label(&title);
                    let a = clean_label(&artist);
                    cur_track_id = id;
                    cur_title = if t.is_empty() { "VK Music".to_string() } else { t };
                    cur_artist = a;
                    log(&format!("link: song -> {} / {} ({source})", cur_title, cur_artist));
                    if toast_until.is_none() {
                        unsafe { songs::set_song(&cur_title, &cur_artist) };
                    }
                    crate::icon::show_art(None);
                    let lkey = crate::loud::key(&cur_title, &cur_artist, &album);
                    loud.on_track(&lkey, &cur_title);
                }
                PlayerEvent::CoverUrl { id, url } => {
                    if album_art && !cur_track_id.is_empty() && id == cur_track_id {
                        let _ = art_req_tx.send((id, url));
                    }
                }
                PlayerEvent::SliderVolumeDb(db) => {
                    let clamped = db.clamp(VOL_MIN_DB, VOL_MAX_DB);
                    if (clamped - volume_db).abs() > 0.05 {
                        volume_db = clamped;
                        crate::inject::set_volume_db(volume_db);
                        persist_volume_db(volume_db);
                        log(&format!("link: slider volume_db -> {volume_db:+.1} dB"));
                        toast_until = Some(Instant::now() + VOL_TOAST_DURATION);
                        unsafe { songs::set_song(&cur_title, &format_db_toast(volume_db)) };
                    }
                }
                PlayerEvent::ResetMixer100 => {
                    manual_unmuted = true;
                    mixer.restore_now();
                    crate::inject::reset_player_mixer_100();
                    log("link: reset WebView2 Windows mixer sessions to 100%");
                }
                PlayerEvent::Error(msg) => {
                    log(&format!("player error: {}", clean_label(&msg)));
                }
            }
        }

        // 2. Apply decoded cover art if it still matches the current track
        while let Ok(res) = art_res_rx.try_recv() {
            if album_art && res.track_id == cur_track_id {
                crate::icon::show_art(Some((res.hash, res.pixels)));
            }
        }

        // 3. Expire temporary volume dB toast on the radio wheel
        if let Some(until) = toast_until {
            if Instant::now() >= until {
                toast_until = None;
                unsafe { songs::set_song(&cur_title, &cur_artist) };
            }
        }

        // 4. Sync game radio state <-> audio routing <-> WebView2 bridge mode
        let (want_now, player_tuned) = station_state();
        if want_now {
            grace_until = None;
        } else if last_want {
            grace_until = Some(Instant::now() + GRACE);
        }
        last_want = want_now;

        let in_grace = grace_until.is_some_and(|u| Instant::now() < u);
        let want_audio = want_now || (continuous && sent_mode == "live") || in_grace;
        let available = crate::inject::installed() && crate::beat::available();

        if want_audio && available && Instant::now() >= next_prepare {
            manual_unmuted = false;
            ready = mixer.prepare();
            next_prepare = Instant::now() + Duration::from_millis(if ready { 850 } else { 190 });
        }
        if !want_audio || !available {
            ready = false;
            next_prepare = Instant::now();
            if !manual_unmuted && Instant::now() >= next_duck_guard {
                mixer.keep_ducked();
                next_duck_guard = Instant::now() + Duration::from_millis(600);
            }
        }

        let desired_mode = if !want_audio {
            "off"
        } else if ready {
            "live"
        } else {
            "arm"
        };

        if desired_mode != sent_mode {
            log(&format!(
                "player: mode -> {desired_mode} (want={want_now}, ready={ready})"
            ));
            crate::inject::route(ready && want_now);
            player.send(PlayerCmd::Mode(desired_mode));
            // Do NOT call mixer.restore_now() here: restoring WebView2 to 100% desktop volume
            // before async JS triggerPause() drains causes a ~0.5-1s loud desktop audio blast
            // when exiting a car or walking on foot, and lets background VK sounds leak at 100%.
            sent_mode = desired_mode;
            mode_since = Instant::now();
        } else {
            // Keep routing only while game actually wants audio (during continuous playback away from station, keep lowered & playing silently)
            crate::inject::route(ready && (want_now || in_grace));
        }

        if sent_mode == "arm" && mode_since.elapsed() >= Duration::from_secs(10) {
            log(&format!(
                "waiting for VKPlayer audio session: hook={} loopback={} root_pid={}",
                crate::inject::installed(),
                crate::beat::available(),
                ROOT.load(Ordering::Relaxed)
            ));
            mode_since = Instant::now();
        }

        crate::dance::MUSIC.store(ready && want_now && playing, Ordering::Relaxed);
        crate::songs::report();
        if let Some(ov) = crate::inject::take_overlap() {
            log(&format!("inject: {ov}"));
        }

        // 5. Handle keyboard & gamepad actions
        for (_at, action) in crate::pad::take() {
            match action {
                crate::pad::Action::Next => {
                    if ready && (player_tuned || want_now) {
                        player.send(PlayerCmd::Next);
                    }
                }
                crate::pad::Action::Previous => {
                    if ready && (player_tuned || want_now) {
                        player.send(PlayerCmd::Prev);
                    }
                }
                crate::pad::Action::VolUp => {
                    if ready && (player_tuned || want_now) {
                        volume_db = (volume_db + VOL_STEP_DB).clamp(VOL_MIN_DB, VOL_MAX_DB);
                        crate::inject::set_volume_db(volume_db);
                        persist_volume_db(volume_db);
                        player.send(PlayerCmd::SyncVolumeDb(volume_db));
                        log(&format!("link: station volume_db -> {volume_db:+.1} dB"));
                        toast_until = Some(Instant::now() + VOL_TOAST_DURATION);
                        unsafe { songs::set_song(&cur_title, &format_db_toast(volume_db)) };
                    }
                }
                crate::pad::Action::VolDown => {
                    if ready && (player_tuned || want_now) {
                        volume_db = (volume_db - VOL_STEP_DB).clamp(VOL_MIN_DB, VOL_MAX_DB);
                        crate::inject::set_volume_db(volume_db);
                        persist_volume_db(volume_db);
                        player.send(PlayerCmd::SyncVolumeDb(volume_db));
                        log(&format!("link: station volume_db -> {volume_db:+.1} dB"));
                        toast_until = Some(Instant::now() + VOL_TOAST_DURATION);
                        unsafe { songs::set_song(&cur_title, &format_db_toast(volume_db)) };
                    }
                }
                crate::pad::Action::ToggleWindow => {
                    player.send(PlayerCmd::ToggleWindow);
                }
            }
        }

        std::thread::sleep(Duration::from_millis(60));
    }

    loud.finish();
    crate::inject::route(false);
    crate::dance::MUSIC.store(false, Ordering::Relaxed);
    ROOT.store(0, Ordering::Release);
    player.send(PlayerCmd::Mode("off"));
    std::thread::sleep(Duration::from_millis(150));
    mixer.restore_now();
    player.shutdown();
    drop(art_req_tx);
    if let Some(h) = art_worker {
        let _ = h.join();
    }
    crate::pad::stop();
    unsafe { CoUninitialize() };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn family_excludes_game_pid() {
        assert_eq!(
            family(24, &[(50, 40), (40, 24), (41, 2), (24, 3), (99, 24)], 99),
            vec![24, 40, 50]
        );
        assert!(family(99, &[(50, 99)], 99).is_empty());
    }

    #[test]
    fn toml_parsing_handles_quotes_and_comments() {
        let cfg = "# comment\nvolume_db = 6.5 # louder\nkey_next = \"PageDown\"\nauto_mix = false\n";
        assert_eq!(toml_num(cfg, "volume_db"), Some(6.5));
        assert_eq!(toml_value(cfg, "key_next").as_deref(), Some("PageDown"));
        assert_eq!(toml_bool(cfg, "auto_mix"), Some(false));
    }

    #[test]
    fn world_radios_is_opt_in() {
        assert!(!game_counts(true, false, false));
        assert!(game_counts(true, false, true));
        assert!(!game_counts(false, true, true));
    }
}
