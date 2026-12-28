//! Reiter „Instrument“: live spielen mit PC-Tastatur, Maus oder MIDI-Keyboard.

use super::*;
use crate::engine::{inst_send, KEYS, KEYS_DIRTY};
use crate::gm;
use crate::keyboard::*;
use crate::knobs::Take;
use std::sync::atomic::Ordering;
use wxdragon::accessible::AccRole;

const TUNE_FINE: u8 = 200;
const TUNE_COARSE: u8 = 201;

pub(super) struct Fx {
    pub label: &'static str,
    pub cc: u8,
    pub min: i32,
    pub max: i32,
    pub def: i32,
}

const fn fx(label: &'static str, cc: u8, min: i32, max: i32, def: i32) -> Fx {
    Fx { label, cc, min, max, def }
}

/// Regler im Effektbereich (Standard-MIDI-Controller und RPN-Stimmung)
pub(super) const FX: [Fx; 20] = [
    fx(tl!("&Lautstärke (CC 7):"), 7, 0, 127, 100),
    fx(tl!("Ausdruck (CC 11):"), 11, 0, 127, 127),
    fx(tl!("Panorama (CC 10):"), 10, 0, 127, 64),
    fx(tl!("Hall (CC 91):"), 91, 0, 127, 40),
    fx(tl!("Chorus (CC 93):"), 93, 0, 127, 0),
    fx(tl!("Delay/Echo (CC 94):"), 94, 0, 127, 0),
    fx(tl!("Tremolo (CC 92):"), 92, 0, 127, 0),
    fx(tl!("Phaser (CC 95):"), 95, 0, 127, 0),
    fx(tl!("&Modulation/Vibrato (CC 1):"), 1, 0, 127, 0),
    fx(tl!("&Filter-Grenzfrequenz (CC 74):"), 74, 0, 127, 64),
    fx(tl!("Filter-Resonanz (CC 71):"), 71, 0, 127, 64),
    fx(tl!("Einschwingzeit (CC 73):"), 73, 0, 127, 64),
    fx(tl!("Abklingzeit (CC 75):"), 75, 0, 127, 64),
    fx(tl!("Ausklingzeit (CC 72):"), 72, 0, 127, 64),
    fx(tl!("Vibrato-Geschwindigkeit (CC 76):"), 76, 0, 127, 64),
    fx(tl!("&Vibrato-Tiefe (CC 77):"), 77, 0, 127, 64),
    fx(tl!("Vibrato-Verzögerung (CC 78):"), 78, 0, 127, 64),
    fx(tl!("Portamento-Zeit (CC 5):"), 5, 0, 127, 0),
    fx(tl!("Feinstimmung in Cent:"), TUNE_FINE, -100, 100, 0),
    fx(tl!("Grobstimmung in Halbtönen:"), TUNE_COARSE, -24, 24, 0),
];

pub(super) fn default_ccs() -> [u8; 128] {
    let mut c = [0u8; 128];
    for f in FX.iter() {
        if f.cc < 128 {
            c[f.cc as usize] = f.def as u8;
        }
    }
    c
}

pub(super) fn fx_text(f: &Fx, v: i32) -> String {
    match f.cc {
        10 => match v {
            64 => t("Mitte").into(),
            v if v < 64 => tf!("links {}", 64 - v),
            v => tf!("rechts {}", v - 64),
        },
        TUNE_FINE => tf!("{} Cent", v),
        TUNE_COARSE => tf!("{} Halbtöne", v),
        71..=79 if v == 64 => t("64, neutral").into(),
        _ => v.to_string(),
    }
}

#[derive(Clone, Copy)]
pub(crate) struct InstW {
    pub out: Choice,
    pub input: Choice,
    pub keep: CheckBox,
    pub channel: Choice,
    pub octave: SpinCtrl,
    pub velocity: Slider,
    pub pb: SpinCtrl,
    pub bank: Choice,
    pub program: ListBox,
    pub play: Panel,
    pub sustain: CheckBox,
    pub porta: CheckBox,
    pub reset: Button,
}

