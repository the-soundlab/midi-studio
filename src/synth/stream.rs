//! Nachladen von Samples im Hintergrund – nur so weit, wie gerade gespielt wird.
//!
//! Ohne „Vorladen in den RAM“ bleibt von jedem Sample nur der Anfang dauerhaft im Speicher
//! (`HEAD_FRAMES`). Schlägt eine Stimme ein Sample an, entpacken einige Hintergrund-Threads
//! es Stück für Stück in einen wachsenden Puffer, den die Stimme bereits liest, aber nur ein
//! Stück weiter (`AHEAD_FRAMES`), als die Stimmen gerade spielen (`Wave::want`). Ein kurzer
//! Ton aus einem langen Klaviersample belegt so nur dessen Anfang, nicht das ganze Sample.
//! Mehrere Aufträge wechseln sich ab, damit jede neue Note sofort ihr erstes Stück bekommt.
//! Puffer, die keine Stimme mehr hält, gibt der Aufräumer nach `KEEP_MS` frei; liegen mehr als
//! `BUDGET` Bytes im Speicher, schon früher, die am längsten unbenutzten zuerst.
//!
//! SF2-Samples (ohne Vorladen) kommen genauso in den Speicher und wieder heraus; sie werden
//! nur gelesen statt entpackt. Vor dem Abspielen eines Lieds lädt `prepare` nur die Anfänge.

use super::model::{Grow, GrowData, LazySource, Pcm, PcmData, Wave, SHORT_PART};
use super::pcm::{Chunk, Decoder};
use std::collections::VecDeque;
use std::fs::File;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError, Weak};
use std::time::{Duration, Instant};

/// Frames, die von jedem nachgeladenen Sample dauerhaft im Speicher bleiben (0,19 s bei 44,1 kHz)
pub const HEAD_FRAMES: usize = 8192;
/// So viele Frames über die Stelle der Stimmen hinaus wird geladen (1,5 s bei 44,1 kHz)
pub const AHEAD_FRAMES: usize = 65536;
/// Frames je Arbeitsschritt eines Ladeauftrags
const STEP_FRAMES: usize = 32768;
/// Der erste Schritt ist kürzer: viele neue Noten auf einmal bekommen so schneller ihr
/// erstes Stück nach dem Anfang
const FIRST_STEP_FRAMES: usize = 2 * HEAD_FRAMES;
/// So lange bleibt ein Puffer nach dem letzten Erklingen im Speicher
const KEEP_MS: u64 = 20_000;
/// Darüber werden unbenutzte Puffer früher freigegeben, die ältesten zuerst …
const BUDGET: usize = 512 << 20;
/// … aber nicht gleich nach dem Anschlag (die Stimme spielt vielleicht noch den Anfang)
const MIN_KEEP_MS: u64 = 2_000;
/// Abstand der Aufräumrunden; kurz nach einem neu angelegten Puffer schneller
const CLEAN_EVERY_MS: u64 = 2_000;
const CLEAN_AFTER_NEW_MS: u64 = 150;
/// So oft sehen die Threads nach, ob angehaltene Aufträge weiterlaufen sollen
const POLL_MS: u64 = 10;

/// Wie oft eine Stimme auf nachgeladene Daten warten musste (Aussetzer)
static STALLS: AtomicU64 = AtomicU64::new(0);

pub fn note_stall() {
    STALLS.fetch_add(1, Ordering::Relaxed);
}

#[allow(dead_code)]
pub fn stalls() -> u64 {
    STALLS.load(Ordering::Relaxed)
}

/// Millisekunden seit Programmstart (für „zuletzt erklungen“)
pub fn now_ms() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

enum Source {
    /// Sampledatei (SFZ), wird entpackt
    Dec(Decoder),
    /// Abschnitt einer SF2-Datei (16 Bit mono), wird gelesen
    Part { file: Arc<File>, offset: u64, len: usize },
}

/// Ein Ladeauftrag. Er hält weder die Wellenform noch den Puffer fest: Gibt der Aufräumer
/// den Puffer frei, endet der Auftrag von selbst.
struct Job {
    wave: Weak<Wave>,
    pcm: Weak<Pcm>,
    src: Source,
    /// Bisher geladene Frames
    frames: usize,
}

