//! Eigener SoundFont-Synthesizer: 16 MIDI-Kanäle, GM/GS/XG-Grundfunktionen,
//! Standard-MIDI-Effekte (Hall, Chorus, Delay, Tremolo, Phaser, Klangregler).

pub mod effects;
pub mod fontset;
pub mod model;
pub mod pcm;
pub mod prepare;
pub mod sf2;
pub mod lowrate;
pub mod resample;
pub mod sfz;
pub mod sinc;
pub mod stream;
pub mod voice;

use effects::{Chorus, Phaser, Reverb, StereoDelay};
use fontset::{FontSet, PresetRef};
use model::{Region, Trigger};
use std::sync::Arc;
use voice::{ChanCtl, Voice, BLOCK};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SysMode {
    Gm,
    Gs,
    Xg,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DataMode {
    None,
    Rpn,
    Nrpn,
}

#[derive(Clone)]
pub struct Channel {
    pub cc: [u8; 128],
    pub pitch_bend: u16,
    pub chan_pressure: u8,
    pub poly_pressure: [u8; 128],
    pub program: u8,
    pub bank_msb: u8,
    pub bank_lsb: u8,
    /// GS: Kanal als Schlagzeugteil (per SysEx oder Standard auf Kanal 10)
    pub drum_part: bool,
    pub preset: Option<PresetRef>,
    rpn: (u8, u8),
    nrpn: (u8, u8),
    data_mode: DataMode,
    pub pb_range: f32,
    /// Pitchbend-Bereich vom Lied gesetzt (RPN 0); sonst gilt SFZ bend_up/bend_down
    pub pb_set: bool,
    pub fine_tune: f32,
    pub coarse_tune: f32,
    pub last_note: Option<u8>,
    porta_src: Option<u8>,
    keyswitch: Option<u8>,
    /// Anschlag und Startzeit gehaltener Tasten (für Loslass-Samples)
    held: [(u8, f64); 128],
    tremolo_phase: f32,
    phaser: Phaser,
    /// Kanalmixer des Players; bleibt bei jedem Reset
    mix: f32,
}

impl Channel {
    fn new(ch: usize) -> Channel {
        let mut c = Channel {
            cc: [0; 128],
            pitch_bend: 8192,
            chan_pressure: 0,
            poly_pressure: [0; 128],
            program: 0,
            bank_msb: 0,
            bank_lsb: 0,
            drum_part: ch == 9,
            preset: None,
            rpn: (127, 127),
            nrpn: (127, 127),
            data_mode: DataMode::None,
            pb_range: 2.0,
            pb_set: false,
            fine_tune: 0.0,
            coarse_tune: 0.0,
            last_note: None,
            porta_src: None,
            keyswitch: None,
            held: [(0, 0.0); 128],
            tremolo_phase: 0.0,
            phaser: Phaser::default(),
            mix: 1.0,
        };
        c.reset_controllers_full();
        c
    }

    fn reset_controllers_full(&mut self) {
        self.cc = [0; 128];
        self.cc[7] = 100;
        self.cc[8] = 64;
        self.cc[10] = 64;
        self.cc[11] = 127;
        self.cc[91] = 40;
        for n in 71..=79 {
            self.cc[n] = 64;
        }
        self.pitch_bend = 8192;
        self.chan_pressure = 0;
        self.poly_pressure = [0; 128];
        self.rpn = (127, 127);
        self.nrpn = (127, 127);
        self.data_mode = DataMode::None;
        self.pb_range = 2.0;
        self.pb_set = false;
        self.fine_tune = 0.0;
        self.coarse_tune = 0.0;
    }

    /// „Reset All Controllers“ nach RP-015 (Lautstärke, Panorama und Effektanteile bleiben)
    fn reset_controllers(&mut self) {
        self.cc[1] = 0;
        self.cc[11] = 127;
        for n in [64, 65, 66, 67, 68, 69] {
            self.cc[n] = 0;
        }
        self.pitch_bend = 8192;
        self.chan_pressure = 0;
        self.poly_pressure = [0; 128];
        self.rpn = (127, 127);
        self.nrpn = (127, 127);
        self.data_mode = DataMode::None;
    }

    fn ctl(&self, key: u8) -> ChanCtl<'_> {
        ChanCtl {
            cc: &self.cc,
            pitch_bend: self.pitch_bend,
            chan_pressure: self.chan_pressure,
            poly_pressure: self.poly_pressure[key as usize & 127],
            pb_range: self.pb_range,
            pb_set: self.pb_set,
            tuning: self.fine_tune + self.coarse_tune * 100.0,
            mix: self.mix,
        }
    }

    fn sustain(&self) -> bool {
        self.cc[64] >= 64
    }
}

/// Einstellungen der Effektgeräte (für alle Kanäle)
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FxSettings {
    pub reverb_room: f32,
    pub reverb_damp: f32,
    pub reverb_width: f32,
    pub reverb_level: f32,
    pub chorus_level: f32,
    pub chorus_rate: f32,
    pub chorus_depth_ms: f32,
    pub delay_time: f32,
    pub delay_feedback: f32,
    pub delay_level: f32,
    /// Hall-Angaben der MIDI-Datei (GS/XG-SysEx) übernehmen, relativ zu den Werten oben
    pub reverb_from_file: bool,
    /// Hallart (`effects::REVERB_OWN` oder `REVERB_MIDI`). Beim MIDI-Hall wirken nur noch
    /// `reverb_level` und `chorus_level` als Ein/Aus, Raum und Chorus-Klang sind fest.
    pub reverb_mode: u8,
    /// MIDI-Hall: Hall- und Chorus-Pegel 0..127 wie der GS-Pegel („Max-Level“ in VirtualMIDISynth)
    pub midi_reverb: u8,
    pub midi_chorus: u8,
    /// MIDI-Hall: Hall- und Chorus-Angaben aus SysEx-Nachrichten der Datei übergehen
    pub sysex_override: bool,
    /// MIDI-Effekte abschalten: Haltepedal, Hall, Chorus, Delay, Tremolo und Phaser
    pub midi_fx_off: bool,
}

impl Default for FxSettings {
    fn default() -> Self {
        FxSettings {
            reverb_room: 0.62,
            reverb_damp: 0.4,
            reverb_width: 1.0,
            reverb_level: 1.0,
            chorus_level: 1.0,
            chorus_rate: 0.4,
            chorus_depth_ms: 3.0,
            delay_time: 0.33,
            delay_feedback: 0.38,
            delay_level: 0.8,
            reverb_from_file: true,
            reverb_mode: effects::REVERB_OWN,
            midi_reverb: 64,
            midi_chorus: 64,
            sysex_override: false,
            midi_fx_off: false,
        }
    }
}

/// MIDI-Hall bei Pegel 64, an BASSMIDI (VirtualMIDISynth) angeglichen: Raumgröße, Dämpfung,
/// Breite, Pegel (Nachhallzeit etwa 2 s, Einsatz nach etwa 18 ms) …
const MIDI_REVERB: (f32, f32, f32, f32) = (0.78, 0.15, 1.0, 0.23);
/// … und Chorus: Pegel, Geschwindigkeit in Hz, Tiefe und kleinste Verzögerung in ms
/// (14 bis 22 ms, etwa 0,35 Hz, links und rechts getrennt)
const MIDI_CHORUS: (f32, f32, f32, f32) = (2.14, 0.35, 8.0, 14.0);

/// Namen der GS-Halltypen (Reverb Macro/Character 0–7), wie Roland sie nennt
const GS_REVERB_NAMES: [&str; 8] = ["Room 1", "Room 2", "Room 3", "Hall 1", "Hall 2", "Plate", "Delay", "Panning Delay"];

/// Namen der GS-Chorusarten (Chorus Macro 0–7)
const GS_CHORUS_NAMES: [&str; 8] =
    ["Chorus 1", "Chorus 2", "Chorus 3", "Chorus 4", "Feedback Chorus", "Flanger", "Short Delay", "Short Delay (FB)"];

/// Name eines XG-Halltyps (MSB, LSB)
fn xg_reverb_name(msb: u8, lsb: u8) -> &'static str {
    match (msb, lsb) {
        (0x00, _) => "No Effect",
        (0x01, 0) => "Hall 1",
        (0x01, _) => "Hall 2",
        (0x02, 0) => "Room 1",
        (0x02, 1) => "Room 2",
        (0x02, _) => "Room 3",
        (0x03, _) => "Stage",
        (0x04, _) => "Plate",
        (0x10, _) => "White Room",
        (0x11, _) => "Tunnel",
        (0x12, _) => "Canyon",
        (0x13, _) => "Basement",
        _ => "XG",
    }
}

/// Chorus-Angaben aus der MIDI-Datei (GS- und XG-SysEx), relativ zu den eigenen Einstellungen.
/// Neutral entspricht GS „Chorus 3“ (Standard der GS-Geräte).
#[derive(Clone, Copy, Debug, PartialEq)]
struct FileChorus {
    /// Pegelfaktor (GS Chorus Level, XG Chorus Return; 64 = 1,0)
    level: f32,
    /// Faktor auf die eigene Geschwindigkeit
    rate: f32,
    /// Faktor auf die eigene Tiefe
    depth: f32,
    /// XG „No Effect“ schaltet den Chorus ab
    on: bool,
    /// Die Datei hat den Pegel selbst gesetzt (beim MIDI-Hall ersetzt er die Einstellung)
    level_set: bool,
}

impl FileChorus {
    const NEUTRAL: FileChorus = FileChorus { level: 1.0, rate: 1.0, depth: 1.0, on: true, level_set: false };

    /// GS Chorus Rate (0..127) relativ zu „Chorus 3“ (Rate 3)
    fn gs_rate(v: u8) -> f32 {
        v.max(1) as f32 / 3.0
    }

    /// GS Chorus Depth (0..127) relativ zu „Chorus 3“ (Tiefe 19)
    fn gs_depth(v: u8) -> f32 {
        (v as f32 / 19.0).clamp(0.0, 3.0)
    }

    /// GS Chorus Macro: Geschwindigkeit und Tiefe wie die Voreinstellungen der GS-Geräte
    fn gs_macro(m: u8) -> FileChorus {
        let (rate, depth) = [(3, 5), (9, 19), (3, 19), (9, 16), (2, 24), (1, 57), (3, 19), (3, 19)][m.min(7) as usize];
        FileChorus { level: 1.0, rate: Self::gs_rate(rate), depth: Self::gs_depth(depth), on: true, level_set: false }
    }
}

/// Hall-Angaben aus der MIDI-Datei (GS- und XG-SysEx). Sie wirken relativ zu den eigenen
/// Einstellungen: Neutral entspricht GS „Hall 2“ mit Standardzeit und -pegel, dem Grundklang.
#[derive(Clone, Copy, Debug, PartialEq)]
struct FileReverb {
    /// Raumgröße je nach Halltyp (Zuschlag, 0 = Halle)
    room: f32,
    /// Dämpfung je nach Halltyp (Zuschlag)
    damp_type: f32,
    /// Dämpfung durch den GS-Vorfilter (Pre-LPF 0..7)
    damp_lpf: f32,
    /// Nachhallzeit −1 (kurz) … 1 (lang), 0 = Standard
    time: f32,
    /// Pegelfaktor (GS Reverb Level, XG Reverb Return; 64 = 1,0)
    level: f32,
    /// XG „No Effect“ schaltet den Hall ab
    on: bool,
    /// Die Datei hat den Pegel selbst gesetzt (beim MIDI-Hall ersetzt er die Einstellung)
    level_set: bool,
}

impl FileReverb {
    const NEUTRAL: FileReverb = FileReverb { room: 0.0, damp_type: 0.0, damp_lpf: 0.0, time: 0.0, level: 1.0, on: true, level_set: false };

    /// GS-Halltyp (Reverb Character): Raum-Zuschlag und Dämpfungs-Zuschlag
    fn gs_type(t: u8) -> (f32, f32) {
        match t.min(7) {
            0 => (-0.25, 0.10), // Room 1
            1 => (-0.20, 0.10), // Room 2
            2 => (-0.12, 0.05), // Room 3
            3 => (-0.05, 0.0),  // Hall 1
            4 => (0.0, 0.0),    // Hall 2 (GS-Standard)
            5 => (-0.08, -0.20), // Plate: heller
            _ => (-0.15, 0.0),  // Delay, Panning Delay
        }
    }

    /// GS Reverb Macro: setzt Typ, Zeit und Vorfilter wie das Original-Gerät (der Pegel bleibt)
    fn gs_macro(m: u8, old: FileReverb) -> FileReverb {
        // (Zeit, Pre-LPF) je Makro, angelehnt an die Voreinstellungen der Roland-GS-Geräte
        let (time, lpf) = [(80, 3), (56, 4), (64, 0), (72, 4), (64, 0), (88, 0), (32, 0), (64, 0)][m.min(7) as usize];
        let (room, damp_type) = Self::gs_type(m);
        FileReverb { room, damp_type, damp_lpf: Self::gs_lpf(lpf), time: Self::gs_time(time), on: true, ..old }
    }

    fn gs_time(v: u8) -> f32 {
        ((v as f32 - 64.0) / 64.0).clamp(-1.0, 1.0)
    }

    fn gs_lpf(v: u8) -> f32 {
        v.min(7) as f32 * 0.06
    }

    /// XG-Halltyp (MSB, LSB): Raum-Zuschlag, Dämpfungs-Zuschlag, an
    fn xg_type(msb: u8, lsb: u8) -> (f32, f32, bool) {
        match msb {
            0x00 => (0.0, 0.0, false),                          // No Effect
            0x01 => (if lsb == 0 { -0.03 } else { 0.0 }, 0.0, true), // Hall 1/2
            0x02 => (-0.25 + lsb.min(2) as f32 * 0.06, 0.10, true), // Room 1–3
            0x03 => (-0.10, 0.0, true),                         // Stage
            0x04 => (-0.08, -0.20, true),                       // Plate
            0x10 => (-0.20, -0.05, true),                       // White Room
            0x11 => (0.10, 0.0, true),                          // Tunnel
            0x12 => (0.15, 0.0, true),                          // Canyon
            0x13 => (-0.25, 0.20, true),                        // Basement
            _ => (0.0, 0.0, true),
        }
    }

