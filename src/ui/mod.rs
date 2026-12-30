//! Oberfläche aus nativen Windows-Steuerelementen (wxWidgets über wxDragon).
//!
//! Grundsätze für Barrierefreiheit:
//! * Jedes Bedienelement hat eine sichtbare Beschriftung mit Zugriffstaste (Alt+Buchstabe),
//!   die Windows auch als Namen an Bildschirmleser meldet.
//! * Alles ist per Tastatur erreichbar; die Menüs nennen ihre Tastenkürzel.
//! * Zustandsänderungen ohne Fokuswechsel werden über UI Automation angesagt.
//! * Farben kommen aus dem System (Hochkontrast, dunkles Design).

mod bars;
mod dialogs;
mod editor;
mod exporter;
mod instrument;
mod knobs;
mod level;
mod mixer;
mod player;
mod curves;
mod notelist;
mod practice;
mod updates;
mod notes;
mod record;
mod restore;
mod snap;

use crate::a11y;
use crate::audio::{self, AudioCtl};
use crate::engine::{self, lock, Engine, Output, Shared};
use crate::i18n::{en, t};
use crate::ipc;
use crate::keyboard::{self, KeyState};
use crate::midifile::{Song, Timeline};
use crate::midiio::{InputConn, PortHub};
use crate::scan;
use crate::settings::{RepeatMode, Settings};
use crate::synth::fontset::FontSet;
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::ffi::c_void;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU8};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use wxdragon::accessible::{AccObjectType, Accessible};
use wxdragon::prelude::*;

pub(super) use instrument::InstW;
pub(super) use player::{Entry, PlayerW};

// ---------- Befehls-IDs ----------

pub(super) const ID_OPEN: i32 = 6001;
pub(super) const ID_ADD_FILES: i32 = 6002;
pub(super) const ID_ADD_FOLDER: i32 = 6003;
pub(super) const ID_SAVE: i32 = 6004;
pub(super) const ID_SAVE_AS: i32 = 6005;
pub(super) const ID_EXPORT_WAV: i32 = 6006;
pub(super) const ID_SOUNDFONTS: i32 = 6007;
pub(super) const ID_SETTINGS: i32 = 6008;
/// Einstellungen gleich auf dem Reiter Effekte öffnen (Effekte-Menü)
pub(super) const ID_FX_SETTINGS: i32 = 6064;
pub(super) const ID_RESCAN: i32 = 6009;

pub(super) const ID_PLAY_PAUSE: i32 = 6010;
pub(super) const ID_STOP: i32 = 6011;
pub(super) const ID_NEXT: i32 = 6012;
pub(super) const ID_PREV: i32 = 6013;
pub(super) const ID_FORWARD: i32 = 6014;
pub(super) const ID_BACKWARD: i32 = 6015;
pub(super) const ID_GOTO: i32 = 6016;
pub(super) const ID_SAY_STATUS: i32 = 6017;
pub(super) const ID_REPEAT_OFF: i32 = 6020;
pub(super) const ID_REPEAT_ALL: i32 = 6021;
pub(super) const ID_REPEAT_ONE: i32 = 6022;
pub(super) const ID_REPEAT_CYCLE: i32 = 6023;
pub(super) const ID_SHUFFLE: i32 = 6024;
pub(super) const ID_LOOP_A: i32 = 6025;
pub(super) const ID_LOOP_B: i32 = 6026;
pub(super) const ID_LOOP_CLEAR: i32 = 6027;
pub(super) const ID_FX_REVERB: i32 = 6035;
pub(super) const ID_FX_CHORUS: i32 = 6036;
pub(super) const ID_FX_DELAY: i32 = 6037;
pub(super) const ID_FX_FROM_FILE: i32 = 6038;
pub(super) const ID_VOL_UP: i32 = 6030;
pub(super) const ID_VOL_DOWN: i32 = 6031;
pub(super) const ID_MUTE: i32 = 6032;
pub(super) const ID_PANIC: i32 = 6033;
pub(super) const ID_LYRICS: i32 = 6034;

pub(super) const ID_UNDO: i32 = 6040;
pub(super) const ID_TRACK_EDIT: i32 = 6041;
pub(super) const ID_TRACK_EVENTS: i32 = 6042;
pub(super) const ID_TRACK_MUTE: i32 = 6043;
pub(super) const ID_TRACK_SOLO: i32 = 6044;
pub(super) const ID_TRACK_DELETE: i32 = 6045;
pub(super) const ID_TEMPO_SCALE: i32 = 6046;
pub(super) const ID_PLAYLIST_REMOVE: i32 = 6047;
pub(super) const ID_PLAYLIST_PLAY: i32 = 6048;
pub(super) const ID_PLAYLIST_CLEAR: i32 = 6049;

pub(super) const ID_TAB_PLAYER: i32 = 6050;
pub(super) const ID_TAB_INSTRUMENT: i32 = 6051;
pub(super) const ID_FOCUS_PLAYLIST: i32 = 6052;
pub(super) const ID_SHOW_CURRENT: i32 = 6053;
pub(super) const ID_FOCUS_PROGRAMS: i32 = 6054;
pub(super) const ID_FOCUS_SEARCH: i32 = 6055;
pub(super) const ID_PLAYLIST_REVEAL: i32 = 6056;
pub(super) const ID_PLAYLIST_IMPORT: i32 = 6057;
pub(super) const ID_PLAYLIST_EXPORT: i32 = 6058;
pub(super) const ID_PLAYLIST_REFRESH: i32 = 6059;
/// Ins Fenster gezogene oder per Befehlszeile übergebene Wiedergabelisten (`App::dropped_lists`)
pub(super) const ID_PLAYLIST_DROPPED: i32 = 6063;
pub(super) const ID_TREE_FULL_PATHS: i32 = 6065;

pub(super) const ID_INST_RESET: i32 = 6060;
pub(super) const ID_INST_SUSTAIN_MODE: i32 = 6061;
pub(super) const ID_INST_SAY: i32 = 6062;

pub(super) const ID_HELP_KEYS: i32 = 6070;
pub(super) const ID_FIRST_RUN: i32 = 6071;
pub(super) const ID_EXPORT_REPORT: i32 = 6072;

pub(super) const ID_EDITOR: i32 = 6080;
pub(super) const ID_EDITOR_CLOSE: i32 = 6081;
pub(super) const ID_EDITOR_HELP: i32 = 6082;
pub(super) const ID_REC_TOGGLE: i32 = 6090;
pub(super) const ID_REC_METRONOME: i32 = 6091;
pub(super) const ID_REC_COUNT_IN: i32 = 6092;
pub(super) const ID_QUANTIZE: i32 = 6093;
pub(super) const ID_NEW_FILE: i32 = 6094;
pub(super) const ID_REC_INTO_SELECTED: i32 = 6095;
pub(super) const ID_PLAY_METRONOME: i32 = 6096;
pub(super) const ID_NOTE_ENTRY: i32 = 6097;
pub(super) const ID_TRACK_ADD: i32 = 6098;
pub(super) const ID_NOTE_LIST: i32 = 6099;
pub(super) const ID_BARS_COPY: i32 = 6100;
pub(super) const ID_BARS_CUT: i32 = 6101;
pub(super) const ID_BARS_PASTE: i32 = 6102;
pub(super) const ID_BARS_DELETE: i32 = 6103;
pub(super) const ID_BARS_INSERT: i32 = 6104;
pub(super) const ID_REC_PUNCH: i32 = 6105;
pub(super) const ID_REC_TAKES: i32 = 6106;
pub(super) const ID_LOOP_BARS: i32 = 6107;
pub(super) const ID_CURVES: i32 = 6108;
// Sortieren im Kontextmenü der Wiedergabeliste (Reihenfolge wie `player::SORTS`)
pub(super) const ID_SORT_NAME: i32 = 6110;
pub(super) const ID_SORT_FORMAT: i32 = 6115;
pub(super) const ID_SORT_ASC: i32 = 6116;
pub(super) const ID_SORT_DESC: i32 = 6117;
pub(super) const ID_SORT_ALL: i32 = 6118;
pub(super) const ID_MIXER: i32 = 6130;
pub(super) const ID_MIXER_CHANNELS: i32 = 6131;
pub(super) const ID_LEVEL: i32 = 6132;
pub(super) const ID_PRACTICE: i32 = 6133;
pub(super) const ID_PRACTICE_NOTES: i32 = 6134;
pub(super) const ID_KNOBS: i32 = 6135;
pub(super) const ID_KNOB_LEARN: i32 = 6136;
pub(super) const ID_UPDATE: i32 = 6137;
pub(super) const ID_UPDATE_AUTO: i32 = 6138;
pub(super) const ID_UPDATE_RESULT: i32 = 6139;
pub(super) const ID_BACKUP_RESTORE: i32 = 6120;
pub(super) const ID_AUTOSAVE: i32 = 6121;
/// Nach dem Start: Sicherungen eines abgestürzten Programms anbieten
pub(super) const ID_BACKUP_CHECK: i32 = 6122;

/// MSAA: EVENT_OBJECT_VALUECHANGE
pub(super) const EVENT_OBJECT_VALUECHANGE: u32 = 0x800E;

