//! Effektgeräte: Hall (Freeverb), Chorus, Delay sowie Phaser und Tremolo pro Kanal.

struct Comb {
    buf: Vec<f32>,
    idx: usize,
    store: f32,
}

impl Comb {
    fn new(len: usize) -> Comb {
        Comb { buf: vec![0.0; len.max(1)], idx: 0, store: 0.0 }
    }
    #[inline]
    fn process(&mut self, x: f32, feedback: f32, damp1: f32) -> f32 {
        let y = self.buf[self.idx];
        self.store = y * (1.0 - damp1) + self.store * damp1;
        self.buf[self.idx] = x + self.store * feedback;
        self.idx += 1;
        if self.idx >= self.buf.len() {
            self.idx = 0;
        }
        y
    }
}

struct AllPass {
    buf: Vec<f32>,
    idx: usize,
}

impl AllPass {
    fn new(len: usize) -> AllPass {
        AllPass { buf: vec![0.0; len.max(1)], idx: 0 }
    }
    #[inline]
    fn process(&mut self, x: f32) -> f32 {
        let b = self.buf[self.idx];
        let y = -x + b;
        self.buf[self.idx] = x + b * 0.5;
        self.idx += 1;
        if self.idx >= self.buf.len() {
            self.idx = 0;
        }
        y
    }
}

/// Tiefpass zweiter Ordnung (Butterworth, nach dem Audio-EQ-Kochbuch von R. Bristow-Johnson)
#[derive(Clone, Copy)]
struct LowPass {
    b0: f32,
    b1: f32,
    a1: f32,
    a2: f32,
    z1: f32,
    z2: f32,
}

impl LowPass {
    fn new(hz: f32, sr: f32) -> LowPass {
        let w = std::f32::consts::TAU * (hz / sr).min(0.49);
        let alpha = w.sin() / std::f32::consts::SQRT_2;
        let a0 = 1.0 + alpha;
        let b1 = (1.0 - w.cos()) / a0;
        LowPass { b0: b1 / 2.0, b1, a1: -2.0 * w.cos() / a0, a2: (1.0 - alpha) / a0, z1: 0.0, z2: 0.0 }
    }
    #[inline]
    fn process(&mut self, x: f32) -> f32 {
        // Transponierte Direktform II; b2 = b0
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b0 * x - self.a2 * y;
        y
    }
}

/// Hallarten: eigener Hall (Freeverb, einstellbar) …
pub const REVERB_OWN: u8 = 0;
/// … und MIDI-Hall, an den Hall von VirtualMIDISynth (BASSMIDI) angeglichen: früherer Einsatz,
/// links und rechts verschiedener, Höhen über etwa 11 kHz gedämpft
pub const REVERB_MIDI: u8 = 1;

/// Abstimmung je Hallart: Faktor auf die Freeverb-Längen, Versatz der rechten Seite in
/// Abtastwerten (bei 44,1 kHz), Grenzfrequenz des Tiefpasses am Ausgang (0 = keiner)
fn tuning(style: u8) -> (f32, usize, f32) {
    match style {
        REVERB_MIDI => (0.7, 85, 14000.0),
        _ => (1.0, 23, 0.0),
    }
}

pub struct Reverb {
    combs_l: Vec<Comb>,
    combs_r: Vec<Comb>,
    ap_l: Vec<AllPass>,
    ap_r: Vec<AllPass>,
    lp: Option<[LowPass; 2]>,
    style: u8,
    feedback: f32,
    damp1: f32,
    wet1: f32,
    wet2: f32,
    pub level: f32,
}

impl Reverb {
    pub fn new(sr: f32) -> Reverb {
        Self::with_style(sr, REVERB_OWN)
    }

