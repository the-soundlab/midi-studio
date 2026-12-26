//! Lädt Sampledateien für SFZ-Instrumente (WAV, FLAC, OGG) und dekodiert SF3-Samples.

use super::model::{Pcm, PcmData};
use std::fs::File;
use std::io::{BufReader, Cursor, Read, Seek, SeekFrom};
use std::path::Path;

/// Ein Stück dekodierter Samples (verschränkt), 16 Bit oder Gleitkomma
pub enum Chunk {
    I16(Vec<i16>),
    F32(Vec<f32>),
}

impl Chunk {
    pub fn len(&self) -> usize {
        match self {
            Chunk::I16(v) => v.len(),
            Chunk::F32(v) => v.len(),
        }
    }

    fn clear(&mut self) {
        match self {
            Chunk::I16(v) => v.clear(),
            Chunk::F32(v) => v.clear(),
        }
    }

    fn append(&mut self, other: &Chunk) {
        match (self, other) {
            (Chunk::I16(a), Chunk::I16(b)) => a.extend_from_slice(b),
            (Chunk::F32(a), Chunk::F32(b)) => a.extend_from_slice(b),
            _ => {}
        }
    }

    pub fn into_pcm(self, channels: usize, rate: u32) -> Pcm {
        let data = match self {
            Chunk::I16(mut v) => {
                v.shrink_to_fit();
                PcmData::I16(v)
            }
            Chunk::F32(mut v) => {
                v.shrink_to_fit();
                PcmData::F32(v)
            }
        };
        Pcm { channels, rate, data }
    }
}

enum Kind {
    Flac { r: Box<claxon::FlacReader<BufReader<File>>>, bits: u32, buf: Vec<i32> },
    Wav { r: hound::WavReader<BufReader<File>>, fmt: hound::SampleFormat, bits: u16 },
    Ogg { r: Box<lewton::inside_ogg::OggStreamReader<BufReader<File>>>, rest: Vec<i16>, pos: usize },
}

/// Liest eine Sampledatei (WAV, FLAC, OGG) Stück für Stück, ohne sie ganz einzulesen.
/// Mehr als zwei Kanäle werden auf die ersten beiden reduziert.
pub struct Decoder {
    /// Ausgabekanäle (1 oder 2)
    pub channels: usize,
    src_ch: usize,
    pub rate: u32,
    /// Gesamtlänge in Frames, falls die Datei sie verrät
    pub total: Option<usize>,
    /// Ausgabe als Gleitkomma (Auflösung über 16 Bit), sonst 16 Bit
    pub float: bool,
    kind: Kind,
}

impl Decoder {
    pub fn open(path: &Path) -> Result<Decoder, String> {
        let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        let err = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
        let file = BufReader::with_capacity(64 * 1024, File::open(path).map_err(|e| err(&e))?);
        match ext.as_str() {
            "flac" => {
                let r = claxon::FlacReader::new(file).map_err(|e| err(&e))?;
                let info = r.streaminfo();
                let src_ch = info.channels.max(1) as usize;
                Ok(Decoder {
                    channels: src_ch.min(2),
                    src_ch,
                    rate: info.sample_rate,
                    total: info.samples.map(|n| n as usize),
                    float: info.bits_per_sample != 16,
                    kind: Kind::Flac { r: Box::new(r), bits: info.bits_per_sample, buf: Vec::new() },
                })
            }
            "ogg" | "oga" => {
                let r = lewton::inside_ogg::OggStreamReader::new(file).map_err(|e| err(&e))?;
                let src_ch = r.ident_hdr.audio_channels.max(1) as usize;
                Ok(Decoder {
                    channels: src_ch.min(2),
                    src_ch,
                    rate: r.ident_hdr.audio_sample_rate,
                    total: ogg_total(path),
                    float: false,
                    kind: Kind::Ogg { r: Box::new(r), rest: Vec::new(), pos: 0 },
                })
            }
            _ => {
                let r = hound::WavReader::new(file).map_err(|e| err(&e))?;
                let spec = r.spec();
                let src_ch = spec.channels.max(1) as usize;
                let float = !(spec.sample_format == hound::SampleFormat::Int && spec.bits_per_sample <= 16);
                Ok(Decoder {
                    channels: src_ch.min(2),
                    src_ch,
                    rate: spec.sample_rate,
                    total: Some(r.duration() as usize),
                    float,
                    kind: Kind::Wav { r, fmt: spec.sample_format, bits: spec.bits_per_sample },
                })
            }
        }
    }

