//! Klangmaschine: verbindet Sequenzer, die beiden internen Synthesizer (Player und
//! Instrument) und die MIDI-Ausgänge.

use crate::limiter::Limiter;
use crate::midifile::Timeline;
use crate::midiio::PortHub;
use crate::recorder::{Click, RecPlan, Recorder};
use crate::sequencer::{Out, Sequencer};
use crate::synth::fontset::FontSet;
use crate::synth::prepare::Prep;
use crate::synth::Synth;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub enum Output {
    /// Eigener SoundFont-Synthesizer
    #[default]
    Internal,
    /// Windows-MIDI-Ausgang
    Port(String),
}

impl Output {
    pub fn label(&self) -> String {
        match self {
            Output::Internal => crate::i18n::t("Interner SoundFont-Synthesizer").into(),
            Output::Port(n) => n.clone(),
        }
    }
}

/// Kanalmixer des Players: wirkt nur auf die Wiedergabe, nie auf die Datei
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct ChannelMix {
    pub on: bool,
    /// Lautstärke je Kanal in Prozent
    pub level: [u8; 16],
    pub mute: [bool; 16],
    pub solo: [bool; 16],
}

impl Default for ChannelMix {
    fn default() -> Self {
        ChannelMix { on: false, level: [100; 16], mute: [false; 16], solo: [false; 16] }
    }
}

impl ChannelMix {
    /// Wäre der Kanal nach Stumm und Solo zu hören (ohne den Hauptschalter)?
    pub fn audible(&self, ch: usize) -> bool {
        if self.solo.contains(&true) {
            self.solo[ch]
        } else {
            !self.mute[ch]
        }
    }

    /// Reglerstellung 0..1; die Lautstärke fällt mit ihrem Quadrat, wie beim Lautstärkeregler
    fn factor(&self, ch: usize) -> f32 {
        match self.on {
            false => 1.0,
            true if self.audible(ch) => self.level[ch].min(100) as f32 / 100.0,
            true => 0.0,
        }
    }
}

pub struct Engine {
    /// Kanalmixer des Players
    mix: ChannelMix,
    /// Lautstärkeausgleich: Ziel und gerade wirksamer Faktor (nur eingebauter Synthesizer)
    level: f32,
    level_now: f32,
    /// Abtastrate des Audiogeräts
    pub sr: f32,
    /// Gewünschte Abtastrate des Synthesizers (0 = wie das Audiogerät) und die wirksame
    synth_rate: u32,
    synth_sr: f32,
    /// Umrechnung von der Synthesizer- auf die Geräterate, wenn sie verschieden sind
    resampler: Option<crate::synth::resample::Resampler>,
    /// Nur Mono ausgeben
    mono: bool,
    /// MIDI-Ereignisse nur am Anfang jedes Audioblocks verarbeiten (ohne „asynchrone“ Verarbeitung)
    sync_events: bool,
    fonts: Arc<FontSet>,
    pub player: Synth,
    pub inst: Synth,
    pub seq: Option<Sequencer>,
    pub player_out: Output,
    pub inst_out: Output,
    /// Lautstärke des Players 0..1
    pub volume: f32,
    pub muted: bool,
    /// Ausgangspegel (Spitze) der letzten Blöcke, für die Anzeige
    pub peak: f32,
    /// Hält die Summe aus Player und Instrument unter −1 dBFS
    limiter: Limiter,
    /// Lo-Fi: Bit-Tiefe der Ausgabe (0 = volle Qualität)
    bits: u8,
    /// Black-MIDI-Modus: Abtastrate des Players (0 = wie die Ausgabe)
    black_rate: u32,
    /// Hochrechnung, solange der Player mit niedrigerer Abtastrate läuft
    low: Option<crate::synth::lowrate::LowRate>,
    /// MIDI-Ausgang des Players: Kanallautstärke (Regler 7), wie das Lied sie setzt.
    /// Gesendet wird sie mit Lautstärkeregler und Stumm verrechnet.
    port_cc7: [u8; 16],
    seq_buf: Vec<Out>,
    /// Zeitpunkte (Sekunden ab Blockbeginn) und Versatz in Abtastwerten zu `seq_buf`
    seq_at: Vec<f64>,
    seq_offs: Vec<usize>,
    buf: [Vec<f32>; 4],
    /// Lädt die Klänge des Lieds im Voraus (nur für den eingebauten Synthesizer)
    prep: Option<Prep>,
    /// Der Player wartet auf Klänge und steht so lange still
    holding: bool,
    /// Die SoundFonts werden gerade gelesen: ohne geladene SoundFont beginnt noch kein Lied
    pub fonts_loading: bool,
    /// Aufnahme im Track-Editor (None: keine)
    rec: Option<Recorder>,
    /// Metronom während der Aufnahme
    metronome: bool,
    /// Vorzähler: verbleibende Liedsekunden bis zum Einsatz, Länge eines Schlags, Zahl der Schläge
    count_in: f64,
    count_beat: f64,
    count_beats: u32,
    click: Click,
    /// Der Vorzähler ist in diesem Block abgelaufen: das Lied beginnt mit dem nächsten
    count_done: bool,
    /// Punch-in: die A-B-Schleife ruht während der Aufnahme (hier gemerkt); bei B ist Schluss
    rec_loop: Option<(f64, f64)>,
    punch_done: bool,
    /// Gerechnete Liedstelle beim vorigen Audioblock der Aufnahme
    rec_prev: f64,
    /// Verzögerung externer MIDI-Ausgänge in Sekunden (Aufnahme und Metronom)
    out_delay: f64,
    /// Liedstelle am Ende des vorigen Audioblocks (Schläge des Metronoms dazwischen)
    metro_last: f64,
    beats: Vec<(f64, bool)>,
    song_beats: Vec<(f64, bool)>,
    /// Metronom auch bei normaler Wiedergabe
    metro_play: bool,
    /// Noteneingabe: hier landen die Noten, die das Instrument spielt (None: aus)
    pub step_tap: Option<Vec<[u8; 3]>>,
}

/// So viele Sekunden Musik müssen geladen sein, damit ein wartender Player losläuft …
const START_AHEAD: f64 = 3.0;
/// … und so knapp vor einem fehlenden Klang hält ein laufender an
const HOLD_AHEAD: f64 = 0.02;
/// Zeitkonstante in Sekunden, mit der sich ein neuer Lautstärkeausgleich einstellt
const LEVEL_GLIDE: f32 = 0.6;

pub type Shared = Arc<Mutex<Engine>>;

pub fn lock(s: &Shared) -> MutexGuard<'_, Engine> {
    s.lock().unwrap_or_else(|e| e.into_inner())
}

/// Gedrückte Tasten des Instruments (für die Klaviatur-Anzeige)
pub static KEYS: [AtomicU8; 128] = [const { AtomicU8::new(0) }; 128];
pub static KEYS_DIRTY: AtomicBool = AtomicBool::new(false);

fn track_keys(msg: &[u8]) {
    if msg.len() < 3 {
        return;
    }
    let k = (msg[1] & 0x7F) as usize;
    match msg[0] & 0xF0 {
        0x90 if msg[2] > 0 => {
            let _ = KEYS[k].try_update(Ordering::Relaxed, Ordering::Relaxed, |v| Some(v.saturating_add(1)));
            KEYS_DIRTY.store(true, Ordering::Relaxed);
        }
        0x80 | 0x90 => {
            let _ = KEYS[k].try_update(Ordering::Relaxed, Ordering::Relaxed, |v| Some(v.saturating_sub(1)));
            KEYS_DIRTY.store(true, Ordering::Relaxed);
        }
        0xB0 if msg[1] == 123 || msg[1] == 120 => {
            for key in KEYS.iter() {
                key.store(0, Ordering::Relaxed);
            }
            KEYS_DIRTY.store(true, Ordering::Relaxed);
        }
        _ => {}
    }
}

impl Engine {
    pub fn new(fonts: Arc<FontSet>) -> Engine {
        let sr = 48000.0;
        let mut inst = Synth::new(sr, fonts.clone());
        inst.set_live(true);
        Engine {
            mix: ChannelMix::default(),
            level: 1.0,
            level_now: 1.0,
            sr,
            synth_rate: 0,
            synth_sr: sr,
            resampler: None,
            mono: false,
            sync_events: false,
            player: Synth::new(sr, fonts.clone()),
            fonts,
            inst,
            seq: None,
            player_out: Output::Internal,
            inst_out: Output::Internal,
            volume: 0.8,
            muted: false,
            peak: 0.0,
            limiter: Limiter::new(sr),
            bits: 0,
            black_rate: 0,
            low: None,
            port_cc7: [100; 16],
            seq_buf: Vec::with_capacity(256),
            seq_at: Vec::with_capacity(256),
            seq_offs: Vec::with_capacity(256),
            buf: [Vec::new(), Vec::new(), Vec::new(), Vec::new()],
            prep: None,
            holding: false,
            fonts_loading: false,
            rec: None,
            metronome: false,
            count_in: 0.0,
            count_beat: 0.5,
            count_beats: 0,
            click: Click::default(),
            count_done: false,
            rec_loop: None,
            punch_done: false,
            rec_prev: 0.0,
            out_delay: 0.0,
            metro_last: 0.0,
            beats: Vec::with_capacity(8),
            song_beats: Vec::with_capacity(8),
            metro_play: false,
            step_tap: None,
        }
    }