enum State {
    /// Puffer freigegeben oder SoundFont entladen
    Gone,
    /// Stimmen brauchen bald mehr
    Wanted,
    /// Weit genug geladen
    Ahead,
}

impl Job {
    fn state(&self) -> State {
        if self.pcm.strong_count() == 0 {
            return State::Gone;
        }
        match self.wave.upgrade() {
            None => State::Gone,
            Some(w) if self.frames < w.wanted() => State::Wanted,
            Some(_) => State::Ahead,
        }
    }
}

#[derive(Default)]
struct Queue {
    /// Neue Aufträge (haben Vorrang: die Note wartet auf ihr erstes Stück)
    new: VecDeque<Arc<Wave>>,
    /// Laufende Aufträge, reihum je ein Stück
    running: VecDeque<Job>,
    /// Angehaltene Aufträge: so weit geladen, wie die Stimmen es gerade brauchen
    parked: Vec<Job>,
}

struct Shared {
    q: Mutex<Queue>,
    cv: Condvar,
    /// Alle Wellenformen, deren Puffer gerade im Speicher liegt
    registry: Mutex<Vec<Arc<Wave>>>,
    last_clean: AtomicU64,
}

/// Arbeitspuffer für ein Stück (je Thread)
struct Bufs {
    i16: Chunk,
    f32: Chunk,
    raw: Vec<i16>,
}

impl Bufs {
    fn new() -> Bufs {
        Bufs { i16: Chunk::I16(Vec::new()), f32: Chunk::F32(Vec::new()), raw: Vec::new() }
    }
}

fn shared() -> &'static Shared {
    static S: OnceLock<Shared> = OnceLock::new();
    let mut fresh = false;
    let s = S.get_or_init(|| {
        fresh = true;
        Shared { q: Mutex::new(Queue::default()), cv: Condvar::new(), registry: Mutex::new(Vec::new()), last_clean: AtomicU64::new(0) }
    });
    if fresh {
        let n = (std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4) / 3).clamp(2, 6);
        for i in 0..n {
            let _ = std::thread::Builder::new().name(format!("sample-stream-{i}")).spawn(worker);
        }
    }
    s
}

/// Startet die Hintergrund-Threads (einmal beim Anlegen eines Synthesizers, nicht erst im Audio-Thread)
pub fn init() {
    let _ = shared();
}

/// Neuer Ladeauftrag; blockiert nie. `false`, wenn die Warteschlange gerade belegt war.
pub fn enqueue(w: Arc<Wave>) -> bool {
    let s = shared();
    let Ok(mut q) = s.q.try_lock() else { return false };
    q.new.push_back(w);
    drop(q);
    s.cv.notify_one();
    true
}

/// Lädt das ganze Sample sofort in diesem Thread (Offline-Rendern)
pub fn load_now(w: &Arc<Wave>) {
    let mut bufs = Bufs::new();
    if let Some(mut job) = start(w) {
        while step(&mut job, &mut bufs) {}
    }
}

/// Angehaltene Aufträge, die wieder gebraucht werden, weiterlaufen lassen; erledigte entfernen.
/// `true`, wenn einer weiterläuft.
fn wake(q: &mut Queue) -> bool {
    let mut woke = false;
    let mut i = 0;
    while i < q.parked.len() {
        match q.parked[i].state() {
            State::Ahead => i += 1,
            State::Gone => {
                q.parked.swap_remove(i);
            }
            State::Wanted => {
                let j = q.parked.swap_remove(i);
                q.running.push_back(j);
                woke = true;
            }
        }
    }
    woke
}

