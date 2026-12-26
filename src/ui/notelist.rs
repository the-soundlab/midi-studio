//! Notenliste (Track-Editor, Strg+L): alle Noten einer Spur als Liste, gut mit dem
//! Bildschirmleser bedienbar.
//!
//! Jede Zeile ist eine Note (Position, Tonhöhe, Länge, Anschlag, Kanal). Die Tastatur ändert die
//! ausgewählten Noten sofort: Strg+Pfeil hoch/runter die Tonhöhe, Strg+Pfeil links/rechts die
//! Position (um das Raster, mit Umschalt um einen Takt), Alt+Pfeile Länge und Anschlag. Alle
//! Befehle stehen zusätzlich im Kontextmenü. Jede Änderung ist ein Rückgängig-Schritt.

use super::dialogs::{announce_in, button_row, dialog, finish, note_off_index, spin};
use super::notes::{len_ticks, pitch_label, pitch_name, put_notes, Bars, LENGTHS};
use super::*;
use crate::engine::inst_preview;
use crate::midifile::{EvData, Track};
use std::cell::Cell;

/// Eine Note der Spur
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Note {
    pub tick: u64,
    pub len: u64,
    pub ch: u8,
    pub key: u8,
    pub vel: u8,
}

/// Änderung an den ausgewählten Noten
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
    Pitch(i32),
    /// um Rasterschritte
    Move(i64),
    /// um Takte
    MoveBars(i64),
    /// um Rasterschritte
    Length(i64),
    Velocity(i32),
}

/// Noten einer Spur nach Beginn und Tonhöhe, mit den Indizes von Anfang und Ende
fn notes_of(tr: &Track) -> Vec<(Note, usize, Option<usize>)> {
    let end = tr.events.iter().map(|e| e.tick).max().unwrap_or(0);
    let mut out = Vec::new();
    for (i, e) in tr.events.iter().enumerate() {
        let EvData::Midi(d, _) = &e.data else { continue };
        if d[0] & 0xF0 != 0x90 || d[2] == 0 {
            continue;
        }
        let off = note_off_index(&tr.events, i);
        let stop = off.map_or(end, |j| tr.events[j].tick);
        out.push((Note { tick: e.tick, len: stop.saturating_sub(e.tick), ch: d[0] & 0x0F, key: d[1], vel: d[2] }, i, off));
    }
    out.sort_by_key(|(n, i, _)| (n.tick, n.key, *i));
    out
}

/// Sucht die Noten `sel` in der Spur (jede höchstens einmal): Indizes ihrer Ereignisse
fn find_notes(tr: &Track, sel: &[Note]) -> (Vec<Note>, Vec<usize>) {
    let all = notes_of(tr);
    let mut used = vec![false; all.len()];
    let (mut found, mut idx) = (Vec::new(), Vec::new());
    for s in sel {
        if let Some(k) = (0..all.len()).find(|&k| !used[k] && all[k].0 == *s) {
            used[k] = true;
            found.push(*s);
            idx.push(all[k].1);
            idx.extend(all[k].2);
        }
    }
    idx.sort_unstable();
    idx.dedup();
    (found, idx)
}

fn remove_events(tr: &mut Track, idx: &[usize]) {
    for &i in idx.iter().rev() {
        tr.events.remove(i);
    }
}

/// Ersetzt die Noten `sel` durch `f(note)`; gibt die neuen Noten zurück
fn change_notes(tr: &mut Track, sel: &[Note], f: impl Fn(Note) -> Note) -> Vec<Note> {
    let (found, idx) = find_notes(tr, sel);
    remove_events(tr, &idx);
    let new: Vec<Note> = found.into_iter().map(f).map(|n| Note { len: n.len.max(1), ..n }).collect();
    for n in &new {
        put_notes(tr, n.tick, n.len, &[(n.ch, n.key, n.vel)]);
    }
    new
}

/// Löscht die Noten `sel`; gibt die Zahl der gelöschten zurück
fn delete_notes(tr: &mut Track, sel: &[Note]) -> usize {
    let (found, idx) = find_notes(tr, sel);
    remove_events(tr, &idx);
    found.len()
}

