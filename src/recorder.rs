//! Aufnahme im Track-Editor: welche Liedstelle gerade zu hören ist (`Clock`), Mitschnitt des
//! Instruments mit genauer Zeit je Ereignis (`Recorder`), Umwandlung in eine Spur, Quantisieren
//! und der Klick des Metronoms.
//!
//! Gespielt wird zu dem, was man hört. Das liegt um die Länge des Audiopuffers hinter dem, was
//! gerade gerechnet wird; die Uhr rechnet das heraus. Jedes Ereignis bekommt seine eigene Zeit
//! beim Eintreffen, nicht die des Audioblocks.

use crate::midifile::{data_len, encode_text, EvData, Song, TEvent, Timeline, Track};
use std::collections::HashMap;
use std::time::Instant;

/// Größere Abweichungen gelten als Sprung (Spulen, Pause, Schleife) und werden übernommen …
const JUMP: f64 = 0.010;
/// … kleinere (Zittern der Audioblöcke, Uhrendrift) werden sanft nachgeführt
const FOLLOW: f64 = 0.05;

/// Hörbare Liedstelle als Gerade durch die Zeit, nachgeführt mit jedem Audioblock
#[derive(Clone, Copy, Debug)]
pub struct Clock {
    t0: Instant,
    p0: f64,
    speed: f64,
    valid: bool,
}

impl Default for Clock {
    fn default() -> Clock {
        Clock { t0: Instant::now(), p0: 0.0, speed: 0.0, valid: false }
    }
}

impl Clock {
    /// Liedstelle (Sekunden), die zur Zeit `now` zu hören ist
    pub fn at(&self, now: Instant) -> f64 {
        let dt = match now.checked_duration_since(self.t0) {
            Some(d) => d.as_secs_f64(),
            None => -(self.t0 - now).as_secs_f64(),
        };
        self.p0 + dt * self.speed
    }

    pub fn valid(&self) -> bool {
        self.valid
    }

    /// Nach einem Audioblock: zur Zeit `now` ist `heard` zu hören, das Lied läuft mit `speed`
    /// (0 = steht)
    pub fn sync(&mut self, now: Instant, heard: f64, speed: f64) {
        if !self.valid || (speed - self.speed).abs() > 1e-9 {
            *self = Clock { t0: now, p0: heard, speed, valid: true };
            return;
        }
        let err = heard - self.at(now);
        if err.abs() > JUMP {
            (self.t0, self.p0) = (now, heard);
        } else {
            self.p0 += err * FOLLOW;
        }
    }
}

/// Noten, die so kurz vor dem Ende eines Schleifendurchgangs angeschlagen werden, gehören auf
/// den Anfang des nächsten (wer auf die Eins zielt, trifft oft knapp davor)
const EARLY: f64 = 0.06;

/// Ein Ereignis des Mitschnitts: (Liedstelle in Sekunden, Kanalnachricht, Zahl der
/// Datenbytes, Durchgang)
pub type RecEvent = (f64, [u8; 3], u8, u32);

/// Wie eine Aufnahme beginnt
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RecPlan {
    /// Ab hier läuft das Lied (nach dem Vorzähler; beim Punch-in mit Vorlauf vor A)
    pub start: f64,
    /// A-B-Schleife, in der in Durchgängen aufgenommen wird
    pub looped: Option<(f64, f64)>,
    /// Punch-in: aufgenommen wird nur zwischen A und B
    pub punch: Option<(f64, f64)>,
}

/// Mitschnitt einer Aufnahme
#[derive(Clone, Debug, Default)]
pub struct Recorder {
    pub clock: Clock,
    /// Liedstelle, an der die Aufnahme beginnt (nach dem Vorzähler; beim Punch-in der Anfang
    /// des Vorlaufs)
    pub start: f64,
    pub events: Vec<RecEvent>,
    /// A-B-Schleife, in der aufgenommen wird
    pub ab: Option<(f64, f64)>,
    /// Punch-in: nur zwischen diesen Liedstellen aufnehmen
    pub punch: Option<(f64, f64)>,
    /// Abgeschlossene Durchgänge (Anfang, Ende); jeder Sprung zurück beginnt einen neuen
    passes: Vec<(f64, f64)>,
    pass_start: f64,
}

impl Recorder {
    pub fn new(start: f64) -> Recorder {
        Recorder { start, pass_start: start, ..Default::default() }
    }

    /// Die Liedstelle ist zurückgesprungen (A-B-Schleife, Spulen): der laufende Durchgang
    /// endet bei `end`, der nächste beginnt bei `start`
    pub fn new_pass(&mut self, end: f64, start: f64) {
        self.passes.push((self.pass_start, end.max(self.pass_start)));
        self.pass_start = start;
    }

    /// Nummer des laufenden Durchgangs (ab 0)
    pub fn pass(&self) -> usize {
        self.passes.len()
    }

    /// Anfang und Ende aller Durchgänge; der laufende endet bei `stop` (frühestens mit seinem
    /// letzten Ereignis)
    pub fn pass_ranges(&self, stop: f64) -> Vec<(f64, f64)> {
        let cur = self.passes.len() as u32;
        let last = self.events.iter().filter(|e| e.3 == cur).map(|e| e.0).fold(stop, f64::max);
        let mut v = self.passes.clone();
        v.push((self.pass_start, last.max(self.pass_start)));
        v
    }

