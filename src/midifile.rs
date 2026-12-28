//! MIDI-Dateien lesen, bearbeiten und schreiben.
//!
//! Unterstützt Standard-MIDI-Dateien (.mid, .midi, .smf, .kar), RIFF-MIDI (.rmi)
//! sowie die Spieleformate Doom-MUS (.mus) und Miles XMIDI (.xmi), die beim Laden in
//! Standard-MIDI umgewandelt werden.

use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const EXTENSIONS: [&str; 7] = ["mid", "midi", "kar", "rmi", "smf", "mus", "xmi"];

pub fn is_midi_file(p: &Path) -> bool {
    p.extension().map(|e| e.to_string_lossy().to_lowercase()).is_some_and(|e| EXTENSIONS.contains(&e.as_str()))
}

/// Datenbytes der seltenen Ereignisse mit eigener Länge. Als ein einziger Zeiger abgelegt, damit
/// die millionenfachen Kanalnachrichten eines Black-MIDI-Lieds nicht den Platz dafür mitbezahlen.
#[derive(Clone, Debug, PartialEq)]
#[allow(clippy::box_collection)]
pub struct Blob(Box<Vec<u8>>);

impl From<Vec<u8>> for Blob {
    fn from(v: Vec<u8>) -> Blob {
        Blob(Box::new(v))
    }
}

impl std::ops::Deref for Blob {
    type Target = Vec<u8>;
    fn deref(&self) -> &Vec<u8> {
        &self.0
    }
}

impl std::ops::DerefMut for Blob {
    fn deref_mut(&mut self) -> &mut Vec<u8> {
        &mut self.0
    }
}

#[cfg(test)]
impl<const N: usize> PartialEq<[u8; N]> for Blob {
    fn eq(&self, other: &[u8; N]) -> bool {
        self.0.as_slice() == other
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum EvData {
    /// Kanalnachricht (Status mit Kanal, 1–2 Datenbytes)
    Midi([u8; 3], u8),
    /// SysEx samt führendem F0
    SysEx(Blob),
    /// Rohdaten eines F7-Escape-Ereignisses
    Escape(Blob),
    Meta(u8, Blob),
}

#[derive(Clone, Debug)]
pub struct TEvent {
    pub tick: u64,
    pub data: EvData,
}

#[derive(Clone, Debug, Default)]
pub struct Track {
    pub events: Vec<TEvent>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Division {
    Ppq(u16),
    /// Bilder pro Sekunde und Ticks pro Bild
    Smpte(u8, u8),
}

#[derive(Clone, Debug)]
pub struct Song {
    pub path: Option<PathBuf>,
    pub format: u16,
    pub division: Division,
    pub tracks: Vec<Track>,
    /// Ursprungsformat zur Anzeige
    pub kind: String,
    /// Wurde aus MUS/XMI umgewandelt (Speichern nur als .mid)
    pub converted: bool,
}

/// Spurname, der eher ein Instrument oder ein Platzhalter ist als ein Liedtitel: ein
/// GM-Instrumentname oder nur Instrument-/Platzhalterwörter und Zahlen („Grand Piano“, „Track 1“)
pub fn generic_name(s: &str) -> bool {
    const WORDS: &[&str] = &[
        "untitled", "unbenannt", "noname", "track", "spur", "tempo", "conductor", "sequence", "setup", "system", "control",
        "midi", "channel", "kanal", "part", "new", "song", "copy", "main", "master", "right", "left", "hand", "rh", "lh",
        "piano", "grand", "acoustic", "electric", "bright", "klavier", "flügel", "e-piano", "keys", "drums", "drum", "kit",
        "percussion", "schlagzeug", "bass", "guitar", "gitarre", "strings", "streicher", "organ", "orgel", "violin", "cello",
        "flute", "trumpet", "sax", "synth", "lead", "pad", "melody", "melodie", "vocal", "vocals", "voice", "choir", "harp",
        "harpsichord", "ensemble", "brass", "and", "&",
    ];
    if crate::gm::PROGRAMS.iter().any(|p| p.eq_ignore_ascii_case(s.trim())) {
        return true;
    }
    let lower = s.to_lowercase();
    let mut words = lower.split(|c: char| c.is_whitespace() || c == '_' || c == '-' || c == '.' || c == ':' || c == '#').filter(|w| !w.is_empty()).peekable();
    words.peek().is_some() && words.all(|w| WORDS.contains(&w) || w.chars().all(|c| c.is_ascii_digit()))
}

/// Text aus MIDI-Metaereignissen: UTF-8, sonst Windows-1252/Latin-1
pub fn decode_text(b: &[u8]) -> String {
    let b = match b.iter().rposition(|&c| c != 0) {
        Some(i) => &b[..=i],
        None => &[],
    };
    match std::str::from_utf8(b) {
        Ok(s) => s.to_string(),
        Err(_) => b.iter().map(|&c| c as char).collect(),
    }
}

fn read_vlq(d: &[u8], p: &mut usize) -> Option<u32> {
    let mut v: u32 = 0;
    for _ in 0..4 {
        let b = *d.get(*p)?;
        *p += 1;
        v = (v << 7) | (b & 0x7F) as u32;
        if b & 0x80 == 0 {
            return Some(v);
        }
    }
    Some(v)
}

fn write_vlq(out: &mut Vec<u8>, mut v: u32) {
    let mut buf = [0u8; 5];
    let mut n = 0;
    buf[4] = (v & 0x7F) as u8;
    v >>= 7;
    n += 1;
    while v > 0 && n < 5 {
        buf[4 - n] = (v & 0x7F) as u8 | 0x80;
        v >>= 7;
        n += 1;
    }
    out.extend_from_slice(&buf[5 - n..]);
}

pub fn data_len(status: u8) -> usize {
    match status & 0xF0 {
        0xC0 | 0xD0 => 1,
        _ => 2,
    }
}

impl Song {
    pub fn load(path: &Path) -> Result<Song, String> {
        let bytes = crate::archive::read(path).map_err(|e| tf!("Datei kann nicht gelesen werden: {}", e))?;
        let mut song = Song::parse(&bytes)?;
        song.path = Some(path.to_path_buf());
        Ok(song)
    }

    pub fn parse(bytes: &[u8]) -> Result<Song, String> {
        if bytes.len() >= 4 && &bytes[0..4] == b"MUS\x1A" {
            return mus_to_song(bytes);
        }
        if bytes.len() >= 12 && &bytes[0..4] == b"FORM" && (&bytes[8..12] == b"XDIR" || &bytes[8..12] == b"XMID") {
            return xmi_to_song(bytes);
        }
        if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"RMID" {
            // RIFF-MIDI: SMF steckt im „data“-Block
            let mut p = 12;
            while p + 8 <= bytes.len() {
                let len = u32::from_le_bytes(bytes[p + 4..p + 8].try_into().unwrap()) as usize;
                if &bytes[p..p + 4] == b"data" {
                    let end = (p + 8 + len).min(bytes.len());
                    let mut s = parse_smf(&bytes[p + 8..end])?;
                    s.kind = crate::i18n::t("RIFF-MIDI (RMI)").into();
                    return Ok(s);
                }
                p += 8 + len + (len & 1);
            }
            return Err(crate::i18n::t("RMI-Datei enthält keine MIDI-Daten").into());
        }
        // Manche Dateien haben Müll vor „MThd“
        match bytes.windows(4).position(|w| w == b"MThd") {
            Some(p) => parse_smf(&bytes[p..]),
            None => Err(crate::i18n::t("Keine MIDI-Datei (MThd fehlt)").into()),
        }
    }

    pub fn ppq(&self) -> u32 {
        match self.division {
            Division::Ppq(p) => p.max(1) as u32,
            Division::Smpte(fps, tpf) => (fps as u32 * tpf as u32).max(1),
        }
    }

    /// Speichert als Standard-MIDI-Datei
    pub fn save(&self, path: &Path) -> Result<(), String> {
        let bytes = self.to_smf();
        let tmp = path.with_extension("mid.tmp");
        std::fs::write(&tmp, &bytes).map_err(|e| tf!("Speichern fehlgeschlagen: {}", e))?;
        std::fs::rename(&tmp, path).map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            tf!("Speichern fehlgeschlagen: {}", e)
        })
    }

    pub fn to_smf(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"MThd");
        out.extend_from_slice(&6u32.to_be_bytes());
        let format = if self.tracks.len() > 1 { self.format.max(1) } else { self.format.min(1) };
        out.extend_from_slice(&format.to_be_bytes());
        out.extend_from_slice(&(self.tracks.len() as u16).to_be_bytes());
        let div: u16 = match self.division {
            Division::Ppq(p) => p & 0x7FFF,
            Division::Smpte(fps, tpf) => (((-(fps as i8)) as u8 as u16) << 8) | tpf as u16,
        };
        out.extend_from_slice(&div.to_be_bytes());
        for t in &self.tracks {
            let mut body = Vec::new();
            let mut events: Vec<&TEvent> = t.events.iter().filter(|e| !matches!(e.data, EvData::Meta(0x2F, _))).collect();
            events.sort_by_key(|e| e.tick);
            let mut last = 0u64;
            for e in &events {
                write_vlq(&mut body, (e.tick - last).min(0x0FFF_FFFF) as u32);
                last = e.tick;
                match &e.data {
                    EvData::Midi(d, n) => body.extend_from_slice(&d[..1 + *n as usize]),
                    EvData::SysEx(d) => {
                        body.push(0xF0);
                        let payload = if d.first() == Some(&0xF0) { &d[1..] } else { &d[..] };
                        write_vlq(&mut body, payload.len() as u32);
                        body.extend_from_slice(payload);
                    }
                    EvData::Escape(d) => {
                        body.push(0xF7);
                        write_vlq(&mut body, d.len() as u32);
                        body.extend_from_slice(d);
                    }
                    EvData::Meta(k, d) => {
                        body.push(0xFF);
                        body.push(*k);
                        write_vlq(&mut body, d.len() as u32);
                        body.extend_from_slice(d);
                    }
                }
            }
            let end_tick = t.events.iter().map(|e| e.tick).max().unwrap_or(0);
            write_vlq(&mut body, (end_tick - last) as u32);
            body.extend_from_slice(&[0xFF, 0x2F, 0x00]);
            out.extend_from_slice(b"MTrk");
            out.extend_from_slice(&(body.len() as u32).to_be_bytes());
            out.extend_from_slice(&body);
        }
        out
    }

