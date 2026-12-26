//! SFZ-Instrumente einlesen (häufig genutzte Opcodes).
//!
//! Eine SFZ-Datei ergibt ein Preset (Bank 0, Programm 0, sofern die SoundFont-Liste
//! nichts anderes festlegt). Samples werden je Datei einmal geladen – beim Vorladen sofort,
//! sonst im Hintergrund, sobald das Instrument gewählt wird.

use super::model::*;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub struct SfzFile {
    pub name: String,
    pub presets: Vec<Preset>,
}

type Ops = Vec<(String, String)>;

/// Text vorbereiten: Kommentare entfernen, #include auflösen, #define ersetzen
fn preprocess(path: &Path, root: &Path, defines: &mut HashMap<String, String>, depth: usize, out: &mut String) -> Result<(), String> {
    if depth > 8 {
        return Err(crate::i18n::t("Zu tief verschachtelte #include-Anweisungen").into());
    }
    let raw = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let text = String::from_utf8_lossy(&raw).into_owned();
    // Blockkommentare entfernen
    let mut cleaned = String::with_capacity(text.len());
    let mut rest = text.as_str();
    while let Some(i) = rest.find("/*") {
        cleaned.push_str(&rest[..i]);
        match rest[i + 2..].find("*/") {
            Some(j) => rest = &rest[i + 2 + j + 2..],
            None => {
                rest = "";
                break;
            }
        }
    }
    cleaned.push_str(rest);

    for line in cleaned.lines() {
        let line = match line.find("//") {
            Some(i) => &line[..i],
            None => line,
        };
        let t = line.trim();
        if let Some(r) = t.strip_prefix("#define") {
            let r = r.trim();
            if let Some((k, v)) = r.split_once(char::is_whitespace) {
                defines.insert(k.trim().to_string(), v.trim().to_string());
            }
            continue;
        }
        if let Some(r) = t.strip_prefix("#include") {
            let name = r.trim().trim_matches('"');
            let inc = root.join(name.replace('\\', "/"));
            preprocess(&inc, root, defines, depth + 1, out)?;
            out.push('\n');
            continue;
        }
        let mut l = line.to_string();
        if l.contains('$') {
            // Längste Namen zuerst ersetzen
            let mut keys: Vec<&String> = defines.keys().collect();
            keys.sort_by_key(|k| std::cmp::Reverse(k.len()));
            for k in keys {
                if l.contains(k.as_str()) {
                    l = l.replace(k.as_str(), &defines[k]);
                }
            }
        }
        out.push_str(&l);
        out.push('\n');
    }
    Ok(())
}

enum Token {
    Header(String),
    Op(String, String),
}