    /// XG-Nachhallzeit 0..69 (0,3 bis 30 s) relativ zu 2 s
    fn xg_time(v: u8) -> f32 {
        let v = v.min(69) as f32;
        let secs = if v <= 47.0 {
            0.3 + v * 0.1
        } else if v <= 57.0 {
            5.5 + (v - 48.0) * 0.5
        } else if v <= 67.0 {
            11.0 + (v - 58.0)
        } else if v == 68.0 {
            25.0
        } else {
            30.0
        };
        ((secs / 2.0).log2() / 2.0).clamp(-1.0, 1.0)
    }
}

/// Note, deren Sample noch von der Platte kommt (SFZ ohne Vorladen). Sie startet,
/// sobald das Sample da ist, solange die Taste gehalten wird.
struct Pending {
    ch: u8,
    preset: PresetRef,
    region: usize,
    key: u8,
    vel: u8,
    note_id: u64,
    porta: Option<(f32, f32)>,
    rt_gain: f32,
    since: f64,
    /// Loslass-Sample (startet unabhängig von der Taste)
    release: bool,
}

/// Länger als so viele Sekunden wartet eine zurückgestellte Note nicht
const PENDING_MAX_WAIT: f64 = 1.0;

/// Kommt das Sample einer Liednote später als so viele Sekunden, beginnt sie nicht verspätet
/// von vorn, sondern steigt an der Stelle ein, an der sie inzwischen wäre
const LATE_START: f64 = 0.01;

/// Probelauf für `prepare`: merkt sich, welche Samples die Noten treffen
#[derive(Default)]
struct Scouted {
    /// Schon ausgewertet: (SoundFont, Preset, Taste, Anschlag)
    notes: std::collections::HashSet<(usize, usize, u8, u8)>,
    waves: std::collections::HashSet<usize>,
    /// Neu seit dem letzten Abholen
    fresh: Vec<Arc<model::Wave>>,
}

impl Scouted {
    fn add(&mut self, w: &Arc<model::Wave>) {
        if w.lazy.is_some() && self.waves.insert(Arc::as_ptr(w) as usize) {
            self.fresh.push(w.clone());
        }
    }
}

/// Höchste einstellbare Stimmenzahl
pub const MAX_VOICES_LIMIT: usize = 1_000_000;

/// Grundabsenkung der Ausgabe (−5 dB): Bei 100 % Ausgangsverstärkung klingt der eingebaute
/// Synthesizer so laut wie VirtualMIDISynth mit denselben SoundFonts (gemessen 2026-12-19:
/// gleicher Akkord −25,7 gegenüber −30,6 dBFS) und lässt Reserve, sodass der Limiter seltener
/// eingreifen muss.
pub const OUTPUT_TRIM: f32 = 0.562_341_3;
/// Ab so vielen Stimmen wird auf mehrere Kerne verteilt
const PARALLEL_FROM: usize = 192;
/// Überlastschutz: über dieser Auslastung (Rechenzeit / Echtzeit) werden Stimmen gestrichen,
/// unter der unteren darf die Grenze wieder wachsen
/// Standard für den Überlastschutz: höchstens 70 % der Echtzeit für die Stimmen
pub const CPU_LIMIT_DEFAULT: u8 = 70;
/// Unter diesem Anteil der Grenze wächst die Stimmenzahl wieder
const LOAD_LOW_FACTOR: f32 = 0.45 / 0.70;

fn make_pool(name: &'static str, priority: i32) -> rayon::ThreadPool {
    let n = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
    rayon::ThreadPoolBuilder::new()
        .num_threads(n)
        .thread_name(move |i| format!("{name}-{i}"))
        .start_handler(move |_| unsafe {
            use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority};
            SetThreadPriority(GetCurrentThread(), priority);
        })
        .build()
        .expect("Thread-Pool für die Stimmberechnung")
}

/// Gemeinsamer Thread-Pool für die Stimmberechnung live (erhöhte Priorität, wie der Audio-Thread)
fn pool() -> &'static rayon::ThreadPool {
    static POOL: std::sync::OnceLock<rayon::ThreadPool> = std::sync::OnceLock::new();
    POOL.get_or_init(|| make_pool("synth-voices", windows_sys::Win32::System::Threading::THREAD_PRIORITY_HIGHEST))
}

/// Eigener Pool für den Export mit niedriger Priorität: die Live-Wiedergabe bleibt flüssig
fn offline_pool() -> &'static rayon::ThreadPool {
    static POOL: std::sync::OnceLock<rayon::ThreadPool> = std::sync::OnceLock::new();
    POOL.get_or_init(|| make_pool("export-voices", windows_sys::Win32::System::Threading::THREAD_PRIORITY_BELOW_NORMAL))
}

/// Teilsumme einer Stimmengruppe (je Kern eine)
struct Mix {
    l: [[f32; BLOCK]; 16],
    r: [[f32; BLOCK]; 16],
    used: [bool; 16],
    rev: [f32; BLOCK],
    cho: [f32; BLOCK],
}

impl Mix {
    fn zero() -> Mix {
        Mix { l: [[0.0; BLOCK]; 16], r: [[0.0; BLOCK]; 16], used: [false; 16], rev: [0.0; BLOCK], cho: [0.0; BLOCK] }
    }

    fn add(mut self, o: Mix) -> Mix {
        for ch in 0..16 {
            if o.used[ch] {
                self.used[ch] = true;
                for i in 0..BLOCK {
                    self.l[ch][i] += o.l[ch][i];
                    self.r[ch][i] += o.r[ch][i];
                }
            }
        }
        for i in 0..BLOCK {
            self.rev[i] += o.rev[i];
            self.cho[i] += o.cho[i];
        }
        self
    }
}

/// Ruft `f` für alle Stimmen eines Kanals auf (über das Tastenverzeichnis)
fn for_channel(voices: &mut [Voice], keymap: &[Vec<u32>], ch: usize, mut f: impl FnMut(&mut Voice)) {
    for bucket in &keymap[ch * 128..ch * 128 + 128] {
        for &i in bucket {
            let v = &mut voices[i as usize];
            if v.active {
                f(v);
            }
        }
    }
}

/// Ruft `f` für alle Stimmen einer Taste auf
fn for_key(voices: &mut [Voice], keymap: &[Vec<u32>], ch: usize, key: u8, mut f: impl FnMut(&mut Voice)) {
    for &i in &keymap[ch * 128 + key as usize] {
        let v = &mut voices[i as usize];
        if v.active {
            f(v);
        }
    }
}

pub struct Synth {
    sr: f32,
    fonts: Arc<FontSet>,
    pub channels: Vec<Channel>,
    /// Nur laufende Stimmen (beendete werden nach jedem Block entfernt)
    voices: Vec<Voice>,
    /// Kanal × Taste → Indizes in `voices`, damit Note-Off nicht alle Stimmen absuchen muss
    keymap: Vec<Vec<u32>>,
    /// Stimmen mit höherer Nummer sind seit dem letzten Block neu (noch nie erklungen)
    fresh_from: u64,
    /// Überlastschutz: aktuelle Grenze und geglättete Auslastung
    cpu_cap: usize,
    load: f32,
    guard_hold: u8,
    /// Fester Messwert statt der wirklichen Rechenzeit (die hängt davon ab, was sonst gerade läuft)
    #[cfg(test)]
    test_load: Option<f32>,
    steal_scratch: Vec<(u8, f32, u64, u32)>,
    pending: Vec<Pending>,
    /// Offline-Rendern: fehlende Samples sofort laden und darauf warten
    blocking_load: bool,
    /// Live gespielt: beim Programmwechsel gleich das ganze Instrument laden, denn jede Taste
    /// kann als Nächstes kommen. Für Lieder lädt `prepare` gezielt nur, was sie brauchen.
    live: bool,
    /// Nur Probelauf: Samples merken statt Stimmen zu starten
    scouted: Option<Box<Scouted>>,
    /// Black-MIDI-Modus: Noten unter diesem Anschlag entfallen (None: Modus aus)
    black_min_vel: Option<u8>,
    /// Interpolationsart der Stimmen (`sinc::NONE` … `sinc::SINC16`)
    interp: u8,
    /// Note-Off beendet nur die älteste klingende Note dieser Taste, sonst alle Noten dieser
    /// Taste (wie BASSMIDI mit und ohne „nur älteste Instanz“)
    note_off_oldest: bool,
    /// Überlastschutz: höchster Anteil der Echtzeit für die Stimmen (0 = kein Schutz)
    load_high: f32,
    /// Hall- und Chorus-Angaben der laufenden MIDI-Datei (GS/XG-SysEx)
    file_reverb: FileReverb,
    file_chorus: FileChorus,
    /// Namen von Halltyp und Chorusart aus der Datei (für die Anzeige)
    file_fx_names: (Option<&'static str>, Option<&'static str>),
    max_voices: usize,
    serial: u64,
    note_serial: u64,
    time: f64,
    pub mode: SysMode,
    /// Gesamtlautstärke 0..1 (SysEx Master Volume)
    master_volume: f32,
    /// Ausgangsverstärkung (Programmeinstellung)
    pub gain: f32,
    reverb: Reverb,
    chorus: Chorus,
    delay: StereoDelay,
    fx: FxSettings,
    rng: u32,
    // Arbeitspuffer
    ch_l: Vec<[f32; BLOCK]>,
    ch_r: Vec<[f32; BLOCK]>,
    ch_used: [bool; 16],
    rev_bus: [f32; BLOCK],
    cho_bus: [f32; BLOCK],
    dly_l: [f32; BLOCK],
    dly_r: [f32; BLOCK],
}

impl Synth {
    pub fn new(sr: f32, fonts: Arc<FontSet>) -> Synth {
        stream::init();
        sinc::warm_up();
        let mut s = Synth {
            sr,
            fonts,
            channels: (0..16).map(Channel::new).collect(),
            voices: Vec::with_capacity(512),
            keymap: vec![Vec::new(); 16 * 128],
            fresh_from: 0,
            cpu_cap: usize::MAX,
            load: 0.0,
            guard_hold: 0,
            #[cfg(test)]
            test_load: None,
            steal_scratch: Vec::new(),
            pending: Vec::new(),
            blocking_load: false,
            live: false,
            scouted: None,
            black_min_vel: None,
            interp: sinc::CUBIC,
            note_off_oldest: false,
            load_high: CPU_LIMIT_DEFAULT as f32 / 100.0,
            file_reverb: FileReverb::NEUTRAL,
            file_chorus: FileChorus::NEUTRAL,
            file_fx_names: (None, None),
            max_voices: 256,
            serial: 0,
            note_serial: 0,
            time: 0.0,
            mode: SysMode::Gm,
            master_volume: 1.0,
            gain: 1.0,
            reverb: Reverb::new(sr),
            chorus: Chorus::new(sr),
            delay: StereoDelay::new(sr),
            fx: FxSettings::default(),
            rng: 0x1234_5678,
            ch_l: vec![[0.0; BLOCK]; 16],
            ch_r: vec![[0.0; BLOCK]; 16],
            ch_used: [false; 16],
            rev_bus: [0.0; BLOCK],
            cho_bus: [0.0; BLOCK],
            dly_l: [0.0; BLOCK],
            dly_r: [0.0; BLOCK],
        };
        s.apply_fx();
        for ch in 0..16 {
            s.resolve_preset(ch);
        }
        // Thread-Pool jetzt anlegen, nicht erst im Audio-Thread beim ersten vollen Block
        let _ = pool();
        s
    }

    /// Für den Probelauf von `prepare`: verarbeitet Nachrichten wie sonst, spielt aber nichts
    pub fn scout(fonts: Arc<FontSet>) -> Synth {
        let mut s = Synth::new(8000.0, fonts);
        s.scouted = Some(Box::default());
        s
    }

    /// Samples, die im Probelauf seit dem letzten Aufruf erstmals getroffen wurden
    pub fn take_scouted(&mut self) -> Vec<Arc<model::Wave>> {
        self.scouted.as_mut().map(|s| std::mem::take(&mut s.fresh)).unwrap_or_default()
    }

    /// Wird dieser Synthesizer live gespielt (Instrument) oder von einem Lied (Player)?
    pub fn set_live(&mut self, on: bool) {
        self.live = on;
        for ch in 0..16 {
            self.resolve_preset(ch);
        }
    }

    pub fn sample_rate(&self) -> f32 {
        self.sr
    }

    pub fn set_sample_rate(&mut self, sr: f32) {
        if (sr - self.sr).abs() < 0.5 {
            return;
        }
        self.sr = sr;
        self.clear_voices();
        self.pending.clear();
        self.reverb = Reverb::with_style(sr, self.fx.reverb_mode);
        self.chorus = Chorus::new(sr);
        self.delay = StereoDelay::new(sr);
        self.apply_fx();
    }

    pub fn set_fonts(&mut self, fonts: Arc<FontSet>) {
        self.clear_voices();
        self.pending.clear();
        self.fonts = fonts;
        for ch in 0..16 {
            self.resolve_preset(ch);
        }
    }

    fn clear_voices(&mut self) {
        self.voices.clear();
        for b in &mut self.keymap {
            b.clear();
        }
    }

    /// Offline-Rendern: Samples, die noch auf der Platte liegen, sofort laden statt nachzureichen.
    /// Offline gibt es auch keinen Überlastschutz – jede Stimme bis zur Höchstzahl wird gerechnet.
    pub fn set_blocking_load(&mut self, on: bool) {
        self.blocking_load = on;
    }

    pub fn set_max_voices(&mut self, n: usize) {
        self.max_voices = n.clamp(16, MAX_VOICES_LIMIT);
    }

    /// Black-MIDI-Modus: Noten unter `min_vel` entfallen, eine erneut angeschlagene Taste
    /// beendet ihre alten Stimmen sofort, Stimmen rechnen schlichter (lineare Interpolation,
    /// kein Filter) und enden schon unter −60 dB. `None` schaltet den Modus aus.
    pub fn set_black_midi(&mut self, min_vel: Option<u8>) {
        self.black_min_vel = min_vel;
        let lean = min_vel.is_some();
        for v in &mut self.voices {
            v.set_lean(lean);
        }
    }

