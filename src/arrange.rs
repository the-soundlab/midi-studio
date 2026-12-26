//! Takte kopieren, ausschneiden, einfügen und löschen, leere Takte einfügen (reine Logik ohne
//! Oberfläche; die Takte rechnet der Aufrufer in Ticks um).
//!
//! Kopiert werden Kanalnachrichten (Noten, Regler, Programme, Pitchbend) und Texte (Text,
//! Liedtext, Marker, Stichwort), nicht Tempo, Taktart, Tonart oder SysEx: Die gehören zur Stelle im
//! Lied, nicht zum Ausschnitt. Noten, die über das Ende des Bereichs hinausklingen, enden dort.
//! Ein gehaltenes Pedal wird am Anfang des Ausschnitts gesetzt und am Ende gelöst, so klingt ein
//! eingefügter Ausschnitt wie das Original.

use crate::midifile::{EvData, Song, TEvent, Track};
use crate::recorder::sort_events;

/// Ausschnitt aus einer oder mehreren Spuren
#[derive(Clone, Debug)]
pub struct Clip {
    /// Länge in Ticks
    pub len: u64,
    /// Zahl der Takte (für Ansagen)
    pub bars: u64,
    /// Spurnummer beim Kopieren und ihre Ereignisse ab Tick 0 (ohne Spurende)
    pub tracks: Vec<(usize, Vec<TEvent>)>,
}

impl Clip {
    pub fn notes(&self) -> usize {
        self.tracks.iter().flat_map(|(_, e)| e).filter(|e| matches!(&e.data, EvData::Midi(d, _) if is_on(d))).count()
    }
}

/// Wie ein Ausschnitt ins Lied kommt
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Zum Vorhandenen dazu
    Mix,
    /// Das Vorhandene im Bereich weicht
    Replace,
    /// Alles ab der Stelle rückt nach hinten (in allen Spuren)
    Insert,
}

fn is_on(d: &[u8; 3]) -> bool {
    d[0] & 0xF0 == 0x90 && d[2] > 0
}

fn is_off(d: &[u8; 3]) -> bool {
    d[0] & 0xF0 == 0x80 || d[0] & 0xF0 == 0x90 && d[2] == 0
}

fn is_end(e: &TEvent) -> bool {
    matches!(e.data, EvData::Meta(0x2F, _))
}

/// Gehört zum Ausschnitt: Kanalnachrichten und Texte
fn movable(e: &EvData) -> bool {
    matches!(e, EvData::Midi(..) | EvData::Meta(1 | 5 | 6 | 7, _))
}

fn pedal(d: &[u8; 3]) -> Option<(u8, bool)> {
    (d[0] & 0xF0 == 0xB0 && d[1] == 64).then_some((d[0] & 0x0F, d[2] >= 64))
}

fn pedal_msg(ch: u8, down: bool) -> EvData {
    EvData::Midi([0xB0 | ch, 64, if down { 127 } else { 0 }], 2)
}

/// Kanäle mit getretenem Pedal unmittelbar vor `tick`
fn pedal_down_before(events: &[TEvent], tick: u64) -> [bool; 16] {
    let mut down = [false; 16];
    for e in events.iter().take_while(|e| e.tick < tick) {
        if let EvData::Midi(d, _) = &e.data {
            if let Some((ch, v)) = pedal(d) {
                down[ch as usize] = v;
            }
        }
    }
    down
}

/// Index des Notenendes zur Note bei `i`
fn off_index(events: &[TEvent], i: usize) -> Option<usize> {
    let EvData::Midi(on, _) = &events.get(i)?.data else { return None };
    let (ch, key) = (on[0] & 0x0F, on[1]);
    events.iter().enumerate().skip(i + 1).find_map(|(j, e)| match &e.data {
        EvData::Midi(d, _) if is_off(d) && d[0] & 0x0F == ch && d[1] == key => Some(j),
        _ => None,
    })
}