pub(super) const APP_NAME: &str = "MIDI Studio";

const HELP_TEXT: &str = "Allgemein
Strg+1: Reiter MIDI-Player
Strg+2: Reiter Instrument (springt in den Spielbereich)
Strg+Tab: Reiter wechseln
Strg+Umschalt+K: SoundFonts verwalten
Strg+Umschalt+E: Einstellungen (Audiogerät, Klangqualität und Bit-Tiefe, Effekte, Stimmen)
Strg+Umschalt+R: MIDI-Geräte neu einlesen
F12: Alle Noten aus (Panik)
Alt+unterstrichener Buchstabe: zum beschrifteten Bedienelement
SoundFonts, .vmssf-Listen und MIDI-Dateien können ins Fenster gezogen werden.

MIDI-Player
Strg+P: Abspielen oder Pause (in der Wiedergabeliste auch Leertaste)
Strg+S: Stopp
Strg+F und Strg+B: nächste und vorherige Datei
Strg+Umschalt+F und Strg+Umschalt+B: 10 Sekunden vor und zurück
Strg+G: Gehe zu Position
Strg+Umschalt+I: Was läuft gerade?
Strg+T: Wiederholen umschalten (aus, ganze Liste, aktuelle Datei)
Strg+H: Zufällige Reihenfolge ein oder aus
Strg+Umschalt+1 und Strg+Umschalt+2: Punkt A und Punkt B der A-B-Schleife setzen (danach springt die
Wiedergabe immer wieder von B zurück zu A), Strg+Umschalt+3: Schleife aufheben
F9 und F8: lauter und leiser, F7: stumm
Strg+K: Kanalmixer an oder aus, Strg+M: Kanäle einstellen (stumm, solo oder leiser, ohne die Datei zu ändern).
In der Kanalliste: M stumm, S solo, Plus und Minus lauter und leiser, Leertaste Pause. Der Export nimmt die
Datei immer ohne Kanalmixer.
Menü Wiedergabe, Titel gleich laut spielen: misst jeden Titel im Hintergrund und gleicht leise und laute Titel an
(nur mit dem internen Synthesizer). Strg+Umschalt+I nennt den Ausgleich in Dezibel.
Strg+U: Übungsmodus. Eine Spur schweigt, du spielst sie selbst (Spielbereich oder MIDI-Keyboard); vor jedem Ton
wartet das Lied, bis er richtig gespielt ist. Es beginnt langsam und wird nach jedem guten Durchgang schneller; gut
heißt: höchstens jeder zehnte Ton mit einem Fehler. Mit A-B-Schleife übst du nur den Abschnitt.
Strg+Umschalt+U nennt die fehlenden Töne, noch einmal Strg+U beendet die Übung.
Medientasten der Tastatur funktionieren, solange das Fenster aktiv ist.

Effekte
Strg+Umschalt+H: Hall ein oder aus
Strg+Umschalt+C: Chorus ein oder aus
Strg+Umschalt+D: Delay ein oder aus
Im Menü Effekte lässt sich außerdem abschalten, dass Hall und Chorus aus der MIDI-Datei übernommen werden.
Was läuft gerade? (Strg+Umschalt+I) nennt auch GS oder XG und den Hall und Chorus, den die Datei verlangt.

Wiedergabeliste (ein Baum, gespielt wird in dieser Reihenfolge)
Jeder hinzugefügte Ordner und jedes ZIP-Archiv ist ein eigener Ordner ganz oben, darunter seine Unterordner und Titel.
Einzeln hinzugefügte Dateien stehen direkt ganz oben. Ordner heißen nur wie ihr Ordner; volle Pfade zeigt
auf Wunsch Ansicht, Volle Ordnerpfade im Baum anzeigen (auch unter Einstellungen, Darstellung).
Strg+E: Suchen (Escape leert die Suche, Pfeil runter springt in die Liste). Während der Suche ist alles aufgeklappt.
Strg+L: Wiedergabeliste
Strg+J: Aktuelle Datei in der Liste zeigen
Pfeil rechts und links: Ordner auf- und zuklappen, Stern auf dem Ziffernblock: alles darunter aufklappen
Eingabetaste: Datei abspielen, auf einem Ordner seinen ersten Titel
Entf: Datei aus der Liste entfernen, auf einem Ordner alle Titel darin (mit Rückfrage)
F5: Liste aktualisieren. Dateien, die gerade fehlen (zum Beispiel auf einem USB-Stick), sind ausgeblendet
und erscheinen nach dem Aktualisieren an ihrer alten Stelle, sobald es sie wieder gibt.
Im Menü Datei: Wiedergabeliste importieren, exportieren und leeren
Kontextmenütaste oder Umschalt+F10: weitere Aktionen (zum Beispiel im Explorer zeigen)
Menü Hilfe: auf GitHub nach einer neuen Version suchen, auf Wunsch auch bei jedem Start

Dateien
Strg+O: MIDI-Datei öffnen, Strg+Umschalt+O: zur Wiedergabeliste hinzufügen
Strg+Umschalt+W: Exportieren als WAV, FLAC oder MP3, auch viele Dateien auf einmal
(läuft ein Export, zeigt dasselbe Kürzel seinen Fortschritt)

Track-Editor
Strg+D: Track-Editor öffnen (eigenes Fenster: Spuren bearbeiten, Ereignisse, Rückgängig, Speichern).
Im Track-Editor zeigt F1 seine eigenen Tastenkürzel.

