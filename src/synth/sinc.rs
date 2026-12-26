//! Interpolationsarten für die Sample-Wiedergabe und die Tabellen der Sinc-Interpolation.
//!
//! Sinc: gefensterte Sinc-Funktion (Kaiser-Fenster) mit 8 bzw. 16 Stützstellen, vorab für
//! 2048 Zwischenpositionen berechnet. Jede Zeile ist auf die Summe 1 gebracht, damit
//! Gleichanteil und Lautstärke exakt erhalten bleiben. Die Grenzfrequenz liegt knapp unter
//! der halben Abtastrate, so bleiben Spiegelfrequenzen beim Umrechnen deutlich leiser als bei
//! kubischer Interpolation.

use std::sync::OnceLock;

/// Keine Interpolation: der vorige Abtastwert wird gehalten (knackig wie alte Tracker)
pub const NONE: u8 = 0;
pub const LINEAR: u8 = 1;
/// Kubische Hermite-Interpolation mit 4 Stützstellen (bisheriger Standard)
pub const CUBIC: u8 = 2;
pub const SINC8: u8 = 3;
pub const SINC16: u8 = 4;

/// Stützstellen vor und nach der aktuellen Position (ohne sie selbst)
pub const fn reach(mode: u8) -> (usize, usize) {
    match mode {
        NONE => (0, 0),
        LINEAR => (0, 1),
        CUBIC => (1, 2),
        SINC8 => (3, 4),
        _ => (7, 8),
    }
}

/// Zwischenpositionen je Tabelle
const PHASES: usize = 2048;

fn bessel_i0(x: f64) -> f64 {
    let (mut sum, mut term) = (1.0, 1.0);
    let q = x * x / 4.0;
    for k in 1..50 {
        term *= q / (k * k) as f64;
        sum += term;
        if term < sum * 1e-16 {
            break;
        }
    }
    sum
}

fn build(taps: usize, cutoff: f64, beta: f64) -> Vec<f32> {
    let half = (taps / 2) as f64;
    let back = (taps / 2 - 1) as f64;
    let norm = bessel_i0(beta);
    let mut t = vec![0f32; PHASES * taps];
    for p in 0..PHASES {
        let frac = p as f64 / PHASES as f64;
        let mut row = vec![0f64; taps];
        for (k, w) in row.iter_mut().enumerate() {
            // Abstand der Stützstelle k von der gewünschten Position
            let x = k as f64 - back - frac;
            let r = x / half;
            let win = if r.abs() >= 1.0 { 0.0 } else { bessel_i0(beta * (1.0 - r * r).sqrt()) / norm };
            let a = std::f64::consts::PI * x * cutoff;
            let s = if a.abs() < 1e-12 { 1.0 } else { a.sin() / a };
            *w = s * cutoff * win;
        }
        let sum: f64 = row.iter().sum();
        for k in 0..taps {
            t[p * taps + k] = (row[k] / sum) as f32;
        }
    }
    t
}

fn table(taps: usize) -> &'static [f32] {
    static T8: OnceLock<Vec<f32>> = OnceLock::new();
    static T16: OnceLock<Vec<f32>> = OnceLock::new();
    if taps == 8 {
        T8.get_or_init(|| build(8, 0.90, 6.0))
    } else {
        T16.get_or_init(|| build(16, 0.94, 8.5))
    }
}

/// Gewichte für die Stützstellen `pos − (taps/2 − 1) … pos + taps/2` bei Bruchteil `frac`
#[inline]
pub fn weights(taps: usize, frac: f32) -> &'static [f32] {
    let p = ((frac * PHASES as f32) as usize).min(PHASES - 1);
    &table(taps)[p * taps..(p + 1) * taps]
}

/// Tabellen vorab berechnen (nicht erst im Audio-Thread beim ersten Ton)
pub fn warm_up() {
    let _ = table(8);
    let _ = table(16);
}