pub(super) fn build(nb: &Notebook, s: &Settings) -> (InstW, Vec<Slider>, Panel) {
    let panel = Panel::builder(nb).build();
    panel.set_accessibility_role(AccRole::Pane);
    let dip = |v: i32| panel.from_dip_int(v);
    let label = |t: &str| StaticText::builder(&panel).with_label(t).build();

    let out_label = label(t("Aus&gang:"));
    let out = Choice::builder(&panel).build();
    let in_label = label(t("MIDI-&Eingang:"));
    let input = Choice::builder(&panel).build();
    let keep = CheckBox::builder(&panel)
        .with_label(t("Eingangskanal &unverändert lassen (sonst spielt das Keyboard auf dem gewählten Kanal)"))
        .with_value(s.keep_input_channel)
        .build();

    let ch_label = label(t("&Kanal:"));
    let channels: Vec<String> = (1..=16)
        .map(|c| if c == 10 { t("Kanal 10 (Schlagzeug nach GM)").into() } else { tf!("Kanal {}", c) })
        .collect();
    let channel = Choice::builder(&panel).with_choices(channels).build();
    channel.set_selection(s.channel as u32);
    let oct_label = label(t("&Oktave:"));
    let octave = SpinCtrl::builder(&panel).with_range(0, 8).with_initial_value(s.octave).build();
    let vel_label = label(t("Ans&chlag:"));
    let velocity = Slider::builder(&panel).with_min_value(1).with_max_value(127).with_value(s.velocity as i32).with_natural_keys(true).build();
    velocity.set_min_size(Size::new(dip(140), -1));
    let pb_label = label(t("&Pitchbend-Bereich (Halbtöne):"));
    let pb = SpinCtrl::builder(&panel).with_range(1, 24).with_initial_value(s.pb_range as i32).build();

    let bank_label = label(t("Ba&nk:"));
    let bank = Choice::builder(&panel).build();
    let prog_label = label(t("Ins&trument:"));
    let program = ListBox::builder(&panel).build();
    program.set_min_size(Size::new(dip(260), dip(200)));

    let play_label = label(t("Spielbe&reich (PC-Tastatur und Maus):"));
    let play = Panel::builder(&panel).build();
    play.set_can_focus(true);
    play.set_background_style(BackgroundStyle::Paint);
    play.set_min_size(Size::new(dip(420), dip(150)));
    play.set_accessibility_label(t("Spielbereich"));
    play.set_accessibility_role(AccRole::Client);
    let sustain = CheckBox::builder(&panel)
        .with_label(t("Leertaste &schaltet Sustain um (statt nur zu halten)"))
        .with_value(s.sustain_toggle)
        .build();

    let fx_box = StaticBoxSizerBuilder::new_with_label(Orientation::Vertical, &panel, t("Klang und Effekte des Kanals")).build();
    let grid = FlexGridSizer::builder(0, 4).with_hgap(dip(8)).with_vgap(dip(2)).build();
    grid.add_growable_col(1, 1);
    grid.add_growable_col(3, 1);
    let mut sliders = Vec::new();
    for f in FX.iter() {
        let l = label(t(f.label));
        let sl = Slider::builder(&panel).with_min_value(f.min).with_max_value(f.max).with_value(f.def).with_natural_keys(true).build();
        sl.set_min_size(Size::new(dip(130), -1));
        sl.set_accessibility_label(t(f.label).replace('&', "").trim_end_matches(':'));
        grid.add(&l, 0, SizerFlag::AlignCenterVertical, 0);
        grid.add(&sl, 1, SizerFlag::Expand | SizerFlag::AlignCenterVertical, 0);
        sliders.push(sl);
    }
    fx_box.add_sizer(&grid, 1, SizerFlag::Expand | SizerFlag::All, dip(6));
    let porta = CheckBox::builder(&panel).with_label(t("Portamento (Gleiten zwischen den Tönen, CC 65)")).build();
    let reset = Button::builder(&panel).with_label(t("Regler &zurücksetzen")).build();
    let fx_row = BoxSizer::builder(Orientation::Horizontal).build();
    fx_row.add(&porta, 1, SizerFlag::AlignCenterVertical, 0);
    fx_row.add(&reset, 0, SizerFlag::AlignCenterVertical, 0);
    fx_box.add_sizer(&fx_row, 0, SizerFlag::Expand | SizerFlag::Left | SizerFlag::Right | SizerFlag::Bottom, dip(6));

    velocity.set_accessibility_label(t("Anschlag"));

    // --- Layout ---
    let root = BoxSizer::builder(Orientation::Vertical).build();
    let io = FlexGridSizer::builder(0, 4).with_hgap(dip(6)).with_vgap(dip(6)).build();
    io.add_growable_col(1, 1);
    io.add_growable_col(3, 1);
    let lf = SizerFlag::AlignCenterVertical;
    io.add(&out_label, 0, lf, 0);
    io.add(&out, 1, SizerFlag::Expand | lf, 0);
    io.add(&in_label, 0, lf, 0);
    io.add(&input, 1, SizerFlag::Expand | lf, 0);
    root.add_sizer(&io, 0, SizerFlag::Expand | SizerFlag::All, dip(8));
    root.add(&keep, 0, SizerFlag::Left | SizerFlag::Right | SizerFlag::Bottom, dip(8));

    let ctl = BoxSizer::builder(Orientation::Horizontal).build();
    let rf = SizerFlag::AlignCenterVertical | SizerFlag::Right;
    ctl.add(&ch_label, 0, rf, dip(4));
    ctl.add(&channel, 0, rf, dip(14));
    ctl.add(&oct_label, 0, rf, dip(4));
    ctl.add(&octave, 0, rf, dip(14));
    ctl.add(&vel_label, 0, rf, dip(4));
    ctl.add(&velocity, 0, rf, dip(14));
    ctl.add(&pb_label, 0, rf, dip(4));
    ctl.add(&pb, 0, rf, 0);
    root.add_sizer(&ctl, 0, SizerFlag::Expand | SizerFlag::Left | SizerFlag::Right | SizerFlag::Bottom, dip(8));

    let body = BoxSizer::builder(Orientation::Horizontal).build();
    let left = BoxSizer::builder(Orientation::Vertical).build();
    let brow = BoxSizer::builder(Orientation::Horizontal).build();
    brow.add(&bank_label, 0, rf, dip(4));
    brow.add(&bank, 1, lf, 0);
    left.add_sizer(&brow, 0, SizerFlag::Expand | SizerFlag::Bottom, dip(6));
    left.add(&prog_label, 0, SizerFlag::Bottom, dip(3));
    left.add(&program, 1, SizerFlag::Expand, 0);
    body.add_sizer(&left, 2, SizerFlag::Expand | SizerFlag::Right, dip(10));
    let right = BoxSizer::builder(Orientation::Vertical).build();
    right.add(&play_label, 0, SizerFlag::Bottom, dip(3));
    right.add(&play, 2, SizerFlag::Expand | SizerFlag::Bottom, dip(4));
    right.add(&sustain, 0, SizerFlag::Bottom, dip(6));
    right.add_sizer(&fx_box, 3, SizerFlag::Expand, 0);
    body.add_sizer(&right, 5, SizerFlag::Expand, 0);
    root.add_sizer(&body, 1, SizerFlag::Expand | SizerFlag::Left | SizerFlag::Right | SizerFlag::Bottom, dip(8));
    panel.set_sizer(root, true);

    let w = InstW { out, input, keep, channel, octave, velocity, pb, bank, program, play, sustain, porta, reset };
    (w, sliders, panel)
}

// ---------- Klaviatur-Anzeige ----------

#[derive(Default)]
pub(crate) struct PianoView {
    pub octave: i32,
    pub text: String,
    pub focused: bool,
    geo: Option<Geo>,
}

