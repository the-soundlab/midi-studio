//! Übungsmodus: Eine Spur schweigt, der Nutzer spielt sie selbst. Vor jedem ihrer Töne (oder
//! Akkorde) wartet das Lied, bis die richtigen Tasten gespielt sind.
//!
//! Der Sequenzer fragt hier, wie weit er laufen darf; das Instrument meldet jede Taste.

use crate::midifile::{Timeline, TlKind};

/// So viele Sekunden (Echtzeit) vor einem Ton zählt eine Taste schon dafür
const EARLY: f64 = 0.4;
/// Töne, die höchstens so weit auseinander beginnen, sind ein Akkord
const CHORD: f64 = 0.03;

struct Step {
    time: f64,
    /// (Kanal, Taste) wie in der Datei, jede einmal
    keys: Vec<(u8, u8)>,
}

/// Ein Durchgang: vom Anfang der Übung oder von Punkt A bis zum Ende oder zu Punkt B
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Pass {
    /// Gespielte Töne und Akkorde
    pub steps: u32,
    /// davon mit falschen Tasten
    pub faults: u32,
    /// Falsche Tasten
    pub wrong: u32,
}

impl Pass {
    /// Gut genug für mehr Tempo: höchstens jeder zehnte Ton mit einem Fehler
    pub fn good(&self) -> bool {
        self.faults * 10 <= self.steps
    }
}

pub struct Practice {
    pub track: u16,
    any_octave: bool,
    /// Transponierung des Instruments: so viele Halbtöne höher klingt, was gespielt wird
    pub shift: i32,
    steps: Vec<Step>,
    next: usize,
    /// Schon gespielte Tasten des nächsten Schritts
    hit: Vec<bool>,
    fault: bool,
    pass: Pass,
    /// Beendete Durchgänge seit der letzten Abfrage
    pub passes: Vec<Pass>,
    /// Das Lied steht vor dem nächsten Ton und wartet
    pub waiting: bool,
}

impl Practice {
    /// `None`: Die Spur hat keine Noten
    pub fn new(tl: &Timeline, track: u16, any_octave: bool) -> Option<Practice> {
        let mut steps: Vec<Step> = Vec::new();
        for e in tl.events.iter().filter(|e| e.track == track) {
            let TlKind::Short([st, k, v], _) = e.kind else { continue };
            if st & 0xF0 != 0x90 || v == 0 {
                continue;
            }
            let key = (st & 0x0F, k);
            match steps.last_mut() {
                Some(s) if e.time - s.time <= CHORD => {
                    if !s.keys.contains(&key) {
                        s.keys.push(key);
                    }
                }
                _ => steps.push(Step { time: e.time, keys: vec![key] }),
            }
        }
        (!steps.is_empty()).then(|| {
            let mut p = Practice {
                track,
                any_octave,
                shift: 0,
                steps,
                next: 0,
                hit: Vec::new(),
                fault: false,
                pass: Pass::default(),
                passes: Vec::new(),
                waiting: false,
            };
            p.reposition(0.0);
            p
        })
    }

    /// Dieselbe Übung nach einer Bearbeitung des Lieds
    pub fn rebuild(&self, tl: &Timeline) -> Option<Practice> {
        Some(Practice { shift: self.shift, ..Practice::new(tl, self.track, self.any_octave)? })
    }

    /// Weiter darf das Lied nicht laufen, bevor der nächste Ton gespielt ist
    pub fn limit(&self) -> Option<f64> {
        self.steps.get(self.next).map(|s| s.time)
    }

    /// Nach einem Sprung: Der Durchgang beginnt neu
    pub fn reposition(&mut self, t: f64) {
        self.next = self.steps.partition_point(|s| s.time < t - 1e-6);
        self.pass = Pass::default();
        self.begin_step();
    }

    fn begin_step(&mut self) {
        self.hit = vec![false; self.steps.get(self.next).map_or(0, |s| s.keys.len())];
        self.fault = false;
        self.waiting = false;
    }

    pub fn finish_pass(&mut self) {
        let pass = std::mem::take(&mut self.pass);
        if pass.steps > 0 {
            self.passes.push(pass);
        }
    }

