//! Lautheit eines Lieds nach ITU-R BS.1770 / EBU R128 (LUFS) für den Lautstärkeausgleich.
//!
//! Ein Hintergrund-Thread mit niedriger Priorität rechnet das Lied mit den SoundFonts und
//! Effekten des Players. Bei längeren Liedern genügen mehrere über das ganze Lied verteilte
//! Ausschnitte: das dauert nur Sekunden und braucht wenig Speicher. Ergebnisse merkt sich
//! `lautheit.json`.

use crate::export::RenderOptions;
use crate::midifile::{Song, Timeline};
use crate::sequencer::{self, Sequencer};
use crate::settings::Settings;
use crate::synth::fontset::FontSet;
use crate::synth::Synth;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::sync::Arc;
use std::time::Instant;

/// Ziel: laut genug, aber mit Luft für die Spitzen von MIDI-Musik (sonst griffe der Limiter oft ein)
pub const TARGET_LUFS: f32 = -18.0;
/// Höchstens so viel lauter oder leiser
const MAX_BOOST: f32 = 12.0;
const MAX_CUT: f32 = -24.0;

/// Abtastrate der Messung; darüber liegt kaum noch Lautheit
const RATE: u32 = 32000;
/// Ausschnitte bei Liedern über `WHOLE` Sekunden: Zahl, Länge und ungemessener Vorlauf
const PARTS: usize = 8;
const PART_SECS: f64 = 4.0;
const LEAD_SECS: f64 = 1.5;
const WHOLE: f64 = 45.0;
/// Reihenfolge der Ausschnitte: auch nach wenigen ist das ganze Lied vertreten
const ORDER: [usize; PARTS] = [1, 5, 3, 7, 0, 4, 2, 6];
/// Sehr dichte Lieder: nach so vielen Sekunden Rechenzeit genügt, was gemessen ist
const PATIENCE: f64 = 12.0;
const GIVE_UP: f64 = 30.0;
/// Mehr Stimmen ändern die Lautheit kaum, kosten aber viel Rechenzeit
const MAX_VOICES: usize = 2000;

/// Verstärkung in dB, die ein Lied dieser Lautheit auf das Ziel bringt
pub fn gain_db(lufs: f32) -> f32 {
    (TARGET_LUFS - lufs).clamp(MAX_CUT, MAX_BOOST)
}

// ---------- Messung ----------

#[derive(Clone, Copy)]
struct Filter {
    b: [f64; 3],
    a: [f64; 2],
}

/// K-Bewertung (Kopfeffekt und Hochpass) und Energie je 100 ms, Formeln wie in libebur128
struct Meter {
    k: [Filter; 2],
    state: [[[f64; 2]; 2]; 2],
    len: usize,
    acc: f64,
    count: usize,
    subs: Vec<f64>,
}

impl Meter {
    fn new(fs: f64) -> Meter {
        let (f0, q) = (1681.974450955533, 0.7071752369554196);
        let k = (std::f64::consts::PI * f0 / fs).tan();
        let vh = 10f64.powf(3.999843853973347 / 20.0);
        let vb = vh.powf(0.4996667741545416);
        let d = 1.0 + k / q + k * k;
        let shelf = Filter {
            b: [(vh + vb * k / q + k * k) / d, 2.0 * (k * k - vh) / d, (vh - vb * k / q + k * k) / d],
            a: [2.0 * (k * k - 1.0) / d, (1.0 - k / q + k * k) / d],
        };
        let (f0, q) = (38.13547087602444, 0.5003270373238773);
        let k = (std::f64::consts::PI * f0 / fs).tan();
        let d = 1.0 + k / q + k * k;
        let high = Filter { b: [1.0, -2.0, 1.0], a: [2.0 * (k * k - 1.0) / d, (1.0 - k / q + k * k) / d] };
        Meter { k: [shelf, high], state: Default::default(), len: (fs * 0.1).round() as usize, acc: 0.0, count: 0, subs: Vec::new() }
    }

