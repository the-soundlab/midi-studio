//! Noten von Hand eingeben (Track-Editor, Strg+I).
//!
//! Note für Note: Position (Takt, Schlag, Ticks), Tonhöhe, Länge als Notenwert, Anschlag und
//! Kanal wählen und „Einfügen“ drücken; die Position rückt um die Länge weiter. Schneller geht
//! es mit der Klaviatur: In der Spielfläche des Dialogs (PC-Tastatur) oder auf dem MIDI-Keyboard
//! wird jede gespielte Taste eine Note der gewählten Länge, zusammen gespielte Tasten ein Akkord;
//! sind alle losgelassen, rückt die Position weiter.

use super::dialogs::{announce_in, dialog, finish, note_off_index, spin, time_sigs};
use super::*;
use crate::engine::inst_preview;
use crate::gm;
use crate::midifile::{encode_text, note_name, EvData, Song, TEvent, Track};
use wxdragon::accessible::AccRole;
use std::cell::Cell;
use std::time::{Duration, Instant};

/// Notenwerte: Beschriftung und Länge in Vierteln (Zähler, Nenner)
pub(super) const LENGTHS: [(&str, u64, u64); 12] = [
    (tl!("Ganze"), 4, 1),
    (tl!("Punktierte Halbe"), 3, 1),
    (tl!("Halbe"), 2, 1),
    (tl!("Punktierte Viertel"), 3, 2),
    (tl!("Viertel"), 1, 1),
    (tl!("Vierteltriole"), 2, 3),
    (tl!("Punktierte Achtel"), 3, 4),
    (tl!("Achtel"), 1, 2),
    (tl!("Achteltriole"), 1, 3),
    (tl!("Sechzehntel"), 1, 4),
    (tl!("Sechzehnteltriole"), 1, 6),
    (tl!("Zweiunddreißigstel"), 1, 8),
];

pub(super) fn len_ticks(i: usize, ppq: u64) -> u64 {
    let (_, n, d) = LENGTHS[i.min(LENGTHS.len() - 1)];
    (ppq * n / d).max(1)
}

/// Takte und Schläge nach den Taktangaben der Datei (wie die Spalte „Takt“ der Ereignisliste)
#[derive(Clone, Debug)]
pub(super) struct Bars {
    segs: Vec<Seg>,
}

/// Abschnitt mit einer Taktart: erster Tick, Taktnummer dort, Ticks je Schlag, Schläge je Takt
#[derive(Clone, Copy, Debug)]
struct Seg {
    tick: u64,
    bar: u64,
    beat: u64,
    num: u64,
}

impl Bars {
    pub(super) fn new(song: &Song) -> Bars {
        Bars::from_sigs(&time_sigs(song), song.ppq() as u64)
    }

    pub(super) fn from_sigs(sigs: &[(u64, u32, u32)], ppq: u64) -> Bars {
        let ppq = ppq.max(1);
        let mut segs = vec![Seg { tick: 0, bar: 1, beat: ppq, num: 4 }];
        for &(st, n, d) in sigs {
            let last = *segs.last().expect("mindestens ein Abschnitt");
            let seg = Seg {
                tick: st,
                bar: last.bar + st.saturating_sub(last.tick).div_ceil((last.beat * last.num).max(1)),
                beat: (ppq * 4 / d.max(1) as u64).max(1),
                num: (n as u64).max(1),
            };
            if st <= last.tick {
                segs.pop();
            }
            segs.push(seg);
        }
        Bars { segs }
    }

    fn at_tick(&self, tick: u64) -> Seg {
        *self.segs.iter().rev().find(|s| s.tick <= tick).unwrap_or(&self.segs[0])
    }

    fn at_bar(&self, bar: u64) -> Seg {
        *self.segs.iter().rev().find(|s| s.bar <= bar).unwrap_or(&self.segs[0])
    }

    /// (Takt, Schlag ab 1, Ticks nach dem Schlag)
    pub(super) fn split(&self, tick: u64) -> (u64, u64, u64) {
        let s = self.at_tick(tick);
        let o = tick - s.tick;
        let bar_len = s.beat * s.num;
        (s.bar + o / bar_len, o % bar_len / s.beat + 1, o % s.beat)
    }