Instrument: Spielbereich (nur dort ist die PC-Tastatur eine Klaviatur)
Q-Reihe (Q bis +): weiße Tasten ab C
Zahlenreihe (^ bis ´): schwarze Tasten dazwischen
Y-Reihe (< bis -): weiße Tasten eine Oktave tiefer, Y ist C
A-Reihe (A bis #): schwarze Tasten dazwischen
Die Tasten gelten nach ihrer Lage, also auch mit anderen Tastaturlayouts.
Pfeil rauf und runter: Kanal
Pfeil rechts und links: Oktave
Umschalt rechts und Umschalt links: einen Halbton höher und tiefer transponieren (klingende Töne gehen mit)
Pos1 und Ende: Anschlag lauter und leiser (mit Umschalt in Einerschritten)
Bild auf und Bild ab: nächstes und vorheriges Instrument
Strg+Bild auf und Strg+Bild ab: nächste und vorherige Bank
Leertaste: Sustain (halten oder umschalten, siehe Instrument-Menü)
Strg+Umschalt+A: Kanal und Instrument ansagen
Strg+I: Instrumentliste
Tab verlässt den Spielbereich.

Ein MIDI-Keyboard spielt immer, egal wo der Fokus ist. Anschlag, Sustain-Pedal, Modulationsrad und Pitchbend
werden weitergegeben; den Pitchbend-Bereich in Halbtönen stellt Alt+P ein. Programm- und Reglerwechsel vom Keyboard
erscheinen in der Instrumentliste und bei den Effektreglern.
Strg+Umschalt+M: Drehknöpfe, Fader und Tasten des Keyboards zuweisen, zum Beispiel an Lautstärke, Tempo, Hall, einen
Kanal des Mixers oder Abspielen und Pause. Strg+Umschalt+L lernt direkt: zu einem Regler gehen, die Tasten drücken,
dann den Drehknopf bewegen. Bleibt ein Drehknopf stehen, wird der neue Wert angesagt.";

const HELP_TEXT_EN: &str = "General
Ctrl+1: MIDI Player tab
Ctrl+2: Instrument tab (jumps into the play area)
Ctrl+Tab: switch tabs
Ctrl+Shift+K: manage SoundFonts
Ctrl+Shift+E: settings (audio device, sound quality and bit depth, effects, voices)
Ctrl+Shift+R: rescan MIDI devices
F12: all notes off (panic)
Alt+underlined letter: jump to the labelled control
SoundFonts, .vmssf lists and MIDI files can be dragged into the window.

MIDI Player
Ctrl+P: play or pause (in the playlist also Space)
Ctrl+S: stop
Ctrl+F and Ctrl+B: next and previous file
Ctrl+Shift+F and Ctrl+Shift+B: 10 seconds forward and back
Ctrl+G: go to position
Ctrl+Shift+I: what is playing right now?
Ctrl+T: cycle repeat mode (off, whole list, current file)
Ctrl+H: shuffle on or off
Ctrl+Shift+1 and Ctrl+Shift+2: set point A and point B of the A-B loop (playback then keeps
jumping from B back to A), Ctrl+Shift+3: clear the loop
F9 and F8: volume up and down, F7: mute
Ctrl+K: channel mixer on or off, Ctrl+M: adjust channels (mute, solo or turn down, without changing the file).
In the channel list: M mute, S solo, plus and minus louder and softer, space bar pause. Exporting always uses the
file without the channel mixer.
Playback menu, Play Tracks at Equal Loudness: measures every track in the background and evens out quiet and loud
tracks (only with the internal synthesizer). Ctrl+Shift+I tells the adjustment in decibels.
Ctrl+U: play-along practice. One track is silent and you play it yourself (play area or MIDI keyboard); before every
note the song waits until it is played correctly. It starts slowly and gets faster after every good pass; good means
at most one note in ten with a mistake. With an A-B loop you practice only that section.
Ctrl+Shift+U tells the missing notes, Ctrl+U again ends the practice.
The media keys of the keyboard work as long as the window is active.

Effects
Ctrl+Shift+H: reverb on or off
Ctrl+Shift+C: chorus on or off
Ctrl+Shift+D: delay on or off
In the Effects menu you can also stop reverb and chorus being taken from the MIDI file.
What's playing? (Ctrl+Shift+I) also names GS or XG and the reverb and chorus the file asks for.

Playlist (a tree, played in this order)
Every added folder and every ZIP archive is a folder of its own at the top, with its subfolders and titles below.
Files added one by one sit directly at the top. Folders show just their name; for full paths turn on
View, Show Full Folder Paths in the Tree (also in Settings, Appearance).
Ctrl+E: search (Escape clears the search, Down Arrow jumps into the list). While searching everything is expanded.
Ctrl+L: playlist
Ctrl+J: show the current file in the list
Right and Left Arrow: expand and collapse folders, numpad asterisk: expand everything below
Enter: play file, on a folder its first title
Del: remove the file from the list, on a folder all titles in it (after asking)
F5: refresh the list. Files that are missing at the moment (for example on a USB stick) are hidden
and appear in their old place after refreshing as soon as they exist again.
In the File menu: import, export and clear the playlist
Applications key or Shift+F10: more actions (for example show in Explorer)
Help menu: check GitHub for a new version, optionally at every start

Files
Ctrl+O: open MIDI file, Ctrl+Shift+O: add to playlist
Ctrl+Shift+W: export as WAV, FLAC or MP3, also many files at once
(while an export is running, the same shortcut shows its progress)

Track editor
Ctrl+D: open the track editor (its own window: edit tracks, events, undo, save).
In the track editor, F1 shows its own shortcuts.

Instrument: play area (only there the PC keyboard is a piano)
Q row (Q to +): white keys starting at C
Number row (^ to ´): black keys in between
Y row (< to -): white keys one octave lower, Y is C
A row (A to #): black keys in between
The keys count by their position, so they also work with other keyboard layouts.
Up Arrow and Down Arrow: channel
Right Arrow and Left Arrow: octave
Right Shift and Left Shift: transpose one semitone up and down (sounding notes follow)
Home and End: louder and softer velocity (in steps of one with Shift)
Page Up and Page Down: next and previous instrument
Ctrl+Page Up and Ctrl+Page Down: next and previous bank
Space: sustain (hold or toggle, see the Instrument menu)
Ctrl+Shift+A: announce channel and instrument
Ctrl+I: instrument list
Tab leaves the play area.

A MIDI keyboard always plays, wherever the focus is. Velocity, sustain pedal, modulation wheel and pitch bend
are passed on; Alt+P sets the pitch bend range in semitones. Program and controller changes from the keyboard
appear in the instrument list and at the effect sliders.
Ctrl+Shift+M: assign knobs, faders and buttons of the keyboard, for example to volume, tempo, reverb, a mixer channel
or play and pause. Ctrl+Shift+L learns directly: go to a control, press the keys, then move the knob. When a knob
comes to rest, the new value is announced.";

pub(super) type AppRc = Rc<RefCell<App>>;

pub(super) enum FontMsg {
    Progress(usize, usize, String),
    Done(Arc<FontSet>, u64),
}

/// Nachrichten vom MIDI-Eingang an die Oberfläche
pub(super) enum InMsg {
    Program(u8, u8),
    Cc(u8, u8, u8),
    /// Zugewiesener Regler: Kanal, Nummer, Stellung
    Knob(u8, u8, u8),
}


#[derive(Clone, Copy)]
pub(super) struct Widgets {
    pub frame: Frame,
    pub notebook: Notebook,
    pub status: StatusBar,
}

pub(super) struct Menus {
    pub repeat: [MenuItem; 3],
    pub shuffle: MenuItem,
    pub mute: MenuItem,
    pub mixer: MenuItem,
    pub level: MenuItem,
    pub practice: MenuItem,
    pub lyrics: MenuItem,
    pub sustain_mode: MenuItem,
    pub update_check: MenuItem,
    /// Effekte-Menü: Hall, Chorus, Delay, Angaben aus der Datei
    pub fx: [MenuItem; 4],
    /// Ansicht: volle Ordnerpfade im Baum
    pub full_paths: MenuItem,
}

pub(super) struct App {
    pub w: Widgets,
    pub pw: PlayerW,
    pub iw: InstW,
    pub fx: Vec<Slider>,
    pub m: Menus,
    pub hwnd: *mut c_void,
    pub s: Settings,
    pub settings_dirty: Option<Instant>,
    pub shared: Shared,
    pub ports: Arc<PortHub>,
    pub audio: Arc<AudioCtl>,
    pub keys: Rc<RefCell<KeyState>>,
    pub fonts: Arc<FontSet>,
    pub font_rx: Option<Receiver<FontMsg>>,
    pub font_gen: u64,
    pub font_progress: Option<String>,
    pub ipc_rx: Receiver<Vec<PathBuf>>,
    // MIDI-Player
    pub entries: Vec<Entry>,
    /// Sichtbare Titel der Wiedergabeliste (nach der Suche) in Baumreihenfolge → Index in `entries`
    pub view: Vec<usize>,
    /// Die Wiedergabeliste als Baum (Ordner und ZIP-Archive als Knoten)
    pub ptree: crate::playtree::TreeView,
    /// Hinzugefügte Ordner und ZIP-Archive: jeder ein eigener Knoten oben im Baum
    pub roots: Vec<PathBuf>,
    pub filter: String,
    pub search_changed: Option<Instant>,
    /// Player wartet auf Klänge: seit wann, und ob das schon angesagt ist
    pub wait_since: Option<(Instant, bool)>,
    /// Zuletzt gespielte Dateien (für „Vorherige“ bei zufälliger Reihenfolge)
    pub history: Vec<usize>,
    pub rng: u64,
    pub current: Option<usize>,
    pub song: Option<Song>,
    /// Lautheit der Titel für den Lautstärkeausgleich
    pub loud: crate::loudness::Leveler,
    /// Laufende Übung (Übungsmodus)
    practice: Option<practice::Run>,
    knob: knobs::State,
    update: Option<crate::update::Check>,
    pub timeline: Option<Arc<Timeline>>,
    pub dirty: bool,
    pub undo: Vec<(Song, String)>,
    /// Länge des Rückgängig-Stapels beim zuletzt gespeicherten Stand (None: nicht mehr erreichbar)
    pub clean_depth: Option<usize>,
    /// Automatische Sicherung der ungespeicherten Änderungen
    pub backup: crate::backup::Keeper,
    pub dropped_lists: Vec<PathBuf>,
    /// Liest Dauer, Art und Titel der Dateien im Hintergrund
    pub scanner: scan::Scanner,
    /// Dauer, Art und Titel aus früheren Läufen
    pub titles: Arc<Mutex<scan::Cache>>,
    /// Nummer des Eintrags zum Schlüssel seines Pfads (`scan::key`); fehlt nach Änderungen der
    /// Liste und entsteht bei Bedarf neu
    pub index: Option<HashMap<u64, usize>>,
    /// Laufende Suchen in Ordnern; `true`: die erste gefundene Datei danach spielen
    pub searches: VecDeque<(scan::Search, bool)>,
    /// Wann wieder angesagt wird, wie weit die Suche ist
    pub search_next: Instant,
    /// Ansage zur Suche, die noch auf einen ruhigen Moment wartet
    pub later: a11y::Later,
    pub shown: (i64, i64),
    pub pos_max: i32,
    pub play_label: Option<bool>,
    pub title: String,
    pub lyric_line: String,
    pub export: Option<exporter::ExportRun>,
    pub export_report: Option<String>,
    /// Kopierte Takte (Track-Editor, Strg+C/Strg+V)
    pub clip: Option<crate::arrange::Clip>,
    // Track-Editor (eigenes Fenster, solange offen)
    pub ed: Option<editor::EditorW>,
    /// Zuletzt gesetzte Texte im Track-Editor: Fenstertitel, Überschrift, Abspielknopf, Statusleiste
    pub editor_shown: [String; 5],
    // Instrument
    pub midi_in: Option<InputConn>,
    pub in_rx: Receiver<InMsg>,
    pub in_tx: Sender<InMsg>,
    pub in_channel: Arc<AtomicU8>,
    pub in_keep: Arc<AtomicBool>,
    pub in_bank: [(u8, u8); 16],
    pub inst_cc: Vec<[u8; 128]>,
    pub inst_tune: Vec<(i32, i32)>,
    pub banks: Vec<u16>,
    pub presets: Vec<(u8, String)>,
    pub mouse_note: Option<u8>,
    pub piano: Rc<RefCell<instrument::PianoView>>,
    // Statusleiste
    pub status_fields: [String; 3],
    pub message: Option<(String, Instant)>,
    pub timer: Option<Timer<Frame>>,
}

pub(super) fn with<R>(rc: &AppRc, f: impl FnOnce(&mut App) -> R) -> Option<R> {
    // Ereignisse, die während einer eigenen Änderung synchron eintreffen, werden übergangen.
    rc.try_borrow_mut().ok().map(|mut a| f(&mut a))
}

/// `&` ist in Beschriftungen das Zeichen für Zugriffstasten.
pub(super) fn esc(s: &str) -> String {
    s.replace('&', "&&")
}

/// Ganze Zahl mit Tausenderpunkten (12.345)
pub(super) fn group_digits(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(if en() { ',' } else { '.' });
        }
        out.push(c);
    }
    out
}