    fn push(&mut self, l: f32, r: f32, count: bool) {
        for (ch, x) in [l, r].into_iter().enumerate() {
            let mut y = x as f64;
            for (f, z) in self.k.iter().zip(self.state[ch].iter_mut()) {
                let x = y;
                y = f.b[0] * x + z[0];
                z[0] = f.b[1] * x - f.a[0] * y + z[1];
                z[1] = f.b[2] * x - f.a[1] * y;
            }
            self.acc += y * y;
        }
        self.count += 1;
        if self.count == self.len {
            if count {
                self.subs.push(self.acc / self.len as f64);
            }
            (self.acc, self.count) = (0.0, 0);
        }
    }

    /// Integrierte Lautheit mit absolutem (−70 LUFS) und relativem (−10 LU) Gate
    fn integrated(&self) -> Option<f32> {
        let lufs = |z: f64| -0.691 + 10.0 * z.log10();
        let mean = |v: &[f64]| (!v.is_empty()).then(|| v.iter().sum::<f64>() / v.len() as f64);
        let loud: Vec<f64> = self.subs.windows(4).map(|w| w.iter().sum::<f64>() / 4.0).filter(|&z| z > 0.0 && lufs(z) > -70.0).collect();
        let gate = lufs(mean(&loud)?) - 10.0;
        let kept: Vec<f64> = loud.into_iter().filter(|&z| lufs(z) > gate).collect();
        Some(lufs(mean(&kept)?) as f32)
    }
}

/// Misst ein Lied. `stop` wird laufend gefragt; `None`: abgebrochen oder nichts zu hören.
fn measure(tl: &Arc<Timeline>, fonts: Arc<FontSet>, o: &RenderOptions, stop: &mut dyn FnMut() -> bool) -> Option<f32> {
    let dur = tl.duration;
    let parts: Vec<(f64, f64)> = if dur <= WHOLE {
        vec![(0.0, dur + 0.5)]
    } else {
        ORDER.iter().map(|&k| ((k as f64 + 0.5) * dur / PARTS as f64 - PART_SECS / 2.0, PART_SECS)).collect()
    };
    measure_parts(tl, fonts, o, parts, GIVE_UP, stop)
}

fn measure_parts(
    tl: &Arc<Timeline>,
    fonts: Arc<FontSet>,
    o: &RenderOptions,
    parts: Vec<(f64, f64)>,
    give_up: f64,
    stop: &mut dyn FnMut() -> bool,
) -> Option<f32> {
    let mut synth = Synth::new(RATE as f32, fonts);
    synth.set_fx(o.fx);
    synth.set_max_voices(o.voices.min(MAX_VOICES));
    synth.gain = o.gain;
    synth.set_black_midi(o.black);
    synth.set_interpolation(crate::synth::sinc::LINEAR);
    synth.set_note_off_oldest(o.note_off_oldest);
    synth.set_blocking_load(true);
    let mut seq = Sequencer::new(tl.clone());
    let mut meter = Meter::new(RATE as f64);
    const BLOCK: usize = 64;
    let (mut out, mut at, mut offs) = (Vec::new(), Vec::new(), Vec::new());
    let t0 = Instant::now();
    for (from, secs) in parts {
        let start = (from - LEAD_SECS).max(0.0);
        synth.all_sound_off();
        synth.reset_file_fx();
        seq.seek(start, &mut out);
        out.drain(..).for_each(|m| synth.midi(m.bytes()));
        seq.playing = true;
        let lead = ((from - start) * RATE as f64) as usize;
        let total = lead + (secs * RATE as f64) as usize;
        let mut done = 0;
        while done < total {
            if done % (BLOCK * 32) == 0 && (stop() || t0.elapsed().as_secs_f64() > give_up) {
                return None;
            }
            let (mut l, mut r) = ([0f32; BLOCK], [0f32; BLOCK]);
            let mut pos = 0;
            if seq.playing {
                seq.advance_timed(BLOCK as f64 / RATE as f64, &mut out, &mut at);
                sequencer::sample_offsets(&at, RATE as f64, BLOCK, synth.event_groups(), &mut offs);
                for (m, &off) in out.drain(..).zip(offs.iter()) {
                    if off > pos {
                        synth.render(&mut l[pos..off], &mut r[pos..off]);
                        pos = off;
                    }
                    synth.midi(m.bytes());
                }
            }
            synth.render(&mut l[pos..], &mut r[pos..]);
            for (a, b) in l.into_iter().zip(r) {
                let (a, b) = if o.mono { ((a + b) * 0.5, (a + b) * 0.5) } else { (a, b) };
                meter.push(a, b, done >= lead);
            }
            done += BLOCK;
        }
        if t0.elapsed().as_secs_f64() > PATIENCE {
            break;
        }
    }
    meter.integrated()
}

