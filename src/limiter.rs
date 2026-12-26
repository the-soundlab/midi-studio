//! Limiter mit Vorausschau für die Ausgabe des eingebauten Synthesizers.
//!
//! Statt die Wellenform oben abzurunden (das verzerrt hörbar), senkt er kurz vor einer zu
//! lauten Stelle die Lautstärke ab und gibt sie danach langsam wieder frei. Die Spitzen bleiben
//! dadurch sicher unter der Obergrenze, ohne Überschwinger.
//!
//! Aufbau je Frame:
//! 1. benötigte Verstärkung `ceiling / spitze` (höchstens 1),
//! 2. Minimum davon über das Vorausschau-Fenster (L Frames),
//! 3. langsame Freigabe (Release), Absenken sofort,
//! 4. gleitender Mittelwert über L Frames: sanfter Übergang statt Sprung.
//!
//! Das Signal läuft um L − 1 Frames verzögert. So hat die Verstärkung ihren vollen Wert genau
//! dann erreicht, wenn die Spitze ankommt (alle gemittelten Werte liegen dann bereits darunter).

/// Obergrenze: −1 dBFS
pub const CEILING: f32 = 0.891_250_9;
/// Vorausschau in Sekunden
const LOOKAHEAD: f32 = 0.0015;
/// Freigabezeit in Sekunden (Zeitkonstante)
const RELEASE: f32 = 0.1;

pub struct Limiter {
    ceiling: f32,
    len: usize,
    /// Verzögerung des Signals (Ringpuffer, L Frames)
    delay: Vec<[f32; 2]>,
    /// Gleitendes Minimum: monotone Warteschlange (Frame-Nummer, Verstärkung) als Ringpuffer
    mq: Vec<(u64, f32)>,
    mq_head: usize,
    mq_len: usize,
    /// Zustand nach der Freigabe-Glättung
    held: f32,
    rel: f32,
    /// Gleitender Mittelwert
    avg: Vec<f32>,
    sum: f64,
    n: u64,
    /// Kleinste angewandte Verstärkung seit dem letzten Abholen (für Anzeige und Tests)
    min_gain: f32,
}

impl Limiter {
    pub fn new(sr: f32) -> Limiter {
        Self::with(sr, CEILING, LOOKAHEAD, RELEASE)
    }

    fn with(sr: f32, ceiling: f32, lookahead: f32, release: f32) -> Limiter {
        let len = ((sr * lookahead).round() as usize).max(2);
        Limiter {
            ceiling,
            len,
            delay: vec![[0.0; 2]; len],
            mq: vec![(0, 1.0); len + 1],
            mq_head: 0,
            mq_len: 0,
            held: 1.0,
            rel: 1.0 - (-1.0 / (sr * release).max(1.0)).exp(),
            avg: vec![1.0; len],
            sum: len as f64,
            n: 0,
            min_gain: 1.0,
        }
    }

    /// Verzögerung in Frames
    pub fn latency(&self) -> usize {
        self.len - 1
    }

    /// Kleinste Verstärkung seit dem letzten Aufruf (1,0 = Limiter hat nicht eingegriffen)
    #[allow(dead_code)]
    pub fn take_min_gain(&mut self) -> f32 {
        std::mem::replace(&mut self.min_gain, 1.0)
    }

    /// Ein Stereo-Frame hinein, das um `latency()` verzögerte, begrenzte Frame heraus
    #[inline]
    pub fn process(&mut self, l: f32, r: f32) -> (f32, f32) {
        let len = self.len;
        let n = self.n;
        let slot = (n % len as u64) as usize;

        // 1. benötigte Verstärkung
        let peak = l.abs().max(r.abs());
        let need = if peak > self.ceiling { self.ceiling / peak } else { 1.0 };

        // 2. gleitendes Minimum über die letzten L Frames
        let cap = self.mq.len();
        while self.mq_len > 0 {
            let back = (self.mq_head + self.mq_len - 1) % cap;
            if self.mq[back].1 >= need {
                self.mq_len -= 1;
            } else {
                break;
            }
        }
        let tail = (self.mq_head + self.mq_len) % cap;
        self.mq[tail] = (n, need);
        self.mq_len += 1;
        while self.mq[self.mq_head].0 + (len as u64) <= n {
            self.mq_head = (self.mq_head + 1) % cap;
            self.mq_len -= 1;
        }
        let hold = self.mq[self.mq_head].1;

        // 3. sofort absenken, langsam freigeben
        if hold < self.held {
            self.held = hold;
        } else {
            self.held += (hold - self.held) * self.rel;
            if self.held > 0.999_999 {
                self.held = 1.0;
            }
        }

        // 4. gleitender Mittelwert; einmal je Umlauf exakt neu summieren (keine Rundungsdrift)
        self.sum += (self.held - self.avg[slot]) as f64;
        self.avg[slot] = self.held;
        if slot == len - 1 {
            self.sum = self.avg.iter().map(|&v| v as f64).sum();
        }
        let gain = (self.sum / len as f64) as f32;
        self.min_gain = self.min_gain.min(gain);

        // Signal verzögern: x[n] ablegen, x[n − (L − 1)] ausgeben
        self.delay[slot] = [l, r];
        let [dl, dr] = self.delay[((n + 1) % len as u64) as usize];
        self.n = n + 1;
        // Rundungsreserve: niemals über die Obergrenze
        ((dl * gain).clamp(-self.ceiling, self.ceiling), (dr * gain).clamp(-self.ceiling, self.ceiling))
    }