    /// Ein leeres Stück im passenden Format
    pub fn new_chunk(&self, frames: usize) -> Chunk {
        if self.float {
            Chunk::F32(Vec::with_capacity(frames * self.channels))
        } else {
            Chunk::I16(Vec::with_capacity(frames * self.channels))
        }
    }

    /// Liest ungefähr `max` Frames (bei FLAC ganze Blöcke) nach `out` (wird vorher geleert).
    /// Liefert die Zahl der Frames; 0 heißt Dateiende.
    pub fn read(&mut self, max: usize, out: &mut Chunk) -> Result<usize, String> {
        out.clear();
        let (src_ch, ch) = (self.src_ch, self.channels);
        let mut frames = 0usize;
        match &mut self.kind {
            Kind::Flac { r, bits, buf } => {
                let mut blocks = r.blocks();
                let scale = 1.0 / (1u64 << (*bits - 1).min(62)) as f32;
                while frames < max {
                    let block = match blocks.read_next_or_eof(std::mem::take(buf)) {
                        Ok(Some(b)) => b,
                        Ok(None) => break,
                        Err(e) => return Err(e.to_string()),
                    };
                    let n = block.duration() as usize;
                    let c0 = block.channel(0);
                    let c1 = block.channel((ch as u32 - 1).min(block.channels() - 1));
                    match out {
                        Chunk::I16(v) => {
                            for i in 0..n {
                                v.push(c0[i] as i16);
                                if ch == 2 {
                                    v.push(c1[i] as i16);
                                }
                            }
                        }
                        Chunk::F32(v) => {
                            for i in 0..n {
                                v.push(c0[i] as f32 * scale);
                                if ch == 2 {
                                    v.push(c1[i] as f32 * scale);
                                }
                            }
                        }
                    }
                    frames += n;
                    *buf = block.into_buffer();
                }
            }
            Kind::Wav { r, fmt, bits } => {
                let want = max * src_ch;
                macro_rules! take {
                    ($t:ty, $v:expr, $conv:expr) => {{
                        for (k, s) in r.samples::<$t>().take(want).enumerate() {
                            let Ok(s) = s else { break };
                            if k % src_ch < ch {
                                $v.push($conv(s));
                            }
                        }
                    }};
                }
                match (&mut *out, *fmt, *bits) {
                    (Chunk::I16(v), hound::SampleFormat::Int, b) if b > 8 => take!(i16, v, |s: i16| s << (16 - b)),
                    (Chunk::I16(v), hound::SampleFormat::Int, _) => take!(i8, v, |s: i8| (s as i16) << 8),
                    (Chunk::F32(v), hound::SampleFormat::Float, _) => take!(f32, v, |s: f32| s),
                    (Chunk::F32(v), _, b) => {
                        let scale = 1.0 / (1u64 << (b as u32 - 1).min(62)) as f32;
                        take!(i32, v, |s: i32| s as f32 * scale)
                    }
                    _ => {}
                }
                frames = out.len() / ch;
            }
            Kind::Ogg { r, rest, pos } => {
                let Chunk::I16(v) = out else { return Ok(0) };
                while frames < max {
                    if *pos >= rest.len() {
                        match r.read_dec_packet_itl() {
                            Ok(Some(p)) => {
                                *rest = p;
                                *pos = 0;
                                continue;
                            }
                            Ok(None) => break,
                            Err(e) => return Err(e.to_string()),
                        }
                    }
                    let avail = (rest.len() - *pos) / src_ch;
                    let n = avail.min(max - frames);
                    for f in 0..n {
                        let b = *pos + f * src_ch;
                        v.push(rest[b]);
                        if ch == 2 {
                            v.push(rest[b + 1]);
                        }
                    }
                    *pos += n * src_ch;
                    frames += n;
                    if n == 0 {
                        *pos = rest.len();
                    }
                }
            }
        }
        Ok(frames)
    }
}

/// Länge einer Ogg-Datei aus der Granulposition der letzten Seite (ohne zu dekodieren)
fn ogg_total(path: &Path) -> Option<usize> {
    let mut f = File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let back = len.min(65536 + 282);
    f.seek(SeekFrom::End(-(back as i64))).ok()?;
    let mut b = vec![0u8; back as usize];
    f.read_exact(&mut b).ok()?;
    // Von hinten die letzte Seite suchen: „OggS“, Version 0, Kennzeichen „letzte Seite“
    let mut i = b.len().checked_sub(14)?;
    loop {
        if &b[i..i + 4] == b"OggS" && b[i + 4] == 0 && b[i + 5] & 4 != 0 {
            let g = u64::from_le_bytes(b[i + 6..i + 14].try_into().ok()?);
            return (g != u64::MAX && g > 0).then_some(g as usize);
        }
        i = i.checked_sub(1)?;
    }
}