/// Räumt eine Spur auf: gleiche Zustände, die im selben Tick doppelt stehen (etwa nach
/// mehrfachem Einfügen), fallen weg; das Spurende kommt hinter das letzte Ereignis (mindestens
/// an seine alte Stelle)
fn tidy(tr: &mut Track) {
    let mut tick = u64::MAX;
    let mut seen: Vec<(u32, [u8; 3])> = Vec::new();
    tr.events.retain(|e| {
        if e.tick != tick {
            tick = e.tick;
            seen.clear();
        }
        let EvData::Midi(d, _) = &e.data else { return true };
        let Some(k) = state_key(d).or_else(|| pedal(d).map(|(ch, _)| 0xB0 << 16 | (ch as u32) << 8 | 64)) else { return true };
        match seen.iter_mut().find(|x| x.0 == k) {
            Some(x) if x.1 == *d => false,
            Some(x) => {
                x.1 = *d;
                true
            }
            None => {
                seen.push((k, *d));
                true
            }
        }
    });
    let mut end = 0;
    tr.events.retain(|e| {
        if is_end(e) {
            end = end.max(e.tick);
            false
        } else {
            true
        }
    });
    end = end.max(tr.events.last().map_or(0, |e| e.tick));
    tr.events.push(TEvent { tick: end, data: EvData::Meta(0x2F, Vec::new().into()) });
}

/// Letzter Tick des Lieds (Spurenden eingeschlossen)
pub fn song_end(song: &Song) -> u64 {
    song.tracks.iter().filter_map(|t| t.events.last()).map(|e| e.tick).max().unwrap_or(0)
}

/// Kopiert die Spuren `tracks` zwischen `a` (einschließlich) und `b` (ausschließlich)
pub fn copy(song: &Song, tracks: &[usize], a: u64, b: u64, bars: u64) -> Clip {
    let len = b.saturating_sub(a);
    let mut out = Vec::new();
    for &t in tracks {
        let Some(tr) = song.tracks.get(t) else { continue };
        let ev = &tr.events;
        let mut clip: Vec<TEvent> = Vec::new();
        let at_start = pedal_down_before(ev, a);
        for (ch, &down) in at_start.iter().enumerate() {
            if down {
                clip.push(TEvent { tick: 0, data: pedal_msg(ch as u8, true) });
            }
        }
        for (i, e) in ev.iter().enumerate() {
            if e.tick < a || !movable(&e.data) || track_setup(e) {
                continue;
            }
            if e.tick >= b {
                break;
            }
            match &e.data {
                EvData::Midi(d, _) if is_on(d) => {
                    let stop = off_index(ev, i).map_or(b, |j| ev[j].tick).min(b);
                    clip.push(TEvent { tick: e.tick - a, data: e.data.clone() });
                    clip.push(TEvent { tick: stop - a, data: EvData::Midi([0x80 | (d[0] & 0x0F), d[1], 0], 2) });
                }
                // Notenenden kommen mit ihrem Anfang; die von früher begonnenen Noten entfallen
                EvData::Midi(d, _) if is_off(d) => {}
                _ => clip.push(TEvent { tick: e.tick - a, data: e.data.clone() }),
            }
        }
        let at_end = pedal_down_before(ev, b);
        for (ch, &down) in at_end.iter().enumerate() {
            if down {
                clip.push(TEvent { tick: len, data: pedal_msg(ch as u8, false) });
            }
        }
        // Leere Spuren nur, wenn ausdrücklich diese eine gewählt ist (Pausen ersetzen Vorhandenes)
        if !clip.is_empty() || tracks.len() == 1 {
            sort_events(&mut clip);
            out.push((t, clip));
        }
    }
    Clip { len, bars, tracks: out }
}