    pub(super) fn join(&self, bar: u64, beat: u64, off: u64) -> u64 {
        let bar = bar.max(1);
        let s = self.at_bar(bar);
        s.tick + (bar - s.bar) * s.beat * s.num + (beat.max(1) - 1) * s.beat + off
    }

    pub(super) fn text(&self, tick: u64) -> String {
        match self.split(tick) {
            (bar, beat, 0) => tf!("Takt {}, Schlag {}", bar, beat),
            (bar, beat, off) => tf!("Takt {}, Schlag {} plus {} Ticks", bar, beat, off),
        }
    }
}

pub(super) fn pitch_label(k: u8, drum: bool) -> String {
    match gm::drum_note(k).filter(|_| drum) {
        Some(n) => format!("{n} ({k})"),
        None => format!("{} ({k})", note_name(k)),
    }
}

pub(super) fn pitch_name(k: u8, drum: bool) -> String {
    gm::drum_note(k).filter(|_| drum).map(str::to_string).unwrap_or_else(|| note_name(k))
}

/// Fügt ein Ereignis zeitlich ein: Notenenden vor, alles andere hinter Ereignisse mit gleichem
/// Tick (so beendet ein neues Notenende keine vorhandene Note derselben Taste, die dort beginnt)
fn put(events: &mut Vec<TEvent>, ev: TEvent, before_same_tick: bool) {
    let is_end = |e: &TEvent| matches!(e.data, EvData::Meta(0x2F, _));
    let pos = events.partition_point(|e| !is_end(e) && (e.tick < ev.tick || (!before_same_tick && e.tick == ev.tick)));
    let tick = ev.tick;
    events.insert(pos, ev);
    match events.iter_mut().rev().find(|e| is_end(e)) {
        Some(end) => end.tick = end.tick.max(tick),
        None => events.push(TEvent { tick, data: EvData::Meta(0x2F, Vec::new().into()) }),
    }
}

/// Noten (Kanal, Taste, Anschlag) an `tick` mit Länge `len` in die Spur schreiben
pub(super) fn put_notes(tr: &mut Track, tick: u64, len: u64, notes: &[(u8, u8, u8)]) {
    for &(ch, k, v) in notes {
        put(&mut tr.events, TEvent { tick, data: EvData::Midi([0x90 | (ch & 0x0F), k & 0x7F, v.clamp(1, 127)], 2) }, false);
        put(&mut tr.events, TEvent { tick: tick + len, data: EvData::Midi([0x80 | (ch & 0x0F), k & 0x7F, 0], 2) }, true);
    }
}

/// Noten (Kanal, Taste), die an `tick` beginnen, samt Ende entfernen
fn remove_notes(tr: &mut Track, tick: u64, notes: &[(u8, u8)]) {
    for &(ch, k) in notes {
        let on = tr.events.iter().position(|e| e.tick == tick && matches!(&e.data, EvData::Midi(d, _) if d[0] == 0x90 | ch && d[1] == k && d[2] > 0));
        if let Some(i) = on {
            if let Some(j) = note_off_index(&tr.events, i) {
                tr.events.remove(j);
            }
            tr.events.remove(i);
        }
    }
}

/// Noten als (Kanal, Taste)
type Notes = Vec<(u8, u8)>;
/// Noten (Kanal, Taste, Anschlag) an einem Tick einfügen
type InsertFn = Rc<dyn Fn(u64, &[(u8, u8, u8)])>;

/// Zustand des Dialogs
struct Entry {
    /// Zielspur; `new_track`: sie entsteht erst beim ersten Einfügen (statt in die Taktspur)
    track: usize,
    new_track: bool,
    /// Am Anfang der Spur steht schon, wie der Kanal klingt (sonst beim ersten Einfügen)
    setup_done: bool,
    tick: u64,
    bars: Bars,
    ppq: u64,
    /// Gehaltene Tasten der Klaviatur (Kanal, gespielte Taste), Beginn des Akkords und seine Noten
    held: Vec<(u8, u8)>,
    chord_tick: u64,
    chord: Vec<(u8, u8)>,
    /// Zum Zurücknehmen: Position davor, Tick der Noten, Noten (leer = Pause)
    history: Vec<(u64, u64, Notes)>,
    count: usize,
    /// Ende einer vorgehörten Note
    preview_off: Option<(Instant, [u8; 3])>,
}