pub(super) fn fmt_time(s: f64) -> String {
    let s = s.max(0.0) as u64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

pub(super) fn speak_time(s: f64) -> String {
    let s = s.max(0.0) as u64;
    match (s / 60, s % 60) {
        (0, 1) => t("1 Sekunde").into(),
        (0, n) => tf!("{} Sekunden", n),
        (1, 0) => t("1 Minute").into(),
        (m, 0) => tf!("{} Minuten", m),
        (1, n) => tf!("1 Minute {}", n),
        (m, n) => tf!("{} Minuten {}", m, n),
    }
}

/// „90“, „1:30“ oder „1:02:03“ → Sekunden
pub(super) fn parse_time(s: &str) -> Option<f64> {
    let s = s.trim().replace(',', ".");
    if s.is_empty() {
        return None;
    }
    let mut total = 0.0;
    for part in s.split(':') {
        let v: f64 = part.trim().parse().ok()?;
        if v < 0.0 {
            return None;
        }
        total = total * 60.0 + v;
    }
    Some(total)
}

/// Menüeintrag; Beschriftung und Hilfetext kommen als `tl!`-Texte und werden hier übersetzt
fn item(menu: &Menu, id: i32, label: &'static str, help: &'static str) {
    let _ = menu.append(id, t(label), t(help), ItemKind::Normal);
}

fn checkable(menu: &Menu, id: i32, label: &'static str, help: &'static str, kind: ItemKind) -> MenuItem {
    menu.append(id, t(label), t(help), kind).expect("Menüeintrag konnte nicht angelegt werden")
}

fn build_menus(frame: &Frame) -> Menus {
    let file = Menu::builder().build();
    item(&file, ID_OPEN, tl!("MIDI-Datei ö&ffnen …\tCtrl+O"), tl!("Öffnet Dateien und spielt die erste ab"));
    item(&file, ID_ADD_FILES, tl!("Zur Wiedergabeliste &hinzufügen …\tCtrl+Shift+O"), "");
    item(&file, ID_ADD_FOLDER, tl!("&Ordner hinzufügen …"), tl!("Alle MIDI-Dateien eines Ordners samt Unterordnern"));
    file.append_separator();
    item(&file, ID_PLAYLIST_PLAY, tl!("Ausgewählte Datei &abspielen"), tl!("Auch mit der Eingabetaste in der Wiedergabeliste"));
    item(
        &file,
        ID_PLAYLIST_REMOVE,
        tl!("Aus der Wiedergabeliste en&tfernen"),
        tl!("Auch mit Entf in der Liste; die Datei selbst bleibt erhalten"),
    );
    item(&file, ID_PLAYLIST_REVEAL, tl!("Im Ex&plorer zeigen"), tl!("Öffnet den Ordner der ausgewählten Datei"));
    item(&file, ID_PLAYLIST_CLEAR, tl!("Wiedergabeliste lee&ren …"), "");
    file.append_separator();
    item(&file, ID_PLAYLIST_IMPORT, tl!("Wiedergabeliste &importieren …"), tl!("Liest eine gespeicherte Liste (M3U); Dateien, die es hier nicht gibt, bleiben ausgeblendet"));
    item(&file, ID_PLAYLIST_EXPORT, tl!("&Wiedergabeliste exportieren …"), tl!("Speichert die Liste als Datei (M3U), die sich jederzeit wieder importieren lässt"));
    item(&file, ID_PLAYLIST_REFRESH, tl!("Wiedergabeliste akt&ualisieren\tF5"), tl!("Sucht ausgeblendete Dateien, die gefehlt haben, zum Beispiel nach dem Anstecken eines USB-Sticks"));
    file.append_separator();
    item(
        &file,
        ID_EXPORT_WAV,
        tl!("Audio e&xportieren (WAV, FLAC, MP3) …\tCtrl+Shift+W"),
        tl!("Rendert eine oder viele MIDI-Dateien mit den SoundFonts in Audiodateien"),
    );
    file.append_separator();
    item(&file, ID_SOUNDFONTS, tl!("&SoundFonts verwalten …\tCtrl+Shift+K"), "");
    item(&file, ID_SETTINGS, tl!("&Einstellungen …\tCtrl+Shift+E"), tl!("Audiogerät, Effekte und Stimmenzahl"));
    item(&file, ID_RESCAN, tl!("MIDI-Geräte neu ein&lesen\tCtrl+Shift+R"), tl!("Liest die Ein- und Ausgänge neu ein"));
    file.append_separator();
    item(&file, ID_EXIT, tl!("&Beenden"), "");

    let play = Menu::builder().build();
    item(&play, ID_PLAY_PAUSE, tl!("&Abspielen/Pause\tCtrl+P"), "");
    item(&play, ID_STOP, tl!("S&topp\tCtrl+S"), "");
    item(&play, ID_NEXT, tl!("&Nächste Datei\tCtrl+F"), "");
    item(&play, ID_PREV, tl!("&Vorherige Datei\tCtrl+B"), tl!("Nach den ersten 3 Sekunden: zurück zum Anfang"));
    play.append_separator();
    item(&play, ID_FORWARD, tl!("Vor&spulen (10 Sekunden)\tCtrl+Shift+F"), "");
    item(&play, ID_BACKWARD, tl!("&Zurückspulen (10 Sekunden)\tCtrl+Shift+B"), "");
    item(&play, ID_GOTO, tl!("Gehe zu &Position …\tCtrl+G"), "");
    item(&play, ID_SAY_STATUS, tl!("Was läuft &gerade?\tCtrl+Shift+I"), "");
    let ab = Menu::builder().build();
    item(&ab, ID_LOOP_A, tl!("Punkt &A auf die aktuelle Stelle setzen\tCtrl+Shift+1"), "");
    item(
        &ab,
        ID_LOOP_B,
        tl!("Punkt &B auf die aktuelle Stelle setzen\tCtrl+Shift+2"),
        tl!("Die Wiedergabe springt danach immer wieder von B zurück zu A"),
    );
    item(&ab, ID_LOOP_CLEAR, tl!("Schleife auf&heben\tCtrl+Shift+3"), "");
    let _ = play.append_submenu(ab, t("A-&B-Schleife"), "");
    play.append_separator();
    let rep = Menu::builder().build();
    let repeat = [
        checkable(&rep, ID_REPEAT_OFF, tl!("&Aus"), "", ItemKind::Radio),
        checkable(&rep, ID_REPEAT_ALL, tl!("Ganze &Liste"), "", ItemKind::Radio),
        checkable(&rep, ID_REPEAT_ONE, tl!("Aktuelle &Datei"), "", ItemKind::Radio),
    ];
    let _ = play.append_submenu(rep, t("&Wiederholen"), "");
    item(&play, ID_REPEAT_CYCLE, tl!("Wiederholung &umschalten\tCtrl+T"), tl!("Aus, ganze Liste, aktuelle Datei"));
    let shuffle = checkable(&play, ID_SHUFFLE, tl!("Zu&fällige Reihenfolge\tCtrl+H"), "", ItemKind::Check);
    let lyrics = checkable(
        &play,
        ID_LYRICS,
        tl!("Liedte&xt ansagen"),
        tl!("Sagt Karaoke-Text während der Wiedergabe an"),
        ItemKind::Check,
    );
    play.append_separator();
    item(&play, ID_VOL_UP, tl!("&Lauter\tF9"), "");
    item(&play, ID_VOL_DOWN, tl!("L&eiser\tF8"), "");
    let mute = checkable(&play, ID_MUTE, tl!("Stu&mm\tF7"), "", ItemKind::Check);
    let mixer = checkable(
        &play,
        ID_MIXER,
        tl!("&Kanalmixer an\tCtrl+K"),
        tl!("Schaltet die Einstellungen des Kanalmixers ein oder aus; die Datei bleibt unverändert"),
        ItemKind::Check,
    );
    item(&play, ID_MIXER_CHANNELS, tl!("Kanäle e&instellen …\tCtrl+M"), tl!("Kanäle stumm, solo oder leiser, ohne die Datei zu ändern"));
    let level = checkable(
        &play,
        ID_LEVEL,
        tl!("Titel gleich laut spielen (Lautstä&rkeausgleich)"),
        tl!("Misst jeden Titel im Hintergrund und gleicht seine Lautstärke an; nur mit dem internen Synthesizer"),
        ItemKind::Check,
    );
    let practice = checkable(
        &play,
        ID_PRACTICE,
        tl!("&Übungsmodus …\tCtrl+U"),
        tl!("Eine Spur selbst spielen: das Lied wartet auf die richtigen Töne; noch einmal beendet die Übung"),
        ItemKind::Check,
    );
    item(&play, ID_PRACTICE_NOTES, tl!("Fehlen&de Töne ansagen\tCtrl+Shift+U"), tl!("Im Übungsmodus: worauf das Lied wartet"));
    item(&play, ID_PANIC, tl!("Alle N&oten aus\tF12"), tl!("Beendet hängende Töne im Player und im Instrument"));

    let effects = Menu::builder().build();
    let fx = [
        checkable(&effects, ID_FX_REVERB, tl!("&Hall\tCtrl+Shift+H"), tl!("Schaltet den Hall ein oder aus"), ItemKind::Check),
        checkable(&effects, ID_FX_CHORUS, tl!("&Chorus\tCtrl+Shift+C"), tl!("Schaltet den Chorus ein oder aus"), ItemKind::Check),
        checkable(&effects, ID_FX_DELAY, tl!("&Delay\tCtrl+Shift+D"), tl!("Schaltet das Delay ein oder aus"), ItemKind::Check),
        checkable(
            &effects,
            ID_FX_FROM_FILE,
            tl!("Hall und Chorus aus der &MIDI-Datei"),
            tl!("Übernimmt die GS- und XG-Angaben des Lieds"),
            ItemKind::Check,
        ),
    ];
    effects.append_separator();
    item(&effects, ID_FX_SETTINGS, tl!("Effekt-&Einstellungen …"), tl!("Regler für Hall, Chorus und Delay"));

    let inst = Menu::builder().build();
    item(&inst, ID_INST_SAY, tl!("Kanal und Instrument &ansagen\tCtrl+Shift+A"), "");
    item(&inst, ID_INST_RESET, tl!("Regler des Kanals &zurücksetzen"), "");
    let sustain_mode =
        checkable(&inst, ID_INST_SUSTAIN_MODE, tl!("&Leertaste schaltet Sustain um (statt halten)"), "", ItemKind::Check);
    item(&inst, ID_KNOBS, tl!("MIDI-&Regler zuweisen …\tCtrl+Shift+M"), tl!("Drehknöpfe und Fader des Keyboards steuern Lautstärke, Hall und mehr"));
    item(&inst, ID_KNOB_LEARN, tl!("&Drehknopf für diesen Regler lernen\tCtrl+Shift+L"), tl!("Für den Regler, auf dem gerade der Fokus liegt"));
    inst.append_separator();
    item(&inst, ID_REC_TOGGLE, tl!("Auf&nahme starten/beenden\tCtrl+R"), tl!("Nimmt das Gespielte als neue Spur in die geladene Datei auf"));

    let view = Menu::builder().build();
    item(&view, ID_TAB_PLAYER, tl!("&MIDI-Player\tCtrl+1"), "");
    item(&view, ID_TAB_INSTRUMENT, tl!("&Instrument (Spielbereich)\tCtrl+2"), "");
    view.append_separator();
    item(&view, ID_FOCUS_SEARCH, tl!("&Suchen\tCtrl+E"), tl!("Springt in das Suchfeld der Wiedergabeliste"));
    item(&view, ID_FOCUS_PLAYLIST, tl!("&Wiedergabeliste\tCtrl+L"), "");
    item(&view, ID_SHOW_CURRENT, tl!("Aktuelle Datei in der Liste &zeigen\tCtrl+J"), "");
    let full_paths = checkable(
        &view,
        ID_TREE_FULL_PATHS,
        tl!("&Volle Ordnerpfade im Baum anzeigen"),
        tl!("Beschriftet die Ordner der Wiedergabeliste mit dem ganzen Pfad statt nur mit ihrem Namen"),
        ItemKind::Check,
    );
    item(&view, ID_FOCUS_PROGRAMS, tl!("I&nstrumentliste\tCtrl+I"), "");
    view.append_separator();
    item(
        &view,
        ID_EDITOR,
        tl!("&Track-Editor …\tCtrl+D"),
        tl!("Spuren bearbeiten, Ereignisse ändern und speichern – im eigenen Fenster"),
    );

    let help = Menu::builder().build();
    item(&help, ID_HELP_KEYS, tl!("&Tastenkürzel\tF1"), "");
    help.append_separator();
    item(&help, ID_UPDATE, tl!("Nach neuer &Version suchen …"), tl!("Fragt GitHub nach der neuesten Version; heruntergeladen wird nichts"));
    let update_check = checkable(&help, ID_UPDATE_AUTO, tl!("Beim &Start nach neuer Version suchen"), "", ItemKind::Check);
    help.append_separator();
    item(&help, ID_ABOUT, tl!("Ü&ber MIDI Studio"), "");

    let bar = MenuBar::builder()
        .append(file, t("&Datei"))
        .append(play, t("&Wiedergabe"))
        .append(effects, t("&Effekte"))
        .append(inst, t("&Instrument"))
        .append(view, t("&Ansicht"))
        .append(help, t("&Hilfe"))
        .build();
    frame.set_menu_bar(bar);
    Menus { repeat, shuffle, mute, mixer, level, practice, lyrics, sustain_mode, update_check, fx, full_paths }
}

/// Wurde das Programm minimiert gestartet (Verknüpfung, Start-Process -WindowStyle Minimized)?
fn started_minimized() -> bool {
    use windows_sys::Win32::System::Threading::{GetStartupInfoW, STARTF_USESHOWWINDOW, STARTUPINFOW};
    let mut si: STARTUPINFOW = unsafe { std::mem::zeroed() };
    si.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
    unsafe { GetStartupInfoW(&mut si) };
    // SW_SHOWMINIMIZED 2, SW_MINIMIZE 6, SW_SHOWMINNOACTIVE 7, SW_FORCEMINIMIZE 11
    si.dwFlags & STARTF_USESHOWWINDOW != 0 && matches!(si.wShowWindow, 2 | 6 | 7 | 11)
}

pub fn run(args: Vec<PathBuf>) {
    let _ = wxdragon::main(move |app| {
        let _ = app.set_app_name(APP_NAME);
        let _ = wxdragon::set_appearance(Appearance::System);
        build(args);
    });
}

fn build(args: Vec<PathBuf>) {
    let s = Settings::load();
    // Sprache festlegen, bevor irgendein Text der Oberfläche entsteht
    crate::i18n::apply_setting(&s.language);

    let fonts = Arc::new(FontSet::default());
    let shared: Shared = Arc::new(Mutex::new(Engine::new(fonts.clone())));
    {
        let mut e = lock(&shared);
        e.set_synth_options(&s.synth);
        e.volume = s.volume;
        e.set_metronome_play(s.play_metronome);
    }
    let ports = Arc::new(PortHub::default());
    let audio_ctl = audio::spawn(shared.clone(), s.audio_device.clone(), s.synth.extra_buffer_ms);
    engine::spawn_port_sequencer(shared.clone(), ports.clone());

    let frame = Frame::builder().with_title(APP_NAME).with_size(Size::new(1120, 800)).build();
    snap::ENABLED.store(s.snap_windows, std::sync::atomic::Ordering::Relaxed);
    snap::attach(frame.get_handle() as isize);
    frame.set_size(frame.from_dip(Size::new(1120, 800)));
    frame.set_min_size(frame.from_dip(Size::new(760, 540)));
    if let Some(bmp) = Bitmap::from_rgba(include_bytes!("../../assets/icon_128.rgba"), 128, 128) {
        frame.set_icon(&bmp);
    }
    let menus = build_menus(&frame);

    let notebook = Notebook::builder(&frame).build();
    let (pw, ppanel) = player::build(&notebook, &s);
    let (iw, fx, ipanel) = instrument::build(&notebook, &s);
    notebook.add_page(&ppanel, t("MIDI-Player"), s.tab == 0, None);
    notebook.add_page(&ipanel, t("Instrument"), s.tab == 1, None);
    crate::a11y::count_tabs_only(&notebook);

    let status = StatusBar::builder(&frame).with_fields_count(3).with_status_widths(vec![-5, -3, -4]).build();

    let keys = Rc::new(RefCell::new(KeyState::new(shared.clone(), ports.clone())));
    {
        let mut k = keys.borrow_mut();
        k.play_hwnd = iw.play.get_handle() as _;
        k.post = Some(Box::new(move |id| frame.post_menu_command(id)));
        k.channel = s.channel;
        k.octave = s.octave;
        k.velocity = s.velocity;
        k.sustain_toggle = s.sustain_toggle;
    }
    keyboard::install(keys.clone());

    let (ipc_tx, ipc_rx) = channel();
    ipc::serve(ipc_tx);
    let (in_tx, in_rx) = channel();
    // Art und Fehlertexte stehen in der Sprache der Oberfläche darin
    let titles = Arc::new(Mutex::new(scan::Cache::load(if en() { "en" } else { "de" }, true)));

    let channel_now = s.channel;
    let keep = s.keep_input_channel;
    let app = App {
        w: Widgets { frame, notebook, status },
        pw,
        iw,
        fx,
        m: menus,
        hwnd: frame.get_handle(),
        s,
        settings_dirty: None,
        shared,
        ports,
        audio: audio_ctl,
        keys,
        fonts,
        font_rx: None,
        font_gen: 0,
        font_progress: None,
        ipc_rx,
        entries: Vec::new(),
        view: Vec::new(),
        ptree: crate::playtree::TreeView::new(pw.tree),
        roots: Vec::new(),
        filter: String::new(),
        search_changed: None,
        wait_since: None,
        history: Vec::new(),
        // Startwert für die Zufallsfolge; darf nie 0 sein
        rng: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x9E37_79B9_7F4A_7C15)
            | 1,
        current: None,
        song: None,
        loud: crate::loudness::Leveler::new(),
        practice: None,
        knob: Default::default(),
        update: None,
        timeline: None,
        dirty: false,
        undo: Vec::new(),
        clean_depth: Some(0),
        backup: crate::backup::Keeper::new(restore::dir()),
        dropped_lists: Vec::new(),
        scanner: scan::spawn(titles.clone(), player::read_info),
        titles,
        index: None,
        searches: VecDeque::new(),
        search_next: Instant::now(),
        later: Default::default(),
        shown: (-1, -1),
        pos_max: 1,
        play_label: None,
        title: String::new(),
        lyric_line: String::new(),
        export: None,
        export_report: None,
        clip: None,
        ed: None,
        editor_shown: Default::default(),
        midi_in: None,
        in_rx,
        in_tx,
        in_channel: Arc::new(AtomicU8::new(channel_now)),
        in_keep: Arc::new(AtomicBool::new(keep)),
        in_bank: [(0, 0); 16],
        inst_cc: (0..16).map(|_| instrument::default_ccs()).collect(),
        inst_tune: vec![(0, 0); 16],
        banks: Vec::new(),
        presets: Vec::new(),
        mouse_note: None,
        piano: Rc::new(RefCell::new(instrument::PianoView::default())),
        status_fields: Default::default(),
        message: None,
        timer: None,
    };
    let rc: AppRc = Rc::new(RefCell::new(app));

    {
        let h = rc.clone();
        frame.on_menu(move |e: Event| {
            e.skip(false);
            dispatch(&h, frame, e.get_id());
        });
    }
    player::bind(&rc, frame);
    instrument::bind(&rc, frame);
    {
        // Medientasten der Tastatur (solange das Fenster aktiv ist); alles andere weiterreichen,
        // sonst kämen die Tastenkürzel der Menüs nicht mehr an
        let h = rc.clone();
        frame.on_char_hook(move |e| {
            // Escape bricht die Suche in einem Ordner ab
            let escape = matches!(&e, WindowEventData::Keyboard(k) if k.get_key_code() == Some(WXK_ESCAPE));
            if escape && with(&h, |a| a.stop_search()) == Some(true) {
                e.skip(false);
                return;
            }
            let id = match &e {
                WindowEventData::Keyboard(k) => media_key(k.get_raw_key_code()),
                _ => None,
            };
            e.skip(id.is_none());
            if let Some(id) = id {
                dispatch(&h, frame, id);
            }
        });
    }
    {
        let h = rc.clone();
        notebook.on_page_changed(move |e| {
            with(&h, |a| {
                a.s.tab = e.get_selection().unwrap_or(0).max(0) as u32;
                a.mark_settings();
            });
        });
    }
    {
        let h = rc.clone();
        frame.on_close(move |e| {
            if let Ok(mut a) = h.try_borrow_mut() {
                // Eine laufende Aufnahme nicht verlieren
                a.finish_recording();
                if !a.confirm_discard() || !a.confirm_stop_export() {
                    // Abbrechen: Fenster bleibt offen
                    match &e {
                        WindowEventData::General(ev) if ev.can_veto() => ev.veto(),
                        WindowEventData::Session(ev) if ev.can_veto() => ev.veto(),
                        _ => {}
                    }
                    return;
                }
                if let Some(t) = a.timer.take() {
                    t.stop();
                }
                a.end_practice(false);
                a.backup.finish();
                a.keys.borrow_mut().release_all();
                a.midi_in = None;
                let ports = a.ports.clone();
                {
                    let mut e = lock(&a.shared);
                    e.panic(&ports);
                    // Externen Synthesizer nicht gedämpft oder stumm zurücklassen
                    e.restore_port_volume(&ports);
                }
                a.ports.close_except(&[]);
                let vol = lock(&a.shared).volume;
                a.s.volume = vol;
                a.s.save();
                scan::lock(&a.titles).save();
            }
            keyboard::uninstall();
            ipc::cleanup();
            e.skip(true);
        });
    }
    add_drop_target(&frame, &rc);
    add_drop_target(&notebook, &rc);
    add_drop_target(&ppanel, &rc);
    add_drop_target(&ipanel, &rc);

    // --- Anfangszustand ---
    with(&rc, |a| {
        a.sync_menus();
        a.init_outputs();
        a.start_font_load();
        a.player_init(&args);
        a.inst_init();
        a.update_status_bar();
    });

    let timer = Timer::new(&frame);
    {
        let h = rc.clone();
        timer.on_tick(move |_| {
            with(&h, |a| a.tick());
        });
    }
    timer.start(40, false);
    with(&rc, |a| a.timer = Some(timer));

    frame.centre();
    if started_minimized() {
        // Verknüpfung „Ausführen: Minimiert“: nicht in den Vordergrund drängen
        frame.iconize(true);
    }
    frame.show(true);
    with(&rc, |a| {
        if a.s.tab == 1 {
            a.iw.play.set_focus();
        } else {
            a.focus_playlist();
        }
    });

    // Beim ersten Start: SoundFont-Liste von VirtualMIDISynth anbieten
    let first = rc.try_borrow().map(|a| !a.s.first_run_done && a.s.soundfonts.is_empty()).unwrap_or(false);
    if first {
        // Erst nach dem Anzeigen des Fensters fragen
        frame.post_menu_command(ID_FIRST_RUN);
    }
    frame.post_menu_command(ID_BACKUP_CHECK);
    with(&rc, |a| {
        if a.s.update_check {
            a.update_start(false);
        }
    });
}