/// Schlüssel eines Zustands, den eine Kanalnachricht setzt: Regler (je Nummer, ohne Pedal),
/// Programm, Kanaldruck, Pitchbend
fn state_key(d: &[u8; 3]) -> Option<u32> {
    let (kind, ch) = (d[0] & 0xF0, d[0] & 0x0F);
    match kind {
        0xB0 if d[1] != 64 => Some((kind as u32) << 16 | (ch as u32) << 8 | d[1] as u32),
        0xC0 | 0xD0 | 0xE0 => Some((kind as u32) << 16 | (ch as u32) << 8),
        _ => None,
    }
}

/// Entfernt Noten, Regler und Texte zwischen `a` und `b` aus einer Spur. Noten, die vorher
/// beginnen und hineinklingen, enden bei `a`. Was danach gilt, bleibt: Der letzte Stand jedes
/// Reglers, Programms und Pitchbends aus dem Bereich steht danach bei `b`, ein getretenes Pedal
/// wird bei `a` gelöst und bei `b` wieder getreten. Gibt die Zahl der entfernten Noten zurück.
pub fn clear(tr: &mut Track, a: u64, b: u64) -> usize {
    if b <= a {
        return 0;
    }
    #[derive(Clone, Copy, PartialEq)]
    enum Act {
        Keep,
        Drop,
        MoveToA,
    }
    let ev = &tr.events;
    let mut act = vec![Act::Keep; ev.len()];
    let mut removed = 0;
    for (i, e) in ev.iter().enumerate() {
        let EvData::Midi(d, _) = &e.data else { continue };
        if !is_on(d) {
            continue;
        }
        let off = off_index(ev, i);
        if e.tick < a {
            if let Some(j) = off.filter(|&j| ev[j].tick > a) {
                act[j] = Act::MoveToA;
            }
        } else if e.tick < b {
            act[i] = Act::Drop;
            removed += 1;
            if let Some(j) = off {
                act[j] = Act::Drop;
            }
        }
    }
    // Zustände im Bereich: der jeweils letzte kommt nach `b` (in der ursprünglichen Reihenfolge)
    let mut last: Vec<(u32, usize)> = Vec::new();
    for (i, e) in ev.iter().enumerate() {
        if !(a..b).contains(&e.tick) || !movable(&e.data) || track_setup(e) {
            continue;
        }
        match &e.data {
            EvData::Midi(d, _) if is_on(d) || is_off(d) => {}
            EvData::Midi(d, _) => {
                act[i] = Act::Drop;
                if let Some(k) = state_key(d) {
                    last.retain(|x| x.0 != k);
                    last.push((k, i));
                }
            }
            _ => act[i] = Act::Drop,
        }
    }
    let (down_a, down_b) = (pedal_down_before(ev, a), pedal_down_before(ev, b));
    // Reihenfolge bei gleichem Tick: Notenenden, nachgetragene Zustände, Übriges, gelöstes Pedal
    let mut out: Vec<(TEvent, u8)> = Vec::with_capacity(ev.len() + last.len() + 4);
    for &(_, i) in &last {
        out.push((TEvent { tick: b, data: ev[i].data.clone() }, 1));
    }
    for ch in 0..16u8 {
        if down_b[ch as usize] {
            out.push((TEvent { tick: b, data: pedal_msg(ch, true) }, 1));
        }
        if down_a[ch as usize] {
            out.push((TEvent { tick: a, data: pedal_msg(ch, false) }, 3));
        }
    }
    for (i, e) in tr.events.drain(..).enumerate() {
        let off = matches!(&e.data, EvData::Midi(d, _) if is_off(d));
        match act[i] {
            Act::Keep => out.push((e, if off { 0 } else { 2 })),
            Act::Drop => {}
            Act::MoveToA => out.push((TEvent { tick: a, ..e }, 0)),
        }
    }
    // Die nachgetragenen Ereignisse stehen vorn: bei gleichem Rang vor den alten
    out.sort_by_key(|(e, rank)| (e.tick, *rank));
    tr.events = out.into_iter().map(|(e, _)| e).collect();
    tidy(tr);
    removed
}