    /// Interpolationsart (`sinc::NONE` … `sinc::SINC16`); gilt sofort, auch für klingende Stimmen.
    /// Im Black-MIDI-Modus rechnen die Stimmen trotzdem linear.
    pub fn set_interpolation(&mut self, mode: u8) {
        self.interp = mode.min(sinc::SINC16);
        for v in &mut self.voices {
            v.set_interp(self.interp);
        }
    }

    /// Note-Off nur für die älteste Note einer Taste (siehe `note_off_oldest`)
    pub fn set_note_off_oldest(&mut self, on: bool) {
        self.note_off_oldest = on;
    }

    /// Überlastschutz: höchste Rechenzeit in Prozent der Echtzeit, 0 = keine Grenze
    pub fn set_cpu_limit(&mut self, percent: u8) {
        self.load_high = percent.min(100) as f32 / 100.0;
        if self.load_high <= 0.0 {
            self.cpu_cap = usize::MAX;
        }
    }

    /// Geglättete Auslastung: Rechenzeit für die Stimmen geteilt durch die Echtzeit (1,0 = am Limit)
    pub fn load(&self) -> f32 {
        self.load
    }

    /// Hält der Überlastschutz gerade Stimmen zurück?
    pub fn overloaded(&self) -> bool {
        self.cpu_cap < self.max_voices
    }

    pub fn set_fx(&mut self, fx: FxSettings) {
        self.fx = fx;
        self.apply_fx();
    }

    fn apply_fx(&mut self) {
        let f = self.fx;
        if self.reverb.style() != f.reverb_mode {
            self.reverb = Reverb::with_style(self.sr, f.reverb_mode);
        }
        let midi = f.reverb_mode == effects::REVERB_MIDI;
        // Eigener Hall: Angaben der Datei wirken relativ zu den eigenen Einstellungen.
        // MIDI-Hall: fester Klang wie BASSMIDI; ein Pegel aus der Datei ersetzt den eingestellten,
        // außer SysEx-Nachrichten werden übergangen.
        let from_file = if midi { !f.sysex_override } else { f.reverb_from_file };
        let r = if from_file { self.file_reverb } else { FileReverb::NEUTRAL };
        let c = if from_file { self.file_chorus } else { FileChorus::NEUTRAL };
        let (room, damp, width, rev_level, cho_level, cho_rate, cho_depth) = if midi {
            let rl = if r.level_set { r.level } else { f.midi_reverb as f32 / 64.0 };
            let cl = if c.level_set { c.level } else { f.midi_chorus as f32 / 64.0 };
            let (room, damp, width, level) = MIDI_REVERB;
            let (cho, rate, depth, _) = MIDI_CHORUS;
            (room, damp, width, f.reverb_level * level * rl, f.chorus_level * cho * cl, rate, depth)
        } else {
            let (rl, cl) = (f.reverb_level * r.level, f.chorus_level * c.level);
            (f.reverb_room, f.reverb_damp, f.reverb_width, rl, cl, f.chorus_rate, f.chorus_depth_ms)
        };
        let off = f.midi_fx_off;
        let level = if r.on && !off { rev_level } else { 0.0 };
        self.reverb.set(room + r.room + r.time * 0.25, damp + r.damp_type + r.damp_lpf, width, level);
        self.chorus.level = if c.on && !off { cho_level } else { 0.0 };
        self.chorus.rate = (cho_rate * c.rate).clamp(0.05, 5.0);
        self.chorus.depth_ms = (cho_depth * c.depth).clamp(0.1, 20.0);
        (self.chorus.base_ms, self.chorus.shared) = if midi { (MIDI_CHORUS.3, 0.0) } else { (12.0, 0.5) };
        self.delay.time_l = f.delay_time;
        self.delay.time_r = f.delay_time * 1.33;
        self.delay.feedback = f.delay_feedback;
        self.delay.level = if off { 0.0 } else { f.delay_level };
    }

    /// Noten, die noch auf ihr Sample warten
    #[cfg(test)]
    pub fn pending_notes(&self) -> usize {
        self.pending.len()
    }

    #[cfg(test)]
    pub fn active_voices(&self) -> usize {
        self.voices.iter().filter(|v| v.active).count()
    }

    /// In wie viele Zeitpunkte ein Block für samplegenaue Ereignisse höchstens geteilt werden
    /// soll: bei vielen Stimmen (auf mehrere Kerne verteilt) seltener, da jedes Teilstück die
    /// Kerne neu anwirft; im Black-MIDI-Modus gar nicht
    pub fn event_groups(&self) -> usize {
        if self.black_min_vel.is_some() {
            1
        } else if self.voices.len() >= PARALLEL_FROM {
            4
        } else {
            8
        }
    }

    /// Stimmen in der Liste (nach jedem Block nur noch laufende) – ohne Durchzählen
    pub fn voice_count(&self) -> usize {
        self.voices.len()
    }

    fn rand(&mut self) -> f32 {
        // xorshift
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.rng = x;
        (x >> 8) as f32 / (1u32 << 24) as f32
    }

    // ------------------------------------------------------------------
    // Bank/Programm
    // ------------------------------------------------------------------

    pub fn is_drum(&self, ch: usize) -> bool {
        let c = &self.channels[ch];
        match self.mode {
            // XG: Bank-MSB 126/127 wählt Schlagzeug (Kanal 10 steht nach dem Reset auf 127)
            SysMode::Xg => c.bank_msb == 127 || c.bank_msb == 126,
            // GM2: MSB 120 = Schlagzeug, MSB 121 = melodisch (auch auf Kanal 10)
            _ => match c.bank_msb {
                120 | 127 => true,
                121 => false,
                _ => c.drum_part,
            },
        }
    }

    /// Bank (MSB, LSB) und Programm eines Kanals
    pub fn program(&self, ch: usize) -> (u8, u8, u8) {
        let c = &self.channels[ch];
        (c.bank_msb, c.bank_lsb, c.program)
    }

    /// SoundFont-Banknummer, die ein Kanal gerade anspricht (128 = Schlagzeug)
    pub fn effective_bank(&self, ch: usize) -> u16 {
        if self.is_drum(ch) {
            return 128;
        }
        let c = &self.channels[ch];
        match c.bank_msb {
            0 | 121 => c.bank_lsb as u16,
            m => m as u16,
        }
    }

    fn resolve_preset(&mut self, ch: usize) {
        let drum = self.is_drum(ch);
        let bank = self.effective_bank(ch);
        let c = &self.channels[ch];
        let p = self.fonts.resolve(bank, c.program, drum, c.bank_msb == 127);
        if let (true, Some(p)) = (self.live, &p) {
            fontset::prefetch(p);
        }
        self.channels[ch].preset = p;
    }

    pub fn preset_name(&self, ch: usize) -> Option<String> {
        self.channels[ch].preset.as_ref().map(|p| p.name().to_string())
    }

    // ------------------------------------------------------------------
    // MIDI-Verarbeitung
    // ------------------------------------------------------------------

    pub fn midi(&mut self, msg: &[u8]) {
        let Some(&status) = msg.first() else { return };
        if status == 0xF0 {
            self.sysex(msg);
            return;
        }
        if !(0x80..0xF0).contains(&status) {
            return;
        }
        let ch = (status & 0x0F) as usize;
        let d1 = msg.get(1).copied().unwrap_or(0) & 0x7F;
        let d2 = msg.get(2).copied().unwrap_or(0) & 0x7F;
        match status & 0xF0 {
            0x80 => self.note_off(ch, d1),
            0x90 => {
                if d2 == 0 {
                    self.note_off(ch, d1)
                } else {
                    self.note_on(ch, d1, d2)
                }
            }
            0xA0 => {
                self.channels[ch].poly_pressure[d1 as usize] = d2;
                self.update_voices(ch, Some(d1));
            }
            0xB0 => self.control_change(ch, d1, d2),
            0xC0 => {
                self.channels[ch].program = d1;
                self.resolve_preset(ch);
            }
            0xD0 => {
                self.channels[ch].chan_pressure = d1;
                self.update_voices(ch, None);
            }
            0xE0 => {
                self.channels[ch].pitch_bend = ((d2 as u16) << 7) | d1 as u16;
                self.update_voices(ch, None);
            }
            _ => {}
        }
    }

    fn update_voices(&mut self, ch: usize, key: Option<u8>) {
        let c = &self.channels[ch];
        match key {
            Some(k) => for_key(&mut self.voices, &self.keymap, ch, k, |v| v.update_mods(&c.ctl(v.key))),
            None => for_channel(&mut self.voices, &self.keymap, ch, |v| v.update_mods(&c.ctl(v.key))),
        }
    }

    fn control_change(&mut self, ch: usize, cc: u8, val: u8) {
        let old = self.channels[ch].cc[cc as usize & 0x7F];
        self.apply_cc(ch, cc, val);
        if cc < 120 && old != val {
            self.cc_trigger(ch, cc, old, val);
        }
    }

    /// SFZ on_loccN/on_hiccN: Regionen starten, deren Reglerbereich der Wert gerade erreicht
    /// hat (z. B. Pedalgeräusch beim Treten und Loslassen des Haltepedals)
    fn cc_trigger(&mut self, ch: usize, cc: u8, old: u8, val: u8) {
        let Some(preset) = self.channels[ch].preset.clone() else { return };
        let p = preset.preset();
        let hits = |r: &Region| matches!(r.on_cc, Some((n, lo, hi)) if n == cc && (lo..=hi).contains(&val) && !(lo..=hi).contains(&old));
        if !p.regions.iter().any(hits) {
            return;
        }
        let sr = self.sr;
        let rnd = self.rand();
        let note_id = self.next_note_id();
        let ccs = self.channels[ch].cc;
        let started: Vec<usize> = p
            .regions
            .iter()
            .enumerate()
            .filter(|(_, r)| hits(r) && rnd >= r.lorand && rnd < r.hirand && r.cc_ok(&ccs))
            .map(|(i, _)| i)
            .collect();
        for i in started {
            let r = &p.regions[i];
            self.cut_group(ch, r.group, note_id, sr);
            // Ohne Taste: Grundton des Samples, volle Stärke (wie sfizz)
            self.start_voice(ch, &preset, i, r.root_key, 127, note_id, None, 1.0);
        }
    }

    /// SFZ group/off_by, SF2 exclusiveClass: Stimmen beenden, die von dieser Gruppe abgeschaltet werden
    fn cut_group(&mut self, ch: usize, group: u32, note_id: u64, sr: f32) {
        if group != 0 {
            for_channel(&mut self.voices, &self.keymap, ch, |v| {
                if v.off_by == group && v.note_id != note_id {
                    v.kill(sr);
                }
            });
        }
    }

    fn apply_cc(&mut self, ch: usize, cc: u8, val: u8) {
        let sr = self.sr;
        match cc {
            6 | 38 => {
                self.channels[ch].cc[cc as usize] = val;
                self.data_entry(ch, cc == 6, val);
                return;
            }
            96 | 97 => {
                let c = &mut self.channels[ch];
                if c.data_mode == DataMode::Rpn && c.rpn == (0, 0) {
                    let d = if cc == 96 { 1.0 } else { -1.0 };
                    c.pb_range = (c.pb_range + d).clamp(0.0, 48.0);
                    c.pb_set = true;
                    self.update_voices(ch, None);
                }
                return;
            }
            98 => {
                let c = &mut self.channels[ch];
                c.nrpn.1 = val;
                c.data_mode = DataMode::Nrpn;
            }
            99 => {
                let c = &mut self.channels[ch];
                c.nrpn.0 = val;
                c.data_mode = DataMode::Nrpn;
            }
            100 => {
                let c = &mut self.channels[ch];
                c.rpn.1 = val;
                c.data_mode = DataMode::Rpn;
            }
            101 => {
                let c = &mut self.channels[ch];
                c.rpn.0 = val;
                c.data_mode = DataMode::Rpn;
            }
            64 => {
                self.channels[ch].cc[64] = val;
                if val < 64 {
                    for_channel(&mut self.voices, &self.keymap, ch, |v| {
                        if v.sustained {
                            if !v.sostenuto {
                                v.release(sr);
                            } else {
                                v.sustained = false;
                            }
                        }
                    });
                }
                return;
            }
            66 => {
                let was = self.channels[ch].cc[66] >= 64;
                self.channels[ch].cc[66] = val;
                let now = val >= 64;
                if now && !was {
                    for_channel(&mut self.voices, &self.keymap, ch, |v| {
                        if !v.released {
                            v.sostenuto = true;
                        }
                    });
                } else if !now && was {
                    let sustain = self.channels[ch].sustain();
                    for_channel(&mut self.voices, &self.keymap, ch, |v| {
                        if v.sostenuto {
                            v.sostenuto = false;
                            if v.sustained && !sustain {
                                v.release(sr);
                            }
                        }
                    });
                }
                return;
            }
            84 => {
                self.channels[ch].porta_src = Some(val);
            }
            120 => {
                for_channel(&mut self.voices, &self.keymap, ch, |v| v.kill(sr));
                self.pending.retain(|p| p.ch as usize != ch);
                self.channels[ch].held = [(0, 0.0); 128];
                return;
            }
            121 => {
                self.channels[ch].reset_controllers();
                self.update_voices(ch, None);
                return;
            }
            123..=127 => {
                for_channel(&mut self.voices, &self.keymap, ch, |v| {
                    if !v.release_trigger {
                        v.release(sr);
                    }
                });
                self.pending.retain(|p| p.ch as usize != ch);
                self.channels[ch].held = [(0, 0.0); 128];
                return;
            }
            _ => {}
        }
        self.channels[ch].cc[cc as usize] = val;
        match cc {
            // Bankwahl wirkt erst beim nächsten Programmwechsel
            0 => self.channels[ch].bank_msb = val,
            32 => self.channels[ch].bank_lsb = val,
            _ => self.update_voices(ch, None),
        }
    }