    /// Taste, wie sie klingen soll: das Lied kann transponiert sein, Schlagzeug nie
    fn target((ch, key): (u8, u8), transpose: i32) -> i32 {
        if ch == 9 {
            key as i32
        } else {
            (key as i32 + transpose).clamp(0, 127)
        }
    }

    /// Gespielte Taste. `pos` und `speed` sind Stelle und Tempo des Lieds.
    pub fn key(&mut self, key: u8, pos: f64, speed: f64, transpose: i32) {
        let Some(step) = self.steps.get(self.next) else { return };
        // Lange vor dem nächsten Ton darf jeder spielen, was er will
        if step.time - pos > EARLY * speed {
            return;
        }
        let played = key as i32 + self.shift;
        let any = self.any_octave;
        let fits = |k: &(u8, u8)| {
            let d = played - Self::target(*k, transpose);
            d == 0 || any && k.0 != 9 && d % 12 == 0
        };
        let open = (0..step.keys.len()).find(|&i| !self.hit[i] && fits(&step.keys[i]));
        match open {
            Some(i) => self.hit[i] = true,
            None if step.keys.iter().any(fits) => return,
            None => {
                self.pass.wrong += 1;
                self.fault = true;
                return;
            }
        }
        if any {
            // Oktave egal: ein Ton erledigt auch seine Verdopplungen in anderen Oktaven
            for i in 0..step.keys.len() {
                self.hit[i] = self.hit[i] || fits(&step.keys[i]);
            }
        }
        if self.hit.iter().all(|&h| h) {
            self.pass.steps += 1;
            self.pass.faults += self.fault as u32;
            self.next += 1;
            self.begin_step();
        }
    }