/// Lädt die Samples einer Datei ganz (Vorladen in den RAM). Schleifenpunkte aus dem
/// WAV-Kopf liest der SFZ-Parser selbst (ohne die ganze Datei zu dekodieren).
pub fn load_file(path: &Path) -> Result<Pcm, String> {
    let mut d = Decoder::open(path)?;
    let mut all = d.new_chunk(d.total.unwrap_or(0).min(1 << 28));
    let mut part = d.new_chunk(65536);
    while d.read(65536, &mut part)? > 0 {
        all.append(&part);
    }
    Ok(all.into_pcm(d.channels, d.rate))
}

/// Liest ein SF2-Sample: `len` Frames, 16 Bit mono, ab Byte `offset`. Fehlt am Dateiende
/// etwas, bleibt der Rest still.
pub fn load_part(file: &File, offset: u64, len: usize) -> Result<Pcm, String> {
    let mut v = vec![0i16; len];
    read_i16(file, offset, &mut v)?;
    Ok(Pcm { channels: 1, rate: 0, data: PcmData::I16(v) })
}

/// Füllt `out` mit 16-Bit-Werten ab Byte `offset`; liefert, wie viele Werte da waren
/// (der Rest bleibt unverändert)
pub fn read_i16(file: &File, offset: u64, out: &mut [i16]) -> Result<usize, String> {
    #[cfg(windows)]
    use std::os::windows::fs::FileExt;
    #[cfg(unix)]
    use std::os::unix::fs::FileExt;
    let mut got = 0;
    // i16 ohne Lücken als Bytes beschreiben (SF2 speichert Little-Endian wie der Rechner)
    let bytes = unsafe { std::slice::from_raw_parts_mut(out.as_mut_ptr() as *mut u8, out.len() * 2) };
    while got < bytes.len() {
        let end = bytes.len().min(got + (4 << 20));
        #[cfg(windows)]
        let r = file.seek_read(&mut bytes[got..end], offset + got as u64);
        #[cfg(unix)]
        let r = file.read_at(&mut bytes[got..end], offset + got as u64);
        match r {
            Ok(0) => break,
            Ok(n) => got += n,
            Err(e) => return Err(e.to_string()),
        }
    }
    Ok(got / 2)
}

/// Lädt höchstens die ersten `frames` Frames. Liefert dazu die Gesamtlänge, oder `None`,
/// wenn die Datei damit schon ganz gelesen ist.
pub fn load_head(path: &Path, frames: usize) -> Result<(Pcm, Option<usize>), String> {
    let mut d = Decoder::open(path)?;
    let mut head = d.new_chunk(frames);
    let mut part = d.new_chunk(frames);
    let mut got = 0;
    while got < frames {
        let n = d.read(frames - got, &mut part)?;
        if n == 0 {
            // Ganz gelesen
            return Ok((head.into_pcm(d.channels, d.rate), None));
        }
        head.append(&part);
        got += n;
    }
    // Länge unbekannt (manche FLAC- und Ogg-Dateien): bis zum Ende zählen, ohne zu behalten
    let total = match d.total {
        Some(t) => t.max(got),
        None => {
            let mut t = got;
            loop {
                let n = d.read(65536, &mut part)?;
                if n == 0 {
                    break t;
                }
                t += n;
            }
        }
    };
    if total <= got {
        return Ok((head.into_pcm(d.channels, d.rate), None));
    }
    Ok((head.into_pcm(d.channels, d.rate), Some(total)))
}