    // ------------------------------------------------------------------
    // Auskunft
    // ------------------------------------------------------------------

    pub fn track_name(&self, t: usize) -> String {
        self.tracks
            .get(t)
            .and_then(|tr| tr.events.iter().find_map(|e| match &e.data {
                EvData::Meta(3, d) => Some(decode_text(d)),
                _ => None,
            }))
            .map(|s| s.trim().to_string())
            .unwrap_or_default()
    }

    pub fn track_stats(&self, t: usize) -> TrackStats {
        let mut s = TrackStats::default();
        let Some(tr) = self.tracks.get(t) else { return s };
        let mut msb = 0u8;
        let mut lsb = 0u8;
        for e in &tr.events {
            if let EvData::Midi(d, _) = &e.data {
                let ch = d[0] & 0x0F;
                s.channels |= 1 << ch;
                match d[0] & 0xF0 {
                    0x90 if d[2] > 0 => {
                        s.notes += 1;
                        s.first_note[ch as usize].get_or_insert(e.tick);
                    }
                    0xB0 if d[1] == 0 => msb = d[2],
                    0xB0 if d[1] == 32 => lsb = d[2],
                    0xC0 if s.program.is_none() => {
                        s.program = Some((msb, lsb, d[1]));
                        s.program_at = Some((ch, e.tick));
                    }
                    _ => {}
                }
                s.events += 1;
            } else if !matches!(e.data, EvData::Meta(0x2F, _)) {
                s.events += 1;
            }
        }
        s.name = self.track_name(t);
        s
    }

    /// Titel, Copyright und weitere Texte (Titel siehe `generic_name`)
    pub fn texts(&self) -> SongTexts {
        let mut t = SongTexts::default();
        for (i, tr) in self.tracks.iter().enumerate() {
            for e in &tr.events {
                if let EvData::Meta(k, d) = &e.data {
                    let s = decode_text(d).trim().to_string();
                    if s.is_empty() {
                        continue;
                    }
                    match k {
                        2 if t.copyright.is_empty() => t.copyright = s,
                        // Name der ersten Spur ist oft der Liedtitel, aber nicht, wenn er nur ein
                        // Instrument oder Platzhalter ist („Grand Piano“, „Track 1“)
                        3 if i == 0 && t.title.is_empty() && !generic_name(&s) => t.title = s,
                        1 if !s.starts_with('@') && !s.starts_with('/') && !s.starts_with('\\') && t.texts.len() < 30 => t.texts.push(s),
                        1 if s.starts_with("@T") && t.title.is_empty() => t.title = s[2..].trim().to_string(),
                        5 => t.has_lyrics = true,
                        _ => {}
                    }
                }
            }
        }
        t
    }
}

#[derive(Default, Clone, Debug)]
pub struct TrackStats {
    pub name: String,
    /// Bitmaske der benutzten Kanäle
    pub channels: u16,
    pub notes: usize,
    pub events: usize,
    /// Erstes Programm (Bank-MSB, Bank-LSB, Programm)
    pub program: Option<(u8, u8, u8)>,
    /// Kanal und Tick des ersten Programmwechsels
    program_at: Option<(u8, u64)>,
    /// Tick der ersten Note je Kanal
    first_note: [Option<u64>; 16],
}

/// Was ein Kanal spielt, so wie der Synthesizer es versteht
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Part {
    pub drum: bool,
    pub msb: u8,
    pub lsb: u8,
    pub program: u8,
}

/// Bank, Programm und Schlagzeug-Zustand aller Kanäle im Verlauf des Lieds
#[derive(Default)]
pub struct Parts {
    /// Je Kanal (Tick, Zustand ab da)
    changes: [Vec<(u64, Part)>; 16],
}

impl Parts {
    /// Zustand eines Kanals nach allen Ereignissen bis einschließlich `tick`
    pub fn at(&self, ch: u8, tick: u64) -> Part {
        let c = &self.changes[ch as usize & 15];
        match c.partition_point(|x| x.0 <= tick) {
            0 => Part { drum: ch == 9, ..Part::default() },
            n => c[n - 1].1,
        }
    }
}

/// Schreibt `Parts` mit. Ob ein Kanal Schlagzeug ist, entscheidet der Synthesizer selbst
/// (Kanal 10, GS-Rhythmuspart, XG- und GM2-Bank), damit Anzeige und Klang übereinstimmen.
struct PartScan {
    synth: crate::synth::Synth,
    parts: Parts,
}

impl PartScan {
    fn new() -> PartScan {
        PartScan { synth: crate::synth::Synth::new(8000.0, Arc::default()), parts: Parts::default() }
    }

    fn event(&mut self, tick: u64, data: &EvData) {
        let chans = match data {
            EvData::Midi(d, _) if d[0] & 0xF0 == 0xB0 && (d[1] == 0 || d[1] == 32) => {
                self.synth.midi(d);
                return;
            }
            EvData::Midi(d, _) if d[0] & 0xF0 == 0xC0 => {
                self.synth.midi(&d[..2]);
                let ch = (d[0] & 0x0F) as usize;
                ch..ch + 1
            }
            EvData::SysEx(d) => {
                self.synth.midi(d);
                0..16
            }
            _ => return,
        };
        for ch in chans {
            let (msb, lsb, program) = self.synth.program(ch);
            let now = Part { drum: self.synth.is_drum(ch), msb, lsb, program };
            if self.parts.at(ch as u8, tick) == now {
                continue;
            }
            let c = &mut self.parts.changes[ch];
            match c.last_mut() {
                Some(last) if last.0 == tick => last.1 = now,
                _ => c.push((tick, now)),
            }
        }
    }
}

impl TrackStats {
    /// Kanal des angezeigten Instruments, der Tick, ab dem es zählt (erste Note), und was
    /// dort gespielt wird. `None` = die Spur hat weder Noten noch Programmwechsel.
    pub fn part(&self, parts: &Parts) -> Option<(u8, u64, Part)> {
        let first = (0..16u8).filter_map(|c| self.first_note[c as usize].map(|t| (c, t))).min_by_key(|x| x.1);
        let (ch, at) = self.program_at.or(first)?;
        let tick = self.first_note[ch as usize].unwrap_or(at);
        Some((ch, tick, parts.at(ch, tick)))
    }

    /// Tick der ersten Note auf einem Kanal
    pub fn first_note(&self, ch: u8) -> Option<u64> {
        self.first_note[ch as usize & 15]
    }

    pub fn channel_list(&self) -> Vec<u8> {
        (0..16).filter(|c| self.channels & (1 << c) != 0).collect()
    }
}

#[derive(Default, Clone, Debug)]
pub struct SongTexts {
    pub title: String,
    pub copyright: String,
    pub texts: Vec<String>,
    pub has_lyrics: bool,
}