    /// Nimmt eine Nachricht des Instruments auf. Nur Kanalnachrichten; „Alle Noten aus“ und
    /// andere Kanalmodus-Befehle gehören nicht in die Spur.
    pub fn push(&mut self, now: Instant, msg: &[u8]) {
        let Some(&st) = msg.first() else { return };
        if !(0x80..0xF0).contains(&st) {
            return;
        }
        let n = data_len(st);
        if msg.len() < 1 + n || st & 0xF0 == 0xB0 && msg[1] >= 120 {
            return;
        }
        let mut d = [st, 0, 0];
        d[1..1 + n].copy_from_slice(&msg[1..1 + n]);
        let t = if self.clock.valid() { self.clock.at(now) } else { self.start };
        self.events.push((t, d, n as u8, self.passes.len() as u32));
    }

    /// Bisher angeschlagene Noten
    pub fn notes(&self) -> usize {
        self.events.iter().filter(|(_, d, _, _)| d[0] & 0xF0 == 0x90 && d[2] > 0).count()
    }
}

/// Angeschlagene Noten einer Spur
pub fn note_count(tr: &Track) -> usize {
    tr.events.iter().filter(|e| matches!(&e.data, EvData::Midi(d, _) if d[0] & 0xF0 == 0x90 && d[2] > 0)).count()
}

/// Schleife: Noten knapp vor dem Ende eines Durchgangs kommen auf den Anfang des nächsten,
/// ihre Enden im selben Durchgang mit (die Länge bleibt). `evs` ist nach Durchgang und Zeit
/// geordnet und bleibt es.
fn early_hits(evs: &mut [RecEvent], ranges: &[(f64, f64)], ab: Option<(f64, f64)>) {
    let Some((_, b)) = ab.filter(|&(_, b)| b.is_finite()) else { return };
    let mut cur = u32::MAX;
    // Je Kanal und Taste die offenen Noten dieses Durchgangs, älteste zuerst: verschoben
    // (mit ihrer Zeit) oder nicht
    let mut open: HashMap<(u8, u8), Vec<Option<f64>>> = HashMap::new();
    for e in evs.iter_mut() {
        if e.3 != cur {
            cur = e.3;
            open.clear();
        }
        let p = cur as usize;
        let Some(&(_, end)) = ranges.get(p) else { continue };
        let Some(&(next, _)) = ranges.get(p + 1) else { continue };
        let key = (e.1[0] & 0x0F, e.1[1]);
        if e.1[0] & 0xF0 == 0x90 && e.1[2] > 0 {
            // Nur wenn der Durchgang durch die Schleife endete (nicht durch Spulen)
            let early = end >= b - 0.1 && e.0 >= end - EARLY;
            open.entry(key).or_default().push(early.then_some(e.0));
            if early {
                (e.0, e.3) = (next, cur + 1);
            }
        } else if is_note_off(&e.1) {
            if let Some(Some(on)) = open.get_mut(&key).filter(|v| !v.is_empty()).map(|v| v.remove(0)) {
                (e.0, e.3) = (next + (e.0 - on).max(0.0), cur + 1);
            }
        }
    }
    evs.sort_by(|x, y| x.3.cmp(&y.3).then(x.0.total_cmp(&y.0)));
}

/// Wie die Kanäle beim Aufnahmebeginn klingen: Nachrichten für den Anfang der Spur (Bank,
/// Programm, Regler) und die Transponierung, die in die Notennummern eingerechnet wird
#[derive(Clone, Debug, Default)]
pub struct ChannelSetup {
    pub msgs: Vec<([u8; 3], u8)>,
    /// Halbtöne (Grobstimmung des Instruments plus Umschalttasten); 0 bei Schlagzeug
    pub shift: i32,
    /// Schlagzeug: Stimmungsnachrichten bleiben, wie sie sind
    pub drum: bool,
}

fn is_note_off(d: &[u8; 3]) -> bool {
    d[0] & 0xF0 == 0x80 || d[0] & 0xF0 == 0x90 && d[2] == 0
}

/// Ordnet Ereignisse nach Tick; bei gleichem Tick kommen Notenenden zuerst, damit eine neue
/// Note derselben Taste nicht gleich wieder endet
pub fn sort_events(events: &mut [TEvent]) {
    events.sort_by_key(|e| (e.tick, !matches!(&e.data, EvData::Midi(d, _) if is_note_off(d))));
}

/// Macht aus dem Mitschnitt eine Spur, alle Durchgänge übereinander. `stop` ist die
/// Liedstelle beim Beenden, `setup(kanal)` beschreibt den Klang jedes benutzten Kanals beim Start.
pub fn to_track(rec: &Recorder, stop: f64, tl: &Timeline, name: &str, setup: impl Fn(u8) -> ChannelSetup) -> Track {
    to_track_pass(rec, stop, tl, name, setup, None)
}