/// Wendet eine Änderung auf eine Note an (an den Grenzen bleibt sie stehen)
fn apply_op(n: Note, op: Op, grid: u64, bars: &Bars) -> Note {
    let step = |v: u64, d: i64| (v as i64 + d).max(0) as u64;
    match op {
        Op::Pitch(d) => Note { key: (n.key as i32 + d).clamp(0, 127) as u8, ..n },
        Op::Move(d) => Note { tick: step(n.tick, d * grid as i64), ..n },
        Op::MoveBars(d) => {
            let (bar, beat, off) = bars.split(n.tick);
            let bar = (bar as i64 + d).max(1) as u64;
            Note { tick: bars.join(bar, beat, off), ..n }
        }
        Op::Length(d) => Note { len: step(n.len, d * grid as i64).max(1), ..n },
        Op::Velocity(d) => Note { vel: (n.vel as i32 + d).clamp(1, 127) as u8, ..n },
    }
}

/// Länge als Notenwert, wenn sie genau einer ist, sonst in Ticks
fn length_text(len: u64, ppq: u64) -> String {
    match (0..LENGTHS.len()).find(|&i| len_ticks(i, ppq) == len) {
        Some(i) => t(LENGTHS[i].0).to_string(),
        None => tf!("{} Ticks", len),
    }
}

// Befehle (Kontextmenü und Tastatur)
const C_EDIT: i32 = 6201;
const C_NEW: i32 = 6202;
const C_DELETE: i32 = 6203;
const C_LISTEN: i32 = 6204;
const C_UP: i32 = 6205;
const C_DOWN: i32 = 6206;
const C_OCT_UP: i32 = 6207;
const C_OCT_DOWN: i32 = 6208;
const C_EARLIER: i32 = 6209;
const C_LATER: i32 = 6210;
const C_BAR_EARLIER: i32 = 6211;
const C_BAR_LATER: i32 = 6212;
const C_SHORTER: i32 = 6213;
const C_LONGER: i32 = 6214;
const C_LOUDER: i32 = 6215;
const C_SOFTER: i32 = 6216;
const C_ALL: i32 = 6217;
const C_UNDO: i32 = 6218;
const C_PLAY: i32 = 6219;

fn op_of(cmd: i32) -> Option<Op> {
    Some(match cmd {
        C_UP => Op::Pitch(1),
        C_DOWN => Op::Pitch(-1),
        C_OCT_UP => Op::Pitch(12),
        C_OCT_DOWN => Op::Pitch(-12),
        C_EARLIER => Op::Move(-1),
        C_LATER => Op::Move(1),
        C_BAR_EARLIER => Op::MoveBars(-1),
        C_BAR_LATER => Op::MoveBars(1),
        C_SHORTER => Op::Length(-1),
        C_LONGER => Op::Length(1),
        C_LOUDER => Op::Velocity(10),
        C_SOFTER => Op::Velocity(-10),
        _ => return None,
    })
}

/// Taste (mit Strg, Umschalt, Alt) → Befehl
fn command_of(key: i32, ctrl: bool, shift: bool, alt: bool) -> Option<i32> {
    Some(match (key, ctrl, shift, alt) {
        (WXK_UP, true, false, false) => C_UP,
        (WXK_DOWN, true, false, false) => C_DOWN,
        (WXK_UP, true, true, false) => C_OCT_UP,
        (WXK_DOWN, true, true, false) => C_OCT_DOWN,
        (WXK_LEFT, true, false, false) => C_EARLIER,
        (WXK_RIGHT, true, false, false) => C_LATER,
        (WXK_LEFT, true, true, false) => C_BAR_EARLIER,
        (WXK_RIGHT, true, true, false) => C_BAR_LATER,
        (WXK_LEFT, false, false, true) => C_SHORTER,
        (WXK_RIGHT, false, false, true) => C_LONGER,
        (WXK_UP, false, false, true) => C_LOUDER,
        (WXK_DOWN, false, false, true) => C_SOFTER,
        (WXK_SPACE, false, false, false) => C_LISTEN,
        (WXK_DELETE, false, false, false) => C_DELETE,
        (WXK_INSERT, false, false, false) => C_NEW,
        (k, true, false, false) if k == 'A' as i32 => C_ALL,
        (k, true, false, false) if k == 'Z' as i32 => C_UNDO,
        _ => return None,
    })
}