    pub fn with_style(sr: f32, style: u8) -> Reverb {
        let (scale, spread, lp_hz) = tuning(style);
        let s = sr / 44100.0 * scale;
        let combs = [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617];
        let aps = [556, 441, 341, 225];
        let sc = |n: usize| ((n as f32) * s) as usize;
        // Der Versatz rechts hängt nur von der Abtastrate ab, nicht von der Länge der Filter
        let sp = |n: usize| ((n as f32) * s + spread as f32 * sr / 44100.0) as usize;
        let mut r = Reverb {
            combs_l: combs.iter().map(|&n| Comb::new(sc(n))).collect(),
            combs_r: combs.iter().map(|&n| Comb::new(sp(n))).collect(),
            ap_l: aps.iter().map(|&n| AllPass::new(sc(n))).collect(),
            ap_r: aps.iter().map(|&n| AllPass::new(sp(n))).collect(),
            lp: (lp_hz > 0.0).then(|| [LowPass::new(lp_hz, sr); 2]),
            style,
            feedback: 0.84,
            damp1: 0.2,
            wet1: 1.0,
            wet2: 0.0,
            level: 1.0,
        };
        r.set(0.6, 0.4, 1.0, 1.0);
        r
    }

    pub fn style(&self) -> u8 {
        self.style
    }

    /// Raumgröße, Dämpfung, Stereobreite (je 0..1) und Pegel
    pub fn set(&mut self, room: f32, damp: f32, width: f32, level: f32) {
        self.feedback = room.clamp(0.0, 1.0) * 0.28 + 0.7;
        self.damp1 = damp.clamp(0.0, 1.0) * 0.4;
        let wet = 3.0;
        self.wet1 = wet * (width / 2.0 + 0.5);
        self.wet2 = wet * ((1.0 - width) / 2.0);
        self.level = level;
    }

    /// Mono-Eingang `input`, Ergebnis wird in `l`/`r` addiert.
    pub fn process(&mut self, input: &[f32], l: &mut [f32], r: &mut [f32]) {
        for i in 0..input.len() {
            let x = input[i] * 0.015;
            let (mut ol, mut or) = (0.0, 0.0);
            for c in &mut self.combs_l {
                ol += c.process(x, self.feedback, self.damp1);
            }
            for c in &mut self.combs_r {
                or += c.process(x, self.feedback, self.damp1);
            }
            for a in &mut self.ap_l {
                ol = a.process(ol);
            }
            for a in &mut self.ap_r {
                or = a.process(or);
            }
            if let Some([a, b]) = &mut self.lp {
                (ol, or) = (a.process(ol), b.process(or));
            }
            l[i] += (ol * self.wet1 + or * self.wet2) * self.level;
            r[i] += (or * self.wet1 + ol * self.wet2) * self.level;
        }
    }
}

/// Modulierte Verzögerungsleitung mit linearer Interpolation
struct DelayLine {
    buf: Vec<f32>,
    w: usize,
}

impl DelayLine {
    fn new(len: usize) -> DelayLine {
        DelayLine { buf: vec![0.0; len.max(4)], w: 0 }
    }
    #[inline]
    fn push(&mut self, x: f32) {
        self.buf[self.w] = x;
        self.w += 1;
        if self.w >= self.buf.len() {
            self.w = 0;
        }
    }
    /// Wert vor `delay` Samples (gebrochen)
    #[inline]
    fn read(&self, delay: f32) -> f32 {
        let n = self.buf.len();
        let d = delay.clamp(1.0, (n - 2) as f32);
        let pos = self.w as f32 + n as f32 - d;
        let i = pos as usize;
        let frac = pos - i as f32;
        let a = self.buf[i % n];
        let b = self.buf[(i + 1) % n];
        a + (b - a) * frac
    }
}

pub struct Chorus {
    line: DelayLine,
    phase: [f32; 3],
    sr: f32,
    pub level: f32,
    pub rate: f32,
    pub depth_ms: f32,
    /// Kleinste Verzögerung in ms
    pub base_ms: f32,
    /// Anteil der dritten, gemeinsamen Stimme auf beiden Seiten (0 = links und rechts getrennt)
    pub shared: f32,
}

impl Chorus {
    pub fn new(sr: f32) -> Chorus {
        Chorus {
            line: DelayLine::new((sr * 0.05) as usize),
            phase: [0.0, 0.33, 0.66],
            sr,
            level: 1.0,
            rate: 0.4,
            depth_ms: 3.0,
            base_ms: 12.0,
            shared: 0.5,
        }
    }