/// Bit-Tiefe verringern (Lo-Fi): auf 2^(bits−1) Stufen runden, ohne Dither (absichtlich rau).
/// `bits` 0 oder ab 24 lässt das Signal unverändert.
#[inline]
pub fn crush(x: f32, bits: u8) -> f32 {
    if bits == 0 || bits >= 24 {
        return x;
    }
    let q = ((1u32 << (bits - 1)) - 1) as f32;
    (x * q).round() / q
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_sum_to_one_and_hit_samples_exactly() {
        for taps in [8, 16] {
            for p in [0usize, 1, 700, 1024, 2047] {
                let w = weights(taps, p as f32 / PHASES as f32);
                let s: f32 = w.iter().sum();
                assert!((s - 1.0).abs() < 1e-5, "Summe {s}");
            }
            // Bruchteil 0: die aktuelle Stützstelle zählt mit Abstand am meisten
            let w = weights(taps, 0.0);
            let back = taps / 2 - 1;
            assert!(w[back] > 0.85 && w.iter().enumerate().all(|(k, &v)| k == back || v.abs() < 0.1), "{:?}", w);
        }
    }

    /// Hoher Sinus (Periode 4,7 Abtastwerte, rund 9,4 kHz) als SFZ, 3 Halbtöne höher gespielt:
    /// misst den Abstand zwischen Ton und Fehler (Spiegelfrequenzen, Rauschen) in dB
    fn high_font(name: &str) -> std::sync::Arc<crate::synth::fontset::FontSet> {
        use crate::synth::fontset::{FontSet, SoundFontEntry};
        let dir = crate::testutil::test_dir(name);
        let spec = hound::WavSpec { channels: 1, sample_rate: 44100, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
        let mut w = hound::WavWriter::create(dir.join("hoch.wav"), spec).unwrap();
        for i in 0..44100 {
            w.write_sample((20000.0 * (i as f64 * std::f64::consts::TAU / 4.7).sin()) as i16).unwrap();
        }
        w.finalize().unwrap();
        std::fs::write(dir.join("test.sfz"), "<region> sample=hoch.wav pitch_keycenter=69 loop_mode=loop_continuous loop_start=0 loop_end=44099\n").unwrap();
        let set = FontSet::load(&[SoundFontEntry::new(dir.join("test.sfz"))], |_, _, _| {});
        assert!(set.errors.is_empty(), "{:?}", set.errors);
        std::sync::Arc::new(set)
    }

    fn snr_db(mode: u8) -> f64 {
        let mut s = crate::synth::Synth::new(48000.0, high_font(&format!("sinc-snr-{mode}")));
        s.set_blocking_load(true);
        s.set_interpolation(mode);
        s.midi(&[0xB0, 91, 0]);
        s.midi(&[0xB0, 93, 0]);
        s.midi(&[0x90, 72, 100]);
        let n = 24000;
        let (mut l, mut r) = (vec![0f32; n], vec![0f32; n]);
        s.render(&mut l, &mut r);
        // Kleinste Quadrate bei bekannter Frequenz: a·sin + b·cos + c
        let w = std::f64::consts::TAU * (44100.0 / 4.7) * 2f64.powf(3.0 / 12.0) / 48000.0;
        let xs: Vec<(f64, f64, f64)> = (4800..n).map(|i| ((w * i as f64).sin(), (w * i as f64).cos(), l[i] as f64)).collect();
        let (mut ss, mut cc, mut sc, mut sy, mut cy) = (0.0, 0.0, 0.0, 0.0, 0.0);
        for &(si, co, y) in &xs {
            ss += si * si;
            cc += co * co;
            sc += si * co;
            sy += si * y;
            cy += co * y;
        }
        let det = ss * cc - sc * sc;
        let a = (sy * cc - cy * sc) / det;
        let b = (cy * ss - sy * sc) / det;
        let (mut sig, mut err) = (0.0, 0.0);
        for &(si, co, y) in &xs {
            let fit = a * si + b * co;
            sig += fit * fit;
            err += (y - fit) * (y - fit);
        }
        10.0 * (sig / err).log10()
    }

    #[test]
    fn sinc_is_cleaner_than_cubic_on_high_notes() {
        let r: Vec<(u8, f64)> = [NONE, LINEAR, CUBIC, SINC8, SINC16].iter().map(|&m| (m, snr_db(m))).collect();
        println!("Abstand Ton zu Fehler (dB): keine {:.1}, linear {:.1}, kubisch {:.1}, Sinc 8 {:.1}, Sinc 16 {:.1}", r[0].1, r[1].1, r[2].1, r[3].1, r[4].1);
        assert!(r[3].1 > r[2].1 + 10.0, "Sinc 8 deutlich sauberer als kubisch: {r:?}");
        assert!(r[4].1 > r[3].1, "Sinc 16 noch sauberer: {r:?}");
        assert!(r[2].1 > r[1].1 && r[1].1 > r[0].1, "Reihenfolge: {r:?}");
    }

    /// Rechenzeit je Interpolationsart (256 Stimmen); `--ignored --nocapture`
    #[test]
    #[ignore]
    fn interpolation_cost() {
        let set = high_font("sinc-cost");
        for m in [LINEAR, CUBIC, SINC8, SINC16] {
            let mut s = crate::synth::Synth::new(48000.0, set.clone());
            s.set_blocking_load(true);
            s.set_max_voices(256);
            s.set_interpolation(m);
            for ch in 0..16u8 {
                for k in 0..16u8 {
                    s.midi(&[0x90 | ch, 40 + k, 100]);
                }
            }
            let (mut l, mut r) = (vec![0f32; 4800], vec![0f32; 4800]);
            let t0 = std::time::Instant::now();
            for _ in 0..10 {
                l.fill(0.0);
                r.fill(0.0);
                s.render(&mut l, &mut r);
            }
            println!("Modus {m}: {} Stimmen, 1 s Audio in {:.1} ms", s.active_voices(), t0.elapsed().as_secs_f64() * 1000.0);
        }
    }

    #[test]
    fn crush_quantizes() {
        assert_eq!(crush(0.3, 0), 0.3);
        assert_eq!(crush(0.3, 24), 0.3);
        let y = crush(0.3, 8);
        assert!((y - 38.0 / 127.0).abs() < 1e-6, "{y}");
        assert_eq!(crush(1.0, 8), 1.0);
    }
}