/// Wie `to_track`; mit `Some(p)` nur der Durchgang `p` (Schleifenaufnahme als eigene Spuren).
/// Beim Punch-in zählt nur, was zwischen A und B gespielt wurde. Jeder Durchgang ist für sich
/// abgeschlossen: Was an seinem Ende noch klingt, endet dort; ein gehaltenes Pedal und ein
/// verbogener Ton gelten am Anfang des nächsten weiter.
pub fn to_track_pass(rec: &Recorder, stop: f64, tl: &Timeline, name: &str, setup: impl Fn(u8) -> ChannelSetup, pass: Option<usize>) -> Track {
    let ranges = rec.pass_ranges(stop);
    let mut evs: Vec<RecEvent> = rec.events.clone();
    evs.sort_by(|x, y| x.3.cmp(&y.3).then(x.0.total_cmp(&y.0)));
    early_hits(&mut evs, &ranges, rec.ab);
    let (pa, pb) = rec.punch.unwrap_or((f64::NEG_INFINITY, f64::INFINITY));
    // Aufgenommener Bereich eines Durchgangs (beim Punch-in nur zwischen A und B)
    let span = |p: usize| {
        let (s, e) = ranges[p];
        let s = s.max(pa);
        (s, e.min(pb).max(s))
    };
    let wanted = |p: usize| pass.is_none_or(|w| w == p);
    let inside = |p: usize, t: f64| {
        let (s, e) = span(p);
        wanted(p) && t >= s && (t < e || rec.punch.is_none())
    };
    let clamp = |e: &RecEvent| e.0.clamp(ranges[e.3 as usize].0, ranges[e.3 as usize].1);
    // Nur Kanäle, auf denen gespielt wurde (Stimmung und Regler gehen oft an alle 16)
    let mut used: Vec<u8> = evs.iter().filter(|e| e.1[0] & 0xF0 == 0x90 && e.1[2] > 0 && inside(e.3 as usize, clamp(e))).map(|e| e.1[0] & 0x0F).collect();
    used.sort_unstable();
    used.dedup();
    let setups: HashMap<u8, ChannelSetup> = used.iter().map(|&c| (c, setup(c))).collect();
    let first = (0..ranges.len()).find(|&p| wanted(p)).unwrap_or(0);
    let start_tick = tl.secs_to_tick(span(first).0);

    let mut out: Vec<TEvent> = vec![TEvent { tick: 0, data: EvData::Meta(3, encode_text(name).into()) }];
    for &c in &used {
        for &(d, n) in &setups[&c].msgs {
            out.push(TEvent { tick: start_tick, data: EvData::Midi(d, n) });
        }
    }
    let mut shift: [i32; 16] = [0; 16];
    let mut drum = [false; 16];
    for (&c, s) in &setups {
        shift[c as usize] = s.shift;
        drum[c as usize] = s.drum;
    }
    // Gewählter RPN je Kanal (MSB, LSB); Grobstimmung (0, 2) wird in die Noten eingerechnet
    let mut rpn: [(u8, u8); 16] = [(127, 127); 16];
    // Klingende Noten: (Kanal, gespielte Taste) → gespeicherte Tasten, älteste zuerst
    let mut open: HashMap<(u8, u8), Vec<u8>> = HashMap::new();
    // In der Spur getreten bzw. verbogen
    let mut pedal = [false; 16];
    let mut bent = [false; 16];
    // Tatsächlich gehalten bzw. verbogen, auch außerhalb des Bereichs
    let mut held = [false; 16];
    let mut bend: [(u8, u8); 16] = [(0, 64); 16];
    // Reglerwechsel außerhalb des Bereichs: gelten an seinem Anfang
    let mut missed: Vec<([u8; 3], u8)> = Vec::new();
    let same = |m: &[u8; 3], d: &[u8; 3]| m[0] == d[0] && (d[0] & 0xF0 != 0xB0 || m[1] == d[1]);
    let midi = |tick: u64, d: [u8; 3], n: u8| TEvent { tick, data: EvData::Midi(d, n) };
    let mut end_tick = start_tick;
    let mut i = 0;
    for p in 0..ranges.len() {
        let (s, e) = span(p);
        let s_tick = tl.secs_to_tick(s);
        let mut last_tick: Option<u64> = None;
        while i < evs.len() && evs[i].3 as usize == p {
            let ev = evs[i];
            i += 1;
            let (mut d, n) = (ev.1, ev.2);
            let ch = d[0] & 0x0F;
            let c = ch as usize;
            if used.binary_search(&ch).is_err() {
                continue;
            }
            let t = clamp(&ev);
            let take = inside(p, t);
            match d[0] & 0xF0 {
                0x90 if d[2] > 0 => {
                    if !take {
                        continue;
                    }
                    let k = (d[1] as i32 + shift[c]).clamp(0, 127) as u8;
                    open.entry((ch, d[1])).or_default().push(k);
                    d[1] = k;
                }
                0x80 | 0x90 => {
                    // Taste schon vor dem Bereich gedrückt: ihr Ende gehört nicht hierher;
                    // eine Note, die über das Ende hinaus klingt, endet dort
                    if !take {
                        continue;
                    }
                    let Some(k) = open.get_mut(&(ch, d[1])).filter(|v| !v.is_empty()).map(|v| v.remove(0)) else { continue };
                    d = [0x80 | ch, k, d[2]];
                }
                0xB0 => match d[1] {
                    101 => rpn[c].0 = d[2],
                    100 => rpn[c].1 = d[2],
                    6 | 38 if rpn[c] == (0, 2) && !drum[c] => {
                        if d[1] == 6 {
                            shift[c] = d[2] as i32 - 64;
                        }
                        continue;
                    }
                    64 => held[c] = d[2] >= 64,
                    _ => {}
                },
                0xE0 => bend[c] = (d[1], d[2]),
                _ => {}
            }
            if !take {
                let st = d[0] & 0xF0;
                if matches!(st, 0xB0 | 0xC0 | 0xD0) && !(st == 0xB0 && matches!(d[1], 6 | 38 | 64 | 98..=101)) {
                    missed.retain(|(m, _)| !same(m, &d));
                    missed.push((d, n));
                }
                continue;
            }
            if last_tick.is_none() {
                // Anfang des Bereichs: was vorher eingestellt, gehalten oder verbogen war
                for (m, mn) in missed.drain(..) {
                    out.push(midi(s_tick, m, mn));
                }
                for &u in &used {
                    let k = u as usize;
                    if held[k] {
                        out.push(midi(s_tick, [0xB0 | u, 64, 127], 2));
                        pedal[k] = true;
                    }
                    if bend[k] != (0, 64) {
                        out.push(midi(s_tick, [0xE0 | u, bend[k].0, bend[k].1], 2));
                        bent[k] = true;
                    }
                }
            }
            match (d[0] & 0xF0, d[1]) {
                (0xB0, 64) => pedal[c] = d[2] >= 64,
                (0xE0, _) => bent[c] = (d[1], d[2]) != (0, 64),
                _ => {}
            }
            let tick = tl.secs_to_tick(t);
            last_tick = Some(last_tick.unwrap_or(s_tick).max(tick));
            out.push(midi(tick, d, n));
        }
        // Was am Ende des Bereichs noch klingt, endet dort
        let Some(last) = last_tick else { continue };
        let end = tl.secs_to_tick(e).max(last);
        let mut rest: Vec<((u8, u8), Vec<u8>)> = open.drain().filter(|(_, v)| !v.is_empty()).collect();
        rest.sort();
        for ((ch, _), keys) in rest {
            for k in keys {
                out.push(midi(end, [0x80 | ch, k, 0], 2));
            }
        }
        for c in 0..16u8 {
            if std::mem::take(&mut pedal[c as usize]) {
                out.push(midi(end, [0xB0 | c, 64, 0], 2));
            }
            if std::mem::take(&mut bent[c as usize]) {
                out.push(midi(end, [0xE0 | c, 0, 64], 2));
            }
        }
        end_tick = end_tick.max(end);
    }
    out.push(TEvent { tick: end_tick, data: EvData::Meta(0x2F, Vec::new().into()) });
    sort_events(&mut out);
    Track { events: out }
}

