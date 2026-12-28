//! Eine klingende Stimme: Sample-Wiedergabe mit wählbarer Interpolation (keine, linear,
//! kubisch, Sinc mit 8 oder 16 Stützstellen), Lautstärke- und Modulationshüllkurve, zwei LFOs,
//! Resonanzfilter und Panorama.

use super::model::*;
use super::sinc;
use std::sync::Arc;

/// Steuerrate: Hüllkurven der Modulation, LFOs und Filter werden je Block aktualisiert.
pub const BLOCK: usize = 64;

/// Was eine Stimme vom Kanal zum Rechnen braucht
pub struct ChanCtl<'a> {
    pub cc: &'a [u8; 128],
    pub pitch_bend: u16,
    pub chan_pressure: u8,
    pub poly_pressure: u8,
    pub pb_range: f32,
    /// Hat das Lied den Pitchbend-Bereich per RPN 0 gesetzt? (sonst gilt SFZ bend_up/bend_down)
    pub pb_set: bool,
    /// Feinstimmung + Grobstimmung des Kanals in Cent
    pub tuning: f32,
    /// Verstärkung aus dem Kanalmixer des Players (1 = unverändert)
    pub mix: f32,
}

fn norm7(v: u8) -> f32 {
    v as f32 / 128.0
}

