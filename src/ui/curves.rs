//! Reglerkurven (Track-Editor, Strg+Umschalt+L): die Werte eines Reglers einer Spur als Liste.
//!
//! Lautstärke, Ausdruck, Panorama, Pitchbend, Haltepedal und jeder weitere Regler der Spur. Jede
//! Zeile ist ein Wert (Position, Wert, Kanal); bedient wird die Liste wie die Notenliste. „Rampe“
//! schreibt einen gleichmäßigen Verlauf von einem Wert zum anderen.

use super::dialogs::{announce_in, button_row, dialog, finish, spin};
use super::notes::{len_ticks, Bars, LENGTHS};
use super::*;
use crate::midifile::{cc_name, EvData, TEvent, Track};

/// Art der Werte
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Cc(u8),
    Bend,
}

/// Immer zur Wahl; weitere Regler kommen dazu, wenn die Spur sie enthält
const KINDS: [Kind; 8] = [Kind::Cc(7), Kind::Cc(11), Kind::Cc(10), Kind::Bend, Kind::Cc(64), Kind::Cc(1), Kind::Cc(91), Kind::Cc(93)];

impl Kind {
    fn range(self) -> (i32, i32) {
        match self {
            Kind::Cc(_) => (0, 127),
            Kind::Bend => (-8192, 8191),
        }
    }

    /// Kleine und große Schrittweite der Tastatur
    fn steps(self) -> (i32, i32) {
        match self {
            // Pedale kennen nur getreten und losgelassen
            Kind::Cc(64..=69) => (127, 127),
            Kind::Cc(_) => (1, 10),
            Kind::Bend => (64, 1024),
        }
    }

    /// Wert, mit dem eine leere Liste beginnt
    fn start(self) -> i32 {
        match self {
            Kind::Cc(7) => 100,
            Kind::Cc(10) => 64,
            Kind::Cc(11 | 64..=69) => 127,
            _ => 0,
        }
    }

    fn name(self) -> String {
        match self {
            Kind::Bend => t("Pitchbend").to_string(),
            Kind::Cc(n) => match t(cc_name(n)) {
                "" => tf!("Regler {}", n),
                name => tf!("{} (Regler {})", name, n),
            },
        }
    }

    fn text(self, v: i32) -> String {
        match self {
            Kind::Bend if v == 0 => t("0 (Mitte)").to_string(),
            Kind::Bend => format!("{v:+}"),
            Kind::Cc(10) if v == 64 => t("64 (Mitte)").to_string(),
            Kind::Cc(10) if v < 64 => tf!("{} (links)", v),
            Kind::Cc(10) => tf!("{} (rechts)", v),
            Kind::Cc(64..=69) if v >= 64 => tf!("{} (an)", v),
            Kind::Cc(64..=69) => tf!("{} (aus)", v),
            Kind::Cc(_) => v.to_string(),
        }
    }

    fn bytes(self, ch: u8, v: i32) -> [u8; 3] {
        let (lo, hi) = self.range();
        let v = v.clamp(lo, hi);
        match self {
            Kind::Cc(n) => [0xB0 | (ch & 0x0F), n, v as u8],
            Kind::Bend => {
                let u = (v + 8192) as u16;
                [0xE0 | (ch & 0x0F), (u & 0x7F) as u8, (u >> 7) as u8]
            }
        }
    }

    fn value(self, d: &[u8; 3]) -> Option<i32> {
        match self {
            Kind::Cc(n) if d[0] & 0xF0 == 0xB0 && d[1] == n => Some(d[2] as i32),
            Kind::Bend if d[0] & 0xF0 == 0xE0 => Some((d[1] as i32 | (d[2] as i32) << 7) - 8192),
            _ => None,
        }
    }
}

/// Bankwahl, (N)RPN mit Dateneingabe und Kanalbefehle wirken nur in fester Reihenfolge: keine Kurven
fn is_curve(cc: u8) -> bool {
    !matches!(cc, 0 | 6 | 32 | 38 | 96..=101 | 120..)
}

/// Ein Wert der Kurve
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Point {
    tick: u64,
    ch: u8,
    val: i32,
}

/// Werte in zeitlicher Folge mit dem Index ihres Ereignisses
fn points_of(tr: &Track, kind: Kind) -> Vec<(Point, usize)> {
    let mut out: Vec<(Point, usize)> = tr
        .events
        .iter()
        .enumerate()
        .filter_map(|(i, e)| {
            let EvData::Midi(d, _) = &e.data else { return None };
            Some((Point { tick: e.tick, ch: d[0] & 0x0F, val: kind.value(d)? }, i))
        })
        .collect();
    out.sort_by_key(|(p, i)| (p.tick, *i));
    out
}

/// Wählbare Regler mit der Zahl ihrer Werte
fn kinds_of(tr: &Track) -> Vec<(Kind, usize)> {
    let (mut cc, mut bend) = ([0usize; 128], 0);
    for e in &tr.events {
        match &e.data {
            EvData::Midi(d, _) if d[0] & 0xF0 == 0xB0 => cc[(d[1] & 0x7F) as usize] += 1,
            EvData::Midi(d, _) if d[0] & 0xF0 == 0xE0 => bend += 1,
            _ => {}
        }
    }
    let count = |k: Kind| match k {
        Kind::Cc(n) => cc[n as usize],
        Kind::Bend => bend,
    };
    let more = (0..128u8).filter(|&n| is_curve(n) && cc[n as usize] > 0).map(Kind::Cc).filter(|k| !KINDS.contains(k));
    KINDS.into_iter().chain(more).map(|k| (k, count(k))).collect()
}

