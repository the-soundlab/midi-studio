//! Export: rendert MIDI-Dateien offline mit den SoundFonts und speichert sie als WAV, FLAC
//! oder MP3, einzeln oder als Stapel.
//!
//! Gerendert wird zuerst verlustfrei (32-Bit-Gleitkomma) in eine temporäre Datei. So ist die
//! lauteste Stelle bekannt, bevor geschrieben wird, und das Ergebnis lässt sich ohne
//! Übersteuerung normalisieren – wichtig bei Black MIDI, wo sich Tausende Stimmen aufaddieren.

use crate::limiter::Limiter;
use crate::midifile::{Song, Timeline, TlKind};
use crate::settings::SynthOptions;
use crate::synth::fontset::FontSet;
use crate::synth::{self, FxSettings};
use crate::sequencer;
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

/// Ziel beim Normalisieren: lauteste Stelle bei −1 dBFS
const NORMALIZE_TARGET: f32 = 0.891;

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Format {
    #[default]
    Wav16,
    Wav24,
    WavFloat,
    Flac16,
    Flac24,
    Mp3_128,
    Mp3_192,
    Mp3_256,
    Mp3_320,
}

impl Format {
    pub const ALL: [Format; 9] = [
        Format::Wav16,
        Format::Wav24,
        Format::WavFloat,
        Format::Flac16,
        Format::Flac24,
        Format::Mp3_128,
        Format::Mp3_192,
        Format::Mp3_256,
        Format::Mp3_320,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Format::Wav16 => tl!("WAV, 16 Bit (CD-Qualität)"),
            Format::Wav24 => tl!("WAV, 24 Bit"),
            Format::WavFloat => tl!("WAV, 32 Bit Gleitkomma"),
            Format::Flac16 => tl!("FLAC, 16 Bit (verlustfrei gepackt)"),
            Format::Flac24 => tl!("FLAC, 24 Bit (verlustfrei gepackt)"),
            Format::Mp3_128 => tl!("MP3, 128 kBit/s"),
            Format::Mp3_192 => tl!("MP3, 192 kBit/s"),
            Format::Mp3_256 => tl!("MP3, 256 kBit/s"),
            Format::Mp3_320 => tl!("MP3, 320 kBit/s"),
        }
    }

    pub fn ext(self) -> &'static str {
        match self {
            Format::Wav16 | Format::Wav24 | Format::WavFloat => "wav",
            Format::Flac16 | Format::Flac24 => "flac",
            _ => "mp3",
        }
    }

    fn mp3_bitrate(self) -> Option<mp3lame_encoder::Bitrate> {
        use mp3lame_encoder::Bitrate::*;
        match self {
            Format::Mp3_128 => Some(Kbps128),
            Format::Mp3_192 => Some(Kbps192),
            Format::Mp3_256 => Some(Kbps256),
            Format::Mp3_320 => Some(Kbps320),
            _ => None,
        }
    }

    /// Nach der Dateiendung (Kommandozeile)
    pub fn from_path(p: &Path) -> Format {
        match p.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).as_deref() {
            Some("flac") => Format::Flac16,
            Some("mp3") => Format::Mp3_192,
            _ => Format::Wav16,
        }
    }

    /// MP3 kennt höchstens 48 kHz
    pub fn max_rate(self) -> u32 {
        if self.mp3_bitrate().is_some() {
            48000
        } else {
            192000
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Split {
    /// Eine Datei mit allem
    #[default]
    Mix,
    /// Jeder MIDI-Kanal als eigene Datei (Stems)
    Channels,
    /// Beides
    Both,
}

impl Split {
    pub const ALL: [Split; 3] = [Split::Mix, Split::Channels, Split::Both];

    pub fn label(self) -> &'static str {
        match self {
            Split::Mix => tl!("Alles in einer Datei"),
            Split::Channels => tl!("Jeden MIDI-Kanal als eigene Datei"),
            Split::Both => tl!("Beides: Gesamtmischung und jeden Kanal einzeln"),
        }
    }
}

/// Klangeinstellungen fürs Offline-Rendern (wie im Einstellungsdialog)
#[derive(Clone, Copy)]
pub struct RenderOptions {
    pub fx: FxSettings,
    pub voices: usize,
    pub gain: f32,
    /// Black-MIDI-Modus mit Mindestanschlag
    pub black: Option<u8>,
    /// Interpolationsart (`synth::sinc`)
    pub interp: u8,
    /// Lo-Fi: Bit-Tiefe (0 = volle Qualität)
    pub bits: u8,
    /// Black-MIDI-Modus: Abtastrate des Synthesizers (0 = wie die Ausgabe)
    pub black_rate: u32,
    /// Nur Mono (beide Seiten gleich)
    pub mono: bool,
    /// Note-Off beendet nur die älteste Note einer Taste
    pub note_off_oldest: bool,
}

impl RenderOptions {
    pub fn from_settings(o: &SynthOptions) -> Self {
        RenderOptions {
            fx: o.fx(),
            voices: o.voices as usize,
            gain: o.gain_factor(),
            black: o.black(),
            interp: o.interp(),
            bits: o.bits(),
            // Gilt auch, wenn der Black-MIDI-Modus erst im Exportdialog eingeschaltet wird
            black_rate: if (8000..=48000).contains(&o.black_rate) { o.black_rate } else { 0 },
            mono: o.mono,
            note_off_oldest: o.note_off_oldest,
        }
    }
}

impl Default for RenderOptions {
    fn default() -> Self {
        Self::from_settings(&SynthOptions::default())
    }
}

#[derive(Clone)]
pub struct ExportOptions {
    pub format: Format,
    pub sample_rate: u32,
    pub normalize: bool,
    pub split: Split,
    pub overwrite: bool,
    pub render: RenderOptions,
}

pub enum Source {
    Path(PathBuf),
    /// Bereits geladen (zum Beispiel mit ungespeicherten Änderungen)
    Timeline(Arc<Timeline>),
}

/// Eine Datei des Stapels
pub struct Job {
    pub source: Source,
    /// Name der Ausgabedatei ohne Endung
    pub stem: String,
    pub out_dir: PathBuf,
}

pub struct Outcome {
    pub files: Vec<PathBuf>,
    pub report: String,
}

/// Bit je MIDI-Kanal, auf dem Noten vorkommen
pub fn used_channels(tl: &Timeline) -> u16 {
    tl.events.iter().fold(0u16, |m, e| match &e.kind {
        TlKind::Short(d, _) if d[0] & 0xF0 == 0x90 && d[2] > 0 => m | 1 << (d[0] & 0x0F),
        _ => m,
    })
}

// ---------------------------------------------------------------------------
// Durchgang 1: Rendern in eine temporäre Rohdatei
// ---------------------------------------------------------------------------

/// Temporäre Rohdatei (Stereo, f32, Little Endian); wird beim Verwerfen gelöscht
struct Raw {
    path: PathBuf,
    frames: u64,
    peak: f32,
    sq: f64,
    max_voices: usize,
    secs: f64,
}

impl Drop for Raw {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn temp_path() -> PathBuf {
    static N: AtomicU64 = AtomicU64::new(0);
    std::env::temp_dir().join(format!("MidiStudio-{}-{}.f32", std::process::id(), N.fetch_add(1, Ordering::Relaxed)))
}

fn io(e: std::io::Error) -> String {
    e.to_string()
}

/// Rendert die Zeitleiste; `mask` wählt die MIDI-Kanäle (Bit je Kanal), alle anderen
/// Kanalnachrichten entfallen. SysEx und Systemnachrichten gelten immer.
fn render_raw(
    tl: &Arc<Timeline>,
    fonts: Arc<FontSet>,
    sr: u32,
    opts: &RenderOptions,
    mask: u16,
    progress: &mut dyn FnMut(f64) -> bool,
) -> Result<Raw, String> {
    let t0 = std::time::Instant::now();
    // Black-MIDI-Modus mit niedrigerer Abtastrate: rechnen mit `rate`, hochrechnen auf `sr`
    let rate = if opts.black.is_some() && opts.black_rate > 0 && opts.black_rate < sr { opts.black_rate } else { sr };
    let mut low = (rate < sr).then(|| synth::lowrate::LowRate::new(rate as f32, sr as f32));
    // Klänge im Hintergrund vorauslesen; gerechnet wird trotzdem nur mit ganzen Samples
    let _prep = synth::prepare::Prep::start(fonts.clone(), tl.clone(), 0, false);
    let mut synth = synth::Synth::new(rate as f32, fonts);
    synth.set_fx(opts.fx);
    synth.set_max_voices(opts.voices);
    synth.gain = opts.gain;
    synth.set_black_midi(opts.black);
    synth.set_interpolation(opts.interp);
    synth.set_note_off_oldest(opts.note_off_oldest);
    // Offline: SFZ-Samples sofort laden, kein Überlastschutz
    synth.set_blocking_load(true);
    let keep = |b: &[u8]| match b.first() {
        Some(&s) if (0x80..0xF0).contains(&s) => mask & (1 << (s & 0x0F)) != 0,
        _ => true,
    };
    let mut seq = sequencer::Sequencer::new(tl.clone());
    let mut out = Vec::new();
    seq.seek(0.0, &mut out);
    for o in out.drain(..) {
        if keep(o.bytes()) {
            synth.midi(o.bytes());
        }
    }
    seq.playing = true;

    let path = temp_path();
    let file = File::create(&path).map_err(|e| tf!("Temporäre Datei {}: {}", path.display(), e))?;
    let mut raw = Raw { path, frames: 0, peak: 0.0, sq: 0.0, max_voices: 0, secs: 0.0 };
    let mut w = BufWriter::with_capacity(1 << 20, file);
    let block = 64usize;
    let mut l = vec![0f32; block];
    let mut r = vec![0f32; block];
    let mut bytes = Vec::with_capacity(block * 8);
    // Nach dem Ende weiterrechnen, bis Hall und Ausklang verstummt sind (höchstens 15 s)
    let min_tail = (sr as u64) / 4;
    let max_tail = sr as u64 * 15;
    let (mut after_end, mut quiet) = (0u64, 0u64);
    let report_every = (sr as u64 / 4).max(block as u64);
    let (mut at, mut offs) = (Vec::new(), Vec::new());
    loop {
        l.fill(0.0);
        r.fill(0.0);
        // Ereignisse samplegenau wie BASSMIDI: den Block an ihren Zeitpunkten teilen (mit
        // niedrigerer Black-MIDI-Abtastrate am Blockanfang)
        let mut pos = 0;
        if seq.playing {
            seq.advance_timed(block as f64 / sr as f64, &mut out, &mut at);
            let groups = if low.is_some() { 1 } else { synth.event_groups() };
            sequencer::sample_offsets(&at, sr as f64, block, groups, &mut offs);
            for (o, &off) in out.drain(..).zip(offs.iter()) {
                if off > pos {
                    synth.render(&mut l[pos..off], &mut r[pos..off]);
                    pos = off;
                }
                if keep(o.bytes()) {
                    synth.midi(o.bytes());
                }
            }
        } else {
            after_end += block as u64;
        }
        match low.as_mut() {
            Some(low) => low.render(&mut synth, &mut l, &mut r),
            None => synth.render(&mut l[pos..], &mut r[pos..]),
        }
        raw.max_voices = raw.max_voices.max(synth.voice_count());
        let mut bpeak = 0f32;
        for i in 0..block {
            let (a, b) = if opts.mono { ((l[i] + r[i]) * 0.5, (l[i] + r[i]) * 0.5) } else { (l[i], r[i]) };
            bpeak = bpeak.max(a.abs()).max(b.abs());
            raw.sq += (a * a + b * b) as f64;
            bytes.extend_from_slice(&a.to_le_bytes());
            bytes.extend_from_slice(&b.to_le_bytes());
        }
        w.write_all(&bytes).map_err(io)?;
        bytes.clear();
        raw.peak = raw.peak.max(bpeak);
        raw.frames += block as u64;
        if !seq.playing {
            // Verstummt: 80 dB unter der lautesten Stelle (bei sehr lauten Dateien sonst nie)
            let floor = (raw.peak * 1e-4).max(2e-5);
            quiet = if bpeak < floor { quiet + block as u64 } else { 0 };
            if (after_end >= min_tail && quiet >= min_tail) || after_end >= max_tail {
                break;
            }
        }
        if raw.frames % report_every < block as u64 && !progress((seq.pos / tl.duration.max(0.001)).min(1.0)) {
            return Err("Abgebrochen".into());
        }
    }
    w.flush().map_err(io)?;
    raw.secs = t0.elapsed().as_secs_f64();
    Ok(raw)
}

// ---------------------------------------------------------------------------
// Durchgang 2: Rohdatei in das Zielformat schreiben
// ---------------------------------------------------------------------------

/// Liest die Rohdatei blockweise und wendet Verstärkung und gegebenenfalls den Limiter an
struct Shaper {
    rd: BufReader<File>,
    gain: f32,
    limiter: Option<Limiter>,
    /// Anfang verwerfen, der nur aus der Verzögerung des Limiters besteht
    skip: usize,
    /// Am Ende so viele stille Frames nachschieben, damit die Verzögerung herauskommt
    flush: usize,
    eof: bool,
    bytes: Vec<u8>,
    /// Lo-Fi: Bit-Tiefe nach dem Limiter verringern (0 = unverändert)
    bits: u8,
}

impl Shaper {
    fn open(raw: &Raw, gain: f32, limit: bool, sr: u32) -> Result<Shaper, String> {
        let f = File::open(&raw.path).map_err(io)?;
        let limiter = limit.then(|| Limiter::new(sr as f32));
        let lat = limiter.as_ref().map_or(0, Limiter::latency);
        Ok(Shaper { rd: BufReader::with_capacity(1 << 20, f), gain, limiter, skip: lat, flush: lat, eof: false, bytes: Vec::new(), bits: 0 })
    }

    /// Liest bis zu `dst.len() / 2` Frames aus der Rohdatei (mit Verstärkung)
    fn read_raw(&mut self, dst: &mut [f32]) -> Result<usize, String> {
        self.bytes.resize(dst.len() * 4, 0);
        let mut got = 0;
        while got < self.bytes.len() {
            let n = self.rd.read(&mut self.bytes[got..]).map_err(io)?;
            if n == 0 {
                break;
            }
            got += n;
        }
        let frames = got / 8;
        for (i, c) in self.bytes[..frames * 8].as_chunks::<4>().0.iter().enumerate() {
            dst[i] = f32::from_le_bytes([c[0], c[1], c[2], c[3]]) * self.gain;
        }
        Ok(frames)
    }

    /// Füllt `dst` (verschachtelt L/R) ganz, nur am Ende weniger; gibt die Zahl der Frames
    /// zurück (0 = fertig). Mit Limiter gleich lang und zeitgleich wie die Rohdatei.
    fn read(&mut self, dst: &mut [f32]) -> Result<usize, String> {
        let want = dst.len() / 2;
        let mut filled = 0;
        while filled < want {
            let part = &mut dst[filled * 2..want * 2];
            let mut got = if self.eof { 0 } else { self.read_raw(part)? };
            if got == 0 {
                self.eof = true;
                got = self.flush.min(want - filled);
                if got == 0 {
                    break;
                }
                part[..got * 2].fill(0.0);
                self.flush -= got;
            }
            if let Some(lim) = self.limiter.as_mut() {
                lim.process_interleaved(&mut part[..got * 2]);
                let drop = self.skip.min(got);
                if drop > 0 {
                    part.copy_within(drop * 2..got * 2, 0);
                    self.skip -= drop;
                    got -= drop;
                }
            }
            if self.bits != 0 {
                for x in &mut part[..got * 2] {
                    *x = crate::synth::sinc::crush(*x, self.bits);
                }
            }
            filled += got;
        }
        Ok(filled)
    }
}

/// Dreiecksverteiltes Rauschen (TPDF) gegen Quantisierungsverzerrung bei 16 Bit
struct Dither(u32);

impl Dither {
    fn next(&mut self) -> f32 {
        let mut u = || {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 17;
            self.0 ^= self.0 << 5;
            self.0 as f32 / u32::MAX as f32
        };
        u() - u()
    }
}

fn to_i16(x: f32, d: &mut Dither) -> i32 {
    (x * 32767.0 + d.next()).round().clamp(-32768.0, 32767.0) as i32
}

fn to_i24(x: f32) -> i32 {
    (x * 8_388_607.0).round().clamp(-8_388_608.0, 8_388_607.0) as i32
}

/// `gain`: Verstärkung und Lo-Fi-Bit-Tiefe (0 = volle Qualität)
fn encode(raw: &Raw, out: &Path, fmt: Format, sr: u32, gain: (f32, u8), limit: bool, title: &str) -> Result<(), String> {
    let mut src = Shaper::open(raw, gain.0, limit, sr)?;
    src.bits = gain.1;
    match fmt {
        Format::Wav16 | Format::Wav24 | Format::WavFloat => write_wav(&mut src, out, fmt, sr),
        Format::Flac16 | Format::Flac24 => write_flac(&mut src, out, if fmt == Format::Flac16 { 16 } else { 24 }, sr, raw.frames),
        _ => write_mp3(&mut src, out, fmt, sr, title),
    }
}

fn write_wav(src: &mut Shaper, out: &Path, fmt: Format, sr: u32) -> Result<(), String> {
    let (bits, sample_format) = match fmt {
        Format::Wav16 => (16, hound::SampleFormat::Int),
        Format::Wav24 => (24, hound::SampleFormat::Int),
        _ => (32, hound::SampleFormat::Float),
    };
    let spec = hound::WavSpec { channels: 2, sample_rate: sr, bits_per_sample: bits, sample_format };
    let mut w = hound::WavWriter::create(out, spec).map_err(|e| e.to_string())?;
    let mut buf = vec![0f32; 8192];
    let mut d = Dither(0x9E37_79B9);
    loop {
        let n = src.read(&mut buf)?;
        if n == 0 {
            break;
        }
        for &x in &buf[..n * 2] {
            let r = match fmt {
                Format::Wav16 => w.write_sample(to_i16(x, &mut d) as i16),
                Format::Wav24 => w.write_sample(to_i24(x)),
                _ => w.write_sample(x),
            };
            r.map_err(|e| e.to_string())?;
        }
    }
    w.finalize().map_err(|e| e.to_string())
}

fn write_flac(src: &mut Shaper, out: &Path, bits: usize, sr: u32, total_frames: u64) -> Result<(), String> {
    use flacenc::component::{BitRepr, Stream};
    use flacenc::error::Verify;
    use flacenc::source::{Context, Fill, FrameBuf};
    let fe = |e: &dyn std::fmt::Debug| format!("FLAC: {e:?}");
    let cfg = flacenc::config::Encoder::default().into_verified().map_err(|e| fe(&e))?;
    let bs = cfg.block_size;
    let mut stream = Stream::new(sr as usize, 2, bits).map_err(|e| fe(&e))?;
    stream.stream_info_mut().set_block_sizes(bs, bs).map_err(|e| fe(&e))?;
    // Kopf vorab; Länge, Prüfsumme und Rahmengrößen werden am Ende nachgetragen (gleiche Länge).
    // update_frame_info zählt die Länge selbst mit.
    let mut sink = flacenc::bitsink::ByteSink::new();
    stream.write(&mut sink).map_err(|e| fe(&e))?;
    let mut f = BufWriter::with_capacity(1 << 20, File::create(out).map_err(io)?);
    f.write_all(sink.as_slice()).map_err(io)?;
    let mut fb = FrameBuf::with_size(2, bs).map_err(|e| fe(&e))?;
    let mut ctx = Context::new(bits, 2);
    let mut fl = vec![0f32; bs * 2];
    let mut ints = vec![0i32; bs * 2];
    let mut d = Dither(0x2545_F491);
    loop {
        let n = src.read(&mut fl)?;
        if n == 0 {
            break;
        }
        for i in 0..n * 2 {
            ints[i] = if bits == 16 { to_i16(fl[i], &mut d) } else { to_i24(fl[i]) };
        }
        fb.fill_interleaved(&ints[..n * 2]).map_err(|e| fe(&e))?;
        ctx.fill_interleaved(&ints[..n * 2]).map_err(|e| fe(&e))?;
        let frame = flacenc::encode_fixed_size_frame(&cfg, &fb, ctx.current_frame_number().unwrap_or(0), stream.stream_info())
            .map_err(|e| fe(&e))?;
        stream.stream_info_mut().update_frame_info(&frame);
        sink.clear();
        frame.write(&mut sink).map_err(|e| fe(&e))?;
        f.write_all(sink.as_slice()).map_err(io)?;
    }
    let info = stream.stream_info_mut();
    info.set_md5_digest(&ctx.md5_digest());
    info.set_total_samples(ctx.total_samples());
    debug_assert_eq!(ctx.total_samples() as u64, total_frames);
    // Feste Blockgröße (nur der letzte Block darf kürzer sein, zählt laut FLAC aber nicht mit)
    info.set_block_sizes(bs, bs).map_err(|e| fe(&e))?;
    sink.clear();
    stream.write(&mut sink).map_err(|e| fe(&e))?;
    let mut file = f.into_inner().map_err(|e| e.to_string())?;
    file.seek(SeekFrom::Start(0)).map_err(io)?;
    file.write_all(sink.as_slice()).map_err(io)?;
    Ok(())
}

fn write_mp3(src: &mut Shaper, out: &Path, fmt: Format, sr: u32, title: &str) -> Result<(), String> {
    use mp3lame_encoder::{Builder, FlushNoGap, Id3Tag, InterleavedPcm, Mode, Quality};
    let mut b = Builder::new().ok_or(crate::i18n::t("Der MP3-Kodierer konnte nicht starten"))?;
    let be = |e: mp3lame_encoder::BuildError| format!("MP3: {e}");
    b.set_num_channels(2).map_err(be)?;
    b.set_sample_rate(sr).map_err(be)?;
    b.set_brate(fmt.mp3_bitrate().unwrap_or(mp3lame_encoder::Bitrate::Kbps192)).map_err(be)?;
    b.set_mode(Mode::JointStereo).map_err(be)?;
    b.set_quality(Quality::NearBest).map_err(be)?;
    // ID3-Titel (LAME erwartet Latin-1)
    let latin1: Vec<u8> = title.chars().map(|c| if (c as u32) < 256 { c as u32 as u8 } else { b'?' }).collect();
    b.set_id3_tag(Id3Tag { title: &latin1, artist: b"", album: b"", album_art: b"", year: b"", comment: b"MIDI Studio" })
        .map_err(|e| format!("MP3: {e:?}"))?;
    let mut enc = b.build().map_err(be)?;
    let ee = |e: mp3lame_encoder::EncodeError| format!("MP3: {e}");
    let mut f = BufWriter::with_capacity(1 << 20, File::create(out).map_err(io)?);
    let frames = 4096;
    let mut pcm = vec![0f32; frames * 2];
    let mut mp3 = Vec::with_capacity(frames * 5 / 4 + 7200);
    loop {
        let n = src.read(&mut pcm)?;
        if n == 0 {
            break;
        }
        mp3.clear();
        mp3.reserve(n * 5 / 4 + 7200);
        enc.encode_to_vec(InterleavedPcm(&pcm[..n * 2]), &mut mp3).map_err(ee)?;
        f.write_all(&mp3).map_err(io)?;
    }
    mp3.clear();
    mp3.reserve(7200);
    enc.flush_to_vec::<FlushNoGap>(&mut mp3).map_err(ee)?;
    f.write_all(&mp3).map_err(io)?;
    let mut file = f.into_inner().map_err(|e| e.to_string())?;
    // LAME-Info-Rahmen (Länge, Verzögerung) an den Anfang der Audiodaten
    if enc.is_lame_tag_written() {
        let mut tag = Vec::with_capacity(enc.lame_tag_size());
        if enc.lame_tag_encode_to_vec(&mut tag).is_some() {
            file.seek(SeekFrom::Start(enc.id3v2_tag_size() as u64)).map_err(io)?;
            file.write_all(&tag).map_err(io)?;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Eine Datei, ein Stapel
// ---------------------------------------------------------------------------

/// Freier Dateiname: „Name.wav“, sonst „Name (2).wav“ usw.
fn target_path(dir: &Path, name: &str, ext: &str, overwrite: bool) -> PathBuf {
    let first = dir.join(format!("{name}.{ext}"));
    if overwrite || !first.exists() {
        return first;
    }
    (2..)
        .map(|i| dir.join(format!("{name} ({i}).{ext}")))
        .find(|p| !p.exists())
        .unwrap_or(first)
}

/// Zeichen, die Windows in Dateinamen nicht erlaubt, ersetzen
pub fn safe_name(s: &str) -> String {
    let t: String = s.chars().map(|c| if r#"<>:"/\|?*"#.contains(c) || c.is_control() { '_' } else { c }).collect();
    let t = t.trim().trim_end_matches('.').to_string();
    if t.is_empty() {
        "Export".into()
    } else {
        t
    }
}

fn load(source: &Source) -> Result<Arc<Timeline>, String> {
    match source {
        Source::Timeline(t) => Ok(t.clone()),
        Source::Path(p) => {
            let song = Song::load(p)?;
            Ok(Arc::new(Timeline::build(&song)))
        }
    }
}

/// Führt `f` für alle Indizes `0..n` auf bis zu `threads` Threads aus; Ergebnisse in Reihenfolge
fn par_map<T: Send>(n: usize, threads: usize, f: impl Fn(usize) -> T + Sync) -> Vec<T> {
    if threads <= 1 || n <= 1 {
        return (0..n).map(f).collect();
    }
    let next = AtomicUsize::new(0);
    let out: Mutex<Vec<Option<T>>> = Mutex::new((0..n).map(|_| None).collect());
    std::thread::scope(|s| {
        for _ in 0..threads.min(n) {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                if i >= n {
                    break;
                }
                let r = f(i);
                if let Ok(mut o) = out.lock() {
                    o[i] = Some(r);
                }
            });
        }
    });
    out.into_inner().unwrap_or_default().into_iter().flatten().collect()
}

/// Halbe Kernzahl: die andere Hälfte bleibt für Wiedergabe und Oberfläche frei
fn half_cores() -> usize {
    (std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4) / 2).max(1)
}

/// Exportiert eine Datei mit allen Durchgängen; `progress` bekommt 0..1 und kann abbrechen
pub fn export_one(job: &Job, fonts: &Arc<FontSet>, opts: &ExportOptions, progress: &mut (dyn FnMut(f64) -> bool + Send)) -> Result<Outcome, String> {
    export_one_with(job, fonts, opts, half_cores(), progress)
}

/// Wie `export_one`; die Durchgänge (Gesamtmischung, einzelne Kanäle) laufen auf bis zu
/// `threads` Threads gleichzeitig
fn export_one_with(
    job: &Job,
    fonts: &Arc<FontSet>,
    opts: &ExportOptions,
    threads: usize,
    progress: &mut (dyn FnMut(f64) -> bool + Send),
) -> Result<Outcome, String> {
    let tl = load(&job.source)?;
    let fmt = opts.format;
    let sr = opts.sample_rate.clamp(8000, fmt.max_rate());
    let used = used_channels(&tl);
    // Durchgänge: (Kanal oder None für die Gesamtmischung, Kanalmaske)
    let mut passes: Vec<(Option<u8>, u16)> = Vec::new();
    if opts.split != Split::Channels || used == 0 {
        passes.push((None, 0xFFFF));
    }
    if opts.split != Split::Mix {
        passes.extend((0..16u8).filter(|c| used & (1 << c) != 0).map(|c| (Some(c), 1u16 << c)));
    }
    let n = passes.len();
    // Fortschritt je Durchgang; Rendern zählt 90 %, Schreiben 10 %
    let state = Mutex::new((vec![0f64; n], 0usize, progress));
    let failed = AtomicBool::new(false);
    let report_progress = |k: Option<usize>, p: f64| -> bool {
        let Ok(mut s) = state.lock() else { return false };
        let (parts, written, cb) = &mut *s;
        match k {
            Some(k) => parts[k] = p,
            None => *written += 1,
        }
        let total = parts.iter().sum::<f64>() / n as f64 * 0.9 + *written as f64 / n as f64 * 0.1;
        cb(total) && !failed.load(Ordering::Relaxed)
    };
    let raws: Vec<Result<Raw, String>> = par_map(n, threads, |k| {
        let r = render_raw(&tl, fonts.clone(), sr, &opts.render, passes[k].1, &mut |p| report_progress(Some(k), p));
        if r.is_err() {
            failed.store(true, Ordering::Relaxed);
        }
        r
    });
    let mut ok = Vec::with_capacity(n);
    for r in raws {
        ok.push(r?);
    }
    let raws = ok;
    // Ein gemeinsamer Faktor für alle Dateien dieses Lieds, damit die Kanäle zueinander passen
    let peak = raws.iter().map(|r| r.peak).fold(0f32, f32::max);
    let gain = if opts.normalize && peak > 1e-6 { NORMALIZE_TARGET / peak } else { 1.0 };
    std::fs::create_dir_all(&job.out_dir).map_err(|e| tf!("Ordner {}: {}", job.out_dir.display(), e))?;
    // Zielnamen vorab vergeben (nacheinander, damit sich gleichzeitige Durchgänge nicht in die Quere kommen)
    let names: Vec<(String, PathBuf)> = passes
        .iter()
        .map(|(ch, _)| {
            let name = match ch {
                None => job.stem.clone(),
                // Einzelspuren: „Lied - Kanal 01“ bzw. „Song - Channel 01“
                Some(c) => format!("{} - {} {:02}", job.stem, crate::i18n::t("Kanal"), c + 1),
            };
            let out = target_path(&job.out_dir, &name, fmt.ext(), opts.overwrite);
            (name, out)
        })
        .collect();
    // Ohne Normalisieren begrenzen wie bei der Wiedergabe; 32-Bit-Gleitkomma
    // darf über 0 dBFS hinaus und bleibt unverändert
    let limit = !opts.normalize && fmt != Format::WavFloat;
    let written: Vec<Result<(), String>> = par_map(n, threads, |k| {
        let (name, out) = &names[k];
        // Erst unter vorläufigem Namen schreiben: kein halbfertiges Ergebnis bei Fehler oder Abbruch
        let part = out.with_extension(format!("{}.part", fmt.ext()));
        if let Err(e) = encode(&raws[k], &part, fmt, sr, (gain, opts.render.bits), limit, name) {
            let _ = std::fs::remove_file(&part);
            return Err(e);
        }
        if out.exists() {
            let _ = std::fs::remove_file(out);
        }
        std::fs::rename(&part, out).map_err(|e| format!("{}: {e}", out.display()))?;
        report_progress(None, 0.0);
        Ok(())
    });
    for r in written {
        r?;
    }
    let mut report = String::new();
    for (k, raw) in raws.iter().enumerate() {
        report += &tf!(
            "{}Gerendert: {} s Audio in {} s, Spitze {}, RMS {}, höchstens {} Stimmen\n",
            passes[k].0.map(|c| tf!("Kanal {}: ", c + 1)).unwrap_or_default(),
            crate::i18n::dec(format!("{:.1}", raw.frames as f64 / sr as f64)),
            crate::i18n::dec(format!("{:.2}", raw.secs)),
            crate::i18n::dec(format!("{:.3}", raw.peak)),
            crate::i18n::dec(format!("{:.4}", (raw.sq / (raw.frames.max(1) * 2) as f64).sqrt())),
            raw.max_voices
        );
    }
    if opts.normalize {
        report += &tf!(
            "Normalisiert: Faktor {} ({} dB)\n",
            crate::i18n::dec(format!("{gain:.3}")),
            crate::i18n::dec(format!("{:+.1}", 20.0 * gain.log10()))
        );
    }
    let cancelled = state.lock().map(|mut s| !(s.2)(1.0)).unwrap_or(false);
    let files = names.into_iter().map(|(_, out)| out).collect();
    if cancelled {
        // Abbruch während des Schreibens: fertige Dateien bleiben, gemeldet wird der Abbruch
        return Err("Abgebrochen".into());
    }
    Ok(Outcome { files, report })
}

pub enum BatchMsg {
    /// Gesamtfortschritt 0..1 und wie viele Dateien fertig sind
    Progress(f64, usize),
    /// Datei Nummer `index` ist fertig
    FileDone(usize, Result<Outcome, String>),
    Finished,
}

/// Exportiert alle Dateien; mehrere gleichzeitig, damit auch kleine Dateien alle Kerne nutzen.
/// Blockiert bis zum Ende (in einem eigenen Thread aufrufen).
pub fn run_batch(jobs: Vec<Job>, fonts: Arc<FontSet>, opts: ExportOptions, cancel: Arc<AtomicBool>, send: impl Fn(BatchMsg) + Sync) {
    let n = jobs.len();
    let workers = n.min(half_cores().min(6));
    // Übrige Threads für die Durchgänge einer Datei (Einzelkanäle)
    let pass_threads = (half_cores() / workers.max(1)).max(1);
    let next = AtomicUsize::new(0);
    let done = AtomicUsize::new(0);
    let parts = Mutex::new(vec![0f64; n]);
    let report = |i: usize, p: f64| {
        let total = {
            let Ok(mut v) = parts.lock() else { return };
            v[i] = p;
            v.iter().sum::<f64>() / n.max(1) as f64
        };
        send(BatchMsg::Progress(total, done.load(Ordering::Relaxed)));
    };
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                if i >= n || cancel.load(Ordering::Relaxed) {
                    break;
                }
                let r = export_one_with(&jobs[i], &fonts, &opts, pass_threads, &mut |p| {
                    report(i, p);
                    !cancel.load(Ordering::Relaxed)
                });
                done.fetch_add(1, Ordering::Relaxed);
                report(i, 1.0);
                send(BatchMsg::FileDone(i, r));
            });
        }
    });
    send(BatchMsg::Finished);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::synth::fontset::SoundFontEntry;

    fn test_dir(name: &str) -> PathBuf {
        crate::testutil::test_dir(&format!("export-{name}"))
    }

    /// SFZ mit einem Sinus und ein kurzes Lied auf zwei Kanälen
    fn setup(dir: &Path) -> (Arc<FontSet>, Arc<Timeline>) {
        let spec = hound::WavSpec { channels: 1, sample_rate: 44100, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
        let mut w = hound::WavWriter::create(dir.join("sinus.wav"), spec).unwrap();
        for i in 0..44100 {
            w.write_sample(((i as f32 * 440.0 * std::f32::consts::TAU / 44100.0).sin() * 16000.0) as i16).unwrap();
        }
        w.finalize().unwrap();
        std::fs::write(dir.join("t.sfz"), "<region> sample=sinus.wav pitch_keycenter=69 loop_mode=loop_continuous loop_start=0 loop_end=44099\n").unwrap();
        let fonts = Arc::new(FontSet::load(&[SoundFontEntry::new(dir.join("t.sfz"))], |_, _, _| {}));
        // Typ 0, 480 Ticks je Viertel, 120 BPM: Kanal 1 Note 69 und Kanal 3 Note 57, je 1 s
        let mut trk = Vec::new();
        trk.extend_from_slice(&[0x00, 0xB0, 91, 0, 0x00, 0xB2, 91, 0, 0x00, 0xB0, 93, 0, 0x00, 0xB2, 93, 0]);
        trk.extend_from_slice(&[0x00, 0x90, 69, 100, 0x00, 0x92, 57, 100]);
        trk.extend_from_slice(&[0x87, 0x40, 0x80, 69, 0, 0x00, 0x82, 57, 0]);
        trk.extend_from_slice(&[0x00, 0xFF, 0x2F, 0x00]);
        let mut smf = b"MThd\0\0\0\x06\0\0\0\x01\x01\xE0MTrk".to_vec();
        smf.extend_from_slice(&(trk.len() as u32).to_be_bytes());
        smf.extend_from_slice(&trk);
        std::fs::write(dir.join("lied.mid"), smf).unwrap();
        let song = Song::load(&dir.join("lied.mid")).unwrap();
        (fonts, Arc::new(Timeline::build(&song)))
    }

    fn opts(format: Format, split: Split, normalize: bool) -> ExportOptions {
        ExportOptions { format, sample_rate: 44100, normalize, split, overwrite: false, render: RenderOptions::default() }
    }

    #[test]
    fn all_formats_write_readable_files() {
        let dir = test_dir("formats");
        let (fonts, tl) = setup(&dir);
        for fmt in [Format::Wav16, Format::Wav24, Format::WavFloat, Format::Flac16, Format::Flac24, Format::Mp3_192] {
            let job = Job { source: Source::Timeline(tl.clone()), stem: format!("lied-{fmt:?}"), out_dir: dir.clone() };
            let out = export_one(&job, &fonts, &opts(fmt, Split::Mix, true), &mut |_| true).unwrap();
            assert_eq!(out.files.len(), 1);
            let f = &out.files[0];
            assert_eq!(f.extension().unwrap(), fmt.ext());
            let len = std::fs::metadata(f).unwrap().len();
            match fmt {
                Format::Wav16 | Format::Wav24 | Format::WavFloat => {
                    let r = hound::WavReader::open(f).unwrap();
                    let s = r.spec();
                    assert_eq!((s.channels, s.sample_rate), (2, 44100));
                    // 1 s Note plus Ausklang
                    let secs = r.duration() as f64 / 44100.0;
                    assert!((1.0..3.0).contains(&secs), "{fmt:?}: {secs} s");
                }
                Format::Flac16 | Format::Flac24 => {
                    let mut r = claxon::FlacReader::open(f).unwrap();
                    let info = r.streaminfo();
                    assert_eq!((info.channels, info.sample_rate), (2, 44100));
                    let bits = info.bits_per_sample;
                    let samples: Vec<i32> = r.samples().map(|s| s.unwrap()).collect();
                    assert_eq!(samples.len() as u64, info.samples.unwrap() * 2, "alle Samples lesbar");
                    // Normalisiert: lauteste Stelle bei −1 dBFS
                    let peak = samples.iter().map(|s| s.unsigned_abs()).max().unwrap() as f64 / (1u64 << (bits - 1)) as f64;
                    assert!((peak - 0.891).abs() < 0.01, "{fmt:?}: Spitze {peak}");
                }
                _ => {
                    let data = std::fs::read(f).unwrap();
                    assert!(data.starts_with(b"ID3"), "ID3-Kopf vorhanden");
                    // 192 kBit/s × ~1,5 s ≈ 36 kB
                    assert!(len > 20_000, "MP3 hat Inhalt: {len} Bytes");
                    assert!(data.windows(4).any(|w| w == b"Info" || w == b"Xing"), "LAME-Info-Rahmen");
                }
            }
            assert!(!f.with_extension(format!("{}.part", fmt.ext())).exists());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn flac_is_lossless() {
        let dir = test_dir("flac");
        let path = dir.join("x.f32");
        // Länge kein Vielfaches der Blockgröße: der letzte Block ist kürzer
        let frames = 10_007usize;
        let wave = |i: usize| (i as f32 / 37.0).sin() * 0.5;
        let mut bytes = Vec::new();
        for i in 0..frames {
            bytes.extend_from_slice(&wave(i).to_le_bytes());
            bytes.extend_from_slice(&(-wave(i) * 0.5).to_le_bytes());
        }
        std::fs::write(&path, bytes).unwrap();
        let raw = Raw { path, frames: frames as u64, peak: 0.5, sq: 0.0, max_voices: 0, secs: 0.0 };
        for bits in [16u32, 24] {
            let out = dir.join(format!("x{bits}.flac"));
            let fmt = if bits == 16 { Format::Flac16 } else { Format::Flac24 };
            encode(&raw, &out, fmt, 44100, (1.0, 0), false, "x").unwrap();
            let mut r = claxon::FlacReader::open(&out).unwrap();
            let info = r.streaminfo();
            assert_eq!(info.samples, Some(frames as u64), "Länge im Kopf");
            assert_eq!((info.min_block_size, info.max_block_size), (4096, 4096), "feste Blockgröße");
            let full = (1i64 << (bits - 1)) as f32;
            let lsb_tolerance = if bits == 16 { 2 } else { 1 };
            let samples: Vec<i32> = r.samples().map(|s| s.unwrap()).collect();
            assert_eq!(samples.len(), frames * 2);
            for (i, s) in samples.chunks(2).enumerate() {
                let (l, rr) = ((wave(i) * (full - 1.0)).round() as i32, (-wave(i) * 0.5 * (full - 1.0)).round() as i32);
                assert!((s[0] - l).abs() <= lsb_tolerance && (s[1] - rr).abs() <= lsb_tolerance, "{bits} Bit, Frame {i}: {s:?} statt {l}, {rr}");
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn limiter_keeps_length_and_timing() {
        let dir = test_dir("limit");
        let path = dir.join("x.f32");
        // 1 s leise, 1 s viel zu laut, dann wieder leise; Länge kein Vielfaches der Puffer
        let frames = 3 * 44100 + 123;
        let wave = |i: usize| (i as f32 / 23.0).sin() * if (44100..88200).contains(&i) { 2.5 } else { 0.3 };
        let mut bytes = Vec::new();
        for i in 0..frames {
            bytes.extend_from_slice(&wave(i).to_le_bytes());
            bytes.extend_from_slice(&(-wave(i)).to_le_bytes());
        }
        std::fs::write(&path, bytes).unwrap();
        let raw = Raw { path, frames: frames as u64, peak: 2.5, sq: 0.0, max_voices: 0, secs: 0.0 };
        let out = dir.join("x.wav");
        encode(&raw, &out, Format::WavFloat, 44100, (1.0, 0), true, "x").unwrap();
        let s: Vec<f32> = hound::WavReader::open(&out).unwrap().samples::<f32>().map(|s| s.unwrap()).collect();
        assert_eq!(s.len(), frames * 2, "gleich lang wie die Rohdaten");
        let max = s.iter().fold(0f32, |m, x| m.max(x.abs()));
        assert!(max <= crate::limiter::CEILING && max > 0.85, "Spitze {max}");
        // Leiser Anfang unverändert und zeitgleich (bis kurz vor dem lauten Teil)
        for i in 0..44100 - 100 {
            assert_eq!((s[i * 2], s[i * 2 + 1]), (wave(i), -wave(i)), "Frame {i}");
        }
        // Am Ende wieder volle Lautstärke, ohne Versatz
        for i in frames - 4410..frames {
            assert!((s[i * 2] - wave(i)).abs() < 1e-3, "Frame {i}: {} statt {}", s[i * 2], wave(i));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn channels_are_split_and_sum_to_the_mix() {
        let dir = test_dir("split");
        let (fonts, tl) = setup(&dir);
        assert_eq!(used_channels(&tl), 0b101);
        let job = Job { source: Source::Timeline(tl.clone()), stem: "lied".into(), out_dir: dir.clone() };
        let out = export_one(&job, &fonts, &opts(Format::WavFloat, Split::Both, false), &mut |_| true).unwrap();
        let names: Vec<String> = out.files.iter().map(|f| f.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["lied.wav", "lied - Kanal 01.wav", "lied - Kanal 03.wav"]);
        let read = |p: &Path| -> Vec<f32> { hound::WavReader::open(p).unwrap().samples::<f32>().map(|s| s.unwrap()).collect() };
        let (mix, a, b) = (read(&out.files[0]), read(&out.files[1]), read(&out.files[2]));
        // Ohne Normalisieren und ohne Übersteuerung: Kanäle addiert ergeben die Mischung
        let n = mix.len().min(a.len()).min(b.len());
        let err = (0..n).map(|i| (mix[i] - a[i] - b[i]).abs()).fold(0f32, f32::max);
        let peak = mix.iter().fold(0f32, |m, x| m.max(x.abs()));
        assert!(peak > 0.05);
        assert!(err < peak * 0.02, "Summe der Kanäle weicht um {err} ab (Spitze {peak})");
        // Kein Überschreiben: zweiter Export bekommt „(2)“
        let out2 = export_one(&job, &fonts, &opts(Format::WavFloat, Split::Mix, false), &mut |_| true).unwrap();
        assert_eq!(out2.files[0].file_name().unwrap(), "lied (2).wav");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn batch_exports_every_file_and_can_be_cancelled() {
        let dir = test_dir("batch");
        let (fonts, _) = setup(&dir);
        let jobs = |n: usize| -> Vec<Job> {
            (0..n).map(|i| Job { source: Source::Path(dir.join("lied.mid")), stem: format!("lied{i}"), out_dir: dir.join("aus") }).collect()
        };
        let results = Mutex::new(Vec::new());
        let finished = AtomicBool::new(false);
        run_batch(jobs(5), fonts.clone(), opts(Format::Flac16, Split::Mix, true), Arc::new(AtomicBool::new(false)), |m| match m {
            BatchMsg::FileDone(i, r) => results.lock().unwrap().push((i, r.is_ok())),
            BatchMsg::Finished => finished.store(true, Ordering::Relaxed),
            BatchMsg::Progress(p, _) => assert!((0.0..=1.0001).contains(&p)),
        });
        let mut r = results.into_inner().unwrap();
        r.sort();
        assert_eq!(r, (0..5).map(|i| (i, true)).collect::<Vec<_>>());
        assert!(finished.load(Ordering::Relaxed));
        assert_eq!(std::fs::read_dir(dir.join("aus")).unwrap().count(), 5);
        // Abbrechen vor dem Start: nichts wird exportiert, Ende wird trotzdem gemeldet
        let cancelled = Arc::new(AtomicBool::new(true));
        let count = AtomicUsize::new(0);
        run_batch(jobs(3), fonts, opts(Format::Wav16, Split::Mix, true), cancelled, |m| {
            if let BatchMsg::FileDone(..) = m {
                count.fetch_add(1, Ordering::Relaxed);
            }
        });
        assert_eq!(count.load(Ordering::Relaxed), 0);
        assert!(std::fs::read_dir(dir.join("aus")).unwrap().all(|e| !e.unwrap().path().to_string_lossy().ends_with(".part")));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