    /// Lädt die Klänge des Lieds neu voraus. Mit `gate` wartet der Player darauf.
    fn prepare(&mut self, gate: bool) {
        self.prep = match (&self.seq, &self.player_out) {
            (Some(s), Output::Internal) => Some(Prep::start(self.fonts.clone(), s.timeline.clone(), s.transpose, gate)),
            _ => None,
        };
        self.holding = false;
    }

    /// Muss der Player vor den nächsten `secs` Sekunden noch auf Klänge warten?
    fn must_hold(&mut self, secs: f64) -> bool {
        let (Some(p), Some(s)) = (&self.prep, &self.seq) else { return false };
        if self.fonts_loading && self.fonts.fonts.is_empty() {
            self.holding = true;
            return true;
        }
        let ahead = if self.holding { START_AHEAD } else { HOLD_AHEAD + secs };
        self.holding = p.ready_until() <= s.pos + ahead * s.speed.max(1.0);
        self.holding
    }

    /// Während der Player auf Klänge wartet: (geladene, benötigte) Samples
    pub fn waiting(&self) -> Option<(usize, usize)> {
        (self.holding && self.is_playing()).then(|| self.prep.as_ref().map(|p| p.progress())).flatten()
    }

    /// Lied um Halbtöne verschieben; dafür können andere Samples nötig sein
    pub fn set_transpose(&mut self, n: i32) {
        if let Some(s) = self.seq.as_mut() {
            if s.transpose != n {
                s.transpose = n;
                self.prepare(false);
            }
        }
    }

    /// Neue Abtastrate des Audiogeräts
    pub fn set_sample_rate(&mut self, sr: f32) {
        self.sr = sr;
        self.limiter = Limiter::new(sr);
        self.resampler = None;
        self.apply_rates();
    }

    /// Abtastraten von Synthesizer und Player nach den Einstellungen; ein Wechsel beendet nur die
    /// klingenden Töne, Instrumente und Regler bleiben.
    fn apply_rates(&mut self) {
        let synth = if self.synth_rate > 0 { self.synth_rate as f32 } else { self.sr };
        let changed = (synth - self.synth_sr).abs() > 0.5;
        self.synth_sr = synth;
        self.inst.set_sample_rate(synth);
        if (synth - self.sr).abs() < 0.5 {
            self.resampler = None;
        } else if changed || self.resampler.is_none() {
            self.resampler = Some(crate::synth::resample::Resampler::new(synth, self.sr));
        }
        if changed {
            self.low = None;
        }
        self.apply_player_rate();
    }

    /// Player mit der Rate des Synthesizers oder (Black-MIDI-Modus) mit der gewählten niedrigeren Rate
    fn apply_player_rate(&mut self) {
        let full = self.synth_sr;
        let rate = if self.black_rate > 0 && (self.black_rate as f32) < full - 1.0 { self.black_rate as f32 } else { full };
        let changed = (self.player.sample_rate() - rate).abs() > 0.5;
        self.player.set_sample_rate(rate);
        if rate < full {
            if changed || self.low.is_none() {
                self.low = Some(crate::synth::lowrate::LowRate::new(rate, full));
            }
        } else {
            self.low = None;
        }
    }

    /// Abtastrate, mit der der Synthesizer gerade rechnet
    pub fn synth_rate(&self) -> f32 {
        self.synth_sr
    }

    pub fn set_fonts(&mut self, fonts: Arc<FontSet>) {
        self.player.set_fonts(fonts.clone());
        self.inst.set_fonts(fonts.clone());
        self.fonts = fonts;
        self.fonts_loading = false;
        self.prepare(true);
    }

    /// Nur die Effekte übernehmen (Effekte-Menü), ohne Stimmen oder Abtastrate anzufassen
    pub fn set_fx(&mut self, o: &crate::settings::SynthOptions) {
        self.player.set_fx(o.fx());
        self.inst.set_fx(o.fx());
    }

    /// Systemmodus sowie Halltyp und Chorusart, die die laufende Datei verlangt
    pub fn file_fx_info(&self) -> (crate::synth::SysMode, Option<&'static str>, Option<&'static str>) {
        if self.player_out != Output::Internal {
            return (crate::synth::SysMode::Gm, None, None);
        }
        self.player.file_fx_info()
    }

    pub fn set_synth_options(&mut self, o: &crate::settings::SynthOptions) {
        for s in [&mut self.player, &mut self.inst] {
            s.set_fx(o.fx());
            s.set_max_voices(o.voices as usize);
            s.gain = o.gain_factor();
            s.set_black_midi(o.black());
            s.set_interpolation(o.interp());
            s.set_note_off_oldest(o.note_off_oldest);
            s.set_cpu_limit(o.cpu_limit.min(100) as u8);
        }
        self.bits = o.bits();
        self.mono = o.mono;
        self.sync_events = o.sync_events;
        self.out_delay = o.midi_out_delay_ms.min(1000) as f64 / 1000.0;
        self.black_rate = o.black_rate_hz();
        self.synth_rate = o.synth_rate();
        self.apply_rates();
    }

    /// Wird vom Audio-Thread aufgerufen: füllt `l` und `r` vollständig.
    pub fn render(&mut self, l: &mut [f32], r: &mut [f32]) {
        self.render_at(Instant::now(), l, r);
    }

    /// Wie `render`; `now` ist der Zeitpunkt des Audioblocks (für die Uhr der Aufnahme)
    fn render_at(&mut self, now: Instant, l: &mut [f32], r: &mut [f32]) {
        let n = l.len().min(r.len());
        let (l, r) = (&mut l[..n], &mut r[..n]);
        if self.rec.is_some() {
            self.rec_block(now, n);
        }
        // Ohne asynchrone Verarbeitung: alle Ereignisse dieses Audioblocks gleich am Anfang
        if self.sync_events {
            self.advance_player(n as f64 / self.sr as f64);
        }
        match self.resampler.take() {
            Some(mut rs) => {
                rs.render(|a, b| self.render_synth(a, b), l, r);
                self.resampler = Some(rs);
            }
            None => self.render_synth(l, r),
        }
        if self.rec.is_some() || self.metro_play {
            self.metronome_clicks(l, r);
        }
        if self.rec.is_some() && std::mem::take(&mut self.count_done) {
            if let Some(seq) = self.seq.as_mut() {
                seq.playing = true;
                seq.ended = false;
            }
        }
        let mut peak = 0f32;
        let (bits, mono) = (self.bits, self.mono);
        for i in 0..n {
            let (mut a, mut b) = (l[i], r[i]);
            if mono {
                a = (a + b) * 0.5;
                b = a;
            }
            let (a, b) = self.limiter.process(a, b);
            // Lo-Fi: Bit-Tiefe nach dem Limiter verringern (0 = unverändert)
            let (a, b) = (crate::synth::sinc::crush(a, bits), crate::synth::sinc::crush(b, bits));
            peak = peak.max(a.abs()).max(b.abs());
            l[i] = a;
            r[i] = b;
        }
        self.peak = self.peak.max(peak);
    }

    /// Lässt das Lied `secs` Sekunden weiterlaufen und gibt die fälligen Ereignisse an den Player.
    /// Fehlen Klänge, steht das Lied still, bis sie da sind (Klingendes klingt weiter).
    fn advance_player(&mut self, secs: f64) {
        if self.collect_player(secs) {
            for o in self.seq_buf.drain(..) {
                self.player.midi(o.bytes());
            }
        }
        self.loop_player();
    }

    /// Holt die in den nächsten `secs` Sekunden fälligen Ereignisse samt Zeitpunkten nach
    /// `seq_buf`/`seq_at` (`false`: das Lied läuft gerade nicht im Player)
    fn collect_player(&mut self, secs: f64) -> bool {
        if self.player_out != Output::Internal || !self.is_playing() || self.must_hold(secs) {
            return false;
        }
        let Some(seq) = self.seq.as_mut() else { return false };
        seq.advance_timed(secs, &mut self.seq_buf, &mut self.seq_at);
        true
    }

    /// A-B-Schleife: zurück zu A, Hall/Chorus der Datei neu nachführen
    fn loop_player(&mut self) {
        let Some(seq) = self.seq.as_mut() else { return };
        if seq.loop_jump(&mut self.seq_buf) {
            // Der Schlag genau auf Punkt A soll klicken
            if let Some((a, _)) = seq.ab {
                self.metro_last = a - 1e-6;
            }
            self.player.reset_file_fx();
            for o in self.seq_buf.drain(..) {
                self.player.midi(o.bytes());
            }
        }
    }

