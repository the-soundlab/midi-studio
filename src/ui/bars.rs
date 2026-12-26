//! Takte kopieren, ausschneiden und einfügen, Takte löschen und leere Takte einfügen
//! (Track-Editor, Menü Bearbeiten). Die Logik steht in `arrange.rs`; hier nur die Dialoge.
//!
//! Vorgabe ist immer der Takt der Abspielstelle. Ein Ausschnitt aus einer Spur kommt beim
//! Einfügen in die gewählte Spur, einer aus mehreren Spuren wieder in dieselben Spuren.

use super::dialogs::{button_row, dialog, finish, spin};
use super::notes::Bars;
use super::*;
use crate::arrange::{self, Mode, Target};

/// Was die Dialoge über das Lied wissen
struct Ctx {
    bars: Bars,
    /// Takt der Abspielstelle
    cur: u64,
    /// Letzter Takt mit Inhalt
    last: u64,
    track: Option<usize>,
    track_label: String,
    /// Kanal der gewählten Spur (ihr erstes Kanalereignis)
    track_channel: Option<u8>,
    n_tracks: usize,
}

fn context(rc: &AppRc) -> Option<Ctx> {
    with(rc, |a| a.finish_recording());
    let a = rc.try_borrow().ok()?;
    let song = a.song.as_ref()?;
    let bars = Bars::new(song);
    let last = bars.split(arrange::song_end(song).saturating_sub(1)).0.max(1);
    let pos = lock(&a.shared).position();
    let cur = match (a.timeline.as_ref(), pos) {
        (Some(tl), Some((secs, _))) => bars.split(tl.secs_to_tick(secs)).0,
        _ => 1,
    };
    let track = a.selected_track();
    let track_channel = track.and_then(|t| song.tracks.get(t)).and_then(|tr| {
        tr.events.iter().find_map(|e| match &e.data {
            crate::midifile::EvData::Midi(d, _) => Some(d[0] & 0x0F),
            _ => None,
        })
    });
    Some(Ctx { cur: cur.clamp(1, last), last, track_label: track.map(|t| a.track_label(t)).unwrap_or_default(), track, track_channel, n_tracks: song.tracks.len(), bars })
}

fn no_song(rc: &AppRc) {
    with(rc, |a| a.message(t("Zuerst eine MIDI-Datei laden oder mit Strg+N eine neue anlegen."), true));
}

/// Formular: Hinweis, Zahlenfelder (Beschriftung, kleinster, größter, Vorgabewert) und eine
/// Auswahl; gibt die Werte und die gewählte Zeile zurück
fn form(frame: Frame, title: &str, note: &str, nums: &[(&str, i32, i32, i32)], choice: Option<(&str, Vec<String>, u32)>) -> Option<(Vec<i32>, u32)> {
    let dlg = dialog(&frame, title);
    let dip = |v: i32| dlg.from_dip_int(v);
    let root = BoxSizer::builder(Orientation::Vertical).build();
    if !note.is_empty() {
        let n = StaticText::builder(&dlg).with_label(note).build();
        n.wrap(dip(440));
        root.add(&n, 0, SizerFlag::Expand | SizerFlag::Left | SizerFlag::Right | SizerFlag::Top, dip(10));
    }
    let grid = FlexGridSizer::builder(0, 2).with_hgap(dip(8)).with_vgap(dip(6)).build();
    grid.add_growable_col(1, 1);
    let mut spins = Vec::new();
    for &(label, min, max, v) in nums {
        let l = StaticText::builder(&dlg).with_label(label).build();
        let s = spin(&dlg, min, max.max(min), v);
        grid.add(&l, 0, SizerFlag::AlignCenterVertical, 0);
        grid.add(&s, 1, SizerFlag::Expand, 0);
        spins.push(s);
    }
    let pick = choice.map(|(label, items, sel)| {
        let l = StaticText::builder(&dlg).with_label(label).build();
        let c = Choice::builder(&dlg).with_choices(items).build();
        c.set_selection(sel);
        grid.add(&l, 0, SizerFlag::AlignCenterVertical, 0);
        grid.add(&c, 1, SizerFlag::Expand, 0);
        c
    });
    root.add_sizer(&grid, 0, SizerFlag::Expand | SizerFlag::All, dip(10));
    root.add_sizer(&button_row(dlg, Some("OK"), t("Abbrechen")), 0, SizerFlag::Expand | SizerFlag::Left | SizerFlag::Right | SizerFlag::Bottom, dip(10));
    finish(dlg, root);
    if let Some(s) = spins.first() {
        s.set_focus();
    }
    let ok = dlg.show_modal() == ID_OK;
    let out = ok.then(|| (spins.iter().map(|s| s.value()).collect::<Vec<i32>>(), pick.and_then(|c| c.get_selection()).unwrap_or(0)));
    dlg.destroy();
    out
}

