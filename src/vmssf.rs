//! SoundFont-Listen im Format von VirtualMIDISynth (.vmssf) bzw. dessen
//! Konfigurationsdatei lesen und schreiben.
//!
//! ```text
//! [SoundFonts]
//! sf1=E:\soundfonts\Basis.sf2
//! sf1.enabled=1
//! sf1.preload=0
//! sf1.xgdrums=1
//! sf1.volume=85
//! ```
//! Relative Pfade gelten relativ zur .vmssf-Datei. Reihenfolge: sf1 zuerst, spätere
//! Einträge haben Vorrang.

use crate::synth::fontset::{SoundFontEntry, MAX_FONTS};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub fn read(path: &Path) -> Result<Vec<SoundFontEntry>, String> {
    let bytes = std::fs::read(path).map_err(|e| tf!("Datei kann nicht gelesen werden: {}", e))?;
    let text = decode(&bytes);
    let base = path.parent().unwrap_or(Path::new("."));
    parse(&text, base)
}

/// UTF-16 (mit BOM), UTF-8 oder ANSI
fn decode(b: &[u8]) -> String {
    if b.len() >= 2 && b[0] == 0xFF && b[1] == 0xFE {
        let v: Vec<u16> = b[2..].as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        return String::from_utf16_lossy(&v);
    }
    let b = b.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(b);
    match std::str::from_utf8(b) {
        Ok(s) => s.to_string(),
        // Windows-1252 näherungsweise als Latin-1
        Err(_) => b.iter().map(|&c| c as char).collect(),
    }
}

pub fn parse(text: &str, base: &Path) -> Result<Vec<SoundFontEntry>, String> {
    let mut in_section = false;
    let mut found_section = false;
    let mut items: BTreeMap<u32, (Option<String>, BTreeMap<String, String>)> = BTreeMap::new();
    for line in text.lines() {
        let l = line.trim();
        if l.is_empty() || l.starts_with(';') || l.starts_with('#') {
            continue;
        }
        if l.starts_with('[') {
            in_section = l.eq_ignore_ascii_case("[SoundFonts]");
            found_section |= in_section;
            continue;
        }
        if !in_section {
            continue;
        }
        let Some((k, v)) = l.split_once('=') else { continue };
        let k = k.trim().to_lowercase();
        let v = v.trim().to_string();
        let Some(rest) = k.strip_prefix("sf") else { continue };
        let (num, key) = match rest.split_once('.') {
            Some((n, key)) => (n, Some(key.to_string())),
            None => (rest, None),
        };
        let Ok(n) = num.parse::<u32>() else { continue };
        let e = items.entry(n).or_default();
        match key {
            None => e.0 = Some(v),
            Some(key) => {
                e.1.insert(key, v);
            }
        }
    }
    if !found_section {
        return Err(crate::i18n::t("Die Datei enthält keinen Abschnitt [SoundFonts]").into());
    }
    let mut out = Vec::new();
    for (_, (path, keys)) in items {
        let Some(p) = path.filter(|p| !p.is_empty()) else { continue };
        let pb = PathBuf::from(&p);
        let path = if pb.is_absolute() { pb } else { base.join(pb) };
        let mut e = SoundFontEntry::new(path);
        for (k, v) in keys {
            let on = v.trim() != "0" && !v.trim().eq_ignore_ascii_case("false");
            match k.as_str() {
                "enabled" => e.enabled = on,
                "preload" => e.preload = on,
                "xgdrums" => e.xgdrums = on,
                "volume" => e.volume = v.trim().parse().unwrap_or(100),
                "bank" => e.bank = Some(v),
                "preset" => e.preset = Some(v),
                _ => {
                    e.extra.insert(k, v);
                }
            }
        }
        out.push(e);
        if out.len() >= MAX_FONTS {
            break;
        }
    }
    Ok(out)
}

pub fn write(path: &Path, entries: &[SoundFontEntry]) -> Result<(), String> {
    let mut s = String::from("[SoundFonts]\r\n");
    for (i, e) in entries.iter().enumerate() {
        let n = i + 1;
        let p = std::path::absolute(&e.path).unwrap_or_else(|_| e.path.clone());
        s += &format!("sf{n}={}\r\n", p.display());
        // VirtualMIDISynth selbst schreibt kein „enabled“; nur abgeschaltete Einträge vermerken
        if !e.enabled {
            s += &format!("sf{n}.enabled=0\r\n");
        }
        s += &format!("sf{n}.preload={}\r\n", e.preload as u8);
        if e.xgdrums {
            s += &format!("sf{n}.xgdrums=1\r\n");
        }
        if e.volume != 100 {
            s += &format!("sf{n}.volume={}\r\n", e.volume);
        }
        if let Some(b) = &e.bank {
            s += &format!("sf{n}.bank={b}\r\n");
        }
        if let Some(p) = &e.preset {
            s += &format!("sf{n}.preset={p}\r\n");
        }
        for (k, v) in &e.extra {
            s += &format!("sf{n}.{k}={v}\r\n");
        }
    }
    std::fs::write(path, encode(&s)).map_err(|e| tf!("Speichern fehlgeschlagen: {}", e))
}