    /// Verschachtelte Stereo-Daten (L, R, L, R, …) an Ort und Stelle begrenzen
    pub fn process_interleaved(&mut self, buf: &mut [f32]) {
        for f in buf.as_chunks_mut::<2>().0 {
            let (a, b) = self.process(f[0], f[1]);
            f[0] = a;
            f[1] = b;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(lim: &mut Limiter, input: &[(f32, f32)]) -> Vec<(f32, f32)> {
        input.iter().map(|&(l, r)| lim.process(l, r)).collect()
    }

    #[test]
    fn quiet_signal_passes_unchanged_after_the_delay() {
        let mut lim = Limiter::new(48000.0);
        let d = lim.latency();
        assert_eq!(d, 71);
        let input: Vec<(f32, f32)> = (0..5000).map(|i| ((i as f32 * 0.01).sin() * 0.8, (i as f32 * 0.013).cos() * 0.5)).collect();
        let out = run(&mut lim, &input);
        for i in d..input.len() {
            assert_eq!(out[i], input[i - d], "Frame {i}");
        }
        assert!(out[..d].iter().all(|&(l, r)| l == 0.0 && r == 0.0));
        assert_eq!(lim.take_min_gain(), 1.0);
    }

    #[test]
    fn loud_peaks_never_exceed_the_ceiling() {
        let mut lim = Limiter::new(44100.0);
        // Sinus mit Ausschlägen bis zum Vierfachen, dazu einzelne Knackser bis 6
        let mut seed = 1u32;
        let input: Vec<(f32, f32)> = (0..200_000)
            .map(|i| {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                let env = 0.3 + 3.7 * ((i as f32 / 20000.0).sin().abs());
                let s = (i as f32 * 0.05).sin() * env;
                let click = if seed.is_multiple_of(5000) { 6.0 } else { 0.0 };
                (s + click, -s * 0.7)
            })
            .collect();
        let out = run(&mut lim, &input);
        let max = out.iter().map(|&(l, r)| l.abs().max(r.abs())).fold(0.0, f32::max);
        assert!(max <= CEILING, "Spitze {max}");
        assert!(max > CEILING * 0.98, "soll bis an die Grenze gehen, nicht übervorsichtig sein: {max}");
        assert!(lim.take_min_gain() < 0.25);
    }

    #[test]
    fn gain_changes_smoothly_and_recovers() {
        let sr = 48000.0;
        let mut lim = Limiter::new(sr);
        let d = lim.latency();
        // Gleichspannung 0,5, mittendrin ein einzelner Ausreißer auf 4,0
        let mut input = vec![(0.5f32, 0.5f32); 48000];
        input[10_000] = (4.0, 4.0);
        let out = run(&mut lim, &input);
        let gains: Vec<f32> = (d..input.len()).map(|i| out[i].0 / input[i - d].0).collect();
        // Der Ausreißer landet genau auf der Obergrenze
        assert!((out[10_000 + d].0 - CEILING).abs() < 1e-4, "{}", out[10_000 + d].0);
        // Kein Sprung: höchstens (1 − kleinste Verstärkung) / L je Frame
        let step = gains.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
        assert!(step <= (1.0 - CEILING / 4.0) / (d + 1) as f32 + 1e-5, "Sprung {step}");
        // Absenkung beginnt erst innerhalb der Vorausschau vor dem Ausreißer
        assert_eq!(gains[10_000 - d - 1], 1.0);
        // Nach 0,1 s ist die Lautstärke weitgehend, nach 0,75 s ganz zurück
        assert!(gains[10_000 + 4_800 + d] > 0.65,"Freigabe zu langsam: {}", gains[10_000 + 4_800 + d]);
        assert!(gains[10_000 + 36_000..].iter().all(|&g| g > 0.999), "Freigabe zu langsam");
    }

    #[test]
    fn interleaved_matches_frame_by_frame() {
        let input: Vec<f32> = (0..2000).map(|i| (i as f32 * 0.1).sin() * 2.5).collect();
        let mut a = Limiter::new(44100.0);
        let mut b = Limiter::new(44100.0);
        let mut buf = input.clone();
        a.process_interleaved(&mut buf);
        for (i, f) in input.as_chunks::<2>().0.iter().enumerate() {
            let (l, r) = b.process(f[0], f[1]);
            assert_eq!((buf[i * 2], buf[i * 2 + 1]), (l, r));
        }
    }
}