/// Klang eines Kanals im Lied an einer Stelle: Bank beim letzten Programmwechsel, Programm und
/// Reglerwerte (vorher nie gesetzt: `defaults`)
#[derive(Clone, Debug, PartialEq)]
pub struct ChannelState {
    pub bank: (u8, u8),
    pub program: u8,
    pub cc: [u8; 128],
}

/// Zustand von Kanal `ch` nach allen Ereignissen bis einschließlich `tick` (alle Spuren)
pub fn channel_state(song: &Song, ch: u8, tick: u64, defaults: &[u8; 128]) -> ChannelState {
    let mut st = ChannelState { bank: (0, 0), program: 0, cc: *defaults };
    let mut evs: Vec<&TEvent> = song.tracks.iter().flat_map(|t| t.events.iter()).filter(|e| e.tick <= tick).collect();
    evs.sort_by_key(|e| e.tick);
    for e in evs {
        let EvData::Midi(d, _) = &e.data else { continue };
        if d[0] & 0x0F != ch {
            continue;
        }
        match d[0] & 0xF0 {
            0xB0 => st.cc[(d[1] & 0x7F) as usize] = d[2],
            0xC0 => {
                st.program = d[1];
                st.bank = (st.cc[0], st.cc[32]);
            }
            _ => {}
        }
    }
    st
}

/// Behält von den Einstellungen am Anfang einer Aufnahme nur, was im Lied an dieser Stelle
/// anders ist (Bank und Programm nur zusammen, RPN-Gruppen immer)
pub fn keep_changes(setup: &mut ChannelSetup, st: &ChannelState) {
    let msgs = std::mem::take(&mut setup.msgs);
    let mut bank = (st.bank.0, st.bank.1);
    let mut pending: Vec<([u8; 3], u8)> = Vec::new();
    let mut i = 0;
    while i < msgs.len() {
        let (d, n) = msgs[i];
        match (d[0] & 0xF0, d[1]) {
            // RPN-Gruppe: Auswahl, Datenwert, Abwahl
            (0xB0, 101) => {
                let end = (i + 6).min(msgs.len());
                setup.msgs.extend_from_slice(&msgs[i..end]);
                i = end;
                continue;
            }
            (0xB0, 0) => {
                bank.0 = d[2];
                pending.push((d, n));
            }
            (0xB0, 32) => {
                bank.1 = d[2];
                pending.push((d, n));
            }
            (0xC0, p) => {
                if p != st.program || bank != st.bank {
                    setup.msgs.append(&mut pending);
                    setup.msgs.push((d, n));
                }
                pending.clear();
            }
            (0xB0, c) => {
                if st.cc[(c & 0x7F) as usize] != d[2] {
                    setup.msgs.push((d, n));
                }
            }
            _ => setup.msgs.push((d, n)),
        }
        i += 1;
    }
}