    /// Player und Instrument mit der Rate des Synthesizers, mit der Lautstärke gemischt
    /// (überschreibt `l` und `r`)
    fn render_synth(&mut self, l: &mut [f32], r: &mut [f32]) {
        let n = l.len().min(r.len());
        let mut buf = std::mem::take(&mut self.buf);
        for b in &mut buf {
            if b.len() < n {
                b.resize(n, 0.0);
            }
            b[..n].fill(0.0);
        }
        let [pl, pr, il, ir] = &mut buf;
        // Die Ereignisse des Lieds samplegenau wie BASSMIDI: je 64 Abtastwerte holen und den
        // Block an ihren Zeitpunkten teilen (mit niedrigerer Black-MIDI-Abtastrate am Blockanfang)
        let mut off = 0;
        while off < n {
            let len = (n - off).min(64);
            let mut pos = off;
            if !self.sync_events && self.low.is_none() {
                if self.collect_player(len as f64 / self.synth_sr as f64) {
                    let groups = self.player.event_groups();
                    crate::sequencer::sample_offsets(&self.seq_at, self.synth_sr as f64, len, groups, &mut self.seq_offs);
                    for (o, &k) in self.seq_buf.iter().zip(self.seq_offs.iter()) {
                        if off + k > pos {
                            self.player.render(&mut pl[pos..off + k], &mut pr[pos..off + k]);
                            pos = off + k;
                        }
                        self.player.midi(o.bytes());
                    }
                    self.seq_buf.clear();
                }
            } else if !self.sync_events {
                self.advance_player(len as f64 / self.synth_sr as f64);
            }
            match self.low.as_mut() {
                // Black-MIDI-Modus mit niedrigerer Abtastrate
                Some(low) => low.render(&mut self.player, &mut pl[off..off + len], &mut pr[off..off + len]),
                None => self.player.render(&mut pl[pos..off + len], &mut pr[pos..off + len]),
            }
            if !self.sync_events && self.low.is_none() {
                self.loop_player();
            }
            off += len;
        }
        self.inst.render(&mut il[..n], &mut ir[..n]);
        let pg = if self.muted { 0.0 } else { self.volume * self.volume };
        // Lautstärkeausgleich: kommt das Messergebnis mitten im Lied, sanft dorthin
        let from = self.level_now;
        self.level_now += (self.level - from) * (1.0 - (-(n as f32) / (self.synth_sr * LEVEL_GLIDE)).exp());
        let step = (self.level_now - from) / n.max(1) as f32;
        for i in 0..n {
            let g = pg * (from + step * i as f32);
            l[i] = pl[i] * g + il[i];
            r[i] = pr[i] * g + ir[i];
        }
        self.buf = buf;
    }

    // ------------------------------------------------------------------
    // Player
    // ------------------------------------------------------------------

    /// Sendet Sequenzer-Nachrichten an das Ziel des Players.
    pub fn route_player(&mut self, outs: &[Out], ports: &PortHub) {
        match self.player_out.clone() {
            Output::Internal => {
                for o in outs {
                    self.player.midi(o.bytes());
                }
            }
            Output::Port(n) => {
                let mut v = outs.to_vec();
                self.prepare_port(&mut v);
                for o in &v {
                    ports.send(&n, o.bytes());
                }
            }
        }
    }

    /// Wirksamer Lautstärkefaktor je Kanal für einen MIDI-Ausgang
    fn port_scale(&self) -> [f32; 16] {
        let all = if self.muted { 0.0 } else { self.volume.clamp(0.0, 1.0) };
        std::array::from_fn(|c| all * self.mix.factor(c))
    }

    /// Lautstärkeausgleich in dB; `now`: ohne Übergang (vor dem Beginn eines Lieds)
    pub fn set_level(&mut self, db: f32, now: bool) {
        self.level = 10f32.powf(db / 20.0);
        if now {
            self.level_now = self.level;
        }
    }

    /// Kanalmixer des Players übernehmen; wirkt sofort, auch auf klingende Töne
    pub fn set_mix(&mut self, mix: ChannelMix, ports: &PortHub) {
        self.mix = mix;
        for c in 0..16 {
            let f = self.mix.factor(c);
            self.player.set_channel_mix(c, f * f);
        }
        self.apply_port_volume(ports);
    }

    /// Bereitet Player-Nachrichten für einen MIDI-Ausgang vor. Ein externer Synthesizer
    /// (etwa VirtualMIDISynth) erzeugt den Klang selbst; Lautstärkeregler und Stumm wirken
    /// dort über die Kanallautstärke (Regler 7), die jedes GM-Gerät versteht. Wie beim
    /// internen Synthesizer fällt die Lautstärke dabei mit dem Quadrat des Reglers.
    pub fn prepare_port(&mut self, buf: &mut Vec<Out>) {
        let scale = self.port_scale();
        let mut i = 0;
        while i < buf.len() {
            match &mut buf[i] {
                Out::Short(d, 2) if d[0] & 0xF0 == 0xB0 && d[1] == 7 => {
                    let ch = (d[0] & 0x0F) as usize;
                    self.port_cc7[ch] = d[2];
                    d[2] = scale_cc7(d[2], scale[ch]);
                }
                Out::SysEx(s) if is_reset_sysex(s) => {
                    // Ein Reset setzt die Kanallautstärke im Gerät auf 100 zurück
                    self.port_cc7 = [100; 16];
                    if scale.iter().any(|&s| s < 1.0) {
                        buf.splice(i + 1..i + 1, (0..16u8).map(|c| Out::Short([0xB0 | c, 7, scale_cc7(100, scale[c as usize])], 2)));
                        i += 16;
                    }
                }
                _ => {}
            }
            i += 1;
        }
    }

    /// Nach einer Änderung von Lautstärke oder Stumm: neue Kanallautstärken an den Ausgang
    pub fn apply_port_volume(&mut self, ports: &PortHub) {
        if let Output::Port(n) = &self.player_out {
            let scale = self.port_scale();
            for (c, &v) in self.port_cc7.iter().enumerate() {
                ports.send(n, &[0xB0 | c as u8, 7, scale_cc7(v, scale[c])]);
            }
        }
    }

    /// Beim Verlassen eines Ausgangs (Beenden, anderer Ausgang): die Kanallautstärken des
    /// Lieds ungedämpft zurückgeben, damit andere Programme den Synthesizer nicht leise
    /// oder stumm vorfinden
    pub fn restore_port_volume(&self, ports: &PortHub) {
        if let Output::Port(n) = &self.player_out {
            for (c, &v) in self.port_cc7.iter().enumerate() {
                ports.send(n, &[0xB0 | c as u8, 7, v]);
            }
        }
    }

    /// Neues Lied laden; `speed` ist der Tempofaktor, `transpose` die Verschiebung in Halbtönen
    pub fn load(&mut self, tl: Arc<Timeline>, speed: f64, transpose: i32, ports: &PortHub) {
        let mut out = Vec::new();
        if let Some(seq) = self.seq.as_mut() {
            seq.playing = false;
            seq.release_all(&mut out);
        }
        self.route_player(&out, ports);
        // MIDI-Ausgang: mit der eingestellten Lautstärke beginnen (auch auf Kanälen, deren
        // Lautstärke das Lied nie setzt)
        self.port_cc7 = [100; 16];
        self.apply_port_volume(ports);
        if self.player_out == Output::Internal {
            self.player.reset(crate::synth::SysMode::Gm);
        }
        let mut seq = Sequencer::new(tl);
        seq.speed = speed;
        seq.transpose = transpose;
        let mut out = Vec::new();
        seq.seek(0.0, &mut out);
        self.route_player(&out, ports);
        self.seq = Some(seq);
        self.prepare(true);
    }

    /// Nach einer Bearbeitung: neue Zeitleiste übernehmen, Position und Zustand behalten.
    pub fn replace_timeline(&mut self, tl: Arc<Timeline>, ports: &PortHub) {
        let Some(old) = self.seq.as_mut() else {
            self.load(tl, 1.0, 0, ports);
            return;
        };
        let mut out = Vec::new();
        old.release_all(&mut out);
        let (pos, playing, speed, transpose) = (old.pos, old.playing, old.speed, old.transpose);
        let (mute, solo, ab) = (old.mute.clone(), old.solo.clone(), old.ab);
        let practice = old.practice.take();
        self.route_player(&out, ports);
        let mut seq = Sequencer::new(tl);
        seq.speed = speed;
        seq.transpose = transpose;
        seq.ab = ab;
        seq.practice = practice.and_then(|p| p.rebuild(&seq.timeline));
        for (i, m) in mute.into_iter().enumerate().take(seq.mute.len()) {
            seq.mute[i] = m;
        }
        for (i, s) in solo.into_iter().enumerate().take(seq.solo.len()) {
            seq.solo[i] = s;
        }
        let mut out = Vec::new();
        seq.seek(pos.min(seq.duration()), &mut out);
        seq.playing = playing && seq.pos < seq.duration();
        self.replay(&out, ports);
        self.seq = Some(seq);
        // Fast alle Klänge sind schon da: nach einer Bearbeitung nicht anhalten
        self.prepare(false);
    }

    pub fn unload(&mut self, ports: &PortHub) {
        let mut out = Vec::new();
        if let Some(mut seq) = self.seq.take() {
            seq.release_all(&mut out);
        }
        self.route_player(&out, ports);
        self.prep = None;
    }