/// Alles ab `at` in allen Spuren um `by` Ticks nach hinten (Platz für leere Takte). Noten, die
/// über die Stelle klingen, enden dort; ein getretenes Pedal wird dort gelöst und dahinter
/// wieder getreten. Am Liedanfang bleibt die Einrichtung bei Tick 0.
pub fn insert_space(song: &mut Song, at: u64, by: u64) {
    if by == 0 {
        return;
    }
    for tr in &mut song.tracks {
        let ev = &tr.events;
        let mut cut = vec![false; ev.len()];
        for (i, e) in ev.iter().enumerate() {
            if e.tick < at && matches!(&e.data, EvData::Midi(d, _) if is_on(d)) {
                if let Some(j) = off_index(ev, i).filter(|&j| ev[j].tick > at) {
                    cut[j] = true;
                }
            }
        }
        let down = pedal_down_before(ev, at);
        for (e, cut) in tr.events.iter_mut().zip(cut) {
            // Genau an der Stelle bleiben Notenenden (sie gehören zu früheren Noten). Am Liedanfang
            // bleibt auch die Einrichtung (Programm, Regler, Tempo, Taktart, Namen) stehen und gilt
            // für die neuen Takte; sonst rückt sie mit dem Takt, zu dem sie gehört.
            let moves = match &e.data {
                EvData::Midi(d, _) if is_off(d) => false,
                EvData::Midi(d, _) if at == 0 => is_on(d),
                EvData::Meta(1 | 5 | 6 | 7, _) => true,
                _ => at > 0,
            };
            if cut {
                e.tick = at;
            } else if e.tick > at || (e.tick == at && moves) {
                e.tick += by;
            }
        }
        for ch in 0..16u8 {
            if down[ch as usize] {
                tr.events.push(TEvent { tick: at, data: pedal_msg(ch, false) });
                tr.events.push(TEvent { tick: at + by, data: pedal_msg(ch, true) });
            }
        }
        sort_events(&mut tr.events);
        tidy(tr);
    }
}

/// Löscht die Takte zwischen `a` und `b` in allen Spuren; alles dahinter rückt nach vorn.
/// Tempo- und Taktartwechsel im Bereich gelten ab `a`. Gibt die Zahl der entfernten Noten zurück.
pub fn delete_range(song: &mut Song, a: u64, b: u64) -> usize {
    if b <= a {
        return 0;
    }
    let d = b - a;
    let mut removed = 0;
    for tr in &mut song.tracks {
        removed += clear(tr, a, b);
        for e in &mut tr.events {
            if e.tick >= b {
                e.tick -= d;
            } else if e.tick > a {
                e.tick = a;
            }
        }
        sort_events(&mut tr.events);
        tidy(tr);
    }
    removed
}

/// Wohin eine Spur des Ausschnitts kommt
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target {
    pub track: usize,
    /// In eine andere Spur: alles auf diesen Kanal, ohne die Einrichtung der Quelle (Programm,
    /// Bank, Lautstärke, Panorama, Hall, Chorus, RPN/NRPN), damit die Zielspur ihren Klang behält
    pub channel: Option<u8>,
}

impl Target {
    pub fn same(track: usize) -> Target {
        Target { track, channel: None }
    }
}

/// Einrichtung der Spur bei Tick 0: gehört zur Spur, nicht zum ersten Takt; wird weder kopiert
/// noch geleert
fn track_setup(e: &TEvent) -> bool {
    e.tick == 0 && matches!(&e.data, EvData::Midi(d, _) if setup_msg(d))
}

/// Einrichtung eines Kanals, die beim Einfügen in eine andere Spur entfällt
fn setup_msg(d: &[u8; 3]) -> bool {
    match d[0] & 0xF0 {
        0xC0 => true,
        0xB0 => matches!(d[1], 0 | 32 | 7 | 10 | 91 | 93 | 6 | 38 | 98..=101),
        _ => false,
    }
}

