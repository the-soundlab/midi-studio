//! Die geladene SoundFont-Liste (bis zu 50 Einträge) mit Vorrangregel wie in
//! VirtualMIDISynth: Ein späterer Eintrag ersetzt Presets früherer Einträge auf demselben
//! Bank-/Programmplatz.

use super::model::{Preset, Wave};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex, OnceLock};

pub const MAX_FONTS: usize = 50;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct SoundFontEntry {
    pub path: PathBuf,
    pub enabled: bool,
    /// Samples beim Laden komplett in den Arbeitsspeicher lesen
    pub preload: bool,
    /// XG-Schlagzeug: Bank 127 der SoundFont für XG-Drumkits verwenden
    pub xgdrums: bool,
    /// Lautstärke in Prozent
    pub volume: u32,
    /// Rohwerte aus der .vmssf (Bank-/Preset-Zuordnung)
    pub bank: Option<String>,
    pub preset: Option<String>,
    /// Weitere, unbekannte Schlüssel aus der .vmssf (werden beim Export erhalten)
    pub extra: BTreeMap<String, String>,
}

impl Default for SoundFontEntry {
    fn default() -> Self {
        SoundFontEntry {
            path: PathBuf::new(),
            enabled: true,
            preload: false,
            xgdrums: false,
            volume: 100,
            bank: None,
            preset: None,
            extra: BTreeMap::new(),
        }
    }
}

impl SoundFontEntry {
    pub fn new(path: PathBuf) -> SoundFontEntry {
        SoundFontEntry { path, ..Default::default() }
    }

    pub fn file_name(&self) -> String {
        self.path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| self.path.display().to_string())
    }
}

pub fn is_soundfont_file(p: &Path) -> bool {
    matches!(
        p.extension().map(|e| e.to_string_lossy().to_lowercase()).as_deref(),
        Some("sf2") | Some("sf3") | Some("sfz")
    )
}

pub struct LoadedFont {
    /// Position in der SoundFont-Liste
    pub slot: usize,
    pub name: String,
    pub presets: Vec<Preset>,
    /// (Bank, Programm) → Preset-Index (nach Zuordnung)
    pub index: HashMap<(u16, u8), usize>,
    pub xgdrums: bool,
}

#[derive(Clone)]
pub struct PresetRef {
    pub font: Arc<LoadedFont>,
    pub idx: usize,
}

impl PresetRef {
    pub fn preset(&self) -> &Preset {
        &self.font.presets[self.idx]
    }
    pub fn name(&self) -> &str {
        &self.preset().name
    }
}

#[derive(Default)]
pub struct FontSet {
    /// In Listenreihenfolge; der letzte Eintrag hat Vorrang.
    pub fonts: Vec<Arc<LoadedFont>>,
    /// (Listenposition, Fehlermeldung)
    pub errors: Vec<(usize, String)>,
}

/// Zahlen aus einem Zuordnungswert wie „-1,5“ oder „0|8“
fn numbers(s: &Option<String>) -> Vec<i32> {
    s.as_deref()
        .unwrap_or("")
        .split(|c: char| c == ',' || c == ';' || c == '|' || c == '/' || c.is_whitespace())
        .filter_map(|t| t.trim().parse::<i32>().ok())
        .collect()
}

/// Lädt eine einzelne SoundFont; `slot` ist die Position in der Liste.
pub fn load_font(entry: &SoundFontEntry, slot: usize) -> Result<LoadedFont, String> {
    if !entry.path.exists() {
        return Err(crate::i18n::t("Datei nicht gefunden").into());
    }
    let volume = entry.volume.clamp(0, 400) as f32 / 100.0;
    let ext = entry.path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let (name, mut presets) = if ext == "sfz" {
        let f = super::sfz::load(&entry.path, entry.preload, volume)?;
        (f.name, f.presets)
    } else {
        let f = super::sf2::load(&entry.path, entry.preload, volume)?;
        (f.name, f.presets)
    };

    // Zuordnung aus der .vmssf: Quelle → Ziel (−1 = alle bzw. unverändert)
    let pn = numbers(&entry.preset);
    let bn = numbers(&entry.bank);
    let (src_p, dst_p) = match pn.as_slice() {
        [s, d, ..] => (*s, *d),
        [d] => (-1, *d),
        [] => (-1, -1),
    };
    let (src_b, dst_b) = match bn.as_slice() {
        [s, d, ..] => (*s, *d),
        [d] => (-1, *d),
        [] => (-1, -1),
    };
    if src_p >= 0 || src_b >= 0 || dst_p >= 0 || dst_b >= 0 {
        presets.retain(|p| (src_p < 0 || p.program as i32 == src_p) && (src_b < 0 || p.bank as i32 == src_b));
        for p in &mut presets {
            if dst_p >= 0 {
                p.program = dst_p.clamp(0, 127) as u8;
            }
            if dst_b >= 0 {
                p.bank = dst_b.clamp(0, 128) as u16;
            }
        }
    }

    let mut index = HashMap::new();
    for (i, p) in presets.iter().enumerate() {
        // Bei doppelten Plätzen gewinnt das erste Preset der Datei
        index.entry((p.bank, p.program)).or_insert(i);
    }
    Ok(LoadedFont { slot, name, presets, index, xgdrums: entry.xgdrums })
}

