//! Hilfen für die Tests: eigene Arbeitsordner, die nicht liegen bleiben.
//!
//! Alle Testordner liegen unter `%TEMP%\midistudio-tests` und tragen die Prozessnummer im
//! Namen. Beim ersten Gebrauch in einem Testlauf werden die Ordner beendeter Läufe entfernt;
//! Ordner gleichzeitig laufender Tests bleiben unberührt.

use std::path::PathBuf;
use std::sync::OnceLock;

fn root() -> PathBuf {
    std::env::temp_dir().join("midistudio-tests")
}

/// Läuft der Prozess mit dieser Nummer noch?
fn alive(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, STILL_ACTIVE};
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return false;
        }
        let mut code = 0u32;
        let ok = GetExitCodeProcess(h, &mut code) != 0;
        CloseHandle(h);
        ok && code == STILL_ACTIVE as u32
    }
}

/// Entfernt Ordner früherer, beendeter Testläufe (einmal je Lauf)
fn sweep() {
    static DONE: OnceLock<()> = OnceLock::new();
    DONE.get_or_init(|| {
        let me = std::process::id();
        let Ok(entries) = std::fs::read_dir(root()) else { return };
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let pid = name.rsplit('-').next().and_then(|p| p.parse::<u32>().ok());
            if pid.is_some_and(|p| p != me && !alive(p)) {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    });
}

/// Leerer Arbeitsordner für einen Test (`art` unterscheidet die Tests eines Laufs)
pub fn test_dir(art: &str) -> PathBuf {
    sweep();
    let d = root().join(format!("{art}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("Testordner anlegen");
    d
}

/// Eine Zone der Test-SoundFont: Sample, Tastenbereich und weitere Generatoren (Nummer, Wert)
pub struct Sf2Zone {
    pub sample: usize,
    pub keys: (u8, u8),
    pub gens: Vec<(u16, i16)>,
}

/// Schreibt eine kleine SF2-Datei: Samples (44,1 kHz, Grundton 69, Schleife über alles) und
/// Presets (Bank, Programm, Zonen)
pub fn write_sf2(path: &std::path::Path, samples: &[Vec<i16>], presets: &[(u16, u16, Vec<Sf2Zone>)]) {
    fn chunk(id: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut c = id.to_vec();
        c.extend((body.len() as u32).to_le_bytes());
        c.extend(body);
        if body.len() % 2 == 1 {
            c.push(0);
        }
        c
    }
    fn list(kind: &[u8; 4], parts: &[Vec<u8>]) -> Vec<u8> {
        chunk(b"LIST", &[kind.to_vec(), parts.concat()].concat())
    }
    fn words(v: &[u16]) -> Vec<u8> {
        v.iter().flat_map(|w| w.to_le_bytes()).collect()
    }
    let name = |s: &str| {
        let mut n = s.as_bytes().to_vec();
        n.resize(20, 0);
        n
    };
    let (mut smpl, mut shdr) = (Vec::new(), Vec::new());
    for (i, s) in samples.iter().enumerate() {
        let start = (smpl.len() / 2) as u32;
        let end = start + s.len() as u32;
        smpl.extend(s.iter().flat_map(|v| v.to_le_bytes()));
        smpl.extend([0u8; 92]); // 46 stille Frames zwischen den Samples
        shdr.extend(name(&format!("Sample {i}")));
        shdr.extend([start, end, start, end, 44100].iter().flat_map(|v| v.to_le_bytes()));
        shdr.extend([69, 0]);
        shdr.extend(words(&[0, 1]));
    }
    shdr.extend([0u8; 46]);
    let (mut phdr, mut pbag, mut pgen) = (Vec::new(), Vec::new(), Vec::new());
    let (mut inst, mut ibag, mut igen) = (Vec::new(), Vec::new(), Vec::new());
    for (i, (bank, prog, zones)) in presets.iter().enumerate() {
        phdr.extend(name(&format!("Preset {i}")));
        phdr.extend(words(&[*prog, *bank, i as u16]));
        phdr.extend([0u8; 12]);
        pbag.extend(words(&[i as u16, 0]));
        pgen.extend(words(&[41, i as u16]));
        inst.extend(name(&format!("Inst {i}")));
        inst.extend(words(&[(ibag.len() / 4) as u16]));
        for z in zones {
            ibag.extend(words(&[(igen.len() / 4) as u16, 0]));
            igen.extend(words(&[43]));
            igen.extend([z.keys.0, z.keys.1]);
            for (g, v) in &z.gens {
                igen.extend(words(&[*g, *v as u16]));
            }
            igen.extend(words(&[53, z.sample as u16]));
        }
    }
    let n = presets.len() as u16;
    phdr.extend(name("EOP"));
    phdr.extend(words(&[0, 0, n]));
    phdr.extend([0u8; 12]);
    pbag.extend(words(&[n, 0]));
    pgen.extend([0u8; 4]);
    inst.extend(name("EOI"));
    inst.extend(words(&[(ibag.len() / 4) as u16]));
    ibag.extend(words(&[(igen.len() / 4) as u16, 0]));
    igen.extend([0u8; 4]);
    let body = [
        b"sfbk".to_vec(),
        list(b"INFO", &[chunk(b"ifil", &words(&[2, 1])), chunk(b"INAM", b"Test\0\0")]),
        list(b"sdta", &[chunk(b"smpl", &smpl)]),
        list(
            b"pdta",
            &[
                chunk(b"phdr", &phdr),
                chunk(b"pbag", &pbag),
                chunk(b"pmod", &[0; 10]),
                chunk(b"pgen", &pgen),
                chunk(b"inst", &inst),
                chunk(b"ibag", &ibag),
                chunk(b"imod", &[0; 10]),
                chunk(b"igen", &igen),
                chunk(b"shdr", &shdr),
            ],
        ),
    ]
    .concat();
    std::fs::write(path, chunk(b"RIFF", &body)).expect("Test-SoundFont schreiben");
}