/// Wert einfügen: hinter andere Ereignisse derselben Stelle, aber vor die Noten, die dort beginnen
fn put_point(tr: &mut Track, kind: Kind, p: Point) {
    let is_end = |e: &TEvent| matches!(e.data, EvData::Meta(0x2F, _));
    let is_on = |e: &TEvent| matches!(&e.data, EvData::Midi(d, _) if d[0] & 0xF0 == 0x90 && d[2] > 0);
    let ev = &mut tr.events;
    let mut pos = ev.partition_point(|e| !is_end(e) && e.tick < p.tick);
    while pos < ev.len() && ev[pos].tick == p.tick && !is_end(&ev[pos]) && !is_on(&ev[pos]) {
        pos += 1;
    }
    ev.insert(pos, TEvent { tick: p.tick, data: EvData::Midi(kind.bytes(p.ch, p.val), 2) });
    match ev.iter_mut().rev().find(|e| is_end(e)) {
        Some(end) => end.tick = end.tick.max(p.tick),
        None => ev.push(TEvent { tick: p.tick, data: EvData::Meta(0x2F, Vec::new().into()) }),
    }
}

/// Entfernt die Werte `sel` (jeden höchstens einmal); gibt die gefundenen zurück
fn delete_points(tr: &mut Track, kind: Kind, sel: &[Point]) -> Vec<Point> {
    let all = points_of(tr, kind);
    let mut used = vec![false; all.len()];
    let (mut found, mut idx) = (Vec::new(), Vec::new());
    for s in sel {
        if let Some(k) = (0..all.len()).find(|&k| !used[k] && all[k].0 == *s) {
            used[k] = true;
            found.push(*s);
            idx.push(all[k].1);
        }
    }
    idx.sort_unstable();
    for i in idx.into_iter().rev() {
        tr.events.remove(i);
    }
    found
}

fn change_points(tr: &mut Track, kind: Kind, sel: &[Point], f: impl Fn(Point) -> Point) -> Vec<Point> {
    let new: Vec<Point> = delete_points(tr, kind, sel).into_iter().map(f).collect();
    for &p in &new {
        put_point(tr, kind, p);
    }
    new
}

/// Gleichmäßiger Verlauf von `a` nach `b`, höchstens ein Wert je `step` Ticks; gleiche Werte
/// hintereinander entfallen, der Endwert steht immer genau am Ende
fn ramp(a: Point, b: Point, step: u64) -> Vec<Point> {
    let mut out = vec![a];
    let len = b.tick.saturating_sub(a.tick);
    let mut o = step.max(1);
    while o < len {
        let val = a.val + ((b.val - a.val) as f64 * o as f64 / len as f64).round() as i32;
        if out.last().is_some_and(|p| p.val != val) {
            out.push(Point { tick: a.tick + o, val, ..a });
        }
        o += step.max(1);
    }
    if len > 0 {
        out.push(Point { ch: a.ch, ..b });
    }
    out
}

/// Rampe in die Spur schreiben; `replace`: vorhandene Werte des Kanals im Bereich entfallen
fn put_ramp(tr: &mut Track, kind: Kind, a: Point, b: Point, step: u64, replace: bool) -> Vec<Point> {
    if replace {
        let old: Vec<Point> = points_of(tr, kind).into_iter().map(|x| x.0).filter(|p| p.ch == a.ch && (a.tick..=b.tick).contains(&p.tick)).collect();
        delete_points(tr, kind, &old);
    }
    let new = ramp(a, b, step);
    for &p in &new {
        put_point(tr, kind, p);
    }
    new
}

/// Änderung an den ausgewählten Werten
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
    /// um kleine Schritte
    Value(i32),
    /// um große Schritte
    Big(i32),
    /// um Rasterschritte
    Move(i64),
    MoveBars(i64),
}

fn apply_op(p: Point, op: Op, kind: Kind, grid: u64, bars: &Bars) -> Point {
    let (lo, hi) = kind.range();
    let (small, big) = kind.steps();
    match op {
        Op::Value(d) => Point { val: (p.val + d * small).clamp(lo, hi), ..p },
        Op::Big(d) => Point { val: (p.val + d * big).clamp(lo, hi), ..p },
        Op::Move(d) => Point { tick: (p.tick as i64 + d * grid as i64).max(0) as u64, ..p },
        Op::MoveBars(d) => {
            let (bar, beat, off) = bars.split(p.tick);
            Point { tick: bars.join((bar as i64 + d).max(1) as u64, beat, off), ..p }
        }
    }
}

// Befehle (Kontextmenü und Tastatur)
const C_EDIT: i32 = 6231;
const C_NEW: i32 = 6232;
const C_RAMP: i32 = 6233;
const C_DELETE: i32 = 6234;
const C_PLAY: i32 = 6235;
const C_UP: i32 = 6236;
const C_DOWN: i32 = 6237;
const C_BIG_UP: i32 = 6238;
const C_BIG_DOWN: i32 = 6239;
const C_EARLIER: i32 = 6240;
const C_LATER: i32 = 6241;
const C_BAR_EARLIER: i32 = 6242;
const C_BAR_LATER: i32 = 6243;
const C_ALL: i32 = 6244;
const C_UNDO: i32 = 6245;

