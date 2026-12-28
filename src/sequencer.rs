//! Spielt eine Zeitleiste ab: Stummschalten/Solo pro Spur, Tempo- und Tonhöhenänderung,
//! Springen mit Nachführen der Regler und Programme.

use crate::midifile::{TlKind, Timeline};
use std::sync::Arc;

#[derive(Clone, Debug)]
pub enum Out {
    Short([u8; 3], u8),
    SysEx(Arc<[u8]>),
}

impl Out {
    pub fn bytes(&self) -> &[u8] {
        match self {
            Out::Short(d, n) => &d[..1 + *n as usize],
            Out::SysEx(v) => v,
        }
    }
}

pub struct Sequencer {
    pub timeline: Arc<Timeline>,
    pub pos: f64,
    next: usize,
    pub playing: bool,
    pub ended: bool,
    pub speed: f64,
    pub transpose: i32,
    pub mute: Vec<bool>,
    pub solo: Vec<bool>,
    /// Klingende Noten: (Spur, Kanal, Originaltaste, gesendete Taste)
    sounding: Vec<(u16, u8, u8, u8)>,
    /// Neuer Liedtext seit der letzten Abfrage
    pub lyrics: Vec<String>,
    /// A-B-Schleife: Start und Ende in Sekunden
    pub ab: Option<(f64, f64)>,
    /// Punkt B erreicht, der Sprung zu A steht aus (`loop_jump`)
    loop_due: bool,
    /// Während einer Aufnahme: läuft über das Ende des Lieds hinaus weiter
    pub open_end: bool,
    /// Übungsmodus: eine Spur schweigt, das Lied wartet auf ihre Töne
    pub practice: Option<crate::practice::Practice>,
}

impl Sequencer {
    pub fn new(timeline: Arc<Timeline>) -> Sequencer {
        let n = timeline.track_count;
        Sequencer {
            timeline,
            pos: 0.0,
            next: 0,
            playing: false,
            ended: false,
            speed: 1.0,
            transpose: 0,
            mute: vec![false; n],
            solo: vec![false; n],
            sounding: Vec::new(),
            lyrics: Vec::new(),
            ab: None,
            loop_due: false,
            open_end: false,
            practice: None,
        }
    }

    /// Übungsmodus: Taste des Instruments
    pub fn practice_key(&mut self, key: u8) {
        if let Some(p) = self.practice.as_mut().filter(|_| self.playing) {
            p.key(key, self.pos, self.speed, self.transpose);
        }
    }

    /// Gültige A-B-Schleife (B mindestens eine Zehntelsekunde nach A)
    fn ab_range(&self) -> Option<(f64, f64)> {
        self.ab.filter(|&(a, b)| b > a + 0.1)
    }

    /// Springt zu Punkt A, wenn `advance` Punkt B erreicht hat. Gibt `true` zurück, wenn
    /// gesprungen wurde (der Aufrufer kann vorher Effektzustände zurücksetzen).
    pub fn loop_jump(&mut self, out: &mut Vec<Out>) -> bool {
        if !std::mem::take(&mut self.loop_due) {
            return false;
        }
        let Some((a, _)) = self.ab_range() else { return false };
        if let Some(p) = &mut self.practice {
            p.finish_pass();
        }
        self.seek(a, out);
        true
    }

    pub fn duration(&self) -> f64 {
        self.timeline.duration
    }

    fn audible(&self, track: u16) -> bool {
        let t = track as usize;
        if self.practice.as_ref().is_some_and(|p| p.track == track) {
            false
        } else if self.solo.iter().any(|&s| s) {
            self.solo.get(t).copied().unwrap_or(false)
        } else {
            !self.mute.get(t).copied().unwrap_or(false)
        }
    }

    /// Spielt `dt` Sekunden (Echtzeit) weiter.
    pub fn advance(&mut self, dt: f64, out: &mut Vec<Out>) {
        self.advance_inner(dt, out, None);
    }

    /// Wie `advance`; legt zusätzlich für jeden Eintrag in `out` ab, wie viele Sekunden
    /// (Echtzeit) nach Beginn dieses Schritts er fällig ist (für samplegenaues Timing)
    pub fn advance_timed(&mut self, dt: f64, out: &mut Vec<Out>, at: &mut Vec<f64>) {
        at.resize(out.len(), 0.0);
        self.advance_inner(dt, out, Some(at));
        at.resize(out.len(), dt);
    }