/// Fügt den Ausschnitt `times`-mal hintereinander ab `at` ein. `targets` nennt zu jeder Spur des
/// Ausschnitts das Ziel. Gibt die Zahl der eingefügten Noten zurück.
pub fn paste(song: &mut Song, clip: &Clip, targets: &[Target], at: u64, times: u32, mode: Mode) -> usize {
    let times = times.max(1) as u64;
    let span = clip.len * times;
    match mode {
        Mode::Insert => insert_space(song, at, span),
        Mode::Replace => {
            for t in targets {
                if let Some(tr) = song.tracks.get_mut(t.track) {
                    clear(tr, at, at + span);
                }
            }
        }
        Mode::Mix => {}
    }
    let mut count = 0;
    for ((_, evs), t) in clip.tracks.iter().zip(targets) {
        let Some(tr) = song.tracks.get_mut(t.track) else { continue };
        let evs: Vec<TEvent> = match t.channel {
            None => evs.clone(),
            Some(c) => evs
                .iter()
                .filter_map(|e| match &e.data {
                    EvData::Midi(d, _) if setup_msg(d) => None,
                    EvData::Midi(d, n) => Some(TEvent { tick: e.tick, data: EvData::Midi([d[0] & 0xF0 | (c & 0x0F), d[1], d[2]], *n) }),
                    _ => Some(e.clone()),
                })
                .collect(),
        };
        let mut add: Vec<TEvent> = Vec::with_capacity(evs.len() * times as usize);
        for r in 0..times {
            let base = at + r * clip.len;
            add.extend(evs.iter().map(|e| TEvent { tick: base + e.tick, data: e.data.clone() }));
        }
        count += add.iter().filter(|e| matches!(&e.data, EvData::Midi(d, _) if is_on(d))).count();
        sort_events(&mut add);
        merge(tr, add, at + span);
    }
    count
}