#[derive(Clone, Copy)]
struct Geo {
    lo: i32,
    hi: i32,
    x0: f32,
    ww: f32,
    y0: i32,
    kh: i32,
    bw: f32,
    bh: i32,
}

fn is_white(n: i32) -> bool {
    matches!(n.rem_euclid(12), 0 | 2 | 4 | 5 | 7 | 9 | 11)
}

fn view_range(octave: i32) -> (i32, i32) {
    let lo = (12 * (octave - 1)).clamp(0, 72);
    (lo, (lo + 59).min(127))
}

impl Geo {
    fn white_index(&self, n: i32) -> i32 {
        (self.lo..n).filter(|&k| is_white(k)).count() as i32
    }
    fn white_x(&self, n: i32) -> f32 {
        self.x0 + self.white_index(n) as f32 * self.ww
    }
    fn black_x(&self, n: i32) -> f32 {
        self.white_x(n + 1) - self.bw / 2.0
    }
    fn key_at(&self, x: i32, y: i32) -> Option<u8> {
        if y < self.y0 || y > self.y0 + self.kh {
            return None;
        }
        let xf = x as f32;
        if y < self.y0 + self.bh {
            for n in self.lo..=self.hi {
                if !is_white(n) {
                    let bx = self.black_x(n);
                    if xf >= bx && xf < bx + self.bw {
                        return Some(n as u8);
                    }
                }
            }
        }
        let idx = ((xf - self.x0) / self.ww).floor() as i32;
        (self.lo..=self.hi).filter(|&k| is_white(k)).nth(usize::try_from(idx).ok()?).map(|n| n as u8)
    }
}

fn mix(a: Colour, b: Colour, t: f32) -> Colour {
    let l = |x: u8, y: u8| (x as f32 * t + y as f32 * (1.0 - t)).round().clamp(0.0, 255.0) as u8;
    Colour::new(l(a.r, b.r), l(a.g, b.g), l(a.b, b.b), 255)
}

fn paint_piano(dc: &AutoBufferedPaintDC, view: &mut PianoView) {
    let face = SystemSettings::get_colour(SystemColour::BtnFace);
    let bg = SystemSettings::get_colour(SystemColour::Window);
    let fg = SystemSettings::get_colour(SystemColour::WindowText);
    let hl = SystemSettings::get_colour(SystemColour::Highlight);
    dc.set_background(face);
    dc.clear();
    let (w, h) = dc.get_size();
    // Rahmen (Fokus deutlich sichtbar)
    dc.set_brush(face, BrushStyle::Transparent);
    if view.focused {
        dc.set_pen(hl, 3, PenStyle::Solid);
        dc.draw_rectangle(1, 1, w - 2, h - 2);
    } else {
        dc.set_pen(mix(fg, face, 0.4), 1, PenStyle::Solid);
        dc.draw_rectangle(0, 0, w, h);
    }
    dc.set_background_mode(BackgroundMode::Transparent);
    dc.set_text_foreground(fg);
    let (_, th) = dc.get_text_extent("Ag");
    dc.draw_text(&view.text, 10, 8);

    let (lo, hi) = view_range(view.octave);
    let n_white = (lo..=hi).filter(|&k| is_white(k)).count().max(1) as f32;
    let x0 = 10.0;
    let ww = (w as f32 - 20.0) / n_white;
    let y0 = 8 + th + 8;
    let kh = (h - y0 - 16).max(20);
    let g = Geo { lo, hi, x0, ww, y0, kh, bw: ww * 0.62, bh: (kh as f32 * 0.6) as i32 };
    view.geo = Some(g);

    let pressed = |n: i32| KEYS[n as usize].load(Ordering::Relaxed) > 0;
    // Weiße Tasten
    for n in lo..=hi {
        if !is_white(n) {
            continue;
        }
        let x = g.white_x(n);
        dc.set_pen(fg, 1, PenStyle::Solid);
        dc.set_brush(if pressed(n) { hl } else { bg }, BrushStyle::Solid);
        dc.draw_rectangle(x.round() as i32, y0, (ww + 1.0).round() as i32, kh);
        if n % 12 == 0 {
            let t = format!("C{}", n / 12 - 1);
            let (tw, tth) = dc.get_text_extent(&t);
            dc.draw_text(&t, (x + (ww - tw as f32) / 2.0) as i32, y0 + kh - tth - 3);
        }
    }
    // Schwarze Tasten
    for n in lo..=hi {
        if is_white(n) || n + 1 > hi {
            continue;
        }
        let x = g.black_x(n);
        dc.set_pen(fg, 1, PenStyle::Solid);
        dc.set_brush(if pressed(n) { hl } else { fg }, BrushStyle::Solid);
        dc.draw_rectangle(x.round() as i32, y0, g.bw.round() as i32, g.bh);
    }
    // Bereich der PC-Tastatur
    let zl = (12 * view.octave - 1).max(lo);
    let zh = (12 * (view.octave + 1) + 19).min(hi);
    if zl < zh {
        let left = if is_white(zl) { g.white_x(zl) } else { g.black_x(zl) };
        let right = if is_white(zh) { g.white_x(zh) + ww } else { g.black_x(zh) + g.bw };
        dc.set_pen(hl, 1, PenStyle::Solid);
        dc.set_brush(hl, BrushStyle::Solid);
        dc.draw_rectangle(left.round() as i32, y0 + kh + 4, (right - left).round() as i32, 5);
    }
}