    fn advance_inner(&mut self, dt: f64, out: &mut Vec<Out>, mut at: Option<&mut Vec<f64>>) {
        if !self.playing || self.loop_due {
            return;
        }
        let before = self.pos;
        self.pos += dt * self.speed;
        // Übungsmodus: vor dem nächsten Ton stehen bleiben, bis er gespielt ist
        let mut held = false;
        if let Some(p) = &mut self.practice {
            if let Some(t) = p.limit().filter(|&t| self.pos >= t) {
                (self.pos, held) = (t.max(before), true);
            }
            p.waiting = held;
        }
        // A-B-Schleife: nur bis B spielen, danach springt `loop_jump` zu A
        let mut limit = self.pos;
        if let Some((_, b)) = self.ab_range() {
            if before < b && self.pos >= b {
                (limit, self.pos, self.loop_due) = (b, b, true);
            }
        }
        let tl = self.timeline.clone();
        let whole = !self.loop_due && !held;
        while self.next < tl.events.len() && (tl.events[self.next].time < limit || whole && tl.events[self.next].time <= limit) {
            let e = &tl.events[self.next];
            self.next += 1;
            self.dispatch(&tl, e.track, &e.kind, out, false);
            if let Some(at) = at.as_deref_mut() {
                at.resize(out.len(), ((e.time - before) / self.speed).clamp(0.0, dt));
            }
        }
        if whole && !self.open_end && self.next >= tl.events.len() && self.pos >= tl.duration {
            self.playing = false;
            self.ended = true;
            if let Some(p) = &mut self.practice {
                p.finish_pass();
            }
            self.release_all(out);
        }
    }

    fn dispatch(&mut self, tl: &Timeline, track: u16, kind: &TlKind, out: &mut Vec<Out>, chase: bool) {
        match kind {
            TlKind::Short(d, n) => {
                let st = d[0] & 0xF0;
                let ch = d[0] & 0x0F;
                match st {
                    0x90 if d[2] > 0 => {
                        if chase || !self.audible(track) {
                            return;
                        }
                        let k = self.shift(ch, d[1]);
                        // Gleiche Taste noch an: beide klingen (wie VirtualMIDISynth); jedes
                        // Note-Off gehört zur ältesten noch offenen Note dieser Taste
                        self.sounding.push((track, ch, d[1], k));
                        out.push(Out::Short([d[0], k, d[2]], 2));
                    }
                    0x80 | 0x90 => {
                        if chase {
                            return;
                        }
                        if let Some(i) = self.sounding.iter().position(|s| s.0 == track && s.1 == ch && s.2 == d[1]) {
                            let s = self.sounding.remove(i);
                            out.push(Out::Short([0x80 | ch, s.3, d[2]], 2));
                        }
                    }
                    0xA0 => {
                        if !chase {
                            out.push(Out::Short([d[0], self.shift(ch, d[1]), d[2]], 2));
                        }
                    }
                    _ => out.push(Out::Short(*d, *n)),
                }
            }
            TlKind::SysEx(i) => out.push(Out::SysEx(tl.sysex(*i).clone())),
            TlKind::Lyric(i) => {
                if !chase {
                    self.lyrics.push(tl.lyric(*i).to_string());
                }
            }
            TlKind::Tempo => {}
        }
    }

    fn shift(&self, ch: u8, key: u8) -> u8 {
        if ch == 9 {
            key
        } else {
            (key as i32 + self.transpose).clamp(0, 127) as u8
        }
    }

    /// Beendet alle von diesem Sequenzer gespielten Noten
    pub fn release_all(&mut self, out: &mut Vec<Out>) {
        for (_, ch, _, k) in self.sounding.drain(..) {
            out.push(Out::Short([0x80 | ch, k, 0], 2));
        }
        for ch in 0..16u8 {
            out.push(Out::Short([0xB0 | ch, 64, 0], 2));
            out.push(Out::Short([0xB0 | ch, 123, 0], 2));
        }
    }

