//! Holt die Anfänge der Klänge eines Lieds in den Arbeitsspeicher, bevor sie gebraucht werden.
//!
//! Ein Probelauf ohne Klang (`Synth::scout`) ermittelt, welche Samples die Noten des Lieds
//! wirklich treffen und wann das erste Mal. In dieser Reihenfolge laden einige
//! Hintergrund-Threads ihre Anfänge (kurze Samples ganz). Der Player beginnt erst, wenn die
//! nächsten Sekunden bereit sind (`ready_until`), statt mit Rucklern und verspäteten Noten
//! loszuspielen. Den Rest eines Samples lädt `stream` erst beim Spielen, und nur so weit, wie
//! die Stimmen kommen; nichts wird für das ganze Lied festgehalten.

use super::fontset::FontSet;
use super::model::Wave;
use super::Synth;
use crate::midifile::{Timeline, TlKind};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

/// Lade-Threads: wenige mit niedriger Priorität, damit Wiedergabe und Oberfläche flüssig bleiben
const WORKERS: usize = 3;

struct Inner {
    cancel: AtomicBool,
    /// Bis zu dieser Stelle im Lied (Sekunden, f64 als Bits) ist alles geladen
    ready: AtomicU64,
    done: AtomicUsize,
    total: AtomicUsize,
}

impl Inner {
    fn set_ready(&self, t: f64) {
        self.ready.store(t.to_bits(), Ordering::Release);
    }

    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
}

/// Vorbereitung eines Lieds. Beim Verwerfen bricht sie ab.
pub struct Prep(Arc<Inner>);

impl Prep {
    /// Beginnt im Hintergrund. Mit `gate` meldet `ready_until` erst nach und nach den Stand;
    /// ohne (nach einer Bearbeitung, fast alles ist schon da) hält nichts die Wiedergabe auf.
    pub fn start(fonts: Arc<FontSet>, tl: Arc<Timeline>, transpose: i32, gate: bool) -> Prep {
        let inner = Arc::new(Inner {
            cancel: AtomicBool::new(false),
            ready: AtomicU64::new(if gate { 0f64 } else { f64::INFINITY }.to_bits()),
            done: AtomicUsize::new(0),
            total: AtomicUsize::new(0),
        });
        let i = inner.clone();
        let spawned = std::thread::Builder::new().name("song-prepare".into()).spawn(move || run(&i, fonts, &tl, transpose, gate));
        if spawned.is_err() {
            inner.set_ready(f64::INFINITY);
        }
        Prep(inner)
    }

    /// Bis zu dieser Stelle im Lied (Sekunden) sind alle Klänge da; unendlich = alles geladen
    pub fn ready_until(&self) -> f64 {
        f64::from_bits(self.0.ready.load(Ordering::Acquire))
    }

    /// (geladene, benötigte) Samples
    pub fn progress(&self) -> (usize, usize) {
        (self.0.done.load(Ordering::Relaxed), self.0.total.load(Ordering::Relaxed))
    }
}

impl Drop for Prep {
    fn drop(&mut self) {
        self.0.cancel.store(true, Ordering::Relaxed);
    }
}

/// Welche Samples das Lied braucht: (Zeit der ersten Note, Sample), nach Zeit geordnet
pub fn needs(fonts: Arc<FontSet>, tl: &Timeline, transpose: i32, cancelled: impl Fn() -> bool) -> Vec<(f64, Arc<Wave>)> {
    let mut s = Synth::scout(fonts);
    let mut out = Vec::new();
    for (n, e) in tl.events.iter().enumerate() {
        if n % 4096 == 0 && cancelled() {
            break;
        }
        match &e.kind {
            TlKind::Short(d, len) => match d[0] & 0xF0 {
                0x90 if d[2] > 0 => {
                    // Wie `Sequencer::shift`: Schlagzeug wird nicht transponiert
                    let key = if d[0] & 0x0F == 9 { d[1] } else { (d[1] as i32 + transpose).clamp(0, 127) as u8 };
                    s.midi(&[d[0], key, d[2]]);
                }
                0xB0 | 0xC0 => s.midi(&d[..1 + *len as usize]),
                _ => continue,
            },
            TlKind::SysEx(i) => s.midi(tl.sysex(*i)),
            _ => continue,
        }
        out.extend(s.take_scouted().into_iter().map(|w| (e.time, w)));
    }
    out
}