/// Formular für eine Note (Bearbeiten und Neu)
fn note_form(parent: &Dialog, title: &str, n: Note, bars: &Bars, ppq: u64, drum_at: Rc<dyn Fn(u8) -> bool>) -> Option<Note> {
    let dlg = dialog(parent, title);
    let dip = |v: i32| dlg.from_dip_int(v);
    let label = |text: &str| StaticText::builder(&dlg).with_label(text).build();
    let (b0, beat0, off0) = bars.split(n.tick);
    let bar_l = label(t("&Takt:"));
    let bar = spin(&dlg, 1, 99_999, b0 as i32);
    let beat_l = label(t("&Schlag:"));
    let beat = spin(&dlg, 1, 64, beat0 as i32);
    let off_l = label(t("Ti&cks nach dem Schlag:"));
    let off = spin(&dlg, 0, (ppq * 4) as i32, off0 as i32);
    let pitch_l = label(t("Ton&höhe:"));
    let pitch = Choice::builder(&dlg).build();
    let len_l = label(t("&Länge:"));
    // Passt die Länge auf keinen Notenwert, steht sie als erster Eintrag zur Wahl
    let exact = (0..LENGTHS.len()).find(|&i| len_ticks(i, ppq) == n.len);
    let mut len_items: Vec<String> = Vec::new();
    if exact.is_none() {
        len_items.push(tf!("{} Ticks (wie bisher)", n.len));
    }
    len_items.extend(LENGTHS.iter().map(|&(l, _, _)| t(l).to_string()));
    let len = Choice::builder(&dlg).with_choices(len_items).build();
    len.set_selection(exact.map_or(0, |i| i as u32));
    let vel_l = label(t("A&nschlag:"));
    let vel = spin(&dlg, 1, 127, n.vel as i32);
    let ch_l = label(t("&Kanal:"));
    let ch = spin(&dlg, 1, 16, n.ch as i32 + 1);
    // Beschriftung und Feld paarweise (so liest der Bildschirmleser die Beschriftung zum Feld)
    let grid = FlexGridSizer::builder(0, 2).with_hgap(dip(8)).with_vgap(dip(6)).build();
    grid.add_growable_col(1, 1);
    macro_rules! row {
        ($l:expr, $w:expr) => {
            grid.add(&$l, 0, SizerFlag::AlignCenterVertical, 0);
            grid.add(&$w, 1, SizerFlag::Expand, 0);
        };
    }
    row!(bar_l, bar);
    row!(beat_l, beat);
    row!(off_l, off);
    row!(pitch_l, pitch);
    row!(len_l, len);
    row!(vel_l, vel);
    row!(ch_l, ch);
    let shown: Rc<Cell<Option<bool>>> = Rc::default();
    let fill = {
        let shown = shown.clone();
        move |keep: u8| {
            let drum = drum_at((ch.value() - 1).clamp(0, 15) as u8);
            if shown.replace(Some(drum)) == Some(drum) {
                return;
            }
            let cur = pitch.get_selection().map_or(keep, |i| i.min(127) as u8);
            pitch.clear();
            for k in 0..128u8 {
                pitch.append(&pitch_label(k, drum));
            }
            pitch.set_selection(cur as u32);
        }
    };
    fill(n.key);
    {
        let fill = fill.clone();
        ch.on_value_changed(move |_| fill(60));
    }
    let root = BoxSizer::builder(Orientation::Vertical).build();
    root.add_sizer(&grid, 0, SizerFlag::Expand | SizerFlag::All, dip(10));
    root.add_sizer(&button_row(dlg, Some("OK"), t("Abbrechen")), 0, SizerFlag::Expand | SizerFlag::Left | SizerFlag::Right | SizerFlag::Bottom, dip(10));
    finish(dlg, root);
    pitch.set_focus();
    let ok = dlg.show_modal() == ID_OK;
    let result = ok.then(|| {
        let tick = bars.join(bar.value().max(1) as u64, beat.value().max(1) as u64, off.value().max(0) as u64);
        let sel = len.get_selection().unwrap_or(0) as usize;
        let len_t = match (exact, sel) {
            (None, 0) => n.len.max(1),
            (None, s) => len_ticks(s - 1, ppq),
            (Some(_), s) => len_ticks(s, ppq),
        };
        Note {
            tick,
            len: len_t,
            ch: (ch.value() - 1).clamp(0, 15) as u8,
            key: pitch.get_selection().unwrap_or(60).min(127) as u8,
            vel: vel.value().clamp(1, 127) as u8,
        }
    });
    dlg.destroy();
    result
}