fn worker() {
    let s = shared();
    let mut bufs = Bufs::new();
    enum Task {
        Start(Arc<Wave>),
        Step(Job),
        Idle,
    }
    loop {
        let task = {
            let mut q = s.q.lock().unwrap_or_else(PoisonError::into_inner);
            loop {
                if let Some(w) = q.new.pop_front() {
                    break Task::Start(w);
                }
                if let Some(j) = q.running.pop_front() {
                    break Task::Step(j);
                }
                if wake(&mut q) {
                    continue;
                }
                let wait = Duration::from_millis(if q.parked.is_empty() { 1000 } else { POLL_MS });
                let (g, t) = s.cv.wait_timeout(q, wait).unwrap_or_else(PoisonError::into_inner);
                q = g;
                if t.timed_out() && q.new.is_empty() && q.running.is_empty() {
                    break Task::Idle;
                }
            }
        };
        let started = matches!(task, Task::Start(_));
        let job = match task {
            Task::Start(w) => start(&w),
            Task::Step(j) => Some(j),
            Task::Idle => None,
        };
        if let Some(mut j) = job {
            if step(&mut j, &mut bufs) {
                let mut q = s.q.lock().unwrap_or_else(PoisonError::into_inner);
                match j.state() {
                    State::Wanted => q.running.push_back(j),
                    State::Ahead => q.parked.push(j),
                    State::Gone => {}
                }
            }
        }
        // Höchstens ein Thread räumt auf: alle paar Sekunden, und bald nach jedem neuen
        // Puffer (damit der Speicher auch bei schnellem Spiel im Rahmen bleibt)
        let now = now_ms();
        let last = s.last_clean.load(Ordering::Relaxed);
        let every = if started { CLEAN_AFTER_NEW_MS } else { CLEAN_EVERY_MS };
        if now.saturating_sub(last) >= every && s.last_clean.compare_exchange(last, now, Ordering::AcqRel, Ordering::Relaxed).is_ok() {
            clean();
        }
    }
}

/// Öffnet die Quelle, legt den Puffer für das ganze Sample an (nur reserviert) und stellt ihn bereit
fn start(w: &Arc<Wave>) -> Option<Job> {
    if w.pcm.get().is_some() {
        return None;
    }
    let fail = || {
        w.failed.store(true, Ordering::Relaxed);
        None
    };
    let (channels, rate, total, float, src) = match w.lazy.as_ref()? {
        LazySource::Part { file, offset, len } => {
            if *len <= SHORT_PART {
                // Kurz: gleich ganz und auf Dauer
                let Ok(p) = super::pcm::load_part(file, *offset, *len) else { return fail() };
                let _ = w.pcm.set(Arc::new(p));
                return None;
            }
            (1, 0, *len, false, Source::Part { file: file.clone(), offset: *offset, len: *len })
        }
        LazySource::File(path) => {
            let Ok(dec) = Decoder::open(path) else { return fail() };
            // Unsinnige Längenangabe (über 6 Stunden): lieber gar nicht als den Speicher sprengen
            if dec.total.is_some_and(|t| t > 1 << 30) {
                return fail();
            }
            let Some(total) = dec.total.filter(|&t| t > 0) else {
                // Länge unbekannt: in einem Zug laden
                let Ok(p) = super::pcm::load_file(path) else { return fail() };
                w.set_total(p.frames());
                w.touch();
                w.install_full(Arc::new(p));
                register(w);
                return None;
            };
            (dec.channels, dec.rate, total, dec.float, Source::Dec(dec))
        }
    };
    let cap = total * channels;
    let data = if float { Grow::new(cap).map(GrowData::F32) } else { Grow::new(cap).map(GrowData::I16) };
    let Some(data) = data else { return fail() };
    let pcm = Arc::new(Pcm { channels, rate, data: PcmData::Growing(data) });
    if !w.has_head() {
        w.set_total(total);
    }
    w.touch();
    w.install_full(pcm.clone());
    register(w);
    Some(Job { wave: Arc::downgrade(w), pcm: Arc::downgrade(&pcm), src, frames: 0 })
}