    pub fn process(&mut self, input: &[f32], l: &mut [f32], r: &mut [f32]) {
        let base = self.base_ms * 0.001 * self.sr;
        let depth = self.depth_ms * 0.001 * self.sr;
        let inc = [self.rate / self.sr, self.rate * 1.27 / self.sr, self.rate * 0.83 / self.sr];
        for i in 0..input.len() {
            self.line.push(input[i]);
            let mut v = [0.0f32; 3];
            for k in 0..3 {
                self.phase[k] = (self.phase[k] + inc[k]).fract();
                let m = (self.phase[k] * std::f32::consts::TAU).sin();
                v[k] = self.line.read(base + depth * (0.5 + 0.5 * m));
            }
            l[i] += (v[0] + self.shared * v[2]) * self.level * 0.7;
            r[i] += (v[1] + self.shared * v[2]) * self.level * 0.7;
        }
    }
}

pub struct StereoDelay {
    l: DelayLine,
    r: DelayLine,
    lp_l: f32,
    lp_r: f32,
    sr: f32,
    pub time_l: f32,
    pub time_r: f32,
    pub feedback: f32,
    pub level: f32,
}

impl StereoDelay {
    pub fn new(sr: f32) -> StereoDelay {
        StereoDelay {
            l: DelayLine::new((sr * 1.1) as usize),
            r: DelayLine::new((sr * 1.1) as usize),
            lp_l: 0.0,
            lp_r: 0.0,
            sr,
            time_l: 0.33,
            time_r: 0.44,
            feedback: 0.38,
            level: 0.8,
        }
    }

    pub fn process(&mut self, in_l: &[f32], in_r: &[f32], l: &mut [f32], r: &mut [f32]) {
        let dl = self.time_l * self.sr;
        let dr = self.time_r * self.sr;
        for i in 0..in_l.len() {
            let yl = self.l.read(dl);
            let yr = self.r.read(dr);
            // Gedämpftes, über Kreuz geführtes Feedback
            self.lp_l += (yr - self.lp_l) * 0.35;
            self.lp_r += (yl - self.lp_r) * 0.35;
            self.l.push(in_l[i] + self.lp_l * self.feedback);
            self.r.push(in_r[i] + self.lp_r * self.feedback);
            l[i] += yl * self.level;
            r[i] += yr * self.level;
        }
    }
}

/// Phaser als Einschleifeffekt eines Kanals
#[derive(Clone)]
pub struct Phaser {
    zl: [f32; 6],
    zr: [f32; 6],
    fb_l: f32,
    fb_r: f32,
    phase: f32,
}

impl Default for Phaser {
    fn default() -> Self {
        Phaser { zl: [0.0; 6], zr: [0.0; 6], fb_l: 0.0, fb_r: 0.0, phase: 0.0 }
    }
}

impl Phaser {
    /// `mix` 0..1 aus CC95
    pub fn process(&mut self, l: &mut [f32], r: &mut [f32], mix: f32, sr: f32) {
        let n = l.len();
        // LFO je Block (0,35 Hz), Sweep 250–2500 Hz
        self.phase = (self.phase + 0.35 * n as f32 / sr).fract();
        let m = 0.5 + 0.5 * (self.phase * std::f32::consts::TAU).sin();
        let fc = 250.0 * 10f32.powf(m);
        let t = (std::f32::consts::PI * fc / sr).tan();
        let a = (t - 1.0) / (t + 1.0);
        let wet = mix * 0.5;
        for i in 0..n {
            let mut x = l[i] + self.fb_l * 0.45;
            for z in &mut self.zl {
                let y = a * x + *z;
                *z = x - a * y;
                x = y;
            }
            self.fb_l = x;
            l[i] = l[i] * (1.0 - wet) + x * wet;

            let mut x = r[i] + self.fb_r * 0.45;
            for z in &mut self.zr {
                let y = a * x + *z;
                *z = x - a * y;
                x = y;
            }
            self.fb_r = x;
            r[i] = r[i] * (1.0 - wet) + x * wet;
        }
    }
}