fn op_of(cmd: i32) -> Option<Op> {
    Some(match cmd {
        C_UP => Op::Value(1),
        C_DOWN => Op::Value(-1),
        C_BIG_UP => Op::Big(1),
        C_BIG_DOWN => Op::Big(-1),
        C_EARLIER => Op::Move(-1),
        C_LATER => Op::Move(1),
        C_BAR_EARLIER => Op::MoveBars(-1),
        C_BAR_LATER => Op::MoveBars(1),
        _ => return None,
    })
}

/// Taste (mit Strg, Umschalt, Alt) → Befehl; dieselben Tasten wie in der Notenliste
fn command_of(key: i32, ctrl: bool, shift: bool, alt: bool) -> Option<i32> {
    Some(match (key, ctrl, shift, alt) {
        (WXK_UP, true, false, false) => C_UP,
        (WXK_DOWN, true, false, false) => C_DOWN,
        (WXK_UP, true, true, false) => C_BIG_UP,
        (WXK_DOWN, true, true, false) => C_BIG_DOWN,
        (WXK_LEFT, true, false, false) => C_EARLIER,
        (WXK_RIGHT, true, false, false) => C_LATER,
        (WXK_LEFT, true, true, false) => C_BAR_EARLIER,
        (WXK_RIGHT, true, true, false) => C_BAR_LATER,
        (WXK_SPACE, false, false, false) => C_PLAY,
        (WXK_DELETE, false, false, false) => C_DELETE,
        (WXK_INSERT, false, false, false) => C_NEW,
        (k, true, false, false) if k == 'R' as i32 => C_RAMP,
        (k, true, false, false) if k == 'A' as i32 => C_ALL,
        (k, true, false, false) if k == 'Z' as i32 => C_UNDO,
        _ => return None,
    })
}

/// Zweispaltiges Formular: Beschriftung und Feld paarweise, damit der Bildschirmleser sie zuordnet
struct Form {
    dlg: Dialog,
    grid: FlexGridSizer,
}

impl Form {
    fn new(parent: &Dialog, title: &str) -> Form {
        let dlg = dialog(parent, title);
        let grid = FlexGridSizer::builder(0, 2).with_hgap(dlg.from_dip_int(8)).with_vgap(dlg.from_dip_int(6)).build();
        grid.add_growable_col(1, 1);
        Form { dlg, grid }
    }

    fn label(&self, text: &str) {
        let l = StaticText::builder(&self.dlg).with_label(text).build();
        self.grid.add(&l, 0, SizerFlag::AlignCenterVertical, 0);
    }

    fn spin(&self, text: &str, min: i32, max: i32, v: i32) -> SpinCtrl {
        self.label(text);
        let s = spin(&self.dlg, min, max, v);
        self.grid.add(&s, 1, SizerFlag::Expand, 0);
        s
    }

    /// Takt, Schlag und Ticks
    fn position(&self, labels: [&str; 3], tick: u64, bars: &Bars, ppq: u64) -> [SpinCtrl; 3] {
        let (bar, beat, off) = bars.split(tick);
        [
            self.spin(labels[0], 1, 99_999, bar as i32),
            self.spin(labels[1], 1, 64, beat as i32),
            self.spin(labels[2], 0, (ppq * 4) as i32, off as i32),
        ]
    }

    /// Zeigt das Formular; `true` bei OK
    fn run(&self, extra: Option<&CheckBox>, focus: &SpinCtrl) -> bool {
        let dip = |v: i32| self.dlg.from_dip_int(v);
        let root = BoxSizer::builder(Orientation::Vertical).build();
        root.add_sizer(&self.grid, 0, SizerFlag::Expand | SizerFlag::All, dip(10));
        if let Some(c) = extra {
            root.add(c, 0, SizerFlag::Left | SizerFlag::Right | SizerFlag::Bottom, dip(10));
        }
        root.add_sizer(&button_row(self.dlg, Some("OK"), t("Abbrechen")), 0, SizerFlag::Expand | SizerFlag::Left | SizerFlag::Right | SizerFlag::Bottom, dip(10));
        finish(self.dlg, root);
        focus.set_focus();
        self.dlg.show_modal() == ID_OK
    }
}

fn tick_of(p: &[SpinCtrl; 3], bars: &Bars) -> u64 {
    bars.join(p[0].value().max(1) as u64, p[1].value().max(1) as u64, p[2].value().max(0) as u64)
}

/// Formular für einen Wert (Bearbeiten und Neu)
fn point_form(parent: &Dialog, title: &str, kind: Kind, p: Point, bars: &Bars, ppq: u64) -> Option<Point> {
    let f = Form::new(parent, title);
    let pos = f.position([t("&Takt:"), t("&Schlag:"), t("Ti&cks nach dem Schlag:")], p.tick, bars, ppq);
    let (lo, hi) = kind.range();
    let val = f.spin(t("&Wert:"), lo, hi, p.val);
    let ch = f.spin(t("&Kanal:"), 1, 16, p.ch as i32 + 1);
    let new = f.run(None, &val).then(|| Point { tick: tick_of(&pos, bars), ch: (ch.value() - 1).clamp(0, 15) as u8, val: val.value().clamp(lo, hi) });
    f.dlg.destroy();
    new
}

