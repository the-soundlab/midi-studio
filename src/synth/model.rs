//! Gemeinsames Instrumentenmodell für SF2-, SF3- und SFZ-Dateien.
//!
//! Jede Quelle wird in Presets mit Regionen übersetzt. Eine Region trägt fertige
//! Generatorwerte im SoundFont-2-Format (Timecents, Centibel, Cent …) und eine Liste
//! von Modulatoren; die Stimmen rechnen nur noch mit diesem Modell.

use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

/// Generator-Indizes (SoundFont 2.04, Abschnitt 8.1.2) plus ein interner Tonhöhen-Generator.
#[allow(dead_code)]
pub mod g {
    pub const START_OFS: usize = 0;
    pub const END_OFS: usize = 1;
    pub const STARTLOOP_OFS: usize = 2;
    pub const ENDLOOP_OFS: usize = 3;
    pub const START_COARSE: usize = 4;
    pub const MOD_LFO_TO_PITCH: usize = 5;
    pub const VIB_LFO_TO_PITCH: usize = 6;
    pub const MOD_ENV_TO_PITCH: usize = 7;
    pub const FILTER_FC: usize = 8;
    pub const FILTER_Q: usize = 9;
    pub const MOD_LFO_TO_FC: usize = 10;
    pub const MOD_ENV_TO_FC: usize = 11;
    pub const END_COARSE: usize = 12;
    pub const MOD_LFO_TO_VOL: usize = 13;
    pub const CHORUS_SEND: usize = 15;
    pub const REVERB_SEND: usize = 16;
    pub const PAN: usize = 17;
    pub const DELAY_MOD_LFO: usize = 21;
    pub const FREQ_MOD_LFO: usize = 22;
    pub const DELAY_VIB_LFO: usize = 23;
    pub const FREQ_VIB_LFO: usize = 24;
    pub const DELAY_MOD_ENV: usize = 25;
    pub const ATTACK_MOD_ENV: usize = 26;
    pub const HOLD_MOD_ENV: usize = 27;
    pub const DECAY_MOD_ENV: usize = 28;
    pub const SUSTAIN_MOD_ENV: usize = 29;
    pub const RELEASE_MOD_ENV: usize = 30;
    pub const KEY_TO_MOD_ENV_HOLD: usize = 31;
    pub const KEY_TO_MOD_ENV_DECAY: usize = 32;
    pub const DELAY_VOL_ENV: usize = 33;
    pub const ATTACK_VOL_ENV: usize = 34;
    pub const HOLD_VOL_ENV: usize = 35;
    pub const DECAY_VOL_ENV: usize = 36;
    pub const SUSTAIN_VOL_ENV: usize = 37;
    pub const RELEASE_VOL_ENV: usize = 38;
    pub const KEY_TO_VOL_ENV_HOLD: usize = 39;
    pub const KEY_TO_VOL_ENV_DECAY: usize = 40;
    pub const INSTRUMENT: usize = 41;
    pub const KEY_RANGE: usize = 43;
    pub const VEL_RANGE: usize = 44;
    pub const STARTLOOP_COARSE: usize = 45;
    pub const KEYNUM: usize = 46;
    pub const VELOCITY: usize = 47;
    pub const ATTENUATION: usize = 48;
    pub const ENDLOOP_COARSE: usize = 50;
    pub const COARSE_TUNE: usize = 51;
    pub const FINE_TUNE: usize = 52;
    pub const SAMPLE_ID: usize = 53;
    pub const SAMPLE_MODES: usize = 54;
    pub const SCALE_TUNING: usize = 56;
    pub const EXCLUSIVE_CLASS: usize = 57;
    pub const ROOT_KEY: usize = 58;
    pub const END_OPER: usize = 60;
    /// Intern: Tonhöhe in Cent (Ziel des Pitchbend-Modulators)
    pub const PITCH: usize = 61;
    pub const COUNT: usize = 62;
}

/// Standardwerte aller Generatoren
pub fn default_gens() -> [f32; g::COUNT] {
    let mut d = [0f32; g::COUNT];
    d[g::FILTER_FC] = 13500.0;
    for i in [
        g::DELAY_MOD_LFO,
        g::DELAY_VIB_LFO,
        g::DELAY_MOD_ENV,
        g::ATTACK_MOD_ENV,
        g::HOLD_MOD_ENV,
        g::DECAY_MOD_ENV,
        g::RELEASE_MOD_ENV,
        g::DELAY_VOL_ENV,
        g::ATTACK_VOL_ENV,
        g::HOLD_VOL_ENV,
        g::DECAY_VOL_ENV,
        g::RELEASE_VOL_ENV,
    ] {
        d[i] = -12000.0;
    }
    d[g::KEYNUM] = -1.0;
    d[g::VELOCITY] = -1.0;
    d[g::SCALE_TUNING] = 100.0;
    d[g::ROOT_KEY] = -1.0;
    d
}

