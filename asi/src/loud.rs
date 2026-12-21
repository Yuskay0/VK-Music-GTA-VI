//! Live ITU-R BS.1770-4 integrated loudness normalization for VK Music tracks.
//! Adapted from c4k3ss/GTA-VI-Spotify-Radio (MIT) to normalize every VK Music track to `target_lufs`
//! (default -14.0 LUFS) and cache measured loudness per track in `vk_radio_loudness.txt`.
use crate::log;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard, TryLockError};

const HOP: usize = 4800; // 100 ms at 48 kHz: a new 400 ms block every hop
const GATE: f64 = -70.0; // absolute gate (LUFS)
const BINS: usize = 800; // 0.1 LU bins, -70 .. +10 LUFS
const EARLY_S: f64 = 4.0;
const KEEP_S: f64 = 20.0;
const LOG_S: f64 = 15.0;
const MAX_CUT: f64 = -24.0;
const MAX_BOOST: f64 = 10.0;
const KEEP_MAX: usize = 50_000;

/// How fast the normalization gain ramps toward `target_db()` (inject.rs).
pub const RAMP_DB_PER_S: f32 = 8.0;

static TARGET_DB: AtomicU32 = AtomicU32::new(0);

pub fn target_db() -> f32 {
    f32::from_bits(TARGET_DB.load(Ordering::Relaxed))
}

#[derive(Clone, Copy)]
struct Biquad {
    b: [f64; 3],
    a: [f64; 2],
    z: [f64; 2],
}

impl Biquad {
    const fn new(b: [f64; 3], a: [f64; 2]) -> Self {
        Self { b, a, z: [0.0; 2] }
    }
    #[inline]
    fn run(&mut self, x: f64) -> f64 {
        let y = self.b[0] * x + self.z[0];
        self.z[0] = self.b[1] * x - self.a[0] * y + self.z[1];
        self.z[1] = self.b[2] * x - self.a[1] * y;
        y
    }
}

// BS.1770-4 K-weighting at 48 kHz
const SHELF: Biquad = Biquad::new(
    [1.53512485958697, -2.69169618940638, 1.19839281085285],
    [-1.69065929318241, 0.73248077421585],
);
const RLB: Biquad = Biquad::new(
    [1.0, -2.0, 1.0],
    [-1.99004745483398, 0.99007225036621],
);

pub(crate) struct Meter {
    k: [[Biquad; 2]; 2],
    hop: usize,
    acc: f64,
    n: usize,
    hops: [f64; 4],
    nh: u64,
    hist: [u32; BINS],
    blocks: u32,
}

impl Meter {
    const fn new() -> Self {
        Self {
            k: [[SHELF, RLB], [SHELF, RLB]],
            hop: HOP,
            acc: 0.0,
            n: 0,
            hops: [0.0; 4],
            nh: 0,
            hist: [0; BINS],
            blocks: 0,
        }
    }

    pub(crate) fn push(&mut self, d: &[f32], gain: f32) {
        for fr in d.chunks_exact(2) {
            let [[sl, hl], [sr, hr]] = &mut self.k;
            let l = hl.run(sl.run((fr[0] * gain) as f64));
            let r = hr.run(sr.run((fr[1] * gain) as f64));
            self.acc += l * l + r * r;
            self.n += 1;
            if self.n == self.hop {
                self.hop();
            }
        }
    }

    fn hop(&mut self) {
        self.hops[(self.nh % 4) as usize] = self.acc;
        self.nh += 1;
        self.acc = 0.0;
        self.n = 0;
        for f in self.k.iter_mut().flatten() {
            if f.z[0].abs() < 1e-30 && f.z[1].abs() < 1e-30 {
                f.z = [0.0; 2];
            }
        }
        if self.nh < 4 {
            return;
        }
        let z = self.hops.iter().sum::<f64>() / (4 * self.hop) as f64;
        if !(z > 0.0) {
            return;
        }
        let lk = -0.691 + 10.0 * z.log10();
        if lk <= GATE {
            return;
        }
        self.hist[(((lk - GATE) * 10.0) as usize).min(BINS - 1)] += 1;
        self.blocks += 1;
    }