fn parse_smf(d: &[u8]) -> Result<Song, String> {
    if d.len() < 14 || &d[0..4] != b"MThd" {
        return Err(crate::i18n::t("Keine MIDI-Datei").into());
    }
    let hlen = u32::from_be_bytes(d[4..8].try_into().unwrap()) as usize;
    let format = u16::from_be_bytes([d[8], d[9]]);
    let ntracks = u16::from_be_bytes([d[10], d[11]]) as usize;
    let div = u16::from_be_bytes([d[12], d[13]]);
    let division = if div & 0x8000 != 0 {
        Division::Smpte((-((div >> 8) as u8 as i8)) as u8, (div & 0xFF) as u8)
    } else {
        Division::Ppq(div.max(1))
    };
    let mut p = 8 + hlen;
    let mut tracks = Vec::new();
    while p + 8 <= d.len() && tracks.len() < ntracks.max(1) + 64 {
        let id = &d[p..p + 4];
        let len = u32::from_be_bytes(d[p + 4..p + 8].try_into().unwrap()) as usize;
        let body = p + 8;
        let end = (body + len).min(d.len());
        if id == b"MTrk" {
            tracks.push(parse_track(&d[body..end]));
        }
        p = body + len;
        if len == 0 && id != b"MTrk" {
            break;
        }
    }
    if tracks.is_empty() {
        return Err(crate::i18n::t("Die MIDI-Datei enthält keine Spuren").into());
    }
    Ok(Song { path: None, format, division, tracks, kind: tf!("Standard-MIDI Typ {}", format), converted: false })
}

fn parse_track(d: &[u8]) -> Track {
    let mut events = Vec::new();
    let mut p = 0;
    let mut tick = 0u64;
    let mut running = 0u8;
    while p < d.len() {
        let Some(delta) = read_vlq(d, &mut p) else { break };
        tick += delta as u64;
        let Some(&b) = d.get(p) else { break };
        if b == 0xFF {
            p += 1;
            let Some(&kind) = d.get(p) else { break };
            p += 1;
            let Some(len) = read_vlq(d, &mut p) else { break };
            let end = (p + len as usize).min(d.len());
            let data = d[p..end].to_vec();
            p = end;
            if kind == 0x2F {
                // Spurende behalten: es bestimmt die Länge (Pause nach der letzten Note)
                events.push(TEvent { tick, data: EvData::Meta(0x2F, Vec::new().into()) });
                break;
            }
            events.push(TEvent { tick, data: EvData::Meta(kind, data.into()) });
            running = 0;
        } else if b == 0xF0 || b == 0xF7 {
            p += 1;
            let Some(len) = read_vlq(d, &mut p) else { break };
            let end = (p + len as usize).min(d.len());
            let payload = &d[p..end];
            p = end;
            if b == 0xF0 {
                let mut v = Vec::with_capacity(payload.len() + 1);
                v.push(0xF0);
                v.extend_from_slice(payload);
                events.push(TEvent { tick, data: EvData::SysEx(v.into()) });
            } else {
                events.push(TEvent { tick, data: EvData::Escape(payload.to_vec().into()) });
            }
            running = 0;
        } else {
            let status = if b & 0x80 != 0 {
                p += 1;
                running = b;
                b
            } else {
                running
            };
            if !(0x80..0xF0).contains(&status) {
                // Unbekannte Systemnachricht oder fehlender Status: Byte überspringen
                p += 1;
                continue;
            }
            let n = data_len(status);
            if p + n > d.len() {
                break;
            }
            let mut m = [status, 0, 0];
            m[1..1 + n].copy_from_slice(&d[p..p + n]);
            m[1] &= 0x7F;
            m[2] &= 0x7F;
            p += n;
            events.push(TEvent { tick, data: EvData::Midi(m, n as u8) });
        }
    }
    // Beim Einlesen wächst die Liste auf Vorrat (bis zum Doppelten)
    events.shrink_to_fit();
    Track { events }
}

// ---------------------------------------------------------------------------
// Doom MUS
// ---------------------------------------------------------------------------

fn mus_to_song(d: &[u8]) -> Result<Song, String> {
    if d.len() < 16 {
        return Err(crate::i18n::t("MUS-Datei ist zu kurz").into());
    }
    let score_len = u16::from_le_bytes([d[4], d[5]]) as usize;
    let score_start = u16::from_le_bytes([d[6], d[7]]) as usize;
    let mut p = score_start;
    let end = (score_start + score_len).min(d.len());
    let mut tick = 0u64;
    let mut events = Vec::new();
    let mut vol = [100u8; 16];
    let map_ch = |c: u8| -> u8 {
        if c == 15 {
            9
        } else if c >= 9 {
            c + 1
        } else {
            c
        }
    };
    // 140 Ticks/s: 70 PPQ bei 120 BPM
    events.push(TEvent { tick: 0, data: EvData::Meta(0x51, vec![0x07, 0xA1, 0x20].into()) });
    while p < end {
        let b = d[p];
        p += 1;
        let last = b & 0x80 != 0;
        let kind = (b >> 4) & 7;
        let ch = map_ch(b & 0x0F);
        let byte = |p: &mut usize| -> u8 {
            let v = d.get(*p).copied().unwrap_or(0);
            *p += 1;
            v
        };
        match kind {
            0 => {
                let k = byte(&mut p) & 0x7F;
                events.push(TEvent { tick, data: EvData::Midi([0x80 | ch, k, 64], 2) });
            }
            1 => {
                let k = byte(&mut p);
                if k & 0x80 != 0 {
                    vol[ch as usize] = byte(&mut p) & 0x7F;
                }
                events.push(TEvent { tick, data: EvData::Midi([0x90 | ch, k & 0x7F, vol[ch as usize].max(1)], 2) });
            }
            2 => {
                let v = byte(&mut p) as u16 * 64;
                events.push(TEvent { tick, data: EvData::Midi([0xE0 | ch, (v & 0x7F) as u8, ((v >> 7) & 0x7F) as u8], 2) });
            }
            3 => {
                let c = byte(&mut p);
                let cc = match c {
                    10 => 120,
                    11 => 123,
                    12 => 126,
                    13 => 127,
                    14 => 121,
                    _ => 0,
                };
                if cc != 0 {
                    events.push(TEvent { tick, data: EvData::Midi([0xB0 | ch, cc, 0], 2) });
                }
            }
            4 => {
                let c = byte(&mut p);
                let v = byte(&mut p) & 0x7F;
                if c == 0 {
                    events.push(TEvent { tick, data: EvData::Midi([0xC0 | ch, v, 0], 1) });
                } else {
                    let cc = match c {
                        1 => 0,
                        2 => 1,
                        3 => 7,
                        4 => 10,
                        5 => 11,
                        6 => 91,
                        7 => 93,
                        8 => 64,
                        9 => 67,
                        _ => 255,
                    };
                    if cc != 255 {
                        events.push(TEvent { tick, data: EvData::Midi([0xB0 | ch, cc, v], 2) });
                    }
                }
            }
            5 => {}
            6 => break,
            _ => {}
        }
        if last {
            let Some(delay) = read_vlq(d, &mut p) else { break };
            tick += delay as u64;
        }
    }
    Ok(Song {
        path: None,
        format: 0,
        division: Division::Ppq(70),
        tracks: vec![Track { events }],
        kind: crate::i18n::t("Doom MUS (umgewandelt)").into(),
        converted: true,
    })
}

// ---------------------------------------------------------------------------
// Miles XMIDI
// ---------------------------------------------------------------------------

fn find_iff(d: &[u8], id: &[u8; 4]) -> Option<(usize, usize)> {
    // Sucht rekursiv in FORM/CAT-Containern
    let mut p = 0;
    while p + 8 <= d.len() {
        let cid = &d[p..p + 4];
        let len = u32::from_be_bytes(d[p + 4..p + 8].try_into().ok()?) as usize;
        let body = p + 8;
        let end = (body + len).min(d.len());
        if cid == id {
            return Some((body, end));
        }
        if (cid == b"FORM" || cid == b"CAT ") && end > body + 4 {
            if let Some((s, e)) = find_iff(&d[body + 4..end], id) {
                return Some((body + 4 + s, body + 4 + e));
            }
        }
        p = body + len + (len & 1);
    }
    None
}