impl FontSet {
    /// Lädt alle aktiven Einträge (im aufrufenden Thread).
    pub fn load(entries: &[SoundFontEntry], mut progress: impl FnMut(usize, usize, &str)) -> FontSet {
        let mut set = FontSet::default();
        let active: Vec<(usize, &SoundFontEntry)> =
            entries.iter().enumerate().filter(|(_, e)| e.enabled).take(MAX_FONTS).collect();
        let total = active.len();
        for (k, (slot, e)) in active.into_iter().enumerate() {
            progress(k, total, &e.file_name());
            match load_font(e, slot) {
                Ok(f) => set.fonts.push(Arc::new(f)),
                Err(err) => set.errors.push((slot, err)),
            }
        }
        progress(total, total, "");
        set
    }

    /// Exakter Treffer, späteste SoundFont zuerst
    pub fn find(&self, bank: u16, program: u8) -> Option<PresetRef> {
        self.fonts
            .iter()
            .rev()
            .find_map(|f| f.index.get(&(bank, program)).map(|&idx| PresetRef { font: f.clone(), idx }))
    }

    /// Preset für einen Kanal suchen, mit den üblichen Ausweichregeln.
    pub fn resolve(&self, bank: u16, program: u8, drum: bool, xg_drum_bank: bool) -> Option<PresetRef> {
        if drum {
            if xg_drum_bank {
                if let Some(p) = self.fonts.iter().rev().filter(|f| f.xgdrums).find_map(|f| {
                    f.index.get(&(127, program)).map(|&idx| PresetRef { font: f.clone(), idx })
                }) {
                    return Some(p);
                }
            }
            return self.find(128, program).or_else(|| self.find(128, 0));
        }
        self.find(bank, program).or_else(|| self.find(0, program)).or_else(|| {
            // Manche SoundFonts (z. B. Einzelinstrumente) liegen in anderen Bänken
            if bank == 0 {
                self.fonts.iter().rev().find_map(|f| {
                    f.presets
                        .iter()
                        .position(|p| p.program == program && p.bank < 128)
                        .map(|idx| PresetRef { font: f.clone(), idx })
                })
            } else {
                None
            }
        })
    }

    /// Alle belegten Bänke (128 = Schlagzeug)
    pub fn banks(&self) -> Vec<u16> {
        let mut set: Vec<u16> = self.fonts.iter().flat_map(|f| f.index.keys().map(|(b, _)| *b)).collect();
        set.sort_unstable();
        set.dedup();
        set
    }

    /// Wirksame Presets einer Bank: (Programm, Name, SoundFont-Name)
    pub fn presets_in_bank(&self, bank: u16) -> Vec<(u8, String, String)> {
        (0..=127u8)
            .filter_map(|p| self.find(bank, p).map(|r| (p, r.name().to_string(), r.font.name.clone())))
            .collect()
    }

    pub fn preset_count(&self) -> usize {
        self.fonts.iter().map(|f| f.presets.len()).sum()
    }
}

// ---------------------------------------------------------------------------
// Vorausladen im Hintergrund
// ---------------------------------------------------------------------------

fn prefetch_sender() -> &'static Mutex<Sender<PresetRef>> {
    static TX: OnceLock<Mutex<Sender<PresetRef>>> = OnceLock::new();
    TX.get_or_init(|| {
        let (tx, rx) = channel::<PresetRef>();
        let _ = std::thread::Builder::new().name("soundfont-prefetch".into()).spawn(move || {
            while let Ok(p) = rx.recv() {
                // Was noch nicht spielbereit ist (auch nach dem Freigeben erneut)
                let mut lazy: Vec<Arc<Wave>> =
                    p.preset().regions.iter().filter(|r| r.wave.playable().is_none()).map(|r| r.wave.clone()).collect();
                lazy.sort_by_key(|w| Arc::as_ptr(w) as usize);
                lazy.dedup_by_key(|w| Arc::as_ptr(w) as usize);
                // Von SFZ-Samples nur die Anfänge; den Rest lädt der Hintergrund beim Anschlag
                super::sfz::load_parallel(&lazy, false);
            }
        });
        Mutex::new(tx)
    })
}

/// Sorgt dafür, dass die Samples eines Presets bald im Speicher liegen.
pub fn prefetch(p: &PresetRef) {
    if let Ok(tx) = prefetch_sender().lock() {
        let _ = tx.send(p.clone());
    }
}