/// Medientasten (virtuelle Tastencodes) → Befehl
pub(super) fn media_key(raw: Option<u32>) -> Option<i32> {
    match raw {
        Some(0xB3) => Some(ID_PLAY_PAUSE),
        Some(0xB2) => Some(ID_STOP),
        Some(0xB0) => Some(ID_NEXT),
        Some(0xB1) => Some(ID_PREV),
        _ => None,
    }
}

/// Dateien und Ordner per Ziehen und Ablegen annehmen
pub(super) fn add_drop_target<W: WxWidget>(window: &W, rc: &AppRc) {
    let h = rc.clone();
    let _ = FileDropTarget::builder(window)
        .with_on_drop_files(move |files: Vec<String>, _x: i32, _y: i32| {
            let paths: Vec<PathBuf> = files.into_iter().map(PathBuf::from).collect();
            with(&h, |a| a.dropped(paths, false)).is_some()
        })
        .build();
}

/// Befehle aus Menü, Schaltflächen und Tastenkürzeln. Dialoge laufen ohne gehaltene
/// Sperre, damit Zeitgeber und Neuzeichnen währenddessen weiterlaufen.
pub(super) fn dispatch(rc: &AppRc, frame: Frame, id: i32) {
    match id {
        ID_OPEN => player::open_files(rc, frame, true),
        ID_ADD_FILES => player::open_files(rc, frame, false),
        ID_ADD_FOLDER => player::add_folder(rc, frame),
        ID_SAVE_AS => player::save_as(rc, frame),
        ID_EXPORT_WAV => exporter::export_dialog(rc, frame),
        ID_EXPORT_REPORT => exporter::show_report(rc, frame),
        ID_GOTO => player::goto_position(rc, frame),
        ID_MIXER_CHANNELS => mixer::mixer_dialog(rc, frame),
        ID_PRACTICE => practice::practice_dialog(rc, frame),
        ID_KNOBS => knobs::knobs_dialog(rc, frame),
        ID_PLAYLIST_CLEAR => player::clear_playlist(rc, frame),
        ID_PLAYLIST_IMPORT => player::import_dialog(rc, frame),
        ID_PLAYLIST_EXPORT => player::export_playlist(rc, frame),
        ID_PLAYLIST_DROPPED => {
            let lists = with(rc, |a| std::mem::take(&mut a.dropped_lists)).unwrap_or_default();
            for f in lists {
                player::import_playlist(rc, frame, &f, true);
            }
        }
        ID_EDITOR => {
            let main = rc.try_borrow().map(|a| a.w.frame).unwrap_or(frame);
            editor::open(rc, main);
        }
        // Schließt nur den Track-Editor, egal aus welchem Fenster der Befehl kommt
        ID_EDITOR_CLOSE => {
            if let Some(e) = rc.try_borrow().ok().and_then(|a| a.editor()) {
                e.frame.close(false);
            }
        }
        ID_EDITOR_HELP => editor::editor_help(frame),
        ID_BACKUP_RESTORE => restore::restore_dialog(rc, false),
        ID_BACKUP_CHECK => restore::restore_dialog(rc, true),
        ID_UPDATE_RESULT => updates::show_result(rc, frame),
        ID_TRACK_EDIT => dialogs::track_dialog(rc, frame),
        ID_TRACK_EVENTS => dialogs::events_dialog(rc, frame),
        ID_TRACK_DELETE => player::delete_track(rc, frame),
        ID_TEMPO_SCALE => player::scale_tempo(rc, frame),
        ID_QUANTIZE => dialogs::quantize_dialog(rc, frame),
        ID_NOTE_ENTRY => notes::note_entry_dialog(rc, frame),
        ID_NOTE_LIST => notelist::note_list_dialog(rc, frame),
        ID_CURVES => curves::curves_dialog(rc, frame),
        ID_BARS_COPY => bars::copy_bars(rc, frame, false),
        ID_BARS_CUT => bars::copy_bars(rc, frame, true),
        ID_BARS_PASTE => bars::paste_bars(rc, frame),
        ID_BARS_DELETE => bars::delete_bars(rc, frame),
        ID_BARS_INSERT => bars::insert_bars(rc, frame),
        ID_LOOP_BARS => bars::loop_bars(rc, frame),
        ID_SOUNDFONTS => dialogs::soundfont_dialog(rc, frame),
        ID_SETTINGS => dialogs::settings_dialog(rc, frame, 0),
        ID_FX_SETTINGS => dialogs::settings_dialog(rc, frame, 2),
        ID_HELP_KEYS => dialogs::text_dialog(frame, t("Tastenkürzel"), if en() { HELP_TEXT_EN } else { HELP_TEXT }),
        ID_FIRST_RUN => dialogs::first_run(rc, frame),
        ID_ABOUT => message_box(frame, &about_text(), &tf!("Über {}", APP_NAME)),
        ID_EXIT => frame.close(false),
        _ => {
            with(rc, |a| a.command(id));
        }
    }
}