/// Formular für die Rampe: Anfang, Ende, Abstand der Werte in Ticks, Vorhandenes ersetzen
fn ramp_form(parent: &Dialog, kind: Kind, a: Point, b: Point, bars: &Bars, ppq: u64) -> Option<(Point, Point, u64, bool)> {
    let f = Form::new(parent, &tf!("Rampe – {}", kind.name()));
    let (lo, hi) = kind.range();
    let from = f.position([t("&Von Takt:"), t("S&chlag (Anfang):"), t("Tick&s (Anfang):")], a.tick, bars, ppq);
    let v0 = f.spin(t("&Wert am Anfang:"), lo, hi, a.val);
    let to = f.position([t("&bis Takt:"), t("Schla&g (Ende):"), t("T&icks (Ende):")], b.tick, bars, ppq);
    let v1 = f.spin(t("W&ert am Ende:"), lo, hi, b.val);
    let ch = f.spin(t("&Kanal:"), 1, 16, a.ch as i32 + 1);
    f.label(t("&Abstand der Werte:"));
    let mut items = vec![t("So fein wie nötig").to_string()];
    items.extend(LENGTHS.iter().map(|&(l, _, _)| t(l).to_string()));
    let step = Choice::builder(&f.dlg).with_choices(items).build();
    step.set_selection(0);
    f.grid.add(&step, 1, SizerFlag::Expand, 0);
    let replace = CheckBox::builder(&f.dlg).with_label(t("Vo&rhandene Werte im Bereich ersetzen")).build();
    replace.set_value(true);
    let result = f.run(Some(&replace), &from[0]).then(|| {
        let ch = (ch.value() - 1).clamp(0, 15) as u8;
        let step = match step.get_selection().unwrap_or(0) as usize {
            0 => (ppq / 48).max(1),
            i => len_ticks(i - 1, ppq),
        };
        let a = Point { tick: tick_of(&from, bars), ch, val: v0.value().clamp(lo, hi) };
        let b = Point { tick: tick_of(&to, bars), ch, val: v1.value().clamp(lo, hi) };
        (a, b, step, replace.get_value())
    });
    f.dlg.destroy();
    result
}