/// Fügt sortierte Ereignisse in eine Spur ein. Bei gleichem Tick kommen Notenenden und alles am
/// Ende des Ausschnitts (`end`: Notenenden, gelöstes Pedal) vor die vorhandenen Ereignisse, so
/// gilt dahinter wieder der Zustand der Spur; alles andere kommt hinter sie.
fn merge(tr: &mut Track, add: Vec<TEvent>, end: u64) {
    let mut out = Vec::with_capacity(tr.events.len() + add.len());
    let mut old = std::mem::take(&mut tr.events).into_iter().peekable();
    for e in add {
        let first = e.tick == end || matches!(&e.data, EvData::Midi(d, _) if is_off(d));
        while let Some(o) = old.peek() {
            if o.tick < e.tick || (o.tick == e.tick && !first) {
                out.extend(old.next());
            } else {
                break;
            }
        }
        out.push(e);
    }
    out.extend(old);
    tr.events = out;
    tidy(tr);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::midifile::Division;

    fn midi(tick: u64, d: [u8; 3]) -> TEvent {
        TEvent { tick, data: EvData::Midi(d, 2) }
    }

    fn meta(tick: u64, k: u8, v: &[u8]) -> TEvent {
        TEvent { tick, data: EvData::Meta(k, v.to_vec().into()) }
    }

    /// Takt = 1920 Ticks (4/4, 480 je Viertel). Spur 0: Tempo; Spur 1: Noten in Takt 1 und 2
    fn song() -> Song {
        let t0 = Track { events: vec![meta(0, 0x51, &[7, 0xA1, 0x20]), meta(1920, 0x51, &[0x0F, 0x42, 0x40]), meta(1920, 0x2F, &[])] };
        let t1 = Track {
            events: vec![
                meta(0, 3, b"Piano"),
                midi(0, [0xC0, 5, 0]),
                midi(0, [0x90, 60, 100]),
                midi(480, [0x80, 60, 0]),
                midi(1440, [0xB0, 64, 127]),
                midi(1440, [0x90, 64, 90]),
                // klingt in Takt 2 hinein
                midi(2400, [0x80, 64, 0]),
                meta(2000, 6, b"Refrain"),
                midi(2880, [0x90, 67, 80]),
                midi(3360, [0x80, 67, 0]),
                midi(3600, [0xB0, 64, 0]),
                meta(3840, 0x2F, &[]),
            ],
        };
        let mut s = Song { path: None, format: 1, division: Division::Ppq(480), tracks: vec![t0, t1], kind: String::new(), converted: false };
        sort_events(&mut s.tracks[1].events);
        s
    }

    fn notes(tr: &Track) -> Vec<(u64, u64, u8)> {
        let ev = &tr.events;
        (0..ev.len())
            .filter_map(|i| match &ev[i].data {
                EvData::Midi(d, _) if is_on(d) => Some((ev[i].tick, off_index(ev, i).map_or(u64::MAX, |j| ev[j].tick), d[1])),
                _ => None,
            })
            .collect()
    }

    fn pedals(tr: &Track) -> Vec<(u64, u8)> {
        tr.events
            .iter()
            .filter_map(|e| match &e.data {
                EvData::Midi(d, _) if pedal(d).is_some() => Some((e.tick, d[2])),
                _ => None,
            })
            .collect()
    }

    fn ends_last(tr: &Track) -> bool {
        tr.events.last().is_some_and(is_end) && tr.events.iter().filter(|e| is_end(e)).count() == 1
    }

    #[test]
    fn copy_cuts_notes_and_carries_the_pedal() {
        let s = song();
        // Takt 2: die von Takt 1 hereinklingende Note entfällt, das Pedal ist getreten
        let c = copy(&s, &[0, 1], 1920, 3840, 1);
        assert_eq!(c.len, 1920);
        assert_eq!(c.tracks.len(), 1, "die Tempospur hat nichts zu kopieren");
        let tr = Track { events: c.tracks[0].1.clone() };
        assert_eq!(notes(&tr), vec![(960, 1440, 67)]);
        assert_eq!(pedals(&tr), vec![(0, 127), (1680, 0)]);
        assert!(tr.events.iter().any(|e| matches!(&e.data, EvData::Meta(6, _)) && e.tick == 80));
        // Takt 1: die Note über die Taktgrenze endet am Ende des Ausschnitts, Pedal wird gelöst
        let c = copy(&s, &[1], 0, 1920, 1);
        let tr = Track { events: c.tracks[0].1.clone() };
        assert_eq!(notes(&tr), vec![(0, 480, 60), (1440, 1920, 64)]);
        assert_eq!(pedals(&tr), vec![(1440, 127), (1920, 0)]);
        assert_eq!(c.notes(), 2);
        assert!(!tr.events.iter().any(|e| matches!(e.data, EvData::Meta(3, _) | EvData::Meta(0x51, _))));
    }

    #[test]
    fn paste_mixes_and_repeats() {
        let mut s = song();
        let c = copy(&s, &[1], 0, 1920, 1);
        let n = paste(&mut s, &c, &[Target::same(1)], 3840, 2, Mode::Mix);
        assert_eq!(n, 4);
        let got = notes(&s.tracks[1]);
        assert_eq!(&got[3..], &[(3840, 4320, 60), (5280, 5760, 64), (5760, 6240, 60), (7200, 7680, 64)]);
        assert!(ends_last(&s.tracks[1]));
        assert_eq!(s.tracks[1].events.last().map(|e| e.tick), Some(7680));
    }

    #[test]
    fn replace_clears_the_range_first() {
        let mut s = song();
        let c = copy(&s, &[1], 0, 480, 1);
        // Takt 2 durch das erste Viertel ersetzen: G4 verschwindet, E4 endet bei 1920
        paste(&mut s, &c, &[Target::same(1)], 1920, 4, Mode::Replace);
        let got = notes(&s.tracks[1]);
        assert_eq!(got, vec![(0, 480, 60), (1440, 1920, 64), (1920, 2400, 60), (2400, 2880, 60), (2880, 3360, 60), (3360, 3840, 60)]);
        // Pedal: vor dem Bereich getreten → bei 1920 gelöst; danach nicht mehr getreten
        assert_eq!(pedals(&s.tracks[1]), vec![(1440, 127), (1920, 0)]);
        assert!(!s.tracks[1].events.iter().any(|e| matches!(e.data, EvData::Meta(6, _))), "der Marker im Bereich weicht");
        assert!(ends_last(&s.tracks[1]));
    }

    #[test]
    fn insert_shifts_every_track() {
        let mut s = song();
        let c = copy(&s, &[1], 0, 1920, 1);
        paste(&mut s, &c, &[Target::same(1)], 1920, 1, Mode::Insert);
        // Tempowechsel rückt mit, die Note über die Grenze endet an der Einfügestelle
        assert!(s.tracks[0].events.iter().any(|e| matches!(e.data, EvData::Meta(0x51, _)) && e.tick == 3840));
        let got = notes(&s.tracks[1]);
        assert_eq!(got, vec![(0, 480, 60), (1440, 1920, 64), (1920, 2400, 60), (3360, 3840, 64), (4800, 5280, 67)]);
        // Der Marker aus Takt 2 steht jetzt in Takt 3
        assert!(s.tracks[1].events.iter().any(|e| matches!(e.data, EvData::Meta(6, _)) && e.tick == 3920));
        // Pedal: an der Stelle gelöst, im Ausschnitt wie kopiert, danach wieder getreten bis 5520
        assert_eq!(pedals(&s.tracks[1]), vec![(1440, 127), (1920, 0), (3360, 127), (3840, 0), (3840, 127), (5520, 0)]);
        assert!(ends_last(&s.tracks[0]) && ends_last(&s.tracks[1]));
    }

    #[test]
    fn delete_moves_the_rest_forward() {
        let mut s = song();
        let removed = delete_range(&mut s, 0, 1920);
        assert_eq!(removed, 2);
        // Der Tempowechsel aus Takt 2 gilt jetzt ab 0, das Tempo aus Takt 1 weicht ihm nicht,
        // steht aber davor (beide bei 0, der spätere gewinnt)
        let tempos: Vec<(u64, u8)> = s.tracks[0].events.iter().filter_map(|e| if let EvData::Meta(0x51, v) = &e.data { Some((e.tick, v[0])) } else { None }).collect();
        assert_eq!(tempos, vec![(0, 7), (0, 0x0F)]);
        assert_eq!(notes(&s.tracks[1]), vec![(960, 1440, 67)]);
        // Pedal: bei 0 gelöst (vorher nicht getreten → nichts), dann getreten wie bei Takt 2
        assert_eq!(pedals(&s.tracks[1]), vec![(0, 127), (1680, 0)]);
        assert!(s.tracks[1].events.iter().any(|e| matches!(e.data, EvData::Meta(3, _)) && e.tick == 0), "der Spurname bleibt");
        assert!(s.tracks[1].events.iter().any(|e| matches!(e.data, EvData::Midi([0xC0, 5, _], _)) && e.tick == 0), "das Programm bleibt");
        assert!(ends_last(&s.tracks[1]));
        assert_eq!(song_end(&s), 1920);
    }

    #[test]
    fn paste_into_another_track_keeps_its_sound() {
        let mut s = song();
        s.tracks.push(Track { events: vec![meta(0, 3, b"Strings"), midi(0, [0xC1, 48, 0]), midi(0, [0x91, 72, 90]), midi(480, [0x81, 72, 0]), meta(480, 0x2F, &[])] });
        let c = copy(&s, &[1], 0, 1920, 1);
        paste(&mut s, &c, &[Target { track: 2, channel: Some(1) }], 1920, 1, Mode::Mix);
        let tr = &s.tracks[2];
        assert!(!tr.events.iter().any(|e| matches!(&e.data, EvData::Midi(d, _) if d[0] & 0xF0 == 0xC0 && d[1] == 5)), "kein fremdes Programm");
        let chans: Vec<u8> = tr.events.iter().filter_map(|e| if let EvData::Midi(d, _) = &e.data { Some(d[0] & 0x0F) } else { None }).collect();
        assert!(chans.iter().all(|&c| c == 1), "alles auf Kanal 2: {chans:?}");
        assert_eq!(notes(tr), vec![(0, 480, 72), (1920, 2400, 60), (3360, 3840, 64)]);
        assert_eq!(pedals(tr), vec![(3360, 127), (3840, 0)]);
    }

    #[test]
    fn inserting_at_the_start_keeps_the_setup() {
        let mut s = song();
        insert_space(&mut s, 0, 1920);
        assert!(s.tracks[0].events.iter().any(|e| matches!(e.data, EvData::Meta(0x51, _)) && e.tick == 0), "Anfangstempo bleibt");
        assert!(s.tracks[1].events.iter().any(|e| matches!(e.data, EvData::Midi([0xC0, 5, _], _)) && e.tick == 0), "Programm bleibt");
        assert!(matches!(s.tracks[1].events[0].data, EvData::Meta(3, _)) && s.tracks[1].events[0].tick == 0, "Spurname bleibt vorn");
        assert_eq!(notes(&s.tracks[1])[0], (1920, 2400, 60));
        // Der Pedalwechsel bei 1440 rückt mit, ebenso der Tempowechsel aus Takt 2
        assert_eq!(pedals(&s.tracks[1])[0], (3360, 127));
        assert!(s.tracks[0].events.iter().any(|e| matches!(e.data, EvData::Meta(0x51, _)) && e.tick == 3840));
    }

    #[test]
    fn empty_bars_and_cut() {
        let mut s = song();
        insert_space(&mut s, 1920, 3840);
        assert_eq!(notes(&s.tracks[1])[2], (2880 + 3840, 3360 + 3840, 67));
        assert_eq!(song_end(&s), 3840 + 3840);
        let mut s = song();
        let removed = clear(&mut s.tracks[1], 1920, 3840);
        assert_eq!(removed, 1);
        assert_eq!(notes(&s.tracks[1]), vec![(0, 480, 60), (1440, 1920, 64)]);
        assert_eq!(pedals(&s.tracks[1]), vec![(1440, 127), (1920, 0)]);
        assert!(ends_last(&s.tracks[1]));
        // Die Einrichtung bei Tick 0 bleibt, ein Programmwechsel im geleerten Bereich gilt danach
        let mut s = song();
        s.tracks[1].events.insert(4, midi(960, [0xC0, 7, 0]));
        sort_events(&mut s.tracks[1].events);
        clear(&mut s.tracks[1], 0, 1920);
        let progs: Vec<(u64, u8)> = s.tracks[1].events.iter().filter_map(|e| if let EvData::Midi([0xC0, p, _], _) = &e.data { Some((e.tick, *p)) } else { None }).collect();
        assert_eq!(progs, vec![(0, 5), (1920, 7)]);
        assert_eq!(pedals(&s.tracks[1]), vec![(1920, 127), (3600, 0)]);
        // Doppelte gleiche Zustände im selben Tick fallen beim Aufräumen weg
        let mut tr = Track { events: vec![midi(0, [0xB0, 7, 100]), midi(0, [0xB0, 7, 100]), midi(0, [0xB0, 7, 50]), midi(0, [0xB0, 7, 100]), meta(0, 0x2F, &[])] };
        tidy(&mut tr);
        assert_eq!(tr.events.len(), 4, "nur die direkte Wiederholung entfällt");
    }
}
