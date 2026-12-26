//! Black-MIDI-Modus mit niedrigerer Abtastrate: Der Synthesizer rechnet zum Beispiel mit
//! 22.050 Hz (weniger Rechenzeit, absichtlich dumpferer Klang); das Ergebnis wird linear auf
//! die Ausgaberate hochgerechnet.

use super::Synth;

/// Rechnet einen Synthesizer mit niedrigerer Abtastrate auf die Ausgaberate hoch
pub struct LowRate {
    /// Synth-Abtastwerte je Ausgabe-Abtastwert (höchstens 1)
    step: f64,
    /// Lage zwischen `a` und `b` (0..1)
    t: f64,
    a: (f32, f32),
    b: (f32, f32),
    l: Vec<f32>,
    r: Vec<f32>,
    idx: usize,
}

/// So viele Synth-Abtastwerte werden auf einmal gerechnet
const CHUNK: usize = 32;

impl LowRate {
    pub fn new(synth_rate: f32, out_rate: f32) -> LowRate {
        LowRate {
            step: (synth_rate as f64 / out_rate as f64).min(1.0),
            t: 0.0,
            a: (0.0, 0.0),
            b: (0.0, 0.0),
            l: vec![0.0; CHUNK],
            r: vec![0.0; CHUNK],
            idx: CHUNK,
        }
    }

    /// Überschreibt `l` und `r` mit dem hochgerechneten Klang von `synth`
    pub fn render(&mut self, synth: &mut Synth, l: &mut [f32], r: &mut [f32]) {
        self.render_from(|a, b| synth.render(a, b), l, r);
    }

    /// Wie `render`, mit beliebiger Quelle (die in die genullten Puffer addiert)
    fn render_from(&mut self, mut src: impl FnMut(&mut [f32], &mut [f32]), l: &mut [f32], r: &mut [f32]) {
        for (ol, or) in l.iter_mut().zip(r.iter_mut()) {
            let t = self.t as f32;
            *ol = self.a.0 + (self.b.0 - self.a.0) * t;
            *or = self.a.1 + (self.b.1 - self.a.1) * t;
            self.t += self.step;
            while self.t >= 1.0 {
                self.t -= 1.0;
                self.a = self.b;
                if self.idx >= CHUNK {
                    self.l.fill(0.0);
                    self.r.fill(0.0);
                    src(&mut self.l, &mut self.r);
                    self.idx = 0;
                }
                self.b = (self.l[self.idx], self.r[self.idx]);
                self.idx += 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_time_and_interpolates_between_frames() {
        // Quelle zählt ihre Abtastwerte: 0, 1, 2, … (rechts negativ)
        let mut up = LowRate::new(22050.0, 48000.0);
        let mut n = 0f32;
        let mut src = |l: &mut [f32], r: &mut [f32]| {
            for (a, b) in l.iter_mut().zip(r.iter_mut()) {
                *a += n;
                *b -= n;
                n += 1.0;
            }
        };
        let mut out_l = Vec::new();
        for block in [64usize, 100, 7, 480, 333] {
            let (mut l, mut r) = (vec![0f32; block], vec![0f32; block]);
            up.render_from(&mut src, &mut l, &mut r);
            assert!(l.iter().zip(&r).all(|(a, b)| (a + b).abs() < 1e-3), "beide Seiten gleich behandelt");
            out_l.extend(l);
        }
        // Nach dem Einschwingen steigt die Ausgabe gleichmäßig um 22050/48000 je Abtastwert:
        // gleiches Tempo, gleiche Tonhöhe wie bei voller Abtastrate
        let step = 22050.0 / 48000.0;
        for w in out_l[8..].windows(2) {
            assert!((w[1] - w[0] - step).abs() < 1e-3, "Schritt {} statt {step}", w[1] - w[0]);
        }
    }
}