pub(super) fn bind(rc: &AppRc, frame: Frame) {
    let (w, sliders, view) = {
        let a = rc.borrow();
        (a.iw, a.fx.clone(), a.piano.clone())
    };
    {
        let h = rc.clone();
        w.out.on_selection_changed(move |_| {
            with(&h, |a| a.inst_output_selected());
        });
        let h = rc.clone();
        w.input.on_selection_changed(move |_| {
            with(&h, |a| a.input_selected());
        });
        let h = rc.clone();
        w.keep.on_toggled(move |_| {
            with(&h, |a| {
                let v = a.iw.keep.is_checked();
                a.s.keep_input_channel = v;
                a.in_keep.store(v, Ordering::Relaxed);
                a.mark_settings();
            });
        });
        let h = rc.clone();
        w.channel.on_selection_changed(move |_| {
            with(&h, |a| {
                if let Some(c) = a.iw.channel.get_selection() {
                    a.set_channel(c as u8, false);
                }
            });
        });
        let h = rc.clone();
        w.octave.on_value_changed(move |e| {
            let v = e.get_value();
            with(&h, |a| a.set_octave(v, false));
        });
        let h = rc.clone();
        w.velocity.on_slider(move |e| {
            let v = e.get_value();
            with(&h, |a| a.set_velocity(v, false));
        });
        let h = rc.clone();
        w.pb.on_value_changed(move |e| {
            let v = e.get_value();
            with(&h, |a| a.set_pb_range(v));
        });
        let h = rc.clone();
        w.bank.on_selection_changed(move |_| {
            with(&h, |a| {
                if let Some(i) = a.iw.bank.get_selection() {
                    if let Some(&b) = a.banks.get(i as usize) {
                        a.set_bank(b, false);
                    }
                }
            });
        });
        let h = rc.clone();
        w.program.on_selection_changed(move |_| {
            with(&h, |a| {
                if let Some(i) = a.iw.program.get_selection() {
                    if let Some(&(p, _)) = a.presets.get(i as usize) {
                        a.set_program(p, false);
                    }
                }
            });
        });
        let h = rc.clone();
        w.sustain.on_toggled(move |_| {
            with(&h, |a| {
                let v = a.iw.sustain.is_checked();
                a.set_sustain_mode(v);
            });
        });
        let h = rc.clone();
        w.porta.on_toggled(move |_| {
            with(&h, |a| {
                let v = a.iw.porta.is_checked();
                let ch = a.s.channel;
                a.inst_cc[ch as usize][65] = if v { 127 } else { 0 };
                a.isend(&[0xB0 | ch, 65, if v { 127 } else { 0 }]);
            });
        });
        let h = rc.clone();
        w.reset.on_click(move |_| dispatch(&h, frame, ID_INST_RESET));
    }
    for (k, sl) in sliders.into_iter().enumerate() {
        let h = rc.clone();
        sl.on_slider(move |e| {
            let v = e.get_value();
            with(&h, |a| a.set_fx(k, v));
        });
    }

    // --- Spielbereich ---
    let play = w.play;
    {
        let v = view.clone();
        play.on_paint(move |_| {
            let dc = AutoBufferedPaintDC::new(&play);
            if let Ok(mut view) = v.try_borrow_mut() {
                paint_piano(&dc, &mut view);
            }
        });
        let v = view.clone();
        let h = rc.clone();
        play.on_set_focus(move |e| {
            v.borrow_mut().focused = true;
            play.refresh(false, None);
            with(&h, |a| a.update_view());
            e.skip(true);
        });
        let v = view.clone();
        let h = rc.clone();
        play.on_kill_focus(move |e| {
            v.borrow_mut().focused = false;
            play.refresh(false, None);
            // Gehaltene Tasten loslassen, sonst hängen Töne
            with(&h, |a| a.keys.borrow_mut().release_all());
            e.skip(true);
        });
        play.on_size(move |e| {
            play.refresh(false, None);
            e.skip(true);
        });
    }
    {
        let v = view.clone();
        let h = rc.clone();
        play.on_mouse_left_down(move |e| {
            play.set_focus();
            if let WindowEventData::MouseButton(m) = &e {
                if let Some(p) = m.get_position() {
                    let key = v.borrow().geo.and_then(|g| g.key_at(p.x, p.y));
                    if let Some(k) = key {
                        play.capture_mouse();
                        with(&h, |a| a.mouse_note_on(k));
                    }
                }
            }
        });
        let v = view.clone();
        let h = rc.clone();
        play.on_mouse_motion(move |e| {
            if !play.has_capture() {
                return;
            }
            if let WindowEventData::MouseMotion(m) = &e {
                if let Some(p) = m.get_position() {
                    let key = v.borrow().geo.and_then(|g| g.key_at(p.x, p.y));
                    with(&h, |a| {
                        if key != a.mouse_note {
                            a.mouse_note_off();
                            if let Some(k) = key {
                                a.mouse_note_on(k);
                            }
                        }
                    });
                }
            }
        });
        let h = rc.clone();
        play.on_mouse_left_up(move |_| {
            if play.has_capture() {
                play.release_mouse();
            }
            with(&h, |a| a.mouse_note_off());
        });
    }
}

impl App {
    pub(super) fn isend(&self, msg: &[u8]) {
        inst_send(&self.shared, &self.ports, msg);
    }

    fn internal(&self) -> bool {
        self.s.inst_output == Output::Internal
    }

    // ---------- Anfangszustand ----------

    pub(super) fn inst_init(&mut self) {
        crate::knobs::ROUTER.set(&self.s.knobs);
        self.fill_inst_outputs();
        self.fill_inputs();
        self.iw.channel.set_selection(self.s.channel as u32);
        self.m.sustain_mode.check(self.s.sustain_toggle);
        let v = self.s.velocity as i32;
        let s = self.iw.velocity;
        self.slider_value(&s, &v.to_string(), false);
        self.refresh_banks();
        self.send_all_setup();
        self.sync_fx_sliders();
        self.update_view();
    }

    pub(super) fn fill_inst_outputs(&mut self) {
        let c = self.iw.out;
        c.clear();
        c.append(crate::i18n::t("Interner SoundFont-Synthesizer"));
        let mut sel = 0;
        for (i, name) in crate::midiio::output_ports().into_iter().enumerate() {
            if self.s.inst_output == Output::Port(name.clone()) {
                sel = i as u32 + 1;
            }
            c.append(&Output::Port(name).label());
        }
        c.set_selection(sel);
    }