fn xmi_to_song(d: &[u8]) -> Result<Song, String> {
    let (s, e) = find_iff(d, b"EVNT").ok_or(crate::i18n::t("XMI-Datei enthält keine Ereignisse"))?;
    let ev = &d[s..e];
    let mut p = 0;
    let mut tick = 0u64;
    let mut events = Vec::new();
    // 120 Ticks/s: 60 PPQ bei 120 BPM
    events.push(TEvent { tick: 0, data: EvData::Meta(0x51, vec![0x07, 0xA1, 0x20].into()) });
    while p < ev.len() {
        let b = ev[p];
        if b < 0x80 {
            // Pausen sind aufaddierte Bytes < 0x80
            tick += b as u64;
            p += 1;
            continue;
        }
        p += 1;
        match b {
            0xFF => {
                let Some(&kind) = ev.get(p) else { break };
                p += 1;
                let Some(len) = read_vlq(ev, &mut p) else { break };
                let end = (p + len as usize).min(ev.len());
                if kind == 0x2F {
                    break;
                }
                if kind != 0x51 {
                    events.push(TEvent { tick, data: EvData::Meta(kind, ev[p..end].to_vec().into()) });
                }
                p = end;
            }
            0xF0 | 0xF7 => {
                let Some(len) = read_vlq(ev, &mut p) else { break };
                let end = (p + len as usize).min(ev.len());
                let mut v = vec![0xF0];
                v.extend_from_slice(&ev[p..end]);
                if b == 0xF0 {
                    events.push(TEvent { tick, data: EvData::SysEx(v.into()) });
                }
                p = end;
            }
            s if (0x80..0xF0).contains(&s) => {
                let n = data_len(s);
                if p + n > ev.len() {
                    break;
                }
                let mut m = [s, 0, 0];
                m[1..1 + n].copy_from_slice(&ev[p..p + n]);
                p += n;
                if s & 0xF0 == 0x90 {
                    // Note-On mit Dauer
                    let Some(dur) = read_vlq(ev, &mut p) else { break };
                    events.push(TEvent { tick, data: EvData::Midi(m, 2) });
                    events.push(TEvent { tick: tick + dur as u64, data: EvData::Midi([0x80 | (s & 0x0F), m[1], 64], 2) });
                } else {
                    events.push(TEvent { tick, data: EvData::Midi(m, n as u8) });
                }
            }
            _ => {}
        }
    }
    events.sort_by_key(|e| e.tick);
    Ok(Song {
        path: None,
        format: 0,
        division: Division::Ppq(60),
        tracks: vec![Track { events }],
        kind: crate::i18n::t("Miles XMIDI (umgewandelt)").into(),
        converted: true,
    })
}

// ---------------------------------------------------------------------------
// Zeitleiste
// ---------------------------------------------------------------------------

/// Platz in einer der Listen der Zeitleiste (als Bytes, damit `TlEvent` in 16 Byte passt)
#[derive(Clone, Copy, Debug)]
pub struct Slot([u8; 4]);

impl Slot {
    /// Hängt `x` an und merkt sich den Platz
    fn push<T>(list: &mut Vec<T>, x: T) -> Slot {
        list.push(x);
        Slot((list.len() as u32 - 1).to_ne_bytes())
    }

    fn index(self) -> usize {
        u32::from_ne_bytes(self.0) as usize
    }
}

#[derive(Clone, Copy, Debug)]
pub enum TlKind {
    Short([u8; 3], u8),
    /// Bytes mit `Timeline::sysex`
    SysEx(Slot),
    /// Text mit `Timeline::lyric`
    Lyric(Slot),
    /// Tempowechsel (nur der Zeitpunkt zählt, das Tempo selbst steht in der Tempokarte)
    Tempo,
}

#[derive(Clone, Copy, Debug)]
pub struct TlEvent {
    pub time: f64,
    pub track: u16,
    pub kind: TlKind,
}

pub struct Timeline {
    pub events: Vec<TlEvent>,
    pub duration: f64,
    /// (Tick, Sekunde, Tempo in µs je Viertel)
    pub tempo_map: Vec<(u64, f64, u32)>,
    pub ppq: u32,
    pub smpte: bool,
    pub track_count: usize,
    pub parts: Parts,
    /// Taktarten: (Tick, Zähler, Nenner als Zweierpotenz), nach Tick geordnet
    pub meter: Vec<(u64, u8, u8)>,
    pub sysex: Vec<Arc<[u8]>>,
    pub lyrics: Vec<String>,
}

impl Timeline {
    pub fn sysex(&self, s: Slot) -> &Arc<[u8]> {
        &self.sysex[s.index()]
    }

    pub fn lyric(&self, s: Slot) -> &str {
        &self.lyrics[s.index()]
    }

    pub fn build(song: &Song) -> Timeline {
        let ppq = song.ppq() as f64;
        let smpte = matches!(song.division, Division::Smpte(..));
        // Tempo-Ereignisse aus allen Spuren
        let mut tempos: Vec<(u64, u32)> = Vec::new();
        for tr in &song.tracks {
            for e in &tr.events {
                if let EvData::Meta(0x51, d) = &e.data {
                    if d.len() >= 3 {
                        let t = ((d[0] as u32) << 16) | ((d[1] as u32) << 8) | d[2] as u32;
                        if t > 0 {
                            tempos.push((e.tick, t));
                        }
                    }
                }
            }
        }
        tempos.sort_by_key(|t| t.0);
        let mut map: Vec<(u64, f64, u32)> = vec![(0, 0.0, 500_000)];
        for (tick, tempo) in tempos {
            let (lt, ls, ltempo) = *map.last().unwrap();
            let secs = ls + (tick - lt) as f64 * ltempo as f64 / 1e6 / ppq;
            if tick == lt {
                map.last_mut().unwrap().2 = tempo;
            } else {
                map.push((tick, secs, tempo));
            }
        }
        let to_secs = |tick: u64, idx: &mut usize| -> f64 {
            if smpte {
                return tick as f64 / ppq;
            }
            while *idx + 1 < map.len() && map[*idx + 1].0 <= tick {
                *idx += 1;
            }
            let (t0, s0, tempo) = map[*idx];
            s0 + (tick - t0) as f64 * tempo as f64 / 1e6 / ppq
        };

        // Nach Tick, Spur und Stelle in der Spur; der Schlüssel ist eindeutig, deshalb darf an Ort
        // und Stelle sortiert werden (ohne zweiten Puffer)
        let mut all: Vec<(u64, u16, u32)> = Vec::with_capacity(song.tracks.iter().map(|t| t.events.len()).sum());
        for (ti, tr) in song.tracks.iter().enumerate() {
            for (k, e) in tr.events.iter().enumerate() {
                all.push((e.tick, ti as u16, k as u32));
            }
        }
        all.sort_unstable();
        let mut idx = 0;
        let mut events = Vec::with_capacity(all.len());
        let mut last_time: f64 = 0.0;
        let mut scan = PartScan::new();
        let mut meter = Vec::new();
        let (mut sysex, mut lyrics) = (Vec::new(), Vec::new());
        for (tick, track, k) in all {
            let data = &song.tracks[track as usize].events[k as usize].data;
            scan.event(tick, data);
            let time = to_secs(tick, &mut idx);
            let kind = match data {
                EvData::Midi(d, n) => TlKind::Short(*d, *n),
                EvData::SysEx(v) => TlKind::SysEx(Slot::push(&mut sysex, Arc::from(v.as_slice()))),
                EvData::Meta(5, d) => TlKind::Lyric(Slot::push(&mut lyrics, decode_text(d))),
                // Karaoke (.kar): Liedtext steht in Text-Ereignissen
                EvData::Meta(1, d) if !d.starts_with(b"@") => TlKind::Lyric(Slot::push(&mut lyrics, decode_text(d))),
                EvData::Meta(0x51, d) if d.len() >= 3 => TlKind::Tempo,
                EvData::Meta(0x58, d) if d.len() >= 2 => {
                    meter.push((tick, d[0].max(1), d[1].min(6)));
                    continue;
                }
                // Spurende zählt zur Dauer (wichtig für Schleifen mit Pause am Schluss)
                EvData::Meta(0x2F, _) => {
                    last_time = last_time.max(time);
                    continue;
                }
                _ => continue,
            };
            last_time = time;
            events.push(TlEvent { time, track, kind });
        }
        Timeline {
            events,
            duration: last_time,
            tempo_map: map,
            ppq: ppq as u32,
            smpte,
            track_count: song.tracks.len(),
            parts: scan.parts,
            meter,
            sysex,
            lyrics,
        }
    }

    /// Sekunde → Tick (Umkehrung von `tick_to_secs`; hinter dem Lied gilt das letzte Tempo)
    pub fn secs_to_tick(&self, s: f64) -> u64 {
        let s = s.max(0.0);
        if self.smpte {
            return (s * self.ppq.max(1) as f64).round() as u64;
        }
        let mut cur = self.tempo_map[0];
        for m in &self.tempo_map {
            if m.1 <= s {
                cur = *m;
            } else {
                break;
            }
        }
        cur.0 + ((s - cur.1) * 1e6 * self.ppq.max(1) as f64 / cur.2.max(1) as f64).round() as u64
    }

    /// Taktart an einem Tick: (Beginn, Ticks je Schlag, Schläge je Takt); ohne Angabe 4/4
    fn meter_at(&self, tick: u64) -> (u64, u64, u64) {
        let (mut start, mut num, mut pow) = (0, 4, 2);
        for &(t, n, p) in &self.meter {
            if t <= tick {
                (start, num, pow) = (t, n, p);
            } else {
                break;
            }
        }
        (start, ((self.ppq.max(1) as u64 * 4) >> pow).max(1), num as u64)
    }

    /// Schläge je Takt an der Liedstelle `s`
    pub fn beats_per_bar(&self, s: f64) -> u32 {
        self.meter_at(self.secs_to_tick(s)).2 as u32
    }