    pub(crate) fn integrated(&self) -> Option<(f64, f64)> {
        if self.blocks == 0 {
            return None;
        }
        let lk = |i: usize| GATE + (i as f64 + 0.5) / 10.0;
        let energy = |i: usize| 10f64.powf((lk(i) + 0.691) / 10.0);
        let mean = |above: f64| {
            let (mut s, mut n) = (0.0, 0u64);
            for (i, &c) in self.hist.iter().enumerate() {
                if c > 0 && lk(i) > above {
                    s += c as f64 * energy(i);
                    n += c as u64;
                }
            }
            if n == 0 {
                None
            } else {
                Some(-0.691 + 10.0 * (s / n as f64).log10())
            }
        };
        let relative = mean(GATE)? - 10.0;
        Some((mean(relative)?, self.blocks as f64 * 0.1))
    }
}

struct State {
    meter: Meter,
    start_db: f32,
    kept: bool,
    on: bool,
    target: f64,
}

static STATE: Mutex<State> = Mutex::new(State {
    meter: Meter::new(),
    start_db: 0.0,
    kept: false,
    on: false,
    target: -14.0,
});

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|p| p.into_inner())
}

/// Called from the capture thread for every packet of VK Music audio.
pub fn measure(d: Option<&[f32]>, frames: usize, gain: f32) {
    let mut st = match STATE.try_lock() {
        Ok(g) => g,
        Err(TryLockError::Poisoned(p)) => p.into_inner(),
        Err(TryLockError::WouldBlock) => return,
    };
    let before = st.meter.nh;
    if let Some(d) = d {
        st.meter.push(d, gain);
    } else {
        static SILENCE: [f32; HOP * 2] = [0.0; HOP * 2];
        let mut left = frames;
        while left > 0 {
            let n = left.min(HOP);
            st.meter.push(&SILENCE[..n * 2], 1.0);
            left -= n;
        }
    }
    if st.meter.nh != before && st.on && !st.kept {
        retarget(&st);
    }
}

fn retarget(st: &State) {
    let db = if !st.on {
        0.0
    } else if st.kept {
        st.start_db as f64
    } else {
        match st.meter.integrated() {
            None => st.start_db as f64,
            Some((lufs, secs)) => {
                let m = (st.target - lufs).clamp(MAX_CUT, MAX_BOOST);
                if secs < EARLY_S {
                    m.min(st.start_db as f64)
                } else {
                    m
                }
            }
        }
    };
    TARGET_DB.store((db.clamp(MAX_CUT, MAX_BOOST) as f32).to_bits(), Ordering::Relaxed);
}