    /// Noten einer stummgeschalteten Spur beenden
    pub fn silence_track(&mut self, track: u16, out: &mut Vec<Out>) {
        let mut i = 0;
        while i < self.sounding.len() {
            if !self.audible(self.sounding[i].0) || self.sounding[i].0 == track && !self.audible(track) {
                let s = self.sounding.remove(i);
                out.push(Out::Short([0x80 | s.1, s.3, 0], 2));
            } else {
                i += 1;
            }
        }
    }

    /// Springt nach `t` Sekunden. Gibt zuerst Reset-Nachrichten, dann alle
    /// Regler-, Programm- und SysEx-Ereignisse bis zu dieser Stelle aus.
    pub fn seek(&mut self, t: f64, out: &mut Vec<Out>) {
        self.release_all(out);
        for ch in 0..16u8 {
            out.push(Out::Short([0xB0 | ch, 121, 0], 2));
            out.push(Out::Short([0xB0 | ch, 0, 0], 2));
            out.push(Out::Short([0xB0 | ch, 32, 0], 2));
            out.push(Out::Short([0xC0 | ch, 0, 0], 1));
            out.push(Out::Short([0xB0 | ch, 7, 100], 2));
            out.push(Out::Short([0xB0 | ch, 10, 64], 2));
            out.push(Out::Short([0xB0 | ch, 91, 40], 2));
            out.push(Out::Short([0xB0 | ch, 93, 0], 2));
            out.push(Out::Short([0xE0 | ch, 0, 64], 2));
        }
        let tl = self.timeline.clone();
        // Bei der Aufnahme geht es auch hinter das Liedende
        let t = if self.open_end { t.max(0.0) } else { t.clamp(0.0, tl.duration) };
        self.next = 0;
        while self.next < tl.events.len() && tl.events[self.next].time < t {
            let e = &tl.events[self.next];
            self.next += 1;
            self.dispatch(&tl, e.track, &e.kind, out, true);
        }
        // Pedale nicht mitnehmen, sonst hängen Töne
        for ch in 0..16u8 {
            out.push(Out::Short([0xB0 | ch, 64, 0], 2));
        }
        self.pos = t;
        self.ended = false;
        self.loop_due = false;
        if let Some(p) = &mut self.practice {
            p.reposition(t);
        }
    }

    pub fn take_lyrics(&mut self) -> Vec<String> {
        std::mem::take(&mut self.lyrics)
    }
}