fn range_text(from: u64, to: u64) -> String {
    if from == to {
        tf!("Takt {}", from)
    } else {
        tf!("Takte {} bis {}", from, to)
    }
}

pub(super) fn notes_text(n: usize) -> String {
    if n == 1 {
        t("1 Note").to_string()
    } else {
        tf!("{} Noten", n)
    }
}

fn tracks_text(n: usize) -> String {
    if n == 1 {
        t("1 Spur").to_string()
    } else {
        tf!("{} Spuren", n)
    }
}

fn bars_text(n: u64) -> String {
    if n == 1 {
        t("1 Takt").to_string()
    } else {
        tf!("{} Takte", n)
    }
}

/// Von/bis aus zwei Feldern (vertauscht, wenn rückwärts eingegeben)
fn span(v: &[i32]) -> (u64, u64) {
    let (a, b) = (v[0].max(1) as u64, v[1].max(1) as u64);
    (a.min(b), a.max(b))
}

/// Kopieren (Strg+C) und Ausschneiden (Strg+X)
pub(super) fn copy_bars(rc: &AppRc, frame: Frame, cut: bool) {
    let Some(c) = context(rc) else { return no_song(rc) };
    let mut items = Vec::new();
    if c.track.is_some() {
        items.push(tf!("Gewählte Spur: {}", c.track_label));
    }
    items.push(t("Alle Spuren").to_string());
    let (last, cur) = (c.last as i32, c.cur as i32);
    let title = if cut { t("Takte ausschneiden") } else { t("Takte kopieren") };
    let Some((v, sel)) = form(frame, title, "", &[(t("&Von Takt:"), 1, last, cur), (t("&bis Takt:"), 1, last, cur)], Some((t("&Spuren:"), items, 0))) else { return };
    let (from, to) = span(&v);
    let tracks: Vec<usize> = match c.track {
        Some(t) if sel == 0 => vec![t],
        _ => (0..c.n_tracks).collect(),
    };
    let (a, b) = (c.bars.join(from, 1, 0), c.bars.join(to + 1, 1, 0));
    with(rc, |app| {
        let Some(song) = app.song.as_ref() else { return };
        let clip = arrange::copy(song, &tracks, a, b, to - from + 1);
        let (notes, n_tracks) = (notes_text(clip.notes()), tracks_text(clip.tracks.len()));
        app.clip = Some(clip);
        let range = range_text(from, to);
        if cut {
            app.apply_edit(t("Takte ausgeschnitten"), |s| {
                for &k in &tracks {
                    if let Some(tr) = s.tracks.get_mut(k) {
                        arrange::clear(tr, a, b);
                    }
                }
            });
            app.message(&tf!("{} ausgeschnitten: {}, {}. Strg+V fügt ein, Strg+Z nimmt es zurück.", range, notes, n_tracks), true);
        } else {
            app.message(&tf!("{} kopiert: {}, {}. Strg+V fügt ein.", range, notes, n_tracks), true);
        }
    });
}

/// Einfügen (Strg+V)
pub(super) fn paste_bars(rc: &AppRc, frame: Frame) {
    let Some(c) = context(rc) else { return no_song(rc) };
    let Some(clip) = rc.try_borrow().ok().and_then(|a| a.clip.clone()) else {
        with(rc, |a| a.message(t("Noch nichts kopiert: zuerst Takte kopieren (Strg+C) oder ausschneiden (Strg+X)."), true));
        return;
    };
    // Aus einer Spur in eine andere: auf deren Kanal und ohne die Einrichtung der Quelle
    let targets: Vec<Target> = match c.track {
        Some(t) if clip.tracks.len() == 1 => vec![Target { track: t, channel: c.track_channel.filter(|_| t != clip.tracks[0].0) }],
        _ => clip.tracks.iter().map(|x| Target::same(x.0)).collect(),
    };
    let target_text = if clip.tracks.len() == 1 && c.track.is_some() {
        tf!("Ziel: {}.", c.track_label)
    } else {
        let list: Vec<String> = targets.iter().map(|t| (t.track + 1).to_string()).collect();
        tf!("Ziel: dieselben Spuren wie beim Kopieren ({}).", list.join(", "))
    };
    let note = tf!("Im Zwischenspeicher: {}, {}. {}", bars_text(clip.bars), notes_text(clip.notes()), target_text);
    let modes = vec![
        t("Dazumischen (Vorhandenes bleibt)").to_string(),
        t("Ersetzen (Vorhandenes im Bereich weicht)").to_string(),
        t("Einfügen (alles dahinter rückt nach, in allen Spuren)").to_string(),
    ];
    let max_bar = c.last as i32 + 1;
    let Some((v, sel)) = form(frame, t("Takte einfügen"), &note, &[(t("&Ab Takt:"), 1, max_bar.max(9999), c.cur as i32), (t("&Wiederholungen:"), 1, 99, 1)], Some((t("A&rt:"), modes, 0))) else {
        return;
    };
    let (bar, times) = (v[0].max(1) as u64, v[1].clamp(1, 99) as u32);
    let mode = [Mode::Mix, Mode::Replace, Mode::Insert][(sel as usize).min(2)];
    let at = c.bars.join(bar, 1, 0);
    with(rc, |app| {
        let mut n = 0;
        app.apply_edit(t("Takte eingefügt"), |s| n = arrange::paste(s, &clip, &targets, at, times, mode));
        app.message(&tf!("{} eingefügt ab Takt {}: {}.", bars_text(clip.bars * times as u64), bar, notes_text(n)), true);
    });
}