    pub fn play(&mut self, ports: &PortHub) {
        let Some(seq) = self.seq.as_mut() else { return };
        // Leeres Lied (neu angelegt): nichts zu spielen, bis aufgenommen wird
        if seq.duration() <= 0.0 && !seq.open_end {
            return;
        }
        if seq.ended || seq.pos >= seq.duration() {
            let mut out = Vec::new();
            seq.seek(0.0, &mut out);
            self.replay(&out, ports);
        }
        if let Some(seq) = self.seq.as_mut() {
            seq.playing = true;
            seq.ended = false;
            // Ein Schlag genau an der Startstelle klickt mit
            self.metro_last = seq.pos - 1e-6;
        }
    }

    pub fn pause(&mut self, ports: &PortHub) {
        let mut out = Vec::new();
        if let Some(seq) = self.seq.as_mut() {
            seq.playing = false;
            seq.release_all(&mut out);
        }
        self.route_player(&out, ports);
    }

    pub fn stop(&mut self, ports: &PortHub) {
        let mut out = Vec::new();
        if let Some(seq) = self.seq.as_mut() {
            seq.playing = false;
            seq.seek(0.0, &mut out);
        }
        self.replay(&out, ports);
    }

    pub fn seek(&mut self, t: f64, ports: &PortHub) {
        let mut out = Vec::new();
        if let Some(seq) = self.seq.as_mut() {
            seq.seek(t, &mut out);
            self.metro_last = seq.pos - 1e-6;
        }
        self.replay(&out, ports);
    }

    /// Metronom auch bei normaler Wiedergabe (Klicks auf den Schlägen des Lieds)
    pub fn set_metronome_play(&mut self, on: bool) {
        self.metro_play = on;
    }

    /// Nach einem Sprung: Hall/Chorus aus der Datei vergessen, dann den Zustand bis zur neuen
    /// Stelle (samt SysEx) erneut senden – so gilt nie eine Hall-Angabe von später im Lied
    fn replay(&mut self, out: &[Out], ports: &PortHub) {
        self.player.reset_file_fx();
        self.route_player(out, ports);
    }

    /// A-B-Schleife setzen oder aufheben (Sekunden im Lied)
    pub fn set_loop(&mut self, ab: Option<(f64, f64)>) {
        if let Some(seq) = self.seq.as_mut() {
            seq.ab = ab;
        }
    }

    pub fn loop_range(&self) -> Option<(f64, f64)> {
        self.seq.as_ref().and_then(|s| s.ab)
    }

    pub fn is_playing(&self) -> bool {
        self.seq.as_ref().is_some_and(|s| s.playing)
    }

    pub fn position(&self) -> Option<(f64, f64)> {
        self.seq.as_ref().map(|s| if s.open_end { (s.pos, s.duration().max(s.pos)) } else { (s.pos.min(s.duration()), s.duration()) })
    }

    // ------------------------------------------------------------------
    // Aufnahme
    // ------------------------------------------------------------------

    /// Startet die Aufnahme. Läuft das Lied schon, sofort an der aktuellen Stelle; sonst mit
    /// `count_in` am Anfang des laufenden Takts nach einem Takt Vorzählen.
    ///
    /// Mit A-B-Schleife wird in Durchgängen aufgenommen (ab A, wenn die Stelle nicht schon in
    /// der Schleife liegt). Mit `punch` nur zwischen A und B: das Lied läuft einen Takt vor A
    /// los, die Schleife ruht, bei B ist Schluss. None: kein Lied geladen.
    pub fn start_recording(&mut self, count_in: bool, metronome: bool, punch: bool, ports: &PortHub) -> Option<RecPlan> {
        let seq = self.seq.as_ref()?;
        let tl = seq.timeline.clone();
        let running = seq.playing;
        let ab = seq.ab.filter(|&(a, b)| b.is_finite() && b > a + 0.1);
        let mut start = seq.pos;
        let mut plan = RecPlan { start, looped: None, punch: None };
        let mut preroll = false;
        // Schon vor dem ersten Sprung: bei der Aufnahme geht es auch hinter das Liedende
        if let Some(s) = self.seq.as_mut() {
            s.open_end = true;
        }
        match ab {
            Some((a, b)) if punch => {
                let bar = tl.beat_secs(a) * tl.beats_per_bar(a) as f64;
                start = tl.bar_start((a - bar + 1e-6).max(0.0)).min(a);
                preroll = start < a - 1e-6;
                plan.punch = Some((a, b));
            }
            Some((a, b)) => {
                if !(a - 1e-6..b).contains(&start) {
                    start = a;
                }
                plan.looped = Some((a, b));
            }
            None => {}
        }
        if self.seq.as_ref().is_some_and(|s| (start - s.pos).abs() > 1e-9) {
            self.seek(start, ports);
        }
        // Vorzählen nur aus dem Stand und nicht, wenn das Lied selbst vorläuft
        let beats = if count_in && !running && !preroll { tl.beats_per_bar(start) } else { 0 };
        if beats > 0 {
            let bar = tl.bar_start(start);
            if bar < start - 1e-6 {
                self.seek(bar, ports);
                start = bar;
            }
        }
        let seq = self.seq.as_mut()?;
        seq.open_end = true;
        seq.ended = false;
        if plan.punch.is_some() {
            self.rec_loop = seq.ab.take();
        }
        self.count_beat = tl.beat_secs(start);
        self.count_beats = beats;
        self.count_in = self.count_beat * beats as f64;
        seq.playing = self.count_in <= 0.0;
        self.metronome = metronome;
        self.metro_last = start - self.count_in - 1e-6;
        self.count_done = false;
        self.punch_done = false;
        self.rec_prev = f64::NEG_INFINITY;
        let mut rec = Recorder::new(start);
        (rec.ab, rec.punch) = (plan.looped, plan.punch);
        self.rec = Some(rec);
        plan.start = start;
        Some(plan)
    }

    /// Beendet die Aufnahme und hält an: Mitschnitt und Liedstelle beim Beenden
    pub fn stop_recording(&mut self, ports: &PortHub) -> Option<(Recorder, f64)> {
        let rec = self.rec.take()?;
        let stop = if rec.clock.valid() { rec.clock.at(Instant::now()) } else { rec.start }.max(rec.start);
        (self.count_in, self.count_done, self.punch_done) = (0.0, false, false);
        self.pause(ports);
        if let Some(seq) = self.seq.as_mut() {
            seq.open_end = false;
            // Nach dem Punch-in gilt die Schleife wieder
            if let Some(ab) = self.rec_loop.take() {
                seq.ab = Some(ab);
            }
        }
        Some((rec, stop))
    }

    /// Bisheriger Mitschnitt einer laufenden Aufnahme mit ihrem jetzigen Ende (für die Sicherung)
    pub fn rec_snapshot(&self) -> Option<(Recorder, f64)> {
        let rec = self.rec.clone()?;
        let stop = if rec.clock.valid() { rec.clock.at(Instant::now()) } else { rec.start }.max(rec.start);
        Some((rec, stop))
    }

    /// Läuft eine Aufnahme (auch während des Vorzählers)?
    pub fn recording(&self) -> bool {
        self.rec.is_some()
    }

    /// Die Aufnahme läuft noch, das Lied aber nicht mehr (Pause oder Stopp von außen) oder
    /// der Punch-in hat Punkt B erreicht
    pub fn rec_stalled(&self) -> bool {
        self.rec.is_some() && (self.punch_done || self.count_in <= 0.0 && !self.is_playing())
    }

    /// Für die Anzeige: (Vorzähler läuft, aufgenommene Noten, Durchgang in der Schleife)
    pub fn rec_info(&self) -> Option<(bool, usize, Option<usize>)> {
        self.rec.as_ref().map(|r| (self.count_in > 0.0, r.notes(), r.ab.map(|_| r.pass())))
    }

    /// Gerechnete Liedstelle; im Vorzähler entsprechend vor dem Einsatz
    fn rec_pos(&self) -> f64 {
        match (&self.rec, &self.seq) {
            (Some(r), _) if self.count_in > 0.0 => r.start - self.count_in,
            (_, Some(s)) => s.pos,
            _ => 0.0,
        }
    }

    fn rec_speed(&self) -> f64 {
        match &self.seq {
            Some(s) if s.playing || self.count_in > 0.0 || self.count_done => s.speed,
            _ => 0.0,
        }
    }

    /// Vor jedem Audioblock während der Aufnahme: Uhr nachführen, Vorzähler weiterzählen,
    /// Sprünge zurück als neuen Durchgang vermerken
    fn rec_block(&mut self, now: Instant, n: usize) {
        let block = n as f64 / self.sr as f64;
        let speed = self.rec_speed();
        // Mit dem eingebauten Synthesizer ist das gerade Gerechnete erst nach dem Puffer zu hören,
        // über einen externen Ausgang nach dessen eingestellter Verzögerung
        let lag = if self.player_out == Output::Internal { block } else { self.out_delay };
        let pos = self.rec_pos();
        // Die gerechnete Stelle läuft sonst nie rückwärts (steht höchstens, solange Klänge fehlen)
        let back = pos < self.rec_prev - 1e-6;
        self.rec_prev = pos;
        let heard = pos - lag * speed;
        if let Some(r) = self.rec.as_mut() {
            let before = r.clock.at(now);
            r.clock.sync(now, heard, speed);
            if back {
                // Die Schleife springt mitten im Block: der Durchgang endet genau bei B und der
                // nächste beginnt genau bei A
                match r.ab {
                    Some((a, b)) if (a - 1e-6..a + 0.1).contains(&pos) => r.new_pass(b, a),
                    _ => r.new_pass(before, pos),
                }
            }
            if r.punch.is_some_and(|(_, b)| heard >= b) {
                self.punch_done = true;
            }
        }
        if self.count_in > 0.0 {
            // Der Block gehört noch ganz zum Vorzähler; ist er danach abgelaufen, beginnt das
            // Lied mit dem nächsten Block (genau auf dem Einsatz)
            self.count_in -= block * speed.max(0.01);
            if self.count_in <= 1e-9 {
                (self.count_in, self.count_done) = (0.0, true);
            }
        }
    }