fn is_op_start(s: &str) -> bool {
    // „name=“ mit Buchstaben, Ziffern und Unterstrich
    let Some(eq) = s.find('=') else { return false };
    eq > 0 && s[..eq].chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn tokenize(text: &str) -> Vec<Token> {
    let mut out = Vec::new();
    for line in text.lines() {
        let mut s = line.trim();
        while !s.is_empty() {
            if let Some(r) = s.strip_prefix('<') {
                let end = r.find('>').unwrap_or(r.len());
                out.push(Token::Header(r[..end].trim().to_lowercase()));
                s = r.get(end + 1..).unwrap_or("").trim_start();
                continue;
            }
            let Some(eq) = s.find('=') else { break };
            let name = s[..eq].trim().to_string();
            let after = &s[eq + 1..];
            // Wert endet vor dem nächsten „ name=“ oder „<“
            let mut end = after.len();
            let bytes = after.as_bytes();
            let mut i = 0;
            while i < bytes.len() {
                if bytes[i] == b'<' {
                    end = i;
                    break;
                }
                if bytes[i].is_ascii_whitespace() {
                    let tail = after[i..].trim_start();
                    if tail.starts_with('<') || is_op_start(tail.split_whitespace().next().unwrap_or("")) {
                        end = i;
                        break;
                    }
                }
                i += 1;
            }
            out.push(Token::Op(name.to_lowercase(), after[..end].trim().to_string()));
            s = after[end..].trim_start();
        }
    }
    out
}

/// Notenname („c4“, „f#3“, „Bb2“) oder Zahl → MIDI-Note (c4 = 60)
fn parse_key(v: &str) -> Option<i32> {
    let v = v.trim();
    if let Ok(n) = v.parse::<i32>() {
        return Some(n);
    }
    let lower = v.to_lowercase();
    let mut chars = lower.chars();
    let base = match chars.next()? {
        'c' => 0,
        'd' => 2,
        'e' => 4,
        'f' => 5,
        'g' => 7,
        'a' => 9,
        'b' => 11,
        _ => return None,
    };
    let rest: String = chars.collect();
    let (acc, oct) = if let Some(r) = rest.strip_prefix('#') {
        (1, r)
    } else if let Some(r) = rest.strip_prefix('b') {
        (-1, r)
    } else {
        (0, rest.as_str())
    };
    let octave: i32 = oct.parse().ok()?;
    Some((octave + 1) * 12 + base + acc)
}

fn f(ops: &HashMap<&str, &str>, name: &str) -> Option<f32> {
    ops.get(name).and_then(|v| v.trim().parse::<f32>().ok())
}

/// Reglerbereich: (Regler, kleinster Wert, größter Wert)
type CcRange = (u8, u8, u8);

/// Reglerbereiche einer Region: loccN/hiccN als Bedingungen, on_loccN/on_hiccN als Auslöser.
/// Fehlt eine Grenze, gilt 0 bzw. 127.
fn cc_ranges(o: &HashMap<&str, &str>) -> (Vec<CcRange>, Option<CcRange>) {
    use std::collections::BTreeMap;
    let num = |k: &str, prefix: &str| k.strip_prefix(prefix).and_then(|n| n.parse::<u8>().ok()).filter(|n| *n < 128);
    let mut cond: BTreeMap<u8, (u8, u8)> = BTreeMap::new();
    let mut on: BTreeMap<u8, (u8, u8)> = BTreeMap::new();
    for (&k, &v) in o {
        let Some(x) = v.trim().parse::<f32>().ok().map(|x| x.clamp(0.0, 127.0) as u8) else { continue };
        if let Some(n) = num(k, "locc") {
            cond.entry(n).or_insert((0, 127)).0 = x;
        } else if let Some(n) = num(k, "hicc") {
            cond.entry(n).or_insert((0, 127)).1 = x;
        } else if let Some(n) = num(k, "on_locc") {
            on.entry(n).or_insert((0, 127)).0 = x;
        } else if let Some(n) = num(k, "on_hicc") {
            on.entry(n).or_insert((0, 127)).1 = x;
        }
    }
    (
        cond.into_iter().map(|(n, (lo, hi))| (n, lo, hi)).collect(),
        on.into_iter().next().map(|(n, (lo, hi))| (n, lo, hi)),
    )
}

fn secs_to_tc(s: f32) -> f32 {
    if s <= 0.0005 {
        -12000.0
    } else {
        1200.0 * s.log2()
    }
}

fn hz_to_abs_cents(hz: f32) -> f32 {
    1200.0 * (hz.max(0.01) / 8.176).log2()
}

/// Kopf einer WAV-Datei lesen, ohne die Sampledaten zu laden
fn wav_header(path: &Path) -> Option<(u64, Option<(u32, u32)>)> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path).ok()?;
    let mut hdr = [0u8; 12];
    file.read_exact(&mut hdr).ok()?;
    if &hdr[0..4] != b"RIFF" || &hdr[8..12] != b"WAVE" {
        return None;
    }
    let mut frames = 0u64;
    let mut block_align = 0u64;
    let mut data_len = 0u64;
    let mut loops = None;
    loop {
        let mut ch = [0u8; 8];
        if file.read_exact(&mut ch).is_err() {
            break;
        }
        let size = u32::from_le_bytes(ch[4..8].try_into().ok()?) as u64;
        match &ch[0..4] {
            b"fmt " => {
                let mut b = vec![0u8; size.min(64) as usize];
                file.read_exact(&mut b).ok()?;
                if b.len() >= 14 {
                    block_align = u16::from_le_bytes([b[12], b[13]]) as u64;
                }
                file.seek(SeekFrom::Current(size as i64 - b.len() as i64 + (size & 1) as i64)).ok()?;
            }
            b"smpl" => {
                let mut b = vec![0u8; size.min(64) as usize];
                file.read_exact(&mut b).ok()?;
                if b.len() >= 60 && u32::from_le_bytes(b[28..32].try_into().ok()?) > 0 {
                    let s = u32::from_le_bytes(b[44..48].try_into().ok()?);
                    let e = u32::from_le_bytes(b[48..52].try_into().ok()?);
                    if e > s {
                        loops = Some((s, e + 1));
                    }
                }
                file.seek(SeekFrom::Current(size as i64 - b.len() as i64 + (size & 1) as i64)).ok()?;
            }
            b"data" => {
                data_len = size;
                file.seek(SeekFrom::Current(size as i64 + (size & 1) as i64)).ok()?;
            }
            _ => {
                file.seek(SeekFrom::Current(size as i64 + (size & 1) as i64)).ok()?;
            }
        }
    }
    if let Some(f) = data_len.checked_div(block_align) {
        frames = f;
    }
    Some((frames, loops))
}