    /// Nummer des nächsten Schritts und seine noch fehlenden Töne (Taste, Schlagzeug)
    pub fn missing(&self, transpose: i32) -> (usize, Vec<(u8, bool)>) {
        let keys = self.steps.get(self.next).map_or(&[][..], |s| &s.keys);
        let mut out: Vec<(u8, bool)> =
            keys.iter().zip(&self.hit).filter(|(_, &h)| !h).map(|(&k, _)| (Self::target(k, transpose) as u8, k.0 == 9)).collect();
        out.sort_unstable();
        (self.next, out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::midifile::TlEvent;
    use crate::sequencer::{Out, Sequencer};
    use std::sync::Arc;

    /// Spur 0: jede Sekunde ein Ton (60, 61, …), bei 2 s der Akkord 62+66. Spur 1: jede halbe
    /// Sekunde die Taste 40. Lied 4 s lang.
    fn seq() -> Sequencer {
        let mut ev = Vec::new();
        let mut note = |track, time: f64, k| {
            ev.push(TlEvent { time, track, kind: TlKind::Short([0x90 | track as u8, k, 100], 2) });
            ev.push(TlEvent { time: time + 0.4, track, kind: TlKind::Short([0x80 | track as u8, k, 0], 2) });
        };
        for i in 0..4u8 {
            note(0, i as f64, 60 + i);
        }
        note(0, 2.01, 66);
        for i in 0..8 {
            note(1, i as f64 * 0.5, 40);
        }
        ev.sort_by(|a, b| a.time.total_cmp(&b.time));
        let tl = Timeline { events: ev, duration: 4.0, tempo_map: vec![(0, 0.0, 500_000)], ppq: 480, smpte: false, track_count: 2, parts: Default::default(), meter: Vec::new(), sysex: Vec::new(), lyrics: Vec::new() };
        let mut s = Sequencer::new(Arc::new(tl));
        s.practice = Practice::new(&s.timeline, 0, false);
        s.playing = true;
        s
    }

    /// Spielt `secs` Sekunden und liefert die angeschlagenen Tasten
    fn run(s: &mut Sequencer, secs: f64) -> Vec<u8> {
        let (mut keys, mut out): (Vec<u8>, Vec<Out>) = Default::default();
        for _ in 0..(secs * 100.0).round() as usize {
            s.advance(0.01, &mut out);
            s.loop_jump(&mut out);
            keys.extend(out.drain(..).filter_map(|o| match o.bytes() {
                [st, k, v] if st & 0xF0 == 0x90 && *v > 0 => Some(*k),
                _ => None,
            }));
        }
        keys
    }

    #[test]
    fn song_waits_for_every_note() {
        let mut s = seq();
        // Steht gleich am ersten Ton, auch die Begleitung wartet
        assert_eq!(run(&mut s, 1.0), Vec::<u8>::new());
        assert!(s.pos == 0.0 && s.practice.as_ref().unwrap().waiting);
        s.practice_key(60);
        // Weiter bis zum zweiten Ton; die geübte Spur selbst schweigt
        assert_eq!(run(&mut s, 3.0), vec![40, 40]);
        assert!((s.pos - 1.0).abs() < 1e-9, "{}", s.pos);
        // Falsche Taste: es geht nicht weiter
        s.practice_key(72);
        assert_eq!(run(&mut s, 0.5), Vec::<u8>::new());
        s.practice_key(61);
        // Akkord: beide Tasten, in beliebiger Reihenfolge
        assert_eq!(run(&mut s, 2.0), vec![40, 40]);
        s.practice_key(66);
        assert_eq!(s.practice.as_ref().unwrap().missing(0), (2, vec![(62, false)]));
        assert_eq!(run(&mut s, 0.5), Vec::<u8>::new());
        s.practice_key(62);
        assert_eq!(run(&mut s, 2.0), vec![40, 40]);
        s.practice_key(63);
        assert_eq!(run(&mut s, 2.0), vec![40, 40]);
        assert!(s.ended);
        assert_eq!(s.practice.as_mut().unwrap().passes, vec![Pass { steps: 4, faults: 1, wrong: 1 }]);
        assert!(!s.practice.as_ref().unwrap().passes[0].good(), "jeder vierte Ton mit Fehler");
    }

    #[test]
    fn a_little_early_counts_and_nothing_stops() {
        let mut s = seq();
        s.practice_key(60);
        run(&mut s, 0.3);
        // Zu früh: zählt nicht, ist aber auch kein Fehler
        s.practice_key(61);
        s.practice_key(99);
        run(&mut s, 0.5);
        s.practice_key(61);
        run(&mut s, 0.7);
        assert!((s.pos - 1.5).abs() < 0.011, "ohne Halt weiter: {}", s.pos);
        assert_eq!(s.practice.as_ref().unwrap().pass, Pass { steps: 2, faults: 0, wrong: 0 });
    }

    #[test]
    fn loop_counts_passes_and_starts_over() {
        let mut s = seq();
        s.ab = Some((1.0, 2.0));
        s.seek(1.0, &mut Vec::new());
        s.practice_key(61);
        // Bis B und zurück zu A: Durchgang fertig, der Ton an B gehört nicht dazu
        run(&mut s, 1.2);
        assert!((s.pos - 1.0).abs() < 1e-9, "{}", s.pos);
        assert_eq!(s.practice.as_mut().unwrap().passes, vec![Pass { steps: 1, faults: 0, wrong: 0 }]);
        assert_eq!(s.practice.as_ref().unwrap().missing(0).1, vec![(61, false)]);
    }

    #[test]
    fn octaves_and_transposition() {
        let mut s = seq();
        s.transpose = 2;
        assert_eq!(s.practice.as_ref().unwrap().missing(2).1, vec![(62, false)]);
        s.practice_key(60);
        assert_eq!(s.practice.as_ref().unwrap().next, 0);
        // Das Instrument klingt zwei Halbtöne höher: jetzt ist die 60 richtig
        s.practice.as_mut().unwrap().shift = 2;
        s.practice_key(60);
        assert_eq!(s.practice.as_ref().unwrap().next, 1);
        let mut s = seq();
        s.practice = Practice::new(&s.timeline, 0, true);
        s.practice_key(84);
        assert_eq!(s.practice.as_ref().unwrap().next, 1, "zwei Oktaven höher");
        assert!(Practice::new(&s.timeline, 5, false).is_none());
    }
}
