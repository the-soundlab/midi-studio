//! SoundFont 2 (und SF3 mit Ogg-Vorbis-Samples) einlesen.
//!
//! Ohne Vorladen kommt jedes Sample erst in den Speicher, wenn ein Lied oder ein gewähltes
//! Instrument es braucht (siehe `prepare` und `stream`). Mit Vorladen liegen alle im RAM.

use super::model::*;
use memmap2::Mmap;
use std::path::Path;
use std::sync::Arc;

pub struct Sf2File {
    pub name: String,
    pub presets: Vec<Preset>,
}

struct Chunk {
    off: usize,
    len: usize,
}

fn u16le(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}
fn i16le(b: &[u8], o: usize) -> i16 {
    i16::from_le_bytes([b[o], b[o + 1]])
}
fn u32le(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

fn cstr(b: &[u8]) -> String {
    let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    // SoundFont-Namen sind meist ASCII oder Windows-1252
    b[..end].iter().map(|&c| if c < 0x80 { c as char } else { char::from_u32(c as u32).unwrap_or('?') }).collect::<String>().trim().to_string()
}

/// Unterblöcke eines LIST-Blocks
fn sub_chunks(data: &[u8], c: &Chunk) -> Vec<([u8; 4], Chunk)> {
    let mut out = Vec::new();
    let mut p = c.off + 4; // Listentyp überspringen
    let end = (c.off + c.len).min(data.len());
    while p + 8 <= end {
        let id: [u8; 4] = data[p..p + 4].try_into().unwrap();
        let len = u32le(data, p + 4) as usize;
        let body = p + 8;
        let len = len.min(end.saturating_sub(body));
        out.push((id, Chunk { off: body, len }));
        p = body + len + (len & 1);
    }
    out
}

#[derive(Clone, Default)]
struct Zone {
    gens: Vec<(u16, [u8; 2])>,
    mods: Vec<Modulator>,
}

impl Zone {
    fn get(&self, id: u16) -> Option<[u8; 2]> {
        self.gens.iter().rev().find(|(g, _)| *g == id).map(|(_, a)| *a)
    }
}

/// Generatoren, die auf Presetebene nicht erlaubt sind
fn instrument_only(id: usize) -> bool {
    matches!(
        id,
        g::START_OFS
            | g::END_OFS
            | g::STARTLOOP_OFS
            | g::ENDLOOP_OFS
            | g::START_COARSE
            | g::END_COARSE
            | g::STARTLOOP_COARSE
            | g::ENDLOOP_COARSE
            | g::KEYNUM
            | g::VELOCITY
            | g::SAMPLE_MODES
            | g::EXCLUSIVE_CLASS
            | g::ROOT_KEY
    )
}

fn range_of(z: Option<[u8; 2]>) -> (u8, u8) {
    match z {
        Some([lo, hi]) => (lo.min(127), hi.min(127)),
        None => (0, 127),
    }
}

struct SampleHeader {
    start: u32,
    end: u32,
    loop_start: u32,
    loop_end: u32,
    rate: u32,
    pitch: u8,
    correction: i8,
    kind: u16,
}

pub fn load(path: &Path, preload: bool, volume: f32) -> Result<Sf2File, String> {
    let file = std::fs::File::open(path).map_err(|e| tf!("Datei kann nicht geöffnet werden: {}", e))?;
    // Nur zum Einlesen eingeblendet; die Samples liest später `pcm::load_part`
    let map = unsafe { Mmap::map(&file) }.map_err(|e| tf!("Datei kann nicht gelesen werden: {}", e))?;
    let file = Arc::new(file);
    let d: &[u8] = &map;
    if d.len() < 12 || &d[0..4] != b"RIFF" || &d[8..12] != b"sfbk" {
        return Err(crate::i18n::t("Keine gültige SoundFont-2-Datei").into());
    }

    let mut info = None;
    let mut sdta = None;
    let mut pdta = None;
    let mut p = 12;
    while p + 8 <= d.len() {
        let id = &d[p..p + 4];
        let len = u32le(d, p + 4) as usize;
        let body = p + 8;
        let len = len.min(d.len() - body);
        if id == b"LIST" && len >= 4 {
            match &d[body..body + 4] {
                b"INFO" => info = Some(Chunk { off: body, len }),
                b"sdta" => sdta = Some(Chunk { off: body, len }),
                b"pdta" => pdta = Some(Chunk { off: body, len }),
                _ => {}
            }
        }
        p = body + len + (len & 1);
    }

    let mut name = String::new();
    let mut version = 2u16;
    if let Some(c) = &info {
        for (id, sc) in sub_chunks(d, c) {
            match &id {
                b"INAM" => name = cstr(&d[sc.off..sc.off + sc.len]),
                b"ifil" if sc.len >= 4 => version = u16le(d, sc.off),
                _ => {}
            }
        }
    }

    let (smpl_off, smpl_len) = match &sdta {
        Some(c) => sub_chunks(d, c)
            .into_iter()
            .find(|(id, _)| id == b"smpl")
            .map(|(_, c)| (c.off, c.len))
            .ok_or(crate::i18n::t("SoundFont enthält keine Samples"))?,
        None => return Err(crate::i18n::t("SoundFont enthält keinen Sampleblock").into()),
    };
    let pdta = pdta.ok_or(crate::i18n::t("SoundFont enthält keine Presetdaten"))?;
    let mut sub = std::collections::HashMap::new();
    for (id, c) in sub_chunks(d, &pdta) {
        sub.insert(id, c);
    }
    let get = |id: &[u8; 4], size: usize| -> Result<Vec<usize>, String> {
        let c = sub.get(id).ok_or_else(|| tf!("Block {} fehlt", String::from_utf8_lossy(id)))?;
        Ok((0..c.len / size).map(|i| c.off + i * size).collect())
    };
    let phdr = get(b"phdr", 38)?;
    let pbag = get(b"pbag", 4)?;
    let pmod = get(b"pmod", 10).unwrap_or_default();
    let pgen = get(b"pgen", 4)?;
    let inst = get(b"inst", 22)?;
    let ibag = get(b"ibag", 4)?;
    let imod = get(b"imod", 10).unwrap_or_default();
    let igen = get(b"igen", 4)?;
    let shdr = get(b"shdr", 46)?;

    let read_mod = |o: usize| Modulator {
        src: Src::from_sf2(u16le(d, o)),
        dest: u16le(d, o + 2),
        amount: i16le(d, o + 4) as f32,
        amt_src: Src::from_sf2(u16le(d, o + 6)),
        transform: u16le(d, o + 8),
    };

    // Zonen aus Bag-Listen lesen
    let zones = |bags: &[usize], gens: &[usize], mods: &[usize], first: usize, last: usize| -> Vec<Zone> {
        let mut out = Vec::new();
        for b in first..last {
            if b + 1 >= bags.len() {
                break;
            }
            let (g0, m0) = (u16le(d, bags[b]) as usize, u16le(d, bags[b] + 2) as usize);
            let (g1, m1) = (u16le(d, bags[b + 1]) as usize, u16le(d, bags[b + 1] + 2) as usize);
            let mut z = Zone::default();
            for &o in gens.get(g0..g1.min(gens.len())).unwrap_or_default() {
                z.gens.push((u16le(d, o), [d[o + 2], d[o + 3]]));
            }
            for &o in mods.get(m0..m1.min(mods.len())).unwrap_or_default() {
                z.mods.push(read_mod(o));
            }
            out.push(z);
        }
        out
    };

    let samples: Vec<SampleHeader> = shdr
        .iter()
        .map(|&o| SampleHeader {
            start: u32le(d, o + 20),
            end: u32le(d, o + 24),
            loop_start: u32le(d, o + 28),
            loop_end: u32le(d, o + 32),
            rate: u32le(d, o + 36),
            pitch: d[o + 40],
            correction: d[o + 41] as i8,
            kind: u16le(d, o + 44),
        })
        .collect();

    let compressed = version >= 3 || samples.iter().any(|s| s.kind & 0x10 != 0);

    // Wellenformen bereitstellen
    let pool_frames = smpl_len / 2;
    // Vorladen: alle Samples der Datei am Stück im Speicher
    let pool: Option<Arc<Wave>> = (preload && !compressed).then(|| {
        let bytes = &d[smpl_off..smpl_off + pool_frames * 2];
        let v: Vec<i16> = bytes.as_chunks::<2>().0.iter().map(|c| i16::from_le_bytes([c[0], c[1]])).collect();
        Wave::ready(Pcm { channels: 1, rate: 0, data: PcmData::I16(v) })
    });
    // Ohne Vorladen: jedes Sample (Anfang, Ende im Sampleblock) einzeln, geladen bei Bedarf
    let mut parts: std::collections::HashMap<(i64, i64), Arc<Wave>> = std::collections::HashMap::new();
    // SF3: jedes Sample einzeln dekodieren (nur die tatsächlich benutzten)
    let mut sf3_waves: std::collections::HashMap<usize, Option<(Arc<Wave>, u32)>> = std::collections::HashMap::new();

    let inst_zones: Vec<Vec<Zone>> = (0..inst.len().saturating_sub(1))
        .map(|i| {
            let b0 = u16le(d, inst[i] + 20) as usize;
            let b1 = u16le(d, inst[i + 1] + 20) as usize;
            zones(&ibag, &igen, &imod, b0, b1)
        })
        .collect();

    let defaults = default_gens();
    let default_mods = default_modulators();
    let mut presets = Vec::new();

    for pi in 0..phdr.len().saturating_sub(1) {
        let o = phdr[pi];
        let pname = cstr(&d[o..o + 20]);
        let program = u16le(d, o + 20);
        let bank = u16le(d, o + 22);
        let b0 = u16le(d, o + 24) as usize;
        let b1 = u16le(d, phdr[pi + 1] + 24) as usize;
        if program > 127 {
            continue;
        }
        let pz = zones(&pbag, &pgen, &pmod, b0, b1);
        let (pglobal, pzones): (Option<&Zone>, &[Zone]) = match pz.first() {
            Some(z) if z.get(g::INSTRUMENT as u16).is_none() => (Some(z), &pz[1..]),
            _ => (None, &pz[..]),
        };
        let mut regions = Vec::new();

        for pzone in pzones {
            let Some(ia) = pzone.get(g::INSTRUMENT as u16) else { continue };
            let ii = u16::from_le_bytes(ia) as usize;
            let Some(izs) = inst_zones.get(ii) else { continue };

            // Preset-Generatoren (relativ)
            let mut padd = [0f32; g::COUNT];
            let mut pkey = None;
            let mut pvel = None;
            for z in pglobal.into_iter().chain(std::iter::once(pzone)) {
                for (id, a) in &z.gens {
                    let id = *id as usize;
                    match id {
                        g::KEY_RANGE => pkey = Some(*a),
                        g::VEL_RANGE => pvel = Some(*a),
                        _ if id < g::END_OPER && !instrument_only(id) && id != g::INSTRUMENT => {}
                        _ => continue,
                    }
                    if id != g::KEY_RANGE && id != g::VEL_RANGE {
                        padd[id] = i16::from_le_bytes(*a) as f32;
                    }
                }
            }
            // Bei Global- und Lokalzone überschreibt die lokale; oben wird der Reihe nach gesetzt.
            let mut pmods: Vec<Modulator> = Vec::new();
            if let Some(gz) = pglobal {
                merge_modulators(&mut pmods, &gz.mods, false);
            }
            merge_modulators(&mut pmods, &pzone.mods, false);
            let (pk_lo, pk_hi) = range_of(pkey);
            let (pv_lo, pv_hi) = range_of(pvel);

            let (iglobal, izones): (Option<&Zone>, &[Zone]) = match izs.first() {
                Some(z) if z.get(g::SAMPLE_ID as u16).is_none() => (Some(z), &izs[1..]),
                _ => (None, &izs[..]),
            };
            for izone in izones {
                let Some(sa) = izone.get(g::SAMPLE_ID as u16) else { continue };
                let si = u16::from_le_bytes(sa) as usize;
                let Some(sh) = samples.get(si) else { continue };
                if sh.kind & 0x8000 != 0 {
                    continue; // ROM-Sample
                }
                let mut gens = defaults;
                let mut ikey = None;
                let mut ivel = None;
                for z in iglobal.into_iter().chain(std::iter::once(izone)) {
                    for (id, a) in &z.gens {
                        let id = *id as usize;
                        match id {
                            g::KEY_RANGE => ikey = Some(*a),
                            g::VEL_RANGE => ivel = Some(*a),
                            g::SAMPLE_ID | g::INSTRUMENT => {}
                            _ if id < g::END_OPER => gens[id] = i16::from_le_bytes(*a) as f32,
                            _ => {}
                        }
                    }
                }
                let (ik_lo, ik_hi) = range_of(ikey);
                let (iv_lo, iv_hi) = range_of(ivel);
                let key_lo = pk_lo.max(ik_lo);
                let key_hi = pk_hi.min(ik_hi);
                let vel_lo = pv_lo.max(iv_lo);
                let vel_hi = pv_hi.min(iv_hi);
                if key_lo > key_hi || vel_lo > vel_hi {
                    continue;
                }
                for (i, v) in padd.iter().enumerate() {
                    if *v != 0.0 && !instrument_only(i) {
                        gens[i] += *v;
                    }
                }
                // EMU-Hardware wertet die Grunddämpfung mit 0,4 dB je Einheit
                gens[g::ATTENUATION] *= 0.4;

                let mut mods = default_mods.clone();
                if let Some(gz) = iglobal {
                    let mut local = gz.mods.clone();
                    merge_modulators(&mut local, &izone.mods, false);
                    merge_modulators(&mut mods, &local, false);
                } else {
                    merge_modulators(&mut mods, &izone.mods, false);
                }
                merge_modulators(&mut mods, &pmods, true);

                // Sampleadressen
                let ofs = |fine: usize, coarse: usize| (gens[fine] as i64) + (gens[coarse] as i64) * 32768;
                let (wave, base_start, base_end, ls, le, rate) = if compressed {
                    let entry = sf3_waves.entry(si).or_insert_with(|| {
                        let s0 = smpl_off + sh.start as usize;
                        let s1 = (smpl_off + sh.end as usize).min(smpl_off + smpl_len);
                        if s1 <= s0 {
                            return None;
                        }
                        if sh.kind & 0x10 != 0 {
                            super::pcm::decode_vorbis(&d[s0..s1]).ok().map(|(pcm, rate)| (Wave::ready(pcm), rate))
                        } else {
                            // Unkomprimiertes Sample innerhalb einer SF3-Datei
                            let v: Vec<i16> = d[s0..s1].as_chunks::<2>().0.iter().map(|c| i16::from_le_bytes([c[0], c[1]])).collect();
                            Some((Wave::ready(Pcm { channels: 1, rate: sh.rate, data: PcmData::I16(v) }), sh.rate))
                        }
                    });
                    let Some((w, _)) = entry.clone() else { continue };
                    let frames = w.get().map(|p| p.frames()).unwrap_or(0) as i64;
                    if sh.kind & 0x10 != 0 {
                        (w, 0i64, frames, sh.loop_start as i64, sh.loop_end as i64, sh.rate)
                    } else {
                        (w, 0, frames, sh.loop_start as i64 - sh.start as i64, sh.loop_end as i64 - sh.start as i64, sh.rate)
                    }
                } else if let Some(w) = pool.clone() {
                    (w, sh.start as i64, sh.end as i64, sh.loop_start as i64, sh.loop_end as i64, sh.rate)
                } else {
                    // Verschobene Anfänge und Enden können über das Sample hinausreichen
                    let (s, e) = (sh.start as i64, sh.end as i64);
                    let lo = s.min(s + ofs(g::START_OFS, g::START_COARSE)).clamp(0, pool_frames as i64);
                    let hi = e.max(e + ofs(g::END_OFS, g::END_COARSE)).clamp(lo, pool_frames as i64);
                    if hi - lo < 2 {
                        continue;
                    }
                    let w = parts
                        .entry((lo, hi))
                        .or_insert_with(|| Wave::part(file.clone(), smpl_off as u64 + lo as u64 * 2, (hi - lo) as usize))
                        .clone();
                    (w, s - lo, e - lo, sh.loop_start as i64 - lo, sh.loop_end as i64 - lo, sh.rate)
                };
                let total = wave.known_frames() as i64;
                let start = (base_start + ofs(g::START_OFS, g::START_COARSE)).clamp(0, total);
                let end = (base_end + ofs(g::END_OFS, g::END_COARSE)).clamp(start, total);
                if end - start < 2 {
                    continue;
                }
                let mut loop_start = (ls + ofs(g::STARTLOOP_OFS, g::STARTLOOP_COARSE)).clamp(start, end);
                let mut loop_end = (le + ofs(g::ENDLOOP_OFS, g::ENDLOOP_COARSE)).clamp(start, end);
                let mut loop_mode = match gens[g::SAMPLE_MODES] as i32 & 3 {
                    1 => 1,
                    3 => 3,
                    _ => 0,
                };
                if loop_end - loop_start < 2 {
                    loop_mode = 0;
                    loop_start = start;
                    loop_end = end;
                }
                let root_key = if gens[g::ROOT_KEY] >= 0.0 {
                    gens[g::ROOT_KEY] as u8
                } else if sh.pitch <= 127 {
                    sh.pitch
                } else {
                    60
                };
                let class = gens[g::EXCLUSIVE_CLASS].max(0.0) as u32;
                regions.push(Region {
                    key_lo,
                    key_hi,
                    vel_lo,
                    vel_hi,
                    gens,
                    mods: Arc::new(mods),
                    wave,
                    start: start as u32,
                    end: end as u32,
                    loop_start: loop_start as u32,
                    loop_end: loop_end as u32,
                    sample_rate: rate.clamp(400, 384_000),
                    root_key: root_key.min(127),
                    pitch_correction: sh.correction as f32,
                    loop_mode,
                    trigger: Trigger::Attack,
                    seq_length: 1,
                    seq_position: 1,
                    lorand: 0.0,
                    hirand: 1.0,
                    group: class,
                    off_by: class,
                    rt_decay: 0.0,
                    gain: volume,
                    sw_lokey: 0,
                    sw_hikey: 127,
                    sw_last: None,
                    filter: FilterKind::LowPass,
                    keytrack: true,
                    cc_cond: Vec::new(),
                    on_cc: None,
                    bend: None,
                    seq_counter: std::sync::atomic::AtomicU32::new(0),
                });
            }
        }
        presets.push(Preset { name: if pname.is_empty() { format!("Preset {program}") } else { pname }, bank, program: program as u8, regions });
    }

    if name.is_empty() {
        name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    }
    Ok(Sf2File { name, presets })
}