pub fn load(path: &Path, preload: bool, volume: f32) -> Result<SfzFile, String> {
    let root = path.parent().unwrap_or(Path::new(".")).to_path_buf();
    let mut text = String::new();
    let mut defines = HashMap::new();
    preprocess(path, &root, &mut defines, 0, &mut text)?;

    let mut control: Ops = Vec::new();
    let mut global: Ops = Vec::new();
    let mut master: Ops = Vec::new();
    let mut group: Ops = Vec::new();
    let mut region: Option<Ops> = None;
    let mut regions_ops: Vec<Ops> = Vec::new();
    let mut section = String::new();

    for t in tokenize(&text) {
        match t {
            Token::Header(h) => {
                if let Some(r) = region.take() {
                    regions_ops.push(r);
                }
                match h.as_str() {
                    "control" => control.clear(),
                    "global" => {
                        global.clear();
                        master.clear();
                        group.clear();
                    }
                    "master" => {
                        master.clear();
                        group.clear();
                    }
                    "group" => group.clear(),
                    "region" => {
                        let mut r = global.clone();
                        r.extend(master.iter().cloned());
                        r.extend(group.iter().cloned());
                        region = Some(r);
                    }
                    _ => {}
                }
                section = h;
            }
            Token::Op(k, v) => {
                if let Some(r) = region.as_mut() {
                    r.push((k, v));
                } else {
                    match section.as_str() {
                        "control" => control.push((k, v)),
                        "global" => global.push((k, v)),
                        "master" => master.push((k, v)),
                        "group" => group.push((k, v)),
                        _ => {}
                    }
                }
            }
        }
    }
    if let Some(r) = region.take() {
        regions_ops.push(r);
    }

    let ctl: HashMap<&str, &str> = control.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    let default_path = ctl.get("default_path").map(|s| s.replace('\\', "/")).unwrap_or_default();
    let note_offset = ctl.get("note_offset").and_then(|v| v.parse::<i32>().ok()).unwrap_or(0)
        + 12 * ctl.get("octave_offset").and_then(|v| v.parse::<i32>().ok()).unwrap_or(0);

    // Pfad → (Sample, Länge in Frames, Schleife aus der Datei), jede Datei nur einmal öffnen
    type WaveInfo = (Arc<Wave>, u64, Option<(u32, u32)>);
    let mut waves: HashMap<PathBuf, WaveInfo> = HashMap::new();
    let mut regions = Vec::new();
    let mut default_keyswitch = None;

    for ops in &regions_ops {
        let o: HashMap<&str, &str> = ops.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let Some(sample) = o.get("sample") else { continue };
        if sample.starts_with('*') {
            continue; // eingebaute Wellenformen werden nicht unterstützt
        }
        let rel = format!("{}{}", default_path, sample.replace('\\', "/"));
        let spath = root.join(rel.trim_start_matches("./"));
        let ext = spath.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();

        let entry = waves.entry(spath.clone()).or_insert_with(|| {
            let (frames, loops) = if ext == "wav" { wav_header(&spath).unwrap_or((0, None)) } else { (0, None) };
            (Wave::lazy(spath.clone()), frames, loops)
        });
        let (wave, file_frames, file_loop) = (entry.0.clone(), entry.1, entry.2);

        let key = |n: &str| o.get(n).and_then(|v| parse_key(v)).map(|k| k + note_offset);
        let mut lokey = key("lokey").unwrap_or(0);
        let mut hikey = key("hikey").unwrap_or(127);
        let mut center = key("pitch_keycenter").unwrap_or(60);
        if let Some(k) = key("key") {
            lokey = k;
            hikey = k;
            center = k;
        }
        let (cc_cond, on_cc) = cc_ranges(&o);
        // Ohne gültigen Tastenbereich nur sinnvoll, wenn ein Regler die Region auslöst
        if (lokey > 127 || hikey < 0) && on_cc.is_none() {
            continue;
        }
        let lovel = f(&o, "lovel").unwrap_or(1.0).clamp(0.0, 127.0) as u8;
        let hivel = f(&o, "hivel").unwrap_or(127.0).clamp(0.0, 127.0) as u8;

        let mut gens = default_gens();
        let mut gain = volume;
        let vol_db = f(&o, "volume").unwrap_or(0.0);
        if vol_db > 0.0 {
            gain *= 10f32.powf(vol_db / 20.0);
        } else {
            gens[g::ATTENUATION] = -vol_db * 10.0;
        }
        if let Some(a) = f(&o, "amplitude") {
            gain *= (a / 100.0).max(0.0);
        }
        gens[g::PAN] = f(&o, "pan").unwrap_or(0.0).clamp(-100.0, 100.0) * 5.0;
        gens[g::FINE_TUNE] = f(&o, "tune").unwrap_or(0.0);
        gens[g::COARSE_TUNE] = f(&o, "transpose").unwrap_or(0.0);
        let keytrack = f(&o, "pitch_keytrack").unwrap_or(100.0);
        gens[g::SCALE_TUNING] = keytrack;

        // Lautstärkehüllkurve
        gens[g::DELAY_VOL_ENV] = secs_to_tc(f(&o, "ampeg_delay").unwrap_or(0.0));
        gens[g::ATTACK_VOL_ENV] = secs_to_tc(f(&o, "ampeg_attack").unwrap_or(0.0));
        gens[g::HOLD_VOL_ENV] = secs_to_tc(f(&o, "ampeg_hold").unwrap_or(0.0));
        gens[g::DECAY_VOL_ENV] = secs_to_tc(f(&o, "ampeg_decay").unwrap_or(0.0));
        gens[g::RELEASE_VOL_ENV] = secs_to_tc(f(&o, "ampeg_release").unwrap_or(0.0));
        let sus = f(&o, "ampeg_sustain").unwrap_or(100.0).clamp(0.0, 100.0) / 100.0;
        gens[g::SUSTAIN_VOL_ENV] = if sus <= 0.00001 { 1440.0 } else { (-200.0 * sus.log10()).min(1440.0) };

        // Filter
        let filter = match o.get("fil_type").map(|s| s.to_lowercase()) {
            Some(t) if t.starts_with("hpf") => FilterKind::HighPass,
            _ => FilterKind::LowPass,
        };
        if let Some(c) = f(&o, "cutoff") {
            gens[g::FILTER_FC] = hz_to_abs_cents(c);
        }
        if let Some(r) = f(&o, "resonance") {
            gens[g::FILTER_Q] = (r * 10.0).max(0.0);
        }

        // Modulationshüllkurve (Filter hat Vorrang vor Tonhöhe)
        let eg = |name: &str| f(&o, &format!("fileg_{name}")).or_else(|| f(&o, &format!("pitcheg_{name}")));
        gens[g::DELAY_MOD_ENV] = secs_to_tc(eg("delay").unwrap_or(0.0));
        gens[g::ATTACK_MOD_ENV] = secs_to_tc(eg("attack").unwrap_or(0.0));
        gens[g::HOLD_MOD_ENV] = secs_to_tc(eg("hold").unwrap_or(0.0));
        gens[g::DECAY_MOD_ENV] = secs_to_tc(eg("decay").unwrap_or(0.0));
        gens[g::RELEASE_MOD_ENV] = secs_to_tc(eg("release").unwrap_or(0.0));
        gens[g::SUSTAIN_MOD_ENV] = 1000.0 - eg("sustain").unwrap_or(0.0).clamp(0.0, 100.0) * 10.0;
        gens[g::MOD_ENV_TO_FC] = f(&o, "fileg_depth").unwrap_or(0.0);
        gens[g::MOD_ENV_TO_PITCH] = f(&o, "pitcheg_depth").unwrap_or(0.0);

        // LFOs
        if let Some(hz) = f(&o, "pitchlfo_freq") {
            gens[g::FREQ_VIB_LFO] = hz_to_abs_cents(hz);
            gens[g::VIB_LFO_TO_PITCH] = f(&o, "pitchlfo_depth").unwrap_or(0.0);
            gens[g::DELAY_VIB_LFO] = secs_to_tc(f(&o, "pitchlfo_delay").unwrap_or(0.0));
        }
        if let Some(hz) = f(&o, "amplfo_freq").or_else(|| f(&o, "fillfo_freq")) {
            gens[g::FREQ_MOD_LFO] = hz_to_abs_cents(hz);
            gens[g::MOD_LFO_TO_VOL] = -f(&o, "amplfo_depth").unwrap_or(0.0) * 10.0;
            gens[g::MOD_LFO_TO_FC] = f(&o, "fillfo_depth").unwrap_or(0.0);
            gens[g::DELAY_MOD_LFO] =
                secs_to_tc(f(&o, "amplfo_delay").or_else(|| f(&o, "fillfo_delay")).unwrap_or(0.0));
        }

        // Modulatoren: Standard ohne Anschlag→Filter, Anschlagdynamik nach amp_veltrack
        let mut mods = default_modulators();
        let veltrack = f(&o, "amp_veltrack").unwrap_or(100.0) / 100.0;
        if let Some(m) = mods.iter_mut().find(|m| m.dest as usize == g::ATTENUATION && m.src.kind == SrcKind::Velocity) {
            m.amount = 960.0 * veltrack.abs();
            if veltrack < 0.0 {
                m.src.negative = false;
            }
        }
        if let Some(vt) = f(&o, "fil_veltrack") {
            mods.push(Modulator {
                src: Src::of(SrcKind::Velocity, 0, false, false),
                dest: g::FILTER_FC as u16,
                amount: vt,
                amt_src: Src::NONE,
                transform: 0,
            });
        }
        if let Some(kt) = f(&o, "fil_keytrack") {
            let kc = key("fil_keycenter").unwrap_or(60) as f32;
            gens[g::FILTER_FC] -= kt * kc;
            mods.push(Modulator {
                src: Src::of(SrcKind::Key, 0, false, false),
                dest: g::FILTER_FC as u16,
                amount: kt * 127.0,
                amt_src: Src::NONE,
                transform: 0,
            });
        }

        // Sampleadressen
        let total = if file_frames > 0 { file_frames.min(u32::MAX as u64 - 1) as u32 } else { u32::MAX };
        let start = f(&o, "offset").unwrap_or(0.0).max(0.0) as u32;
        let end = match f(&o, "end") {
            Some(e) if e > 0.0 => (e as u32).saturating_add(1).min(total),
            _ => total,
        };
        let ls = f(&o, "loop_start").or_else(|| f(&o, "loopstart")).map(|v| v.max(0.0) as u32);
        let le = f(&o, "loop_end").or_else(|| f(&o, "loopend")).map(|v| (v.max(0.0) as u32).saturating_add(1));
        let (loop_start, loop_end, has_loop) = match (ls, le, file_loop) {
            (Some(s), Some(e), _) => (s, e, true),
            (s, e, Some((fs, fe))) => (s.unwrap_or(fs), e.unwrap_or(fe), true),
            (Some(s), None, None) => (s, end, true),
            (None, Some(e), None) => (start, e, true),
            (None, None, None) => (start, end, false),
        };
        let mode = o.get("loop_mode").or_else(|| o.get("loopmode")).map(|s| s.to_lowercase());
        let loop_mode = match mode.as_deref() {
            Some("loop_continuous") => 1,
            Some("loop_sustain") => 3,
            Some("one_shot") => 4,
            Some("no_loop") => 0,
            _ if has_loop => 1,
            _ => 0,
        };

        let trigger = match o.get("trigger").map(|s| s.to_lowercase()).as_deref() {
            Some("release") | Some("release_key") => Trigger::Release,
            Some("first") => Trigger::First,
            Some("legato") => Trigger::Legato,
            _ => Trigger::Attack,
        };
        let group = f(&o, "group").unwrap_or(0.0).max(0.0) as u32;
        let off_by = f(&o, "off_by").unwrap_or(0.0).max(0.0) as u32;

        let sw_last = key("sw_last").map(|k| k.clamp(0, 127) as u8);
        if default_keyswitch.is_none() {
            default_keyswitch = key("sw_default").map(|k| k.clamp(0, 127) as u8);
        }

        // Vom Regler ausgelöste Regionen spielen nie auf Tastendruck (wie in sfizz)
        let (key_lo, key_hi) = if on_cc.is_some() { (1, 0) } else { (lokey.clamp(0, 127) as u8, hikey.clamp(0, 127) as u8) };
        regions.push(Region {
            key_lo,
            key_hi,
            vel_lo: lovel,
            vel_hi: hivel,
            gens,
            mods: Arc::new(mods),
            wave,
            start,
            end,
            loop_start,
            loop_end,
            sample_rate: 0,
            root_key: center.clamp(0, 127) as u8,
            pitch_correction: 0.0,
            loop_mode,
            trigger,
            seq_length: f(&o, "seq_length").unwrap_or(1.0).max(1.0) as u32,
            seq_position: f(&o, "seq_position").unwrap_or(1.0).max(1.0) as u32,
            lorand: f(&o, "lorand").unwrap_or(0.0),
            hirand: f(&o, "hirand").unwrap_or(1.0),
            group,
            off_by,
            rt_decay: f(&o, "rt_decay").unwrap_or(0.0).max(0.0),
            gain,
            sw_lokey: key("sw_lokey").unwrap_or(0).clamp(0, 127) as u8,
            sw_hikey: key("sw_hikey").unwrap_or(127).clamp(0, 127) as u8,
            sw_last,
            filter,
            keytrack: keytrack != 0.0,
            cc_cond,
            on_cc,
            // Pitchbend-Bereich der Region (Standard ±200 Cent wie RPN 0)
            bend: match (f(&o, "bend_up"), f(&o, "bend_down")) {
                (None, None) => None,
                (up, down) => Some((up.unwrap_or(200.0).clamp(-9600.0, 9600.0), down.unwrap_or(-200.0).clamp(-9600.0, 9600.0))),
            },
            seq_counter: std::sync::atomic::AtomicU32::new(0),
        });
    }

    if regions.is_empty() {
        return Err(crate::i18n::t("Die SFZ-Datei enthält keine abspielbaren Regionen").into());
    }

    if preload {
        // Alle Samples parallel ganz laden
        let list: Vec<Arc<Wave>> = waves.values().map(|(w, _, _)| w.clone()).collect();
        load_parallel(&list, true);
    }

    let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "SFZ".into());
    let _ = default_keyswitch;
    Ok(SfzFile { name: name.clone(), presets: vec![Preset { name, bank: 0, program: 0, regions }] })
}

/// Lädt Wellenformen mit mehreren Threads: ganz (`full`, beim Vorladen in den RAM) oder nur
/// ihren Anfang (ohne Vorladen; der Rest kommt beim Anschlag). Nur den Anfang zu laden geht
/// mit wenigen Threads niedriger Priorität, damit Wiedergabe und Oberfläche flüssig bleiben.
pub fn load_parallel(list: &[Arc<Wave>], full: bool) {
    if list.is_empty() {
        return;
    }
    let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
    let workers = if full { cores.clamp(2, 8) } else { (cores / 4).clamp(1, 3) };
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| {
                if !full {
                    unsafe {
                        use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};
                        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
                    }
                }
                loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(w) = list.get(i) else { break };
                    if full {
                        w.ensure_loaded();
                    } else {
                        w.ensure_head();
                    }
                }
            });
        }
    });
}