    /// Metronom: Klicks auf den Schlägen zwischen dem vorigen und diesem Block (der Vorzähler
    /// gleichmäßig vor dem Einsatz, der erste Schlag betont). Während der Aufnahme nach deren
    /// Schalter, sonst bei laufendem Lied nach `metro_play`.
    fn metronome_clicks(&mut self, l: &mut [f32], r: &mut [f32]) {
        let (on, speed) = match &self.rec {
            Some(_) => (self.metronome, self.rec_speed()),
            None => (self.metro_play, self.seq.as_ref().filter(|s| s.playing).map_or(0.0, |s| s.speed)),
        };
        // Über einen externen Ausgang ist das Lied erst nach dessen Verzögerung zu hören, der Klick
        // aus dem eigenen Audiogerät schon nach einem Block: um den Unterschied später klicken
        let block = l.len() as f64 / self.sr as f64;
        let shift = if self.player_out == Output::Internal { 0.0 } else { (self.out_delay - block).max(0.0) };
        let now = self.rec_pos() - shift * speed;
        let last = self.metro_last;
        // Steht das Lied (Pause, wartet auf Klänge), bleibt die Marke, damit der Schlag beim
        // Losgehen klickt; ein Sprung zurück setzt sie ohne Klick neu
        if now > last + 1e-9 || now + 1e-3 < last {
            self.metro_last = now;
        }
        let mut beats = std::mem::take(&mut self.beats);
        let mut song = std::mem::take(&mut self.song_beats);
        beats.clear();
        if let Some(seq) = self.seq.as_ref().filter(|_| on && speed > 0.0 && now > last && now - last < 1.0) {
            let start = match &self.rec {
                Some(rec) => {
                    for k in (1..=self.count_beats).rev() {
                        let t = rec.start - k as f64 * self.count_beat;
                        if t > last && t <= now {
                            beats.push((t, k == self.count_beats));
                        }
                    }
                    rec.start
                }
                None => f64::NEG_INFINITY,
            };
            if now >= start {
                seq.timeline.beats(if last < start { start - 1e-6 } else { last }, now, &mut song);
                beats.extend_from_slice(&song);
            }
        }
        self.song_beats = song;
        let speed = speed.max(1e-6);
        // So laut wie das Lied: folgt Lautstärkeregler und Stummschaltung des Players
        let gain = if self.muted { 0.0 } else { self.volume * self.volume };
        let n = l.len();
        let mut pos = 0;
        for &(t, accent) in &beats {
            let off = ((n as f64 - (now - t) / speed * self.sr as f64).round().max(0.0) as usize).clamp(pos, n);
            self.click.render(&mut l[pos..off], &mut r[pos..off], gain);
            self.click.start(accent, self.sr);
            pos = off;
        }
        self.click.render(&mut l[pos..], &mut r[pos..], gain);
        self.beats = beats;
    }

    /// Wechselt das Ziel des Players und führt den Zustand dort nach.
    pub fn set_player_out(&mut self, out: Output, ports: &PortHub) {
        if out == self.player_out {
            return;
        }
        let mut msgs = Vec::new();
        if let Some(seq) = self.seq.as_mut() {
            seq.release_all(&mut msgs);
        }
        self.route_player(&msgs, ports);
        self.restore_port_volume(ports);
        self.port_cc7 = [100; 16];
        self.player_out = out;
        // Neuer Ausgang: erst Lautstärke setzen, das Nachführen des Lieds folgt
        self.apply_port_volume(ports);
        if let Some(seq) = self.seq.as_mut() {
            let mut msgs = Vec::new();
            let pos = seq.pos;
            let playing = seq.playing;
            seq.seek(pos, &mut msgs);
            seq.playing = playing;
            self.replay(&msgs, ports);
        }
        self.prepare(true);
    }

    pub fn set_track_state(&mut self, track: usize, mute: Option<bool>, solo: Option<bool>, ports: &PortHub) {
        let mut out = Vec::new();
        if let Some(seq) = self.seq.as_mut() {
            if let (Some(m), Some(slot)) = (mute, seq.mute.get_mut(track)) {
                *slot = m;
            }
            if let (Some(s), Some(slot)) = (solo, seq.solo.get_mut(track)) {
                *slot = s;
            }
            seq.silence_track(track as u16, &mut out);
        }
        self.route_player(&out, ports);
    }

    /// Übungsmodus für eine Spur beginnen, an der aktuellen Stelle oder am Anfang der
    /// A-B-Schleife. `false`: kein Lied oder keine Noten in der Spur
    pub fn start_practice(&mut self, track: usize, any_octave: bool, ports: &PortHub) -> bool {
        let Some(seq) = self.seq.as_mut() else { return false };
        seq.practice = crate::practice::Practice::new(&seq.timeline, track as u16, any_octave);
        if seq.practice.is_none() {
            return false;
        }
        let t = match seq.ab {
            Some((a, b)) if b > a + 0.1 && !(a..b).contains(&seq.pos) => a,
            _ if seq.ended || seq.pos >= seq.duration() => 0.0,
            _ => seq.pos,
        };
        self.seek(t, ports);
        true
    }

    /// `false`: es lief keine Übung
    pub fn end_practice(&mut self) -> bool {
        self.seq.as_mut().is_some_and(|s| s.practice.take().is_some())
    }

    /// Ziel des Instruments. Über einen MIDI-Ausgang lädt der interne Synthesizer nichts vorab.
    pub fn set_inst_out(&mut self, out: Output) {
        let internal = out == Output::Internal;
        if internal != (self.inst_out == Output::Internal) {
            self.inst.set_live(internal);
        }
        self.inst_out = out;
    }

    pub fn panic(&mut self, ports: &PortHub) {
        let mut out = Vec::new();
        if let Some(seq) = self.seq.as_mut() {
            seq.release_all(&mut out);
        }
        self.route_player(&out, ports);
        self.player.all_sound_off();
        self.inst.all_sound_off();
        if let Output::Port(n) = &self.inst_out {
            for ch in 0..16u8 {
                ports.send(n, &[0xB0 | ch, 64, 0]);
                ports.send(n, &[0xB0 | ch, 123, 0]);
            }
        }
        for k in KEYS.iter() {
            k.store(0, Ordering::Relaxed);
        }
        KEYS_DIRTY.store(true, Ordering::Relaxed);
    }
}

/// Kanallautstärke (Regler 7) mit dem Lautstärkefaktor verrechnen
fn scale_cc7(v: u8, scale: f32) -> u8 {
    (v.min(127) as f32 * scale).round().clamp(0.0, 127.0) as u8
}

/// GM-, GM2-, GS- und XG-Reset: setzen im Gerät unter anderem die Kanallautstärke zurück
fn is_reset_sysex(s: &[u8]) -> bool {
    match s {
        [0xF0, 0x7E, _, 0x09, 0x01 | 0x03, ..] => true,
        [0xF0, 0x41, _, 0x42, 0x12, 0x40, 0x00, 0x7F, ..] => true,
        [0xF0, 0x43, d, 0x4C, 0x00, 0x00, 0x7E, ..] => d & 0xF0 == 0x10,
        _ => false,
    }
}

/// Instrument: Nachricht an das gewählte Ziel senden (PC-Tastatur, MIDI-Eingang, Oberfläche).
pub fn inst_send(shared: &Shared, ports: &PortHub, msg: &[u8]) {
    inst_route(shared, ports, msg, true);
}

/// Wie `inst_send`, aber weder aufgenommen noch an die Noteneingabe gegeben (Vorhören)
pub fn inst_preview(shared: &Shared, ports: &PortHub, msg: &[u8]) {
    inst_route(shared, ports, msg, false);
}

fn inst_route(shared: &Shared, ports: &PortHub, msg: &[u8], take: bool) {
    track_keys(msg);
    let port = {
        let mut e = lock(shared);
        if let Some(rec) = e.rec.as_mut().filter(|_| take) {
            rec.push(Instant::now(), msg);
        }
        if let (Some(seq), &[st, k, v, ..]) = (e.seq.as_mut().filter(|_| take), msg) {
            if st & 0xF0 == 0x90 && v > 0 {
                seq.practice_key(k);
            }
        }
        if let (Some(tap), &[st, k, v, ..]) = (e.step_tap.as_mut().filter(|_| take), msg) {
            if matches!(st & 0xF0, 0x80 | 0x90) {
                tap.push([st, k, v]);
            }
        }
        match &e.inst_out {
            Output::Internal => {
                e.inst.midi(msg);
                None
            }
            Output::Port(n) => Some(n.clone()),
        }
    };
    if let Some(p) = port {
        ports.send(&p, msg);
    }
}