    fn data_entry(&mut self, ch: usize, msb: bool, val: u8) {
        let c = &mut self.channels[ch];
        match c.data_mode {
            DataMode::Rpn => match c.rpn {
                (0, 0) => {
                    if msb {
                        c.pb_range = val as f32 + (c.pb_range.fract());
                    } else {
                        c.pb_range = c.pb_range.trunc() + val as f32 / 100.0;
                    }
                    c.pb_set = true;
                }
                (0, 1) => {
                    let v = ((c.cc[6] as u16) << 7) | c.cc[38] as u16;
                    c.fine_tune = (v as f32 - 8192.0) / 8192.0 * 100.0;
                }
                (0, 2) if msb => c.coarse_tune = val as f32 - 64.0,
                _ => {}
            },
            DataMode::Nrpn if msb && c.nrpn.0 == 1 => {
                // GS/XG-NRPN auf die Klangregler abbilden
                let target = match c.nrpn.1 {
                    0x08 => Some(76),
                    0x09 => Some(77),
                    0x0A => Some(78),
                    0x20 => Some(74),
                    0x21 => Some(71),
                    0x63 => Some(73),
                    0x64 => Some(75),
                    0x66 => Some(72),
                    _ => None,
                };
                if let Some(t) = target {
                    c.cc[t] = val;
                }
            }
            _ => {}
        }
        self.update_voices(ch, None);
    }

    fn sysex(&mut self, msg: &[u8]) {
        let m = msg;
        let is = |p: &[u8]| m.len() >= p.len() && &m[..p.len()] == p;
        // GM System On/Off, GM2
        if m.len() >= 6 && m[1] == 0x7E && m[3] == 0x09 {
            self.reset(SysMode::Gm);
            return;
        }
        // Master Volume (Universal Realtime)
        if m.len() >= 8 && m[1] == 0x7F && m[3] == 0x04 && m[4] == 0x01 {
            let v = ((m[6] as u16) << 7) | m[5] as u16;
            self.master_volume = v as f32 / 16383.0;
            return;
        }
        // Roland GS
        if m.len() >= 10 && m[1] == 0x41 && m[3] == 0x42 && m[4] == 0x12 {
            let addr = (m[5], m[6], m[7]);
            let val = m[8];
            match addr {
                (0x40, 0x00, 0x7F) => self.reset(SysMode::Gs),
                (0x40, 0x00, 0x04) => self.master_volume = val as f32 / 127.0,
                // Hall: Makro, Typ, Vorfilter, Pegel, Zeit
                (0x40, 0x01, 0x30..=0x34) => {
                    let r = &mut self.file_reverb;
                    match addr.2 {
                        0x30 => {
                            *r = FileReverb::gs_macro(val, *r);
                            self.file_fx_names.0 = Some(GS_REVERB_NAMES[val.min(7) as usize]);
                        }
                        0x31 => {
                            (r.room, r.damp_type) = FileReverb::gs_type(val);
                            self.file_fx_names.0 = Some(GS_REVERB_NAMES[val.min(7) as usize]);
                        }
                        0x32 => r.damp_lpf = FileReverb::gs_lpf(val),
                        0x33 => (r.level, r.level_set) = (val as f32 / 64.0, true),
                        _ => r.time = FileReverb::gs_time(val),
                    }
                    self.apply_fx();
                }
                // Chorus: Makro, Pegel, Geschwindigkeit, Tiefe
                (0x40, 0x01, 0x38 | 0x3A | 0x3D | 0x3E) => {
                    let c = &mut self.file_chorus;
                    match addr.2 {
                        0x38 => {
                            *c = FileChorus::gs_macro(val);
                            self.file_fx_names.1 = Some(GS_CHORUS_NAMES[val.min(7) as usize]);
                        }
                        0x3A => (c.level, c.level_set) = (val as f32 / 64.0, true),
                        0x3D => c.rate = FileChorus::gs_rate(val),
                        _ => c.depth = FileChorus::gs_depth(val),
                    }
                    self.apply_fx();
                }
                (0x40, b, 0x15) if b & 0xF0 == 0x10 => {
                    let p = (b & 0x0F) as usize;
                    let ch = match p {
                        0 => 9,
                        1..=9 => p - 1,
                        _ => p,
                    };
                    if ch < 16 {
                        self.channels[ch].drum_part = val != 0;
                        self.resolve_preset(ch);
                    }
                }
                _ => {}
            }
            return;
        }
        // Yamaha XG
        if is(&[0xF0, 0x43]) && m.len() >= 9 && m[3] == 0x4C {
            match (m[4], m[5], m[6]) {
                (0x00, 0x00, 0x7E) | (0x00, 0x00, 0x7F) => self.reset(SysMode::Xg),
                (0x00, 0x00, 0x04) => self.master_volume = m[7] as f32 / 127.0,
                // Hall: Typ (MSB, LSB) setzt Zeit und Dämpfung auf den Typ zurück
                (0x02, 0x01, 0x00) => {
                    let lsb = if m.len() >= 10 && m[8] < 0x80 { m[8] } else { 0 };
                    let (room, damp_type, on) = FileReverb::xg_type(m[7], lsb);
                    let r = &mut self.file_reverb;
                    (r.room, r.damp_type, r.damp_lpf, r.time, r.on) = (room, damp_type, 0.0, 0.0, on);
                    self.file_fx_names.0 = Some(xg_reverb_name(m[7], lsb));
                    self.apply_fx();
                }
                (0x02, 0x01, 0x02) => {
                    self.file_reverb.time = FileReverb::xg_time(m[7]);
                    self.apply_fx();
                }
                (0x02, 0x01, 0x0C) => {
                    (self.file_reverb.level, self.file_reverb.level_set) = (m[7] as f32 / 64.0, true);
                    self.apply_fx();
                }
                // Chorus: Typ (0 = kein Effekt; Flanger schneller und tiefer), Return
                (0x02, 0x01, 0x20) => {
                    let (rate, depth) = if m[7] == 0x43 { (0.5, 2.0) } else { (1.0, 1.0) };
                    let c = &mut self.file_chorus;
                    (c.on, c.rate, c.depth) = (m[7] != 0, rate, depth);
                    self.file_fx_names.1 = Some(match m[7] {
                        0x00 => "No Effect",
                        0x42 => "Celeste",
                        0x43 => "Flanger",
                        _ => "Chorus",
                    });
                    self.apply_fx();
                }
                (0x02, 0x01, 0x2C) => {
                    (self.file_chorus.level, self.file_chorus.level_set) = (m[7] as f32 / 64.0, true);
                    self.apply_fx();
                }
                _ => {}
            }
        }
    }

    /// Hall- und Chorus-Angaben der Datei vergessen (neues Lied, Sprung: die SysEx-Befehle bis
    /// zur neuen Stelle werden danach erneut gesendet)
    pub fn reset_file_fx(&mut self) {
        self.file_reverb = FileReverb::NEUTRAL;
        self.file_chorus = FileChorus::NEUTRAL;
        self.file_fx_names = (None, None);
        self.apply_fx();
    }

    /// Für die Anzeige: Systemmodus (GM/GS/XG), Halltyp und Chorusart, die die Datei verlangt.
    /// `None` = die Datei legt nichts fest
    pub fn file_fx_info(&self) -> (SysMode, Option<&'static str>, Option<&'static str>) {
        (self.mode, self.file_fx_names.0, self.file_fx_names.1)
    }

    /// Alle Kanäle zurücksetzen (GM/GS/XG-Reset)
    pub fn reset(&mut self, mode: SysMode) {
        let sr = self.sr;
        for v in self.voices.iter_mut() {
            v.kill(sr);
        }
        self.pending.clear();
        self.mode = mode;
        self.master_volume = 1.0;
        // Hall- und Chorus-Angaben der vorigen Datei gelten nicht weiter
        self.reset_file_fx();
        for ch in 0..16 {
            let mut c = Channel::new(ch);
            if mode == SysMode::Xg && ch == 9 {
                c.bank_msb = 127;
            }
            c.tremolo_phase = self.channels[ch].tremolo_phase;
            c.mix = self.channels[ch].mix;
            self.channels[ch] = c;
            self.resolve_preset(ch);
        }
    }

    /// Verstärkung eines Kanals aus dem Kanalmixer; gilt samt Hall-, Chorus- und Delay-Anteil
    pub fn set_channel_mix(&mut self, ch: usize, gain: f32) {
        self.channels[ch].mix = gain;
    }

    /// Sofortige Stille
    pub fn all_sound_off(&mut self) {
        let sr = self.sr;
        for v in self.voices.iter_mut() {
            v.kill(sr);
        }
        self.pending.clear();
    }

    fn note_off(&mut self, ch: usize, key: u8) {
        let sr = self.sr;
        // Nur die älteste Note: die mit der kleinsten Nummer unter den noch gehaltenen
        let oldest = self.note_off_oldest.then(|| {
            let mut m = u64::MAX;
            for_key(&mut self.voices, &self.keymap, ch, key, |v| {
                if !v.released && !v.release_trigger && !v.sustained {
                    m = m.min(v.note_id);
                }
            });
            m
        });
        // Noch nicht gestartete Note: entfällt (sonst bliebe sie ohne Note-Off hängen)
        match oldest {
            None => self.pending.retain(|p| p.release || p.ch as usize != ch || p.key != key),
            Some(u64::MAX) => {
                if let Some(i) = self.pending.iter().position(|p| !p.release && p.ch as usize == ch && p.key == key) {
                    self.pending.remove(i);
                }
            }
            Some(_) => {}
        }
        // MIDI-Effekte aus: auch Halte- und Sostenuto-Pedal wirken nicht
        let pedals = !self.fx.midi_fx_off;
        let sustain = pedals && self.channels[ch].sustain();
        for_key(&mut self.voices, &self.keymap, ch, key, |v| {
            if v.released || v.release_trigger || oldest.is_some_and(|m| v.note_id != m) {
                return;
            }
            if sustain || (v.sostenuto && pedals) {
                v.sustained = true;
            } else {
                v.release(sr);
            }
        });
        let (vel, t0) = self.channels[ch].held[key as usize];
        self.channels[ch].held[key as usize] = (0, 0.0);
        // Loslass-Samples (SFZ trigger=release)
        let Some(preset) = self.channels[ch].preset.clone() else { return };
        if vel == 0 {
            return;
        }
        let held_for = (self.time - t0).max(0.0) as f32;
        let note_id = self.next_note_id();
        let cc = self.channels[ch].cc;
        let regions: Vec<usize> = preset
            .preset()
            .regions
            .iter()
            .enumerate()
            .filter(|(_, r)| r.trigger == Trigger::Release && r.matches(key, vel) && r.cc_ok(&cc))
            .map(|(i, _)| i)
            .collect();
        for i in regions {
            let r = &preset.preset().regions[i];
            let rt_gain = if r.rt_decay > 0.0 { 10f32.powf(-r.rt_decay * held_for / 20.0) } else { 1.0 };
            if rt_gain < 0.001 {
                continue;
            }
            self.start_voice(ch, &preset, i, key, vel, note_id, None, rt_gain);
        }
    }

    fn next_note_id(&mut self) -> u64 {
        self.note_serial += 1;
        self.note_serial
    }

    fn note_on(&mut self, ch: usize, key: u8, vel: u8) {
        let sr = self.sr;
        let Some(preset) = self.channels[ch].preset.clone() else {
            return;
        };
        let p = preset.preset();

        if let Some(s) = self.scouted.as_deref_mut() {
            // Probelauf: alles, was diese Taste mit diesem Anschlag je auslösen kann – auch
            // Loslass-Samples und die übrigen Aufnahmen einer Round-Robin-Gruppe
            if s.notes.insert((Arc::as_ptr(&preset.font) as usize, preset.idx, key, vel)) {
                p.regions.iter().filter(|r| r.matches(key, vel)).for_each(|r| s.add(&r.wave));
            }
            return;
        }

        // Tastenumschaltung (SFZ sw_last)
        let has_sw = p.regions.iter().any(|r| r.is_keyswitched() && key >= r.sw_lokey && key <= r.sw_hikey);
        if has_sw && p.regions.iter().any(|r| r.sw_last == Some(key)) {
            self.channels[ch].keyswitch = Some(key);
        }

        if let Some(min) = self.black_min_vel {
            // Black-MIDI-Modus: sehr leise Noten auslassen; die alten Stimmen derselben Taste
            // verstummen sofort, so bleibt die Stimmenzahl je Taste begrenzt
            if vel < min {
                return;
            }
            for_key(&mut self.voices, &self.keymap, ch, key, |v| {
                if !v.dying() {
                    v.kill(sr);
                }
            });
        }
        // Sonst klingt bei erneutem Anschlag derselben Taste die alte Note weiter, auch mit
        // Haltepedal (wie BASSMIDI/VirtualMIDISynth); verdoppelte Noten klingen doppelt laut

        // Legato: eine andere Taste dieses Kanals wird noch gehalten (wie sfizz)
        let legato = self.channels[ch].held.iter().enumerate().any(|(k, h)| k != key as usize && h.0 > 0);
        let c = &mut self.channels[ch];
        let keyswitch = c.keyswitch;
        c.held[key as usize] = (vel, self.time);

        // Portamento
        let porta_on = c.cc[65] >= 64;
        let src = c.porta_src.take().or(if porta_on { c.last_note } else { None });
        c.last_note = Some(key);
        let porta = match src {
            Some(s) if s != key => {
                let secs = 0.005 * 2f32.powf(c.cc[5] as f32 / 12.0);
                Some(((s as f32 - key as f32) * 100.0, secs.min(8.0)))
            }
            _ => None,
        };

        let rnd = self.rand();
        let note_id = self.next_note_id();
        let cc = self.channels[ch].cc;
        let mut started = Vec::new();
        for (i, r) in p.regions.iter().enumerate() {
            if key < r.key_lo || key > r.key_hi || r.trigger == Trigger::Release {
                continue;
            }
            // Round-Robin: jede Region zählt die Noten in ihrem Tastenbereich selbst
            // (wie sfizz), damit jede Taste ihre Aufnahmen der Reihe nach durchläuft
            let seq_ok = r.seq_length <= 1
                || r.seq_counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % r.seq_length + 1 == r.seq_position;
            if !seq_ok || !r.matches(key, vel) || !r.cc_ok(&cc) {
                continue;
            }
            match r.trigger {
                Trigger::First if legato => continue,
                Trigger::Legato if !legato => continue,
                _ => {}
            }
            if let Some(sw) = r.sw_last {
                // Ohne gewählten Schalter gilt die tiefste Schaltgruppe
                let active = keyswitch.or_else(|| p.regions.iter().filter_map(|x| x.sw_last).min());
                if active != Some(sw) {
                    continue;
                }
            }
            if rnd < r.lorand || rnd >= r.hirand {
                continue;
            }
            started.push(i);
        }
        for i in started {
            self.cut_group(ch, p.regions[i].group, note_id, sr);
            self.start_voice(ch, &preset, i, key, vel, note_id, porta, 1.0);
        }
    }