    /// Anfang des Takts, in dem die Liedstelle `s` liegt (Sekunden)
    pub fn bar_start(&self, s: f64) -> f64 {
        let tick = self.secs_to_tick(s);
        let (start, bt, num) = self.meter_at(tick);
        let bar = bt * num;
        self.tick_to_secs(start + (tick - start.min(tick)) / bar * bar)
    }

    /// Länge eines Schlags in Sekunden an der Liedstelle `s`
    pub fn beat_secs(&self, s: f64) -> f64 {
        let tick = self.secs_to_tick(s);
        let (_, bt, _) = self.meter_at(tick);
        self.tick_to_secs(tick + bt) - self.tick_to_secs(tick)
    }

    /// Schläge im Bereich (a, b] in Sekunden; `true` = erster Schlag eines Takts
    pub fn beats(&self, a: f64, b: f64, out: &mut Vec<(f64, bool)>) {
        out.clear();
        if b <= a {
            return;
        }
        let tick = self.secs_to_tick(a);
        let (start, bt, num) = self.meter_at(tick);
        let first = tick.saturating_sub(start) / bt;
        // Höchstens ein paar Dutzend je Aufruf (ein Audioblock hat höchstens wenige Schläge)
        for k in first..first + 64 {
            let t = start + k * bt;
            let (s2, _, _) = self.meter_at(t);
            if s2 != start {
                // Neue Taktart: dort weiterzählen
                self.beats_from(s2, a, b, out);
                return;
            }
            let secs = self.tick_to_secs(t);
            if secs > b {
                return;
            }
            if secs > a {
                out.push((secs, k % num == 0));
            }
        }
    }

    fn beats_from(&self, start: u64, a: f64, b: f64, out: &mut Vec<(f64, bool)>) {
        let (_, bt, num) = self.meter_at(start);
        for k in 0..64 {
            let secs = self.tick_to_secs(start + k * bt);
            if secs > b {
                return;
            }
            if secs > a {
                out.push((secs, k % num == 0));
            }
        }
    }

    /// Tick → Sekunde
    pub fn tick_to_secs(&self, tick: u64) -> f64 {
        if self.smpte {
            return tick as f64 / self.ppq.max(1) as f64;
        }
        let mut cur = self.tempo_map[0];
        for m in &self.tempo_map {
            if m.0 <= tick {
                cur = *m;
            } else {
                break;
            }
        }
        cur.1 + (tick - cur.0) as f64 * cur.2 as f64 / 1e6 / self.ppq.max(1) as f64
    }

    pub fn tempo_at(&self, s: f64) -> f64 {
        let mut t = self.tempo_map[0].2;
        for m in &self.tempo_map {
            if m.1 <= s {
                t = m.2;
            }
        }
        60_000_000.0 / t as f64
    }
}

// ---------------------------------------------------------------------------
// Bearbeiten (Spureditor)
// ---------------------------------------------------------------------------

impl Song {
    /// Neues, leeres Lied zum Komponieren: eine Spur mit Titel, 4/4-Takt und 120 BPM,
    /// 480 Ticks je Viertel
    pub fn new_empty(title: &str) -> Song {
        let ev = |data| TEvent { tick: 0, data };
        let conductor = Track {
            events: vec![
                ev(EvData::Meta(3, encode_text(title).into())),
                ev(EvData::Meta(0x58, vec![4, 2, 24, 8].into())),
                ev(EvData::Meta(0x51, vec![0x07, 0xA1, 0x20].into())),
                ev(EvData::Meta(0x2F, Vec::new().into())),
            ],
        };
        Song {
            path: None,
            format: 1,
            division: Division::Ppq(480),
            tracks: vec![conductor],
            kind: tf!("Standard-MIDI Typ {}", 1),
            converted: false,
        }
    }
}

/// Text für Metaereignisse: Latin-1, wenn möglich (das lesen alle Programme), sonst UTF-8
pub fn encode_text(s: &str) -> Vec<u8> {
    if s.chars().all(|c| (c as u32) < 256) {
        s.chars().map(|c| c as u8).collect()
    } else {
        s.as_bytes().to_vec()
    }
}

impl Song {
    pub fn set_track_name(&mut self, t: usize, name: &str) {
        let Some(tr) = self.tracks.get_mut(t) else { return };
        let data = encode_text(name);
        if let Some(e) = tr.events.iter_mut().find(|e| matches!(e.data, EvData::Meta(3, _))) {
            e.data = EvData::Meta(3, data.into());
        } else {
            tr.events.insert(0, TEvent { tick: 0, data: EvData::Meta(3, data.into()) });
        }
    }

    /// Alle Kanalnachrichten einer Spur auf einen Kanal legen
    pub fn set_track_channel(&mut self, t: usize, ch: u8) {
        let Some(tr) = self.tracks.get_mut(t) else { return };
        for e in &mut tr.events {
            if let EvData::Midi(d, _) = &mut e.data {
                d[0] = (d[0] & 0xF0) | (ch & 0x0F);
            }
        }
    }

    /// Bank und Instrument festlegen. Jeder Programmwechsel der Spur bekommt die Bankwahl davor;
    /// mit `Some(p)` werden außerdem alle Programmwechsel auf `p` gesetzt, mit `None` behalten
    /// sie ihr Instrument (Instrumentwechsel mitten im Stück bleiben erhalten).
    pub fn set_track_program(&mut self, t: usize, msb: u8, lsb: u8, program: Option<u8>) {
        let Some(tr) = self.tracks.get_mut(t) else { return };
        let ch = tr
            .events
            .iter()
            .find_map(|e| match &e.data {
                EvData::Midi(d, _) => Some(d[0] & 0x0F),
                _ => None,
            })
            .unwrap_or(0);
        // Bankwahl entfernen, die zu Programmwechseln gehört
        tr.events.retain(|e| !matches!(&e.data, EvData::Midi(d, _) if d[0] & 0xF0 == 0xB0 && (d[1] == 0 || d[1] == 32)));
        let mut found = false;
        let mut i = 0;
        while i < tr.events.len() {
            if let EvData::Midi(d, _) = &tr.events[i].data {
                if d[0] & 0xF0 == 0xC0 {
                    let c = d[0] & 0x0F;
                    let p = program.unwrap_or(d[1]);
                    let tick = tr.events[i].tick;
                    tr.events[i].data = EvData::Midi([0xC0 | c, p & 0x7F, 0], 1);
                    tr.events.insert(i, TEvent { tick, data: EvData::Midi([0xB0 | c, 32, lsb & 0x7F], 2) });
                    tr.events.insert(i, TEvent { tick, data: EvData::Midi([0xB0 | c, 0, msb & 0x7F], 2) });
                    i += 3;
                    found = true;
                    continue;
                }
            }
            i += 1;
        }
        if !found {
            let tick = tr
                .events
                .iter()
                .filter(|e| matches!(&e.data, EvData::Midi(d, _) if d[0] & 0xF0 == 0x90))
                .map(|e| e.tick)
                .min()
                .unwrap_or(0);
            let pos = tr.events.iter().position(|e| e.tick >= tick).unwrap_or(tr.events.len());
            let p = program.unwrap_or(0);
            tr.events.insert(pos, TEvent { tick, data: EvData::Midi([0xC0 | ch, p & 0x7F, 0], 1) });
            tr.events.insert(pos, TEvent { tick, data: EvData::Midi([0xB0 | ch, 32, lsb & 0x7F], 2) });
            tr.events.insert(pos, TEvent { tick, data: EvData::Midi([0xB0 | ch, 0, msb & 0x7F], 2) });
        }
    }

    /// Ersten Wert eines Reglers setzen (oder am Anfang einfügen)
    pub fn set_track_initial_cc(&mut self, t: usize, cc: u8, value: u8) {
        let Some(tr) = self.tracks.get_mut(t) else { return };
        let ch = tr
            .events
            .iter()
            .find_map(|e| match &e.data {
                EvData::Midi(d, _) => Some(d[0] & 0x0F),
                _ => None,
            })
            .unwrap_or(0);
        let first_note = tr
            .events
            .iter()
            .filter(|e| matches!(&e.data, EvData::Midi(d, _) if d[0] & 0xF0 == 0x90))
            .map(|e| e.tick)
            .min()
            .unwrap_or(0);
        if let Some(e) = tr
            .events
            .iter_mut()
            .find(|e| e.tick <= first_note && matches!(&e.data, EvData::Midi(d, _) if d[0] & 0xF0 == 0xB0 && d[1] == cc))
        {
            if let EvData::Midi(d, _) = &mut e.data {
                d[2] = value & 0x7F;
            }
        } else {
            // Nach den übrigen Anfangsereignissen, aber vor der ersten Note
            let pos = tr
                .events
                .iter()
                .position(|e| {
                    e.tick > 0 || matches!(&e.data, EvData::Midi(d, _) if d[0] & 0xF0 == 0x90) || matches!(e.data, EvData::Meta(0x2F, _))
                })
                .unwrap_or(tr.events.len());
            tr.events.insert(pos, TEvent { tick: 0, data: EvData::Midi([0xB0 | ch, cc, value & 0x7F], 2) });
        }
    }