/// Taktgeber für MIDI-Ausgänge: spielt den Sequenzer in Echtzeit ab, wenn der Player
/// nicht über den internen Synthesizer läuft.
pub fn spawn_port_sequencer(shared: Shared, ports: Arc<PortHub>) {
    let _ = std::thread::Builder::new().name("midi-sequencer".into()).spawn(move || {
        // Genauer Takt auch unter Last: 1-ms-Zeitgeber und hohe Priorität
        unsafe {
            use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL};
            windows_sys::Win32::Media::timeBeginPeriod(1);
            SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
        }
        let mut last = Instant::now();
        let mut buf: Vec<Out> = Vec::with_capacity(256);
        loop {
            std::thread::sleep(Duration::from_millis(1));
            let now = Instant::now();
            let dt = (now - last).as_secs_f64().min(0.25);
            last = now;
            let target = {
                let mut e = lock(&shared);
                match (&e.player_out, e.seq.as_ref().is_some_and(|s| s.playing)) {
                    (Output::Port(n), true) => {
                        let n = n.clone();
                        if let Some(seq) = e.seq.as_mut() {
                            seq.advance(dt, &mut buf);
                            seq.loop_jump(&mut buf);
                        }
                        e.prepare_port(&mut buf);
                        Some(n)
                    }
                    _ => None,
                }
            };
            if let Some(n) = target {
                for o in buf.drain(..) {
                    ports.send(&n, o.bytes());
                }
            } else {
                buf.clear();
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Spielt das Instrument über einen MIDI-Ausgang, lädt der interne Synthesizer nichts
    #[test]
    fn instrument_over_a_port_loads_nothing() {
        use crate::synth::fontset::SoundFontEntry;
        use crate::testutil::{write_sf2, Sf2Zone};
        let dir = crate::testutil::test_dir("engine-inst-port");
        let sample: Vec<i16> = (0..44_000).map(|i| ((i % 100) as i16 - 50) * 200).collect();
        write_sf2(&dir.join("t.sf2"), &[sample], &[(0, 0, vec![Sf2Zone { sample: 0, keys: (0, 127), gens: vec![] }])]);
        let fonts = Arc::new(FontSet::load(&[SoundFontEntry::new(dir.join("t.sf2"))], |_, _, _| {}));
        let wave = fonts.find(0, 0).unwrap().preset().regions[0].wave.clone();
        let mut e = Engine::new(Arc::new(FontSet::load(&[], |_, _, _| {})));
        e.set_inst_out(Output::Port("Test".into()));
        e.set_fonts(fonts.clone());
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(wave.playable().is_none(), "über einen MIDI-Ausgang wird nichts vorab geladen");
        // Zurück zum internen Synthesizer: jetzt kommen die Anfänge
        e.set_inst_out(Output::Internal);
        let t0 = std::time::Instant::now();
        while wave.playable().is_none() {
            assert!(t0.elapsed().as_secs() < 20, "Anfang nicht geladen");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(wave.loaded_frames(), 0, "nur der Anfang, nicht das ganze Sample");
    }

    fn engine(volume: f32) -> Engine {
        let mut e = Engine::new(Arc::new(FontSet::load(&[], |_, _, _| {})));
        e.player_out = Output::Port("Test".into());
        e.volume = volume;
        e
    }

    fn cc7(buf: &[Out]) -> Vec<(u8, u8)> {
        buf.iter()
            .filter_map(|o| match o.bytes() {
                [s, 7, v] if s & 0xF0 == 0xB0 => Some((s & 0x0F, *v)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn volume_reaches_external_midi_outputs() {
        // Halbe Lautstärke: Kanallautstärke des Lieds wird halbiert, andere Nachrichten bleiben
        let mut e = engine(0.5);
        let mut buf = vec![Out::Short([0xB3, 7, 100], 2), Out::Short([0x93, 60, 100], 2), Out::Short([0xB3, 10, 64], 2)];
        e.prepare_port(&mut buf);
        assert_eq!(cc7(&buf), vec![(3, 50)]);
        assert_eq!(buf[1].bytes(), &[0x93, 60, 100], "Noten unverändert (Anschlag bleibt)");
        assert_eq!(buf[2].bytes(), &[0xB3, 10, 64]);

        // Ein Reset im Lied setzt das Gerät auf 100 zurück: gedämpfte Werte gleich hinterher
        let mut buf = vec![Out::SysEx(Arc::from(&[0xF0u8, 0x7E, 0x7F, 0x09, 0x01, 0xF7][..])), Out::Short([0x90, 60, 90], 2)];
        e.prepare_port(&mut buf);
        assert_eq!(buf.len(), 18);
        assert_eq!(cc7(&buf), (0..16).map(|c| (c, 50)).collect::<Vec<_>>());
        assert_eq!(buf[17].bytes(), &[0x90, 60, 90], "Reihenfolge bleibt");

        // Volle Lautstärke: nichts verändert; stumm: Kanallautstärke 0
        let mut full = engine(1.0);
        let mut buf = vec![Out::Short([0xB0, 7, 93], 2)];
        full.prepare_port(&mut buf);
        assert_eq!(cc7(&buf), vec![(0, 93)]);
        full.muted = true;
        let mut buf = vec![Out::Short([0xB0, 7, 93], 2)];
        full.prepare_port(&mut buf);
        assert_eq!(cc7(&buf), vec![(0, 0)]);
        // Gemerkt wird der Wert des Lieds, nicht der gedämpfte
        assert_eq!(full.port_cc7[0], 93);

        // GS- und XG-Reset werden ebenso erkannt
        assert!(is_reset_sysex(&[0xF0, 0x41, 0x10, 0x42, 0x12, 0x40, 0x00, 0x7F, 0x00, 0x41, 0xF7]));
        assert!(is_reset_sysex(&[0xF0, 0x43, 0x10, 0x4C, 0x00, 0x00, 0x7E, 0x00, 0xF7]));
        assert!(!is_reset_sysex(&[0xF0, 0x43, 0x10, 0x4C, 0x02, 0x01, 0x00, 0x01, 0xF7]));
    }

    /// Der Lautstärkeausgleich gleitet im Lied und gilt vor dem Beginn sofort
    #[test]
    fn level_glides_or_jumps() {
        let mut e = engine(1.0);
        e.set_level(6.0, true);
        assert!((e.level_now - 1.995).abs() < 0.01);
        e.set_level(0.0, false);
        render(&mut e, 4800);
        assert!(e.level_now > 1.5 && e.level_now < 1.95, "nach 0,1 s: {}", e.level_now);
        for _ in 0..50 {
            render(&mut e, 4800);
        }
        assert!((e.level_now - 1.0).abs() < 0.01, "nach 5 s: {}", e.level_now);
    }

    /// Kanalmixer: stumm, solo und leiser je Kanal, mit eingebautem Synthesizer und MIDI-Ausgang
    #[test]
    fn channel_mixer_changes_only_its_channels() {
        use crate::synth::fontset::SoundFontEntry;
        use crate::testutil::{write_sf2, Sf2Zone};
        let hub = PortHub::default();
        let mut m = ChannelMix { on: true, ..Default::default() };
        m.level[2] = 50;
        m.mute[3] = true;

        // MIDI-Ausgang: über die Kanallautstärke, auch nach einem Reset im Lied
        let mut e = engine(1.0);
        e.set_mix(m.clone(), &hub);
        let song = |v| (1..4u8).map(|c| Out::Short([0xB0 | c, 7, v], 2)).collect::<Vec<_>>();
        let mut buf = song(100);
        e.prepare_port(&mut buf);
        assert_eq!(cc7(&buf), [(1, 100), (2, 50), (3, 0)]);
        let mut buf = vec![Out::SysEx(Arc::from(&[0xF0u8, 0x7E, 0x7F, 0x09, 0x01, 0xF7][..]))];
        e.prepare_port(&mut buf);
        assert_eq!(cc7(&buf)[1..4], [(1, 100), (2, 50), (3, 0)]);
        assert_eq!(e.port_cc7[3], 100, "gemerkt wird der Wert des Lieds");

        // Eingebauter Synthesizer: jeder Kanal einzeln gemessen
        let dir = crate::testutil::test_dir("engine-mixer");
        let sample: Vec<i16> = (0..44_000).map(|i| ((i % 100) as i16 - 50) * 200).collect();
        write_sf2(&dir.join("t.sf2"), &[sample], &[(0, 0, vec![Sf2Zone { sample: 0, keys: (0, 127), gens: vec![] }])]);
        let fonts = Arc::new(FontSet::load(&[SoundFontEntry::new(dir.join("t.sf2"))], |_, _, _| {}));
        let level = |mix: &ChannelMix, ch: u8| {
            let mut s = Synth::new(48000.0, fonts.clone());
            s.set_blocking_load(true);
            let mut e = Engine::new(fonts.clone());
            e.player = s;
            e.set_mix(mix.clone(), &hub);
            // Der Mixer übersteht den Reset beim Laden eines Lieds
            e.player.reset(crate::synth::SysMode::Gm);
            e.player.midi(&[0xB0 | ch, 91, 0]);
            e.player.midi(&[0x90 | ch, 60, 100]);
            let (mut l, mut r) = (vec![0f32; 4800], vec![0f32; 4800]);
            e.player.render(&mut l, &mut r);
            l[2400..].iter().fold(0f32, |a, v| a.max(v.abs()))
        };
        let plain = level(&ChannelMix::default(), 1);
        assert!(plain > 0.001, "Ton zu hören: {plain}");
        assert!((level(&m, 1) / plain - 1.0).abs() < 1e-3, "nicht eingestellter Kanal unverändert");
        assert!((level(&m, 2) / plain - 0.25).abs() < 1e-3, "50 Prozent: Quadrat wie beim Lautstärkeregler");
        assert_eq!(level(&m, 3), 0.0, "stumm");
        // Solo: nur dieser Kanal, auch wenn er stumm geschaltet ist
        m.solo[3] = true;
        assert_eq!((level(&m, 1), level(&m, 2)), (0.0, 0.0));
        assert!((level(&m, 3) / plain - 1.0).abs() < 1e-3);
        // Ausgeschaltet: alles wie ohne Mixer
        m.on = false;
        assert!((1..4).all(|c| (level(&m, c) / plain - 1.0).abs() < 1e-3));
    }

    fn render(e: &mut Engine, frames: usize) {
        let (mut l, mut r) = (vec![0f32; frames], vec![0f32; frames]);
        e.render(&mut l, &mut r);
    }

    /// Eigene Abtastrate des Synthesizers: das Lied läuft im richtigen Tempo, auch mit Mono und
    /// Ereignissen nur am Blockanfang
    #[test]
    fn synth_rate_and_block_events_keep_the_tempo() {
        for (rate, sync, mono) in [(96000, false, false), (22050, true, true), (0, true, false)] {
            let mut e = engine(1.0);
            e.player_out = Output::Internal;
            e.set_sample_rate(48000.0);
            let o = crate::settings::SynthOptions { output_rate: rate, sync_events: sync, mono, ..Default::default() };
            e.set_synth_options(&o);
            let want = if rate == 0 { 48000.0 } else { rate as f32 };
            assert_eq!(e.synth_rate(), want);
            assert_eq!(e.player.sample_rate(), want);
            assert_eq!(e.resampler.is_some(), rate != 0);
            let events = vec![crate::midifile::TlEvent { time: 0.0, track: 0, kind: crate::midifile::TlKind::Short([0x90, 60, 90], 2) }];
            let tl = Timeline { events, duration: 5.0, tempo_map: vec![(0, 0.0, 500_000)], ppq: 480, smpte: false, track_count: 1, parts: Default::default(), meter: Vec::new(), sysex: Vec::new(), lyrics: Vec::new() };
            let ports = PortHub::default();
            e.load(Arc::new(tl), 1.0, 0, &ports);
            e.set_fonts(Arc::new(FontSet::load(&[], |_, _, _| {})));
            e.play(&ports);
            let t0 = std::time::Instant::now();
            while e.waiting().is_some() || e.position().unwrap().0 == 0.0 {
                assert!(t0.elapsed().as_secs() < 20);
                render(&mut e, 480);
            }
            let start = e.position().unwrap().0;
            for _ in 0..100 {
                render(&mut e, 480);
            }
            // 100 Blöcke zu 10 ms bei 48 kHz: eine Sekunde im Lied
            let moved = e.position().unwrap().0 - start;
            assert!((moved - 1.0).abs() < 0.002, "Rate {rate}, Blockanfang {sync}: {moved} s statt 1 s");
        }
    }

    /// Aufnahme in ein neues Lied: ein Takt Vorzähler mit Klicks genau auf den Schlägen, danach
    /// läuft das Lied über sein Ende hinaus, und gespielte Noten landen an ihrer Liedstelle
    #[test]
    fn recording_counts_in_and_places_notes() {
        let mut e = engine(1.0);
        e.player_out = Output::Internal;
        e.set_sample_rate(48000.0);
        let ports = PortHub::default();
        let song = crate::midifile::Song::new_empty("Neu");
        let tl = Arc::new(Timeline::build(&song));
        e.load(tl.clone(), 1.0, 0, &ports);
        e.set_fonts(Arc::new(FontSet::load(&[], |_, _, _| {})));
        e.play(&ports);
        assert!(!e.is_playing(), "leeres Lied spielt nicht von selbst");
        assert_eq!(e.start_recording(true, true, false, &ports).map(|p| p.start), Some(0.0));
        assert!(e.recording() && !e.is_playing() && !e.rec_stalled());
        // 3 s in Blöcken zu 10 ms im Takt der Uhr; Klicks finden. Gespielt wird jeweils kurz
        // vor dem nächsten Block.
        let mut out = Vec::new();
        let t0 = Instant::now();
        for k in 0..300u64 {
            let (mut l, mut r) = (vec![0f32; 480], vec![0f32; 480]);
            e.render_at(t0 + Duration::from_millis(10 * k), &mut l, &mut r);
            out.extend(l);
            let pos = e.position().unwrap().0;
            let later = t0 + Duration::from_millis(10 * k + 10);
            if (pos - 0.5).abs() < 0.005 {
                e.rec.as_mut().unwrap().push(later, &[0x90, 60, 100]);
            }
            if (pos - 0.75).abs() < 0.005 {
                e.rec.as_mut().unwrap().push(later, &[0x80, 60, 0]);
            }
        }
        let mut onsets = Vec::new();
        let mut quiet = 1000;
        for (i, v) in out.iter().enumerate() {
            if v.abs() > 0.02 && quiet >= 1000 {
                onsets.push(i);
            }
            quiet = if v.abs() > 0.02 { 0 } else { quiet + 1 };
        }
        // Vorzähler 0 / 0,5 / 1 / 1,5 s, Einsatz bei 2 s, dann jede halbe Sekunde (alles um die
        // Vorausschau des Limiters verzögert, wie das Lied selbst)
        let delay = onsets[0];
        assert!(delay <= 72, "Verzögerung {delay}");
        assert_eq!(onsets.iter().map(|o| o - delay).collect::<Vec<_>>(), [0, 24000, 48000, 72000, 96000, 120000], "Klicks");
        let pos = e.position().unwrap().0;
        assert!((pos - 1.0).abs() < 0.011, "nach dem Vorzähler 1 s gelaufen: {pos}");
        let (rec, stop) = e.stop_recording(&ports).unwrap();
        assert!(!e.is_playing() && !e.recording());
        assert_eq!(rec.notes(), 1);
        let track = crate::recorder::to_track(&rec, stop, &tl, "Aufnahme", |_| Default::default());
        let ticks: Vec<u64> = track.events.iter().filter(|ev| matches!(ev.data, crate::midifile::EvData::Midi(..))).map(|ev| ev.tick).collect();
        // Gespielt, als 0,5 s gerechnet waren; zu hören war da erst 0,49 s (ein Block im Puffer)
        assert_eq!(ticks.len(), 2);
        assert!(ticks[0].abs_diff(470) <= 1 && ticks[1].abs_diff(710) <= 1, "{ticks:?}");
    }

    /// Externer Ausgang mit 100 ms Verzögerung: das Metronom klickt 90 ms später (der eigene
    /// Klick ist nach einem Block zu hören), aufgenommene Noten landen 100 ms früher
    #[test]
    fn external_output_delay_shifts_metronome_and_recording() {
        let mut e = engine(1.0);
        e.player_out = Output::Port("Test".into());
        e.set_sample_rate(48000.0);
        e.out_delay = 0.1;
        let ports = PortHub::default();
        let song = crate::midifile::Song::new_empty("Neu");
        let tl = Arc::new(Timeline::build(&song));
        e.load(tl.clone(), 1.0, 0, &ports);
        e.set_fonts(Arc::new(FontSet::load(&[], |_, _, _| {})));
        assert_eq!(e.start_recording(true, true, false, &ports).map(|p| p.start), Some(0.0));
        let mut out = Vec::new();
        let mut buf = Vec::new();
        let t0 = Instant::now();
        for k in 0..300u64 {
            let (mut l, mut r) = (vec![0f32; 480], vec![0f32; 480]);
            e.render_at(t0 + Duration::from_millis(10 * k), &mut l, &mut r);
            out.extend(l);
            // Wie der Taktgeber für MIDI-Ausgänge
            if let Some(seq) = e.seq.as_mut().filter(|s| s.playing) {
                seq.advance(0.01, &mut buf);
            }
            let pos = e.position().unwrap().0;
            let later = t0 + Duration::from_millis(10 * k + 10);
            if (pos - 0.5).abs() < 0.005 {
                e.rec.as_mut().unwrap().push(later, &[0x90, 60, 100]);
            }
            if (pos - 0.75).abs() < 0.005 {
                e.rec.as_mut().unwrap().push(later, &[0x80, 60, 0]);
            }
        }
        let mut onsets = Vec::new();
        let mut quiet = 1000;
        for (i, v) in out.iter().enumerate() {
            if v.abs() > 0.02 && quiet >= 1000 {
                onsets.push(i);
            }
            quiet = if v.abs() > 0.02 { 0 } else { quiet + 1 };
        }
        let delay = onsets[0];
        assert!((4320..=4320 + 72).contains(&delay), "Verzögerung {delay}");
        assert_eq!(onsets.iter().map(|o| o - delay).collect::<Vec<_>>(), [0, 24000, 48000, 72000, 96000, 120000], "Klicks");
        let (rec, stop) = e.stop_recording(&ports).unwrap();
        let track = crate::recorder::to_track(&rec, stop, &tl, "Aufnahme", |_| Default::default());
        let ticks: Vec<u64> = track.events.iter().filter(|ev| matches!(ev.data, crate::midifile::EvData::Midi(..))).map(|ev| ev.tick).collect();
        assert!(ticks.len() == 2 && ticks[0].abs_diff(384) <= 1 && ticks[1].abs_diff(624) <= 1, "{ticks:?}");
    }

    /// A-B-Schleife bei der Aufnahme: jeder Sprung zu A beginnt einen Durchgang. Punch-in:
    /// Vorlauf vor A, die Schleife ruht und gilt danach wieder, bei B ist Schluss.
    #[test]
    fn loop_recording_counts_passes_and_punch_in_stops_at_b() {
        let mut e = engine(1.0);
        e.player_out = Output::Internal;
        e.set_sample_rate(48000.0);
        let ports = PortHub::default();
        let song = crate::midifile::Song::new_empty("Neu");
        e.load(Arc::new(Timeline::build(&song)), 1.0, 0, &ports);
        e.set_fonts(Arc::new(FontSet::load(&[], |_, _, _| {})));
        e.set_loop(Some((0.5, 1.5)));
        let plan = e.start_recording(false, false, false, &ports).unwrap();
        assert_eq!((plan.start, plan.looped, plan.punch), (0.5, Some((0.5, 1.5)), None));
        let t0 = Instant::now();
        let block = |e: &mut Engine, k: u64| {
            let (mut l, mut r) = (vec![0f32; 480], vec![0f32; 480]);
            e.render_at(t0 + Duration::from_millis(10 * k), &mut l, &mut r);
        };
        // Zweimal von B zurück zu A (ohne SoundFonts hält der Player nach dem Sprung zu A
        // anfangs kurz an, daher bis zu 10 s)
        let mut k = 0;
        while e.rec_info().map(|i| i.2) != Some(Some(2)) && k < 1000 {
            block(&mut e, k);
            k += 1;
        }
        assert_eq!(e.rec_info().map(|i| i.2), Some(Some(2)));
        let (rec, stop) = e.stop_recording(&ports).unwrap();
        let ranges = rec.pass_ranges(stop);
        assert_eq!(ranges.len(), 3);
        assert!(ranges[0] == (0.5, 1.5) && ranges[1] == (0.5, 1.5), "{ranges:?}");

        e.set_loop(Some((1.0, 2.0)));
        e.seek(3.0, &ports);
        let plan = e.start_recording(true, false, true, &ports).unwrap();
        // Ein Takt (2 s) vor A wäre vor dem Liedanfang: Vorlauf ab 0, ohne Vorzähler
        assert_eq!((plan.start, plan.looped, plan.punch), (0.0, None, Some((1.0, 2.0))));
        assert!(e.loop_range().is_none(), "die Schleife ruht beim Punch-in");
        let mut k = 1000;
        while !e.rec_stalled() && k < 2000 {
            block(&mut e, k);
            k += 1;
        }
        let pos = e.position().unwrap().0;
        assert!(e.rec_stalled() && (pos - 2.0).abs() < 0.03, "bei B Schluss: {pos}");
        let (rec, _) = e.stop_recording(&ports).unwrap();
        assert_eq!(rec.punch, Some((1.0, 2.0)));
        assert_eq!(e.loop_range(), Some((1.0, 2.0)), "danach gilt die Schleife wieder");
    }

    #[test]
    fn metronome_follows_normal_playback() {
        let mut e = engine(1.0);
        e.player_out = Output::Internal;
        e.set_sample_rate(48000.0);
        let ports = PortHub::default();
        // Leeres Lied mit 5 s Länge (120 BPM, 4/4)
        let mut song = crate::midifile::Song::new_empty("Metronom");
        if let Some(end) = song.tracks[0].events.last_mut() {
            end.tick = 4800;
        }
        e.load(Arc::new(Timeline::build(&song)), 1.0, 0, &ports);
        e.set_fonts(Arc::new(FontSet::load(&[], |_, _, _| {})));
        e.play(&ports);
        assert!(e.is_playing());
        // Erst anlaufen lassen (ohne SoundFonts hält der Player anfangs kurz an), dann auf den
        // Schlag bei 1 s springen und das Metronom einschalten
        let mut out = Vec::new();
        let t0 = Instant::now();
        for k in 0..320u64 {
            if k == 20 {
                e.seek(1.0, &ports);
                e.set_metronome_play(true);
            }
            if k == 220 {
                e.set_metronome_play(false);
            }
            let (mut l, mut r) = (vec![0f32; 480], vec![0f32; 480]);
            e.render_at(t0 + Duration::from_millis(10 * k), &mut l, &mut r);
            if k >= 20 {
                out.extend(l);
            }
        }
        let mut onsets = Vec::new();
        let mut quiet = 1000;
        for (i, v) in out.iter().enumerate() {
            if v.abs() > 0.02 && quiet >= 1000 {
                onsets.push(i);
            }
            quiet = if v.abs() > 0.02 { 0 } else { quiet + 1 };
        }
        // Schläge bei 1 / 1,5 / 2 / 2,5 s, nach dem Abschalten bei 3 s keiner mehr
        let delay = onsets[0];
        assert!(delay <= 72, "Verzögerung {delay}");
        assert_eq!(onsets.iter().map(|o| o - delay).collect::<Vec<_>>(), [0, 24000, 48000, 72000], "Klicks");
    }

    /// Programmstart mit einer MIDI-Datei: das Lied wartet auf die SoundFonts
    #[test]
    fn song_waits_for_the_soundfonts() {
        let mut e = engine(1.0);
        e.player_out = Output::Internal;
        let events = vec![crate::midifile::TlEvent { time: 0.0, track: 0, kind: crate::midifile::TlKind::Short([0x90, 60, 90], 2) }];
        let tl = Timeline { events, duration: 5.0, tempo_map: vec![(0, 0.0, 500_000)], ppq: 480, smpte: false, track_count: 1, parts: Default::default(), meter: Vec::new(), sysex: Vec::new(), lyrics: Vec::new() };
        let ports = PortHub::default();
        e.fonts_loading = true;
        e.load(Arc::new(tl), 1.0, 0, &ports);
        e.play(&ports);
        for _ in 0..50 {
            render(&mut e, 480);
        }
        assert!(e.waiting().is_some());
        assert_eq!(e.position().unwrap().0, 0.0, "steht noch am Anfang");
        // SoundFonts da (hier: keine): weiter, sobald die Vorbereitung fertig ist
        e.set_fonts(Arc::new(FontSet::load(&[], |_, _, _| {})));
        let t0 = std::time::Instant::now();
        while e.position().unwrap().0 == 0.0 {
            assert!(t0.elapsed().as_secs() < 20);
            render(&mut e, 480);
        }
        assert!(e.waiting().is_none());
    }

    /// Messung mit echter Datei (MIDISTUDIO_SONG_FONT, MIDISTUDIO_SONG_MIDI): Wartezeit am
    /// Anfang, Pausen, verspätete Noten und Rechenzeit in Echtzeit
    #[test]
    #[ignore]
    fn real_song_plays_without_gaps() {
        use std::time::{Duration, Instant};
        let (Ok(font), Ok(midi)) = (std::env::var("MIDISTUDIO_SONG_FONT"), std::env::var("MIDISTUDIO_SONG_MIDI")) else { return };
        let entry = crate::synth::fontset::SoundFontEntry::new(font.into());
        let mut e = Engine::new(Arc::new(FontSet::load(&[entry], |_, _, _| {})));
        let tl = Timeline::build(&crate::midifile::Song::load(std::path::Path::new(&midi)).unwrap());
        let ports = PortHub::default();
        let t0 = Instant::now();
        e.load(Arc::new(tl), 1.0, 0, &ports);
        e.play(&ports);
        let (mut started, mut holds, mut late, mut worst, mut all) = (None, 0, 0, Duration::ZERO, None);
        for block in 1..=4000u32 {
            let t = Instant::now();
            render(&mut e, 480);
            worst = worst.max(t.elapsed());
            match (started, e.waiting().is_some()) {
                (None, false) => started = Some(t0.elapsed()),
                (Some(_), true) => holds += 1,
                _ => {}
            }
            late += e.player.pending_notes();
            if all.is_none() && e.prep.as_ref().is_some_and(|p| p.ready_until().is_infinite()) {
                all = Some(t0.elapsed());
            }
            let due = Duration::from_millis(10) * block;
            std::thread::sleep(due.saturating_sub(t0.elapsed()));
        }
        println!("Start nach {started:?}, alles geladen nach {all:?}, {:?} Samples", e.prep.as_ref().map(|p| p.progress()));
        println!("Position {:.1} s, Pausen {holds}, wartende Noten {late}, längster 10-ms-Block {worst:?}", e.position().unwrap().0);
        assert_eq!((holds, late), (0, 0));
    }
}