pub(super) fn message_box(frame: Frame, text: &str, caption: &str) {
    let dlg = MessageDialog::builder(&frame, text, caption)
        .with_style(MessageDialogStyle::OK | MessageDialogStyle::IconInformation)
        .build();
    dlg.show_modal();
}

/// Rückfrage mit zwei beschrifteten Knöpfen und Abbrechen: `Some(true)` = der erste,
/// `Some(false)` = der zweite, `None` = abgebrochen
pub(super) fn ask_choice(parent: &dyn WxWidget, text: &str, caption: &str, first: &str, second: &str) -> Option<bool> {
    let dlg = MessageDialog::builder(parent, text, caption)
        .with_style(MessageDialogStyle::YesNo | MessageDialogStyle::Cancel | MessageDialogStyle::IconQuestion)
        .build();
    dlg.set_yes_no_labels(first, second);
    dlg.set_ok_cancel_labels("OK", t("Abbrechen"));
    match dlg.show_modal() {
        ID_YES => Some(true),
        ID_NO => Some(false),
        _ => None,
    }
}

pub(super) fn ask_yes_no(frame: Frame, text: &str, caption: &str) -> bool {
    let dlg = MessageDialog::builder(&frame, text, caption)
        .with_style(MessageDialogStyle::YesNo | MessageDialogStyle::NoDefault | MessageDialogStyle::IconQuestion)
        .build();
    // Sonst stünden dort die Knöpfe in der Sprache von Windows
    dlg.set_yes_no_labels(t("&Ja"), t("&Nein"));
    dlg.show_modal() == ID_YES
}

