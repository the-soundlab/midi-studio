//! Umrechnung zwischen beliebigen Abtastraten (gefensterte Sinc-Interpolation): Der
//! Synthesizer kann so mit einer eigenen Rate rechnen (Einstellung „Abtastrate des
//! Synthesizers“, wie die Ausgabe-Sample-Rate in VirtualMIDISynth), das Audiogerät bekommt
//! seine eigene. Die Grenzfrequenz liegt knapp unter der halben kleineren Rate, so entstehen
//! weder beim Hoch- noch beim Herunterrechnen hörbare Spiegelfrequenzen.

/// Zwischenpositionen der Filtertabelle (dazwischen wird linear gemittelt)
const PHASES: usize = 512;
/// So viele Quell-Abtastwerte werden auf einmal angefordert
const CHUNK: usize = 64;
/// Stützstellen je Seite bei voller Grenzfrequenz
const HALF_TAPS: f64 = 8.0;

pub struct Resampler {
    /// Quell-Abtastwerte je Ausgabe-Abtastwert
    step: f64,
    /// Lage im Quellpuffer
    t: f64,
    /// Stützstellen insgesamt (gerade)
    taps: usize,
    /// PHASES + 1 Zeilen zu je `taps` Gewichten
    table: Vec<f32>,
    l: Vec<f32>,
    r: Vec<f32>,
}

impl Resampler {
    pub fn new(src_rate: f32, out_rate: f32) -> Resampler {
        let step = src_rate as f64 / out_rate as f64;
        // Grenzfrequenz relativ zur halben Quellrate
        let fc = (1.0 / step).min(1.0) * 0.92;
        let half = (HALF_TAPS / fc).ceil() as usize;
        let taps = 2 * half;
        let mut table = vec![0f32; (PHASES + 1) * taps];
        for p in 0..=PHASES {
            let frac = p as f64 / PHASES as f64;
            let row = &mut table[p * taps..(p + 1) * taps];
            let mut sum = 0.0;
            let mut w = vec![0f64; taps];
            for (k, wk) in w.iter_mut().enumerate() {
                // Abstand der Stützstelle k zur gesuchten Stelle
                let x = k as f64 - (half as f64 - 1.0) - frac;
                let u = x / half as f64;
                if u.abs() >= 1.0 {
                    continue;
                }
                let a = std::f64::consts::PI * fc * x;
                let sinc = if a.abs() < 1e-9 { 1.0 } else { a.sin() / a };
                // Blackman-Fenster
                let win = 0.42 + 0.5 * (std::f64::consts::PI * u).cos() + 0.08 * (2.0 * std::f64::consts::PI * u).cos();
                *wk = sinc * win;
                sum += *wk;
            }
            for (o, wk) in row.iter_mut().zip(&w) {
                *o = (wk / sum) as f32;
            }
        }
        // Vorlauf aus Stille, damit gleich die erste Ausgabe gerechnet werden kann
        Resampler { step, t: (half - 1) as f64, taps, table, l: vec![0.0; half - 1], r: vec![0.0; half - 1] }
    }