pub fn key(title: &str, artist: &str, album: &str) -> String {
    let clean = |s: &str| s.replace(['\t', '\r', '\n'], " ");
    format!("{}\t{}\t{}", clean(title), clean(artist), clean(album))
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Kept {
    lufs: f64,
    secs: f64,
}

pub struct Loud {
    kept: HashMap<String, Kept>,
    path: PathBuf,
    on: bool,
    target: f64,
    cur: String,
    title: String,
}

impl Loud {
    pub fn new(on: bool, target: f64) -> Self {
        let path = crate::our_dir().join("vk_radio_loudness.txt");
        let kept = std::fs::read_to_string(&path).map(|t| parse(&t)).unwrap_or_default();
        if !on {
            log("loud: normalize_loudness = false: tracks play as VK Music outputs them");
        } else {
            log(&format!(
                "loud: live BS.1770 normalization active -> {target:.1} LUFS ({} tracks cached)",
                kept.len()
            ));
        }
        {
            let mut st = state();
            st.on = on;
            st.target = target;
            retarget(&st);
        }
        Self {
            kept,
            path,
            on,
            target,
            cur: String::new(),
            title: String::new(),
        }
    }

    pub fn on_track(&mut self, key: &str, title: &str) {
        if key == self.cur {
            return;
        }
        self.finish();
        self.cur = key.to_string();
        self.title = title.to_string();
        let (start, kept) = self.start_for(key);
        {
            let mut st = state();
            st.meter = Meter::new();
            st.start_db = start as f32;
            st.kept = kept.is_some();
            retarget(&st);
        }
        if self.on {
            if let Some(k) = kept {
                log(&format!(
                    "loud: {title}: cached {:.1} LUFS -> {start:+.1} dB",
                    k.lufs
                ));
            }
        }
    }

    pub fn finish(&mut self) {
        let res = {
            let mut st = state();
            let r = st.meter.integrated();
            st.meter = Meter::new();
            st.kept = false;
            r
        };
        let Some((lufs, secs)) = res else { return };
        if self.cur.is_empty() {
            return;
        }
        if secs >= LOG_S {
            log(&format!(
                "loud: {}: {lufs:.1} LUFS over {secs:.0} s",
                self.title
            ));
        }
        let better = self
            .kept
            .get(&self.cur)
            .map_or(self.kept.len() < KEEP_MAX, |k| secs >= k.secs);
        if secs >= KEEP_S && better {
            self.kept.insert(self.cur.clone(), Kept { lufs, secs });
            self.save();
        }
    }

    fn save(&self) {
        if let Err(e) = save(&self.path, &self.kept) {
            log(&format!("loud: cannot save {}: {e}", self.path.display()));
        }
    }

    fn start_for(&self, key: &str) -> (f64, Option<Kept>) {
        if let Some(&k) = self.kept.get(key) {
            return ((self.target - k.lufs).clamp(MAX_CUT, MAX_BOOST), Some(k));
        }
        let med = median(self.kept.values().map(|v| v.lufs))
            .map_or(0.0, |m| (self.target - m).clamp(MAX_CUT, 0.0));
        (med, None)
    }
}

fn median(v: impl Iterator<Item = f64>) -> Option<f64> {
    let mut v: Vec<f64> = v.collect();
    if v.is_empty() {
        return None;
    }
    v.sort_by(|a, b| a.total_cmp(b));
    Some(v[v.len() / 2])
}

fn parse(t: &str) -> HashMap<String, Kept> {
    let mut m = HashMap::new();
    for line in t.lines() {
        if line.starts_with('#') {
            continue;
        }
        let mut it = line.splitn(4, '\t');
        let (Some(l), Some(s), Some(_src), Some(k)) = (it.next(), it.next(), it.next(), it.next())
        else {
            continue;
        };
        let (Ok(lufs), Ok(secs)) = (l.parse::<f64>(), s.parse::<f64>()) else {
            continue;
        };
        let better = m
            .get(k)
            .map_or(m.len() < KEEP_MAX, |old: &Kept| secs >= old.secs);
        if (GATE..=10.0).contains(&lufs) && secs.is_finite() && secs > 0.0 && !k.is_empty() && better
        {
            m.insert(k.to_string(), Kept { lufs, secs });
        }
    }
    m
}

fn render(m: &HashMap<String, Kept>) -> String {
    let mut v: Vec<_> = m.iter().collect();
    v.sort_by(|a, b| a.0.cmp(b.0));
    let mut out = String::from(
        "# vk_radio: measured loudness of VK Music tracks (LUFS, seconds, source, title, artist, album).\n",
    );
    for (k, e) in v {
        out.push_str(&format!("{:.2}\t{:.1}\tlive\t{k}\n", e.lufs, e.secs));
    }
    out
}

fn save(path: &Path, m: &HashMap<String, Kept>) -> std::io::Result<()> {
    let tmp = path.with_extension("txt.tmp");
    std::fs::write(&tmp, render(m))?;
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(m: &mut Meter, amp: f32, secs: f64) {
        let n = (48000.0 * secs) as usize;
        let mut d = Vec::with_capacity(n * 2);
        for i in 0..n {
            let s = amp * (2.0 * std::f64::consts::PI * 997.0 * i as f64 / 48000.0).sin() as f32;
            d.push(s);
            d.push(s);
        }
        for c in d.chunks(960) {
            m.push(c, 1.0);
        }
    }

    #[test]
    fn meter_reads_bs1770() {
        let mut m = Meter::new();
        sine(&mut m, 0.1, 10.0);
        let (l, s) = m.integrated().unwrap();
        assert!((l + 20.0).abs() < 0.1, "{l}");
        assert!((s - 9.7).abs() < 0.2, "{s}");
        assert_eq!(Meter::new().integrated(), None);
    }
}