/// Tasten einer Liste: `f` bekommt Taste, Strg und Umschalt und gibt `true` zurück, wenn sie
/// verarbeitet ist. Das eigene Tastenereignis der Liste taugt dafür nicht: wxWidgets meldet
/// Entf und Einfg dort als Ziffernblock-Tasten und die Leertaste als Doppelklick.
pub(super) fn on_list_key(list: &impl WxEvtHandler, f: impl Fn(i32, bool, bool) -> bool + 'static) {
    list.bind_internal(EventType::KEY_DOWN, move |e| {
        let key = match e.get_key_code().unwrap_or(0) {
            WXK_NUMPAD_DELETE => WXK_DELETE,
            WXK_NUMPAD_INSERT => WXK_INSERT,
            k => k,
        };
        // wxDragon reicht jedes Ereignis weiter, das nicht ausdrücklich verbraucht wird
        e.skip(e.alt_down() || !f(key, e.control_down(), e.shift_down()));
    });
}

fn about_text() -> String {
    tf!(
        "{} {}\n\nMIDI-Player, Spureditor und Instrument mit eigenem SoundFont-Synthesizer (SF2, SF3, SFZ), \
         kompatibel mit SoundFont-Listen von VirtualMIDISynth (.vmssf).\n\nOberfläche: wxWidgets über wxDragon (native Windows-Steuerelemente)\n\
         Einstellungen: {}{}\n\nTastenkürzel: F1",
        APP_NAME,
        env!("CARGO_PKG_VERSION"),
        crate::settings::data_dir().display(),
        if crate::settings::is_portable() { t(" (portabel)") } else { "" }
    )
}

impl App {
    /// Ansage über das gerade aktive Fenster (Hauptfenster oder Track-Editor); Bildschirmleser
    /// lesen Benachrichtigungen aus einem Fenster im Hintergrund nicht immer vor.
    pub(super) fn announce(&self, text: &str) {
        use windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
        let fg = unsafe { GetForegroundWindow() };
        let hwnd = match self.editor() {
            Some(ed) if ed.frame.get_handle() == fg => fg,
            _ => self.hwnd,
        };
        a11y::announce(hwnd, text);
    }

    /// Meldung in der Statusleiste, auf Wunsch auch angesagt
    pub(super) fn message(&mut self, text: &str, speak: bool) {
        self.message = Some((text.to_string(), Instant::now()));
        self.update_status_bar();
        if speak {
            self.announce(text);
        }
    }

    pub(super) fn mark_settings(&mut self) {
        if self.settings_dirty.is_none() {
            self.settings_dirty = Some(Instant::now());
        }
    }

    /// Wert eines Schiebereglers für Bildschirmleser setzen und ggf. melden
    pub(super) fn slider_value(&self, s: &Slider, text: &str, notify: bool) {
        s.set_accessibility_value(text);
        if notify && s.has_focus() {
            Accessible::notify_event(EVENT_OBJECT_VALUECHANGE, s, AccObjectType::Client, 0);
        }
    }

    pub(super) fn sync_menus(&self) {
        let rep = match self.s.repeat {
            RepeatMode::Off => 0,
            RepeatMode::All => 1,
            RepeatMode::One => 2,
        };
        self.m.repeat[rep].check(true);
        self.m.shuffle.check(self.s.shuffle);
        self.m.mute.check(lock(&self.shared).muted);
        self.m.level.check(self.s.level);
        self.m.lyrics.check(self.s.announce_lyrics);
        self.m.sustain_mode.check(self.s.sustain_toggle);
        self.m.update_check.check(self.s.update_check);
        self.m.full_paths.check(self.s.tree_full_paths);
        let o = &self.s.synth;
        for (item, on) in self.m.fx.iter().zip([o.reverb_on, o.chorus_on, o.delay_on, o.reverb_from_file]) {
            item.check(on);
        }
    }

    /// Ins Fenster gezogene, per Befehlszeile oder von einer zweiten Instanz übergebene Dateien
    /// `play_now`: die erste MIDI-Datei sofort spielen (Doppelklick im Explorer); sonst nur, wenn nichts geladen ist
    pub(super) fn dropped(&mut self, paths: Vec<PathBuf>, play_now: bool) {
        let (fonts, other): (Vec<PathBuf>, Vec<PathBuf>) =
            paths.into_iter().partition(|p| crate::synth::fontset::is_soundfont_file(p) || has_ext(p, "vmssf"));
        if !fonts.is_empty() {
            self.add_soundfonts_dropped(fonts);
        }
        let (lists, other): (Vec<PathBuf>, Vec<PathBuf>) = other.into_iter().partition(|p| crate::playlist::is_playlist(p));
        if !lists.is_empty() {
            // Fragt nach; das geht erst, wenn dieser Aufruf beendet ist
            self.dropped_lists.extend(lists);
            self.w.frame.post_menu_command(ID_PLAYLIST_DROPPED);
        }
        if !other.is_empty() {
            let play = play_now || self.current.is_none();
            self.add_paths(&other, play);
        }
    }

    /// SoundFonts oder .vmssf-Listen ins Fenster gezogen: hinten anhängen (höchster Vorrang)
    fn add_soundfonts_dropped(&mut self, paths: Vec<PathBuf>) {
        use crate::synth::fontset::{SoundFontEntry, MAX_FONTS};
        let mut changed = false;
        for p in paths {
            if has_ext(&p, "vmssf") {
                let list = match crate::vmssf::read(&p) {
                    Ok(list) => list,
                    Err(e) => {
                        self.message(&format!("{}: {e}", p.display()), true);
                        continue;
                    }
                };
                let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let replace = if self.s.soundfonts.is_empty() {
                    true
                } else {
                    let text = tf!("„{}“ enthält {} SoundFonts.\n\nDie bisherige SoundFont-Liste ersetzen oder unten anhängen?", name, list.len());
                    match ask_choice(&self.w.frame, &text, t("SoundFont-Liste übernehmen"), t("&Ersetzen"), t("&Anhängen")) {
                        Some(replace) => replace,
                        None => continue,
                    }
                };
                if replace {
                    self.s.soundfonts.clear();
                }
                for e in list {
                    if self.s.soundfonts.len() >= MAX_FONTS {
                        break;
                    }
                    self.s.soundfonts.push(e);
                }
                changed = true;
                continue;
            }
            if self.s.soundfonts.len() >= MAX_FONTS {
                self.message(t("Es sind bereits 50 SoundFonts in der Liste."), true);
                break;
            }
            self.s.soundfonts.push(SoundFontEntry::new(p));
            changed = true;
        }
        if changed {
            self.s.first_run_done = true;
            self.mark_settings();
            self.start_font_load();
            self.message(&tf!("SoundFont-Liste geändert, jetzt {} SoundFonts. Sie werden geladen …", self.s.soundfonts.len()), true);
        }
    }