pub fn tc_to_secs(tc: f32) -> f32 {
    // −12000 und weniger (Standard für Verzögerung, Anstieg, Halten, Abfall) heißt „sofort“,
    // wie bei BASSMIDI/VirtualMIDISynth: nachgemessen setzt die Note dort ohne 1 ms
    // Verzögerung und ohne 1 ms Anstieg ein
    if tc <= -12000.0 {
        0.0
    } else {
        2f32.powf(tc.min(8000.0) / 1200.0)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Stage {
    Delay,
    Attack,
    Hold,
    Decay,
    Sustain,
    Release,
    Done,
}

#[derive(Clone, Copy, Default)]
struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: [f32; 2],
    z2: [f32; 2],
}

impl Biquad {
    /// `q_cb`: Resonanz in Centibel
    fn set(&mut self, kind: FilterKind, fc: f32, q_cb: f32, sr: f32) {
        let q_lin = 10f32.powf((q_cb / 10.0 - 3.01) / 20.0);
        let w0 = std::f32::consts::TAU * fc / sr;
        let (s, c) = w0.sin_cos();
        let alpha = s / (2.0 * q_lin);
        let a0 = 1.0 + alpha;
        // Der Durchlassbereich sinkt um die halbe Resonanz (SF2 8.1.3, ebenso BASSMIDI)
        let gain = 10f32.powf(-q_cb / 400.0);
        let (b0, b1, b2) = match kind {
            FilterKind::LowPass => ((1.0 - c) / 2.0, 1.0 - c, (1.0 - c) / 2.0),
            FilterKind::HighPass => ((1.0 + c) / 2.0, -(1.0 + c), (1.0 + c) / 2.0),
        };
        self.b0 = b0 / a0 * gain;
        self.b1 = b1 / a0 * gain;
        self.b2 = b2 / a0 * gain;
        self.a1 = -2.0 * c / a0;
        self.a2 = (1.0 - alpha) / a0;
    }

    #[inline]
    fn run(&mut self, k: usize, x: f32) -> f32 {
        // Transponierte Direktform II
        let y = self.b0 * x + self.z1[k];
        self.z1[k] = self.b1 * x - self.a1 * y + self.z2[k];
        self.z2[k] = self.b2 * x - self.a2 * y;
        y
    }
}

trait SampleFmt: Copy {
    fn f(self) -> f32;
}
impl SampleFmt for i16 {
    #[inline]
    fn f(self) -> f32 {
        self as f32 * (1.0 / 32768.0)
    }
}
impl SampleFmt for f32 {
    #[inline]
    fn f(self) -> f32 {
        self
    }
}

#[inline]
fn hermite(frac: f32, xm1: f32, x0: f32, x1: f32, x2: f32) -> f32 {
    let c = (x1 - xm1) * 0.5;
    let v = x0 - x1;
    let w = c + v;
    let a = w + v + (x2 - x0) * 0.5;
    let b = w + a;
    (((a * frac) - b) * frac + c) * frac + x0
}

#[inline]
fn lerp(frac: f32, x0: f32, x1: f32) -> f32 {
    x0 + (x1 - x0) * frac
}

/// Merkt sich das Ergebnis einer teuren Umrechnung (Potenzfunktion), solange sich der
/// Eingangswert nicht ändert – bei den meisten Stimmen bleibt er Block für Block gleich
#[derive(Clone, Copy)]
struct Memo {
    x: f32,
    y: f64,
}

impl Memo {
    const NEW: Memo = Memo { x: f32::NAN, y: 0.0 };

    #[inline]
    fn get(&mut self, x: f32, f: impl FnOnce(f32) -> f64) -> f64 {
        if x != self.x {
            self.x = x;
            self.y = f(x);
        }
        self.y
    }
}

pub struct Voice {
    pub active: bool,
    pub channel: u8,
    /// Auslösende Taste (für Note-Off)
    pub key: u8,
    pub vel: u8,
    /// Startreihenfolge (für das Stehlen von Stimmen)
    pub serial: u64,
    /// Kennung des Note-On, aus dem die Stimme stammt
    pub note_id: u64,
    pub released: bool,
    pub sustained: bool,
    pub sostenuto: bool,
    pub off_by: u32,
    pub release_trigger: bool,

    note_key: f32,
    base: [f32; g::COUNT],
    mods: Arc<Vec<Modulator>>,
    pub gens: [f32; g::COUNT],
    wave: Arc<Pcm>,
    /// Nachgeladenes Sample: woher der Rest kommt (und wem „zuletzt erklungen“ gemeldet wird)
    src: Option<Arc<Wave>>,
    /// Es folgen noch Daten: `wave` ist erst der Anfang oder ein noch wachsender Puffer
    streaming: bool,
    start: f64,
    end: f64,
    loop_start: f64,
    loop_end: f64,
    loop_mode: u8,
    root_key: f32,
    pitch_correction: f32,
    rate_ratio: f64,
    pos: f64,
    keytrack: bool,
    /// SFZ-Pitchbend-Bereich der Region (bend_up, bend_down in Cent)
    bend: Option<(f32, f32)>,
    filter_kind: FilterKind,
    region_gain: f32,

    // Lautstärkehüllkurve (pro Sample)
    vstage: Stage,
    vlevel: f32,
    vcount: u32,
    attack_inc: f32,
    hold_samples: u32,
    decay_mul: f32,
    sustain_amp: f32,
    release_mul: f32,

    // Modulationshüllkurve (pro Block)
    mstage: Stage,
    mlevel: f32,
    mtime: f32,
    m_delay: f32,
    m_attack: f32,
    m_hold: f32,
    m_decay: f32,
    m_sustain: f32,
    m_release: f32,

    // LFOs
    mod_lfo_phase: f32,
    mod_lfo_delay: f32,
    vib_lfo_phase: f32,
    vib_lfo_delay: f32,

    filter: Biquad,
    filter_on: bool,
    last_fc: f32,
    last_q: f32,

    gain_prev: f32,
    pan_l: f32,
    pan_r: f32,
    pub reverb: f32,
    pub chorus: f32,

    /// Portamento: verbleibende Tonhöhenabweichung in Cent und Abbau pro Sekunde
    porta_cents: f32,
    porta_rate: f32,
    /// Dämpfung für Loslass-Samples
    rt_gain: f32,
    fast: bool,
    /// Black-MIDI-Modus: lineare Interpolation, kein Filter, Ende schon unter −60 dB
    lean: bool,
    /// Interpolationsart (`sinc::NONE` … `sinc::SINC16`), außerhalb des Black-MIDI-Modus
    interp: u8,
    /// Zwischengespeicherte Umrechnungen: LFO-Frequenzen, Schrittweite, Verstärkung, Filterfrequenz
    memo_mod_lfo: Memo,
    memo_vib_lfo: Memo,
    memo_step: Memo,
    memo_gain: Memo,
    memo_fc: Memo,
}

/// Black-MIDI-Modus: darunter gilt eine ausklingende Stimme als verstummt (−60 dB)
const LEAN_FLOOR: f32 = 0.001;

impl Drop for Voice {
    fn drop(&mut self) {
        // Nachgeladenes Sample: erst ab jetzt läuft die Frist bis zum Freigeben
        if let Some(src) = &self.src {
            src.touch();
        }
    }
}

impl Voice {
    #[allow(clippy::too_many_arguments)]
    pub fn start(
        region: &Region,
        play: Play,
        src: Option<Arc<Wave>>,
        channel: u8,
        key: u8,
        vel: u8,
        serial: u64,
        note_id: u64,
        ctl: &ChanCtl,
        sr: f32,
        porta_from: Option<(f32, f32)>,
        rt_gain: f32,
    ) -> Option<Voice> {
        let Play { pcm, total, more } = play;
        let frames = total as f64;
        if frames < 2.0 {
            return None;
        }
        let rate = if region.sample_rate > 0 { region.sample_rate } else { pcm.rate.max(1) };
        let end = (region.end as f64).min(frames);
        let start = (region.start as f64).min(end);
        if end - start < 2.0 {
            return None;
        }
        let mut loop_start = (region.loop_start as f64).clamp(start, end);
        let mut loop_end = (region.loop_end as f64).clamp(start, end);
        let mut loop_mode = region.loop_mode;
        if loop_end - loop_start < 2.0 {
            loop_mode = if loop_mode == 4 { 4 } else { 0 };
            loop_start = start;
            loop_end = end;
        }
        let note_key = if region.gens[g::KEYNUM] >= 0.0 { region.gens[g::KEYNUM] } else { key as f32 };
        let vel = if region.gens[g::VELOCITY] > 0.0 { region.gens[g::VELOCITY].min(127.0) as u8 } else { vel };

        let mut v = Voice {
            active: true,
            channel,
            key,
            vel,
            serial,
            note_id,
            released: false,
            sustained: false,
            sostenuto: false,
            off_by: region.off_by,
            // Loslass- und Regler-Samples (Pedalgeräusche) klingen unabhängig von Note-Off aus
            release_trigger: region.trigger == Trigger::Release || region.on_cc.is_some(),
            note_key,
            base: region.gens,
            mods: region.mods.clone(),
            gens: region.gens,
            wave: pcm,
            streaming: more && src.is_some(),
            src,
            start,
            end,
            loop_start,
            loop_end,
            loop_mode,
            root_key: region.root_key as f32,
            pitch_correction: region.pitch_correction,
            rate_ratio: rate as f64 / sr as f64,
            pos: start,
            keytrack: region.keytrack,
            bend: region.bend,
            filter_kind: region.filter,
            region_gain: region.gain,
            vstage: Stage::Delay,
            vlevel: 0.0,
            vcount: 0,
            attack_inc: 1.0,
            hold_samples: 0,
            decay_mul: 1.0,
            sustain_amp: 1.0,
            release_mul: 0.99,
            mstage: Stage::Delay,
            mlevel: 0.0,
            mtime: 0.0,
            m_delay: 0.0,
            m_attack: 0.0,
            m_hold: 0.0,
            m_decay: 0.0,
            m_sustain: 1.0,
            m_release: 0.0,
            mod_lfo_phase: 0.0,
            mod_lfo_delay: 0.0,
            vib_lfo_phase: 0.0,
            vib_lfo_delay: 0.0,
            filter: Biquad::default(),
            filter_on: false,
            last_fc: -1.0,
            last_q: -1.0,
            gain_prev: -1.0,
            pan_l: 0.707,
            pan_r: 0.707,
            reverb: 0.0,
            chorus: 0.0,
            porta_cents: 0.0,
            porta_rate: 0.0,
            rt_gain,
            fast: false,
            lean: false,
            interp: sinc::CUBIC,
            memo_mod_lfo: Memo::NEW,
            memo_vib_lfo: Memo::NEW,
            memo_step: Memo::NEW,
            memo_gain: Memo::NEW,
            memo_fc: Memo::NEW,
        };
        v.update_mods(ctl);
        v.init_envelopes(sr);
        if let Some((cents, secs)) = porta_from {
            if cents.abs() > 0.5 && secs > 0.0005 {
                v.porta_cents = cents;
                v.porta_rate = cents.abs() / secs;
            }
        }
        Some(v)
    }

    /// Wert einer Modulatorquelle
    fn src_value(&self, s: &Src, ctl: &ChanCtl) -> f32 {
        let raw = match s.kind {
            SrcKind::None => return 1.0,
            SrcKind::Velocity => norm7(self.vel),
            SrcKind::Key => norm7(self.key),
            SrcKind::PolyPressure => norm7(ctl.poly_pressure),
            SrcKind::ChanPressure => norm7(ctl.chan_pressure),
            SrcKind::PitchWheel => ctl.pitch_bend as f32 / 16384.0,
            SrcKind::PitchWheelSens => match self.bend {
                // SFZ bend_up/bend_down, solange das Lied den Bereich nicht selbst setzt
                Some((up, down)) if !ctl.pb_set => (if ctl.pitch_bend >= 8192 { up } else { -down }) / 100.0 / 127.0,
                _ => ctl.pb_range / 127.0,
            },
            SrcKind::Cc(n) => norm7(ctl.cc[n as usize]),
            SrcKind::Unsupported => return 0.0,
        };
        if s.kind == SrcKind::PitchWheelSens {
            return raw; // Wert ist bereits skaliert
        }
        s.map(raw)
    }

    /// Berechnet alle modulierten Generatoren neu (bei Note-On und Reglerbewegungen).
    pub fn update_mods(&mut self, ctl: &ChanCtl) {
        self.gens = self.base;
        let mods = self.mods.clone();
        for m in mods.iter() {
            let a = self.src_value(&m.src, ctl);
            let b = self.src_value(&m.amt_src, ctl);
            let mut v = a * b * m.amount;
            if m.transform == 2 {
                v = v.abs();
            }
            self.gens[m.dest as usize] += v;
        }
        // Abgeleitete Werte
        let pan = self.gens[g::PAN].clamp(-500.0, 500.0);
        let x = (pan / 500.0 + 1.0) * 0.5 * std::f32::consts::FRAC_PI_2;
        self.pan_l = x.cos();
        self.pan_r = x.sin();
        self.reverb = (self.gens[g::REVERB_SEND] / 1000.0).clamp(0.0, 1.0);
        self.chorus = (self.gens[g::CHORUS_SEND] / 1000.0).clamp(0.0, 1.0);
        let _ = ctl.tuning;
    }

    fn init_envelopes(&mut self, sr: f32) {
        let gk = &self.gens;
        let key = self.note_key;
        // Lautstärke
        let delay = tc_to_secs(gk[g::DELAY_VOL_ENV]);
        let attack = tc_to_secs(gk[g::ATTACK_VOL_ENV]);
        let hold = tc_to_secs(gk[g::HOLD_VOL_ENV] + gk[g::KEY_TO_VOL_ENV_HOLD] * (60.0 - key));
        let decay = tc_to_secs(gk[g::DECAY_VOL_ENV] + gk[g::KEY_TO_VOL_ENV_DECAY] * (60.0 - key));
        let sus_cb = gk[g::SUSTAIN_VOL_ENV].clamp(0.0, 1440.0);
        self.vcount = (delay * sr) as u32;
        self.attack_inc = 1.0 / (attack * sr).max(1.0);
        self.hold_samples = (hold * sr) as u32;
        self.decay_mul = 10f32.powf(-5.0 / (decay * sr).max(1.0));
        self.sustain_amp = if sus_cb >= 1440.0 { 0.0 } else { 10f32.powf(-sus_cb / 200.0) };
        self.vstage = if self.vcount > 0 { Stage::Delay } else { Stage::Attack };
        self.vlevel = 0.0;

        // Modulation
        self.m_delay = tc_to_secs(gk[g::DELAY_MOD_ENV]);
        self.m_attack = tc_to_secs(gk[g::ATTACK_MOD_ENV]);
        self.m_hold = tc_to_secs(gk[g::HOLD_MOD_ENV] + gk[g::KEY_TO_MOD_ENV_HOLD] * (60.0 - key));
        self.m_decay = tc_to_secs(gk[g::DECAY_MOD_ENV] + gk[g::KEY_TO_MOD_ENV_DECAY] * (60.0 - key));
        self.m_sustain = (1.0 - gk[g::SUSTAIN_MOD_ENV] / 1000.0).clamp(0.0, 1.0);
        self.mstage = Stage::Delay;
        self.mtime = 0.0;
        self.mlevel = 0.0;

        self.mod_lfo_delay = tc_to_secs(gk[g::DELAY_MOD_LFO]);
        self.vib_lfo_delay = tc_to_secs(gk[g::DELAY_VIB_LFO]);
    }

    /// Taste losgelassen (oder Pedal gelöst)
    pub fn release(&mut self, sr: f32) {
        if self.released {
            return;
        }
        self.released = true;
        self.sustained = false;
        let rel = tc_to_secs(self.gens[g::RELEASE_VOL_ENV]).max(0.004);
        self.release_mul = 10f32.powf(-5.0 / (rel * sr));
        if self.vstage == Stage::Delay {
            self.vstage = Stage::Done;
        } else if self.vstage != Stage::Done {
            self.vstage = Stage::Release;
        }
        self.m_release = tc_to_secs(self.gens[g::RELEASE_MOD_ENV]);
        if self.mstage != Stage::Done {
            self.mstage = Stage::Release;
            self.mtime = 0.0;
        }
        // Schleife bis zum Loslassen: ab jetzt zum Sampleende weiterspielen
    }

    /// Sehr schnell ausblenden (Exklusivklasse, Stimme stehlen, All Sound Off)
    pub fn kill(&mut self, sr: f32) {
        self.release(sr);
        self.fast = true;
        self.release_mul = 10f32.powf(-5.0 / (0.004 * sr));
        if self.vstage != Stage::Done {
            self.vstage = Stage::Release;
        }
    }

    /// Holt `secs` Sekunden nach, ohne dass sie erklingen (die Note kam zu spät an ihr Sample):
    /// Die Stimme steht danach da, wo sie bei pünktlichem Start wäre, und blendet kurz ein.
    pub fn catch_up(&mut self, ctl: &ChanCtl, secs: f32, sr: f32) {
        let mut trash = [[0f32; BLOCK]; 4];
        for _ in 0..(secs * sr / BLOCK as f32) as usize {
            let [l, r, rev, cho] = &mut trash;
            if !self.render(ctl, BLOCK, sr, l, r, rev, cho) {
                return;
            }
        }
        self.gain_prev = 0.0;
    }

    pub fn level(&self) -> f32 {
        self.vlevel
    }

    /// Wird gerade schnell ausgeblendet (gestohlen oder abgeschaltet)
    pub fn dying(&self) -> bool {
        self.fast
    }

    /// Black-MIDI-Modus für diese Stimme
    pub fn set_lean(&mut self, on: bool) {
        self.lean = on;
    }

    /// Interpolationsart für diese Stimme (`sinc::NONE` … `sinc::SINC16`)
    pub fn set_interp(&mut self, mode: u8) {
        self.interp = mode.min(sinc::SINC16);
    }

    #[inline]
    fn tri(phase: f32) -> f32 {
        // Dreieck, beginnt bei 0 und steigt
        if phase < 0.25 {
            4.0 * phase
        } else if phase < 0.75 {
            2.0 - 4.0 * phase
        } else {
            4.0 * phase - 4.0
        }
    }

    fn advance_mod_env(&mut self, dt: f32) {
        self.mtime += dt;
        loop {
            match self.mstage {
                Stage::Delay => {
                    if self.mtime >= self.m_delay {
                        self.mtime -= self.m_delay;
                        self.mstage = Stage::Attack;
                    } else {
                        self.mlevel = 0.0;
                        return;
                    }
                }
                Stage::Attack => {
                    if self.mtime >= self.m_attack {
                        self.mtime -= self.m_attack;
                        self.mstage = Stage::Hold;
                        self.mlevel = 1.0;
                    } else {
                        // Anstieg konvex nach SF2 8.1.2 (wie BASSMIDI und FluidSynth): bei langen
                        // Anstiegen öffnet das Filter sonst viel zu spät (dumpfe Bläser)
                        self.mlevel = convex(self.mtime / self.m_attack.max(1e-6));
                        return;
                    }
                }
                Stage::Hold => {
                    if self.mtime >= self.m_hold {
                        self.mtime -= self.m_hold;
                        self.mstage = Stage::Decay;
                    } else {
                        self.mlevel = 1.0;
                        return;
                    }
                }
                Stage::Decay => {
                    let lvl = 1.0 - self.mtime / self.m_decay.max(1e-6);
                    if lvl <= self.m_sustain {
                        self.mlevel = self.m_sustain;
                        self.mstage = Stage::Sustain;
                    } else {
                        self.mlevel = lvl;
                    }
                    return;
                }
                Stage::Sustain => {
                    self.mlevel = self.m_sustain;
                    return;
                }
                Stage::Release => {
                    self.mlevel = (self.mlevel - dt / self.m_release.max(1e-6)).max(0.0);
                    self.mtime = 0.0;
                    if self.mlevel <= 0.0 {
                        self.mstage = Stage::Done;
                    }
                    return;
                }
                Stage::Done => {
                    self.mlevel = 0.0;
                    return;
                }
            }
        }
    }

    /// Rechnet `n` Frames und addiert sie in den Kanal- und die Effektpuffer.
    /// Liefert `false`, sobald die Stimme verklungen ist.
    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &mut self,
        ctl: &ChanCtl,
        n: usize,
        sr: f32,
        out_l: &mut [f32],
        out_r: &mut [f32],
        rev: &mut [f32],
        cho: &mut [f32],
    ) -> bool {
        if !self.active {
            return false;
        }
        let dt = n as f32 / sr;

        // LFOs
        let mut mod_lfo = 0.0;
        if self.mod_lfo_delay > 0.0 {
            self.mod_lfo_delay -= dt;
        } else {
            let f = self.memo_mod_lfo.get(self.gens[g::FREQ_MOD_LFO], |c| 8.176 * 2f64.powf(c.clamp(-16000.0, 4500.0) as f64 / 1200.0)) as f32;
            self.mod_lfo_phase = (self.mod_lfo_phase + f * dt).fract();
            mod_lfo = Self::tri(self.mod_lfo_phase);
        }
        let mut vib_lfo = 0.0;
        if self.vib_lfo_delay > 0.0 {
            self.vib_lfo_delay -= dt;
        } else {
            let f = self.memo_vib_lfo.get(self.gens[g::FREQ_VIB_LFO], |c| 8.176 * 2f64.powf(c.clamp(-16000.0, 4500.0) as f64 / 1200.0)) as f32;
            self.vib_lfo_phase = (self.vib_lfo_phase + f * dt).fract();
            vib_lfo = Self::tri(self.vib_lfo_phase);
        }
        self.advance_mod_env(dt);
        let menv = self.mlevel;

        // Portamento
        if self.porta_cents != 0.0 {
            let step = self.porta_rate * dt;
            if self.porta_cents.abs() <= step {
                self.porta_cents = 0.0;
            } else {
                self.porta_cents -= step * self.porta_cents.signum();
            }
        }

        // Tonhöhe
        let gk = &self.gens;
        let key_cents = if self.keytrack { (self.note_key - self.root_key) * gk[g::SCALE_TUNING] } else { 0.0 };
        let cents = key_cents
            + gk[g::COARSE_TUNE] * 100.0
            + gk[g::FINE_TUNE]
            + self.pitch_correction
            + gk[g::PITCH]
            + ctl.tuning
            + self.porta_cents
            + mod_lfo * gk[g::MOD_LFO_TO_PITCH]
            + vib_lfo * gk[g::VIB_LFO_TO_PITCH]
            + menv * gk[g::MOD_ENV_TO_PITCH];
        let rate_ratio = self.rate_ratio;
        let step = self.memo_step.get(cents, |c| (2f64.powf(c as f64 / 1200.0) * rate_ratio).min(64.0));

        // Filter
        let fc_cents = gk[g::FILTER_FC] + mod_lfo * gk[g::MOD_LFO_TO_FC] + menv * gk[g::MOD_ENV_TO_FC];
        let q_cb = gk[g::FILTER_Q].clamp(0.0, 960.0);
        let use_filter = !self.lean && (self.filter_kind == FilterKind::HighPass || fc_cents < 13490.0 || q_cb > 0.0);
        if use_filter {
            let fc = (self.memo_fc.get(fc_cents, |c| 8.176 * 2f64.powf(c.clamp(1500.0, 13500.0) as f64 / 1200.0)) as f32).min(sr * 0.45);
            if (fc - self.last_fc).abs() > 0.5 || (q_cb - self.last_q).abs() > 0.01 || !self.filter_on {
                self.filter.set(self.filter_kind, fc, q_cb, sr);
                self.last_fc = fc;
                self.last_q = q_cb;
            }
        }
        self.filter_on = use_filter;

        // Verstärkung (Dämpfung in cB, Tremolo des Mod-LFO)
        let atten = gk[g::ATTENUATION] + mod_lfo * gk[g::MOD_LFO_TO_VOL];
        let gain = self.memo_gain.get(atten, |a| 10f64.powf(-a.clamp(-200.0, 1440.0) as f64 / 200.0)) as f32 * self.region_gain * self.rt_gain * ctl.mix;
        let g0 = if self.gain_prev < 0.0 { gain } else { self.gain_prev };
        self.gain_prev = gain;
        let g_inc = (gain - g0) / n as f32;

        // Nachgeladenes Sample: vom Anfang auf das ganze Sample umsteigen, sobald es weiter
        // geladen ist als die Stelle, an der die Stimme gerade spielt
        let mut more = false;
        if self.streaming {
            if let Some(src) = &self.src {
                // Nur so weit nachladen lassen, wie diese Stimme bald kommt
                src.want(self.pos as usize + super::stream::AHEAD_FRAMES);
                if !self.wave.is_growing() {
                    match src.full_beyond(self.pos as usize + 4) {
                        Some(f) => self.wave = f,
                        None => src.request_full(),
                    }
                }
                more = if self.wave.is_growing() {
                    !self.wave.complete()
                } else {
                    // Nur der Anfang; scheitert das Laden, endet die Stimme an seinem Ende
                    !src.failed.load(std::sync::atomic::Ordering::Relaxed)
                };
            }
            self.streaming = more;
        }

        let wave = self.wave.clone();
        let stereo = wave.channels == 2;
        // Black-MIDI-Modus rechnet immer linear
        let im = if self.lean { sinc::LINEAR } else { self.interp };
        macro_rules! go {
            ($t:ty, $d:expr) => {
                match (stereo, im) {
                    (true, sinc::NONE) => self.run::<$t, true, { sinc::NONE }>($d, more, n, step, g0, g_inc, out_l, out_r, rev, cho),
                    (false, sinc::NONE) => self.run::<$t, false, { sinc::NONE }>($d, more, n, step, g0, g_inc, out_l, out_r, rev, cho),
                    (true, sinc::LINEAR) => self.run::<$t, true, { sinc::LINEAR }>($d, more, n, step, g0, g_inc, out_l, out_r, rev, cho),
                    (false, sinc::LINEAR) => self.run::<$t, false, { sinc::LINEAR }>($d, more, n, step, g0, g_inc, out_l, out_r, rev, cho),
                    (true, sinc::SINC8) => self.run::<$t, true, { sinc::SINC8 }>($d, more, n, step, g0, g_inc, out_l, out_r, rev, cho),
                    (false, sinc::SINC8) => self.run::<$t, false, { sinc::SINC8 }>($d, more, n, step, g0, g_inc, out_l, out_r, rev, cho),
                    (true, sinc::SINC16) => self.run::<$t, true, { sinc::SINC16 }>($d, more, n, step, g0, g_inc, out_l, out_r, rev, cho),
                    (false, sinc::SINC16) => self.run::<$t, false, { sinc::SINC16 }>($d, more, n, step, g0, g_inc, out_l, out_r, rev, cho),
                    (true, _) => self.run::<$t, true, { sinc::CUBIC }>($d, more, n, step, g0, g_inc, out_l, out_r, rev, cho),
                    (false, _) => self.run::<$t, false, { sinc::CUBIC }>($d, more, n, step, g0, g_inc, out_l, out_r, rev, cho),
                }
            };
        }
        let finished = match wave.view() {
            PcmView::I16(d) => go!(i16, d),
            PcmView::F32(d) => go!(f32, d),
        };
        if finished || self.vstage == Stage::Done {
            self.active = false;
        }
        // Black-MIDI-Modus: unhörbar leise ausklingende Stimmen sofort freigeben
        if self.lean
            && matches!(self.vstage, Stage::Decay | Stage::Sustain | Stage::Release)
            && self.vlevel * self.gain_prev < LEAN_FLOOR
        {
            self.active = false;
        }
        self.active
    }

    #[allow(clippy::too_many_arguments)]
    #[inline(always)]
    fn run<S: SampleFmt, const ST: bool, const IM: u8>(
        &mut self,
        d: &[S],
        more: bool,
        n: usize,
        step: f64,
        mut gain: f32,
        g_inc: f32,
        out_l: &mut [f32],
        out_r: &mut [f32],
        rev: &mut [f32],
        cho: &mut [f32],
    ) -> bool {
        let chn = if ST { 2 } else { 1 };
        // Geladene Frames; bei `more` folgen weitere bis zum eigentlichen Ende
        let frames = d.len() / chn;
        let end = if more { self.end as usize } else { (self.end as usize).min(frames) };
        let looping = |v: &Voice| v.loop_mode == 1 || (v.loop_mode == 3 && !v.released);
        let ls = self.loop_start as usize;
        let le = (self.loop_end as usize).min(end);
        let loop_len = le.saturating_sub(ls).max(1);
        let start = self.start as usize;
        // Grenzen für den schnellen Weg und fürs Lesen: nie über das Geladene hinaus
        let (fast_le, fast_end, read_end) = (le.min(frames), end.min(frames), end.min(frames));
        let (pl, pr, rs, cs) = (self.pan_l, self.pan_r, self.reverb, self.chorus);
        let mut waited = false;

        for i in 0..n {
            // Lautstärkehüllkurve
            match self.vstage {
                Stage::Delay => {
                    if self.vcount == 0 {
                        self.vstage = Stage::Attack;
                    } else {
                        self.vcount -= 1;
                    }
                }
                Stage::Attack => {
                    self.vlevel += self.attack_inc;
                    if self.vlevel >= 1.0 {
                        self.vlevel = 1.0;
                        self.vstage = Stage::Hold;
                        self.vcount = self.hold_samples;
                    }
                }
                Stage::Hold => {
                    if self.vcount == 0 {
                        self.vstage = Stage::Decay;
                    } else {
                        self.vcount -= 1;
                    }
                }
                Stage::Decay => {
                    self.vlevel *= self.decay_mul;
                    if self.vlevel <= self.sustain_amp {
                        self.vlevel = self.sustain_amp;
                        self.vstage = Stage::Sustain;
                        if self.sustain_amp < 1e-5 {
                            self.vstage = Stage::Done;
                        }
                    }
                }
                Stage::Sustain => {}
                Stage::Release => {
                    self.vlevel *= self.release_mul;
                    if self.vlevel < 1e-5 {
                        self.vstage = Stage::Done;
                    }
                }
                Stage::Done => return true,
            }
            if self.vstage == Stage::Delay {
                self.pos += 0.0;
                gain += g_inc;
                continue;
            }

            let ip = self.pos as usize;
            let frac = (self.pos - ip as f64) as f32;
            let lp = looping(self);
            let (mut l, mut r);
            // Stützstellen vor und nach der Position (zur Übersetzungszeit bekannt)
            let (back, fwd) = sinc::reach(IM);
            let taps = back + fwd + 1;
            if ip >= start + back && ip + fwd < if lp { fast_le } else { fast_end } {
                // Schneller Weg (fast immer): alle Stützstellen liegen im Sample,
                // kein Schleifenumbruch, kein Rand – keine Prüfung je Stützstelle
                let w = &d[(ip - back) * chn..(ip + fwd + 1) * chn];
                match IM {
                    sinc::NONE => {
                        l = w[0].f();
                        r = if ST { w[1].f() } else { l };
                    }
                    sinc::LINEAR => {
                        l = lerp(frac, w[0].f(), w[chn].f());
                        r = if ST { lerp(frac, w[1].f(), w[chn + 1].f()) } else { l };
                    }
                    sinc::CUBIC => {
                        l = hermite(frac, w[0].f(), w[chn].f(), w[2 * chn].f(), w[3 * chn].f());
                        r = if ST { hermite(frac, w[1].f(), w[chn + 1].f(), w[2 * chn + 1].f(), w[3 * chn + 1].f()) } else { l };
                    }
                    _ => {
                        let k = sinc::weights(taps, frac);
                        let (mut a, mut b) = (0f32, 0f32);
                        for t in 0..taps {
                            a += w[t * chn].f() * k[t];
                            if ST {
                                b += w[t * chn + 1].f() * k[t];
                            }
                        }
                        l = a;
                        r = if ST { b } else { l };
                    }
                }
            } else {
                if more {
                    // Höchste Stützstelle, die gebraucht wird; ist sie noch nicht geladen, wartet
                    // die Stimme (still, Hüllkurve läuft weiter, Position bleibt)
                    let need = (ip + fwd).min(if lp { le } else { end }.saturating_sub(1));
                    if need >= frames {
                        if !waited {
                            waited = true;
                            super::stream::note_stall();
                        }
                        gain += g_inc;
                        continue;
                    }
                }
                let fetch = |j: isize, c: usize| -> f32 {
                    let mut j = j;
                    if lp && j >= le as isize {
                        j -= loop_len as isize;
                    }
                    if j < start as isize {
                        j = start as isize;
                    }
                    if j as usize >= read_end {
                        return 0.0;
                    }
                    d[j as usize * chn + c].f()
                };
                let ipi = ip as isize;
                match IM {
                    sinc::NONE => {
                        l = fetch(ipi, 0);
                        r = if ST { fetch(ipi, 1) } else { l };
                    }
                    sinc::LINEAR => {
                        l = lerp(frac, fetch(ipi, 0), fetch(ipi + 1, 0));
                        r = if ST { lerp(frac, fetch(ipi, 1), fetch(ipi + 1, 1)) } else { l };
                    }
                    sinc::CUBIC => {
                        l = hermite(frac, fetch(ipi - 1, 0), fetch(ipi, 0), fetch(ipi + 1, 0), fetch(ipi + 2, 0));
                        r = if ST { hermite(frac, fetch(ipi - 1, 1), fetch(ipi, 1), fetch(ipi + 1, 1), fetch(ipi + 2, 1)) } else { l };
                    }
                    _ => {
                        let k = sinc::weights(taps, frac);
                        let first = ipi - back as isize;
                        let (mut a, mut b) = (0f32, 0f32);
                        for (t, &kt) in k.iter().enumerate() {
                            a += fetch(first + t as isize, 0) * kt;
                            if ST {
                                b += fetch(first + t as isize, 1) * kt;
                            }
                        }
                        l = a;
                        r = if ST { b } else { l };
                    }
                }
            }
            if self.filter_on {
                l = self.filter.run(0, l);
                r = if ST { self.filter.run(1, r) } else { l };
            }
            let amp = self.vlevel * gain;
            gain += g_inc;
            // Stereo-Samples: jede Seite so laut wie ein Mono-Sample in der Mitte (wie BASSMIDI /
            // VirtualMIDISynth; nachgemessen, sonst wären Stereo-Klaviere 3 dB zu laut)
            let (ol, or) = if ST { (l * amp * pl, r * amp * pr) } else { (l * amp * pl, l * amp * pr) };
            out_l[i] += ol;
            out_r[i] += or;
            let mono = (ol + or) * 0.5;
            rev[i] += mono * rs;
            cho[i] += mono * cs;

            self.pos += step;
            if lp {
                while self.pos >= le as f64 {
                    self.pos -= loop_len as f64;
                }
            } else if self.pos >= end as f64 {
                return true;
            }
        }
        false
    }
}