pub(super) fn note_list_dialog(rc: &AppRc, frame: Frame) {
    with(rc, |a| a.finish_recording());
    let info = rc.try_borrow().ok().and_then(|a| {
        let t = a.selected_track()?;
        let song = a.song.as_ref()?;
        let tr = song.tracks.get(t)?;
        let has_midi = tr.events.iter().any(|e| matches!(e.data, EvData::Midi(..)));
        let conductor = song.format == 1 && t == 0 && !has_midi;
        Some((t, a.track_label(t), conductor, a.s.step_len, a.timeline.clone()?, a.shared.clone(), a.ports.clone(), song.ppq().max(1) as u64))
    });
    let Some((track, label, conductor, grid0, tl, shared, ports, ppq)) = info else {
        with(rc, |a| a.message(t("Zuerst eine Datei laden und eine Spur auswählen."), true));
        return;
    };
    if conductor {
        with(rc, |a| a.message(t("Die Taktspur enthält keine Noten. Bitte eine andere Spur wählen (Strg+I legt beim Eingeben eine neue an)."), true));
        return;
    }
    let drum_at: Rc<dyn Fn(u8) -> bool> = {
        let tl = tl.clone();
        Rc::new(move |ch: u8| ch == 9 || tl.parts.at(ch, 0).drum)
    };

    let dlg = dialog(&frame, &tf!("Notenliste – {}", label));
    let dip = |v: i32| dlg.from_dip_int(v);
    let hint = StaticText::builder(&dlg)
        .with_label(t("Pfeiltasten wählen eine Note, mit Umschalt mehrere. Strg+Pfeil hoch/runter: Halbton (mit Umschalt Oktave). Strg+Pfeil links/rechts: um das Raster verschieben (mit Umschalt um einen Takt). Alt+Pfeil links/rechts: kürzer/länger, Alt+Pfeil hoch/runter: Anschlag. Leertaste: anhören, Eingabetaste: bearbeiten, Einfg: neue Note, Entf: löschen, Strg+Z: zurücknehmen. Alles auch im Kontextmenü."))
        .build();
    hint.wrap(dip(640));
    let list_label = StaticText::builder(&dlg).with_label(t("&Noten:")).build();
    let list = ListCtrl::builder(&dlg).with_style(ListCtrlStyle::Report | ListCtrlStyle::Virtual).build();
    for (k, (name, w)) in [(tl!("Position"), 190), (tl!("Tonhöhe"), 150), (tl!("Länge"), 150), (tl!("Anschlag"), 80), (tl!("Kanal"), 60)].into_iter().enumerate() {
        list.insert_column(k as i64, t(name), ListColumnFormat::Left, dip(w));
    }
    list.set_min_size(Size::new(dip(660), dip(360)));
    list.set_accessibility_label(t("Noten"));
    let grid_l = StaticText::builder(&dlg).with_label(t("&Raster:")).build();
    let grid = Choice::builder(&dlg).with_choices(LENGTHS.iter().map(|&(l, _, _)| t(l).to_string()).collect()).build();
    grid.set_selection(grid0.min(LENGTHS.len() as u32 - 1));
    let mk = |l: &str| Button::builder(&dlg).with_label(l).build();
    let b_edit = mk(t("&Bearbeiten …"));
    let b_new = mk(t("N&eu …"));
    let b_del = mk(t("&Löschen"));
    let b_listen = mk(t("An&hören"));
    let b_play = mk(t("Ab hier abs&pielen"));
    let b_close = Button::builder(&dlg).with_id(ID_CANCEL).with_label(t("Schl&ießen")).build();
    b_close.on_click(move |_| dlg.end_modal(ID_CANCEL));

    let root = BoxSizer::builder(Orientation::Vertical).build();
    root.add(&hint, 0, SizerFlag::Expand | SizerFlag::All, dip(10));
    root.add(&list_label, 0, SizerFlag::Left | SizerFlag::Right, dip(10));
    root.add(&list, 1, SizerFlag::Expand | SizerFlag::All, dip(10));
    let gr = BoxSizer::builder(Orientation::Horizontal).build();
    gr.add(&grid_l, 0, SizerFlag::AlignCenterVertical | SizerFlag::Right, dip(8));
    gr.add(&grid, 0, SizerFlag::AlignCenterVertical, 0);
    root.add_sizer(&gr, 0, SizerFlag::Left | SizerFlag::Right | SizerFlag::Bottom, dip(10));
    let br = BoxSizer::builder(Orientation::Horizontal).build();
    for b in [b_edit, b_new, b_del, b_listen, b_play] {
        br.add(&b, 0, SizerFlag::Right, dip(6));
    }
    br.add_stretch_spacer(1);
    br.add(&b_close, 0, SizerFlag::AlignCenterVertical, 0);
    root.add_sizer(&br, 0, SizerFlag::Expand | SizerFlag::Left | SizerFlag::Right | SizerFlag::Bottom, dip(10));
    finish(dlg, root);

    // Zeilen: Noten der Spur und ihre Spaltentexte
    type Rows = Vec<(Note, [String; 5])>;
    let rows: Rc<RefCell<Rows>> = Rc::default();
    {
        let rows = rows.clone();
        list.set_virtual_text_callback(move |item, col| rows.borrow().get(item as usize).and_then(|(_, c)| c.get(col as usize).cloned()).unwrap_or_default());
    }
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
    let selected = {
        let rows = rows.clone();
        move || selected_rows().into_iter().filter_map(|r| rows.borrow().get(r).map(|x| x.0)).collect::<Vec<Note>>()
    };
    // Neu einlesen; danach `sel` auswählen (sonst Zeile `fallback`)
    type FillFn = Rc<dyn Fn(&[Note], usize)>;
    let fill: FillFn = {
        let (rows, h, drum_at) = (rows.clone(), rc.clone(), drum_at.clone());
        Rc::new(move |sel: &[Note], fallback: usize| {
            let new: Rows = h
                .try_borrow()
                .ok()
                .and_then(|a| {
                    let song = a.song.as_ref()?;
                    let bars = Bars::new(song);
                    let tr = song.tracks.get(track)?;
                    Some(
                        notes_of(tr)
                            .into_iter()
                            .map(|(n, _, _)| {
                                let cells = [bars.text(n.tick), pitch_label(n.key, drum_at(n.ch)), length_text(n.len, ppq), n.vel.to_string(), (n.ch + 1).to_string()];
                                (n, cells)
                            })
                            .collect(),
                    )
                })
                .unwrap_or_default();
            for r in selected_rows() {
                list.set_item_state(r as i64, ListItemState::None, ListItemState::Selected);
            }
            let n = new.len();
            let mut want: Vec<usize> = Vec::new();
            let mut taken = vec![false; n];
            for s in sel {
                if let Some(i) = (0..n).find(|&i| !taken[i] && new[i].0 == *s) {
                    taken[i] = true;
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

    // Vorhören: Noten kurz anspielen (nicht aufgenommen, höchstens ein Akkord aus acht Tönen);
    // die Enden schickt der Zeitgeber
    type Pending = Option<(Instant, Vec<[u8; 3]>)>;
    let preview_off: Rc<RefCell<Pending>> = Rc::default();
    let stop_preview = {
        let (shared, ports, preview_off) = (shared.clone(), ports.clone(), preview_off.clone());
        move || {
            let pending = preview_off.borrow_mut().take();
            for m in pending.map(|p| p.1).unwrap_or_default() {
                inst_preview(&shared, &ports, &m);
            }
        }
    };
    let preview = {
        let (shared, ports, preview_off, stop_preview, tl) = (shared.clone(), ports.clone(), preview_off.clone(), stop_preview.clone(), tl.clone());
        move |notes: &[Note]| {
            stop_preview();
            let notes = &notes[..notes.len().min(8)];
            for n in notes {
                inst_preview(&shared, &ports, &[0x90 | n.ch, n.key, n.vel]);
            }
            let longest = notes.iter().map(|n| tl.tick_to_secs(n.tick + n.len) - tl.tick_to_secs(n.tick)).fold(0.0, f64::max);
            let ms = (longest * 1000.0).clamp(250.0, 1500.0) as u64;
            *preview_off.borrow_mut() = Some((Instant::now() + Duration::from_millis(ms), notes.iter().map(|n| [0x80 | n.ch, n.key, 0]).collect()));
        }
    };
    let timer = Timer::new(&dlg);
    {
        let (preview_off, stop_preview) = (preview_off.clone(), stop_preview.clone());
        timer.on_tick(move |_| {
            let due = preview_off.borrow().as_ref().is_some_and(|(at, _)| Instant::now() >= *at);
            if due {
                stop_preview();
            }
        });
    }
    timer.start(30, false);

    let describe = {
        let drum_at = drum_at.clone();
        move |n: &Note, bars: &Bars| tf!("{}, {}", pitch_name(n.key, drum_at(n.ch)), bars.text(n.tick))
    };
    let grid_ticks = move || len_ticks(grid.get_selection().unwrap_or(9) as usize, ppq);

    // Alle Befehle an einer Stelle (Tastatur, Kontextmenü, Knöpfe)
    let run: Rc<dyn Fn(i32)> = {
        let (h, rows, fill, preview, describe, drum_at) = (rc.clone(), rows.clone(), fill.clone(), preview.clone(), describe.clone(), drum_at.clone());
        Rc::new(move |cmd: i32| {
            let sel = selected();
            let focus_row = selected_rows().first().copied().unwrap_or(0);
            let Some(bars) = bars_now() else { return };
            if let Some(op) = op_of(cmd) {
                if sel.is_empty() {
                    announce_in(&dlg, t("Keine Note ausgewählt."));
                    return;
                }
                let grid_t = grid_ticks();
                let changed: Vec<Note> = sel.iter().map(|&n| apply_op(n, op, grid_t, &bars)).collect();
                if changed == sel {
                    announce_in(&dlg, t("Geht nicht weiter."));
                    return;
                }
                let mut new = Vec::new();
                with(&h, |a| {
                    a.apply_edit(if sel.len() == 1 { t("Note geändert") } else { t("Noten geändert") }, |s| {
                        if let Some(tr) = s.tracks.get_mut(track) {
                            new = change_notes(tr, &sel, |n| apply_op(n, op, grid_t, &bars));
                        }
                    });
                });
                fill(&new, focus_row);
                let Some(first) = new.first().copied() else { return };
                let what = match op {
                    Op::Pitch(_) => pitch_name(first.key, drum_at(first.ch)),
                    Op::Move(_) | Op::MoveBars(_) => bars.text(first.tick),
                    Op::Length(_) => length_text(first.len, ppq),
                    Op::Velocity(_) => tf!("Anschlag {}", first.vel),
                };
                if matches!(op, Op::Pitch(_)) {
                    preview(&new);
                }
                announce_in(&dlg, &if new.len() == 1 { what } else { tf!("{} Noten: {}", new.len(), what) });
                return;
            }
            match cmd {
                C_LISTEN => {
                    if sel.is_empty() {
                        announce_in(&dlg, t("Keine Note ausgewählt."));
                    } else {
                        preview(&sel);
                    }
                }
                C_DELETE => {
                    if sel.is_empty() {
                        announce_in(&dlg, t("Keine Note ausgewählt."));
                        return;
                    }
                    let mut count = 0;
                    with(&h, |a| {
                        a.apply_edit(t("Noten gelöscht"), |s| {
                            if let Some(tr) = s.tracks.get_mut(track) {
                                count = delete_notes(tr, &sel);
                            }
                        });
                    });
                    fill(&[], focus_row);
                    announce_in(&dlg, &if count == 1 { tf!("{} gelöscht", describe(&sel[0], &bars)) } else { tf!("{} Noten gelöscht", count) });
                }
                C_EDIT | C_NEW => {
                    let edit = cmd == C_EDIT;
                    let base = sel.first().copied();
                    if edit && base.is_none() {
                        announce_in(&dlg, t("Keine Note ausgewählt."));
                        return;
                    }
                    let start = match base {
                        Some(n) if edit => n,
                        Some(n) => Note { tick: n.tick + n.len, len: grid_ticks(), ..n },
                        None => {
                            let ch = h
                                .try_borrow()
                                .ok()
                                .and_then(|a| {
                                    a.song.as_ref()?.tracks.get(track)?.events.iter().find_map(|e| match &e.data {
                                        EvData::Midi(d, _) => Some(d[0] & 0x0F),
                                        _ => None,
                                    })
                                })
                                .unwrap_or(0);
                            Note { tick: 0, len: grid_ticks(), ch, key: if drum_at(ch) { 36 } else { 60 }, vel: 100 }
                        }
                    };
                    let title = if edit { t("Note bearbeiten") } else { t("Neue Note") };
                    let Some(n) = note_form(&dlg, title, start, &bars, ppq, drum_at.clone()) else {
                        list.set_focus();
                        return;
                    };
                    let mut new = Vec::new();
                    with(&h, |a| {
                        a.apply_edit(if edit { t("Note geändert") } else { t("Note eingefügt") }, |s| {
                            if let Some(tr) = s.tracks.get_mut(track) {
                                if edit {
                                    new = change_notes(tr, &[start], |_| n);
                                } else {
                                    put_notes(tr, n.tick, n.len.max(1), &[(n.ch, n.key, n.vel)]);
                                    new = vec![Note { len: n.len.max(1), ..n }];
                                }
                            }
                        });
                    });
                    fill(&new, focus_row);
                    list.set_focus();
                    let bars = bars_now().unwrap_or(bars);
                    announce_in(&dlg, &if edit { tf!("Geändert: {}", describe(&n, &bars)) } else { tf!("{} eingefügt", describe(&n, &bars)) });
                }
                C_ALL => {
                    let n = rows.borrow().len();
                    for r in 0..n {
                        list.set_item_state(r as i64, ListItemState::Selected, ListItemState::Selected);
                    }
                    if n > 0 {
                        announce_in(&dlg, &tf!("{} Noten ausgewählt", n));
                    }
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
                    let tick = sel.first().map_or(0, |n| n.tick);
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
    let rows_empty = {
        let rows = rows.clone();
        move || rows.borrow().is_empty()
    };
    // Tastatur der Liste: eigene Behandlung, weil auch Alt-Kombinationen gebraucht werden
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
            if (C_EDIT..=C_PLAY).contains(&id) {
                e.skip(false);
                run(id);
            } else {
                e.skip(true);
            }
        });
    }
    list.bind_internal(EventType::CONTEXT_MENU, move |_| {
        let mut menu = Menu::builder().build();
        let add = |m: &Menu, id: i32, label: &'static str| {
            let _ = m.append(id, t(label), "", ItemKind::Normal);
        };
        add(&menu, C_EDIT, tl!("&Bearbeiten …\tEnter"));
        add(&menu, C_NEW, tl!("&Neue Note …\tIns"));
        add(&menu, C_DELETE, tl!("&Löschen\tDel"));
        add(&menu, C_LISTEN, tl!("&Anhören\tSpace"));
        menu.append_separator();
        add(&menu, C_UP, tl!("&Halbton höher\tCtrl+Up"));
        add(&menu, C_DOWN, tl!("Halbton &tiefer\tCtrl+Down"));
        add(&menu, C_OCT_UP, tl!("&Oktave höher\tCtrl+Shift+Up"));
        add(&menu, C_OCT_DOWN, tl!("Okta&ve tiefer\tCtrl+Shift+Down"));
        menu.append_separator();
        add(&menu, C_EARLIER, tl!("&Früher\tCtrl+Left"));
        add(&menu, C_LATER, tl!("&Später\tCtrl+Right"));
        add(&menu, C_BAR_EARLIER, tl!("Einen Ta&kt früher\tCtrl+Shift+Left"));
        add(&menu, C_BAR_LATER, tl!("Einen Takt sp&äter\tCtrl+Shift+Right"));
        menu.append_separator();
        add(&menu, C_SHORTER, tl!("Kür&zer\tAlt+Left"));
        add(&menu, C_LONGER, tl!("Län&ger\tAlt+Right"));
        add(&menu, C_LOUDER, tl!("La&uter\tAlt+Up"));
        add(&menu, C_SOFTER, tl!("Le&iser\tAlt+Down"));
        menu.append_separator();
        add(&menu, C_ALL, tl!("Alles aus&wählen\tCtrl+A"));
        add(&menu, C_UNDO, tl!("&Rückgängig\tCtrl+Z"));
        list.popup_menu(&mut menu, None);
    });
    for (b, cmd) in [(b_edit, C_EDIT), (b_new, C_NEW), (b_del, C_DELETE), (b_listen, C_LISTEN), (b_play, C_PLAY)] {
        let run = run.clone();
        b.on_click(move |_| {
            run(cmd);
            list.set_focus();
        });
    }

    list.set_focus();
    if rows_empty() {
        announce_in(&dlg, t("Keine Noten in dieser Spur. Einfg fügt eine ein."));
    }
    dlg.show_modal();
    timer.stop();
    stop_preview();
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
    use crate::midifile::TEvent;

    fn ev(tick: u64, d: [u8; 3]) -> TEvent {
        TEvent { tick, data: EvData::Midi(d, 2) }
    }

    fn track() -> Track {
        Track {
            events: vec![
                TEvent { tick: 0, data: EvData::Meta(3, b"Piano".to_vec().into()) },
                ev(0, [0xC0, 0, 0]),
                ev(0, [0x90, 64, 100]),
                ev(0, [0x90, 60, 90]),
                ev(480, [0x80, 60, 0]),
                ev(480, [0x80, 64, 0]),
                ev(480, [0x90, 67, 80]),
                ev(1440, [0x80, 67, 0]),
                TEvent { tick: 1440, data: EvData::Meta(0x2F, Vec::new().into()) },
            ],
        }
    }

    fn notes(tr: &Track) -> Vec<Note> {
        notes_of(tr).into_iter().map(|x| x.0).collect()
    }

    #[test]
    fn notes_are_listed_by_position_and_pitch() {
        let n = notes(&track());
        assert_eq!(
            n,
            vec![
                Note { tick: 0, len: 480, ch: 0, key: 60, vel: 90 },
                Note { tick: 0, len: 480, ch: 0, key: 64, vel: 100 },
                Note { tick: 480, len: 960, ch: 0, key: 67, vel: 80 },
            ]
        );
        assert_eq!(length_text(480, 480), t("Viertel"));
        assert_eq!(length_text(960, 480), t("Halbe"));
        assert_eq!(length_text(500, 480), tf!("{} Ticks", 500));
    }

    #[test]
    fn selected_notes_change_together() {
        let bars = Bars::from_sigs(&[(0, 4, 4)], 480);
        let mut tr = track();
        let sel = notes(&tr)[..2].to_vec();
        // Akkord einen Halbton höher, dann um ein Sechzehntel-Raster (120) später
        let new = change_notes(&mut tr, &sel, |n| apply_op(n, Op::Pitch(1), 120, &bars));
        assert_eq!(new.iter().map(|n| n.key).collect::<Vec<_>>(), vec![61, 65]);
        let new = change_notes(&mut tr, &new, |n| apply_op(n, Op::Move(1), 120, &bars));
        assert!(new.iter().all(|n| n.tick == 120 && n.len == 480));
        let all = notes(&tr);
        assert_eq!(all.len(), 3);
        assert_eq!(all[0], Note { tick: 120, len: 480, ch: 0, key: 61, vel: 90 });
        // Die übrige Note bleibt, das Programm und der Name auch
        assert_eq!(all[2], Note { tick: 480, len: 960, ch: 0, key: 67, vel: 80 });
        assert!(matches!(tr.events[0].data, EvData::Meta(3, _)));
        assert!(tr.events.iter().any(|e| matches!(e.data, EvData::Midi([0xC0, 0, 0], _))));
        // Spurende hinter der letzten Note
        assert!(matches!(tr.events.last().map(|e| (e.tick, &e.data)), Some((1440, EvData::Meta(0x2F, _)))));
    }

    #[test]
    fn limits_length_bars_and_velocity() {
        let bars = Bars::from_sigs(&[(0, 4, 4)], 480);
        let n = Note { tick: 100, len: 120, ch: 0, key: 127, vel: 120 };
        assert_eq!(apply_op(n, Op::Pitch(1), 120, &bars).key, 127);
        assert_eq!(apply_op(n, Op::Move(-1), 120, &bars).tick, 0);
        assert_eq!(apply_op(n, Op::Length(-1), 120, &bars).len, 1);
        assert_eq!(apply_op(n, Op::Length(2), 120, &bars).len, 360);
        assert_eq!(apply_op(n, Op::Velocity(10), 120, &bars).vel, 127);
        assert_eq!(apply_op(n, Op::MoveBars(1), 120, &bars).tick, 1920 + 100);
        assert_eq!(apply_op(n, Op::MoveBars(-1), 120, &bars).tick, 100);
        let mut tr = track();
        let sel = vec![notes(&tr)[2]];
        assert_eq!(delete_notes(&mut tr, &sel), 1);
        assert_eq!(notes(&tr).len(), 2);
        assert_eq!(delete_notes(&mut tr, &sel), 0, "schon gelöscht");
    }

    #[test]
    fn keys_map_to_commands() {
        assert_eq!(command_of(WXK_UP, true, false, false), Some(C_UP));
        assert_eq!(command_of(WXK_UP, true, true, false), Some(C_OCT_UP));
        assert_eq!(command_of(WXK_LEFT, false, false, true), Some(C_SHORTER));
        assert_eq!(command_of(WXK_UP, false, false, false), None, "Pfeile allein wählen aus");
        assert_eq!(command_of(WXK_DOWN, false, true, false), None, "Umschalt+Pfeil erweitert die Auswahl");
        assert_eq!(command_of('A' as i32, true, false, false), Some(C_ALL));
        assert_eq!(op_of(C_LOUDER), Some(Op::Velocity(10)));
        assert_eq!(op_of(C_EDIT), None);
    }
}