/// Ein Stück weiter laden. `false`, wenn der Auftrag fertig ist (oder nicht mehr gebraucht wird).
fn step(job: &mut Job, bufs: &mut Bufs) -> bool {
    let (Some(wave), Some(pcm)) = (job.wave.upgrade(), job.pcm.upgrade()) else { return false };
    let PcmData::Growing(g) = &pcm.data else { return false };
    let step = if job.frames == 0 { FIRST_STEP_FRAMES } else { STEP_FRAMES };
    // Nur dieser Auftrag schreibt in den Puffer
    let (n, ok) = match &mut job.src {
        Source::Dec(dec) => {
            let chunk = if dec.float { &mut bufs.f32 } else { &mut bufs.i16 };
            let n = dec.read(step, chunk).unwrap_or(0);
            let ok = n == 0
                || match (g, &*chunk) {
                    (GrowData::I16(g), Chunk::I16(c)) => unsafe { g.push(c) },
                    (GrowData::F32(g), Chunk::F32(c)) => unsafe { g.push(c) },
                    _ => false,
                };
            if n > 0 && job.frames == 0 && !wave.has_head() {
                // Angeschlagen, bevor der Anfang vorab geladen war: gleich mit eintragen
                let ch = dec.channels;
                let len = HEAD_FRAMES.min(n) * ch;
                let head = match &*chunk {
                    Chunk::I16(c) => Chunk::I16(c[..len].to_vec()),
                    Chunk::F32(c) => Chunk::F32(c[..len].to_vec()),
                };
                wave.set_head(head.into_pcm(ch, dec.rate), dec.total.unwrap_or(n));
            }
            (n, ok)
        }
        Source::Part { file, offset, len } => {
            let n = step.min(*len - job.frames);
            bufs.raw.resize(n, 0);
            match super::pcm::read_i16(file, *offset + job.frames as u64 * 2, &mut bufs.raw[..n]) {
                Ok(got) => {
                    // Fehlt am Dateiende etwas, bleibt der Rest still
                    bufs.raw[got..n].fill(0);
                    if n > 0 && job.frames == 0 && !wave.has_head() {
                        let head = bufs.raw[..HEAD_FRAMES.min(n)].to_vec();
                        wave.set_head(Pcm { channels: 1, rate: 0, data: PcmData::I16(head) }, *len);
                    }
                    let ok = match g {
                        GrowData::I16(g) => unsafe { g.push(&bufs.raw[..n]) },
                        GrowData::F32(_) => false,
                    };
                    (n, ok)
                }
                Err(_) => (0, true),
            }
        }
    };
    job.frames += n;
    let full = match g {
        GrowData::I16(g) => g.is_full(),
        GrowData::F32(g) => g.is_full(),
    };
    if n == 0 || full || !ok {
        // Fertig (oder Lese- oder Speicherfehler): Stimmen spielen bis zum Geladenen und enden dort
        match g {
            GrowData::I16(g) => g.finish(),
            GrowData::F32(g) => g.finish(),
        }
        return false;
    }
    true
}

fn register(w: &Arc<Wave>) {
    let s = shared();
    s.registry.lock().unwrap_or_else(PoisonError::into_inner).push(w.clone());
}

/// Gibt Puffer frei, die keine Stimme mehr hält: nach `KEEP_MS` ohne Erklingen, oder früher
/// (die ältesten zuerst), solange mehr als `BUDGET` im Speicher liegt
fn clean() {
    clean_at(now_ms());
}

fn clean_at(now: u64) {
    let s = shared();
    let mut reg = s.registry.lock().unwrap_or_else(PoisonError::into_inner);
    // (Index, zuletzt erklungen, Bytes, in Gebrauch)
    let mut entries: Vec<(usize, u64, usize, bool)> =
        reg.iter().enumerate().filter_map(|(i, w)| w.full_state().map(|(b, busy)| (i, w.last_used(), b, busy))).collect();
    let mut total: usize = entries.iter().map(|e| e.2).sum();
    entries.sort_by_key(|e| e.1);
    for (i, last, _, busy) in entries {
        if busy {
            continue;
        }
        // Wellenformen aus nicht mehr geladenen SoundFonts hält nur noch diese Liste
        let orphan = Arc::strong_count(&reg[i]) == 1;
        let idle = now.saturating_sub(last);
        if orphan || idle >= KEEP_MS || (total > BUDGET && idle >= MIN_KEEP_MS) {
            total -= reg[i].evict_full().min(total);
        }
    }
    reg.retain(|w| w.full_state().is_some());
}

/// Belegter Speicher aller Puffer (für Tests und Anzeige)
#[allow(dead_code)]
pub fn resident_bytes() -> usize {
    let s = shared();
    let reg = s.registry.lock().unwrap_or_else(PoisonError::into_inner);
    reg.iter().filter_map(|w| w.full_state()).map(|(b, _)| b).sum()
}

/// Test: aufräumen, als wäre seit dem letzten Erklingen sehr viel Zeit vergangen
#[cfg(test)]
pub(crate) fn clean_all_unused() {
    clean_at(u64::MAX / 2);
}