    /// Füllt `out_l`/`out_r`; `src` überschreibt die übergebenen Puffer mit neuen Quell-Abtastwerten
    pub fn render(&mut self, mut src: impl FnMut(&mut [f32], &mut [f32]), out_l: &mut [f32], out_r: &mut [f32]) {
        let n = self.taps;
        let half = n / 2;
        for (ol, or) in out_l.iter_mut().zip(out_r.iter_mut()) {
            let i0 = self.t as usize;
            while self.l.len() < i0 + half + 1 {
                let s = self.l.len();
                self.l.resize(s + CHUNK, 0.0);
                self.r.resize(s + CHUNK, 0.0);
                src(&mut self.l[s..], &mut self.r[s..]);
            }
            let pos = (self.t - i0 as f64) * PHASES as f64;
            let p = (pos as usize).min(PHASES - 1);
            let mix = (pos - p as f64) as f32;
            let (w0, w1) = (&self.table[p * n..(p + 1) * n], &self.table[(p + 1) * n..(p + 2) * n]);
            let base = i0 + 1 - half;
            let (sl, sr) = (&self.l[base..base + n], &self.r[base..base + n]);
            let (mut a0, mut b0, mut a1, mut b1) = (0f32, 0f32, 0f32, 0f32);
            for k in 0..n {
                a0 += sl[k] * w0[k];
                b0 += sr[k] * w0[k];
                a1 += sl[k] * w1[k];
                b1 += sr[k] * w1[k];
            }
            *ol = a0 + (a1 - a0) * mix;
            *or = b0 + (b1 - b0) * mix;
            self.t += self.step;
        }
        // Verbrauchtes vorn abschneiden (selten, damit es wenig kostet)
        let keep_from = (self.t as usize).saturating_sub(half - 1);
        if keep_from >= 4096 {
            self.l.drain(..keep_from);
            self.r.drain(..keep_from);
            self.t -= keep_from as f64;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sinuston mit `hz` bei Quellrate `src`, umgerechnet auf `out`: Frequenz, Pegel und Rauschabstand
    fn convert(src: f32, out: f32, hz: f64) -> (f64, f64) {
        let mut rs = Resampler::new(src, out);
        let mut n = 0u64;
        let mut source = |l: &mut [f32], r: &mut [f32]| {
            for (a, b) in l.iter_mut().zip(r.iter_mut()) {
                let v = (std::f64::consts::TAU * hz * n as f64 / src as f64).sin() as f32 * 0.5;
                (*a, *b) = (v, -v);
                n += 1;
            }
        };
        let mut got = Vec::new();
        for block in [480usize, 7, 1000, 333, 2048, 4000, 4000, 4000] {
            let (mut l, mut r) = (vec![0f32; block], vec![0f32; block]);
            rs.render(&mut source, &mut l, &mut r);
            assert!(l.iter().zip(&r).all(|(a, b)| (a + b).abs() < 1e-6), "beide Seiten gleich behandelt");
            got.extend(l);
        }
        // Mit dem passenden Sinus der Ausgaberate vergleichen (nach dem Einschwingen, Versatz
        // des Filters herausgerechnet über die beste Phase)
        // Kleinste Quadrate für a·sin + b·cos (exakt, auch ohne ganze Zahl an Perioden)
        let x = &got[2000..];
        let w = std::f64::consts::TAU * hz / out as f64;
        let (mut ss, mut sc, mut cc, mut vs, mut vc) = (0.0, 0.0, 0.0, 0.0, 0.0);
        for (i, &v) in x.iter().enumerate() {
            let (s, c) = (w * i as f64).sin_cos();
            (ss, sc, cc) = (ss + s * s, sc + s * c, cc + c * c);
            (vs, vc) = (vs + v as f64 * s, vc + v as f64 * c);
        }
        let det = ss * cc - sc * sc;
        let (a, b) = ((vs * cc - vc * sc) / det, (vc * ss - vs * sc) / det);
        let amp = (a * a + b * b).sqrt();
        let err: f64 = x
            .iter()
            .enumerate()
            .map(|(i, &v)| {
                let (s, c) = (w * i as f64).sin_cos();
                (v as f64 - a * s - b * c).powi(2)
            })
            .sum::<f64>()
            / x.len() as f64;
        (amp / 0.5, 10.0 * ((amp * amp / 2.0) / err.max(1e-30)).log10())
    }

    #[test]
    fn keeps_pitch_level_and_is_clean() {
        for (src, out) in [(96000.0, 48000.0), (44100.0, 48000.0), (48000.0, 44100.0), (22050.0, 48000.0), (88200.0, 48000.0)] {
            for hz in [100.0, 1000.0, 8000.0] {
                let (gain, snr) = convert(src, out, hz);
                // Nahe der Grenzfrequenz (8 kHz bei 22.050 Hz) darf es ein wenig leiser werden
                let near_edge = hz > 0.5 * src.min(out) as f64 / 2.0;
                let tol = if near_edge { 0.06 } else { 0.01 };
                assert!((gain - 1.0).abs() < tol, "{src}→{out}, {hz} Hz: Pegel {gain}");
                assert!(snr > 70.0, "{src}→{out}, {hz} Hz: Rauschabstand {snr:.1} dB");
            }
        }
    }

    #[test]
    fn removes_what_the_output_cannot_carry() {
        // 30 kHz bei 96 kHz passen nicht in 48 kHz: weg statt als Spiegelfrequenz hörbar
        let mut rs = Resampler::new(96000.0, 48000.0);
        let mut n = 0u64;
        let mut source = |l: &mut [f32], r: &mut [f32]| {
            for (a, b) in l.iter_mut().zip(r.iter_mut()) {
                let v = (std::f64::consts::TAU * 30000.0 * n as f64 / 96000.0).sin() as f32;
                (*a, *b) = (v, v);
                n += 1;
            }
        };
        let (mut l, mut r) = (vec![0f32; 8000], vec![0f32; 8000]);
        rs.render(&mut source, &mut l, &mut r);
        let peak = l[200..].iter().fold(0f32, |m, v| m.max(v.abs()));
        assert!(peak < 0.003, "Spiegelfrequenz mit Spitze {peak}");
    }
}