/// Wie klassische INI-Dateien: ANSI (Latin-1), wenn möglich, sonst UTF-16 mit BOM
fn encode(s: &str) -> Vec<u8> {
    if s.chars().all(|c| (c as u32) < 256) {
        s.chars().map(|c| c as u8).collect()
    } else {
        let mut out = vec![0xFF, 0xFE];
        for u in s.encode_utf16() {
            out.extend_from_slice(&u.to_le_bytes());
        }
        out
    }
}

/// Konfigurationsdatei einer installierten VirtualMIDISynth-Version, falls vorhanden
pub fn installed_config() -> Option<PathBuf> {
    let mut c = Vec::new();
    if let Some(a) = std::env::var_os("APPDATA") {
        c.push(PathBuf::from(a).join("VirtualMIDISynth").join("VirtualMIDISynth.conf"));
    }
    for pf in ["ProgramFiles", "ProgramFiles(x86)"] {
        if let Some(p) = std::env::var_os(pf) {
            c.push(PathBuf::from(p).join("VirtualMIDISynth").join("VirtualMIDISynth.conf"));
        }
    }
    c.into_iter().find(|p| p.exists())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "; Kommentar\r\n[General]\r\nVersion=2.13.9\r\n[SoundFonts]\r\nsf1=C:\\SF\\Basis XG.sf2\r\nsf1.preload=1\r\nsf1.xgdrums=1\r\n\
sf2=Sax.sf2\r\nsf2.preload=0\r\nsf2.volume=85\r\nsf2.custom=7\r\nsf10=C:\\SF\\Zehn.sfz\r\nsf3=\r\n[Mixer]\r\nsf4=C:\\falsch.sf2\r\n";

    #[test]
    fn parses_virtualmidisynth_list() {
        let l = parse(SAMPLE, Path::new("D:\\Listen")).unwrap();
        assert_eq!(l.len(), 3, "leerer Eintrag und Einträge anderer Abschnitte werden übergangen");
        assert_eq!(l[0].path, PathBuf::from("C:\\SF\\Basis XG.sf2"));
        assert!(l[0].enabled && l[0].preload && l[0].xgdrums);
        assert_eq!(l[1].path, PathBuf::from("D:\\Listen\\Sax.sf2"), "relativ zur Liste");
        assert_eq!(l[1].volume, 85);
        assert_eq!(l[1].extra.get("custom").map(String::as_str), Some("7"));
        assert_eq!(l[2].file_name(), "Zehn.sfz", "sf10 kommt nach sf2 (numerisch sortiert)");
        assert!(parse("[Andere]\r\nsf1=x.sf2", Path::new(".")).is_err());
    }

    #[test]
    fn write_then_read_is_identical() {
        let dir = crate::testutil::test_dir("vmssf");
        let mut l = parse(SAMPLE, Path::new("D:\\Listen")).unwrap();
        l[2].enabled = false;
        l.push(SoundFontEntry::new(PathBuf::from("C:\\Klänge\\Grüße.sf2")));
        let p = dir.join("liste.vmssf");
        write(&p, &l).unwrap();
        let bytes = std::fs::read(&p).unwrap();
        assert!(bytes.contains(&0xE4), "Umlaute als ANSI (Latin-1)");
        assert_eq!(read(&p).unwrap(), l);
        // Zeichen außerhalb von Latin-1: UTF-16 mit BOM
        l.push(SoundFontEntry::new(PathBuf::from("C:\\音\\a.sf2")));
        write(&p, &l).unwrap();
        assert_eq!(&std::fs::read(&p).unwrap()[..2], &[0xFF, 0xFE]);
        assert_eq!(read(&p).unwrap(), l);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Liest die Liste einer installierten VirtualMIDISynth-Version (nur lesend)
    #[test]
    fn installed_list_is_readable() {
        let Some(conf) = installed_config() else { return };
        let l = read(&conf).expect("Konfiguration von VirtualMIDISynth muss lesbar sein");
        let present = l.iter().filter(|e| e.path.exists()).count();
        println!("VirtualMIDISynth: {} SoundFonts, {present} davon vorhanden", l.len());
        assert!(l.iter().all(|e| e.path.is_absolute()));
    }
}