    /// Noten transponieren (Schlagzeugkanal 10 bleibt unverändert)
    pub fn transpose_track(&mut self, t: usize, semis: i32) {
        let Some(tr) = self.tracks.get_mut(t) else { return };
        for e in &mut tr.events {
            if let EvData::Midi(d, _) = &mut e.data {
                if matches!(d[0] & 0xF0, 0x80 | 0x90 | 0xA0) && d[0] & 0x0F != 9 {
                    d[1] = (d[1] as i32 + semis).clamp(0, 127) as u8;
                }
            }
        }
    }

    /// Anschlagsstärken skalieren (Prozent)
    pub fn scale_velocity(&mut self, t: usize, percent: u32) {
        let Some(tr) = self.tracks.get_mut(t) else { return };
        for e in &mut tr.events {
            if let EvData::Midi(d, _) = &mut e.data {
                if d[0] & 0xF0 == 0x90 && d[2] > 0 {
                    d[2] = ((d[2] as u32 * percent + 50) / 100).clamp(1, 127) as u8;
                }
            }
        }
    }

    /// Alle Tempoangaben mit `factor` multiplizieren (2.0 = doppelt so schnell)
    pub fn scale_tempo(&mut self, factor: f64) {
        let mut has = false;
        for tr in &mut self.tracks {
            for e in &mut tr.events {
                if let EvData::Meta(0x51, d) = &mut e.data {
                    if d.len() >= 3 {
                        has = true;
                        let t = ((d[0] as u32) << 16) | ((d[1] as u32) << 8) | d[2] as u32;
                        let nt = ((t as f64 / factor).round() as u32).clamp(1, 0xFF_FFFF);
                        d[0] = (nt >> 16) as u8;
                        d[1] = (nt >> 8) as u8;
                        d[2] = nt as u8;
                    }
                }
            }
        }
        if !has {
            let nt = ((500_000.0 / factor).round() as u32).clamp(1, 0xFF_FFFF);
            if let Some(tr) = self.tracks.first_mut() {
                tr.events.insert(0, TEvent { tick: 0, data: EvData::Meta(0x51, vec![(nt >> 16) as u8, (nt >> 8) as u8, nt as u8].into()) });
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Beschreibung von Ereignissen (für die Ereignisliste)
// ---------------------------------------------------------------------------

pub const NOTE_NAMES: [&str; 12] = ["C", "Cis", "D", "Dis", "E", "F", "Fis", "G", "Gis", "A", "B", "H"];

pub fn note_name(k: u8) -> String {
    const EN: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
    let names = if crate::i18n::en() { &EN } else { &NOTE_NAMES };
    format!("{}{}", names[(k % 12) as usize], k as i32 / 12 - 1)
}

pub fn cc_name(cc: u8) -> &'static str {
    crate::i18n::t(match cc {
        0 => tl!("Bank MSB"),
        1 => tl!("Modulation"),
        2 => tl!("Atem"),
        4 => tl!("Fußregler"),
        5 => tl!("Portamento-Zeit"),
        6 => tl!("Dateneingabe"),
        7 => tl!("Lautstärke"),
        8 => tl!("Balance"),
        10 => tl!("Panorama"),
        11 => tl!("Ausdruck"),
        32 => tl!("Bank LSB"),
        38 => tl!("Dateneingabe LSB"),
        64 => tl!("Sustain"),
        65 => tl!("Portamento"),
        66 => tl!("Sostenuto"),
        67 => tl!("Leisepedal"),
        68 => tl!("Legato"),
        71 => tl!("Resonanz"),
        72 => tl!("Ausklingzeit"),
        73 => tl!("Anschwellzeit"),
        74 => tl!("Brillanz"),
        75 => tl!("Abklingzeit"),
        76 => tl!("Vibrato-Rate"),
        77 => tl!("Vibrato-Tiefe"),
        78 => tl!("Vibrato-Verzögerung"),
        84 => tl!("Portamento-Steuerung"),
        91 => tl!("Hall"),
        92 => tl!("Tremolo"),
        93 => tl!("Chorus"),
        94 => tl!("Delay/Celeste"),
        95 => tl!("Phaser"),
        98 => tl!("NRPN LSB"),
        99 => tl!("NRPN MSB"),
        100 => tl!("RPN LSB"),
        101 => tl!("RPN MSB"),
        120 => tl!("Alle Klänge aus"),
        121 => tl!("Regler zurücksetzen"),
        123 => tl!("Alle Noten aus"),
        _ => tl!("Regler"),
    })
}

pub fn meta_name(k: u8) -> &'static str {
    crate::i18n::t(match k {
        0 => tl!("Sequenznummer"),
        1 => tl!("Text"),
        2 => tl!("Copyright"),
        3 => tl!("Spurname"),
        4 => tl!("Instrumentname"),
        5 => tl!("Liedtext"),
        6 => tl!("Marker"),
        7 => tl!("Cue-Punkt"),
        0x20 => tl!("MIDI-Kanal"),
        0x21 => tl!("MIDI-Port"),
        0x51 => tl!("Tempo"),
        0x54 => tl!("SMPTE-Offset"),
        0x58 => tl!("Taktart"),
        0x59 => tl!("Tonart"),
        0x7F => tl!("Herstellerspezifisch"),
        _ => tl!("Meta"),
    })
}

/// Tonart aus Vorzeichenzahl (−7 bis 7) und Dur/Moll, deutsch (oder englisch) benannt
pub fn key_signature(sf: i8, minor: bool) -> String {
    const MAJOR: [&str; 15] = ["Ces", "Ges", "Des", "As", "Es", "B", "F", "C", "G", "D", "A", "E", "H", "Fis", "Cis"];
    const MINOR: [&str; 15] = ["as", "es", "b", "f", "c", "g", "d", "a", "e", "h", "fis", "cis", "gis", "dis", "ais"];
    const MAJOR_EN: [&str; 15] = ["C♭", "G♭", "D♭", "A♭", "E♭", "B♭", "F", "C", "G", "D", "A", "E", "B", "F♯", "C♯"];
    const MINOR_EN: [&str; 15] = ["A♭", "E♭", "B♭", "F", "C", "G", "D", "A", "E", "B", "F♯", "C♯", "G♯", "D♯", "A♯"];
    let i = (sf.clamp(-7, 7) + 7) as usize;
    let name = if crate::i18n::en() {
        if minor { format!("{} minor", MINOR_EN[i]) } else { format!("{} major", MAJOR_EN[i]) }
    } else if minor {
        format!("{}-Moll", MINOR[i])
    } else {
        format!("{}-Dur", MAJOR[i])
    };
    let acc = match sf {
        0 => crate::i18n::t("keine Vorzeichen").to_string(),
        1 => crate::i18n::t("1 Kreuz").to_string(),
        -1 => crate::i18n::t("1 B").to_string(),
        n if n > 0 => tf!("{} Kreuze", n),
        n => tf!("{} B", -n),
    };
    format!("{name} ({acc})")
}

/// (Typ, Kanal, Beschreibung); `drum`: der Kanal spielt hier Schlagzeug
pub fn describe(e: &EvData, drum: bool) -> (String, String, String) {
    use crate::i18n::t;
    match e {
        EvData::Midi(d, _) => {
            let ch = format!("{}", (d[0] & 0x0F) + 1);
            match d[0] & 0xF0 {
                0x80 => (t("Note aus").into(), ch, tf!("{} ({}), Anschlag {}", note_name(d[1]), d[1], d[2])),
                0x90 if d[2] == 0 => (t("Note aus").into(), ch, tf!("{} ({}), Anschlag 0", note_name(d[1]), d[1])),
                0x90 => (t("Note an").into(), ch, tf!("{} ({}), Anschlag {}", note_name(d[1]), d[1], d[2])),
                0xA0 => (t("Tastendruck").into(), ch, tf!("{} ({}), Wert {}", note_name(d[1]), d[1], d[2])),
                0xB0 => (t("Regler").into(), ch, tf!("{} (CC {}), Wert {}", cc_name(d[1]), d[1], d[2])),
                0xC0 => (t("Programm").into(), ch, crate::gm::label(d[1], drum)),
                0xD0 => (t("Kanaldruck").into(), ch, tf!("Wert {}", d[1])),
                0xE0 => {
                    let v = (((d[2] as i32) << 7) | d[1] as i32) - 8192;
                    (t("Pitchbend").into(), ch, format!("{v:+}"))
                }
                _ => ("?".into(), ch, String::new()),
            }
        }
        EvData::SysEx(d) => (
            "SysEx".into(),
            String::new(),
            d.iter().take(24).map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" ") + if d.len() > 24 { " …" } else { "" },
        ),
        EvData::Escape(d) => ("Escape".into(), String::new(), tf!("{} Bytes", d.len())),
        EvData::Meta(k, d) => {
            let text = match k {
                1..=7 => decode_text(d),
                0x51 if d.len() >= 3 => {
                    let us = ((d[0] as u32) << 16) | ((d[1] as u32) << 8) | d[2] as u32;
                    let bpm = format!("{:.2}", 60_000_000.0 / us.max(1) as f64);
                    let bpm = bpm.trim_end_matches('0').trim_end_matches('.').to_string();
                    tf!("{} Schläge pro Minute", crate::i18n::dec(bpm))
                }
                0x58 if d.len() >= 2 => format!("{}/{}", d[0], 1u32 << d[1].min(6)),
                0x59 if d.len() >= 2 => key_signature(d[0] as i8, d[1] != 0),
                _ => tf!("{} Bytes", d.len()),
            };
            (meta_name(*k).into(), String::new(), text)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use EvData::*;

    #[test]
    fn instrument_and_placeholder_names_are_no_titles() {
        for s in ["Grand Piano", "Acoustic Grand Piano", "Track 1", "Untitled", "Piano RH", "Tempo Track", "Spur 3", "Drums"] {
            assert!(generic_name(s), "{s}");
        }
        for s in ["Für Elise", "Piano Man", "Moonlight Sonata", "Rush E", "Bohemian Rhapsody"] {
            assert!(!generic_name(s), "{s}");
        }
    }

    fn ev(tick: u64, data: EvData) -> TEvent {
        TEvent { tick, data }
    }

    /// Ereignisse ohne Spurende, nach Tick stabil sortiert (so, wie sie gespeichert werden)
    fn strip(t: &Track) -> Vec<(u64, EvData)> {
        let mut v: Vec<(u64, EvData)> =
            t.events.iter().filter(|e| !matches!(e.data, Meta(0x2F, _))).map(|e| (e.tick, e.data.clone())).collect();
        v.sort_by_key(|e| e.0);
        v
    }

    fn sample() -> Song {
        Song {
            path: None,
            format: 1,
            division: Division::Ppq(480),
            kind: String::new(),
            converted: false,
            tracks: vec![
                Track {
                    events: vec![
                        ev(0, Meta(3, b"Dirigent".to_vec().into())),
                        ev(0, Meta(0x51, vec![0x07, 0xA1, 0x20].into())),
                        ev(0, Meta(0x58, vec![3, 2, 24, 8].into())),
                        ev(0, Meta(0x59, vec![0xFD, 0].into())),
                        ev(1920, Meta(0x51, vec![0x06, 0x1A, 0x80].into())),
                        ev(3840, Meta(0x2F, vec![].into())),
                    ],
                },
                Track {
                    events: vec![
                        ev(0, Meta(3, encode_text("Klavier Ä").into())),
                        ev(0, Midi([0xB0, 7, 100], 2)),
                        ev(0, Midi([0xC0, 5, 0], 1)),
                        ev(0, Midi([0x90, 60, 100], 2)),
                        ev(240, Midi([0x90, 60, 0], 2)),
                        ev(240, Midi([0xE0, 0, 0x40], 2)),
                        ev(480, Midi([0xD0, 30, 0], 1)),
                        ev(480, Midi([0xA0, 61, 20], 2)),
                        ev(480, SysEx(vec![0xF0, 0x7E, 0x7F, 0x09, 0x01, 0xF7].into())),
                        ev(500, Meta(5, encode_text("lä").into())),
                        ev(960, Midi([0xC0, 40, 0], 1)),
                        ev(960, Midi([0x90, 64, 90], 2)),
                        // großer Abstand (mehrere VLQ-Bytes)
                        ev(2_000_000, Midi([0x80, 64, 64], 2)),
                    ],
                },
                Track {
                    events: vec![
                        ev(0, Midi([0x99, 36, 120], 2)),
                        ev(10, Midi([0x89, 36, 0], 2)),
                        ev(10, Midi([0x99, 38, 1], 2)),
                        ev(20, Midi([0x89, 38, 0], 2)),
                    ],
                },
            ],
        }
    }

    #[test]
    fn save_and_load_keep_every_event() {
        let s = sample();
        let bytes = s.to_smf();
        let r = Song::parse(&bytes).expect("Gespeicherte Datei muss lesbar sein");
        assert_eq!(r.format, 1);
        assert_eq!(r.division, s.division);
        assert_eq!(r.tracks.len(), s.tracks.len());
        for (a, b) in s.tracks.iter().zip(&r.tracks) {
            assert_eq!(strip(a), strip(b));
        }
        // Spurlänge (Spurende) bleibt erhalten
        let end = |t: &Track| t.events.iter().map(|e| e.tick).max().unwrap_or(0);
        assert_eq!(end(&r.tracks[0]), 3840);
        // zweimal speichern ergibt dieselben Bytes
        assert_eq!(r.to_smf(), bytes);
    }

    #[test]
    fn duration_includes_trailing_rest() {
        let s = Song {
            path: None,
            format: 0,
            division: Division::Ppq(480),
            kind: String::new(),
            converted: false,
            tracks: vec![Track {
                events: vec![
                    ev(0, Midi([0x90, 60, 100], 2)),
                    ev(480, Midi([0x80, 60, 0], 2)),
                    ev(1920, Meta(0x2F, vec![].into())),
                ],
            }],
        };
        let r = Song::parse(&s.to_smf()).unwrap();
        assert!((Timeline::build(&r).duration - 2.0).abs() < 1e-9, "4 Viertel bei 120 BPM");
        assert_eq!(r.track_stats(0).events, 2, "Spurende zählt nicht als Ereignis");
    }

    #[test]
    fn smpte_division_survives() {
        let mut s = sample();
        s.division = Division::Smpte(25, 40);
        let r = Song::parse(&s.to_smf()).unwrap();
        assert_eq!(r.division, Division::Smpte(25, 40));
    }

    #[test]
    fn text_encoding() {
        assert_eq!(encode_text("Ä"), vec![0xC4]);
        assert_eq!(decode_text(&encode_text("Grüße")), "Grüße");
        assert_eq!(decode_text(&encode_text("日本")), "日本");
        assert_eq!(decode_text(b"abc\0\0"), "abc");
    }

    fn programs(t: &Track) -> Vec<(u64, u8)> {
        t.events
            .iter()
            .filter_map(|e| match &e.data {
                Midi(d, _) if d[0] & 0xF0 == 0xC0 => Some((e.tick, d[1])),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn bank_change_keeps_instrument_changes() {
        let mut s = sample();
        s.set_track_program(1, 8, 0, None);
        assert_eq!(programs(&s.tracks[1]), vec![(0, 5), (960, 40)]);
        // vor jedem Programmwechsel steht die Bankwahl
        let ev = &s.tracks[1].events;
        for (i, e) in ev.iter().enumerate() {
            if matches!(&e.data, Midi(d, _) if d[0] & 0xF0 == 0xC0) {
                assert_eq!(ev[i - 2].data, Midi([0xB0, 0, 8], 2));
                assert_eq!(ev[i - 1].data, Midi([0xB0, 32, 0], 2));
                assert_eq!(ev[i - 1].tick, e.tick);
            }
        }
        s.set_track_program(1, 0, 0, Some(10));
        assert_eq!(programs(&s.tracks[1]), vec![(0, 10), (960, 10)]);
        // Bankwahl nicht doppelt
        let banks = s.tracks[1].events.iter().filter(|e| matches!(&e.data, Midi(d, _) if d[0] & 0xF0 == 0xB0 && d[1] == 0)).count();
        assert_eq!(banks, 2);
        // Spur ohne Programmwechsel: wird vor der ersten Note eingefügt
        s.set_track_program(2, 0, 0, Some(3));
        assert_eq!(programs(&s.tracks[2]), vec![(0, 3)]);
    }

    #[test]
    fn velocity_never_becomes_note_off() {
        let mut s = sample();
        s.scale_velocity(2, 10);
        let vels: Vec<u8> = s.tracks[2]
            .events
            .iter()
            .filter_map(|e| match &e.data {
                Midi(d, _) if d[0] & 0xF0 == 0x90 => Some(d[2]),
                _ => None,
            })
            .collect();
        assert_eq!(vels, vec![12, 1]);
        s.scale_velocity(1, 300);
        assert!(s.tracks[1].events.iter().any(|e| e.data == Midi([0x90, 60, 127], 2)));
        // Note-On mit Anschlag 0 (= Note-Off) bleibt unverändert
        assert!(s.tracks[1].events.iter().any(|e| e.data == Midi([0x90, 60, 0], 2)));
    }

    #[test]
    fn transpose_skips_drums_and_clamps() {
        let mut s = sample();
        s.transpose_track(2, 5);
        assert_eq!(s.tracks[2].events[0].data, Midi([0x99, 36, 120], 2));
        s.transpose_track(1, 100);
        assert!(s.tracks[1].events.iter().any(|e| e.data == Midi([0x90, 127, 100], 2)));
        assert!(s.tracks[1].events.iter().any(|e| e.data == Midi([0x80, 127, 64], 2)));
    }

    #[test]
    fn initial_cc_goes_before_first_note() {
        let mut s = sample();
        s.set_track_initial_cc(2, 10, 30);
        assert_eq!(s.tracks[2].events[0].data, Midi([0xB9, 10, 30], 2));
        // vorhandener Anfangswert wird ersetzt, nicht verdoppelt
        s.set_track_initial_cc(1, 7, 90);
        let n = s.tracks[1].events.iter().filter(|e| matches!(&e.data, Midi(d, _) if d[0] & 0xF0 == 0xB0 && d[1] == 7)).count();
        assert_eq!(n, 1);
        assert!(s.tracks[1].events.iter().any(|e| e.data == Midi([0xB0, 7, 90], 2)));
    }

    #[test]
    fn tempo_scaling() {
        let mut s = sample();
        s.scale_tempo(2.0);
        assert_eq!(s.tracks[0].events[1].data, Meta(0x51, vec![0x03, 0xD0, 0x90].into()));
        let tl = Timeline::build(&s);
        assert!((tl.tick_to_secs(480) - 0.25).abs() < 1e-9);
    }

    #[test]
    fn parts_follow_the_synth() {
        let song = |first: Vec<TEvent>, ch: u8| {
            let mut s = sample();
            let ev = |tick, data| TEvent { tick, data };
            s.tracks = vec![
                Track { events: first },
                Track { events: vec![ev(0, Midi([0xC0 | ch, 0, 0], 1)), ev(480, Midi([0x90 | ch, 36, 100], 2))] },
            ];
            s
        };
        let part = |s: &Song| s.track_stats(1).part(&Timeline::build(s).parts).unwrap().2;
        let sys = |d: &[u8]| vec![TEvent { tick: 0, data: EvData::SysEx(d.to_vec().into()) }];
        // Kanal 10: Programm 0 ist das Standard Kit, nicht das Klavier
        let p = part(&song(vec![], 9));
        assert_eq!((p.drum, crate::gm::label(p.program, p.drum).as_str()), (true, "1 Standard Kit"));
        let p = part(&song(vec![], 0));
        assert_eq!(crate::gm::label(p.program, p.drum), "1 Acoustic Grand Piano");
        // GS: Part 11 wird Schlagzeug, Part 10 melodisch
        assert!(part(&song(sys(&[0xF0, 0x41, 0x10, 0x42, 0x12, 0x40, 0x1A, 0x15, 0x02, 0x0F, 0xF7]), 10)).drum);
        assert!(!part(&song(sys(&[0xF0, 0x41, 0x10, 0x42, 0x12, 0x40, 0x10, 0x15, 0x00, 0x1B, 0xF7]), 9)).drum);
        // XG: Bank 127 macht jeden Kanal zum Schlagzeug, Bank 0 Kanal 10 melodisch
        let xg = [0xF0, 0x43, 0x10, 0x4C, 0x00, 0x00, 0x7E, 0x00, 0xF7];
        let p = part(&song(sys(&xg), 9));
        assert_eq!((p.drum, p.msb), (true, 127));
        let mut s = song(sys(&xg), 4);
        s.tracks[1].events.insert(0, TEvent { tick: 0, data: Midi([0xB4, 0, 127], 2) });
        assert!(part(&s).drum);
        let mut s = song(sys(&xg), 9);
        s.tracks[1].events.insert(0, TEvent { tick: 0, data: Midi([0xB9, 0, 0], 2) });
        assert!(!part(&s).drum);
        // Programmwechsel in einer anderen Spur gelten auch
        let mut s = song(vec![TEvent { tick: 10, data: Midi([0xC9, 25, 0], 1) }], 9);
        s.tracks[1].events.remove(0);
        assert_eq!(part(&s).program, 25);
        assert_eq!(s.track_stats(1).program, None);
    }

    #[test]
    fn key_signatures() {
        assert_eq!(key_signature(0, false), "C-Dur (keine Vorzeichen)");
        assert_eq!(key_signature(-3, false), "Es-Dur (3 B)");
        assert_eq!(key_signature(2, true), "h-Moll (2 Kreuze)");
        assert_eq!(key_signature(-1, true), "d-Moll (1 B)");
        assert_eq!(key_signature(7, false), "Cis-Dur (7 Kreuze)");
    }

    /// Alle MIDI-Dateien in MIDISTUDIO_TEST_DIR (rekursiv, mehrere Ordner mit „;“) im Speicher
    /// laden, speichern, wieder laden und vergleichen. Schreibt nichts auf die Platte.
    #[test]
    fn real_files_roundtrip() {
        let Some(dir) = std::env::var_os("MIDISTUDIO_TEST_DIR") else { return };
        fn walk(p: &Path, out: &mut Vec<PathBuf>) {
            if let Ok(rd) = std::fs::read_dir(p) {
                for e in rd.flatten() {
                    let p = e.path();
                    if p.is_dir() {
                        walk(&p, out);
                    } else if is_midi_file(&p) {
                        out.push(p);
                    }
                }
            }
        }
        let mut files = Vec::new();
        for d in dir.to_string_lossy().split(';').filter(|d| !d.is_empty()) {
            walk(Path::new(d), &mut files);
        }
        let (mut ok, mut unreadable) = (0, 0);
        for f in &files {
            let Ok(s) = Song::load(f) else {
                unreadable += 1;
                continue;
            };
            let bytes = s.to_smf();
            let r = Song::parse(&bytes).unwrap_or_else(|e| panic!("{}: gespeicherte Datei unlesbar: {e}", f.display()));
            assert_eq!(r.tracks.len(), s.tracks.len(), "{}", f.display());
            assert_eq!(r.division, s.division, "{}", f.display());
            for (i, (a, b)) in s.tracks.iter().zip(&r.tracks).enumerate() {
                assert_eq!(strip(a), strip(b), "{} Spur {}", f.display(), i + 1);
            }
            assert_eq!(r.to_smf(), bytes, "{}", f.display());
            let (ta, tb) = (Timeline::build(&s), Timeline::build(&r));
            assert!((ta.duration - tb.duration).abs() < 1e-6, "{}", f.display());
            // Zur Beobachtung: wie weit das Spurende hinter dem letzten Ereignis liegt
            let last = ta.events.last().map_or(0.0, |e| e.time);
            if ta.duration - last > 5.0 {
                println!("Pause am Ende {:.1} s: {}", ta.duration - last, f.display());
            }
            ok += 1;
        }
        println!("Rundreise: {ok} Dateien unverändert, {unreadable} nicht lesbar, {} gefunden", files.len());
    }

    /// Black-MIDI-Lieder haben Millionen Ereignisse: jedes Byte mehr kostet dort Megabytes
    #[test]
    fn events_stay_small() {
        assert_eq!(std::mem::size_of::<TEvent>(), 24);
        assert_eq!(std::mem::size_of::<TlEvent>(), 16);
    }

    /// Gleichzeitige Ereignisse: erst nach Spur, dann in der Reihenfolge der Datei, samt SysEx und Text
    #[test]
    fn timeline_keeps_order_text_and_sysex() {
        let ev = |tick, data| TEvent { tick, data };
        let note = |k| EvData::Midi([0x90, k, 100], 2);
        let mut s = Song::new_empty("Test");
        s.tracks = vec![
            Track { events: vec![ev(0, note(1)), ev(480, note(2)), ev(480, EvData::Meta(5, b"La".to_vec().into())), ev(480, note(3))] },
            Track { events: vec![ev(0, EvData::SysEx(vec![0xF0, 1, 0xF7].into())), ev(0, note(4)), ev(480, EvData::Meta(5, b"Le".to_vec().into())), ev(480, EvData::SysEx(vec![0xF0, 2, 0xF7].into()))] },
        ];
        let tl = Timeline::build(&s);
        let got: Vec<String> = tl
            .events
            .iter()
            .map(|e| match e.kind {
                TlKind::Short(d, _) => format!("{} {:.1} {}", e.track, e.time, d[1]),
                TlKind::SysEx(i) => format!("{} {:.1} x{}", e.track, e.time, tl.sysex(i)[1]),
                TlKind::Lyric(i) => format!("{} {:.1} {}", e.track, e.time, tl.lyric(i)),
                TlKind::Tempo => "Tempo".into(),
            })
            .collect();
        assert_eq!(got, ["0 0.0 1", "1 0.0 x1", "1 0.0 4", "0 0.5 2", "0 0.5 La", "0 0.5 3", "1 0.5 Le", "1 0.5 x2"]);
    }
}
