//! Drehknöpfe, Fader und Tasten eines MIDI-Keyboards steuern Regler von MIDI Studio (wie in
//! SuperSynth). Hier: die Zuordnungen und was der MIDI-Eingang mit einem Regler tun soll.
//! Welche Funktionen es gibt, steht in `ui/knobs.rs`.

use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Knob {
    /// Kanal 0..15, so wie das Keyboard ihn sendet
    pub channel: u8,
    pub cc: u8,
    /// Gesteuerte Funktion
    pub key: String,
    /// Bereich in Prozent des Reglerwegs; `lo` größer als `hi` kehrt die Richtung um
    pub lo: u32,
    pub hi: u32,
}

impl Default for Knob {
    fn default() -> Self {
        Knob { channel: 0, cc: 1, key: String::new(), lo: 0, hi: 100 }
    }
}

impl Knob {
    /// Stellung 0..127 auf den Bereich `min..=max` der Funktion umrechnen
    pub fn scale(&self, v: u8, min: i32, max: i32) -> i32 {
        let (lo, hi) = (self.lo.min(100) as f32 / 100.0, self.hi.min(100) as f32 / 100.0);
        let at = lo + (hi - lo) * v.min(127) as f32 / 127.0;
        min + ((max - min) as f32 * at).round() as i32
    }

    /// Befehle löst eine Taste beim Drücken aus, nicht beim Loslassen
    pub fn pressed(&self, before: u8, now: u8) -> bool {
        let on = |v: u8| self.scale(v, 0, 127) >= 64;
        on(now) && !on(before)
    }
}

/// Regler ab 120 sind Kanalbefehle (etwa „Alle Noten aus“)
pub const MAX_CC: u8 = 119;

/// Was mit einer Reglernachricht geschieht
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Take {
    /// Für das Lernen verbraucht
    Learned,
    /// Zugeordnet: an die Oberfläche, nicht ans Instrument
    Mapped,
    /// Wie bisher ans Instrument
    Pass,
}

/// Zustand für den Thread des MIDI-Eingangs
pub struct Router {
    mapped: Mutex<Vec<(u8, u8)>>,
    armed: AtomicBool,
    learned: Mutex<Option<(u8, u8)>>,
}

pub static ROUTER: Router = Router::new();

impl Router {
    const fn new() -> Router {
        Router { mapped: Mutex::new(Vec::new()), armed: AtomicBool::new(false), learned: Mutex::new(None) }
    }

    pub fn set(&self, knobs: &[Knob]) {
        *self.mapped.lock().unwrap_or_else(|e| e.into_inner()) = knobs.iter().map(|k| (k.channel, k.cc)).collect();
    }

    pub fn take(&self, ch: u8, cc: u8) -> Take {
        if cc > MAX_CC {
            return Take::Pass;
        }
        if self.armed.swap(false, Ordering::Relaxed) {
            *self.learned.lock().unwrap_or_else(|e| e.into_inner()) = Some((ch, cc));
            return Take::Learned;
        }
        if self.mapped.lock().unwrap_or_else(|e| e.into_inner()).contains(&(ch, cc)) {
            Take::Mapped
        } else {
            Take::Pass
        }
    }

    /// Der nächste bewegte Regler wird gelernt (oder doch nicht)
    pub fn arm(&self, on: bool) {
        *self.learned.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.armed.store(on, Ordering::Relaxed);
    }

    /// Gelernter Regler: (Kanal, Nummer)
    pub fn learned(&self) -> Option<(u8, u8)> {
        self.learned.lock().unwrap_or_else(|e| e.into_inner()).take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positions_cover_the_chosen_range() {
        let k = Knob::default();
        assert_eq!((k.scale(0, 0, 100), k.scale(127, 0, 100)), (0, 100));
        assert_eq!((k.scale(0, -12, 12), k.scale(127, -12, 12)), (-12, 12));
        // Bei Bereich 0..127 bleibt jede Stellung, wie sie ist
        assert!((0..=127).all(|v| k.scale(v, 0, 127) == v as i32));
        let half = Knob { lo: 50, hi: 0, ..k };
        assert_eq!((half.scale(0, 0, 200), half.scale(127, 0, 200)), (100, 0), "umgekehrt und nur die halbe Strecke");
    }

    #[test]
    fn buttons_fire_once_when_pressed() {
        let k = Knob::default();
        assert!(k.pressed(0, 127));
        assert!(!k.pressed(127, 127) && !k.pressed(127, 0) && !k.pressed(0, 10));
        let reversed = Knob { lo: 100, hi: 0, ..k };
        assert!(reversed.pressed(127, 0) && !reversed.pressed(0, 127));
    }

    #[test]
    fn input_learns_first_then_routes() {
        let r = Router::new();
        assert_eq!(r.take(0, 1), Take::Pass);
        r.set(&[Knob { channel: 2, cc: 21, ..Default::default() }]);
        assert_eq!((r.take(2, 21), r.take(0, 21), r.take(2, 22)), (Take::Mapped, Take::Pass, Take::Pass));
        // Lernen geht vor und gilt für genau eine Nachricht; „Alle Noten aus“ zählt nicht
        r.arm(true);
        assert_eq!(r.take(2, 123), Take::Pass);
        assert_eq!(r.take(2, 21), Take::Learned);
        assert_eq!(r.take(2, 21), Take::Mapped);
        assert_eq!((r.learned(), r.learned()), (Some((2, 21)), None));
        r.arm(true);
        r.arm(false);
        assert_eq!(r.take(0, 7), Take::Pass);
    }
}
