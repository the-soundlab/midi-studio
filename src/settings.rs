//! Einstellungen. Portabel: Liegt neben der EXE eine Datei „portable.txt“ (oder schon eine
//! „settings.json“), wird dort gespeichert, sonst unter %APPDATA%\MidiStudio.

use crate::engine::Output;
use crate::export::{Format, Split};
use crate::synth::fontset::SoundFontEntry;
use crate::synth::FxSettings;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::OnceLock;

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum RepeatMode {
    #[default]
    Off,
    All,
    One,
}

/// Übungsmodus: zuletzt gewählte Angaben, Tempo in Prozent
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct PracticeOptions {
    pub track: u32,
    pub start: u32,
    /// So viel schneller nach jedem guten Durchgang
    pub raise: u32,
    pub target: u32,
    pub any_octave: bool,
    /// Fehlende Töne ansagen, wenn das Lied wartet
    pub hint: bool,
    /// Instrument der Spur zum Spielen übernehmen
    pub take_sound: bool,
}

impl Default for PracticeOptions {
    fn default() -> Self {
        PracticeOptions { track: u32::MAX, start: 60, raise: 5, target: 100, any_octave: false, hint: true, take_sound: true }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct SynthOptions {
    pub voices: u32,
    /// Ausgangsverstärkung in Prozent
    pub gain: u32,
    pub reverb_room: u32,
    pub reverb_damp: u32,
    pub reverb_width: u32,
    pub reverb_level: u32,
    pub chorus_level: u32,
    pub chorus_rate: u32,
    pub chorus_depth: u32,
    pub delay_ms: u32,
    pub delay_feedback: u32,
    pub delay_level: u32,
    /// Black-MIDI-Modus (schneller, etwas schlichterer Klang)
    pub black_midi: bool,
    /// Im Black-MIDI-Modus entfallen Noten mit kleinerem Anschlag
    pub black_min_vel: u32,
    /// Im Black-MIDI-Modus rechnet der Player mit dieser Abtastrate (0 = wie die Ausgabe)
    pub black_rate: u32,
    /// Interpolation: 0 keine, 1 linear, 2 kubisch, 3 Sinc 8, 4 Sinc 16 (`synth::sinc`)
    pub interpolation: u32,
    /// Bit-Tiefe der Ausgabe zum Spaß verringern: 0 = volle Qualität, sonst 16, 12, 8 oder 4
    pub bit_depth: u32,
    /// Effekte ein oder aus (aus: Pegel 0, die Werte bleiben gespeichert)
    pub reverb_on: bool,
    pub chorus_on: bool,
    pub delay_on: bool,
    /// Hall-Angaben der MIDI-Datei (GS/XG) relativ zu den eigenen Hallwerten übernehmen
    pub reverb_from_file: bool,

    // Einstellungen wie in VirtualMIDISynth
    /// Zusätzlicher Ausgabepuffer in Millisekunden (0..1000)
    pub extra_buffer_ms: u32,
    /// So lange braucht ein externer MIDI-Ausgang (etwa VirtualMIDISynth), bis ein Ton zu hören
    /// ist (Millisekunden, 0..1000): wird bei der Aufnahme herausgerechnet, das Metronom klickt
    /// entsprechend später
    pub midi_out_delay_ms: u32,
    /// Abtastrate des Synthesizers (0 = wie das Audiogerät), auf die Geräterate umgerechnet
    pub output_rate: u32,
    /// MIDI-Effekte (Haltepedal, Hall, Chorus, Delay, Tremolo, Phaser) nicht rechnen
    pub midi_fx_off: bool,
    /// Nur Mono ausgeben
    pub mono: bool,
    /// Note-Off beendet nur die älteste Note einer Taste
    pub note_off_oldest: bool,
    /// Höchste Rechenzeit für die Stimmen in Prozent der Echtzeit (0 = keine Grenze)
    pub cpu_limit: u32,
    /// MIDI-Ereignisse nur am Anfang jedes Audioblocks verarbeiten (ungenaueres Timing)
    pub sync_events: bool,
    /// Hallart: 0 = eigener Hall, 1 = MIDI-Hall wie VirtualMIDISynth
    pub reverb_mode: u32,
    /// MIDI-Hall: Hall- und Chorus-Pegel 0..127
    pub midi_reverb: u32,
    pub midi_chorus: u32,
    /// MIDI-Hall: Hall- und Chorus-Angaben aus SysEx-Nachrichten übergehen
    pub sysex_override: bool,
}

impl Default for SynthOptions {
    fn default() -> Self {
        SynthOptions {
            voices: 256,
            gain: 100,
            reverb_room: 62,
            reverb_damp: 40,
            reverb_width: 100,
            reverb_level: 100,
            chorus_level: 100,
            chorus_rate: 40,
            chorus_depth: 30,
            delay_ms: 330,
            delay_feedback: 38,
            delay_level: 80,
            black_midi: false,
            black_min_vel: 10,
            black_rate: 0,
            interpolation: crate::synth::sinc::SINC8 as u32,
            bit_depth: 0,
            reverb_on: true,
            chorus_on: true,
            delay_on: true,
            reverb_from_file: true,
            extra_buffer_ms: 0,
            midi_out_delay_ms: 0,
            output_rate: 0,
            midi_fx_off: false,
            mono: false,
            note_off_oldest: false,
            cpu_limit: crate::synth::CPU_LIMIT_DEFAULT as u32,
            sync_events: false,
            reverb_mode: 0,
            midi_reverb: 64,
            midi_chorus: 64,
            sysex_override: false,
        }
    }
}

/// Wählbare Abtastraten des Synthesizers (0 = wie das Audiogerät)
pub const OUTPUT_RATES: [u32; 7] = [0, 22050, 32000, 44100, 48000, 88200, 96000];

impl SynthOptions {
    /// Für `Synth::set_black_midi`
    pub fn black(&self) -> Option<u8> {
        self.black_midi.then(|| self.black_min_vel.clamp(1, 127) as u8)
    }

    /// Abtastrate des Players im Black-MIDI-Modus (0 = wie die Ausgabe oder Modus aus)
    pub fn black_rate_hz(&self) -> u32 {
        if self.black_midi && (8000..=48000).contains(&self.black_rate) { self.black_rate } else { 0 }
    }

    /// Für `Synth::set_interpolation`
    pub fn interp(&self) -> u8 {
        self.interpolation.min(crate::synth::sinc::SINC16 as u32) as u8
    }

    /// Bit-Tiefe der Ausgabe (0 = unverändert)
    pub fn bits(&self) -> u8 {
        match self.bit_depth {
            4 | 8 | 12 | 16 => self.bit_depth as u8,
            _ => 0,
        }
    }

    pub fn gain_factor(&self) -> f32 {
        self.gain as f32 / 100.0
    }

    /// Abtastrate des Synthesizers (0 = wie das Audiogerät)
    pub fn synth_rate(&self) -> u32 {
        if OUTPUT_RATES.contains(&self.output_rate) { self.output_rate } else { 0 }
    }

    /// Wird der MIDI-Hall wie in VirtualMIDISynth verwendet?
    pub fn midi_reverb_mode(&self) -> bool {
        self.reverb_mode == crate::synth::effects::REVERB_MIDI as u32
    }

    pub fn fx(&self) -> FxSettings {
        // Beim MIDI-Hall sind die eigenen Pegel nur noch Ein/Aus (Effekte-Menü)
        let midi = self.midi_reverb_mode();
        let level = |on: bool, v: u32| match (on, midi) {
            (false, _) => 0.0,
            (true, true) => 1.0,
            (true, false) => v as f32 / 100.0,
        };
        FxSettings {
            reverb_room: self.reverb_room as f32 / 100.0,
            reverb_damp: self.reverb_damp as f32 / 100.0,
            reverb_width: self.reverb_width as f32 / 100.0,
            reverb_level: level(self.reverb_on, self.reverb_level),
            chorus_level: level(self.chorus_on, self.chorus_level),
            chorus_rate: self.chorus_rate as f32 / 100.0,
            chorus_depth_ms: self.chorus_depth as f32 / 10.0,
            delay_time: self.delay_ms as f32 / 1000.0,
            delay_feedback: self.delay_feedback as f32 / 100.0,
            delay_level: if self.delay_on { self.delay_level as f32 / 100.0 } else { 0.0 },
            reverb_from_file: self.reverb_from_file,
            reverb_mode: if midi { crate::synth::effects::REVERB_MIDI } else { crate::synth::effects::REVERB_OWN },
            midi_reverb: self.midi_reverb.min(127) as u8,
            midi_chorus: self.midi_chorus.min(127) as u8,
            sysex_override: self.sysex_override,
            midi_fx_off: self.midi_fx_off,
        }
    }
}

/// Zuletzt gewählte Exporteinstellungen
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct ExportSettings {
    pub format: Format,
    pub sample_rate: u32,
    pub normalize: bool,
    pub split: Split,
    pub black_midi: bool,
    pub next_to_source: bool,
    pub folder: Option<PathBuf>,
    pub overwrite: bool,
}

impl Default for ExportSettings {
    fn default() -> Self {
        ExportSettings {
            format: Format::Wav16,
            sample_rate: 44100,
            normalize: true,
            split: Split::Mix,
            black_midi: false,
            next_to_source: true,
            folder: None,
            overwrite: false,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Settings {
    pub soundfonts: Vec<SoundFontEntry>,
    pub audio_device: Option<String>,
    pub synth: SynthOptions,

    // MIDI-Player
    pub player_output: Output,
    pub playlist: Vec<PathBuf>,
    /// Hinzugefügte Ordner und ZIP-Archive (eigene Knoten im Baum). Fehlt bei Einstellungen
    /// aus älteren Versionen; dann wird es aus der Liste erraten.
    pub playlist_roots: Option<Vec<PathBuf>>,
    /// Ordner im Baum mit vollem Pfad statt nur mit ihrem Namen beschriften
    pub tree_full_paths: bool,
    /// Zuletzt gewählte Sortierung der Wiedergabeliste: "name", "title", "date", "duration",
    /// "size" oder "format"; dazu absteigend ja/nein
    pub playlist_sort: String,
    pub playlist_sort_desc: bool,
    pub current: Option<usize>,
    pub volume: f32,
    pub mix: crate::engine::ChannelMix,
    /// Titel gleich laut spielen (Lautstärkeausgleich)
    pub level: bool,
    pub practice: PracticeOptions,
    /// Beim Start auf GitHub nach einer neuen Version suchen
    pub update_check: bool,
    /// Zugewiesene Regler des MIDI-Keyboards
    pub knobs: Vec<crate::knobs::Knob>,
    pub repeat: RepeatMode,
    pub shuffle: bool,
    pub speed_percent: u32,
    pub transpose: i32,
    pub announce_lyrics: bool,
    pub last_dir: Option<PathBuf>,
    pub last_sf_dir: Option<PathBuf>,
    pub export: ExportSettings,

    // Instrument
    pub inst_output: Output,
    pub midi_input: Option<String>,
    /// Kanal des MIDI-Keyboards beibehalten statt auf den gewählten Kanal umzulegen
    pub keep_input_channel: bool,
    pub channel: u8,
    /// Oktave der oberen Tastenreihe (Q = C dieser Oktave)
    pub octave: i32,
    pub velocity: u8,
    pub pb_range: u8,
    pub sustain_toggle: bool,
    /// (Bank, Programm) je Kanal
    pub programs: Vec<(u16, u8)>,

    pub tab: u32,
    pub first_run_done: bool,
    /// Oberflächensprache: "" = wie Windows, "de" oder "en"
    pub language: String,
    /// Pegelanzeige und Aktivitätsanzeige (Stimmen, Last) ausblenden
    pub hide_activity: bool,
    /// Fenster beim Verschieben an Bildschirmrändern einrasten lassen (Umschalt setzt aus)
    pub snap_windows: bool,

    // Aufnahme im Track-Editor
    pub rec_metronome: bool,
    /// Vor der Aufnahme einen Takt vorzählen
    pub rec_count_in: bool,
    /// Quantisieren: Raster (Index in der Auswahl), Stärke in Prozent, Längen mitnehmen
    pub quant_grid: u32,
    pub quant_strength: u32,
    pub quant_lengths: bool,
    /// Aufnahme in die gewählte Spur statt in eine neue
    pub rec_into_selected: bool,
    /// Metronom auch bei normaler Wiedergabe
    pub play_metronome: bool,
    /// Mit A-B-Schleife: nur zwischen A und B aufnehmen (Punch-in)
    pub rec_punch: bool,
    /// Schleifenaufnahme: jeder Durchgang eine eigene Spur (sonst übereinander)
    pub rec_takes: bool,
    /// Noteneingabe: Länge (Index in der Auswahl) und Anschlag
    pub step_len: u32,
    pub step_vel: u8,
    /// Ungespeicherte Änderungen automatisch sichern
    pub autosave: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            soundfonts: Vec::new(),
            audio_device: None,
            synth: SynthOptions::default(),
            player_output: Output::Internal,
            playlist: Vec::new(),
            playlist_roots: None,
            tree_full_paths: false,
            playlist_sort: "name".into(),
            playlist_sort_desc: false,
            current: None,
            volume: 0.8,
            mix: Default::default(),
            level: false,
            practice: Default::default(),
            update_check: false,
            knobs: Vec::new(),
            repeat: RepeatMode::Off,
            shuffle: false,
            speed_percent: 100,
            transpose: 0,
            announce_lyrics: false,
            last_dir: None,
            last_sf_dir: None,
            export: ExportSettings::default(),
            inst_output: Output::Internal,
            midi_input: None,
            keep_input_channel: false,
            channel: 0,
            octave: 4,
            velocity: 100,
            pb_range: 2,
            sustain_toggle: false,
            // Kanal 10 ist wie bei GM das Schlagzeug
            programs: (0..16).map(|c| if c == 9 { (128, 0) } else { (0, 0) }).collect(),
            tab: 0,
            first_run_done: false,
            language: String::new(),
            hide_activity: false,
            snap_windows: false,
            rec_metronome: true,
            rec_count_in: true,
            quant_grid: 3,
            quant_strength: 100,
            quant_lengths: false,
            rec_into_selected: false,
            play_metronome: false,
            rec_punch: false,
            rec_takes: false,
            step_len: 4,
            step_vel: 100,
            autosave: true,
        }
    }
}

pub fn exe_dir() -> PathBuf {
    std::env::current_exe().ok().and_then(|p| p.parent().map(|p| p.to_path_buf())).unwrap_or_else(|| PathBuf::from("."))
}

pub fn is_portable() -> bool {
    static P: OnceLock<bool> = OnceLock::new();
    *P.get_or_init(|| {
        let d = exe_dir();
        d.join("portable.txt").exists() || d.join("settings.json").exists()
    })
}

pub fn data_dir() -> PathBuf {
    if is_portable() {
        return exe_dir();
    }
    std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("MidiStudio")
}

impl Settings {
    fn file() -> PathBuf {
        data_dir().join("settings.json")
    }

    pub fn load() -> Settings {
        let mut s: Settings = std::fs::read_to_string(Self::file())
            .ok()
            .and_then(|s| serde_json::from_str(s.trim_start_matches('\u{feff}')).ok())
            .unwrap_or_default();
        s.programs.resize(16, (0, 0));
        s.channel = s.channel.min(15);
        s.velocity = s.velocity.clamp(1, 127);
        s.pb_range = s.pb_range.clamp(1, 24);
        s.octave = s.octave.clamp(0, 9);
        s.speed_percent = s.speed_percent.clamp(25, 400);
        s.transpose = s.transpose.clamp(-24, 24);
        s
    }

    pub fn save(&self) {
        let _ = std::fs::create_dir_all(data_dir());
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let tmp = Self::file().with_extension("json.tmp");
            if std::fs::write(&tmp, json).is_ok() {
                let _ = std::fs::rename(&tmp, Self::file());
            }
        }
    }
}