    /// Wirksame Stimmengrenze: Einstellung, live zusätzlich durch den Überlastschutz begrenzt
    fn voice_limit(&self) -> usize {
        if self.blocking_load {
            self.max_voices
        } else {
            self.max_voices.min(self.cpu_cap)
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn start_voice(&mut self, ch: usize, preset: &PresetRef, ri: usize, key: u8, vel: u8, note_id: u64, porta: Option<(f32, f32)>, rt_gain: f32) {
        let r = &preset.preset().regions[ri];
        if let Some(s) = self.scouted.as_deref_mut() {
            s.add(&r.wave); // Pedalgeräusche und Ähnliches
            return;
        }
        let play = match r.wave.playable() {
            Some(p) if !(p.more && self.blocking_load) => p,
            None if r.wave.lazy.is_none() => return,
            // Offline: auf das ganze Sample warten, sonst entstünden Lücken
            _ if self.blocking_load => match r.wave.wait_full() {
                Some(p) => model::Play { total: p.frames(), pcm: p, more: false },
                None => return,
            },
            _ => {
                // Noch nicht einmal der Anfang ist da: Sample im Hintergrund holen (live zuerst
                // dieses, dann den Rest des Instruments) und die Note zurückstellen
                r.wave.want(r.start as usize + stream::AHEAD_FRAMES);
                r.wave.request_full();
                if self.live {
                    fontset::prefetch(preset);
                }
                if !r.wave.failed.load(std::sync::atomic::Ordering::Relaxed) && self.pending.len() < 256 {
                    self.pending.push(Pending {
                        ch: ch as u8,
                        preset: preset.clone(),
                        region: ri,
                        key,
                        vel,
                        note_id,
                        porta,
                        rt_gain,
                        since: self.time,
                        release: r.trigger == Trigger::Release || r.on_cc.is_some(),
                    });
                }
                return;
            }
        };
        // Notbremse bei riesigen Notenmengen in einem einzigen Block (Black MIDI): über das
        // Doppelte der Grenze hinaus werden neue Stimmen gar nicht erst angelegt. Sonst wird
        // erst vor dem nächsten Block auf die Grenze gekürzt (enforce_limit).
        if self.voices.len() >= self.voice_limit().saturating_mul(2).saturating_add(256) {
            return;
        }
        // Nachgeladenes Sample: den Rest anfordern, Zeitpunkt merken (gegen frühes Freigeben)
        let src = r.wave.lazy.is_some().then(|| r.wave.clone());
        if let Some(w) = &src {
            w.touch();
            if play.more {
                w.want(r.start as usize + stream::AHEAD_FRAMES);
                w.request_full();
            }
        }
        self.serial += 1;
        let c = &self.channels[ch];
        let Some(mut v) = Voice::start(r, play, src, ch as u8, key, vel, self.serial, note_id, &c.ctl(key), self.sr, porta, rt_gain) else {
            return;
        };
        v.set_lean(self.black_min_vel.is_some());
        v.set_interp(self.interp);
        self.keymap[ch * 128 + key as usize].push(self.voices.len() as u32);
        self.voices.push(v);
    }

    /// Kürzt auf die Stimmengrenze. Zuerst fallen losgelassene, dann gehaltene (Pedal), dann
    /// gespielte Stimmen, jeweils die leisesten und ältesten. Noch nie erklungene neue Stimmen
    /// haben Vorrang; müssen sie doch weichen, verschwinden sie sofort (ohne Knacken, da stumm),
    /// alle anderen werden schnell ausgeblendet.
    fn enforce_limit(&mut self) {
        let limit = self.voice_limit();
        let dying = self.voices.iter().filter(|v| v.dying()).count();
        let alive = self.voices.len() - dying;
        if alive <= limit {
            return;
        }
        let excess = alive - limit;
        let fresh_from = self.fresh_from;
        let mut s = std::mem::take(&mut self.steal_scratch);
        s.clear();
        s.extend(self.voices.iter().enumerate().filter(|(_, v)| !v.dying()).map(|(i, v)| {
            let (class, level) = if v.serial > fresh_from {
                (3, v.vel as f32 / 127.0)
            } else if v.released {
                (0, v.level())
            } else if v.sustained {
                (1, v.level())
            } else {
                (2, v.level())
            };
            (class, level, v.serial, i as u32)
        }));
        let cmp = |a: &(u8, f32, u64, u32), b: &(u8, f32, u64, u32)| {
            a.0.cmp(&b.0).then(a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal)).then(a.2.cmp(&b.2))
        };
        if excess < s.len() {
            s.select_nth_unstable_by(excess, cmp);
        }
        let sr = self.sr;
        for &(class, _, _, i) in &s[..excess.min(s.len())] {
            let v = &mut self.voices[i as usize];
            if class == 3 {
                v.active = false;
            } else {
                v.kill(sr);
            }
        }
        self.steal_scratch = s;
        // Viele gleichzeitig ausblendende Stimmen kosten auch Rechenzeit: notfalls sofort beenden
        if dying + excess > limit / 2 + 64 {
            for v in self.voices.iter_mut().filter(|v| v.dying()) {
                if v.level() < 0.05 {
                    v.active = false;
                }
            }
        }
    }

    /// Überlastschutz (nur live): steigt die Rechenzeit über die eingestellte Grenze, sinkt die
    /// Grenze unter die aktuelle Stimmenzahl; bei wenig Last wächst sie langsam wieder
    fn guard_load(&mut self, inst: f32) {
        self.load = self.load * 0.92 + inst.min(4.0) * 0.08;
        if self.blocking_load {
            return;
        }
        let high = self.load_high;
        if high <= 0.0 {
            return;
        }
        if self.guard_hold > 0 {
            self.guard_hold -= 1;
            return;
        }
        let alive = self.voices.len();
        if self.load > high && alive > 32 {
            let target = (alive as f32 * (high * 0.85 / self.load)).max(32.0) as usize;
            self.cpu_cap = self.cpu_cap.min(target);
            // Ausblendende Stimmen kosten noch kurz Zeit: erst danach wieder messen
            self.guard_hold = 8;
        } else if self.load < high * LOAD_LOW_FACTOR && self.cpu_cap != usize::MAX {
            self.cpu_cap = self.cpu_cap.saturating_add((self.cpu_cap / 32).max(8));
            if self.cpu_cap >= self.max_voices {
                self.cpu_cap = usize::MAX;
            }
        }
    }

    /// Beendete Stimmen entfernen und das Tastenverzeichnis neu aufbauen
    fn compact(&mut self) {
        let before = self.voices.len();
        self.voices.retain(|v| v.active);
        if self.voices.len() != before {
            for b in &mut self.keymap {
                b.clear();
            }
            for (i, v) in self.voices.iter().enumerate() {
                self.keymap[v.channel as usize * 128 + v.key as usize].push(i as u32);
            }
        }
    }

    // ------------------------------------------------------------------
    // Klangerzeugung
    // ------------------------------------------------------------------

    /// Rechnet Audio und addiert es in `left`/`right`.
    pub fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        let n = left.len().min(right.len());
        let mut off = 0;
        while off < n {
            let len = (n - off).min(BLOCK);
            self.render_block(&mut left[off..off + len], &mut right[off..off + len]);
            off += len;
        }
    }

    /// Zurückgestellte Noten starten, deren Sample inzwischen geladen ist
    fn start_pending(&mut self) {
        let mut i = 0;
        while i < self.pending.len() {
            let p = &self.pending[i];
            let w = &p.preset.preset().regions[p.region].wave;
            if w.playable().is_some() {
                let p = self.pending.remove(i);
                let before = self.serial;
                self.start_voice(p.ch as usize, &p.preset, p.region, p.key, p.vel, p.note_id, p.porta, p.rt_gain);
                // Im Lied zählt der Takt: verspätete Noten steigen mittendrin ein. Live gespielt
                // beginnt der Ton von vorn, sonst fehlte ihm der Anschlag.
                let late = self.time - p.since;
                if !self.live && late > LATE_START && self.serial != before {
                    if let Some(v) = self.voices.last_mut() {
                        v.catch_up(&self.channels[p.ch as usize].ctl(p.key), late as f32, self.sr);
                    }
                }
            } else if w.failed.load(std::sync::atomic::Ordering::Relaxed) || self.time - p.since > PENDING_MAX_WAIT {
                self.pending.remove(i);
            } else {
                i += 1;
            }
        }
    }