// ---------- Schlüssel und Speicher ----------

/// Was außer dem Lied die Lautheit bestimmt: SoundFonts, Effekte, Verstärkung
pub fn signature(s: &Settings) -> u64 {
    let d = crate::settings::SynthOptions::default();
    let o = crate::settings::SynthOptions {
        voices: d.voices,
        interpolation: d.interpolation,
        bit_depth: d.bit_depth,
        extra_buffer_ms: d.extra_buffer_ms,
        midi_out_delay_ms: d.midi_out_delay_ms,
        output_rate: d.output_rate,
        cpu_limit: d.cpu_limit,
        sync_events: d.sync_events,
        black_rate: d.black_rate,
        ..s.synth.clone()
    };
    // FNV-1a: bleibt über Programmversionen gleich
    let text = serde_json::to_string(&(&s.soundfonts, &o)).unwrap_or_default();
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ b as u64).wrapping_mul(0x0000_0100_0000_01b3))
}

/// Schlüssel der Datei: Pfad, Größe, Änderungszeit (bei ZIP die des Archivs) und Klangeinstellungen
pub fn file_key(path: &Path, sig: u64) -> Option<String> {
    let meta = std::fs::metadata(crate::archive::on_disk(path)).ok()?;
    let secs = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
    Some(format!("{}|{}|{secs}|{sig:016x}|", path.display(), meta.len()))
}

/// Dazu der Inhalt: eine wiederhergestellte Fassung mit Änderungen zählt nicht als die Datei
pub fn song_key(file: &str, tl: &Timeline) -> String {
    format!("{file}{}|{}", tl.events.len(), (tl.duration * 1000.0).round())
}

fn cache_file() -> PathBuf {
    crate::settings::data_dir().join("lautheit.json")
}

pub enum Source {
    Timeline(Arc<Timeline>),
    Path(PathBuf),
}

struct Job {
    file: String,
    source: Source,
    fonts: Arc<FontSet>,
    opts: RenderOptions,
}

struct Reply {
    file: String,
    /// Schlüssel und Lautheit; fehlt bei nicht lesbaren oder stummen Liedern
    result: Option<(String, f32)>,
}

/// Auftraggeber der Messungen mit Zwischenspeicher
pub struct Leveler {
    tx: Sender<Job>,
    rx: Receiver<Reply>,
    cache: HashMap<String, f32>,
    /// Laufende Messung
    busy: Option<String>,
    /// In dieser Sitzung ohne Ergebnis: nicht immer wieder versuchen
    failed: Vec<String>,
}