    pub(super) fn fill_inputs(&mut self) {
        let c = self.iw.input;
        c.clear();
        c.append(t("Kein MIDI-Eingang"));
        let ports = crate::midiio::input_ports();
        let mut sel = 0;
        for (i, name) in ports.iter().enumerate() {
            if self.s.midi_input.as_deref() == Some(name.as_str()) {
                sel = i as u32 + 1;
            }
            c.append(name);
        }
        c.set_selection(sel);
        // Gespeicherten Eingang öffnen (oder nach dem Neueinlesen erneut verbinden)
        let wanted = self.s.midi_input.clone();
        let connected = self.midi_in.as_ref().map(|m| m.name.clone());
        if wanted != connected {
            self.midi_in = None;
            if let Some(name) = wanted {
                if ports.contains(&name) {
                    self.open_input(&name);
                } else {
                    self.message(&tf!("MIDI-Eingang „{}“ ist nicht angeschlossen.", name), false);
                }
            }
        }
    }

    /// Was mit jeder Nachricht vom MIDI-Eingang geschieht
    fn input_handler(&self) -> impl Fn(&[u8]) + Send + 'static {
        let shared = self.shared.clone();
        let ports = self.ports.clone();
        let tx = self.in_tx.clone();
        let chan = self.in_channel.clone();
        let keep = self.in_keep.clone();
        move |msg: &[u8]| {
            if msg.is_empty() || msg[0] < 0x80 || msg[0] >= 0xF0 {
                return;
            }
            let n = msg.len().min(3);
            let mut m = [0u8; 3];
            m[..n].copy_from_slice(&msg[..n]);
            // Zugewiesene Drehknöpfe steuern MIDI Studio, nicht das Instrument
            if m[0] & 0xF0 == 0xB0 {
                match crate::knobs::ROUTER.take(m[0] & 0x0F, m[1]) {
                    Take::Learned => return,
                    Take::Mapped => {
                        let _ = tx.send(InMsg::Knob(m[0] & 0x0F, m[1], m[2]));
                        return;
                    }
                    Take::Pass => {}
                }
            }
            if !keep.load(Ordering::Relaxed) {
                m[0] = (m[0] & 0xF0) | chan.load(Ordering::Relaxed);
            }
            let ch = m[0] & 0x0F;
            match m[0] & 0xF0 {
                0xC0 => {
                    let _ = tx.send(InMsg::Program(ch, m[1]));
                }
                0xB0 => {
                    let _ = tx.send(InMsg::Cc(ch, m[1], m[2]));
                }
                _ => {}
            }
            inst_send(&shared, &ports, &m[..n]);
        }
    }

    fn open_input(&mut self, name: &str) {
        match crate::midiio::open_input(name, self.input_handler()) {
            Ok(c) => {
                self.midi_in = Some(c);
                self.message(&tf!("MIDI-Eingang „{}“ verbunden.", name), false);
            }
            Err(e) => self.message(&e, true),
        }
    }

    fn input_selected(&mut self) {
        let sel = self.iw.input.get_selection().unwrap_or(0);
        self.midi_in = None;
        if sel == 0 {
            self.s.midi_input = None;
        } else if let Some(name) = self.iw.input.get_string(sel) {
            self.s.midi_input = Some(name.clone());
            self.open_input(&name);
        }
        self.mark_settings();
    }

    fn inst_output_selected(&mut self) {
        let Some(sel) = self.iw.out.get_selection() else { return };
        let out = if sel == 0 {
            Output::Internal
        } else {
            match self.iw.out.get_string(sel) {
                Some(n) => Output::Port(n),
                None => return,
            }
        };
        if out == self.s.inst_output {
            return;
        }
        if let Output::Port(n) = &out {
            if let Err(e) = self.ports.open(n) {
                self.message(&e, true);
                self.fill_inst_outputs();
                return;
            }
        }
        self.keys.borrow_mut().release_all();
        self.mouse_note_off();
        {
            let mut e = lock(&self.shared);
            match &e.inst_out {
                Output::Internal => e.inst.all_sound_off(),
                Output::Port(n) => {
                    for ch in 0..16u8 {
                        self.ports.send(n, &[0xB0 | ch, 64, 0]);
                        self.ports.send(n, &[0xB0 | ch, 123, 0]);
                    }
                }
            }
            e.set_inst_out(out.clone());
        }
        for k in KEYS.iter() {
            k.store(0, Ordering::Relaxed);
        }
        KEYS_DIRTY.store(true, Ordering::Relaxed);
        self.s.inst_output = out;
        self.close_unused_ports();
        self.refresh_banks();
        self.send_all_setup();
        self.mark_settings();
    }

    // ---------- Bank- und Instrumentlisten ----------

    pub(super) fn refresh_banks(&mut self) {
        self.banks = if self.internal() { self.fonts.banks() } else { (0..128).collect() };
        let c = self.iw.bank;
        c.clear();
        if self.banks.is_empty() {
            c.append(t("Keine SoundFont geladen"));
            c.set_selection(0);
        } else {
            for &b in &self.banks {
                c.append(&match b {
                    128 => t("Bank 128 (Schlagzeug)").to_string(),
                    0 => t("Bank 0 (Standard)").to_string(),
                    b => tf!("Bank {}", b),
                });
            }
            let cur = self.s.programs[self.s.channel as usize].0;
            if let Some(i) = self.banks.iter().position(|&b| b == cur) {
                c.set_selection(i as u32);
            } else {
                c.set_selection(0);
            }
        }
        self.fill_programs();
        self.update_view();
    }

    fn fill_programs(&mut self) {
        let (bank, prog) = self.s.programs[self.s.channel as usize];
        self.presets = if self.internal() {
            let multi = self.fonts.fonts.len() > 1;
            self.fonts
                .presets_in_bank(bank)
                .into_iter()
                .map(|(p, name, font)| (p, if multi { format!("{} {name} – {font}", p + 1) } else { format!("{} {name}", p + 1) }))
                .collect()
        } else {
            let drum = bank == 128 || self.s.channel == 9;
            (0..128u8).map(|p| (p, gm::label(p, drum))).collect()
        };
        let l = self.iw.program;
        l.clear();
        if self.presets.is_empty() {
            l.append(if self.fonts.fonts.is_empty() && self.internal() {
                t("Keine SoundFont geladen (Strg+Umschalt+K)")
            } else {
                t("Keine Instrumente in dieser Bank")
            });
            return;
        }
        let items: Vec<&str> = self.presets.iter().map(|(_, n)| n.as_str()).collect();
        l.set_items(&items);
        if let Some(i) = self.presets.iter().position(|&(p, _)| p == prog) {
            l.set_selection(i as u32, true);
            l.ensure_visible(i as i32);
        }
    }

    /// Name des aktuellen Instruments
    pub(super) fn program_name(&self) -> String {
        let ch = self.s.channel as usize;
        let (bank, prog) = self.s.programs[ch];
        if self.internal() {
            if let Some((_, n)) = self.presets.iter().find(|(p, _)| *p == prog) {
                return n.clone();
            }
            match lock(&self.shared).inst.preset_name(ch) {
                Some(n) => tf!("{} {} (Ersatz)", prog + 1, n),
                None if self.fonts.fonts.is_empty() => t("keine SoundFont geladen").into(),
                None => tf!("{} (nicht vorhanden)", prog + 1),
            }
        } else {
            gm::label(prog, bank == 128 || ch == 9)
        }
    }

    // ---------- Senden ----------

    fn send_program(&self, ch: u8) {
        let (bank, prog) = self.s.programs[ch as usize];
        let (msb, lsb) = if self.internal() {
            // GM2: MSB 120 = Schlagzeug, MSB 121 + LSB = melodische Bank (auch auf Kanal 10)
            if bank >= 128 {
                (120, 0)
            } else {
                (121, bank as u8)
            }
        } else if bank >= 128 {
            (0, 0)
        } else {
            (bank as u8, 0)
        };
        self.isend(&[0xB0 | ch, 0, msb]);
        self.isend(&[0xB0 | ch, 32, lsb]);
        self.isend(&[0xC0 | ch, prog & 0x7F]);
        // Zwischen Schlagzeug und Melodieinstrument gewechselt: Transponierung an oder aus
        if self.keys.borrow().transpose != 0 {
            self.send_tuning(ch);
        }
    }

    fn send_rpn(&self, ch: u8, param: u8, msb: u8, lsb: u8) {
        let c = 0xB0 | ch;
        for m in [[c, 101, 0], [c, 100, param], [c, 6, msb], [c, 38, lsb], [c, 101, 127], [c, 100, 127]] {
            self.isend(&m);
        }
    }

    fn send_tuning(&self, ch: u8) {
        let (fine, coarse) = self.inst_tune[ch as usize];
        let v = (8192 + fine * 8192 / 100).clamp(0, 16383) as u16;
        self.send_rpn(ch, 1, (v >> 7) as u8, (v & 0x7F) as u8);
        // Schlagzeug wird wie im Player nicht transponiert
        let shift = if self.s.programs[ch as usize].0 >= 128 { 0 } else { self.keys.borrow().transpose };
        self.send_rpn(ch, 2, (64 + coarse + shift).clamp(0, 127) as u8, 0);
    }

    /// Transponierung des Spielbereichs auf alle Kanäle anwenden. Der Synthesizer stimmt auch
    /// klingende Töne sofort um; die Notennummern bleiben gleich, es kann also nichts hängen.
    fn apply_transpose(&mut self) {
        for ch in 0..16 {
            self.send_tuning(ch);
        }
        self.update_view();
    }

    fn transpose_text(&self) -> String {
        match self.keys.borrow().transpose {
            0 => t("nicht transponiert").into(),
            1 => t("1 Halbton höher").into(),
            -1 => t("1 Halbton tiefer").into(),
            n if n > 0 => tf!("{} Halbtöne höher", n),
            n => tf!("{} Halbtöne tiefer", -n),
        }
    }

    fn send_all_setup(&self) {
        for ch in 0..16u8 {
            self.send_program(ch);
            self.send_rpn(ch, 0, self.s.pb_range, 0);
            for f in FX.iter().filter(|f| f.cc < 128) {
                self.isend(&[0xB0 | ch, f.cc, self.inst_cc[ch as usize][f.cc as usize]]);
            }
            self.isend(&[0xB0 | ch, 65, self.inst_cc[ch as usize][65]]);
            self.send_tuning(ch);
        }
    }

    // ---------- Einstellungen ändern ----------

    pub(super) fn set_channel(&mut self, ch: u8, announce: bool) {
        let ch = ch.min(15);
        self.keys.borrow_mut().change_channel(ch);
        self.mouse_note_off();
        self.s.channel = ch;
        self.in_channel.store(ch, Ordering::Relaxed);
        self.iw.channel.set_selection(ch as u32);
        self.refresh_banks();
        self.sync_fx_sliders();
        self.mark_settings();
        if announce {
            let text = tf!("Kanal {}: {}", ch + 1, self.program_name());
            self.announce(&text);
        }
    }

    fn set_octave(&mut self, o: i32, announce: bool) {
        let o = o.clamp(0, 8);
        self.keys.borrow_mut().octave = o;
        self.s.octave = o;
        self.iw.octave.set_value(o);
        self.mark_settings();
        self.update_view();
        if announce {
            self.announce(&tf!("Oktave {}", o));
        }
    }

    pub(super) fn set_velocity(&mut self, v: i32, announce: bool) {
        let v = v.clamp(1, 127);
        self.keys.borrow_mut().velocity = v as u8;
        self.s.velocity = v as u8;
        let s = self.iw.velocity;
        s.set_value(v);
        self.slider_value(&s, &v.to_string(), true);
        self.mark_settings();
        self.update_view();
        if announce {
            self.announce(&tf!("Anschlag {}", v));
        }
    }

    fn set_pb_range(&mut self, v: i32) {
        let v = v.clamp(1, 24) as u8;
        self.s.pb_range = v;
        for ch in 0..16u8 {
            self.send_rpn(ch, 0, v, 0);
        }
        self.mark_settings();
    }

    pub(super) fn set_bank(&mut self, bank: u16, announce: bool) {
        let ch = self.s.channel as usize;
        let prog = self.s.programs[ch].1;
        self.s.programs[ch].0 = bank;
        self.fill_programs();
        // Gibt es das bisherige Programm in der neuen Bank nicht, das erste nehmen
        if !self.presets.is_empty() && !self.presets.iter().any(|&(p, _)| p == prog) {
            self.s.programs[ch].1 = self.presets[0].0;
            self.fill_programs();
        }
        self.send_program(ch as u8);
        self.mark_settings();
        self.update_view();
        if announce {
            let text = tf!("Bank {}: {}", bank, self.program_name());
            self.announce(&text);
        }
    }

    pub(super) fn set_program(&mut self, prog: u8, announce: bool) {
        let ch = self.s.channel as usize;
        self.s.programs[ch].1 = prog;
        self.send_program(ch as u8);
        if let Some(i) = self.presets.iter().position(|&(p, _)| p == prog) {
            if self.iw.program.get_selection() != Some(i as u32) {
                self.iw.program.set_selection(i as u32, true);
                self.iw.program.ensure_visible(i as i32);
            }
        }
        self.mark_settings();
        self.update_view();
        if announce {
            let t = self.program_name();
            self.announce(&t);
        }
    }

    fn step_program(&mut self, d: i32) {
        if self.presets.is_empty() {
            self.announce(t("Keine Instrumente in dieser Bank"));
            return;
        }
        let prog = self.s.programs[self.s.channel as usize].1;
        let cur = self.presets.iter().position(|&(p, _)| p == prog);
        let n = self.presets.len() as i32;
        let next = match cur {
            Some(i) => (i as i32 + d).clamp(0, n - 1),
            None => {
                if d > 0 {
                    0
                } else {
                    n - 1
                }
            }
        };
        if Some(next as usize) == cur {
            self.announce(if d > 0 { t("Letztes Instrument") } else { t("Erstes Instrument") });
            return;
        }
        let p = self.presets[next as usize].0;
        self.set_program(p, true);
    }

    fn step_bank(&mut self, d: i32) {
        if self.banks.is_empty() {
            self.announce(t("Keine SoundFont geladen"));
            return;
        }
        let cur = self.s.programs[self.s.channel as usize].0;
        let n = self.banks.len() as i32;
        let i = self.banks.iter().position(|&b| b == cur).map(|i| i as i32).unwrap_or(-1);
        let next = (i + d).clamp(0, n - 1);
        if next == i {
            self.announce(if d > 0 { t("Letzte Bank") } else { t("Erste Bank") });
            return;
        }
        let b = self.banks[next as usize];
        self.iw.bank.set_selection(next as u32);
        self.set_bank(b, true);
    }

    pub(super) fn set_fx(&mut self, k: usize, v: i32) {
        let Some(f) = FX.get(k) else { return };
        let ch = self.s.channel;
        match f.cc {
            TUNE_FINE => {
                self.inst_tune[ch as usize].0 = v;
                self.send_tuning(ch);
            }
            TUNE_COARSE => {
                self.inst_tune[ch as usize].1 = v;
                self.send_tuning(ch);
            }
            cc => {
                self.inst_cc[ch as usize][cc as usize] = v as u8;
                self.isend(&[0xB0 | ch, cc, v as u8]);
            }
        }
        if let Some(s) = self.fx.get(k).copied() {
            self.slider_value(&s, &fx_text(f, v), true);
        }
    }

    fn fx_value(&self, f: &Fx) -> i32 {
        let ch = self.s.channel as usize;
        match f.cc {
            TUNE_FINE => self.inst_tune[ch].0,
            TUNE_COARSE => self.inst_tune[ch].1,
            cc => self.inst_cc[ch][cc as usize] as i32,
        }
    }

    fn sync_fx_sliders(&self) {
        for (k, f) in FX.iter().enumerate() {
            let v = self.fx_value(f);
            if let Some(s) = self.fx.get(k) {
                s.set_value(v);
                s.set_accessibility_value(&fx_text(f, v));
            }
        }
        self.iw.porta.set_value(self.inst_cc[self.s.channel as usize][65] >= 64);
    }

    fn reset_channel(&mut self) {
        let ch = self.s.channel;
        self.inst_cc[ch as usize] = default_ccs();
        self.inst_tune[ch as usize] = (0, 0);
        self.keys.borrow_mut().transpose = 0;
        self.apply_transpose();
        self.isend(&[0xB0 | ch, 121, 0]);
        for f in FX.iter().filter(|f| f.cc < 128) {
            self.isend(&[0xB0 | ch, f.cc, f.def as u8]);
        }
        self.isend(&[0xB0 | ch, 65, 0]);
        self.send_tuning(ch);
        self.send_rpn(ch, 0, self.s.pb_range, 0);
        self.sync_fx_sliders();
        self.announce(&tf!("Regler von Kanal {} zurückgesetzt", ch + 1));
    }

    fn set_sustain_mode(&mut self, toggle: bool) {
        self.s.sustain_toggle = toggle;
        {
            let mut k = self.keys.borrow_mut();
            if k.sustain && !toggle {
                k.release_all();
            }
            k.sustain_toggle = toggle;
        }
        self.iw.sustain.set_value(toggle);
        self.m.sustain_mode.check(toggle);
        self.mark_settings();
        self.update_view();
    }

    // ---------- Maus ----------

    fn mouse_note_on(&mut self, k: u8) {
        let ch = self.s.channel;
        self.isend(&[0x90 | ch, k, self.s.velocity.max(1)]);
        self.mouse_note = Some(k);
    }

    pub(super) fn mouse_note_off(&mut self) {
        if let Some(k) = self.mouse_note.take() {
            let ch = self.s.channel;
            self.isend(&[0x80 | ch, k, 0]);
        }
    }

    // ---------- Anzeige ----------

    pub(super) fn update_view(&mut self) {
        let ch = self.s.channel;
        let (bank, _) = self.s.programs[ch as usize];
        let sustain = self.keys.borrow().sustain;
        let shifted = self.keys.borrow().transpose != 0;
        let text = format!(
            "{}{}{}",
            tf!(
                "Kanal {}  ·  {}  ·  Bank {}  ·  Oktave {}  ·  Anschlag {}",
                ch + 1,
                self.program_name(),
                bank,
                self.s.octave,
                self.s.velocity
            ),
            if self.s.sustain_toggle {
                if sustain {
                    t("  ·  Sustain an")
                } else {
                    t("  ·  Sustain aus")
                }
            } else {
                ""
            },
            if shifted { format!("  ·  {}", self.transpose_text()) } else { String::new() }
        );
        let changed = {
            let mut v = self.piano.borrow_mut();
            let changed = v.text != text || v.octave != self.s.octave;
            v.text = text.clone();
            v.octave = self.s.octave;
            changed
        };
        if changed {
            self.iw.play.set_accessibility_description(&text.replace("  ·  ", ", "));
            self.iw.play.refresh(false, None);
        }
    }

    // ---------- Befehle ----------

    pub(super) fn inst_command(&mut self, id: i32) -> bool {
        match id {
            ID_KEY_CH_UP => self.set_channel(self.s.channel.saturating_add(1).min(15), true),
            ID_KEY_CH_DOWN => self.set_channel(self.s.channel.saturating_sub(1), true),
            ID_KEY_OCT_UP => self.set_octave(self.s.octave + 1, true),
            ID_KEY_OCT_DOWN => self.set_octave(self.s.octave - 1, true),
            ID_KEY_VEL_UP => self.set_velocity(self.s.velocity as i32 + 10, true),
            ID_KEY_VEL_DOWN => self.set_velocity(self.s.velocity as i32 - 10, true),
            ID_KEY_VEL_UP_FINE => self.set_velocity(self.s.velocity as i32 + 1, true),
            ID_KEY_VEL_DOWN_FINE => self.set_velocity(self.s.velocity as i32 - 1, true),
            ID_KEY_PROG_UP => self.step_program(1),
            ID_KEY_PROG_DOWN => self.step_program(-1),
            ID_KEY_BANK_UP => self.step_bank(1),
            ID_KEY_BANK_DOWN => self.step_bank(-1),
            ID_KEY_TRANSPOSE => self.apply_transpose(),
            ID_KEY_TRANSPOSE_SAY => self.announce(&self.transpose_text()),
            ID_KEY_SUSTAIN_STATE => {
                let on = self.keys.borrow().sustain;
                self.update_view();
                self.announce(if on { t("Sustain an") } else { t("Sustain aus") });
            }
            ID_INST_RESET => self.reset_channel(),
            ID_KNOB_LEARN => self.learn_focused(),
            ID_INST_SUSTAIN_MODE => {
                let v = !self.s.sustain_toggle;
                self.set_sustain_mode(v);
                self.announce(if v { t("Leertaste schaltet Sustain um") } else { t("Leertaste hält Sustain") });
            }
            ID_INST_SAY => {
                let text = tf!(
                    "Kanal {}, {}, Bank {}, Oktave {}, Anschlag {}",
                    self.s.channel + 1,
                    self.program_name(),
                    self.s.programs[self.s.channel as usize].0,
                    self.s.octave,
                    self.s.velocity
                );
                let shifted = self.keys.borrow().transpose != 0;
                let text = if shifted { format!("{text}, {}", self.transpose_text()) } else { text };
                self.announce(&text);
            }
            ID_FOCUS_PROGRAMS => {
                self.w.notebook.set_selection(1);
                self.iw.program.set_focus();
            }
            _ => return false,
        }
        true
    }

    // ---------- Zeitgeber ----------

    pub(super) fn inst_tick(&mut self) {
        let mut prog_changed = false;
        let mut cc_changed = false;
        while let Ok(m) = self.in_rx.try_recv() {
            match m {
                InMsg::Knob(ch, cc, v) => self.knob_moved(ch, cc, v),
                InMsg::Program(ch, p) => {
                    let (msb, lsb) = self.in_bank[ch as usize];
                    let bank = match msb {
                        120 | 127 => 128,
                        0 | 121 => lsb as u16,
                        m => m as u16,
                    };
                    // Ohne Bankwahl vom Keyboard bleibt die eingestellte Bank
                    let bank = if msb == 0 && lsb == 0 { self.s.programs[ch as usize].0 } else { bank };
                    self.s.programs[ch as usize] = (bank, p);
                    prog_changed |= ch == self.s.channel;
                    self.mark_settings();
                }
                InMsg::Cc(ch, cc, v) => {
                    match cc {
                        0 => self.in_bank[ch as usize].0 = v,
                        32 => self.in_bank[ch as usize].1 = v,
                        121 => {
                            self.inst_cc[ch as usize] = default_ccs();
                            cc_changed |= ch == self.s.channel;
                        }
                        _ => {}
                    }
                    if cc < 128 && (FX.iter().any(|f| f.cc == cc) || cc == 65) {
                        self.inst_cc[ch as usize][cc as usize] = v;
                        cc_changed |= ch == self.s.channel;
                    }
                }
            }
        }
        self.knob_tick();
        if prog_changed {
            self.refresh_banks();
        }
        if cc_changed {
            self.sync_fx_sliders();
        }
        if KEYS_DIRTY.swap(false, Ordering::Relaxed) {
            self.iw.play.refresh(false, None);
        }
        // Sustain-Zustand für die Anzeige
        if self.s.sustain_toggle {
            self.update_view();
        }
    }
}