// ---------------------------------------------------------------------------
// Modulatoren
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SrcKind {
    None,
    Velocity,
    Key,
    PolyPressure,
    ChanPressure,
    PitchWheel,
    PitchWheelSens,
    Cc(u8),
    /// Verkettete oder unbekannte Quelle: Modulator wird ignoriert
    Unsupported,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Src {
    pub kind: SrcKind,
    /// 0 linear, 1 konkav, 2 konvex, 3 Schalter
    pub curve: u8,
    pub bipolar: bool,
    pub negative: bool,
}

impl Src {
    pub const NONE: Src = Src { kind: SrcKind::None, curve: 0, bipolar: false, negative: false };

    /// Dekodiert einen SF2-Quelloperator (sfModSrcOper)
    pub fn from_sf2(v: u16) -> Src {
        let index = (v & 0x7F) as u8;
        let is_cc = v & 0x80 != 0;
        let kind = if is_cc {
            match index {
                0 | 6 | 32..=63 | 98..=101 | 120..=127 => SrcKind::Unsupported,
                n => SrcKind::Cc(n),
            }
        } else {
            match index {
                0 => SrcKind::None,
                2 => SrcKind::Velocity,
                3 => SrcKind::Key,
                10 => SrcKind::PolyPressure,
                13 => SrcKind::ChanPressure,
                14 => SrcKind::PitchWheel,
                16 => SrcKind::PitchWheelSens,
                _ => SrcKind::Unsupported,
            }
        };
        Src {
            kind,
            curve: ((v >> 10) & 0x3F) as u8,
            bipolar: v & 0x200 != 0,
            negative: v & 0x100 != 0,
        }
    }

    pub const fn cc(n: u8, curve: u8, bipolar: bool, negative: bool) -> Src {
        Src { kind: SrcKind::Cc(n), curve, bipolar, negative }
    }

    pub const fn of(kind: SrcKind, curve: u8, bipolar: bool, negative: bool) -> Src {
        Src { kind, curve, bipolar, negative }
    }

    /// Wendet Richtung, Kurve und Polarität auf den normierten Rohwert 0..1 an.
    pub fn map(&self, raw: f32) -> f32 {
        if self.kind == SrcKind::None {
            return 1.0;
        }
        let mut x = raw.clamp(0.0, 1.0);
        if self.negative {
            x = 1.0 - x;
        }
        if self.bipolar {
            let b = 2.0 * x - 1.0; // -1..1
            let s = b.signum();
            let m = b.abs();
            match self.curve {
                1 => s * concave(m),
                2 => s * convex(m),
                3 => {
                    if x >= 0.5 {
                        1.0
                    } else {
                        -1.0
                    }
                }
                _ => b,
            }
        } else {
            match self.curve {
                1 => concave(x),
                2 => convex(x),
                3 => {
                    if x >= 0.5 {
                        1.0
                    } else {
                        0.0
                    }
                }
                _ => x,
            }
        }
    }
}

/// Konkave Kurve nach SF2: −(20/96)·log10((1−x)²), auf 0..1 begrenzt
pub fn concave(x: f32) -> f32 {
    if x <= 0.0 {
        0.0
    } else if x >= 0.999 {
        1.0
    } else {
        (-(40.0 / 96.0) * (1.0 - x).log10()).clamp(0.0, 1.0)
    }
}

pub fn convex(x: f32) -> f32 {
    1.0 - concave(1.0 - x)
}

#[derive(Clone, Copy, Debug)]
pub struct Modulator {
    pub src: Src,
    pub dest: u16,
    pub amount: f32,
    pub amt_src: Src,
    /// 0 linear, 2 Betrag
    pub transform: u16,
}

impl Modulator {
    /// Gleiche Identität nach SF2 8.2.1 (Quellen, Ziel, Transformation)
    pub fn same_identity(&self, o: &Modulator) -> bool {
        self.src == o.src && self.dest == o.dest && self.amt_src == o.amt_src && self.transform == o.transform
    }

    pub fn usable(&self) -> bool {
        self.src.kind != SrcKind::Unsupported
            && self.amt_src.kind != SrcKind::Unsupported
            && (self.dest as usize) < g::COUNT
            && self.dest as usize != g::KEY_RANGE
            && self.dest as usize != g::VEL_RANGE
            && self.dest as usize != g::SAMPLE_ID
            && self.dest as usize != g::INSTRUMENT
    }
}

const fn m(src: Src, dest: usize, amount: f32, amt_src: Src) -> Modulator {
    Modulator { src, dest: dest as u16, amount, amt_src, transform: 0 }
}

/// Die Standardmodulatoren aus SF2 2.04 sowie die GS/XG-Klangregler (CC71–78, CC92).
///
/// Es fehlt mit Absicht „Anschlag → Filter“ (−2400 Cent): BASSMIDI (VirtualMIDISynth) und
/// FluidSynth wenden ihn auch nicht an, und SoundFonts sind danach abgestimmt. Mit ihm fehlten
/// Hi-Hats und Becken bei Anschlag 80 über 16 kHz rund 11 dB (gemessen 2026-12-21).
pub fn default_modulators() -> Vec<Modulator> {
    use SrcKind::*;
    vec![
        // Anschlag -> Lautstärke (konkav, negativ)
        m(Src::of(Velocity, 1, false, true), g::ATTENUATION, 960.0, Src::NONE),
        // Kanaldruck -> Vibrato-Tiefe
        m(Src::of(ChanPressure, 0, false, false), g::VIB_LFO_TO_PITCH, 50.0, Src::NONE),
        // Modulationsrad -> Vibrato-Tiefe
        m(Src::cc(1, 0, false, false), g::VIB_LFO_TO_PITCH, 50.0, Src::NONE),
        // Volume und Expression (konkav, negativ)
        m(Src::cc(7, 1, false, true), g::ATTENUATION, 960.0, Src::NONE),
        m(Src::cc(11, 1, false, true), g::ATTENUATION, 960.0, Src::NONE),
        // Panorama
        m(Src::cc(10, 0, true, false), g::PAN, 1000.0, Src::NONE),
        // Hall- und Chorus-Anteil
        m(Src::cc(91, 0, false, false), g::REVERB_SEND, 1000.0, Src::NONE),
        m(Src::cc(93, 0, false, false), g::CHORUS_SEND, 1000.0, Src::NONE),
        // Pitchbend, skaliert mit dem Pitchbend-Bereich (RPN 0)
        m(Src::of(PitchWheel, 0, true, false), g::PITCH, 12700.0, Src::of(PitchWheelSens, 0, false, false)),
        // GS/XG-Klangregler (Mitte 64 = unverändert)
        m(Src::cc(74, 0, true, false), g::FILTER_FC, 4800.0, Src::NONE), // Brillanz
        m(Src::cc(71, 0, true, false), g::FILTER_Q, 180.0, Src::NONE),   // Resonanz
        m(Src::cc(73, 0, true, false), g::ATTACK_VOL_ENV, 4800.0, Src::NONE),
        m(Src::cc(75, 0, true, false), g::DECAY_VOL_ENV, 4800.0, Src::NONE),
        m(Src::cc(72, 0, true, false), g::RELEASE_VOL_ENV, 4800.0, Src::NONE),
        m(Src::cc(76, 0, true, false), g::FREQ_VIB_LFO, 2400.0, Src::NONE),
        m(Src::cc(77, 0, true, false), g::VIB_LFO_TO_PITCH, 100.0, Src::NONE),
        m(Src::cc(78, 0, true, false), g::DELAY_VIB_LFO, 4800.0, Src::NONE),
    ]
}

/// Fügt `extra` nach SF2-Regeln an: Modulatoren gleicher Identität werden ersetzt
/// (Instrumentebene) bzw. addiert (Presetebene, `add = true`).
pub fn merge_modulators(base: &mut Vec<Modulator>, extra: &[Modulator], add: bool) {
    for e in extra.iter().filter(|e| e.usable()) {
        match base.iter_mut().find(|b| b.same_identity(e)) {
            Some(b) if add => b.amount += e.amount,
            Some(b) => *b = *e,
            None => base.push(*e),
        }
    }
}

// ---------------------------------------------------------------------------
// Sampledaten
// ---------------------------------------------------------------------------

pub enum PcmData {
    I16(Vec<i16>),
    F32(Vec<f32>),
    /// Nachgeladenes Sample, das im Hintergrund von vorn nach hinten gefüllt wird
    Growing(GrowData),
}

pub enum GrowData {
    I16(Grow<i16>),
    F32(Grow<f32>),
}

/// Puffer fester Größe, den genau ein Ladeauftrag von vorn nach hinten füllt, während
/// Stimmen schon den fertigen Anfang lesen. Bereits veröffentlichte Werte ändern sich nie.
///
/// Der Platz für das ganze Sample ist nur reserviert; Speicher belegt erst, was wirklich
/// geladen wird (in Schritten von `COMMIT_STEP`). Meist spielen Stimmen nur den Anfang.
pub struct Grow<T: Copy> {
    ptr: NonNull<T>,
    /// Größe in Werten (Frames × Kanäle)
    cap: usize,
    /// So viele Werte sind fertig (wächst nur)
    avail: AtomicUsize,
    /// So viele Werte sind mit Speicher hinterlegt (wächst nur, nur der Schreiber ändert es)
    committed: AtomicUsize,
    /// Der Ladeauftrag ist fertig (auch bei Fehler oder kürzerer Datei als angekündigt)
    done: AtomicBool,
}

// Lesen nur unterhalb von `avail`, Schreiben nur oberhalb (ein einziger Schreiber)
unsafe impl<T: Copy + Send> Send for Grow<T> {}
unsafe impl<T: Copy + Send + Sync> Sync for Grow<T> {}

/// Speicher wird in Stücken dieser Größe (Bytes) belegt
const COMMIT_STEP: usize = 256 << 10;

/// Adressraum reservieren und erst bei Bedarf mit Speicher hinterlegen
#[cfg(windows)]
mod vm {
    use windows_sys::Win32::System::Memory::{VirtualAlloc, VirtualFree, MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_NOACCESS, PAGE_READWRITE};

    pub fn reserve(bytes: usize) -> *mut u8 {
        unsafe { VirtualAlloc(std::ptr::null(), bytes, MEM_RESERVE, PAGE_NOACCESS) as *mut u8 }
    }

    /// Bytes `from..to` belegen; `false`, wenn der Speicher nicht reicht
    pub fn commit(base: *mut u8, from: usize, to: usize) -> bool {
        unsafe { !VirtualAlloc(base.add(from) as *const _, to - from, MEM_COMMIT, PAGE_READWRITE).is_null() }
    }

    pub fn release(base: *mut u8, _bytes: usize) {
        unsafe { VirtualFree(base as *mut _, 0, MEM_RELEASE) };
    }
}

/// Anderswo (Linux) belegt das System Seiten ohnehin erst beim ersten Beschreiben
#[cfg(not(windows))]
mod vm {
    fn layout(bytes: usize) -> std::alloc::Layout {
        std::alloc::Layout::from_size_align(bytes.max(1), 64).expect("Puffergröße")
    }

    pub fn reserve(bytes: usize) -> *mut u8 {
        unsafe { std::alloc::alloc(layout(bytes)) }
    }

    pub fn commit(_base: *mut u8, _from: usize, _to: usize) -> bool {
        true
    }

    pub fn release(base: *mut u8, bytes: usize) {
        unsafe { std::alloc::dealloc(base, layout(bytes)) };
    }
}

impl<T: Copy> Grow<T> {
    fn byte_len(cap: usize) -> Option<usize> {
        cap.max(1).checked_mul(std::mem::size_of::<T>())
    }

    /// Reserviert den Puffer; `None`, wenn das nicht geht
    pub fn new(cap: usize) -> Option<Self> {
        let ptr = NonNull::new(vm::reserve(Self::byte_len(cap)?) as *mut T)?;
        Some(Grow { ptr, cap, avail: AtomicUsize::new(0), committed: AtomicUsize::new(0), done: AtomicBool::new(false) })
    }

    /// Der bisher fertige Anfang
    pub fn slice(&self) -> &[T] {
        let n = self.avail.load(Ordering::Acquire);
        unsafe { std::slice::from_raw_parts(self.ptr.as_ptr(), n) }
    }

    /// Hängt Werte an (was nicht mehr passt, entfällt) und veröffentlicht sie. `false`, wenn
    /// der Speicher dafür nicht reicht (dann bleibt es beim bisher Geladenen).
    ///
    /// # Safety
    /// Nur ein Thread gleichzeitig darf schreiben (der Ladeauftrag, dem der Puffer gehört).
    pub unsafe fn push(&self, data: &[T]) -> bool {
        let a = self.avail.load(Ordering::Relaxed);
        let n = data.len().min(self.cap - a);
        let size = std::mem::size_of::<T>();
        let have = self.committed.load(Ordering::Relaxed);
        if a + n > have {
            let all = self.cap * size;
            let to = ((a + n) * size).div_ceil(COMMIT_STEP).saturating_mul(COMMIT_STEP).min(all);
            if !vm::commit(self.ptr.as_ptr() as *mut u8, have * size, to) {
                return false;
            }
            self.committed.store(to / size, Ordering::Relaxed);
        }
        std::ptr::copy_nonoverlapping(data.as_ptr(), self.ptr.as_ptr().add(a), n);
        self.avail.store(a + n, Ordering::Release);
        true
    }

    /// Belegter Speicher in Bytes
    pub fn bytes(&self) -> usize {
        self.committed.load(Ordering::Relaxed) * std::mem::size_of::<T>()
    }

    pub fn finish(&self) {
        self.done.store(true, Ordering::Release);
    }

    pub fn is_done(&self) -> bool {
        self.done.load(Ordering::Acquire)
    }

    pub fn is_full(&self) -> bool {
        self.avail.load(Ordering::Relaxed) >= self.cap
    }
}

impl<T: Copy> Drop for Grow<T> {
    fn drop(&mut self) {
        if let Some(bytes) = Self::byte_len(self.cap) {
            vm::release(self.ptr.as_ptr() as *mut u8, bytes);
        }
    }
}

pub struct Pcm {
    /// 1 = mono, 2 = Stereo (verschränkt)
    pub channels: usize,
    /// Abtastrate der Datei (0 = steht in der Region)
    pub rate: u32,
    pub data: PcmData,
}

pub enum PcmView<'a> {
    I16(&'a [i16]),
    F32(&'a [f32]),
}

impl Pcm {
    /// Die Sampledaten; bei einem wachsenden Puffer der bisher fertige Anfang
    pub fn view(&self) -> PcmView<'_> {
        match &self.data {
            PcmData::I16(v) => PcmView::I16(v),
            PcmData::F32(v) => PcmView::F32(v),
            PcmData::Growing(GrowData::I16(g)) => PcmView::I16(g.slice()),
            PcmData::Growing(GrowData::F32(g)) => PcmView::F32(g.slice()),
        }
    }

    /// Verfügbare Frames (bei einem wachsenden Puffer: bisher geladen)
    pub fn frames(&self) -> usize {
        let n = match &self.data {
            PcmData::I16(v) => v.len(),
            PcmData::F32(v) => v.len(),
            PcmData::Growing(GrowData::I16(g)) => g.slice().len(),
            PcmData::Growing(GrowData::F32(g)) => g.slice().len(),
        };
        n / self.channels.max(1)
    }

    pub fn is_growing(&self) -> bool {
        matches!(self.data, PcmData::Growing(_))
    }

    /// Fertig geladen (alles außer einem noch wachsenden Puffer)
    pub fn complete(&self) -> bool {
        match &self.data {
            PcmData::Growing(GrowData::I16(g)) => g.is_done(),
            PcmData::Growing(GrowData::F32(g)) => g.is_done(),
            _ => true,
        }
    }

    /// Belegter Arbeitsspeicher in Bytes
    pub fn bytes(&self) -> usize {
        match &self.data {
            PcmData::I16(v) => v.len() * 2,
            PcmData::F32(v) => v.len() * 4,
            PcmData::Growing(GrowData::I16(g)) => g.bytes(),
            PcmData::Growing(GrowData::F32(g)) => g.bytes(),
        }
    }
}

/// Woher ein nachzuladendes Sample kommt
#[derive(Clone, Debug)]
pub enum LazySource {
    /// Eigene Sampledatei (SFZ)
    File(std::path::PathBuf),
    /// Abschnitt einer SF2-Datei: `len` Frames, 16 Bit mono, ab Byte `offset`. Ihn lesen
    /// Hintergrund-Threads. (Früher war die Datei in den Speicher eingeblendet; dann las aber
    /// der Audio-Thread fehlende Stellen selbst von der Platte – die Musik ruckelte.)
    Part { file: Arc<std::fs::File>, offset: u64, len: usize },
}

/// SF2-Samples bis zu dieser Länge (Frames) kommen gleich ganz und auf Dauer in den Speicher
pub const SHORT_PART: usize = 2 * super::stream::HEAD_FRAMES;

/// Eine Wellenform, die sofort oder erst bei Bedarf geladen wird.
///
/// Nachgeladene Samples (ohne Vorladen) liegen nie ganz auf Dauer im Speicher: Vorab
/// wird nur ihr Anfang geladen (`head`). Beim Anschlag entpackt ein Hintergrund-Thread das
/// Sample in `full`, während die Stimme schon den Anfang spielt, aber nur so weit, wie
/// Stimmen es bald brauchen (`want`); wird es eine Weile nicht gebraucht, gibt der
/// Aufräumer es wieder frei (siehe `stream`). SF2-Samples ohne Vorladen ebenso.
pub struct Wave {
    /// Vollständig im Speicher (SF2, SF3, vorgeladene SFZ-Samples, kurze Dateien)
    pub pcm: OnceLock<Arc<Pcm>>,
    pub lazy: Option<LazySource>,
    pub loading: AtomicBool,
    pub failed: AtomicBool,
    /// Der Anfang eines nachgeladenen Samples (bleibt im Speicher)
    head: OnceLock<Arc<Pcm>>,
    /// Gesamtlänge in Frames, sobald bekannt
    total: AtomicUsize,
    /// Das ganze Sample, solange es gebraucht wird (wird im Hintergrund gefüllt)
    full: Mutex<Option<Arc<Pcm>>>,
    has_full: AtomicBool,
    /// Ein Ladeauftrag für das ganze Sample ist unterwegs oder erledigt
    pub(crate) requested: AtomicBool,
    /// Zuletzt erklungen (Millisekunden, siehe `stream::now_ms`)
    last_used: AtomicU64,
    /// Bis zu diesem Frame brauchen Stimmen das ganze Sample bald; weiter lädt der
    /// Hintergrund vorerst nicht
    want: AtomicUsize,
}

/// Was eine Stimme zum Abspielen bekommt
pub struct Play {
    pub pcm: Arc<Pcm>,
    /// Gesamtlänge des Samples in Frames (kann größer sein als das bisher Geladene)
    pub total: usize,
    /// Es folgt noch mehr (Anfang oder noch wachsender Puffer)
    pub more: bool,
}

impl Wave {
    fn new(pcm: OnceLock<Arc<Pcm>>, lazy: Option<LazySource>) -> Wave {
        Wave {
            pcm,
            lazy,
            loading: AtomicBool::new(false),
            failed: AtomicBool::new(false),
            head: OnceLock::new(),
            total: AtomicUsize::new(0),
            full: Mutex::new(None),
            has_full: AtomicBool::new(false),
            requested: AtomicBool::new(false),
            last_used: AtomicU64::new(0),
            want: AtomicUsize::new(0),
        }
    }

    pub fn ready(pcm: Pcm) -> Arc<Wave> {
        let w = Wave::new(OnceLock::new(), None);
        let _ = w.pcm.set(Arc::new(pcm));
        Arc::new(w)
    }

    pub fn lazy(path: std::path::PathBuf) -> Arc<Wave> {
        Arc::new(Wave::new(OnceLock::new(), Some(LazySource::File(path))))
    }

    /// Abschnitt einer SF2-Datei (`len` Frames ab Byte `offset`)
    pub fn part(file: Arc<std::fs::File>, offset: u64, len: usize) -> Arc<Wave> {
        let w = Wave::new(OnceLock::new(), Some(LazySource::Part { file, offset, len }));
        w.set_total(len);
        Arc::new(w)
    }

    /// Länge in Frames, soweit ohne Laden bekannt (0 = unbekannt)
    pub fn known_frames(&self) -> usize {
        self.pcm.get().map_or_else(|| self.total.load(Ordering::Acquire), |p| p.frames())
    }

    /// Eine Stimme braucht das Sample bald bis zu diesem Frame. Blockiert nie (Audio-Thread).
    pub fn want(&self, frames: usize) {
        self.want.fetch_max(frames, Ordering::Relaxed);
    }

    pub(crate) fn wanted(&self) -> usize {
        self.want.load(Ordering::Relaxed)
    }

    /// So weit ist das ganze Sample bisher geladen (0 = gar nicht)
    #[allow(dead_code)]
    pub fn loaded_frames(&self) -> usize {
        self.pcm.get().map(|p| p.frames()).or_else(|| self.current_full().map(|f| f.frames())).unwrap_or(0)
    }

    /// Wartet, bis eine Note sofort starten kann, und lädt nötigenfalls selbst den Anfang
    /// (kurze Samples ganz). `false` bei Fehler oder Abbruch. Nie im Audio-Thread.
    pub fn prepare(self: &Arc<Self>, cancelled: impl Fn() -> bool) -> bool {
        loop {
            if self.playable().is_some() {
                return true;
            }
            if self.lazy.is_none() || self.failed.load(Ordering::Relaxed) || cancelled() {
                return false;
            }
            self.ensure_head();
            if self.playable().is_none() {
                // Ein anderer Thread lädt es gerade
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        }
    }

    /// Nur wenn das Sample vollständig und dauerhaft im Speicher liegt
    pub fn get(&self) -> Option<&Arc<Pcm>> {
        self.pcm.get()
    }

    /// Lädt das ganze Sample dauerhaft (Vorladen in den RAM). Läuft im Hintergrund-Thread.
    pub fn ensure_loaded(&self) {
        if self.pcm.get().is_some() || self.failed.load(Ordering::Relaxed) {
            return;
        }
        // SF2 lädt mit „Vorladen“ alles schon beim Einlesen, hier geht es nur um SFZ
        let Some(LazySource::File(path)) = &self.lazy else { return };
        if self.loading.swap(true, Ordering::AcqRel) {
            return;
        }
        match super::pcm::load_file(path) {
            Ok(p) => {
                let _ = self.pcm.set(Arc::new(p));
            }
            Err(_) => self.failed.store(true, Ordering::Relaxed),
        }
        self.loading.store(false, Ordering::Release);
    }

    /// Lädt nur den Anfang (ohne Vorladen). Ist das Sample kurz, liegt es danach ganz im Speicher.
    pub fn ensure_head(self: &Arc<Self>) {
        if self.pcm.get().is_some() || self.head.get().is_some() || self.failed.load(Ordering::Relaxed) {
            return;
        }
        let path = match &self.lazy {
            Some(LazySource::File(path)) => path,
            Some(LazySource::Part { file, offset, len }) => {
                if self.loading.swap(true, Ordering::AcqRel) {
                    return;
                }
                let short = *len <= SHORT_PART;
                match super::pcm::load_part(file, *offset, if short { *len } else { super::stream::HEAD_FRAMES }) {
                    Ok(p) if short => {
                        let _ = self.pcm.set(Arc::new(p));
                    }
                    Ok(p) => {
                        let _ = self.head.set(Arc::new(p));
                    }
                    Err(_) => self.failed.store(true, Ordering::Relaxed),
                }
                self.loading.store(false, Ordering::Release);
                return;
            }
            None => return,
        };
        if self.loading.swap(true, Ordering::AcqRel) {
            return;
        }
        match super::pcm::load_head(path, super::stream::HEAD_FRAMES) {
            Ok((p, None)) => {
                let _ = self.pcm.set(Arc::new(p));
            }
            Ok((p, Some(total))) => {
                self.total.store(total, Ordering::Release);
                let _ = self.head.set(Arc::new(p));
            }
            Err(_) => self.failed.store(true, Ordering::Relaxed),
        }
        self.loading.store(false, Ordering::Release);
    }

    /// Vom Ladeauftrag: Anfang und Länge eintragen, falls noch nicht geschehen
    pub(crate) fn set_head(&self, head: Pcm, total: usize) {
        self.total.store(total, Ordering::Release);
        let _ = self.head.set(Arc::new(head));
    }

    pub(crate) fn has_head(&self) -> bool {
        self.head.get().is_some()
    }

    pub(crate) fn set_total(&self, total: usize) {
        self.total.store(total, Ordering::Release);
    }

    /// Das ganze Sample, falls geladen oder im Laden (nie blockierend)
    fn current_full(&self) -> Option<Arc<Pcm>> {
        if !self.has_full.load(Ordering::Acquire) {
            return None;
        }
        self.full.try_lock().ok().and_then(|f| f.clone())
    }

    /// Was eine neue Stimme jetzt spielen kann. Blockiert nie (Audio-Thread).
    pub fn playable(&self) -> Option<Play> {
        if let Some(p) = self.pcm.get() {
            return Some(Play { total: p.frames(), pcm: p.clone(), more: false });
        }
        let full = self.current_full();
        if let Some(f) = &full {
            if f.complete() {
                return Some(Play { total: f.frames(), pcm: f.clone(), more: false });
            }
        }
        let total = self.total.load(Ordering::Acquire);
        let head = self.head.get();
        match (full, head) {
            // Der wachsende Puffer ist schon weiter als der Anfang
            (Some(f), Some(h)) if f.frames() >= h.frames() => Some(Play { pcm: f, total, more: true }),
            (_, Some(h)) => Some(Play { pcm: h.clone(), total, more: true }),
            // Noch kein Anfang, aber der Ladeauftrag hat schon ein Stück fertig
            (Some(f), None) if f.frames() >= 4096 => Some(Play { pcm: f, total, more: true }),
            _ => None,
        }
    }

    /// Für eine Stimme, die bisher den Anfang spielt: das ganze Sample, sobald es weiter
    /// geladen ist als `need` Frames. Blockiert nie.
    pub fn full_beyond(&self, need: usize) -> Option<Arc<Pcm>> {
        if let Some(p) = self.pcm.get() {
            return Some(p.clone());
        }
        self.current_full().filter(|f| f.complete() || f.frames() > need)
    }

    /// Bittet den Hintergrund, das ganze Sample zu laden. Blockiert nie (Audio-Thread).
    pub fn request_full(self: &Arc<Self>) {
        if self.lazy.is_none()
            || self.pcm.get().is_some()
            || self.has_full.load(Ordering::Acquire)
            || self.failed.load(Ordering::Relaxed)
            || self.requested.swap(true, Ordering::AcqRel)
        {
            return;
        }
        if !super::stream::enqueue(self.clone()) {
            // Warteschlange gerade belegt: beim nächsten Mal erneut versuchen
            self.requested.store(false, Ordering::Release);
        }
    }

    /// Vom Ladeauftrag: das (noch wachsende) ganze Sample bereitstellen
    pub(crate) fn install_full(&self, pcm: Arc<Pcm>) {
        if let Ok(mut f) = self.full.lock() {
            *f = Some(pcm);
        }
        self.has_full.store(true, Ordering::Release);
    }

    /// Vom Aufräumer: das ganze Sample freigeben, wenn keine Stimme und kein Ladeauftrag
    /// es mehr hält. Liefert die frei gewordenen Bytes (0 = noch in Gebrauch).
    pub(crate) fn evict_full(&self) -> usize {
        let Ok(mut f) = self.full.lock() else { return 0 };
        let Some(p) = f.as_ref() else { return 0 };
        if Arc::strong_count(p) > 1 {
            return 0;
        }
        let bytes = p.bytes();
        let taken = f.take();
        self.has_full.store(false, Ordering::Release);
        self.want.store(0, Ordering::Relaxed);
        self.requested.store(false, Ordering::Release);
        drop(f);
        drop(taken); // Speicher geht hier zurück an Windows, nicht im Audio-Thread
        bytes
    }

    /// Größe des ganzen Samples im Speicher und ob gerade etwas es hält
    pub(crate) fn full_state(&self) -> Option<(usize, bool)> {
        let f = self.full.lock().ok()?;
        f.as_ref().map(|p| (p.bytes(), Arc::strong_count(p) > 1))
    }

    pub fn touch(&self) {
        self.last_used.store(super::stream::now_ms(), Ordering::Relaxed);
    }

    pub(crate) fn last_used(&self) -> u64 {
        self.last_used.load(Ordering::Relaxed)
    }

    /// Das ganze Sample, fertig geladen; wartet darauf. Nur für das Offline-Rendern,
    /// nie im Audio-Thread.
    pub fn wait_full(self: &Arc<Self>) -> Option<Arc<Pcm>> {
        self.want(usize::MAX);
        loop {
            if let Some(p) = self.pcm.get() {
                return Some(p.clone());
            }
            if self.failed.load(Ordering::Relaxed) || self.lazy.is_none() {
                return None;
            }
            if let Some(f) = self.current_full() {
                if f.complete() {
                    self.touch();
                    return Some(f);
                }
            } else if !self.has_full.load(Ordering::Acquire) && !self.requested.swap(true, Ordering::AcqRel) {
                // Niemand lädt es: selbst laden, in diesem Thread
                super::stream::load_now(self);
                continue;
            }
            // Ein anderer Thread lädt gerade
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
}

// ---------------------------------------------------------------------------
// Regionen und Presets
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trigger {
    Attack,
    Release,
    First,
    Legato,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilterKind {
    LowPass,
    HighPass,
}

pub struct Region {
    pub key_lo: u8,
    pub key_hi: u8,
    pub vel_lo: u8,
    pub vel_hi: u8,
    pub gens: [f32; g::COUNT],
    pub mods: Arc<Vec<Modulator>>,
    pub wave: Arc<Wave>,
    /// Sampleadressen in Frames innerhalb der Wellenform (ohne Generator-Offsets)
    pub start: u32,
    pub end: u32,
    pub loop_start: u32,
    pub loop_end: u32,
    pub sample_rate: u32,
    pub root_key: u8,
    /// Stimmkorrektur des Samples in Cent
    pub pitch_correction: f32,
    /// 0 keine Schleife, 1 Dauerschleife, 3 Schleife bis zum Loslassen, 4 One-Shot (SFZ)
    pub loop_mode: u8,
    pub trigger: Trigger,
    pub seq_length: u32,
    pub seq_position: u32,
    pub lorand: f32,
    pub hirand: f32,
    /// SFZ group/off_by bzw. SF2 exclusiveClass
    pub group: u32,
    pub off_by: u32,
    /// Ausklingen von Loslass-Samples in dB pro Sekunde
    pub rt_decay: f32,
    /// Lineare Zusatzverstärkung (SoundFont-Lautstärke, SFZ amplitude)
    pub gain: f32,
    pub sw_lokey: u8,
    pub sw_hikey: u8,
    pub sw_last: Option<u8>,
    pub filter: FilterKind,
    /// Tonhöhe folgt der Taste (SFZ pitch_keytrack 0 → feste Tonhöhe)
    pub keytrack: bool,
    /// SFZ loccN/hiccN: (Regler, von, bis) – die Region spielt nur, wenn alle Regler im Bereich
    /// liegen (z. B. Klavieraufnahmen mit und ohne Haltepedal)
    pub cc_cond: Vec<(u8, u8, u8)>,
    /// SFZ on_loccN/on_hiccN: (Regler, von, bis) – der Regler startet die Region, sobald sein
    /// Wert in den Bereich kommt (z. B. Pedalgeräusche); Tasten lösen sie dann nicht aus
    pub on_cc: Option<(u8, u8, u8)>,
    /// SFZ bend_up/bend_down in Cent (Pitchbend-Bereich nach oben und unten). Gilt, solange
    /// das Lied den Bereich nicht selbst per RPN 0 ändert.
    pub bend: Option<(f32, f32)>,
    /// Round-Robin-Zähler (seq_length/seq_position), je Region wie in sfizz
    pub seq_counter: std::sync::atomic::AtomicU32,
}

impl Region {
    pub fn matches(&self, key: u8, vel: u8) -> bool {
        key >= self.key_lo && key <= self.key_hi && vel >= self.vel_lo && vel <= self.vel_hi
    }

    /// Stehen alle Regler-Bedingungen (loccN/hiccN) im erlaubten Bereich?
    pub fn cc_ok(&self, cc: &[u8; 128]) -> bool {
        self.cc_cond.iter().all(|&(n, lo, hi)| (lo..=hi).contains(&cc[n as usize & 0x7F]))
    }

    pub fn is_keyswitched(&self) -> bool {
        self.sw_last.is_some()
    }
}

pub struct Preset {
    pub name: String,
    pub bank: u16,
    pub program: u8,
    pub regions: Vec<Region>,
}