impl Leveler {
    pub fn new() -> Leveler {
        let (tx, job_rx) = channel();
        let (reply_tx, rx) = channel();
        let _ = std::thread::Builder::new().name("lautheit".into()).spawn(move || worker(job_rx, reply_tx));
        let cache = std::fs::read_to_string(cache_file()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        Leveler { tx, rx, cache, busy: None, failed: Vec::new() }
    }

    pub fn get(&self, song: &str) -> Option<f32> {
        self.cache.get(song).copied()
    }

    /// Ist zu dieser Datei schon etwas bekannt (oder nichts zu holen)?
    pub fn known(&self, file: &str) -> bool {
        self.failed.iter().any(|f| f == file) || self.cache.keys().any(|k| k.starts_with(file))
    }

    pub fn failed(&self, file: &str) -> bool {
        self.failed.iter().any(|f| f == file)
    }

    pub fn busy(&self) -> bool {
        self.busy.is_some()
    }

    /// Messung beginnen; eine andere laufende wird dafür abgebrochen
    pub fn request(&mut self, file: String, source: Source, fonts: Arc<FontSet>, opts: RenderOptions) {
        if self.busy.as_ref() != Some(&file) && !self.failed.contains(&file) {
            self.busy = Some(file.clone());
            let _ = self.tx.send(Job { file, source, fonts, opts });
        }
    }

    /// Fertige Messungen übernehmen; `true`: es gibt Neues
    pub fn poll(&mut self) -> bool {
        let (mut news, mut save) = (false, false);
        while let Ok(r) = self.rx.try_recv() {
            news = true;
            if self.busy.as_ref() == Some(&r.file) {
                self.busy = None;
            }
            match r.result {
                Some((key, lufs)) => {
                    self.cache.insert(key, lufs);
                    save = true;
                }
                None => self.failed.push(r.file),
            }
        }
        if save {
            self.save();
        }
        news
    }

    fn save(&self) {
        let _ = std::fs::create_dir_all(crate::settings::data_dir());
        if let Ok(json) = serde_json::to_string(&self.cache) {
            let tmp = cache_file().with_extension("json.tmp");
            if std::fs::write(&tmp, json).is_ok() {
                let _ = std::fs::rename(&tmp, cache_file());
            }
        }
    }
}

/// Mindestens 1 GB Arbeitsspeicher frei? Sonst wird nicht gemessen.
fn enough_memory() -> bool {
    #[repr(C)]
    struct Status {
        length: u32,
        load: u32,
        /// Gesamt und frei, je für Arbeitsspeicher, Auslagerung und Adressraum
        values: [u64; 7],
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GlobalMemoryStatusEx(s: *mut Status) -> i32;
    }
    let mut s = Status { length: std::mem::size_of::<Status>() as u32, load: 0, values: [0; 7] };
    unsafe { GlobalMemoryStatusEx(&mut s) == 0 || s.values[1] >= 1 << 30 }
}

fn worker(rx: Receiver<Job>, tx: Sender<Reply>) {
    unsafe {
        use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
    let mut next = None;
    loop {
        let Some(mut job) = next.take().or_else(|| rx.recv().ok()) else { return };
        while let Ok(j) = rx.try_recv() {
            job = j;
        }
        let mut closed = false;
        let mut stop = || match rx.try_recv() {
            Ok(j) => {
                next = Some(j);
                true
            }
            Err(TryRecvError::Disconnected) => {
                closed = true;
                true
            }
            Err(TryRecvError::Empty) => false,
        };
        let tl = match job.source {
            _ if !enough_memory() => None,
            Source::Timeline(tl) => Some(tl),
            Source::Path(p) => Song::load(&p).ok().map(|s| Arc::new(Timeline::build(&s))),
        };
        let result = tl.and_then(|tl| Some((song_key(&job.file, &tl), measure(&tl, job.fonts, &job.opts, &mut stop)?)));
        if closed {
            return;
        }
        // Von einem neueren Auftrag verdrängt: später noch einmal möglich
        if next.is_none() && tx.send(Reply { file: job.file, result }).is_err() {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::midifile::{TlEvent, TlKind};
    use crate::synth::fontset::SoundFontEntry;
    use crate::testutil::{test_dir, write_sf2, Sf2Zone};

    #[test]
    fn meter_matches_the_reference_tone() {
        // EBU Tech 3341: Sinus 1 kHz, −23 dBFS auf beiden Kanälen ergibt −23 LUFS
        for fs in [48000.0, RATE as f64] {
            let mut m = Meter::new(fs);
            let a = 10f64.powf(-23.0 / 20.0);
            for i in 0..(fs * 5.0) as usize {
                let x = (a * (i as f64 * std::f64::consts::TAU * 1000.0 / fs).sin()) as f32;
                m.push(x, x, true);
            }
            let l = m.integrated().unwrap();
            assert!((l + 23.0).abs() < 0.1, "{fs}: {l}");
        }
        assert_eq!(Meter::new(48000.0).integrated(), None);
    }

    fn fonts(name: &str) -> Arc<FontSet> {
        let dir = test_dir(name);
        let sample: Vec<i16> = (0..44_000).map(|i| ((i as f32 * 0.0627).sin() * 9000.0) as i16).collect();
        write_sf2(&dir.join("t.sf2"), &[sample], &[(0, 0, vec![Sf2Zone { sample: 0, keys: (0, 127), gens: vec![(54, 1)] }])]);
        Arc::new(FontSet::load(&[SoundFontEntry::new(dir.join("t.sf2"))], |_, _, _| {}))
    }

    /// Jede halbe Sekunde ein Akkord; `vel` je nach Stelle im Lied
    fn song(secs: usize, vel: impl Fn(usize) -> u8) -> Arc<Timeline> {
        let mut events = Vec::new();
        for i in 0..secs * 2 {
            let time = i as f64 * 0.5;
            for k in [60, 64, 67] {
                events.push(TlEvent { time, track: 0, kind: TlKind::Short([0x90, k, vel(i / 2)], 2) });
            }
            for k in [60, 64, 67] {
                events.push(TlEvent { time: time + 0.45, track: 0, kind: TlKind::Short([0x80, k, 0], 2) });
            }
        }
        Arc::new(Timeline {
            events,
            duration: secs as f64,
            tempo_map: vec![(0, 0.0, 500_000)],
            ppq: 480,
            smpte: false,
            track_count: 1,
            parts: Default::default(),
            meter: Vec::new(),
            sysex: Vec::new(),
            lyrics: Vec::new(),
        })
    }

    #[test]
    fn quiet_and_loud_songs_meet_at_the_target() {
        let f = fonts("loudness-level");
        let o = RenderOptions::default();
        let run = |tl: &Arc<Timeline>, o: &RenderOptions| measure(tl, f.clone(), o, &mut || false).unwrap();
        let (quiet, loud) = (run(&song(20, |_| 80), &o), run(&song(20, |_| 127), &o));
        assert!(loud - quiet > 6.0, "{quiet} und {loud}");
        // Mit dem errechneten Ausgleich gerechnet liegt das Lied am Ziel
        for (vel, lufs) in [(80, quiet), (127, loud)] {
            let db = gain_db(lufs);
            assert!(db > MAX_CUT && db < MAX_BOOST, "Testlied im Regelbereich: {lufs}");
            let o = RenderOptions { gain: o.gain * 10f32.powf(db / 20.0), ..o };
            let l = run(&song(20, |_| vel), &o);
            assert!((l - TARGET_LUFS).abs() < 0.3, "Anschlag {vel}: {l}");
        }
        // Lange Lieder: die Ausschnitte treffen den Wert der ganzen Länge
        let whole = run(&song(40, |_| 90), &o);
        let parts = run(&song(400, |_| 90), &o);
        assert!((whole - parts).abs() < 0.3, "{whole} und {parts}");
        // Nichts zu hören und Abbruch
        assert_eq!(measure(&song(5, |_| 90), Arc::new(FontSet::default()), &o, &mut || false), None);
        assert_eq!(measure(&song(5, |_| 90), f.clone(), &o, &mut || true), None);
    }

    /// Von Hand mit echten Dateien: Ausschnitte gegen das ganze Lied, dazu die Rechenzeit.
    /// `LOUD_SF2` und `LOUD_MIDI` (mehrere mit `|` getrennt), `cargo test real_songs -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_songs() {
        let list = |v: &str| std::env::var(v).unwrap().split('|').map(PathBuf::from).collect::<Vec<_>>();
        let fonts = Arc::new(FontSet::load(&list("LOUD_SF2").into_iter().map(SoundFontEntry::new).collect::<Vec<_>>(), |_, _, _| {}));
        let o = RenderOptions::default();
        for p in list("LOUD_MIDI") {
            let tl = Arc::new(Timeline::build(&Song::load(&p).unwrap()));
            let t = Instant::now();
            let parts = measure(&tl, fonts.clone(), &o, &mut || false);
            let secs = t.elapsed().as_secs_f32();
            let whole = measure_parts(&tl, fonts.clone(), &o, vec![(0.0, tl.duration)], f64::INFINITY, &mut || false);
            println!("LAUT {:?}: Ausschnitte {parts:?} in {secs:.1} s, ganz {whole:?}, {:.0} s, {} Ereignisse", p.file_name().unwrap(), tl.duration, tl.events.len());
        }
    }

    #[test]
    fn signature_follows_only_what_changes_the_loudness() {
        let mut s = Settings::default();
        let a = signature(&s);
        s.synth.cpu_limit = 33;
        s.volume = 0.1;
        assert_eq!(signature(&s), a);
        s.synth.gain += 10;
        assert_ne!(signature(&s), a);
    }
}