/// Dekodiert einen Ogg-Vorbis-Datenstrom (SF3-Samples, .ogg-Dateien) nach 16 Bit.
pub fn decode_vorbis(bytes: &[u8]) -> Result<(Pcm, u32), String> {
    let mut r = lewton::inside_ogg::OggStreamReader::new(Cursor::new(bytes)).map_err(|e| e.to_string())?;
    let src_ch = r.ident_hdr.audio_channels.max(1) as usize;
    let rate = r.ident_hdr.audio_sample_rate;
    let channels = src_ch.min(2);
    let mut out: Vec<i16> = Vec::new();
    while let Some(packet) = r.read_dec_packet_itl().map_err(|e| e.to_string())? {
        if src_ch == channels {
            out.extend_from_slice(&packet);
        } else {
            for f in packet.chunks(src_ch) {
                out.extend(f.iter().take(channels));
            }
        }
    }
    Ok((Pcm { channels, rate, data: PcmData::I16(out) }, rate))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::synth::model::PcmView;

    fn dir(name: &str) -> std::path::PathBuf {
        crate::testutil::test_dir(&format!("pcm-{name}"))
    }

    /// Testsignal: jeder Wert anders (Kanal und Position erkennbar)
    fn signal(frames: usize, ch: usize, bits: u32) -> Vec<i32> {
        let max = (1i64 << (bits - 1)) - 1;
        (0..frames * ch).map(|k| (((k as i64 * 7919 + (k % ch) as i64 * 104_729) % (2 * max)) - max) as i32).collect()
    }

    fn write_flac(path: &Path, samples: &[i32], ch: usize, bits: usize) {
        use flacenc::component::BitRepr;
        use flacenc::error::Verify;
        let cfg = flacenc::config::Encoder::default().into_verified().unwrap();
        let src = flacenc::source::MemSource::from_samples(samples, ch, bits, 44100);
        let stream = flacenc::encode_with_fixed_block_size(&cfg, src, 4096).unwrap();
        let mut sink = flacenc::bitsink::ByteSink::new();
        stream.write(&mut sink).unwrap();
        std::fs::write(path, sink.as_slice()).unwrap();
    }

    fn write_wav(path: &Path, samples: &[i32], ch: u16, bits: u16) {
        let spec = hound::WavSpec { channels: ch, sample_rate: 44100, bits_per_sample: bits, sample_format: hound::SampleFormat::Int };
        let mut w = hound::WavWriter::create(path, spec).unwrap();
        for &s in samples {
            w.write_sample(s).unwrap();
        }
        w.finalize().unwrap();
    }

    /// Erwartete Werte als Gleitkomma (die ersten beiden Kanäle)
    fn expected(samples: &[i32], ch: usize, bits: u32) -> Vec<f32> {
        let scale = 1.0 / (1u64 << (bits - 1)) as f32;
        samples.chunks(ch).flat_map(|f| f[..ch.min(2)].to_vec()).map(|s| s as f32 * scale).collect()
    }

    fn as_f32(p: &Pcm) -> Vec<f32> {
        match p.view() {
            PcmView::I16(v) => v.iter().map(|&s| s as f32 / 32768.0).collect(),
            PcmView::F32(v) => v.to_vec(),
        }
    }

    #[test]
    fn decoder_reads_every_format_exactly() {
        let d = dir("formats");
        let frames = 50_011;
        for (name, ch, bits) in [("flac16.flac", 2, 16u32), ("flac24.flac", 2, 24), ("mono24.flac", 1, 24), ("wav16.wav", 2, 16), ("wav24.wav", 2, 24), ("surround.wav", 6, 16)] {
            let path = d.join(name);
            let s = signal(frames, ch, bits);
            if name.ends_with(".flac") {
                write_flac(&path, &s, ch, bits as usize);
            } else {
                write_wav(&path, &s, ch as u16, bits as u16);
            }
            let want = expected(&s, ch, bits);
            // Ganz laden (Vorladen in den RAM)
            let full = load_file(&path).unwrap();
            assert_eq!((full.channels, full.rate, full.frames()), (ch.min(2), 44100, frames), "{name}");
            assert_eq!(as_f32(&full), want, "{name}: ganz geladen");
            // Nur den Anfang
            let (head, total) = load_head(&path, 8192).unwrap();
            assert_eq!(total, Some(frames), "{name}: Länge bekannt");
            assert!(head.frames() >= 8192 && head.frames() < 8192 + 4096, "{name}: {} Frames", head.frames());
            assert_eq!(as_f32(&head)[..], want[..head.frames() * ch.min(2)], "{name}: Anfang");
            // Kurze Datei: der „Anfang“ ist schon alles
            let (all, rest) = load_head(&path, frames + 10).unwrap();
            assert_eq!((rest, all.frames()), (None, frames), "{name}: ganz gelesen");
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn streamed_wave_equals_preloaded() {
        use crate::synth::model::Wave;
        let d = dir("wave");
        let path = d.join("piano.flac");
        let s = signal(100_003, 2, 24);
        write_flac(&path, &s, 2, 24);
        let want = expected(&s, 2, 24);
        let w = Wave::lazy(path.clone());
        w.ensure_head();
        assert!(w.get().is_none(), "nur der Anfang");
        let head = w.playable().unwrap();
        assert!(head.more && head.total == 100_003);
        // Offline: das ganze Sample, im Hintergrund oder in diesem Thread geladen
        let full = w.wait_full().unwrap();
        assert!(full.is_growing() && full.complete());
        assert_eq!(full.frames(), 100_003);
        assert_eq!(as_f32(&full), want);
        assert_eq!(full.bytes(), 100_003 * 2 * 4, "24 Bit als 32-Bit-Gleitkomma");
        let _ = std::fs::remove_dir_all(&d);
    }
}