/// Fügt eine Aufnahme (aus `to_track`) in eine vorhandene Spur ein. Deren Ereignisse behalten
/// ihre Reihenfolge; Notenenden der Aufnahme kommen bei gleichem Tick vor die vorhandenen
/// Ereignisse, alles andere dahinter. Name und Spurende der Aufnahme entfallen, das Spurende
/// liegt hinter dem letzten Ereignis.
pub fn merge_into(target: &mut Track, rec: Track) {
    let is_end = |e: &TEvent| matches!(e.data, EvData::Meta(0x2F, _));
    let mut end = 0;
    let mut old = Vec::with_capacity(target.events.len());
    for e in target.events.drain(..) {
        if is_end(&e) {
            end = end.max(e.tick);
        } else {
            old.push(e);
        }
    }
    let mut out = Vec::with_capacity(old.len() + rec.events.len());
    let mut oi = old.into_iter().peekable();
    for (k, e) in rec.events.into_iter().enumerate() {
        if is_end(&e) {
            end = end.max(e.tick);
            continue;
        }
        if k == 0 && matches!(e.data, EvData::Meta(3, _)) {
            continue;
        }
        let off = matches!(&e.data, EvData::Midi(d, _) if is_note_off(d));
        while let Some(o) = oi.peek() {
            if o.tick < e.tick || (o.tick == e.tick && !off) {
                out.extend(oi.next());
            } else {
                break;
            }
        }
        out.push(e);
    }
    out.extend(oi);
    end = end.max(out.last().map_or(0, |e| e.tick));
    out.push(TEvent { tick: end, data: EvData::Meta(0x2F, Vec::new().into()) });
    target.events = out;
}

/// Rückt die Notenanfänge einer Spur auf das Raster `grid` (Ticks, ab Tick 0). `strength` von 0
/// bis 1 sagt, wie weit. Mit `lengths` kommen auch die Längen aufs Raster (mindestens ein
/// Schritt), sonst bleiben sie. Gibt die Zahl der verschobenen Noten zurück.
pub fn quantize(track: &mut Track, grid: u64, strength: f64, lengths: bool) -> usize {
    if grid == 0 {
        return 0;
    }
    sort_events(&mut track.events);
    let snap = |v: u64| (v + grid / 2) / grid * grid;
    let toward = |from: u64, to: u64| (from as f64 + (to as f64 - from as f64) * strength.clamp(0.0, 1.0)).round().max(0.0) as u64;
    // Paare (Index Anfang, Index Ende) je Kanal und Taste, älteste Note zuerst
    let mut open: HashMap<(u8, u8), Vec<usize>> = HashMap::new();
    let mut pairs: Vec<(usize, Option<usize>)> = Vec::new();
    for (i, e) in track.events.iter().enumerate() {
        let EvData::Midi(d, _) = &e.data else { continue };
        let key = (d[0] & 0x0F, d[1]);
        if d[0] & 0xF0 == 0x90 && d[2] > 0 {
            open.entry(key).or_default().push(pairs.len());
            pairs.push((i, None));
        } else if is_note_off(d) {
            if let Some(p) = open.get_mut(&key).filter(|v| !v.is_empty()).map(|v| v.remove(0)) {
                pairs[p].1 = Some(i);
            }
        }
    }
    let mut moved = 0;
    for (on, off) in pairs {
        let (t_on, t_off) = (track.events[on].tick, off.map(|o| track.events[o].tick));
        let new_on = toward(t_on, snap(t_on));
        if let (Some(o), Some(t_off)) = (off, t_off) {
            let len = t_off - t_on;
            let new_len = if lengths { toward(len, snap(len).max(grid)) } else { len };
            track.events[o].tick = new_on + new_len;
        }
        if new_on != t_on {
            moved += 1;
        }
        track.events[on].tick = new_on;
    }
    // Das Spurende darf nicht vor der letzten Note liegen
    let last = track.events.iter().filter(|e| !matches!(e.data, EvData::Meta(0x2F, _))).map(|e| e.tick).max().unwrap_or(0);
    for e in track.events.iter_mut() {
        if matches!(e.data, EvData::Meta(0x2F, _)) {
            e.tick = e.tick.max(last);
        }
    }
    sort_events(&mut track.events);
    moved
}

/// Klick des Metronoms: kurzer Sinuston mit schnellem Ausklingen, betont höher und lauter
#[derive(Clone, Copy, Debug, Default)]
pub struct Click {
    phase: f32,
    step: f32,
    left: usize,
    total: usize,
    amp: f32,
}

impl Click {
    pub fn start(&mut self, accent: bool, sr: f32) {
        let freq = if accent { 1760.0 } else { 1320.0 };
        self.step = std::f32::consts::TAU * freq / sr;
        self.phase = 0.0;
        self.total = (sr * 0.03) as usize;
        self.left = self.total;
        self.amp = if accent { 0.32 } else { 0.22 };
    }