fn run(inner: &Arc<Inner>, fonts: Arc<FontSet>, tl: &Timeline, transpose: i32, gate: bool) {
    let list = needs(fonts, tl, transpose, || inner.cancelled());
    if inner.cancelled() {
        return; // inzwischen verworfen
    }
    inner.total.store(list.len(), Ordering::Relaxed);
    if gate {
        inner.set_ready(list.first().map_or(f64::INFINITY, |n| n.0));
    }
    let loaded: Vec<AtomicBool> = list.iter().map(|_| AtomicBool::new(false)).collect();
    let next = AtomicUsize::new(0);
    // Erstes noch fehlendes Sample
    let front = Mutex::new(0usize);
    let work = || loop {
        let i = next.fetch_add(1, Ordering::Relaxed);
        let Some((_, w)) = list.get(i) else { break };
        if inner.cancelled() {
            break;
        }
        // Fehlt eine Datei, geht es ohne diesen Klang weiter
        w.prepare(|| inner.cancelled());
        loaded[i].store(true, Ordering::Release);
        inner.done.fetch_add(1, Ordering::Relaxed);
        let mut f = front.lock().unwrap_or_else(PoisonError::into_inner);
        while *f < list.len() && loaded[*f].load(Ordering::Acquire) {
            *f += 1;
        }
        if gate {
            inner.set_ready(list.get(*f).map_or(f64::INFINITY, |n| n.0));
        }
    };
    std::thread::scope(|s| {
        for _ in 0..WORKERS.min(list.len()) {
            s.spawn(|| {
                unsafe {
                    use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};
                    SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
                }
                work();
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::midifile::TlEvent;
    use crate::synth::fontset::SoundFontEntry;
    use crate::synth::{model::g, stream};
    use crate::testutil::{write_sf2, Sf2Zone};

    fn sine(frames: usize, period: f32) -> Vec<i16> {
        (0..frames).map(|i| (12000.0 * (i as f32 * std::f32::consts::TAU / period).sin()) as i16).collect()
    }

    /// Bank 0 Programm 0: Taste 0–59 Sample 0, 60–127 Sample 1; Programm 5: Sample 2;
    /// Schlagzeug: Sample 3
    fn font(name: &str, preload: bool) -> Arc<FontSet> {
        let dir = crate::testutil::test_dir(&format!("prepare-{name}"));
        let zone = |sample, lo, hi| Sf2Zone { sample, keys: (lo, hi), gens: vec![(g::SAMPLE_MODES as u16, 1)] };
        let samples: Vec<Vec<i16>> = [100.0, 50.0, 25.0, 10.0].iter().map(|p| sine(44_000, *p)).collect();
        write_sf2(
            &dir.join("test.sf2"),
            &samples,
            &[(0, 0, vec![zone(0, 0, 59), zone(1, 60, 127)]), (0, 5, vec![zone(2, 0, 127)]), (128, 0, vec![zone(3, 0, 127)])],
        );
        let entry = SoundFontEntry { preload, ..SoundFontEntry::new(dir.join("test.sf2")) };
        let set = FontSet::load(&[entry], |_, _, _| {});
        assert!(set.errors.is_empty(), "{:?}", set.errors);
        Arc::new(set)
    }

    fn song(events: &[(f64, [u8; 3])]) -> Arc<Timeline> {
        let events = events
            .iter()
            .map(|&(time, d)| TlEvent { time, track: 0, kind: TlKind::Short(d, if d[0] & 0xF0 == 0xC0 { 1 } else { 2 }) })
            .collect();
        Arc::new(Timeline { events, duration: 10.0, tempo_map: vec![(0, 0.0, 500_000)], ppq: 480, smpte: false, track_count: 1, parts: Default::default(), meter: Vec::new(), sysex: Vec::new(), lyrics: Vec::new() })
    }

    fn wave(fonts: &FontSet, bank: u16, program: u8, zone: usize) -> Arc<Wave> {
        fonts.find(bank, program).unwrap().preset().regions[zone].wave.clone()
    }

    fn wait_until(what: &str, mut f: impl FnMut() -> bool) {
        let t0 = std::time::Instant::now();
        while !f() {
            assert!(t0.elapsed().as_secs() < 20, "Zeitüberschreitung: {what}");
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    #[test]
    fn finds_exactly_the_samples_of_the_song() {
        let fonts = font("needs", false);
        let tl = song(&[(0.5, [0x90, 64, 100]), (1.0, [0x90, 70, 90]), (2.0, [0xC0, 5, 0]), (3.0, [0x90, 40, 90]), (4.0, [0x99, 40, 90]), (5.0, [0x89, 40, 0])]);
        let n = needs(fonts.clone(), &tl, 0, || false);
        let want = [(0.5, wave(&fonts, 0, 0, 1)), (3.0, wave(&fonts, 0, 5, 0)), (4.0, wave(&fonts, 128, 0, 0))];
        assert_eq!(n.len(), 3, "jedes Sample einmal, das ungenutzte gar nicht");
        for (a, b) in n.iter().zip(&want) {
            assert!(a.0 == b.0 && Arc::ptr_eq(&a.1, &b.1), "Zeit {} statt {}", a.0, b.0);
        }
        // Eine Oktave tiefer trifft die erste Note das andere Sample
        assert!(Arc::ptr_eq(&needs(fonts.clone(), &tl, -12, || false)[0].1, &wave(&fonts, 0, 0, 0)));
        assert!(wave(&fonts, 0, 0, 1).playable().is_none(), "der Probelauf lädt nichts");
    }

    #[test]
    fn a_song_loads_only_the_starts_and_holds_nothing() {
        let fonts = font("heads", false);
        let used = wave(&fonts, 0, 0, 1);
        let p = Prep::start(fonts.clone(), song(&[(0.0, [0x90, 64, 100])]), 0, true);
        wait_until("bereit", || p.ready_until().is_infinite());
        assert_eq!(p.progress(), (1, 1));
        assert!(used.playable().is_some_and(|p| p.more), "nur der Anfang ist da");
        assert_eq!(used.loaded_frames(), 0, "vom Rest noch nichts");
        assert!(wave(&fonts, 0, 0, 0).playable().is_none(), "Ungenutztes bleibt auf der Platte");
        // Gespielt: das ganze Sample kommt, wird aber freigegeben, obwohl das Lied noch geladen ist
        assert!(used.wait_full().is_some());
        assert!(used.full_state().is_some());
        stream::clean_all_unused();
        assert!(used.full_state().is_none(), "nichts bleibt für das ganze Lied festgehalten");
        assert!(used.playable().is_some(), "der Anfang bleibt");
        drop(p);
    }

    #[test]
    fn missing_sample_holds_the_song_back() {
        let fonts = font("gate", false);
        // Das Sample der Note bei 2 s „lädt gerade jemand anderes“ und wird nicht fertig
        let late = wave(&fonts, 0, 5, 0);
        late.loading.store(true, Ordering::SeqCst);
        late.requested.store(true, Ordering::SeqCst);
        let p = Prep::start(fonts.clone(), song(&[(0.0, [0x90, 64, 100]), (1.0, [0xC0, 5, 0]), (2.0, [0x90, 40, 90])]), 0, true);
        wait_until("Anfang geladen", || p.ready_until() == 2.0);
        late.loading.store(false, Ordering::SeqCst);
        late.requested.store(false, Ordering::SeqCst);
        wait_until("Rest geladen", || p.ready_until().is_infinite());
    }

    /// SF2 ohne Vorladen klingt genau wie mit
    #[test]
    fn loaded_on_demand_sounds_like_preloaded() {
        let render = |preload: bool| {
            let mut s = Synth::new(48000.0, font(&format!("demand-{preload}"), preload));
            s.set_blocking_load(true);
            for (key, vel) in [(40, 100), (64, 30), (90, 127)] {
                s.midi(&[0x90, key, vel]);
            }
            s.midi(&[0x99, 50, 80]);
            let (mut l, mut r) = (vec![0f32; 48000], vec![0f32; 48000]);
            s.render(&mut l, &mut r);
            (l, r)
        };
        let (a, b) = (render(false), render(true));
        assert!(a.0.iter().any(|x| x.abs() > 0.01));
        // Die Sampleadressen unterscheiden sich, damit auch die letzte Rundungsstelle
        let diff = a.0.iter().zip(&b.0).chain(a.1.iter().zip(&b.1)).map(|(x, y)| (x - y).abs()).enumerate();
        let (at, worst) = diff.fold((0, 0f32), |m, d| if d.1 > m.1 { d } else { m });
        assert!(worst < 1e-5, "Abweichung {worst} bei Frame {at}");
    }

    /// SF2 ohne Vorladen live: vorab nur der Anfang, der Rest beim Spielen, Klang wie
    /// vorgeladen; danach wird der Rest wieder frei, der Anfang bleibt
    #[test]
    fn sf2_streams_while_playing_and_sounds_like_preloaded() {
        let fonts = font("sf2-live", false);
        let w = wave(&fonts, 0, 0, 1);
        assert!(w.prepare(|| false));
        assert!(w.playable().is_some_and(|p| p.more) && w.loaded_frames() == 0, "vorab nur der Anfang");
        let render = |fonts: Arc<FontSet>, w: Option<&Arc<Wave>>| {
            let mut s = Synth::new(48000.0, fonts);
            s.midi(&[0xB0, 91, 0]);
            s.midi(&[0xB0, 93, 0]);
            s.midi(&[0x90, 64, 100]);
            let mut out = Vec::new();
            for _ in 0..800 {
                if let Some(w) = w {
                    wait_until("Vorsprung geladen", || w.loaded_frames() >= w.wanted().min(44_000));
                }
                let (mut l, mut r) = ([0f32; 64], [0f32; 64]);
                s.render(&mut l, &mut r);
                out.extend(l);
            }
            out
        };
        let live = render(fonts.clone(), Some(&w));
        let pre = render(font("sf2-live-pre", true), None);
        let peak = pre.iter().fold(0f32, |m, x| m.max(x.abs()));
        let diff = live.iter().zip(&pre).map(|(a, b)| (a - b).abs()).fold(0f32, f32::max);
        assert!(peak > 0.01 && diff < 1e-5, "Abweichung {diff} bei Spitze {peak}");
        stream::clean_all_unused();
        assert!(w.full_state().is_none() && w.playable().is_some_and(|p| p.more), "Rest frei, Anfang bleibt");
    }

    /// Eine Liednote, deren Sample zu spät kommt, steigt im Takt ein statt verspätet zu beginnen
    #[test]
    fn late_song_note_joins_in_time() {
        let run = |delay_blocks: usize| {
            let fonts = font(&format!("late-{delay_blocks}"), false);
            let w = wave(&fonts, 0, 0, 1);
            if delay_blocks > 0 {
                w.loading.store(true, Ordering::SeqCst);
                w.requested.store(true, Ordering::SeqCst);
            } else {
                assert!(w.prepare(|| false) && w.wait_full().is_some());
            }
            let mut s = Synth::new(48000.0, fonts);
            s.midi(&[0xB0, 91, 0]);
            s.midi(&[0xB0, 93, 0]);
            s.midi(&[0x90, 69, 100]);
            let mut out = Vec::new();
            for b in 0..400 {
                if b > 0 && b == delay_blocks {
                    w.loading.store(false, Ordering::SeqCst);
                    w.requested.store(false, Ordering::SeqCst);
                    assert!(w.prepare(|| false) && w.wait_full().is_some());
                }
                let (mut l, mut r) = ([0f32; 64], [0f32; 64]);
                s.render(&mut l, &mut r);
                out.extend(l);
            }
            out
        };
        let (on_time, late) = (run(0), run(150));
        assert!(late[..150 * 64].iter().all(|&x| x == 0.0));
        let peak = on_time.iter().fold(0f32, |m, x| m.max(x.abs()));
        let diff = on_time[152 * 64..].iter().zip(&late[152 * 64..]).map(|(a, b)| (a - b).abs()).fold(0f32, f32::max);
        assert!(peak > 0.01 && diff < peak * 0.01, "danach genau im Takt: Abweichung {diff} bei Spitze {peak}");
    }

    /// Speichermessung mit echten SoundFonts und Liedern (nur auf Wunsch). Spielt die Lieder
    /// nacheinander wie der Player – vorbereiten, dann in Echtzeit rechnen (ohne Klangausgabe),
    /// dann zum nächsten wechseln – und meldet, wie viel Speicher belegt ist.
    /// `MIDISTUDIO_MEM_SETTINGS=<settings.json>` (wird nur gelesen), `MIDISTUDIO_MEM_MIDI=<a.mid;b.mid>`,
    /// `MIDISTUDIO_MEM_SECS=<Sekunden je Lied>`, dann `--ignored memory_report --nocapture`
    #[test]
    #[ignore]
    fn memory_report() {
        use std::path::Path;
        use std::time::{Duration, Instant};
        let (Ok(set), Ok(midis)) = (std::env::var("MIDISTUDIO_MEM_SETTINGS"), std::env::var("MIDISTUDIO_MEM_MIDI")) else {
            return;
        };
        let secs: f64 = std::env::var("MIDISTUDIO_MEM_SECS").ok().and_then(|s| s.parse().ok()).unwrap_or(30.0);
        let text = std::fs::read_to_string(&set).unwrap();
        let s: crate::settings::Settings = serde_json::from_str(text.trim_start_matches('\u{feff}')).unwrap();
        #[repr(C)]
        #[derive(Default)]
        struct Counters {
            cb: u32,
            faults: u32,
            peak_ws: usize,
            ws: usize,
            pool: [usize; 4],
            pagefile: usize,
            peak_pagefile: usize,
            private: usize,
        }
        #[link(name = "kernel32")]
        extern "system" {
            fn GetCurrentProcess() -> isize;
            fn K32GetProcessMemoryInfo(process: isize, counters: *mut Counters, cb: u32) -> i32;
        }
        // (privat, Arbeitssatz) in MB
        let mem = || {
            let mut c = Counters { cb: std::mem::size_of::<Counters>() as u32, ..Default::default() };
            unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) };
            (c.private >> 20, c.ws >> 20)
        };
        let buf = || stream::resident_bytes() >> 20;
        println!("Start: privat {} MB, Arbeitssatz {} MB", mem().0, mem().1);
        let fonts = Arc::new(FontSet::load(&s.soundfonts, |_, _, _| {}));
        println!("{} SoundFonts eingelesen: privat {} MB, Arbeitssatz {} MB", fonts.fonts.len(), mem().0, mem().1);
        let o = &s.synth;
        let sr = if (22050..=192000).contains(&o.output_rate) { o.output_rate as f32 } else { 48000.0 };
        let (mut peak_all, mut stalls_all) = (0usize, 0u64);
        for m in midis.split(';').filter(|m| !m.is_empty()) {
            let song = crate::midifile::Song::load(Path::new(m)).unwrap();
            let tl = Arc::new(Timeline::build(&song));
            let t0 = Instant::now();
            let prep = Prep::start(fonts.clone(), tl.clone(), 0, true);
            let dense = std::env::var_os("MIDISTUDIO_MEM_DENSE").is_some();
            // Mitten im Lied: warten, bis alle Anfänge da sind
            let ready = if dense { f64::INFINITY } else { 5.0f64.min(tl.duration) };
            while prep.ready_until() < ready && t0.elapsed().as_secs() < 120 {
                std::thread::sleep(Duration::from_millis(20));
            }
            let name = Path::new(m).file_name().unwrap().to_string_lossy().into_owned();
            println!("--- {name}: bereit nach {:.1} s, Anfänge {:?}, privat {} MB, Puffer {} MB", t0.elapsed().as_secs_f64(), prep.progress(), mem().0, buf());
            let mut synth = Synth::new(sr, fonts.clone());
            synth.set_fx(o.fx());
            synth.set_max_voices(o.voices as usize);
            synth.set_black_midi(o.black());
            synth.set_interpolation(o.interp());
            synth.set_cpu_limit(o.cpu_limit.min(100) as u8);
            // Mit MIDISTUDIO_MEM_DENSE ab der dichtesten Stelle (die meisten Anschläge in `secs`)
            let from = if dense {
                let ons: Vec<f64> = tl.events.iter().filter(|e| matches!(&e.kind, TlKind::Short(d, _) if d[0] & 0xF0 == 0x90 && d[2] > 0)).map(|e| e.time).collect();
                let (mut best, mut at, mut j) = (0usize, 0f64, 0usize);
                for (i, &t) in ons.iter().enumerate() {
                    while ons[j] < t - secs {
                        j += 1;
                    }
                    if i + 1 - j > best {
                        (best, at) = (i + 1 - j, (t - secs).max(0.0));
                    }
                }
                println!("  ab {at:.0} s: {best} Anschläge in {secs} s");
                at
            } else {
                0.0
            };
            let mut ev = 0usize;
            // Bis dorthin nur Regler, Programme und SysEx (keine Noten)
            while ev < tl.events.len() && tl.events[ev].time < from {
                match &tl.events[ev].kind {
                    TlKind::Short(d, len) if !matches!(d[0] & 0xF0, 0x80 | 0x90) => synth.midi(&d[..1 + *len as usize]),
                    TlKind::SysEx(i) => synth.midi(tl.sysex(*i)),
                    _ => {}
                }
                ev += 1;
            }
            let block = 512usize;
            let (mut l, mut r) = (vec![0f32; block], vec![0f32; block]);
            let (mut next, mut peak) = (5.0f64, 0usize);
            let stalls0 = stream::stalls();
            let start = Instant::now();
            let mut b = 0usize;
            loop {
                let t = b as f64 * block as f64 / sr as f64;
                if t >= secs || from + t > tl.duration + 2.0 {
                    break;
                }
                let end = t + block as f64 / sr as f64;
                while ev < tl.events.len() && tl.events[ev].time < from + end {
                    match &tl.events[ev].kind {
                        TlKind::Short(d, len) => synth.midi(&d[..1 + *len as usize]),
                        TlKind::SysEx(i) => synth.midi(tl.sysex(*i)),
                        _ => {}
                    }
                    ev += 1;
                }
                synth.render(&mut l, &mut r);
                b += 1;
                peak = peak.max(mem().0);
                if t >= next {
                    next += 5.0;
                    let lag = start.elapsed().as_secs_f64() - t;
                    println!(
                        "  {t:4.0} s: {} Stimmen, Puffer {} MB, privat {} MB, Arbeitssatz {} MB, Aussetzer {}, Verzug {lag:.1} s",
                        synth.active_voices(),
                        buf(),
                        mem().0,
                        mem().1,
                        stream::stalls() - stalls0
                    );
                }
                // Im Takt der Uhr, wie eine Soundkarte
                if let Some(d) = Duration::from_secs_f64(end).checked_sub(start.elapsed()) {
                    std::thread::sleep(d);
                }
            }
            let stalls = stream::stalls() - stalls0;
            println!("  Lied zu Ende: höchstens privat {peak} MB, Aussetzer {stalls}");
            peak_all = peak_all.max(peak);
            stalls_all += stalls;
            drop(synth);
            drop(prep);
        }
        std::thread::sleep(Duration::from_secs(3));
        println!("3 s nach dem letzten Lied: privat {} MB, Puffer {} MB", mem().0, buf());
        stream::clean_all_unused();
        println!("Alles Unbenutzte freigegeben: privat {} MB, Arbeitssatz {} MB, Puffer {} MB", mem().0, mem().1, buf());
        println!("Gesamt: höchstens privat {peak_all} MB, Aussetzer {stalls_all}");
    }

    /// Leiser Anschlag macht nur leiser, nicht dumpfer (wie BASSMIDI)
    #[test]
    fn soft_notes_keep_their_highs() {
        let level = |vel: u8, key: u8| {
            let mut s = Synth::new(48000.0, font(&format!("soft-{vel}-{key}"), true));
            s.midi(&[0xB0, 91, 0]);
            s.midi(&[0xB0, 93, 0]);
            s.midi(&[0x99, key, vel]);
            let (mut l, mut r) = (vec![0f32; 9600], vec![0f32; 9600]);
            s.render(&mut l, &mut r);
            l[4800..].iter().fold(0f32, |m, x| m.max(x.abs()))
        };
        // Schlagzeug-Sample mit 4,4 kHz: Taste 81 spielt 8,8 kHz, Taste 45 rund 1,1 kHz
        let (high, low) = (level(40, 81) / level(127, 81), level(40, 45) / level(127, 45));
        assert!((high / low - 1.0).abs() < 0.03, "hoch {high}, tief {low}");
    }
}