    /// MIDI-Ausgänge öffnen, die in den Einstellungen stehen
    fn init_outputs(&mut self) {
        for inst in [false, true] {
            let out = if inst { self.s.inst_output.clone() } else { self.s.player_output.clone() };
            let out = match &out {
                Output::Internal => out,
                Output::Port(n) => match self.ports.open(n) {
                    Ok(()) => out,
                    Err(e) => {
                        self.message(&e, false);
                        Output::Internal
                    }
                },
            };
            let ports = self.ports.clone();
            if inst {
                lock(&self.shared).set_inst_out(out.clone());
                self.s.inst_output = out;
            } else {
                lock(&self.shared).set_player_out(out.clone(), &ports);
                self.s.player_output = out;
            }
        }
    }

    /// Schließt nicht mehr benutzte MIDI-Ausgänge
    pub(super) fn close_unused_ports(&self) {
        let mut keep: Vec<&str> = Vec::new();
        if let Output::Port(n) = &self.s.player_output {
            keep.push(n);
        }
        if let Output::Port(n) = &self.s.inst_output {
            keep.push(n);
        }
        self.ports.close_except(&keep);
    }

    // ---------- SoundFonts ----------

    pub(super) fn start_font_load(&mut self) {
        self.font_gen += 1;
        let gen = self.font_gen;
        let entries = self.s.soundfonts.clone();
        let (tx, rx) = channel();
        let active = entries.iter().filter(|e| e.enabled).count();
        self.font_progress = Some(if active == 0 { String::new() } else { t("SoundFonts werden geladen …").into() });
        lock(&self.shared).fonts_loading = active > 0;
        let _ = std::thread::Builder::new().name("soundfont-loader".into()).spawn(move || {
            let set = FontSet::load(&entries, |k, n, name| {
                if !name.is_empty() {
                    let _ = tx.send(FontMsg::Progress(k, n, name.to_string()));
                }
            });
            let _ = tx.send(FontMsg::Done(Arc::new(set), gen));
        });
        self.font_rx = Some(rx);
    }

    fn poll_fonts(&mut self) {
        let Some(rx) = self.font_rx.as_ref() else { return };
        let mut done = None;
        while let Ok(m) = rx.try_recv() {
            match m {
                FontMsg::Progress(k, n, name) => {
                    self.font_progress = Some(tf!("SoundFont {} von {}: {}", k + 1, n, name));
                }
                FontMsg::Done(set, gen) if gen == self.font_gen => done = Some(set),
                FontMsg::Done(..) => {}
            }
        }
        if let Some(set) = done {
            self.font_rx = None;
            self.font_progress = None;
            lock(&self.shared).set_fonts(set.clone());
            self.fonts = set;
            self.after_fonts_loaded();
        }
    }

    fn after_fonts_loaded(&mut self) {
        let f = self.fonts.clone();
        let mut text = if self.s.soundfonts.iter().all(|e| !e.enabled) {
            t("Keine SoundFont aktiv. Mit Strg+Umschalt+K SoundFonts hinzufügen.").to_string()
        } else {
            match (f.fonts.len(), f.preset_count()) {
                (1, 1) => t("SoundFonts geladen: 1 Datei mit 1 Instrument.").to_string(),
                (1, p) => tf!("SoundFonts geladen: 1 Datei mit {} Instrumenten.", p),
                (n, 1) => tf!("SoundFonts geladen: {} Dateien mit 1 Instrument.", n),
                (n, p) => tf!("SoundFonts geladen: {} Dateien mit {} Instrumenten.", n, p),
            }
        };
        if !f.errors.is_empty() {
            text += &tf!(" {} nicht geladen, Details in der SoundFont-Verwaltung.", f.errors.len());
        }
        self.refresh_banks();
        self.level_update();
        self.message(&text, true);
    }

    // ---------- Befehle ----------

    fn command(&mut self, id: i32) {
        if self.player_command(id) || self.inst_command(id) || self.rec_command(id) {
            return;
        }
        match id {
            ID_UPDATE => self.update_start(true),
            ID_UPDATE_AUTO => self.update_toggle(),
            ID_RESCAN => {
                self.fill_player_outputs();
                self.fill_inst_outputs();
                self.fill_inputs();
                self.message(t("MIDI-Geräte neu eingelesen."), true);
            }
            ID_PANIC => {
                self.keys.borrow_mut().release_all();
                let ports = self.ports.clone();
                lock(&self.shared).panic(&ports);
                self.message(t("Alle Noten aus."), true);
            }
            ID_AUTOSAVE => {
                self.s.autosave = !self.s.autosave;
                self.mark_settings();
                if self.s.autosave {
                    self.backup.touch();
                } else {
                    self.backup.clear();
                }
                self.announce(if self.s.autosave { t("Automatische Sicherung an") } else { t("Automatische Sicherung aus") });
            }
            ID_TAB_PLAYER => {
                self.w.notebook.set_selection(0);
                self.focus_playlist();
            }
            ID_TAB_INSTRUMENT => {
                self.w.notebook.set_selection(1);
                self.iw.play.set_focus();
            }
            _ => {}
        }
    }

    // ---------- Zeitgeber ----------

    fn tick(&mut self) {
        while let Ok(paths) = self.ipc_rx.try_recv() {
            let f = self.w.frame;
            if f.is_iconized() {
                f.iconize(false);
            }
            f.raise();
            if !paths.is_empty() {
                self.dropped(paths, true);
            }
        }
        self.poll_fonts();
        self.player_tick();
        self.inst_tick();
        self.update_tick();
        if self.message.as_ref().is_some_and(|(_, t)| t.elapsed() >= Duration::from_secs(8)) {
            self.message = None;
        }
        self.update_status_bar();
        if self.settings_dirty.is_some_and(|t| t.elapsed() > Duration::from_secs(3)) {
            self.settings_dirty = None;
            self.s.volume = lock(&self.shared).volume;
            self.s.save();
        }
    }

    pub(super) fn update_status_bar(&mut self) {
        let main = match &self.message {
            Some((m, _)) => m.clone(),
            None => self.player_status(),
        };
        let fonts = if let Some(p) = &self.font_progress {
            if p.is_empty() {
                t("Keine SoundFont").to_string()
            } else {
                p.clone()
            }
        } else if let Some(e) = &self.export {
            if e.total() > 1 {
                tf!("Export: {} von {} Dateien, {} %", e.done, e.total(), (e.progress * 100.0).floor())
            } else {
                tf!("Export: {} %", (e.progress * 100.0).floor())
            }
        } else if self.fonts.fonts.is_empty() {
            t("Keine SoundFont geladen").to_string()
        } else {
            tf!("{} SoundFonts · {} Instrumente", self.fonts.fonts.len(), self.fonts.preset_count())
        };
        let audio = {
            let info = self.audio.info();
            let (voices, load, limited, synth_rate) = {
                let e = lock(&self.shared);
                (
                    e.player.voice_count() + e.inst.voice_count(),
                    e.player.load() + e.inst.load(),
                    e.player.overloaded() || e.inst.overloaded(),
                    e.synth_rate(),
                )
            };
            let khz = |hz: f32| crate::i18n::dec(format!("{:.1}", hz / 1000.0).replace(".0", ""));
            // Eigene Abtastrate des Synthesizers nennen, wenn sie von der des Geräts abweicht
            let synth = if info.sample_rate > 0 && (synth_rate - info.sample_rate as f32).abs() > 0.5 {
                tf!(" · Synthesizer {} kHz", khz(synth_rate))
            } else {
                String::new()
            };
            // Aktivitätsanzeige (Stimmen, Last) lässt sich in den Einstellungen ausblenden
            let activity = if self.s.hide_activity {
                String::new()
            } else {
                let load = if voices > 0 { tf!(" · Last {} %", (load * 100.0).round() as u32) } else { String::new() };
                let limited = if limited { t(" · Überlastschutz aktiv") } else { "" };
                format!("{}{load}{limited}", tf!(" · {} Stimmen", group_digits(voices)))
            };
            match &info.error {
                Some(err) if info.sample_rate == 0 => tf!("Audio: {}", err),
                _ if info.sample_rate > 0 => format!("{}{synth}{activity}", tf!("{} · {} kHz", info.device, khz(info.sample_rate as f32))),
                _ => t("Audio wird geöffnet …").to_string(),
            }
        };
        for (k, text) in [main, fonts, audio].into_iter().enumerate() {
            if self.status_fields[k] != text {
                self.w.status.set_status_text(&text, k);
                self.status_fields[k] = text;
            }
        }
    }
}

pub(super) fn has_ext(p: &std::path::Path, ext: &str) -> bool {
    p.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case(ext))
}