    /// Mischt den Klick (soweit er noch klingt) mit `gain` in `l` und `r`
    pub fn render(&mut self, l: &mut [f32], r: &mut [f32], gain: f32) {
        for (a, b) in l.iter_mut().zip(r.iter_mut()) {
            if self.left == 0 {
                return;
            }
            let env = self.left as f32 / self.total as f32;
            let v = self.phase.sin() * self.amp * env * env * gain;
            *a += v;
            *b += v;
            self.phase += self.step;
            self.left -= 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn timeline() -> Timeline {
        // 480 Ticks je Viertel, 120 BPM: 1 s = 960 Ticks
        Timeline::build(&Song::new_empty("Test"))
    }

    fn midi(t: &Track) -> Vec<(u64, [u8; 3])> {
        t.events.iter().filter_map(|e| if let EvData::Midi(d, _) = &e.data { Some((e.tick, *d)) } else { None }).collect()
    }

    #[test]
    fn clock_follows_blocks_and_jumps() {
        let t0 = Instant::now();
        let ms = |v: u64| t0 + Duration::from_millis(v);
        let mut c = Clock::default();
        c.sync(ms(0), 10.0, 1.0);
        assert!((c.at(ms(250)) - 10.25).abs() < 1e-9);
        // Zittern um 2 ms: nur sanft nachgeführt
        c.sync(ms(20), 10.022, 1.0);
        assert!((c.at(ms(20)) - 10.0201).abs() < 1e-6, "{}", c.at(ms(20)));
        // Sprung (Spulen): sofort übernommen
        c.sync(ms(40), 3.0, 1.0);
        assert!((c.at(ms(140)) - 3.1).abs() < 1e-9);
        // Pause: steht
        c.sync(ms(200), 3.2, 0.0);
        assert_eq!(c.at(ms(900)), 3.2);
    }

    #[test]
    fn recording_becomes_a_track_with_exact_ticks() {
        let tl = timeline();
        let mut rec = Recorder::new(1.0);
        let t0 = Instant::now();
        rec.clock.sync(t0, 1.0, 1.0);
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        rec.push(at(0), &[0x80, 62, 0]); // Taste schon vor der Aufnahme gedrückt
        rec.push(at(500), &[0x90, 60, 100]);
        rec.push(at(600), &[0xB0, 64, 127]);
        rec.push(at(750), &[0x80, 60, 0]);
        rec.push(at(800), &[0xB0, 123, 0]); // Alle Noten aus: nicht in die Spur
        rec.push(at(900), &[0x90, 64, 90]); // klingt beim Beenden noch
        assert_eq!(rec.notes(), 2);
        let setup = |ch: u8| ChannelSetup { msgs: vec![([0xC0 | ch, 5, 0], 1)], shift: 0, drum: false };
        let tr = to_track(&rec, 2.0, &tl, "Aufnahme 1", setup);
        assert_eq!(
            midi(&tr),
            [
                (960, [0xC0, 5, 0]),
                (1440, [0x90, 60, 100]),
                (1536, [0xB0, 64, 127]),
                (1680, [0x80, 60, 0]),
                (1824, [0x90, 64, 90]),
                (1920, [0x80, 64, 0]),
                (1920, [0xB0, 64, 0]),
            ]
        );
        assert!(matches!(&tr.events[0].data, EvData::Meta(3, n) if n == b"Aufnahme 1"));
        assert!(matches!(tr.events.last().map(|e| (e.tick, &e.data)), Some((1920, EvData::Meta(0x2F, _)))));
    }

    #[test]
    fn transposition_is_written_into_the_notes() {
        let tl = timeline();
        let mut rec = Recorder::new(0.0);
        let t0 = Instant::now();
        rec.clock.sync(t0, 0.0, 1.0);
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        rec.push(at(0), &[0x90, 60, 100]);
        // Umschalt rechts während die Note klingt: RPN 2 auf +1
        for m in [[0xB0, 101, 0], [0xB0, 100, 2], [0xB0, 6, 65], [0xB0, 38, 0], [0xB0, 101, 127], [0xB0, 100, 127]] {
            rec.push(at(100), &m);
        }
        rec.push(at(200), &[0x80, 60, 0]);
        rec.push(at(300), &[0x90, 60, 100]);
        rec.push(at(400), &[0x80, 60, 0]);
        let tr = to_track(&rec, 1.0, &tl, "T", |_| ChannelSetup { msgs: vec![], shift: 2, drum: false });
        let notes: Vec<_> = midi(&tr).into_iter().filter(|(_, d)| d[0] & 0xE0 == 0x80).collect();
        assert_eq!(notes, [(0, [0x90, 62, 100]), (192, [0x80, 62, 0]), (288, [0x90, 61, 100]), (384, [0x80, 61, 0])]);
        assert!(!midi(&tr).iter().any(|(_, d)| d[0] == 0xB0 && d[1] == 6), "Grobstimmung steckt in den Noten");
    }

    #[test]
    fn count_in_notes_start_with_the_recording() {
        let tl = timeline();
        let mut rec = Recorder::new(2.0);
        let t0 = Instant::now();
        rec.clock.sync(t0, 1.98, 1.0); // 20 ms vor dem Einsatz angeschlagen
        rec.push(t0, &[0x91, 50, 80]);
        rec.push(t0 + Duration::from_millis(520), &[0x81, 50, 0]);
        let tr = to_track(&rec, 3.0, &tl, "T", |_| ChannelSetup::default());
        assert_eq!(midi(&tr), [(1920, [0x91, 50, 80]), (2400, [0x81, 50, 0])]);
    }

    /// Schleife A = 1 s, B = 3 s, zwei Durchgänge: Noten werden je Durchgang gepaart, was am
    /// Ende klingt, endet bei B; ein knapp vor B angeschlagener Ton kommt auf A
    fn loop_recording() -> Recorder {
        let mut rec = Recorder::new(1.0);
        rec.ab = Some((1.0, 3.0));
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        rec.clock.sync(t0, 1.0, 1.0);
        rec.push(at(500), &[0x90, 60, 100]);
        rec.push(at(700), &[0xB0, 64, 127]);
        rec.push(at(900), &[0x80, 60, 0]);
        rec.push(at(1500), &[0x90, 64, 100]); // klingt über B hinaus
        rec.push(at(1970), &[0x90, 67, 100]); // 30 ms vor B: gehört auf A
        rec.push(at(1990), &[0x80, 67, 0]);
        rec.new_pass(3.0, 1.0);
        rec.clock.sync(at(2000), 1.0, 1.0);
        rec.push(at(2100), &[0x80, 64, 0]); // Ende aus dem vorigen Durchgang
        rec.push(at(2500), &[0x90, 62, 100]);
        rec.push(at(2700), &[0x80, 62, 0]);
        rec.push(at(2800), &[0xB0, 64, 0]);
        rec
    }

    #[test]
    fn loop_passes_are_layered_and_early_notes_move_to_a() {
        let tl = timeline();
        let rec = loop_recording();
        assert_eq!(rec.pass(), 1);
        let tr = to_track(&rec, 2.0, &tl, "T", |_| ChannelSetup::default());
        assert_eq!(
            midi(&tr),
            [
                (960, [0xB0, 64, 127]), // Pedal noch gehalten: gilt im zweiten Durchgang weiter
                (960, [0x90, 67, 100]),
                (979, [0x80, 67, 0]),
                (1440, [0x90, 60, 100]),
                (1440, [0x90, 62, 100]),
                (1632, [0x80, 62, 0]),
                (1632, [0xB0, 64, 127]),
                (1728, [0xB0, 64, 0]),
                (1824, [0x80, 60, 0]),
                (2400, [0x90, 64, 100]),
                (2880, [0x80, 64, 0]),
                (2880, [0xB0, 64, 0]),
            ]
        );
        assert_eq!(note_count(&tr), 4);
        assert!(matches!(tr.events.last().map(|e| (e.tick, &e.data)), Some((2880, EvData::Meta(0x2F, _)))));
    }

    #[test]
    fn each_loop_pass_can_become_a_track() {
        let tl = timeline();
        let rec = loop_recording();
        let first = to_track_pass(&rec, 2.0, &tl, "1", |_| ChannelSetup::default(), Some(0));
        assert_eq!(
            midi(&first),
            [(1440, [0x90, 60, 100]), (1632, [0xB0, 64, 127]), (1824, [0x80, 60, 0]), (2400, [0x90, 64, 100]), (2880, [0x80, 64, 0]), (2880, [0xB0, 64, 0])]
        );
        let second = to_track_pass(&rec, 2.0, &tl, "2", |_| ChannelSetup::default(), Some(1));
        assert_eq!(
            midi(&second),
            [(960, [0xB0, 64, 127]), (960, [0x90, 67, 100]), (979, [0x80, 67, 0]), (1440, [0x90, 62, 100]), (1632, [0x80, 62, 0]), (1728, [0xB0, 64, 0])]
        );
        assert!(matches!(second.events.last().map(|e| (e.tick, &e.data)), Some((1920, EvData::Meta(0x2F, _)))));
    }

    #[test]
    fn punch_in_keeps_only_what_lies_between_a_and_b() {
        let tl = timeline();
        let mut rec = Recorder::new(0.0);
        rec.punch = Some((1.0, 2.0));
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        rec.clock.sync(t0, 0.0, 1.0);
        rec.push(at(300), &[0xB0, 7, 90]); // im Vorlauf eingestellt: gilt ab A
        rec.push(at(400), &[0x90, 60, 100]); // im Vorlauf gespielt: fällt weg
        rec.push(at(800), &[0xB0, 64, 127]); // im Vorlauf getreten: ab A getreten
        rec.push(at(1200), &[0x80, 60, 0]);
        rec.push(at(1500), &[0x90, 64, 100]); // klingt über B hinaus: endet bei B
        rec.push(at(2100), &[0x90, 67, 100]); // nach B: fällt weg
        rec.push(at(2200), &[0x80, 67, 0]);
        rec.push(at(2300), &[0x80, 64, 0]);
        let setup = |ch: u8| ChannelSetup { msgs: vec![([0xC0 | ch, 5, 0], 1)], shift: 0, drum: false };
        let tr = to_track(&rec, 2.4, &tl, "P", setup);
        assert_eq!(
            midi(&tr),
            [(960, [0xC0, 5, 0]), (960, [0xB0, 7, 90]), (960, [0xB0, 64, 127]), (1440, [0x90, 64, 100]), (1920, [0x80, 64, 0]), (1920, [0xB0, 64, 0])]
        );
        assert!(matches!(tr.events.last().map(|e| (e.tick, &e.data)), Some((1920, EvData::Meta(0x2F, _)))));
        // Nur im Vorlauf gespielt: keine Note
        let mut rec = Recorder::new(0.0);
        rec.punch = Some((1.0, 2.0));
        rec.clock.sync(t0, 0.0, 1.0);
        rec.push(at(400), &[0x90, 60, 100]);
        rec.push(at(600), &[0x80, 60, 0]);
        assert_eq!(note_count(&to_track(&rec, 2.4, &tl, "P", setup)), 0);
    }

    #[test]
    fn merging_keeps_the_existing_order_and_moves_the_end() {
        let ev = |tick, d: [u8; 3]| TEvent { tick, data: EvData::Midi(d, 2) };
        let end = |tick| TEvent { tick, data: EvData::Meta(0x2F, Vec::new().into()) };
        let mut target = Track {
            events: vec![
                TEvent { tick: 0, data: EvData::Meta(3, b"Klavier".to_vec().into()) },
                ev(480, [0x90, 60, 100]),
                ev(480, [0x80, 60, 0]), // Note ohne Länge: Reihenfolge muss bleiben
                ev(960, [0x90, 64, 100]),
                ev(1440, [0x80, 64, 0]),
                end(1440),
            ],
        };
        let rec = Track {
            events: vec![
                TEvent { tick: 0, data: EvData::Meta(3, b"Aufnahme".to_vec().into()) },
                ev(480, [0xC0, 5, 0]),
                ev(480, [0x90, 67, 90]),
                ev(960, [0x80, 67, 0]),
                end(1920),
            ],
        };
        merge_into(&mut target, rec);
        assert_eq!(
            midi(&target),
            [
                (480, [0x90, 60, 100]),
                (480, [0x80, 60, 0]),
                (480, [0xC0, 5, 0]),
                (480, [0x90, 67, 90]),
                (960, [0x80, 67, 0]),
                (960, [0x90, 64, 100]),
                (1440, [0x80, 64, 0]),
            ]
        );
        assert!(matches!(&target.events[0].data, EvData::Meta(3, n) if n == b"Klavier"));
        assert_eq!(target.events.iter().filter(|e| matches!(e.data, EvData::Meta(3, _))).count(), 1);
        assert!(matches!(target.events.last().map(|e| (e.tick, &e.data)), Some((1920, EvData::Meta(0x2F, _)))));
    }

    #[test]
    fn only_changed_settings_are_written_into_an_existing_track() {
        let mut song = Song::new_empty("Test");
        let ev = |tick, d: [u8; 3], n| TEvent { tick, data: EvData::Midi(d, n) };
        song.tracks.push(Track { events: vec![ev(0, [0xB0, 0, 0], 2), ev(0, [0xC0, 5, 0], 1), ev(0, [0xB0, 7, 90], 2), ev(2000, [0xB0, 7, 30], 2)] });
        let mut defaults = [0u8; 128];
        (defaults[7], defaults[10], defaults[91]) = (100, 64, 40);
        let st = channel_state(&song, 0, 960, &defaults);
        assert_eq!((st.bank, st.program, st.cc[7], st.cc[10]), ((0, 0), 5, 90, 64));
        let cc = |n: u8, v: u8| ([0xB0, n, v], 2u8);
        let rpn = [cc(101, 0), cc(100, 0), cc(6, 12), cc(38, 0), cc(101, 127), cc(100, 127)];
        // Gleicher Klang: nur die RPN-Gruppe und der geänderte Hall bleiben
        let mut setup = ChannelSetup { msgs: [cc(0, 0), cc(32, 0), ([0xC0, 5, 0], 1)].into_iter().chain(rpn).chain([cc(7, 90), cc(10, 64), cc(91, 70)]).collect(), shift: 0, drum: false };
        keep_changes(&mut setup, &st);
        assert_eq!(setup.msgs, rpn.into_iter().chain([cc(91, 70)]).collect::<Vec<_>>());
        // Anderes Programm: Bank und Programm zusammen
        let mut setup = ChannelSetup { msgs: vec![cc(0, 0), cc(32, 0), ([0xC0, 6, 0], 1)], shift: 0, drum: false };
        keep_changes(&mut setup, &st);
        assert_eq!(setup.msgs, [cc(0, 0), cc(32, 0), ([0xC0, 6, 0], 1)]);
    }

    #[test]
    fn quantize_snaps_starts_and_keeps_or_snaps_lengths() {        let ev = |tick, d: [u8; 3]| TEvent { tick, data: EvData::Midi(d, 2) };
        let make = || Track {
            events: vec![
                ev(10, [0x90, 60, 100]),
                ev(200, [0x80, 60, 0]),
                ev(230, [0x90, 62, 100]),
                ev(500, [0x80, 62, 0]),
                TEvent { tick: 500, data: EvData::Meta(0x2F, vec![].into()) },
            ],
        };
        let mut t = make();
        assert_eq!(quantize(&mut t, 240, 1.0, false), 2);
        assert_eq!(midi(&t), [(0, [0x90, 60, 100]), (190, [0x80, 60, 0]), (240, [0x90, 62, 100]), (510, [0x80, 62, 0])]);
        assert_eq!(t.events.last().unwrap().tick, 510, "Spurende hinter der letzten Note");
        let mut t = make();
        quantize(&mut t, 240, 1.0, true);
        assert_eq!(midi(&t), [(0, [0x90, 60, 100]), (240, [0x80, 60, 0]), (240, [0x90, 62, 100]), (480, [0x80, 62, 0])]);
        // Halbe Stärke: halber Weg
        let mut t = make();
        quantize(&mut t, 240, 0.5, false);
        assert_eq!(midi(&t)[0], (5, [0x90, 60, 100]));
    }

    #[test]
    fn click_fades_out() {
        let mut c = Click::default();
        c.start(true, 48000.0);
        let (mut l, mut r) = (vec![0f32; 2000], vec![0f32; 2000]);
        c.render(&mut l, &mut r, 1.0);
        let peak = l[..200].iter().fold(0f32, |m, v| m.max(v.abs()));
        assert!(peak > 0.2 && l[1440..].iter().all(|v| *v == 0.0), "Spitze {peak}");
        assert_eq!(l, r);
    }
}