pub(super) fn note_entry_dialog(rc: &AppRc, frame: Frame) {
    with(rc, |a| a.finish_recording());
    let info = rc.try_borrow().ok().and_then(|a| {
        let t = a.selected_track()?;
        let song = a.song.as_ref()?;
        let tr = song.tracks.get(t)?;
        let first_ch = tr.events.iter().find_map(|e| match &e.data {
            EvData::Midi(d, _) => Some(d[0] & 0x0F),
            _ => None,
        });
        // In die Taktspur einer Typ-1-Datei kommen keine Noten: dafür entsteht eine neue Spur
        let new_track = first_ch.is_none() && song.format == 1 && t == 0;
        let target = if new_track { song.tracks.len() } else { t };
        let label = if new_track { tf!("Spur {}", target + 1) } else { a.track_label(t) };
        let is_off = |d: &[u8; 3]| d[0] & 0xF0 == 0x80 || (d[0] & 0xF0 == 0x90 && d[2] == 0);
        let end = tr.events.iter().filter(|e| matches!(&e.data, EvData::Midi(d, _) if is_off(d))).map(|e| e.tick).max().unwrap_or(0);
        let last_key = tr.events.iter().rev().find_map(|e| match &e.data {
            EvData::Midi(d, _) if d[0] & 0xF0 == 0x90 && d[2] > 0 => Some(d[1]),
            _ => None,
        });
        let entry = Entry {
            track: target,
            new_track,
            setup_done: first_ch.is_some(),
            tick: end,
            bars: Bars::new(song),
            ppq: song.ppq().max(1) as u64,
            held: Vec::new(),
            chord_tick: 0,
            chord: Vec::new(),
            history: Vec::new(),
            count: 0,
            preview_off: None,
        };
        let ch = first_ch.unwrap_or(a.s.channel);
        Some((entry, label, ch, last_key, a.timeline.clone()?, a.s.step_len, a.s.step_vel, a.shared.clone(), a.ports.clone()))
    });
    let Some((entry, label, ch0, last_key, tl, len0, vel0, shared, ports)) = info else {
        with(rc, |a| a.message(t("Zuerst eine Datei laden und eine Spur auswählen."), true));
        return;
    };
    let drum_at = move |ch: u8| ch == 9 || tl.parts.at(ch, 0).drum;

    let dlg = dialog(&frame, &tf!("Noten eingeben – {}", label));
    let dip = |v: i32| dlg.from_dip_int(v);
    let hint = StaticText::builder(&dlg)
        .with_label(t("Tonhöhe und Länge wählen, dann Eingabetaste (Einfügen); die Position rückt um die Länge weiter. In der Spielfläche fügt jede Taste der PC-Tastatur eine Note ein, ein MIDI-Keyboard spielt immer; zusammen gespielte Tasten werden ein Akkord. Strg+Z im Track-Editor nimmt Einfügungen zurück."))
        .build();
    hint.wrap(dip(460));
    let grid = FlexGridSizer::builder(0, 2).with_hgap(dip(8)).with_vgap(dip(6)).build();
    grid.add_growable_col(1, 1);
    let label_w = |text: &str| StaticText::builder(&dlg).with_label(text).build();
    let (b0, beat0, off0) = entry.bars.split(entry.tick);
    let bar_l = label_w(t("&Takt:"));
    let bar = spin(&dlg, 1, 99_999, b0 as i32);
    let beat_l = label_w(t("&Schlag:"));
    let beat = spin(&dlg, 1, 64, beat0 as i32);
    let off_l = label_w(t("Ti&cks nach dem Schlag:"));
    let off = spin(&dlg, 0, (entry.ppq * 4) as i32, off0 as i32);
    let pitch_l = label_w(t("Ton&höhe:"));
    let pitch = Choice::builder(&dlg).build();
    let len_l = label_w(t("&Länge:"));
    let len = Choice::builder(&dlg).with_choices(LENGTHS.iter().map(|&(l, _, _)| t(l).to_string()).collect()).build();
    len.set_selection(len0.min(LENGTHS.len() as u32 - 1));
    let vel_l = label_w(t("A&nschlag:"));
    let vel = spin(&dlg, 1, 127, vel0 as i32);
    let ch_l = label_w(t("&Kanal:"));
    let ch = spin(&dlg, 1, 16, ch0 as i32 + 1);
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
    let advance = CheckBox::builder(&dlg).with_label(t("Nach dem Einfügen &weiterrücken")).build();
    advance.set_value(true);
    let area_l = label_w(t("Spiel&fläche (PC-Tastatur; ein MIDI-Keyboard spielt immer):"));
    let area = Panel::builder(&dlg).build();
    area.set_can_focus(true);
    area.set_min_size(Size::new(dip(300), dip(40)));
    area.set_background_color(Colour::rgb(40, 44, 52));
    area.set_accessibility_label(t("Spielfläche"));
    area.set_accessibility_role(AccRole::Client);
    let mk = |l: &str| Button::builder(&dlg).with_label(l).build();
    let b_insert = mk(t("&Einfügen"));
    b_insert.set_default();
    let b_rest = mk(t("&Pause"));
    let b_back = mk(t("Letzte &zurücknehmen"));
    let b_play = mk(t("Ab Position a&bspielen"));
    let b_close = Button::builder(&dlg).with_id(ID_CANCEL).with_label(t("Schl&ießen")).build();
    b_close.on_click(move |_| dlg.end_modal(ID_CANCEL));

    let root = BoxSizer::builder(Orientation::Vertical).build();
    root.add(&hint, 0, SizerFlag::Expand | SizerFlag::All, dip(10));
    root.add_sizer(&grid, 0, SizerFlag::Expand | SizerFlag::Left | SizerFlag::Right, dip(10));
    root.add(&advance, 0, SizerFlag::All, dip(10));
    root.add(&area_l, 0, SizerFlag::Left | SizerFlag::Right, dip(10));
    root.add(&area, 0, SizerFlag::Expand | SizerFlag::All, dip(10));
    let br = BoxSizer::builder(Orientation::Horizontal).build();
    for b in [b_insert, b_rest, b_back, b_play] {
        br.add(&b, 0, SizerFlag::Right, dip(6));
    }
    br.add_stretch_spacer(1);
    br.add(&b_close, 0, SizerFlag::Right, 0);
    root.add_sizer(&br, 0, SizerFlag::Expand | SizerFlag::Left | SizerFlag::Right | SizerFlag::Bottom, dip(10));

    // Tonhöhen: Notennamen oder (Schlagzeug) GM-Namen
    let shown_drum: Rc<Cell<Option<bool>>> = Rc::default();
    let fill_pitches = {
        let shown_drum = shown_drum.clone();
        let drum_at = drum_at.clone();
        move |keep: u8| {
            let drum = drum_at((ch.value() - 1).clamp(0, 15) as u8);
            if shown_drum.replace(Some(drum)) == Some(drum) {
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
    fill_pitches(last_key.unwrap_or(if drum_at(ch0) { 36 } else { 60 }));
    finish(dlg, root);

    let st = Rc::new(RefCell::new(entry));
    let updating = Rc::new(Cell::new(false));
    let cur_len = move || len.get_selection().unwrap_or(4) as usize;
    let cur_ch = move || (ch.value() - 1).clamp(0, 15) as u8;
    let cur_drum = {
        let drum_at = drum_at.clone();
        move || drum_at(cur_ch())
    };
    // Position in die Felder schreiben (ohne die eigenen Änderungsereignisse auszuwerten)
    let show_pos = {
        let (st, updating) = (st.clone(), updating.clone());
        move || {
            let (b, bt, o) = st.borrow().bars.split(st.borrow().tick);
            updating.set(true);
            bar.set_value(b.min(99_999) as i32);
            beat.set_value(bt.min(64) as i32);
            off.set_value(o as i32);
            updating.set(false);
        }
    };
    for w in [bar, beat, off] {
        let (st, updating) = (st.clone(), updating.clone());
        w.on_value_changed(move |_| {
            if !updating.get() {
                let mut s = st.borrow_mut();
                s.tick = s.bars.join(bar.value().max(1) as u64, beat.value().max(1) as u64, off.value().max(0) as u64);
            }
        });
    }
    {
        let fill = fill_pitches.clone();
        ch.on_value_changed(move |_| fill(60));
    }
    // Vorhören: gewählte Tonhöhe kurz auf dem Kanal anspielen (nicht eingefügt, nicht aufgenommen)
    let preview = {
        let (st, shared, ports) = (st.clone(), shared.clone(), ports.clone());
        move |k: u8| {
            let c = cur_ch();
            let v = vel.value().clamp(1, 127) as u8;
            if let Some((_, off_msg)) = st.borrow_mut().preview_off.take() {
                inst_preview(&shared, &ports, &off_msg);
            }
            inst_preview(&shared, &ports, &[0x90 | c, k, v]);
            st.borrow_mut().preview_off = Some((Instant::now() + Duration::from_millis(350), [0x80 | c, k, 0]));
        }
    };
    {
        let preview = preview.clone();
        pitch.on_selection_changed(move |_| {
            if let Some(i) = pitch.get_selection() {
                preview(i.min(127) as u8);
            }
        });
    }

    // Noten einfügen; legt beim ersten Mal die Spur an bzw. schreibt den Klang des Kanals
    let do_insert: InsertFn = {
        let (h, st) = (rc.clone(), st.clone());
        Rc::new(move |tick: u64, notes: &[(u8, u8, u8)]| {
            let len_t = len_ticks(cur_len(), st.borrow().ppq);
            let (target, create, setup_done) = {
                let s = st.borrow();
                (s.track, s.new_track, s.setup_done)
            };
            with(&h, |a| {
                let mut setup: Vec<([u8; 3], u8)> = Vec::new();
                if !setup_done {
                    let mut chans: Vec<u8> = notes.iter().map(|n| n.0).collect();
                    chans.dedup();
                    for c in chans {
                        setup.extend(a.channel_setup(c).msgs);
                    }
                }
                let name = tf!("Spur {}", target + 1);
                a.apply_edit(t("Noten eingegeben"), |s| {
                    if create && s.tracks.len() == target {
                        s.tracks.push(Track {
                            events: vec![TEvent { tick: 0, data: EvData::Meta(3, encode_text(&name).into()) }, TEvent { tick: 0, data: EvData::Meta(0x2F, Vec::new().into()) }],
                        });
                    }
                    let Some(tr) = s.tracks.get_mut(target) else { return };
                    for &(d, n) in &setup {
                        put(&mut tr.events, TEvent { tick: 0, data: EvData::Midi(d, n) }, false);
                    }
                    put_notes(tr, tick, len_t, notes);
                });
                a.select_track(target);
            });
            let mut s = st.borrow_mut();
            s.new_track = false;
            s.setup_done = true;
            s.count += notes.len();
        })
    };
    let names = {
        let cur_drum = cur_drum.clone();
        move |notes: &[(u8, u8)]| notes.iter().map(|&(_, k)| pitch_name(k, cur_drum())).collect::<Vec<_>>().join(" ")
    };
    // Weiterrücken (wenn eingeschaltet) und ansagen
    let after = {
        let (st, show_pos, names) = (st.clone(), show_pos.clone(), names.clone());
        move |tick: u64, notes: Vec<(u8, u8)>| {
            let len_i = cur_len();
            let text = {
                let mut s = st.borrow_mut();
                let prev = s.tick;
                if advance.get_value() || notes.is_empty() {
                    s.tick = tick + len_ticks(len_i, s.ppq);
                }
                let text = if notes.is_empty() {
                    tf!("Pause, {}. Weiter: {}", t(LENGTHS[len_i].0), s.bars.text(s.tick))
                } else {
                    tf!("{}, {}. Weiter: {}", names(&notes), t(LENGTHS[len_i].0), s.bars.text(s.tick))
                };
                s.history.push((prev, tick, notes));
                text
            };
            show_pos();
            announce_in(&dlg, &text);
        }
    };
    {
        let (st, do_insert, after) = (st.clone(), do_insert.clone(), after.clone());
        b_insert.on_click(move |_| {
            let k = pitch.get_selection().unwrap_or(60).min(127) as u8;
            let note = (cur_ch(), k, vel.value().clamp(1, 127) as u8);
            let tick = st.borrow().tick;
            do_insert(tick, &[note]);
            after(tick, vec![(note.0, note.1)]);
        });
    }
    {
        let (st, after) = (st.clone(), after.clone());
        b_rest.on_click(move |_| {
            let tick = st.borrow().tick;
            after(tick, Vec::new());
        });
    }
    {
        let (h, st, show_pos, names) = (rc.clone(), st.clone(), show_pos.clone(), names.clone());
        b_back.on_click(move |_| {
            let last = st.borrow_mut().history.pop();
            let Some((prev, tick, notes)) = last else {
                announce_in(&dlg, t("Nichts zurückzunehmen."));
                return;
            };
            if !notes.is_empty() {
                let target = st.borrow().track;
                with(&h, |a| {
                    a.apply_edit(t("Noten entfernt"), |s| {
                        if let Some(tr) = s.tracks.get_mut(target) {
                            remove_notes(tr, tick, &notes);
                        }
                    });
                    a.select_track(target);
                });
                let mut s = st.borrow_mut();
                s.count = s.count.saturating_sub(notes.len());
            }
            st.borrow_mut().tick = prev;
            show_pos();
            let pos = st.borrow().bars.text(prev);
            announce_in(&dlg, &if notes.is_empty() { tf!("Pause entfernt. Weiter: {}", pos) } else { tf!("{} entfernt. Weiter: {}", names(&notes), pos) });
        });
    }
    {
        let (h, st) = (rc.clone(), st.clone());
        b_play.on_click(move |_| {
            let tick = st.borrow().tick;
            with(&h, |a| {
                if !lock(&a.shared).is_playing() {
                    if let Some(secs) = a.timeline.as_ref().map(|tl| tl.tick_to_secs(tick)) {
                        a.seek_to(secs);
                    }
                }
                a.play_pause();
            });
        });
    }
    // Spielfläche: Fokus gibt die PC-Tastatur frei (wie im Track-Editor)
    let old_hwnd2 = rc.try_borrow().map(|a| a.keys.borrow().play_hwnd2).unwrap_or(std::ptr::null_mut());
    with(rc, |a| a.keys.borrow_mut().play_hwnd2 = area.get_handle() as _);
    area.on_set_focus(move |e| {
        e.skip(true);
        frame.post_menu_command(ID_INST_SAY);
    });
    {
        let h = rc.clone();
        area.on_kill_focus(move |e| {
            with(&h, |a| a.keys.borrow_mut().release_all());
            e.skip(true);
        });
    }
    area.on_mouse_left_down(move |_| area.set_focus());

    // Gespielte Noten abholen (PC-Tastatur und MIDI-Keyboard laufen über das Instrument)
    lock(&shared).step_tap = Some(Vec::new());
    let timer = Timer::new(&dlg);
    {
        let (h, st, shared, ports, do_insert, after) = (rc.clone(), st.clone(), shared.clone(), ports.clone(), do_insert.clone(), after.clone());
        timer.on_tick(move |_| {
            let due = st.borrow().preview_off.filter(|(at, _)| Instant::now() >= *at);
            if let Some((_, m)) = due {
                st.borrow_mut().preview_off = None;
                inst_preview(&shared, &ports, &m);
            }
            let msgs = lock(&shared).step_tap.as_mut().map(std::mem::take).unwrap_or_default();
            for [s0, k, v] in msgs {
                let inst_ch = s0 & 0x0F;
                if s0 & 0xF0 == 0x90 && v > 0 {
                    let shift = rc_shift(&h, inst_ch);
                    let key = (k as i32 + shift).clamp(0, 127) as u8;
                    let c = cur_ch();
                    let tick = {
                        let mut s = st.borrow_mut();
                        if s.held.is_empty() {
                            s.chord_tick = s.tick;
                            s.chord.clear();
                        }
                        s.held.push((inst_ch, k));
                        s.chord.push((c, key));
                        s.chord_tick
                    };
                    do_insert(tick, &[(c, key, v)]);
                    updating_pitch(pitch, key);
                } else {
                    let done = {
                        let mut s = st.borrow_mut();
                        let before = s.held.len();
                        if let Some(i) = s.held.iter().position(|&x| x == (inst_ch, k)) {
                            s.held.remove(i);
                        }
                        (before > 0 && s.held.is_empty() && !s.chord.is_empty()).then(|| (s.chord_tick, std::mem::take(&mut s.chord)))
                    };
                    if let Some((tick, chord)) = done {
                        after(tick, chord);
                    }
                }
            }
        });
    }
    timer.start(30, false);
    pitch.set_focus();
    dlg.show_modal();
    timer.stop();
    let (count, len_sel, vel_sel) = (st.borrow().count, cur_len() as u32, vel.value().clamp(1, 127) as u8);
    let pending = st.borrow_mut().preview_off.take();
    {
        let mut e = lock(&shared);
        e.step_tap = None;
    }
    if let Some((_, m)) = pending {
        inst_preview(&shared, &ports, &m);
    }
    dlg.destroy();
    with(rc, |a| {
        a.keys.borrow_mut().release_all();
        a.keys.borrow_mut().play_hwnd2 = old_hwnd2;
        (a.s.step_len, a.s.step_vel) = (len_sel, vel_sel);
        a.mark_settings();
        if count > 0 {
            a.message(&if count == 1 { t("1 Note eingegeben. Strg+S speichert.").to_string() } else { tf!("{} Noten eingegeben. Strg+S speichert.", count) }, true);
        }
    });
}

/// Halbtöne, um die das Instrument auf Kanal `ch` höher klingt als die gespielte Taste
fn rc_shift(rc: &AppRc, ch: u8) -> i32 {
    rc.try_borrow().map(|a| a.played_shift(ch)).unwrap_or(0)
}

/// Zeigt die zuletzt gespielte Tonhöhe in der Auswahl (ohne sie erneut vorzuhören)
fn updating_pitch(pitch: Choice, key: u8) {
    pitch.set_selection(key as u32);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bars_follow_time_signatures() {
        // 4/4 ab 0, 3/4 ab Takt 3 (Tick 3840 bei 480 je Viertel), 6/8 ab Takt 5
        let bars = Bars::from_sigs(&[(0, 4, 4), (3840, 3, 4), (6720, 6, 8)], 480);
        assert_eq!(bars.split(0), (1, 1, 0));
        assert_eq!(bars.split(480 * 5 + 10), (2, 2, 10));
        assert_eq!(bars.split(3840 + 1440), (4, 1, 0));
        assert_eq!(bars.split(6720 + 240 * 7), (6, 2, 0));
        for tick in [0, 10, 2410, 3840, 5280, 6720, 8400, 9001] {
            let (b, bt, o) = bars.split(tick);
            assert_eq!(bars.join(b, bt, o), tick, "Tick {tick}");
        }
    }

    #[test]
    fn notes_are_put_without_cutting_existing_ones() {
        let ev = |tick, d: [u8; 3]| TEvent { tick, data: EvData::Midi(d, 2) };
        let mut tr = Track { events: vec![ev(480, [0x90, 60, 100]), ev(960, [0x80, 60, 0]), TEvent { tick: 960, data: EvData::Meta(0x2F, Vec::new().into()) }] };
        // Gleiche Taste endet genau dort, wo die vorhandene beginnt
        put_notes(&mut tr, 0, 480, &[(0, 60, 90)]);
        put_notes(&mut tr, 960, 240, &[(0, 64, 80), (0, 67, 80)]);
        let got: Vec<(u64, [u8; 3])> = tr.events.iter().filter_map(|e| if let EvData::Midi(d, _) = &e.data { Some((e.tick, *d)) } else { None }).collect();
        assert_eq!(
            got,
            [
                (0, [0x90, 60, 90]),
                (480, [0x80, 60, 0]),
                (480, [0x90, 60, 100]),
                (960, [0x80, 60, 0]),
                (960, [0x90, 64, 80]),
                (960, [0x90, 67, 80]),
                (1200, [0x80, 67, 0]),
                (1200, [0x80, 64, 0]),
            ]
        );
        assert!(matches!(tr.events.last().map(|e| (e.tick, &e.data)), Some((1200, EvData::Meta(0x2F, _)))));
        remove_notes(&mut tr, 960, &[(0, 64), (0, 67)]);
        remove_notes(&mut tr, 0, &[(0, 60)]);
        assert_eq!(tr.events.iter().filter(|e| matches!(e.data, EvData::Midi(..))).count(), 2);
        assert_eq!(len_ticks(4, 480), 480);
        assert_eq!(len_ticks(3, 480), 720);
        assert_eq!(len_ticks(10, 480), 80);
    }
}