pub(super) fn curves_dialog(rc: &AppRc, frame: Frame) {
    with(rc, |a| a.finish_recording());
    let info = rc.try_borrow().ok().and_then(|a| {
        let track = a.selected_track()?;
        let song = a.song.as_ref()?;
        let tr = song.tracks.get(track)?;
        let first_ch = tr.events.iter().find_map(|e| match &e.data {
            EvData::Midi(d, _) => Some(d[0] & 0x0F),
            _ => None,
        });
        let conductor = song.format == 1 && track == 0 && first_ch.is_none();
        Some((track, a.track_label(track), conductor, a.s.step_len, first_ch.unwrap_or(0), kinds_of(tr), song.ppq().max(1) as u64))
    });
    let Some((track, label, conductor, grid0, channel, first_kinds, ppq)) = info else {
        with(rc, |a| a.message(t("Zuerst eine Datei laden und eine Spur auswählen."), true));
        return;
    };
    if conductor {
        with(rc, |a| a.message(t("Die Taktspur enthält keine Regler. Bitte eine andere Spur wählen."), true));
        return;
    }

    let dlg = dialog(&frame, &tf!("Reglerkurven – {}", label));
    let dip = |v: i32| dlg.from_dip_int(v);
    let hint = StaticText::builder(&dlg)
        .with_label(t("Oben den Regler wählen. In der Liste Strg+Pfeil hoch/runter: Wert ändern (mit Umschalt in großen Schritten). Strg+Pfeil links/rechts: um das Raster verschieben (mit Umschalt um einen Takt). Eingabetaste: bearbeiten, Einfg: neuer Wert, Strg+R: Rampe von einem Wert zum anderen, Entf: löschen, Leertaste: ab hier abspielen, Strg+Z: zurücknehmen. Alles auch im Kontextmenü."))
        .build();
    hint.wrap(dip(640));
    let kind_l = StaticText::builder(&dlg).with_label(t("Re&gler:")).build();
    let kind_c = Choice::builder(&dlg).build();
    let list_label = StaticText::builder(&dlg).with_label(t("&Werte:")).build();
    let list = ListCtrl::builder(&dlg).with_style(ListCtrlStyle::Report | ListCtrlStyle::Virtual).build();
    for (k, (name, w)) in [(tl!("Position"), 240), (tl!("Wert"), 160), (tl!("Kanal"), 60)].into_iter().enumerate() {
        list.insert_column(k as i64, t(name), ListColumnFormat::Left, dip(w));
    }
    list.set_min_size(Size::new(dip(660), dip(320)));
    list.set_accessibility_label(t("Werte"));
    let grid_l = StaticText::builder(&dlg).with_label(t("&Raster:")).build();
    let grid = Choice::builder(&dlg).with_choices(LENGTHS.iter().map(|&(l, _, _)| t(l).to_string()).collect()).build();
    grid.set_selection(grid0.min(LENGTHS.len() as u32 - 1));
    let mk = |l: &str| Button::builder(&dlg).with_label(l).build();
    let b_edit = mk(t("&Bearbeiten …"));
    let b_new = mk(t("N&eu …"));
    let b_ramp = mk(t("Ra&mpe …"));
    let b_del = mk(t("&Löschen"));
    let b_play = mk(t("Ab hier abs&pielen"));
    let b_close = Button::builder(&dlg).with_id(ID_CANCEL).with_label(t("Schl&ießen")).build();
    b_close.on_click(move |_| dlg.end_modal(ID_CANCEL));

    let root = BoxSizer::builder(Orientation::Vertical).build();
    root.add(&hint, 0, SizerFlag::Expand | SizerFlag::All, dip(10));
    let kr = BoxSizer::builder(Orientation::Horizontal).build();
    kr.add(&kind_l, 0, SizerFlag::AlignCenterVertical | SizerFlag::Right, dip(8));
    kr.add(&kind_c, 1, SizerFlag::AlignCenterVertical, 0);
    root.add_sizer(&kr, 0, SizerFlag::Expand | SizerFlag::Left | SizerFlag::Right | SizerFlag::Bottom, dip(10));
    root.add(&list_label, 0, SizerFlag::Left | SizerFlag::Right, dip(10));
    root.add(&list, 1, SizerFlag::Expand | SizerFlag::All, dip(10));
    let gr = BoxSizer::builder(Orientation::Horizontal).build();
    gr.add(&grid_l, 0, SizerFlag::AlignCenterVertical | SizerFlag::Right, dip(8));
    gr.add(&grid, 0, SizerFlag::AlignCenterVertical, 0);
    root.add_sizer(&gr, 0, SizerFlag::Left | SizerFlag::Right | SizerFlag::Bottom, dip(10));
    let br = BoxSizer::builder(Orientation::Horizontal).build();
    for b in [b_edit, b_new, b_ramp, b_del, b_play] {
        br.add(&b, 0, SizerFlag::Right, dip(6));
    }
    br.add_stretch_spacer(1);
    br.add(&b_close, 0, SizerFlag::AlignCenterVertical, 0);
    root.add_sizer(&br, 0, SizerFlag::Expand | SizerFlag::Left | SizerFlag::Right | SizerFlag::Bottom, dip(10));

    type Rows = Vec<(Point, [String; 3])>;
    let rows: Rc<RefCell<Rows>> = Rc::default();
    {
        let rows = rows.clone();
        list.set_virtual_text_callback(move |item, col| rows.borrow().get(item as usize).and_then(|(_, c)| c.get(col as usize).cloned()).unwrap_or_default());
    }
    // Wählbare Regler; angefangen wird mit dem ersten, der Werte hat
    let start = first_kinds.iter().position(|k| k.1 > 0).unwrap_or(0);
    let kinds: Rc<RefCell<Vec<(Kind, usize)>>> = Rc::default();
    let kind_now = {
        let kinds = kinds.clone();
        move || kinds.borrow().get(kind_c.get_selection().unwrap_or(0) as usize).map_or(KINDS[0], |k| k.0)
    };
    let set_kinds = {
        let (kinds, kind_now) = (kinds.clone(), kind_now.clone());
        move |new: Vec<(Kind, usize)>, select: Option<usize>| {
            if *kinds.borrow() == new {
                return;
            }
            let cur = kind_now();
            let sel = select.or_else(|| new.iter().position(|k| k.0 == cur)).unwrap_or(0);
            kind_c.clear();
            for (k, n) in &new {
                kind_c.append(&match n {
                    0 => tf!("{}, keine Werte", k.name()),
                    1 => tf!("{}, 1 Wert", k.name()),
                    n => tf!("{}, {} Werte", k.name(), n),
                });
            }
            *kinds.borrow_mut() = new;
            kind_c.set_selection(sel as u32);
        }
    };
    set_kinds(first_kinds, Some(start));
    finish(dlg, root);

    let bars_now = {
        let h = rc.clone();
        move || h.try_borrow().ok().and_then(|a| a.song.as_ref().map(Bars::new))
    };
    let selected_rows = move || {
        let mut out = Vec::new();
        let mut r = -1i64;
        loop {
            r = list.get_next_item(r, ListNextItemFlag::All, ListItemState::Selected) as i64;
            match usize::try_from(r) {
                Ok(row) => out.push(row),
                Err(_) => return out,
            }
        }
    };
    // Neu einlesen; danach `sel` auswählen (sonst Zeile `fallback`)
    type FillFn = Rc<dyn Fn(&[Point], usize)>;
    let fill: FillFn = {
        let (rows, h, kind_now) = (rows.clone(), rc.clone(), kind_now.clone());
        Rc::new(move |sel: &[Point], fallback: usize| {
            let kind = kind_now();
            let read = h.try_borrow().ok().and_then(|a| {
                let song = a.song.as_ref()?;
                let bars = Bars::new(song);
                let tr = song.tracks.get(track)?;
                let rows: Rows = points_of(tr, kind).into_iter().map(|(p, _)| (p, [bars.text(p.tick), kind.text(p.val), (p.ch + 1).to_string()])).collect();
                // Der gewählte Regler bleibt in der Auswahl, auch wenn sein letzter Wert gelöscht ist
                let mut kinds = kinds_of(tr);
                if !kinds.iter().any(|k| k.0 == kind) {
                    kinds.push((kind, 0));
                }
                Some((rows, kinds))
            });
            let Some((new, kinds)) = read else { return };
            set_kinds(kinds, None);
            for r in selected_rows() {
                list.set_item_state(r as i64, ListItemState::None, ListItemState::Selected);
            }
            let n = new.len();
            let mut want: Vec<usize> = Vec::new();
            let mut from = 0;
            let mut sorted = sel.to_vec();
            sorted.sort_by_key(|p| p.tick);
            for s in &sorted {
                // Beide Folgen sind zeitlich sortiert: ab der ersten Zeile mit diesem Tick suchen
                from += new[from..].partition_point(|r| r.0.tick < s.tick);
                if let Some(i) = (from..n).take_while(|&i| new[i].0.tick == s.tick).find(|i| new[*i].0 == *s && !want.contains(i)) {
                    want.push(i);
                }
            }
            *rows.borrow_mut() = new;
            list.set_item_count(n as i64);
            if n > 0 {
                list.refresh_items(0, n as i64 - 1);
                if want.is_empty() {
                    want.push(fallback.min(n - 1));
                }
                want.sort_unstable();
                for &r in &want {
                    list.set_item_state(r as i64, ListItemState::Selected, ListItemState::Selected);
                }
                list.set_item_state(want[0] as i64, ListItemState::Focused, ListItemState::Focused);
                list.ensure_visible(want[0] as i64);
            }
        })
    };
    fill(&[], 0);

    // Alle Befehle an einer Stelle (Tastatur, Kontextmenü, Knöpfe)
    let run: Rc<dyn Fn(i32)> = {
        let (h, rows, fill, kind_now) = (rc.clone(), rows.clone(), fill.clone(), kind_now.clone());
        Rc::new(move |cmd: i32| {
            let kind = kind_now();
            let picked = selected_rows();
            let focus_row = picked.first().copied().unwrap_or(0);
            let sel: Vec<Point> = picked.iter().filter_map(|&r| rows.borrow().get(r).map(|x| x.0)).collect();
            let Some(bars) = bars_now() else { return };
            let grid_t = len_ticks(grid.get_selection().unwrap_or(9) as usize, ppq);
            let describe = |p: &Point| tf!("{}, {}", kind.text(p.val), bars.text(p.tick));
            // Ändert die Spur als ein Rückgängig-Schritt und gibt die neuen Werte zurück
            let edit = |desc: &str, f: &dyn Fn(&mut Track) -> Vec<Point>| {
                let mut new = Vec::new();
                with(&h, |a| {
                    a.apply_edit(desc, |s| {
                        if let Some(tr) = s.tracks.get_mut(track) {
                            new = f(tr);
                        }
                    });
                });
                new
            };
            if (op_of(cmd).is_some() || matches!(cmd, C_DELETE | C_EDIT)) && sel.is_empty() {
                announce_in(&dlg, t("Kein Wert ausgewählt."));
                return;
            }
            if let Some(op) = op_of(cmd) {
                let changed: Vec<Point> = sel.iter().map(|&p| apply_op(p, op, kind, grid_t, &bars)).collect();
                if changed == sel {
                    announce_in(&dlg, t("Geht nicht weiter."));
                    return;
                }
                let new = edit(t("Reglerwerte geändert"), &|tr| change_points(tr, kind, &sel, |p| apply_op(p, op, kind, grid_t, &bars)));
                fill(&new, focus_row);
                let Some(first) = new.first() else { return };
                let what = match op {
                    Op::Value(_) | Op::Big(_) => kind.text(first.val),
                    Op::Move(_) | Op::MoveBars(_) => bars.text(first.tick),
                };
                announce_in(&dlg, &if new.len() == 1 { what } else { tf!("{} Werte: {}", new.len(), what) });
                return;
            }
            match cmd {
                C_DELETE => {
                    let gone = edit(t("Reglerwerte gelöscht"), &|tr| delete_points(tr, kind, &sel));
                    fill(&[], focus_row);
                    announce_in(&dlg, &if gone.len() == 1 { tf!("{} gelöscht", describe(&gone[0])) } else { tf!("{} Werte gelöscht", gone.len()) });
                }
                C_EDIT => {
                    let old = sel[0];
                    if let Some(p) = point_form(&dlg, &tf!("Wert bearbeiten – {}", kind.name()), kind, old, &bars, ppq) {
                        let new = edit(t("Reglerwerte geändert"), &|tr| change_points(tr, kind, &[old], |_| p));
                        fill(&new, focus_row);
                        announce_in(&dlg, &tf!("Geändert: {}", describe(&p)));
                    }
                    list.set_focus();
                }
                C_NEW => {
                    let base = match sel.first() {
                        Some(p) => Point { tick: p.tick + grid_t, ..*p },
                        None => Point { tick: 0, ch: channel, val: kind.start() },
                    };
                    if let Some(p) = point_form(&dlg, &tf!("Neuer Wert – {}", kind.name()), kind, base, &bars, ppq) {
                        edit(t("Reglerwert eingefügt"), &|tr| {
                            put_point(tr, kind, p);
                            vec![p]
                        });
                        fill(&[p], focus_row);
                        announce_in(&dlg, &tf!("{} eingefügt", describe(&p)));
                    }
                    list.set_focus();
                }
                C_RAMP => {
                    // Vorschlag: vom ersten zum letzten ausgewählten Wert, sonst einen Takt lang
                    let a = sel.first().copied().unwrap_or(Point { tick: 0, ch: channel, val: kind.start() });
                    let b = match sel.last() {
                        Some(l) if l.tick > a.tick => *l,
                        _ => apply_op(a, Op::MoveBars(1), kind, grid_t, &bars),
                    };
                    if let Some((a, b, step, replace)) = ramp_form(&dlg, kind, a, b, &bars, ppq) {
                        if b.tick <= a.tick {
                            announce_in(&dlg, t("Das Ende muss hinter dem Anfang liegen."));
                        } else {
                            let new = edit(t("Rampe eingefügt"), &|tr| put_ramp(tr, kind, a, b, step, replace));
                            fill(&new[..1], focus_row);
                            announce_in(&dlg, &tf!("Rampe von {} bis {}, {} Werte.", kind.text(a.val), kind.text(b.val), new.len()));
                        }
                    }
                    list.set_focus();
                }
                C_ALL => {
                    let n = rows.borrow().len();
                    for r in 0..n {
                        list.set_item_state(r as i64, ListItemState::Selected, ListItemState::Selected);
                    }
                    announce_in(&dlg, &tf!("{} Werte ausgewählt", n));
                }
                C_UNDO => {
                    let desc = with(&h, |a| a.undo_quiet()).flatten();
                    fill(&sel, focus_row);
                    announce_in(&dlg, &match desc {
                        Some(d) => tf!("Rückgängig: {}.", d),
                        None => t("Nichts rückgängig zu machen.").to_string(),
                    });
                }
                C_PLAY => {
                    let tick = sel.first().map_or(0, |p| p.tick);
                    with(&h, |a| {
                        if !lock(&a.shared).is_playing() {
                            if let Some(secs) = a.timeline.as_ref().map(|tl| tl.tick_to_secs(tick)) {
                                a.seek_to(secs);
                            }
                        }
                        a.play_pause();
                    });
                }
                _ => {}
            }
        })
    };
    {
        let fill = fill.clone();
        kind_c.on_selection_changed(move |_| fill(&[], 0));
    }
    {
        let run = run.clone();
        list.bind_internal(EventType::KEY_DOWN, move |e| {
            let key = match e.get_key_code().unwrap_or(0) {
                WXK_NUMPAD_DELETE => WXK_DELETE,
                WXK_NUMPAD_INSERT => WXK_INSERT,
                k => k,
            };
            let cmd = command_of(key, e.control_down(), e.shift_down(), e.alt_down());
            e.skip(cmd.is_none());
            if let Some(c) = cmd {
                run(c);
            }
        });
    }
    {
        let run = run.clone();
        list.on_item_activated(move |_| run(C_EDIT));
    }
    {
        let run = run.clone();
        dlg.bind_internal(EventType::MENU, move |e| {
            let id = e.get_id();
            let own = (C_EDIT..=C_UNDO).contains(&id);
            e.skip(!own);
            if own {
                run(id);
            }
        });
    }
    list.bind_internal(EventType::CONTEXT_MENU, move |_| {
        let mut menu = Menu::builder().build();
        let add = |m: &Menu, id: i32, label: &'static str| {
            let _ = m.append(id, t(label), "", ItemKind::Normal);
        };
        add(&menu, C_EDIT, tl!("&Bearbeiten …\tEnter"));
        add(&menu, C_NEW, tl!("&Neuer Wert …\tIns"));
        add(&menu, C_RAMP, tl!("Ram&pe …\tCtrl+R"));
        add(&menu, C_DELETE, tl!("&Löschen\tDel"));
        add(&menu, C_PLAY, tl!("&Ab hier abspielen\tSpace"));
        menu.append_separator();
        add(&menu, C_UP, tl!("&Höher\tCtrl+Up"));
        add(&menu, C_DOWN, tl!("&Tiefer\tCtrl+Down"));
        add(&menu, C_BIG_UP, tl!("&Viel höher\tCtrl+Shift+Up"));
        add(&menu, C_BIG_DOWN, tl!("V&iel tiefer\tCtrl+Shift+Down"));
        menu.append_separator();
        add(&menu, C_EARLIER, tl!("&Früher\tCtrl+Left"));
        add(&menu, C_LATER, tl!("&Später\tCtrl+Right"));
        add(&menu, C_BAR_EARLIER, tl!("Einen Ta&kt früher\tCtrl+Shift+Left"));
        add(&menu, C_BAR_LATER, tl!("Einen Takt sp&äter\tCtrl+Shift+Right"));
        menu.append_separator();
        add(&menu, C_ALL, tl!("Alles aus&wählen\tCtrl+A"));
        add(&menu, C_UNDO, tl!("&Rückgängig\tCtrl+Z"));
        list.popup_menu(&mut menu, None);
    });
    for (b, cmd) in [(b_edit, C_EDIT), (b_new, C_NEW), (b_ramp, C_RAMP), (b_del, C_DELETE), (b_play, C_PLAY)] {
        let run = run.clone();
        b.on_click(move |_| {
            run(cmd);
            list.set_focus();
        });
    }

    kind_c.set_focus();
    dlg.show_modal();
    let grid_sel = grid.get_selection().unwrap_or(grid0);
    list.clear_virtual_text_callback();
    dlg.destroy();
    with(rc, |a| {
        if a.s.step_len != grid_sel {
            a.s.step_len = grid_sel;
            a.mark_settings();
        }
        a.select_track(track);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(tick: u64, d: [u8; 3]) -> TEvent {
        TEvent { tick, data: EvData::Midi(d, 2) }
    }

    fn track() -> Track {
        Track {
            events: vec![
                ev(0, [0xB0, 7, 100]),
                ev(0, [0xB0, 0, 5]),
                ev(0, [0x90, 60, 90]),
                ev(480, [0xB0, 7, 80]),
                ev(480, [0xE0, 0, 96]),
                ev(480, [0xB0, 74, 20]),
                ev(960, [0x80, 60, 0]),
                TEvent { tick: 960, data: EvData::Meta(0x2F, Vec::new().into()) },
            ],
        }
    }

    fn points(tr: &Track, k: Kind) -> Vec<(u64, i32)> {
        points_of(tr, k).into_iter().map(|(p, _)| (p.tick, p.val)).collect()
    }

    #[test]
    fn values_are_listed_per_controller() {
        let tr = track();
        assert_eq!(points(&tr, Kind::Cc(7)), vec![(0, 100), (480, 80)]);
        assert_eq!(points(&tr, Kind::Bend), vec![(480, 4096)]);
        let kinds = kinds_of(&tr);
        assert_eq!(kinds[0], (Kind::Cc(7), 2));
        // Weitere Regler der Spur kommen dazu, die Bankwahl nicht
        assert_eq!(&kinds[KINDS.len()..], &[(Kind::Cc(74), 1)]);
    }

    #[test]
    fn bend_survives_the_round_trip() {
        for v in [-8192, -1, 0, 1, 4096, 8191] {
            assert_eq!(Kind::Bend.value(&Kind::Bend.bytes(3, v)), Some(v));
        }
        assert_eq!(Kind::Cc(7).bytes(2, 300), [0xB2, 7, 127]);
    }

    #[test]
    fn new_values_come_before_the_notes_of_their_position() {
        let mut tr = track();
        put_point(&mut tr, Kind::Cc(10), Point { tick: 0, ch: 0, val: 30 });
        let at = |tr: &Track, d0: u8, d1: u8| tr.events.iter().position(|e| matches!(&e.data, EvData::Midi(d, _) if d[0] == d0 && d[1] == d1)).unwrap();
        assert!(at(&tr, 0xB0, 10) < at(&tr, 0x90, 60));
        assert!(at(&tr, 0xB0, 10) > at(&tr, 0xB0, 0));
        // Hinter dem Spurende eingefügt: das Ende rückt mit
        put_point(&mut tr, Kind::Cc(10), Point { tick: 2000, ch: 0, val: 90 });
        assert!(matches!(tr.events.last().map(|e| (e.tick, &e.data)), Some((2000, EvData::Meta(0x2F, _)))));
        assert!(tr.events.windows(2).all(|w| w[0].tick <= w[1].tick));
    }

    #[test]
    fn selected_values_change_together() {
        let bars = Bars::from_sigs(&[(0, 4, 4)], 480);
        let mut tr = track();
        let k = Kind::Cc(7);
        let sel: Vec<Point> = points_of(&tr, k).into_iter().map(|x| x.0).collect();
        let new = change_points(&mut tr, k, &sel, |p| apply_op(p, Op::Big(1), k, 120, &bars));
        assert_eq!(points(&tr, k), vec![(0, 110), (480, 90)]);
        let new = change_points(&mut tr, k, &new, |p| apply_op(p, Op::MoveBars(1), k, 120, &bars));
        assert_eq!(points(&tr, k), vec![(1920, 110), (2400, 90)]);
        assert_eq!(delete_points(&mut tr, k, &new).len(), 2);
        assert!(delete_points(&mut tr, k, &new).is_empty(), "schon gelöscht");
        // Noten und andere Regler bleiben
        assert_eq!(points(&tr, Kind::Cc(74)), vec![(480, 20)]);
        let p = Point { tick: 60, ch: 0, val: 0 };
        assert_eq!(apply_op(p, Op::Value(1), Kind::Cc(64), 120, &bars).val, 127, "Pedal getreten");
        assert_eq!(apply_op(p, Op::Value(-1), Kind::Bend, 120, &bars).val, -64);
        assert_eq!(apply_op(p, Op::Move(-1), k, 120, &bars).tick, 0);
    }

    #[test]
    fn ramps_are_even_and_replace_what_was_there() {
        let (a, b) = (Point { tick: 0, ch: 0, val: 0 }, Point { tick: 960, ch: 0, val: 127 });
        let r = ramp(a, b, 10);
        assert_eq!((r[0], *r.last().unwrap()), (a, b));
        assert!(r.windows(2).all(|w| w[0].tick < w[1].tick && w[0].val < w[1].val && w[1].val - w[0].val <= 2));
        assert_eq!(r.iter().find(|p| p.tick == 480).map(|p| p.val), Some(64));
        // Kleiner Unterschied: nur so viele Werte wie nötig; Raster: genau dessen Stellen
        assert_eq!(ramp(a, Point { val: 2, ..b }, 10).len(), 4);
        assert_eq!(ramp(a, b, 240).iter().map(|p| p.tick).collect::<Vec<_>>(), vec![0, 240, 480, 720, 960]);
        assert_eq!(ramp(b, b, 10), vec![b]);
        let mut tr = track();
        put_ramp(&mut tr, Kind::Cc(7), a, b, 480, true);
        assert_eq!(points(&tr, Kind::Cc(7)), vec![(0, 0), (480, 64), (960, 127)]);
        let mut tr = track();
        put_ramp(&mut tr, Kind::Cc(7), Point { ch: 1, ..a }, b, 480, true);
        assert_eq!(points(&tr, Kind::Cc(7)).len(), 5, "anderer Kanal bleibt");
        assert!(tr.events.windows(2).all(|w| w[0].tick <= w[1].tick));
    }

    #[test]
    fn keys_map_to_commands() {
        assert_eq!(command_of(WXK_UP, true, false, false).and_then(op_of), Some(Op::Value(1)));
        assert_eq!(command_of(WXK_DOWN, true, true, false).and_then(op_of), Some(Op::Big(-1)));
        assert_eq!(command_of('R' as i32, true, false, false), Some(C_RAMP));
        assert_eq!(command_of(WXK_UP, false, false, false), None, "Pfeile allein wählen aus");
        assert_eq!(op_of(C_EDIT), None);
    }
}