    fn render_block(&mut self, out_l: &mut [f32], out_r: &mut [f32]) {
        let n = out_l.len();
        let sr = self.sr;
        if !self.pending.is_empty() {
            self.start_pending();
        }
        self.enforce_limit();
        self.time += n as f64 / sr as f64;
        self.ch_used = [false; 16];
        self.rev_bus[..n].fill(0.0);
        self.cho_bus[..n].fill(0.0);

        let t0 = std::time::Instant::now();
        if !self.voices.is_empty() {
            for ch in 0..16 {
                self.ch_l[ch][..n].fill(0.0);
                self.ch_r[ch][..n].fill(0.0);
            }
            let channels = &self.channels;
            if self.voices.len() >= PARALLEL_FROM {
                // Auf alle Kerne verteilen: jede Gruppe rechnet in eigene Puffer, dann wird summiert
                use rayon::prelude::*;
                let pool = if self.blocking_load { offline_pool() } else { pool() };
                let chunk = (self.voices.len() / (pool.current_num_threads() * 2)).max(32);
                let voices = &mut self.voices;
                let mix = pool.install(|| {
                    voices
                        .par_chunks_mut(chunk)
                        .map(|vs| {
                            let mut m = Mix::zero();
                            for v in vs.iter_mut().filter(|v| v.active) {
                                let ch = v.channel as usize;
                                m.used[ch] = true;
                                let ctl = channels[ch].ctl(v.key);
                                v.render(&ctl, n, sr, &mut m.l[ch][..n], &mut m.r[ch][..n], &mut m.rev[..n], &mut m.cho[..n]);
                            }
                            m
                        })
                        .reduce(Mix::zero, Mix::add)
                });
                for ch in 0..16 {
                    if mix.used[ch] {
                        self.ch_used[ch] = true;
                        self.ch_l[ch][..n].copy_from_slice(&mix.l[ch][..n]);
                        self.ch_r[ch][..n].copy_from_slice(&mix.r[ch][..n]);
                    }
                }
                self.rev_bus[..n].copy_from_slice(&mix.rev[..n]);
                self.cho_bus[..n].copy_from_slice(&mix.cho[..n]);
            } else {
                for v in self.voices.iter_mut().filter(|v| v.active) {
                    let ch = v.channel as usize;
                    self.ch_used[ch] = true;
                    let ctl = channels[ch].ctl(v.key);
                    v.render(&ctl, n, sr, &mut self.ch_l[ch][..n], &mut self.ch_r[ch][..n], &mut self.rev_bus[..n], &mut self.cho_bus[..n]);
                }
            }
        }
        let load = t0.elapsed().as_secs_f32() / (n as f32 / sr);
        #[cfg(test)]
        let load = self.test_load.unwrap_or(load);
        self.guard_load(load);
        self.fresh_from = self.serial;
        self.compact();

        let gain = self.gain * self.master_volume * OUTPUT_TRIM;
        self.dly_l[..n].fill(0.0);
        self.dly_r[..n].fill(0.0);
        let mut delay_used = false;
        let fx_on = !self.fx.midi_fx_off;
        for ch in 0..16 {
            if !self.ch_used[ch] {
                continue;
            }
            let c = &mut self.channels[ch];
            let (l, r) = (&mut self.ch_l[ch][..n], &mut self.ch_r[ch][..n]);
            // Tremolo (CC92)
            let trem = c.cc[92] as f32 / 127.0;
            if trem > 0.0 && fx_on {
                let inc = 5.5 / sr;
                for i in 0..n {
                    c.tremolo_phase = (c.tremolo_phase + inc).fract();
                    let m = 1.0 - trem * 0.8 * (0.5 + 0.5 * (c.tremolo_phase * std::f32::consts::TAU).sin());
                    l[i] *= m;
                    r[i] *= m;
                }
            }
            // Phaser (CC95)
            let ph = c.cc[95] as f32 / 127.0;
            if ph > 0.0 && fx_on {
                c.phaser.process(l, r, ph, sr);
            }
            // Delay-Anteil (CC94)
            let dly = c.cc[94] as f32 / 127.0;
            if dly > 0.0 && fx_on {
                delay_used = true;
                for i in 0..n {
                    self.dly_l[i] += l[i] * dly;
                    self.dly_r[i] += r[i] * dly;
                }
            }
            for i in 0..n {
                out_l[i] += l[i] * gain;
                out_r[i] += r[i] * gain;
            }
        }

        // Effekt-Busse (laufen weiter, damit der Hall ausklingt)
        let mut fx_l = [0f32; BLOCK];
        let mut fx_r = [0f32; BLOCK];
        self.reverb.process(&self.rev_bus[..n], &mut fx_l[..n], &mut fx_r[..n]);
        self.chorus.process(&self.cho_bus[..n], &mut fx_l[..n], &mut fx_r[..n]);
        let _ = delay_used;
        self.delay.process(&self.dly_l[..n], &self.dly_r[..n], &mut fx_l[..n], &mut fx_r[..n]);
        for i in 0..n {
            out_l[i] += fx_l[i] * gain;
            out_r[i] += fx_r[i] * gain;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fontset::SoundFontEntry;

    /// Kleines SFZ-Instrument (Sinus, eigene WAV-Datei) in einem eigenen Temp-Ordner
    fn sfz_font(name: &str) -> Arc<FontSet> {
        sfz_text_font(name, "<region> sample=sinus.wav pitch_keycenter=69\n")
    }

    fn sfz_text_font(name: &str, sfz: &str) -> Arc<FontSet> {
        let dir = crate::testutil::test_dir(&format!("synth-{name}"));
        let spec = hound::WavSpec { channels: 1, sample_rate: 44100, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
        let mut w = hound::WavWriter::create(dir.join("sinus.wav"), spec).unwrap();
        for i in 0..44100 {
            w.write_sample((12000.0 * (i as f32 * std::f32::consts::TAU / 100.0).sin()) as i16).unwrap();
        }
        w.finalize().unwrap();
        std::fs::write(dir.join("test.sfz"), sfz).unwrap();
        let set = FontSet::load(&[SoundFontEntry::new(dir.join("test.sfz"))], |_, _, _| {});
        assert!(set.errors.is_empty(), "{:?}", set.errors);
        Arc::new(set)
    }

    fn loudness(s: &mut Synth, blocks: usize) -> f32 {
        let (mut l, mut r) = ([0f32; 64], [0f32; 64]);
        let mut peak = 0f32;
        for _ in 0..blocks {
            l.fill(0.0);
            r.fill(0.0);
            s.render(&mut l, &mut r);
            peak = l.iter().chain(r.iter()).fold(peak, |m, v| m.max(v.abs()));
        }
        peak
    }

    /// Synth, dessen einziges Sample noch nicht geladen ist und vom Hintergrund-Thread
    /// auch nicht geladen wird, bis der Test es selbst lädt
    fn held_back(name: &str) -> (Synth, Arc<model::Wave>) {
        use std::sync::atomic::Ordering;
        let fonts = sfz_font(name);
        let wave = fonts.fonts[0].presets[0].regions[0].wave.clone();
        assert!(wave.get().is_none(), "ohne Vorladen liegt das Sample noch auf der Platte");
        // „lädt schon“: Vorab- und Nachlade-Threads halten sich raus
        wave.loading.store(true, Ordering::SeqCst);
        wave.requested.store(true, Ordering::SeqCst);
        (Synth::new(48000.0, fonts), wave)
    }

    fn finish_loading(wave: &Arc<model::Wave>) {
        use std::sync::atomic::Ordering;
        wave.loading.store(false, Ordering::SeqCst);
        wave.requested.store(false, Ordering::SeqCst);
        wave.ensure_head();
        assert!(wave.playable().is_some());
        assert!(wave.get().is_none(), "nur der Anfang, nicht das ganze Sample");
    }

    #[test]
    fn first_note_waits_for_its_sample() {
        let (mut s, wave) = held_back("pending");
        s.midi(&[0x90, 69, 110]);
        assert_eq!(loudness(&mut s, 10), 0.0);
        assert_eq!((s.active_voices(), s.pending.len()), (0, 1), "Note wartet auf das Sample");
        finish_loading(&wave);
        assert!(loudness(&mut s, 10) > 0.01, "zurückgestellte Note erklingt, sobald das Sample da ist");
        assert_eq!((s.active_voices(), s.pending.len()), (1, 0));
        s.midi(&[0x80, 69, 0]);
        loudness(&mut s, 2000);
        assert_eq!(s.active_voices(), 0, "Note-Off beendet sie wie jede andere");
    }

    #[test]
    fn released_before_loading_never_sounds() {
        let (mut s, wave) = held_back("dropped");
        s.midi(&[0x90, 69, 110]);
        s.midi(&[0x80, 69, 0]);
        finish_loading(&wave);
        assert_eq!(loudness(&mut s, 50), 0.0, "losgelassene Note darf nicht nachträglich hängen bleiben");
        assert_eq!((s.active_voices(), s.pending.len()), (0, 0));
    }

    #[test]
    fn waiting_note_gives_up_after_a_second() {
        let (mut s, wave) = held_back("timeout");
        s.midi(&[0x90, 69, 110]);
        loudness(&mut s, (48000.0 * PENDING_MAX_WAIT / 64.0) as usize + 10);
        assert!(s.pending.is_empty(), "zu spät: verworfen statt verspätet");
        finish_loading(&wave);
        assert_eq!(loudness(&mut s, 10), 0.0);
    }

    /// Synth ohne Hall/Chorus, Samples sofort geladen
    fn dry(font: Arc<FontSet>) -> Synth {
        let mut s = Synth::new(48000.0, font);
        s.set_blocking_load(true);
        s.midi(&[0xB0, 91, 0]);
        s.midi(&[0xB0, 93, 0]);
        s
    }

    /// Spielt eine Note kurz an und gibt ihre Lautstärke zurück
    fn strike(s: &mut Synth, key: u8) -> f32 {
        s.midi(&[0x90, key, 127]);
        loudness(s, 10);
        let peak = loudness(s, 10);
        s.midi(&[0x80, key, 0]);
        loudness(s, 200);
        peak
    }

    #[test]
    fn pedal_layers_play_one_at_a_time() {
        // Wie „Piano in 162“: Aufnahme ohne Pedal (hicc64=63) und mit Pedal (locc64=64)
        let mut s = dry(sfz_text_font(
            "pedal",
            "<region> sample=sinus.wav key=60 hicc64=63\n<region> sample=sinus.wav key=60 locc64=64 volume=-24\n",
        ));
        s.midi(&[0x90, 60, 100]);
        assert_eq!(s.active_voices(), 1, "ohne Pedal nur die Aufnahme ohne Pedal");
        let loud = loudness(&mut s, 20);
        s.midi(&[0x80, 60, 0]);
        loudness(&mut s, 200);
        s.midi(&[0xB0, 64, 127]);
        s.midi(&[0x90, 60, 100]);
        assert_eq!(s.active_voices(), 1, "mit Pedal nur die Aufnahme mit Pedal");
        let quiet = loudness(&mut s, 20);
        assert!(quiet < loud * 0.2, "die leisere Pedal-Aufnahme klingt: {quiet} gegen {loud}");
    }

    #[test]
    fn pedal_noise_on_press_and_release() {
        // Wie Salamander: Pedalgeräusche über on_locc64/on_hicc64, ohne Tastenbereich
        let mut s = dry(sfz_text_font(
            "pedalnoise",
            "<group> lokey=-1 hikey=-1 group=1 off_by=2 on_locc64=126 on_hicc64=127\n<region> sample=sinus.wav\n\
             <group> lokey=-1 hikey=-1 group=2 on_locc64=0 on_hicc64=1\n<region> sample=sinus.wav\n",
        ));
        s.midi(&[0x90, 60, 100]);
        assert_eq!(s.active_voices(), 0, "Pedalgeräusche spielen nie auf Tastendruck");
        s.midi(&[0xB0, 64, 127]);
        assert_eq!(s.active_voices(), 1, "Pedal getreten");
        s.midi(&[0xB0, 64, 126]);
        assert_eq!(s.active_voices(), 1, "noch im Bereich: kein zweites Geräusch");
        s.midi(&[0xB0, 123, 0]);
        assert_eq!(s.active_voices(), 1, "„Alle Noten aus“ beendet kein Pedalgeräusch");
        s.midi(&[0xB0, 64, 0]);
        loudness(&mut s, 50);
        assert_eq!(s.active_voices(), 1, "Pedal losgelassen: Geräusch des Loslassens beendet das des Tretens (off_by)");
    }

    #[test]
    fn round_robin_counts_per_key() {
        let mut s = dry(sfz_text_font(
            "roundrobin",
            "<group> key=62 seq_length=3\n\
             <region> sample=sinus.wav seq_position=1\n\
             <region> sample=sinus.wav seq_position=2 volume=-12\n\
             <region> sample=sinus.wav seq_position=3 volume=-24\n\
             <group>\n<region> sample=sinus.wav key=64\n",
        ));
        let mut levels = Vec::new();
        for _ in 0..4 {
            levels.push(strike(&mut s, 62));
            strike(&mut s, 64); // andere Taste darf die Reihenfolge nicht verschieben
        }
        assert!(levels[0] > levels[1] * 3.0 && levels[1] > levels[2] * 3.0, "1, 2, 3 der Reihe nach: {levels:?}");
        assert!((levels[3] - levels[0]).abs() < levels[0] * 0.05, "danach wieder von vorn: {levels:?}");
    }

    fn looped(name: &str) -> Arc<FontSet> {
        sfz_text_font(name, "<region> sample=sinus.wav loop_mode=loop_continuous loop_start=0 loop_end=44099\n")
    }

    #[test]
    fn limit_keeps_newest_notes() {
        let mut s = dry(looped("limit"));
        s.set_max_voices(16);
        for k in 20..36u8 {
            s.midi(&[0x90, k, 100]);
        }
        loudness(&mut s, 2);
        assert_eq!(s.active_voices(), 16);
        // Vier neue Töne: die vier ältesten weichen (schnell ausgeblendet), die neuen bleiben
        for k in 60..64u8 {
            s.midi(&[0x90, k, 100]);
        }
        loudness(&mut s, 1);
        let alive: Vec<u8> = s.voices.iter().filter(|v| v.active && !v.dying()).map(|v| v.key).collect();
        assert_eq!(alive.len(), 16);
        assert!((60..64).all(|k| alive.contains(&k)), "neue Töne bleiben: {alive:?}");
        assert!((20..24).all(|k| !alive.contains(&k)), "älteste Töne weichen: {alive:?}");
        loudness(&mut s, 20);
        assert_eq!(s.active_voices(), 16, "ausgeblendete Stimmen sind weg");
        // Note-Off findet seine Stimme auch nach dem Aufräumen über das Tastenverzeichnis
        s.midi(&[0x80, 30, 0]);
        loudness(&mut s, 20);
        assert_eq!(s.active_voices(), 15);
    }

    #[test]
    fn burst_beyond_limit_drops_silently() {
        let mut s = dry(looped("burst"));
        s.set_max_voices(16);
        // 2048 Noten in einem Block (Black MIDI): nur 16 klingen, der Rest verschwindet sofort
        for ch in 0..16u8 {
            for k in 0..128u8 {
                s.midi(&[0x90 | ch, k, 1 + (k % 127)]);
            }
        }
        assert!(s.voices.len() <= 16 * 2 + 256, "Notbremse begrenzt den Speicher");
        loudness(&mut s, 1);
        assert_eq!(s.active_voices(), 16);
        assert!(s.voices.iter().all(|v| !v.dying()), "nie erklungene Stimmen werden nicht ausgeblendet, sondern entfallen");
    }

    #[test]
    fn overload_guard_lowers_and_restores_limit() {
        let mut s = Synth::new(48000.0, looped("guard"));
        s.set_blocking_load(true);
        s.set_max_voices(2000);
        for ch in 0..16u8 {
            for k in 0..64u8 {
                s.midi(&[0x90 | ch, k, 100]);
            }
        }
        s.set_blocking_load(false); // live
        // Zwischen den beiden Schwellen: der Schutz greift nicht und gibt nichts frei
        s.test_load = Some(0.6);
        loudness(&mut s, 1);
        let n = s.active_voices();
        assert_eq!(n, 15 * 64, "Kanal 10 ist Schlagzeug und im Test-Instrument leer");
        // Künstlich gemessene Überlast: Grenze fällt unter die Stimmenzahl
        for _ in 0..40 {
            s.guard_load(2.0);
        }
        assert!(s.overloaded() && s.cpu_cap < n, "Grenze {} bei {n} Stimmen", s.cpu_cap);
        // Die geglättete Auslastung klingt ab, danach bleibt die Grenze stehen und wird eingehalten
        loudness(&mut s, 60);
        let cap = s.cpu_cap;
        loudness(&mut s, 30);
        assert_eq!(s.cpu_cap, cap, "zwischen den Schwellen ändert sich nichts");
        assert!(s.overloaded() && s.active_voices() <= cap, "{} Stimmen bei Grenze {cap}", s.active_voices());
        // Entlastung: Grenze wächst wieder bis zur Einstellung
        for _ in 0..2000 {
            s.guard_load(0.0);
        }
        assert!(!s.overloaded());
    }

    #[test]
    fn black_midi_mode_bounds_voices() {
        // Langer Ausklang (5 s bis −100 dB), damit losgelassene Stimmen lange weiterklingen
        let mut s = dry(sfz_text_font("black", "<region> sample=sinus.wav loop_mode=loop_continuous loop_start=0 loop_end=44099 ampeg_release=5\n"));
        s.set_max_voices(100_000);
        // Normal: jeder neue Anschlag derselben Taste klingt neben den alten weiter aus
        for _ in 0..10 {
            s.midi(&[0x90, 60, 100]);
            loudness(&mut s, 1);
        }
        assert_eq!(s.active_voices(), 10);
        // Black-MIDI-Modus: die alten Stimmen der Taste verstummen sofort
        s.all_sound_off();
        loudness(&mut s, 20);
        s.set_black_midi(Some(10));
        for _ in 0..10 {
            s.midi(&[0x90, 60, 100]);
            loudness(&mut s, 1);
        }
        loudness(&mut s, 10);
        assert_eq!(s.active_voices(), 1);
        // Sehr leise Noten entfallen ganz
        s.midi(&[0x90, 61, 9]);
        assert_eq!(s.active_voices(), 1);
        s.midi(&[0x90, 62, 10]);
        assert_eq!(s.active_voices(), 2);
        // Klingt weiterhin, nur schlichter gerechnet
        assert!(loudness(&mut s, 8) > 0.01);
        // Ausklingen endet unter −60 dB (nach höchstens 3 s) statt erst bei −100 dB (5 s)
        s.midi(&[0xB0, 123, 0]);
        let mut blocks = 0;
        while s.active_voices() > 0 && blocks < 6000 {
            loudness(&mut s, 1);
            blocks += 1;
        }
        let secs = blocks as f32 * 64.0 / 48000.0;
        assert!(s.active_voices() == 0 && secs < 3.1, "alle Stimmen enden früh: {secs} s");
        assert!(secs > 1.0, "aber nicht abrupt: {secs} s");
    }

    #[test]
    fn reverb_follows_gs_and_xg_sysex() {
        let mut s = dry(looped("filerev"));
        // GS Reverb Macro „Room 1“: kleinerer Raum als die eigene Einstellung
        s.midi(&[0xF0, 0x41, 0x10, 0x42, 0x12, 0x40, 0x01, 0x30, 0x00, 0x0F, 0xF7]);
        assert!(s.file_reverb.room < -0.2, "{:?}", s.file_reverb);
        // GS Reverb Level 32: halber Pegel; Reverb Time 127: länger
        s.midi(&[0xF0, 0x41, 0x10, 0x42, 0x12, 0x40, 0x01, 0x33, 0x20, 0x0A, 0xF7]);
        s.midi(&[0xF0, 0x41, 0x10, 0x42, 0x12, 0x40, 0x01, 0x34, 0x7F, 0x0A, 0xF7]);
        assert_eq!(s.file_reverb.level, 0.5);
        assert!(s.file_reverb.time > 0.9);
        // GS-Reset: wieder die eigene Einstellung
        s.midi(&[0xF0, 0x41, 0x10, 0x42, 0x12, 0x40, 0x00, 0x7F, 0x00, 0x41, 0xF7]);
        assert_eq!(s.file_reverb, FileReverb::NEUTRAL);
        // XG Room 1 mit 0,5 s Nachhall, Return 96
        s.midi(&[0xF0, 0x43, 0x10, 0x4C, 0x02, 0x01, 0x00, 0x02, 0x00, 0xF7]);
        s.midi(&[0xF0, 0x43, 0x10, 0x4C, 0x02, 0x01, 0x02, 0x02, 0xF7]);
        s.midi(&[0xF0, 0x43, 0x10, 0x4C, 0x02, 0x01, 0x0C, 0x60, 0xF7]);
        assert!(s.file_reverb.room < -0.2 && s.file_reverb.time < -0.9 && s.file_reverb.on);
        assert_eq!(s.file_reverb.level, 1.5);
    }

    #[test]
    fn chorus_follows_gs_and_xg_sysex() {
        let mut s = dry(looped("filecho"));
        // GS Chorus Macro „Chorus 2“: schneller als die eigene Einstellung
        s.midi(&[0xF0, 0x41, 0x10, 0x42, 0x12, 0x40, 0x01, 0x38, 0x01, 0x06, 0xF7]);
        assert!(s.file_chorus.rate > 2.9 && s.file_chorus.on, "{:?}", s.file_chorus);
        assert_eq!(s.file_fx_info().2, Some("Chorus 2"));
        // GS Reverb Macro „Hall 1“ (Name für „Was läuft gerade?“)
        s.midi(&[0xF0, 0x41, 0x10, 0x42, 0x12, 0x40, 0x01, 0x30, 0x03, 0x0C, 0xF7]);
        assert_eq!(s.file_fx_info().1, Some("Hall 1"));
        // GS Chorus Level 32 = halber Pegel
        s.midi(&[0xF0, 0x41, 0x10, 0x42, 0x12, 0x40, 0x01, 0x3A, 0x20, 0x05, 0xF7]);
        assert_eq!(s.file_chorus.level, 0.5);
        // Sprung im Lied: vergessen, bis die Befehle erneut kommen
        s.reset_file_fx();
        assert_eq!(s.file_chorus, FileChorus::NEUTRAL);
        assert_eq!(s.file_fx_info().1, None);
        // XG Chorus „No Effect“
        s.midi(&[0xF0, 0x43, 0x10, 0x4C, 0x02, 0x01, 0x20, 0x00, 0x00, 0xF7]);
        assert!(!s.file_chorus.on);
        assert_eq!(s.file_fx_info().2, Some("No Effect"));
    }

    /// Frequenz bei voll nach oben gedrücktem Pitchbend (Nulldurchgänge)
    fn bent_freq(name: &str, extra: &str, rpn12: bool) -> f32 {
        let sfz = format!("<region> sample=sinus.wav pitch_keycenter=69 loop_mode=loop_continuous loop_start=0 loop_end=44099 {extra}\n");
        let mut s = dry(sfz_text_font(name, &sfz));
        if rpn12 {
            s.midi(&[0xB0, 101, 0]);
            s.midi(&[0xB0, 100, 0]);
            s.midi(&[0xB0, 6, 12]);
        }
        s.midi(&[0xE0, 0x7F, 0x7F]);
        s.midi(&[0x90, 69, 100]);
        let (mut l, mut r) = (vec![0f32; 24000], vec![0f32; 24000]);
        s.render(&mut l, &mut r);
        let ups = l[4800..].windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count();
        ups as f32 / (19200.0 / 48000.0)
    }

    #[test]
    fn sfz_bend_range_applies_until_the_song_sets_rpn0() {
        // Sinus 441 Hz; ohne Angabe ±2 Halbtöne, mit bend_up=1200 eine Oktave
        let plain = bent_freq("bend-plain", "", false);
        let sfz = bent_freq("bend-sfz", "bend_up=1200 bend_down=-1200", false);
        let song = bent_freq("bend-song", "bend_up=1200", true);
        let near = |f: f32, want: f32| (f - want).abs() < want * 0.02;
        assert!(near(plain, 441.0 * 2f32.powf(2.0 / 12.0)), "Standard ±2 Halbtöne: {plain}");
        assert!(near(sfz, 882.0), "SFZ bend_up eine Oktave: {sfz}");
        assert!(near(song, 882.0), "RPN 0 des Lieds (12 Halbtöne) gilt: {song}");
    }

    /// Nachhall-Energie eine halbe bis eineinhalb Sekunden nach dem Loslassen der Taste
    fn reverb_tail(name: &str, sysex: &[u8], from_file: bool) -> f32 {
        let mut s = dry(looped(name));
        s.set_fx(FxSettings { reverb_from_file: from_file, ..FxSettings::default() });
        s.midi(&[0xB0, 91, 127]);
        if !sysex.is_empty() {
            s.midi(sysex);
        }
        s.midi(&[0x90, 69, 100]);
        let (mut l, mut r) = (vec![0f32; 9600], vec![0f32; 9600]);
        s.render(&mut l, &mut r);
        s.midi(&[0x80, 69, 0]);
        let (mut l, mut r) = (vec![0f32; 72000], vec![0f32; 72000]);
        s.render(&mut l, &mut r);
        l[24000..].iter().map(|x| x * x).sum()
    }

    /// Wie `reverb_tail`, mit beliebigen Effekt-Einstellungen
    fn tail_with(name: &str, fx: FxSettings, sysex: &[u8]) -> f32 {
        let mut s = dry(looped(name));
        s.set_fx(fx);
        s.midi(&[0xB0, 91, 127]);
        if !sysex.is_empty() {
            s.midi(sysex);
        }
        s.midi(&[0x90, 69, 100]);
        let (mut l, mut r) = (vec![0f32; 9600], vec![0f32; 9600]);
        s.render(&mut l, &mut r);
        s.midi(&[0x80, 69, 0]);
        let (mut l, mut r) = (vec![0f32; 72000], vec![0f32; 72000]);
        s.render(&mut l, &mut r);
        l[24000..].iter().map(|x| x * x).sum()
    }

    #[test]
    fn midi_reverb_follows_its_level_and_can_override_sysex() {
        // GS Reverb Level 127 aus der Datei
        const GS_LEVEL_127: [u8; 11] = [0xF0, 0x41, 0x10, 0x42, 0x12, 0x40, 0x01, 0x33, 0x7F, 0x0D, 0xF7];
        let midi = |level: u8, over: bool| FxSettings {
            reverb_mode: effects::REVERB_MIDI,
            midi_reverb: level,
            sysex_override: over,
            ..FxSettings::default()
        };
        let base = tail_with("midi-64", midi(64, false), &[]);
        let loud = tail_with("midi-127", midi(127, false), &[]);
        let silent = tail_with("midi-0", midi(0, false), &[]);
        let file = tail_with("midi-file", midi(64, false), &GS_LEVEL_127);
        let over = tail_with("midi-over", midi(64, true), &GS_LEVEL_127);
        assert!(base > 1e-4, "MIDI-Hall hallt nach: {base}");
        let ratio = loud / base;
        assert!((ratio - (127.0f32 / 64.0).powi(2)).abs() < 0.1, "Pegel 127 statt 64: Energie ×{ratio}");
        assert!(silent < base * 1e-6, "Pegel 0 schaltet den Hall ab: {silent}");
        assert!((file / loud - 1.0).abs() < 1e-3, "Pegel aus der Datei ersetzt die Einstellung: {file} gegen {loud}");
        assert!((over / base - 1.0).abs() < 1e-3, "übersteuert: die Datei zählt nicht: {over} gegen {base}");
        // Eigener Hall klingt anders als der MIDI-Hall (andere Abstimmung)
        let own = tail_with("own", FxSettings::default(), &[]);
        assert!((own / base - 1.0).abs() > 0.05, "zwei verschiedene Hallarten: {own} gegen {base}");
    }

    #[test]
    fn midi_effects_off_ignores_pedal_and_reverb() {
        let off = FxSettings { midi_fx_off: true, ..FxSettings::default() };
        assert!(tail_with("fx-off", off, &[]) < 1e-9, "kein Hall ohne MIDI-Effekte");
        let mut s = dry(looped("fx-off-pedal"));
        s.set_fx(off);
        s.midi(&[0xB0, 64, 127]);
        s.midi(&[0x90, 69, 100]);
        loudness(&mut s, 10);
        s.midi(&[0x80, 69, 0]);
        assert!(s.voices.iter().all(|v| v.released && !v.sustained), "das Haltepedal wirkt nicht");
        // Mit MIDI-Effekten hält das Pedal die Note
        let mut s = dry(looped("fx-on-pedal"));
        s.midi(&[0xB0, 64, 127]);
        s.midi(&[0x90, 69, 100]);
        loudness(&mut s, 10);
        s.midi(&[0x80, 69, 0]);
        assert!(s.voices.iter().all(|v| v.sustained && !v.released));
    }

    #[test]
    fn note_off_can_release_only_the_oldest_instance() {
        let held = |s: &Synth| s.voices.iter().filter(|v| v.active && !v.released).count();
        // Üblich: beide Anschläge klingen, das erste Note-Off beendet alle
        let mut s = dry(looped("oldest-off"));
        s.midi(&[0x90, 69, 100]);
        loudness(&mut s, 2);
        s.midi(&[0x90, 69, 100]);
        loudness(&mut s, 2);
        assert_eq!(held(&s), 2, "die alte Note klingt weiter");
        s.midi(&[0x80, 69, 0]);
        assert_eq!(held(&s), 0);
        // Nur die älteste Instanz: beide klingen, jedes Note-Off beendet die älteste
        let mut s = dry(looped("oldest-on"));
        s.set_note_off_oldest(true);
        s.midi(&[0x90, 69, 100]);
        loudness(&mut s, 2);
        let first = s.voices[0].note_id;
        s.midi(&[0x90, 69, 100]);
        loudness(&mut s, 2);
        assert_eq!(held(&s), 2, "die alte Note klingt weiter");
        s.midi(&[0x80, 69, 0]);
        assert_eq!(held(&s), 1);
        assert!(s.voices.iter().find(|v| v.note_id == first).is_some_and(|v| v.released), "zuerst endet die älteste");
        s.midi(&[0x80, 69, 0]);
        assert_eq!(held(&s), 0);
    }

    #[test]
    fn cpu_limit_zero_switches_the_guard_off() {
        let mut s = dry(looped("cpu-off"));
        for k in 0..64 {
            s.midi(&[0x90, k, 100]);
        }
        loudness(&mut s, 2);
        // Erst jetzt wie live: die Samples sind geladen, der Überlastschutz zählt
        s.set_blocking_load(false);
        s.set_cpu_limit(0);
        for _ in 0..50 {
            s.guard_load(3.0);
        }
        assert!(!s.overloaded(), "ohne Grenze greift der Überlastschutz nie");
        s.set_cpu_limit(50);
        for _ in 0..50 {
            s.guard_load(3.0);
        }
        assert!(s.overloaded(), "mit Grenze greift er bei Überlast");
    }

    #[test]
    fn file_reverb_is_audible_and_can_be_ignored() {
        const XG_OFF: [u8; 10] = [0xF0, 0x43, 0x10, 0x4C, 0x02, 0x01, 0x00, 0x00, 0x00, 0xF7];
        const GS_ROOM1: [u8; 11] = [0xF0, 0x41, 0x10, 0x42, 0x12, 0x40, 0x01, 0x30, 0x00, 0x0F, 0xF7];
        let base = reverb_tail("tail-base", &[], true);
        let off = reverb_tail("tail-off", &XG_OFF, true);
        let room = reverb_tail("tail-room", &GS_ROOM1, true);
        let ignored = reverb_tail("tail-ignored", &XG_OFF, false);
        assert!(base > 1e-4, "Grundeinstellung hallt nach: {base}");
        assert!(off < base * 1e-6, "XG „No Effect“ schaltet den Hall ab: {off} gegen {base}");
        assert!(room < base * 0.7, "kleiner Raum klingt kürzer nach: {room} gegen {base}");
        assert!((ignored - base).abs() < base * 1e-3, "ohne Übernahme bleibt der Hall: {ignored} gegen {base}");
    }

    #[test]
    fn fast_path_matches_checked_interpolation() {
        // Der schnelle Weg ohne Randprüfung muss genau dasselbe liefern wie der geprüfte:
        // gleiche Note einmal mitten im Sample (schneller Weg) und an den Rändern (geprüft)
        let mut s = dry(looped("fastpath"));
        s.midi(&[0x90, 69, 100]);
        let mut l = vec![0f32; 44100];
        let mut r = vec![0f32; 44100];
        s.render(&mut l, &mut r);
        // Sinus aus der Schleife: keine Sprünge, also kein Fehler an den Übergängen
        let max_step = l.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0f32, f32::max);
        let peak = l.iter().fold(0f32, |m, x| m.max(x.abs()));
        assert!(peak > 0.01);
        assert!(max_step < peak * 0.1, "glatter Verlauf: Sprung {max_step} bei Spitze {peak}");
    }

    /// SFZ mit einem langen Stereo-Sample (Sinus mit langsam wanderndem Panorama, damit jede
    /// Stelle anders aussieht), 16 oder 24 Bit
    fn long_font(name: &str, frames: usize, bits: u16) -> Arc<FontSet> {
        let dir = crate::testutil::test_dir(&format!("synth-{name}"));
        let spec = hound::WavSpec { channels: 2, sample_rate: 44100, bits_per_sample: bits, sample_format: hound::SampleFormat::Int };
        let mut w = hound::WavWriter::create(dir.join("long.wav"), spec).unwrap();
        let full = ((1i64 << (bits - 1)) - 1) as f32 * 0.4;
        for i in 0..frames {
            let s = (i as f32 * std::f32::consts::TAU / 100.0).sin();
            let pan = i as f32 / frames as f32;
            w.write_sample((s * full * (1.0 - pan)) as i32).unwrap();
            w.write_sample((s * full * pan) as i32).unwrap();
        }
        w.finalize().unwrap();
        std::fs::write(dir.join("test.sfz"), "<region> sample=long.wav pitch_keycenter=69\n").unwrap();
        let set = FontSet::load(&[SoundFontEntry::new(dir.join("test.sfz"))], |_, _, _| {});
        assert!(set.errors.is_empty(), "{:?}", set.errors);
        Arc::new(set)
    }

    #[test]
    fn note_starts_without_delay_or_fade_in() {
        // Wie BASSMIDI: Verzögerung und Anstieg −12000 (Standard) bedeuten „sofort“, nicht
        // 1 ms Stille und 1 ms Einblenden
        let mut s = dry(looped("onset"));
        s.midi(&[0x90, 69, 127]);
        let (mut l, mut r) = ([0f32; 64], [0f32; 64]);
        s.render(&mut l, &mut r);
        let peak = l.iter().fold(0f32, |m, v| m.max(v.abs()));
        assert!(l[1].abs() > peak * 0.03, "schon der zweite Wert klingt: {:?}", &l[..4]);
    }

    #[test]
    fn stereo_sample_is_as_loud_as_mono_in_the_middle() {
        // Wie BASSMIDI/VirtualMIDISynth: jede Seite eines Stereo-Samples so laut wie ein
        // Mono-Sample in der Mitte (früher 3 dB lauter, Stereo-Klaviere stachen hervor)
        let dir = crate::testutil::test_dir("synth-stereo-level");
        for ch in [1u16, 2] {
            let spec = hound::WavSpec { channels: ch, sample_rate: 48000, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
            let mut w = hound::WavWriter::create(dir.join(format!("s{ch}.wav")), spec).unwrap();
            for i in 0..48000 {
                for _ in 0..ch {
                    w.write_sample(((i as f32 * std::f32::consts::TAU / 120.0).sin() * 12000.0) as i16).unwrap();
                }
            }
            w.finalize().unwrap();
            std::fs::write(dir.join(format!("s{ch}.sfz")), format!("<region> sample=s{ch}.wav pitch_keycenter=60\n")).unwrap();
        }
        let level = |ch: u16| {
            let set = FontSet::load(&[SoundFontEntry::new(dir.join(format!("s{ch}.sfz")))], |_, _, _| {});
            let mut s = dry(Arc::new(set));
            s.midi(&[0x90, 60, 127]);
            loudness(&mut s, 20);
            loudness(&mut s, 20)
        };
        let (mono, stereo) = (level(1), level(2));
        assert!(mono > 0.01);
        assert!((stereo / mono - 1.0).abs() < 0.01, "Stereo {stereo} gegenüber Mono {mono}");
    }

    fn wait_until(what: &str, mut f: impl FnMut() -> bool) {
        let t0 = std::time::Instant::now();
        while !f() {
            assert!(t0.elapsed().as_secs() < 20, "Zeitüberschreitung: {what}");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    #[test]
    fn streamed_sample_sounds_like_preloaded_and_is_freed() {
        for bits in [16u16, 24] {
            let fonts = long_font(&format!("stream{bits}"), 3 * 44100, bits);
            let wave = fonts.fonts[0].presets[0].regions[0].wave.clone();
            // Vorab (beim Öffnen eines Lieds, beim Instrumentwechsel) nur der Anfang
            fontset::prefetch(&fonts.find(0, 0).unwrap());
            wait_until("Anfang vorab geladen", || wave.playable().is_some());
            assert!(wave.get().is_none() && wave.full_state().is_none(), "nicht das ganze Sample");

            // Live: die Note klingt sofort aus dem Anfang, der Rest kommt im Hintergrund,
            // aber nur ein Stück weiter, als die Stimme gerade spielt
            let mut live = Synth::new(48000.0, fonts.clone());
            live.midi(&[0xB0, 91, 0]);
            live.midi(&[0xB0, 93, 0]);
            live.midi(&[0x90, 69, 100]);
            assert_eq!(live.active_voices(), 1, "kein Warten auf das ganze Sample");
            let n = 3 * 48000;
            let total = 3 * 44100;
            let caught_up = || wave.loaded_frames() >= wave.wanted().min(total);
            let (mut ll, mut lr) = (vec![0f32; n], vec![0f32; n]);
            live.render(&mut ll[..2048], &mut lr[..2048]);
            wait_until("Vorsprung geladen", caught_up);
            let early = wave.loaded_frames();
            assert!(early > stream::HEAD_FRAMES && early < total, "{bits} Bit: nicht gleich das ganze Sample ({early} Frames)");
            // Im Takt weiter: es lädt mit, bis zum Ende
            for k in (2048..n).step_by(2048) {
                wait_until("Vorsprung geladen", caught_up);
                live.render(&mut ll[k..(k + 2048).min(n)], &mut lr[k..(k + 2048).min(n)]);
            }
            assert!(wave.playable().is_some_and(|p| !p.more), "{bits} Bit: zu Ende gespielt, also ganz geladen");

            // Zum Vergleich offline (wartet auf das ganze Sample): genau derselbe Klang
            let mut off = dry(fonts.clone());
            off.midi(&[0x90, 69, 100]);
            let (mut ol, mut or) = (vec![0f32; n], vec![0f32; n]);
            off.render(&mut ol, &mut or);
            let peak = ol.iter().chain(&or).fold(0f32, |m, x| m.max(x.abs()));
            let diff = ll.iter().zip(&ol).chain(lr.iter().zip(&or)).map(|(a, b)| (a - b).abs()).fold(0f32, f32::max);
            assert!(peak > 0.01, "{bits} Bit: hörbar");
            assert!(diff < 1e-6, "{bits} Bit: Anfang plus Nachgeladenes = ganzes Sample (Abweichung {diff})");
            assert!(ll[100_000].abs() + lr[100_000].abs() > 0.0, "{bits} Bit: auch spät im Sample noch Klang");

            // Keine Stimme mehr: das ganze Sample wird freigegeben, der Anfang bleibt
            drop(live);
            drop(off);
            wait_until("ganzes Sample freigegeben", || {
                stream::clean_all_unused();
                wave.full_state().is_none()
            });
            assert!(wave.playable().is_some_and(|p| p.more), "der Anfang bleibt für den nächsten Anschlag");
        }
    }

    #[test]
    fn voice_waits_silently_when_the_rest_is_late() {
        use std::sync::atomic::Ordering;
        let fonts = long_font("late", 2 * 44100, 16);
        let wave = fonts.fonts[0].presets[0].regions[0].wave.clone();
        wave.ensure_head();
        // „Wird schon geladen“: der Rest kommt vorerst nicht
        wave.requested.store(true, Ordering::SeqCst);
        let mut s = Synth::new(48000.0, fonts.clone());
        s.midi(&[0xB0, 91, 0]);
        s.midi(&[0xB0, 93, 0]);
        s.midi(&[0x90, 69, 100]);
        let head_out = (stream::HEAD_FRAMES as f64 * 48000.0 / 44100.0) as usize; // Ausgabe-Samples aus dem Anfang
        assert!(loudness(&mut s, head_out / 64 + 2) > 0.01, "der Anfang klingt");
        assert_eq!(loudness(&mut s, 200), 0.0, "danach still statt Knacken oder Abbruch");
        assert_eq!(s.active_voices(), 1, "die Stimme wartet");
        // Jetzt darf der Rest kommen: die Stimme fordert ihn selbst an und spielt weiter
        wave.requested.store(false, Ordering::SeqCst);
        wait_until("Klang setzt wieder ein", || loudness(&mut s, 4) > 0.01);
        // Loslassen beendet sie wie jede andere
        s.midi(&[0x80, 69, 0]);
        loudness(&mut s, 3000);
        assert_eq!(s.active_voices(), 0);
    }

    #[test]
    fn waiting_voice_still_ends_on_note_off() {
        use std::sync::atomic::Ordering;
        let fonts = long_font("stuck", 2 * 44100, 16);
        let wave = fonts.fonts[0].presets[0].regions[0].wave.clone();
        wave.ensure_head();
        wave.requested.store(true, Ordering::SeqCst); // der Rest kommt nie
        let mut s = Synth::new(48000.0, fonts.clone());
        s.midi(&[0x90, 69, 100]);
        loudness(&mut s, 400);
        s.midi(&[0x80, 69, 0]);
        loudness(&mut s, 3000);
        assert_eq!(s.active_voices(), 0, "Hüllkurve läuft auch beim Warten weiter");
    }

    /// Praxisprüfung mit einer echten großen SFZ (nur auf Wunsch):
    /// `MIDISTUDIO_STREAM_SFZ=<Pfad> MidiStudio-….exe --ignored streaming_keeps_up --nocapture`.
    /// Spielt in Echtzeit schnelle Läufe, Akkorde und Pedal und zählt, wie oft eine Stimme
    /// auf nachgeladene Daten warten musste.
    #[test]
    #[ignore]
    fn streaming_keeps_up_in_real_time() {
        use std::time::{Duration, Instant};
        let Ok(path) = std::env::var("MIDISTUDIO_STREAM_SFZ") else { return };
        let fonts = Arc::new(FontSet::load(&[SoundFontEntry::new(path.into())], |_, _, _| {}));
        let preset = fonts.find(0, 0).expect("Preset 0");
        let t0 = Instant::now();
        fontset::prefetch(&preset);
        let regions = &preset.preset().regions;
        wait_until("Anfänge geladen", || regions.iter().all(|r| r.wave.playable().is_some() || r.wave.failed.load(std::sync::atomic::Ordering::Relaxed)));
        println!("{} Regionen, Anfänge geladen in {:.1} s", regions.len(), t0.elapsed().as_secs_f64());
        let mut s = Synth::new(48000.0, fonts.clone());
        let stalls0 = stream::stalls();
        let (mut l, mut r) = ([0f32; 64], [0f32; 64]);
        let start = Instant::now();
        let secs = 40.0;
        let mut k = 0usize;
        let mut max_mb = 0usize;
        for b in 0..(48000.0 * secs / 64.0) as usize {
            let t = b as f64 * 64.0 / 48000.0;
            // Alle 60 ms eine neue Taste, jede vierte Runde ein Akkord aus vier Tönen, Pedal im Wechsel
            while (k as f64) * 0.06 < t {
                let key = 21 + (k * 37 % 88) as u8;
                let vel = [25u8, 55, 85, 115, 127][k % 5];
                if k.is_multiple_of(32) {
                    s.midi(&[0xB0, 64, if (k / 32).is_multiple_of(2) { 127 } else { 0 }]);
                }
                if k.is_multiple_of(4) {
                    for d in [0u8, 4, 7, 12] {
                        s.midi(&[0x90, (key + d).min(108), vel]);
                    }
                } else {
                    s.midi(&[0x90, key, vel]);
                }
                let old = 21 + ((k + 88 - 6) * 37 % 88) as u8;
                s.midi(&[0x80, old, 0]);
                k += 1;
            }
            s.render(&mut l, &mut r);
            if b % 750 == 0 {
                max_mb = max_mb.max(stream::resident_bytes() >> 20);
            }
            // Im Takt der Uhr, wie eine Soundkarte
            if let Some(d) = Duration::from_secs_f64(t).checked_sub(start.elapsed()) {
                std::thread::sleep(d);
            }
        }
        let stalls = stream::stalls() - stalls0;
        println!("{k} Anschläge in {secs} s, Aussetzer: {stalls}, ganze Samples im Speicher höchstens {max_mb} MB");
        assert_eq!(stalls, 0, "keine Stimme musste auf Daten warten");
    }

    /// Messung (nur auf Wunsch: cargo test -- --ignored voice_cost): Rechenzeit je Stimme
    #[test]
    #[ignore]
    fn voice_cost() {
        // 8 Regionen pro Taste, Dauerschleife: 16 Kanäle × 128 Tasten × 8 = 16384 Stimmen
        let regions: String = (0..8).map(|i| format!("<region> sample=sinus.wav loop_mode=loop_continuous loop_start=0 loop_end=44099 tune={i}\n")).collect();
        let mut s = dry(sfz_text_font("bench", &regions));
        s.set_max_voices(1_000_000);
        println!("Speicher je Stimme: {} Bytes", std::mem::size_of::<Voice>());
        for (black, target) in [(None, 1024usize), (None, 4096), (None, 16384), (Some(1u8), 4096), (Some(1), 16384)] {
            s.set_black_midi(black);
            if black.is_some() {
                print!("Black-MIDI-Modus: ");
            }
            s.all_sound_off();
            loudness(&mut s, 100);
            'fill: for ch in 0..16u8 {
                for key in 0..128u8 {
                    if s.active_voices() >= target {
                        break 'fill;
                    }
                    s.midi(&[0x90 | ch, key, 100]);
                }
            }
            let n = s.active_voices();
            let blocks = 48000 / 64 / 4; // 0,25 s Audio
            let t = std::time::Instant::now();
            loudness(&mut s, blocks);
            let secs = t.elapsed().as_secs_f64() * 4.0;
            println!(
                "{n} Stimmen: {:.2} s Rechenzeit je Sekunde Audio, {:.1} ns je Stimme und Sample, Echtzeit bis etwa {:.0} Stimmen",
                secs,
                secs / n as f64 / 48000.0 * 1e9,
                n as f64 / secs
            );
        }
    }

    #[test]
    fn offline_rendering_loads_at_once() {
        let mut s = Synth::new(48000.0, sfz_font("blocking"));
        s.set_blocking_load(true);
        s.midi(&[0x90, 69, 110]);
        assert_eq!(s.active_voices(), 1, "sofort gestartet");
        assert!(loudness(&mut s, 4) > 0.01);
    }
}