/// Takte löschen, der Rest rückt nach
pub(super) fn delete_bars(rc: &AppRc, frame: Frame) {
    let Some(c) = context(rc) else { return no_song(rc) };
    let (last, cur) = (c.last as i32, c.cur as i32);
    let note = t("Löscht die Takte in allen Spuren; alles dahinter rückt nach vorn. Tempo- und Taktartwechsel aus dem Bereich gelten danach ab seinem Anfang.");
    let Some((v, _)) = form(frame, t("Takte löschen"), note, &[(t("&Von Takt:"), 1, last, cur), (t("&bis Takt:"), 1, last, cur)], None) else { return };
    let (from, to) = span(&v);
    let (a, b) = (c.bars.join(from, 1, 0), c.bars.join(to + 1, 1, 0));
    with(rc, |app| {
        let mut n = 0;
        app.apply_edit(t("Takte gelöscht"), |s| n = arrange::delete_range(s, a, b));
        app.message(&tf!("{} gelöscht ({}), der Rest ist nachgerückt.", range_text(from, to), notes_text(n)), true);
    });
}

/// Leere Takte einfügen, der Rest rückt nach hinten
pub(super) fn insert_bars(rc: &AppRc, frame: Frame) {
    let Some(c) = context(rc) else { return no_song(rc) };
    let note = t("Alles ab dem gewählten Takt rückt in allen Spuren nach hinten.");
    let Some((v, _)) = form(frame, t("Leere Takte einfügen"), note, &[(t("&Vor Takt:"), 1, c.last as i32 + 1, c.cur as i32), (t("&Anzahl:"), 1, 999, 1)], None) else {
        return;
    };
    let (bar, count) = (v[0].max(1) as u64, v[1].max(1) as u64);
    let at = c.bars.join(bar, 1, 0);
    let by = c.bars.join(bar + count, 1, 0) - at;
    with(rc, |app| {
        app.apply_edit(t("Leere Takte eingefügt"), |s| arrange::insert_space(s, at, by));
        app.message(&if count == 1 { tf!("1 leerer Takt vor Takt {} eingefügt.", bar) } else { tf!("{} leere Takte vor Takt {} eingefügt.", count, bar) }, true);
    });
}

/// A-B-Schleife über ganze Takte (Wiedergabe-Menü des Track-Editors): A an den Anfang des
/// ersten, B an das Ende des letzten Takts. Takte hinter dem Liedende sind erlaubt; dort läuft
/// das Lied nur bei der Aufnahme weiter.
pub(super) fn loop_bars(rc: &AppRc, frame: Frame) {
    let Some(c) = context(rc) else { return no_song(rc) };
    let Some((tl, cur_loop)) = rc.try_borrow().ok().and_then(|a| a.timeline.clone().map(|tl| (tl, lock(&a.shared).loop_range()))) else { return no_song(rc) };
    let (from, to) = match cur_loop.filter(|&(a, b)| b.is_finite() && b > a) {
        Some((a, b)) => (c.bars.split(tl.secs_to_tick(a)).0, c.bars.split(tl.secs_to_tick(b).saturating_sub(1)).0),
        None => (c.cur, c.cur),
    };
    let note = t("Punkt A kommt an den Anfang des ersten Takts, Punkt B an das Ende des letzten. Hinter dem Liedende läuft die Schleife nur bei der Aufnahme.");
    let nums = [(t("&Von Takt:"), 1, 9999, from as i32), (t("&bis Takt:"), 1, 9999, to as i32)];
    let Some((v, _)) = form(frame, t("Schleife über Takte"), note, &nums, None) else { return };
    let (from, to) = span(&v);
    let (a, b) = (tl.tick_to_secs(c.bars.join(from, 1, 0)), tl.tick_to_secs(c.bars.join(to + 1, 1, 0)));
    with(rc, |app| {
        lock(&app.shared).set_loop(Some((a, b)));
        app.seek_to(a);
        app.sync_pos_slider(false);
        app.announce(&tf!("A-B-Schleife über {}, von {} bis {}", range_text(from, to), speak_time(a), speak_time(b)));
    });
}