/// Versatz in Abtastwerten für jedes Ereignis eines Blocks von `n` Werten (Zeiten aus
/// `advance_timed`). Gibt es mehr als `max_groups` verschiedene Zeitpunkte, kommen sie auf ein
/// Raster, damit dichte Stellen den Block nicht in zu viele Stücke teilen (1 = alle am Anfang).
pub fn sample_offsets(at: &[f64], sr: f64, n: usize, max_groups: usize, offs: &mut Vec<usize>) {
    offs.clear();
    if max_groups <= 1 {
        offs.resize(at.len(), 0);
        return;
    }
    offs.extend(at.iter().map(|&t| ((t * sr).round().max(0.0) as usize).min(n)));
    let mut groups = 0;
    let mut last = usize::MAX;
    for &o in offs.iter() {
        if o != last {
            groups += 1;
            last = o;
        }
    }
    if groups > max_groups {
        let grid = n.div_ceil(max_groups).max(1);
        offs.iter_mut().for_each(|o| *o = *o / grid * grid);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::midifile::TlEvent;

    /// Eine Note je Sekunde (Taste 60 + Sekunde), Lied 10 s lang
    fn seq() -> Sequencer {
        let mut events = Vec::new();
        for s in 0..10u8 {
            let time = s as f64;
            events.push(TlEvent { time, track: 0, kind: TlKind::Short([0x90, 60 + s, 100], 2) });
            events.push(TlEvent { time: time + 0.5, track: 0, kind: TlKind::Short([0x80, 60 + s, 0], 2) });
        }
        let tl = Timeline { events, duration: 10.0, tempo_map: vec![(0, 0.0, 500_000)], ppq: 480, smpte: false, track_count: 1, parts: Default::default(), meter: Vec::new(), sysex: Vec::new(), lyrics: Vec::new() };
        let mut s = Sequencer::new(Arc::new(tl));
        s.playing = true;
        s
    }

    /// Spielt `secs` Sekunden in 10-ms-Schritten und liefert die angeschlagenen Tasten
    fn play(s: &mut Sequencer, secs: f64) -> Vec<u8> {
        let mut keys = Vec::new();
        let mut out = Vec::new();
        for _ in 0..(secs * 100.0).round() as usize {
            s.advance(0.01, &mut out);
            s.loop_jump(&mut out);
            for o in out.drain(..) {
                if let [0x90, k, v] = o.bytes() {
                    if *v > 0 {
                        keys.push(*k);
                    }
                }
            }
        }
        keys
    }

    #[test]
    fn ab_loop_repeats_the_range() {
        let mut s = seq();
        s.ab = Some((2.0, 4.0));
        // 0..2 s normal, dann dreimal 2..4 s (Note bei 4 s gehört nicht mehr dazu)
        let keys = play(&mut s, 8.0);
        assert_eq!(keys, [60, 61, 62, 63, 62, 63, 62, 63], "{keys:?}");
        assert!(s.playing && !s.ended);
        // Schleife aufheben: läuft bis zum Ende weiter
        s.ab = None;
        let keys = play(&mut s, 8.0);
        assert_eq!(keys.last(), Some(&69));
        assert!(s.ended);
    }

    #[test]
    fn ab_loop_up_to_the_end_of_the_song() {
        let mut s = seq();
        s.ab = Some((8.0, 10.0));
        s.seek(7.5, &mut Vec::new());
        let keys = play(&mut s, 5.0);
        assert_eq!(keys, [68, 69, 68, 69, 68], "{keys:?}");
        assert!(!s.ended);
    }

    #[test]
    fn timed_events_get_their_sample_offsets() {
        let mut s = seq();
        let (mut out, mut at, mut offs) = (Vec::new(), Vec::new(), Vec::new());
        // Note an bei 0 s, aus bei 0,5 s, nächste an bei 1 s
        s.advance_timed(1.2, &mut out, &mut at);
        assert_eq!(out.len(), 3);
        assert_eq!(at, [0.0, 0.5, 1.0]);
        sample_offsets(&at, 100.0, 120, 8, &mut offs);
        assert_eq!(offs, [0, 50, 100], "genau an ihren Abtastwerten");
        // Zu viele Zeitpunkte: Raster, damit der Block nicht zu oft geteilt wird
        sample_offsets(&at, 100.0, 120, 2, &mut offs);
        assert_eq!(offs, [0, 0, 60]);
        sample_offsets(&at, 100.0, 120, 1, &mut offs);
        assert_eq!(offs, [0, 0, 0], "Black MIDI: alle am Blockanfang");
    }

    #[test]
    fn doubled_notes_both_sound() {
        // Verdoppelte Note (zweimal dieselbe Taste zur selben Zeit, wie in vielen Dateien):
        // beide Anschläge gehen hinaus, kein Note-Off dazwischen (wie VirtualMIDISynth)
        let on = TlKind::Short([0x90, 40, 37], 2);
        let off = TlKind::Short([0x80, 40, 0], 2);
        let events = vec![
            TlEvent { time: 0.0, track: 0, kind: on },
            TlEvent { time: 0.0, track: 0, kind: on },
            TlEvent { time: 1.0, track: 0, kind: off },
            TlEvent { time: 1.0, track: 0, kind: off },
        ];
        let tl = Timeline { events, duration: 2.0, tempo_map: vec![(0, 0.0, 500_000)], ppq: 480, smpte: false, track_count: 1, parts: Default::default(), meter: Vec::new(), sysex: Vec::new(), lyrics: Vec::new() };
        let mut s = Sequencer::new(Arc::new(tl));
        s.playing = true;
        let mut out = Vec::new();
        s.advance(0.5, &mut out);
        let sent: Vec<[u8; 3]> = out.drain(..).filter_map(|o| <[u8; 3]>::try_from(o.bytes()).ok()).collect();
        assert_eq!(sent, [[0x90, 40, 37], [0x90, 40, 37]]);
        s.advance(1.0, &mut out);
        let offs = out.drain(..).filter(|o| o.bytes().first() == Some(&0x80)).count();
        assert_eq!(offs, 2, "jede Note bekommt ihr Note-Off");
    }
}
