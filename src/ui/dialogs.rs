//! Dialoge: SoundFont-Verwaltung, Einstellungen, Spur bearbeiten, Ereignisliste, Hilfe.

use super::*;
use crate::gm;
use crate::midifile::{self, describe, note_name, EvData, TEvent};
use crate::settings::SynthOptions;
use crate::synth::fontset::{FontSet, SoundFontEntry, MAX_FONTS};
use crate::vmssf;
use std::cell::Cell;
use std::collections::BTreeMap;

pub(super) fn dialog(frame: &dyn WxWidget, title: &str) -> Dialog {
    Dialog::builder(frame, title).with_style(DialogStyle::DefaultDialogStyle | DialogStyle::ResizeBorder).build()
}

/// OK/Abbrechen (oder nur Schließen) rechtsbündig
pub(super) fn button_row(dlg: Dialog, ok: Option<&str>, cancel: &str) -> BoxSizer {
    let row = BoxSizer::builder(Orientation::Horizontal).build();
    row.add_stretch_spacer(1);
    if let Some(label) = ok {
        let b = Button::builder(&dlg).with_id(ID_OK).with_label(label).build();
        b.set_default();
        b.on_click(move |_| dlg.end_modal(ID_OK));
        row.add(&b, 0, SizerFlag::Right, dlg.from_dip_int(6));
    }
    let c = Button::builder(&dlg).with_id(ID_CANCEL).with_label(cancel).build();
    c.on_click(move |_| dlg.end_modal(ID_CANCEL));
    row.add(&c, 0, SizerFlag::Right, 0);
    row
}

pub(super) fn finish(dlg: Dialog, root: BoxSizer) {
    dlg.set_sizer(root, true);
    dlg.fit();
    dlg.centre();
}

pub(super) fn spin(parent: &dyn WxWidget, min: i32, max: i32, v: i32) -> SpinCtrl {
    SpinCtrl::builder(parent).with_range(min, max).with_initial_value(v.clamp(min, max)).build()
}

/// Zweispaltiges Formular: Beschriftung und Feld paarweise, damit der Bildschirmleser sie zuordnet
pub(super) struct Form {
    pub dlg: Dialog,
    grid: FlexGridSizer,
}

impl Form {
    pub fn new(parent: &dyn WxWidget, title: &str) -> Form {
        let dlg = dialog(parent, title);
        let grid = FlexGridSizer::builder(0, 2).with_hgap(dlg.from_dip_int(8)).with_vgap(dlg.from_dip_int(6)).build();
        grid.add_growable_col(1, 1);
        Form { dlg, grid }
    }

    pub fn label(&self, text: &str) {
        let l = StaticText::builder(&self.dlg).with_label(text).build();
        self.grid.add(&l, 0, SizerFlag::AlignCenterVertical, 0);
    }

    /// Feld zur letzten Beschriftung
    pub fn field<W: WxWidget>(&self, w: &W) {
        self.grid.add(w, 1, SizerFlag::Expand, 0);
    }

    pub fn spin(&self, text: &str, min: i32, max: i32, v: i32) -> SpinCtrl {
        self.label(text);
        let s = spin(&self.dlg, min, max, v);
        self.field(&s);
        s
    }

    /// Zeigt das Formular, auf Wunsch mit Erklärung darüber und Kästchen darunter; `true` bei OK
    pub fn run(&self, intro: Option<&str>, extra: &[CheckBox], ok: &str, focus: &dyn WxWidget) -> bool {
        let dip = |v: i32| self.dlg.from_dip_int(v);
        let root = BoxSizer::builder(Orientation::Vertical).build();
        if let Some(text) = intro {
            let s = StaticText::builder(&self.dlg).with_label(text).build();
            s.wrap(dip(520));
            root.add(&s, 0, SizerFlag::Expand | SizerFlag::Left | SizerFlag::Right | SizerFlag::Top, dip(10));
        }
        root.add_sizer(&self.grid, 0, SizerFlag::Expand | SizerFlag::All, dip(10));
        for c in extra {
            root.add(c, 0, SizerFlag::Left | SizerFlag::Right | SizerFlag::Bottom, dip(10));
        }
        root.add_sizer(&button_row(self.dlg, Some(ok), t("Abbrechen")), 0, SizerFlag::Expand | SizerFlag::Left | SizerFlag::Right | SizerFlag::Bottom, dip(10));
        finish(self.dlg, root);
        focus.set_focus();
        self.dlg.show_modal() == ID_OK
    }
}

pub(super) fn announce_in(dlg: &Dialog, text: &str) {
    a11y::announce(dlg.get_handle(), text);
}

// ---------------------------------------------------------------------------
// Hilfe
// ---------------------------------------------------------------------------

pub(super) fn text_dialog(frame: Frame, title: &str, text: &str) {
    let dlg = dialog(&frame, title);
    let tc = TextCtrl::builder(&dlg)
        .with_value(text)
        .with_style(TextCtrlStyle::MultiLine | TextCtrlStyle::ReadOnly)
        .build();
    tc.set_min_size(dlg.from_dip(Size::new(640, 480)));
    tc.set_accessibility_label(title);
    let root = BoxSizer::builder(Orientation::Vertical).build();
    root.add(&tc, 1, SizerFlag::Expand | SizerFlag::All, dlg.from_dip_int(10));
    root.add_sizer(&button_row(dlg, None, t("&Schließen")), 0, SizerFlag::Expand | SizerFlag::Left | SizerFlag::Right | SizerFlag::Bottom, dlg.from_dip_int(10));
    finish(dlg, root);
    tc.set_insertion_point(0);
    tc.set_focus();
    dlg.show_modal();
    dlg.destroy();
}

// ---------------------------------------------------------------------------
// Erster Start
// ---------------------------------------------------------------------------

pub(super) fn first_run(rc: &AppRc, frame: Frame) {
    with(rc, |a| {
        a.s.first_run_done = true;
        a.mark_settings();
    });
    if let Some(conf) = vmssf::installed_config() {
        if let Ok(list) = vmssf::read(&conf) {
            let present = list.iter().filter(|e| e.path.exists()).count();
            if present > 0 {
                let missing = if present < list.len() {
                    tf!(" {} davon sind derzeit nicht vorhanden (zum Beispiel auf einem nicht angeschlossenen Laufwerk) und werden beim Laden übersprungen.", list.len() - present)
                } else {
                    String::new()
                };
                let text = format!(
                    "{}{missing}\n\n{}",
                    tf!("VirtualMIDISynth ist installiert und hat {} SoundFonts eingerichtet.", list.len()),
                    t("Soll MIDI Studio diese SoundFont-Liste übernehmen? Sie lässt sich später unter Datei, SoundFonts verwalten ändern (Strg+Umschalt+K).")
                );
                if ask_yes_no(frame, &text, t("SoundFonts übernehmen")) {
                    with(rc, |a| {
                        a.s.soundfonts = list;
                        a.mark_settings();
                        a.start_font_load();
                    });
                    return;
                }
            }
        }
    }
    with(rc, |a| a.message(t("Noch keine SoundFont eingerichtet. Mit Strg+Umschalt+K SoundFonts hinzufügen."), true));
}

// ---------------------------------------------------------------------------
// SoundFonts verwalten
// ---------------------------------------------------------------------------

struct SfRow {
    e: SoundFontEntry,
    /// Platz beim letzten Laden (für die Zustandsspalte)
    slot: Option<usize>,
}

fn sf_cells(r: &SfRow, i: usize, fonts: &FontSet) -> [String; 8] {
    let yn = |b: bool| if b { t("ja") } else { t("nein") }.to_string();
    let state = if !r.e.path.exists() {
        t("Datei fehlt").to_string()
    } else if !r.e.enabled {
        t("inaktiv").to_string()
    } else if let Some((_, err)) = r.slot.and_then(|s| fonts.errors.iter().find(|(k, _)| *k == s)) {
        tf!("Fehler: {}", err)
    } else if let Some(f) = r.slot.and_then(|s| fonts.fonts.iter().find(|f| f.slot == s)) {
        tf!("geladen, {} Instrumente", f.presets.len())
    } else {
        t("wird nach OK geladen").to_string()
    };
    [
        (i + 1).to_string(),
        r.e.file_name(),
        yn(r.e.enabled),
        yn(r.e.preload),
        yn(r.e.xgdrums),
        format!("{} %", r.e.volume),
        state,
        r.e.path.parent().map(|p| p.display().to_string()).unwrap_or_default(),
    ]
}

pub(super) fn soundfont_dialog(rc: &AppRc, frame: Frame) {
    let Ok((entries, fonts, last_dir)) = rc.try_borrow().map(|a| (a.s.soundfonts.clone(), a.fonts.clone(), a.s.last_sf_dir.clone())) else {
        return;
    };
    let rows: Rc<RefCell<Vec<SfRow>>> =
        Rc::new(RefCell::new(entries.iter().cloned().enumerate().map(|(i, e)| SfRow { e, slot: Some(i) }).collect()));
    let last_dir = Rc::new(RefCell::new(last_dir));

    let dlg = dialog(&frame, t("SoundFonts verwalten"));
    let dip = |v: i32| dlg.from_dip_int(v);
    let hint = StaticText::builder(&dlg)
        .with_label(t(
            "Die SoundFonts werden von oben nach unten geladen. Wie bei VirtualMIDISynth überschreibt eine weiter unten stehende SoundFont die gleichen Instrumente der darüberliegenden, zum Beispiel oben eine GM- oder XG-SoundFont als Grundlage und darunter eine SoundFont nur mit einem besseren Saxophon. Höchstens 50 SoundFonts (SF2, SF3, SFZ).\nLeertaste: aktiv ein oder aus, Entf: entfernen.",
        ))
        .build();
    hint.wrap(dip(760));
    let list_label = StaticText::builder(&dlg).with_label(t("&SoundFonts:")).build();
    let list = ListCtrl::builder(&dlg).with_style(ListCtrlStyle::Report | ListCtrlStyle::SingleSel).build();
    for (k, (name, w, right)) in [
        (tl!("Nr."), 40, true),
        (tl!("Datei"), 220, false),
        (tl!("Aktiv"), 50, false),
        (tl!("Vorladen"), 70, false),
        (tl!("XG-Schlagzeug"), 100, false),
        (tl!("Lautstärke"), 80, true),
        (tl!("Zustand"), 200, false),
        (tl!("Ordner"), 220, false),
    ]
    .into_iter()
    .enumerate()
    {
        list.insert_column(k as i64, t(name), if right { ListColumnFormat::Right } else { ListColumnFormat::Left }, dip(w));
    }
    list.set_min_size(Size::new(dip(780), dip(320)));
    list.set_accessibility_label("SoundFonts");

    let mk = |l: &str| Button::builder(&dlg).with_label(l).build();
    let b_add = mk(t("&Hinzufügen …"));
    let b_remove = mk(t("&Entfernen"));
    let b_up = mk(t("Nach &oben"));
    let b_down = mk(t("Nach &unten"));
    let b_on = mk(t("&Aktiv ein/aus"));
    let b_pre = mk(t("&Vorladen in den RAM ein/aus"));
    let b_xg = mk(t("&XG-Schlagzeug ein/aus"));
    let b_vol = mk(t("&Lautstärke …"));
    let b_import = mk(t("&Importieren (.vmssf) …"));
    let b_vms = mk(t("Von Virtual&MIDISynth übernehmen"));
    let b_export = mk(t("Ex&portieren (.vmssf) …"));
    b_xg.set_tooltip(t("Bank 127 dieser SoundFont für XG-Schlagzeug verwenden (wie in VirtualMIDISynth)"));
    b_pre.set_tooltip(t("Ganze SoundFont beim Laden in den Arbeitsspeicher lesen statt nach Bedarf von der Platte"));

    let root = BoxSizer::builder(Orientation::Vertical).build();
    root.add(&hint, 0, SizerFlag::Expand | SizerFlag::All, dip(10));
    root.add(&list_label, 0, SizerFlag::Left | SizerFlag::Right, dip(10));
    let mid = BoxSizer::builder(Orientation::Horizontal).build();
    mid.add(&list, 1, SizerFlag::Expand | SizerFlag::Right, dip(8));
    let col = BoxSizer::builder(Orientation::Vertical).build();
    for b in [b_add, b_remove, b_up, b_down, b_on, b_pre, b_xg, b_vol, b_import, b_vms, b_export] {
        col.add(&b, 0, SizerFlag::Expand | SizerFlag::Bottom, dip(4));
    }
    mid.add_sizer(&col, 0, SizerFlag::Expand, 0);
    root.add_sizer(&mid, 1, SizerFlag::Expand | SizerFlag::All, dip(10));
    root.add_sizer(&button_row(dlg, Some("OK"), t("Abbrechen")), 0, SizerFlag::Expand | SizerFlag::Left | SizerFlag::Right | SizerFlag::Bottom, dip(10));
    finish(dlg, root);

    // Liste neu füllen und Zeile auswählen
    let refresh: Rc<dyn Fn(Option<usize>)> = {
        let rows = rows.clone();
        let fonts = fonts.clone();
        Rc::new(move |sel: Option<usize>| {
            let rows = rows.borrow();
            list.freeze();
            list.delete_all_items();
            for (i, r) in rows.iter().enumerate() {
                let cells = sf_cells(r, i, &fonts);
                list.insert_item(i as i64, &cells[0], None);
                for (c, t) in cells.iter().enumerate().skip(1) {
                    list.set_item_text_by_column(i as i64, c as i32, t);
                }
            }
            list.thaw();
            if let Some(s) = sel.filter(|&s| s < rows.len()).or(if rows.is_empty() { None } else { Some(0) }) {
                let st = ListItemState::Selected | ListItemState::Focused;
                list.set_item_state(s as i64, st, st);
                list.ensure_visible(s as i64);
            }
        })
    };
    let update_row: Rc<dyn Fn(usize)> = {
        let rows = rows.clone();
        let fonts = fonts.clone();
        Rc::new(move |i: usize| {
            if let Some(r) = rows.borrow().get(i) {
                for (c, t) in sf_cells(r, i, &fonts).iter().enumerate() {
                    list.set_item_text_by_column(i as i64, c as i32, t);
                }
            }
        })
    };
    let selected = move || usize::try_from(list.get_first_selected_item()).ok();
    refresh(Some(0));

    // Hinzufügen
    {
        let rows = rows.clone();
        let refresh = refresh.clone();
        let last_dir = last_dir.clone();
        b_add.on_click(move |_| {
            let mut b = FileDialog::builder(&dlg)
                .with_message(t("SoundFonts hinzufügen"))
                .with_wildcard(&format!("SoundFonts (*.sf2;*.sf3;*.sfz)|*.sf2;*.sf3;*.sfz|{} (*.*)|*.*", t("Alle Dateien")))
                .with_style(FileDialogStyle::Open | FileDialogStyle::FileMustExist | FileDialogStyle::Multiple);
            if let Some(d) = last_dir.borrow().as_ref() {
                b = b.with_default_dir(&d.to_string_lossy());
            }
            let fd = b.build();
            if fd.show_modal() != ID_OK {
                return;
            }
            let paths: Vec<PathBuf> = fd.get_paths().into_iter().map(PathBuf::from).collect();
            if let Some(p) = paths.first().and_then(|p| p.parent()) {
                *last_dir.borrow_mut() = Some(p.to_path_buf());
            }
            let mut added = 0;
            let mut full = false;
            {
                let mut r = rows.borrow_mut();
                for p in paths {
                    if r.len() >= MAX_FONTS {
                        full = true;
                        break;
                    }
                    r.push(SfRow { e: SoundFontEntry::new(p), slot: None });
                    added += 1;
                }
            }
            let n = rows.borrow().len();
            refresh(Some(n.saturating_sub(1)));
            list.set_focus();
            let mut text = tf!("{} hinzugefügt, am Ende der Liste mit höchstem Vorrang.", added);
            if full {
                text += t(" Die Liste ist voll: höchstens 50 SoundFonts.");
            }
            announce_in(&dlg, &text);
        });
    }
    // Entfernen
    let remove: Rc<dyn Fn()> = {
        let rows = rows.clone();
        let refresh = refresh.clone();
        Rc::new(move || {
            let Some(i) = selected() else { return };
            let name = {
                let mut r = rows.borrow_mut();
                if i >= r.len() {
                    return;
                }
                r.remove(i).e.file_name()
            };
            refresh(Some(i));
            list.set_focus();
            announce_in(&dlg, &tf!("{} entfernt", name));
        })
    };
    {
        let remove = remove.clone();
        b_remove.on_click(move |_| remove());
    }
    // Verschieben
    for (b, d) in [(b_up, -1i32), (b_down, 1i32)] {
        let rows = rows.clone();
        let refresh = refresh.clone();
        b.on_click(move |_| {
            let Some(i) = selected() else { return };
            let j = i as i32 + d;
            let n = rows.borrow().len() as i32;
            if j < 0 || j >= n {
                announce_in(&dlg, if d < 0 { t("Schon ganz oben") } else { t("Schon ganz unten") });
                return;
            }
            rows.borrow_mut().swap(i, j as usize);
            refresh(Some(j as usize));
            list.set_focus();
            announce_in(&dlg, &tf!("Position {} von {}", j + 1, n));
        });
    }
    // Umschalter
    let toggle: Rc<dyn Fn(u8)> = {
        let rows = rows.clone();
        let update_row = update_row.clone();
        Rc::new(move |what: u8| {
            let Some(i) = selected() else { return };
            let text = {
                let mut r = rows.borrow_mut();
                let Some(row) = r.get_mut(i) else { return };
                let e = &mut row.e;
                match what {
                    0 => {
                        e.enabled = !e.enabled;
                        if e.enabled { t("aktiv") } else { t("inaktiv") }
                    }
                    1 => {
                        e.preload = !e.preload;
                        if e.preload { t("wird vorgeladen") } else { t("wird nicht vorgeladen") }
                    }
                    _ => {
                        e.xgdrums = !e.xgdrums;
                        if e.xgdrums { t("XG-Schlagzeug an") } else { t("XG-Schlagzeug aus") }
                    }
                }
            };
            update_row(i);
            announce_in(&dlg, text);
        })
    };
    for (b, what) in [(b_on, 0u8), (b_pre, 1), (b_xg, 2)] {
        let toggle = toggle.clone();
        b.on_click(move |_| toggle(what));
    }
    {
        let toggle = toggle.clone();
        let remove = remove.clone();
        on_list_key(&list, move |key, ctrl, _| {
            match key {
                WXK_SPACE if !ctrl => toggle(0),
                WXK_DELETE => remove(),
                _ => return false,
            }
            true
        });
    }
    // Lautstärke
    {
        let rows = rows.clone();
        let update_row = update_row.clone();
        b_vol.on_click(move |_| {
            let Some(i) = selected() else { return };
            let cur = rows.borrow().get(i).map(|r| r.e.volume).unwrap_or(100);
            let td = TextEntryDialog::builder(&dlg, t("Lautstärke dieser SoundFont in Prozent (0 bis 400):"), t("Lautstärke"))
                .with_default_value(&cur.to_string())
                .build();
            if td.show_modal() != ID_OK {
                return;
            }
            let v = td.get_value().unwrap_or_default();
            match v.trim().trim_end_matches('%').trim().parse::<u32>() {
                Ok(v) if v <= 400 => {
                    if let Some(r) = rows.borrow_mut().get_mut(i) {
                        r.e.volume = v;
                    }
                    update_row(i);
                }
                _ => announce_in(&dlg, t("Bitte eine Zahl von 0 bis 400 eingeben.")),
            }
        });
    }
    // Importieren
    let import: Rc<dyn Fn(PathBuf)> = {
        let rows = rows.clone();
        let refresh = refresh.clone();
        Rc::new(move |path: PathBuf| match vmssf::read(&path) {
            Ok(list_in) => {
                let replace = if rows.borrow().is_empty() {
                    Some(true)
                } else {
                    let text = tf!("{} SoundFonts gefunden.\n\nDie bisherige Liste ersetzen oder unten anhängen?", list_in.len());
                    ask_choice(&dlg, &text, t("SoundFont-Liste importieren"), t("&Ersetzen"), t("&Anhängen"))
                };
                let Some(replace) = replace else { return };
                {
                    let mut r = rows.borrow_mut();
                    if replace {
                        r.clear();
                    }
                    for e in list_in {
                        if r.len() >= MAX_FONTS {
                            break;
                        }
                        r.push(SfRow { e, slot: None });
                    }
                }
                refresh(Some(0));
                list.set_focus();
                announce_in(&dlg, &tf!("{} SoundFonts in der Liste", rows.borrow().len()));
            }
            Err(e) => {
                let md = MessageDialog::builder(&dlg, &e, t("Import fehlgeschlagen"))
                    .with_style(MessageDialogStyle::OK | MessageDialogStyle::IconError)
                    .build();
                md.show_modal();
            }
        })
    };
    {
        let import = import.clone();
        let last_dir = last_dir.clone();
        b_import.on_click(move |_| {
            let mut b = FileDialog::builder(&dlg)
                .with_message(t("SoundFont-Liste importieren"))
                .with_wildcard(&format!("{} (*.vmssf;*.conf)|*.vmssf;*.conf|{} (*.*)|*.*", t("VirtualMIDISynth-Listen"), t("Alle Dateien")))
                .with_style(FileDialogStyle::Open | FileDialogStyle::FileMustExist);
            if let Some(d) = last_dir.borrow().as_ref() {
                b = b.with_default_dir(&d.to_string_lossy());
            }
            let fd = b.build();
            if fd.show_modal() == ID_OK {
                if let Some(p) = fd.get_path() {
                    import(PathBuf::from(p));
                }
            }
        });
    }
    {
        let import = import.clone();
        b_vms.on_click(move |_| match vmssf::installed_config() {
            Some(p) => import(p),
            None => announce_in(&dlg, t("Keine Einstellungen von VirtualMIDISynth gefunden.")),
        });
    }
    {
        let rows = rows.clone();
        let last_dir = last_dir.clone();
        b_export.on_click(move |_| {
            let mut b = FileDialog::builder(&dlg)
                .with_message(t("SoundFont-Liste exportieren"))
                .with_wildcard(&format!("{} (*.vmssf)|*.vmssf", t("VirtualMIDISynth-Liste")))
                .with_default_file("soundfonts.vmssf")
                .with_style(FileDialogStyle::Save | FileDialogStyle::OverwritePrompt);
            if let Some(d) = last_dir.borrow().as_ref() {
                b = b.with_default_dir(&d.to_string_lossy());
            }
            let fd = b.build();
            if fd.show_modal() != ID_OK {
                return;
            }
            let Some(mut p) = fd.get_path().map(PathBuf::from) else { return };
            if p.extension().is_none() {
                p.set_extension("vmssf");
            }
            let entries: Vec<SoundFontEntry> = rows.borrow().iter().map(|r| r.e.clone()).collect();
            match vmssf::write(&p, &entries) {
                Ok(()) => announce_in(&dlg, t("Exportiert")),
                Err(e) => announce_in(&dlg, &e),
            }
        });
    }

    list.set_focus();
    let ok = dlg.show_modal() == ID_OK;
    let new: Vec<SoundFontEntry> = rows.borrow().iter().map(|r| r.e.clone()).collect();
    let dir = last_dir.borrow().clone();
    dlg.destroy();
    with(rc, |a| {
        a.s.last_sf_dir = dir;
        a.mark_settings();
        if !ok {
            return;
        }
        a.s.first_run_done = true;
        let changed = serde_json::to_string(&new).ok() != serde_json::to_string(&a.s.soundfonts).ok();
        if changed {
            a.s.soundfonts = new;
            a.start_font_load();
            a.message(t("SoundFonts werden neu geladen …"), true);
        }
    });
}

// ---------------------------------------------------------------------------
// Einstellungen
// ---------------------------------------------------------------------------

/// Interpolationsarten für den Einstellungsdialog, beste zuerst (Werte aus `synth::sinc`)
const INTERPOLATION: [(u8, &str); 5] = [
    (crate::synth::sinc::SINC16, tl!("Sinc mit 16 Stützstellen (am saubersten, mehr Rechenzeit)")),
    (crate::synth::sinc::SINC8, tl!("Sinc mit 8 Stützstellen (sehr sauber, Standard)")),
    (crate::synth::sinc::CUBIC, tl!("Kubisch (bisheriger Klang)")),
    (crate::synth::sinc::LINEAR, tl!("Linear (am schnellsten)")),
    (crate::synth::sinc::NONE, tl!("Keine (knackig wie alte Tracker)")),
];

/// Lo-Fi-Bit-Tiefen (0 = volle Qualität)
const BIT_DEPTHS: [(u8, &str); 5] = [
    (0, tl!("Volle Qualität")),
    (16, tl!("16 Bit (wie eine CD)")),
    (12, tl!("12 Bit (wie ein alter Sampler)")),
    (8, tl!("8 Bit (wie eine alte Spielkonsole)")),
    (4, tl!("4 Bit (völlig kaputt)")),
];

/// Abtastraten des Players im Black-MIDI-Modus (0 = wie die Ausgabe)
const BLACK_RATES: [(u32, &str); 6] = [
    (0, tl!("Wie die Ausgabe (volle Qualität)")),
    (32000, tl!("32.000 Hz (etwas weniger Rechenzeit)")),
    (22050, tl!("22.050 Hz (halbe Rechenzeit, etwas dumpfer)")),
    (16000, tl!("16.000 Hz (dumpf)")),
    (11025, tl!("11.025 Hz (wie ein altes Spiel)")),
    (8000, tl!("8.000 Hz (Telefonqualität)")),
];

/// Hinweise unten auf den Seiten des Einstellungsdialogs (Englisch; Deutsch steht beim Aufruf)
const HINT_DEVICE_EN: &str = "Additional output buffer: Windows keeps this much sound ready in advance. This prevents dropouts when the computer is briefly busy, but delays everything, including playing with the keyboard (VirtualMIDISynth uses 250 ms; without an extra buffer MIDI Studio keeps the delay as short as possible).
Synthesizer sample rate: if it differs from the audio device, MIDI Studio converts cleanly. 22,050 or 32,000 Hz save computing time and sound duller, 88,200 or 96,000 Hz cost more computing time.
The hardware mixing switch of VirtualMIDISynth is missing here on purpose: since Windows Vista, Windows always mixes by itself, so the switch would have no effect.
Delay of external MIDI outputs: the time an external output such as VirtualMIDISynth needs before a note can be heard. When the song plays through it, MIDI Studio takes this time out of recordings and makes the metronome click that much later, so song, metronome and recording line up. To set it, play a song with drums through the output, switch on “Metronome During Playback” in the track editor and raise the value until click and drums sound together. 0 leaves everything as it is; the value does not apply to the built-in synthesizer.";

const HINT_SYNTH_EN: &str = "Voices: adjustable up to 1,000,000. Live, MIDI Studio computes as many as the processor can manage; if it needs more than the maximum rendering time, the overload protection drops the quietest ones instead of stuttering (shown in the status bar). 0 switches the protection off; with too many notes it may then stutter. When exporting, every voice up to the maximum is computed, which only takes longer.
Disable MIDI effects: sustain pedal, reverb, chorus, delay, tremolo and phaser are left out. Release only the oldest instance: when a key is struck again while its old note still sounds (both ring on, as in VirtualMIDISynth), each note-off ends only the oldest one instead of all of them.
Interpolation: sinc sounds the cleanest, especially for high notes, but needs more computing time than cubic; in Black MIDI mode linear is always used. The bit depth deliberately lowers the resolution of the output, live and when exporting: 8 bit sounds like an old console. Without asynchronous processing, MIDI Studio processes the notes of the song only at the start of each audio block, like VirtualMIDISynth with this setting: slightly less exact timing.
Black MIDI mode: a key that is struck again ends its old voices immediately, very quiet notes are dropped, and every voice is computed more simply (no sound filter, simpler interpolation, release ends earlier). This handles many times more notes but sounds somewhat drier.";

const HINT_EFFECTS_EN: &str = "Reverb, chorus and delay act per channel via MIDI controllers 91, 93 and 94; the controls of an effect appear as soon as it is switched on.
Own reverb: these values determine the sound of the effects. If a MIDI file contains its own reverb or chorus settings (reverb type, reverb time, chorus type, level according to GS or XG), they apply relative to these values.
MIDI reverb like VirtualMIDISynth: reverb and chorus sound like in VirtualMIDISynth (reverb time about 2 seconds); only the two levels from 0 to 127 can be set (64 is the GS default). If the file sets its own level or reverb type via SysEx, that applies, unless overriding SysEx messages is switched on.";

/// Seite des Einstellungsdialogs: zwei Spalten (Beschriftung, Bedienelement), darunter ein Hinweis
#[derive(Clone, Copy)]
struct Page {
    panel: Panel,
    grid: FlexGridSizer,
}

/// Zahlenfeld mit Beschriftung und erlaubtem Bereich
type Row = (StaticText, SpinCtrl, i32, i32);

impl Page {
    fn new(nb: &Notebook, title: &str) -> Page {
        let panel = Panel::builder(nb).build();
        let grid = FlexGridSizer::builder(0, 2).with_hgap(panel.from_dip_int(8)).with_vgap(panel.from_dip_int(6)).build();
        grid.add_growable_col(1, 1);
        nb.add_page(&panel, title, false, None);
        Page { panel, grid }
    }

    fn label(&self, text: &str) -> StaticText {
        let l = StaticText::builder(&self.panel).with_label(text).build();
        self.grid.add(&l, 0, SizerFlag::AlignCenterVertical, 0);
        l
    }

    /// Auswahlliste; `sel` ist die gewählte Zeile
    fn choice(&self, label: &str, items: &[String], sel: usize) -> (StaticText, Choice) {
        let l = self.label(label);
        let c = Choice::builder(&self.panel).build();
        for text in items {
            c.append(text);
        }
        c.set_selection(sel.min(items.len().saturating_sub(1)) as u32);
        self.grid.add(&c, 1, SizerFlag::Expand, 0);
        (l, c)
    }

    /// Zahlenfeld; der Bereich wird beim Übernehmen erneut geprüft
    fn row(&self, label: &'static str, min: i32, max: i32, v: u32) -> Row {
        let l = self.label(t(label));
        let s = spin(&self.panel, min, max, v as i32);
        self.grid.add(&s, 0, SizerFlag::Expand, 0);
        (l, s, min, max)
    }

    /// Schalter; die zweite Spalte bleibt leer (ausblendbar, damit die Zeile ganz verschwindet)
    fn switch(&self, label: &'static str, on: bool) -> (CheckBox, StaticText) {
        let c = CheckBox::builder(&self.panel).with_label(t(label)).build();
        c.set_value(on);
        let pad = StaticText::builder(&self.panel).with_label("").build();
        self.grid.add(&c, 0, SizerFlag::AlignCenterVertical, 0);
        self.grid.add(&pad, 0, SizerFlag::Expand, 0);
        (c, pad)
    }

    fn finish(&self, hint: Option<&str>) {
        let root = BoxSizer::builder(Orientation::Vertical).build();
        root.add_sizer(&self.grid, 0, SizerFlag::Expand | SizerFlag::All, self.panel.from_dip_int(10));
        if let Some(text) = hint {
            let h = StaticText::builder(&self.panel).with_label(text).build();
            h.wrap(self.panel.from_dip_int(560));
            root.add(&h, 0, SizerFlag::Expand | SizerFlag::Left | SizerFlag::Right | SizerFlag::Bottom, self.panel.from_dip_int(10));
        }
        self.panel.set_sizer(root, true);
    }
}

fn show_row(r: &Row, on: bool) {
    r.0.show(on);
    r.1.show(on);
}

fn row_value(r: &Row) -> u32 {
    r.1.value().clamp(r.2, r.3) as u32
}

/// `page`: Reiter, der zuerst gezeigt wird (0 Gerät, 1 MIDI-Synthese, 2 Effekte, 3 Darstellung)
pub(super) fn settings_dialog(rc: &AppRc, frame: Frame, page: usize) {
    let Ok((dev, opts, language, hide_activity, snap_windows, full_paths)) = rc.try_borrow().map(|a| {
        (a.s.audio_device.clone(), a.s.synth.clone(), a.s.language.clone(), a.s.hide_activity, a.s.snap_windows, a.s.tree_full_paths)
    }) else {
        return;
    };
    let o = &opts;
    let dlg = dialog(&frame, t("Einstellungen"));
    let dip = |v: i32| dlg.from_dip_int(v);
    // Aufgeteilt wie die Optionen von VirtualMIDISynth: Gerät, MIDI-Synthese, Effekte, Darstellung
    let nb = Notebook::builder(&dlg).build();

    // --- Gerät ---------------------------------------------------------------
    let device = Page::new(&nb, t("Gerät"));
    let devices = crate::audio::output_devices();
    let mut items = vec![t("Windows-Standardgerät (folgt Änderungen automatisch)").to_string()];
    items.extend(devices.iter().cloned());
    let sel = devices.iter().position(|d| dev.as_deref() == Some(d.as_str())).map_or(0, |i| i + 1);
    let (_, dev_choice) = device.choice(t("&Audiogerät:"), &items, sel);
    let buffer = device.row(tl!("Zusätzlicher Ausgabe&puffer in Millisekunden (0 bis 1000):"), 0, 1000, o.extra_buffer_ms);
    let rate_items: Vec<String> = crate::settings::OUTPUT_RATES
        .iter()
        .map(|&hz| if hz == 0 { t("Wie das Audiogerät").to_string() } else { format!("{} Hz", group_digits(hz as usize)) })
        .collect();
    let rate_sel = crate::settings::OUTPUT_RATES.iter().position(|&hz| hz == o.synth_rate()).unwrap_or(0);
    let (_, synth_rate) = device.choice(t("Abtast&rate des Synthesizers:"), &rate_items, rate_sel);
    let out_delay = device.row(tl!("&Verzögerung externer MIDI-Ausgänge in Millisekunden (0 bis 1000):"), 0, 1000, o.midi_out_delay_ms);
    device.finish(Some(if en() { HINT_DEVICE_EN } else {
        "Zusätzlicher Ausgabepuffer: Windows hält so viel Klang im Voraus. Das verhindert Aussetzer, wenn der Rechner kurz \
         ausgelastet ist, verzögert aber alles, auch das Spielen mit der Tastatur (VirtualMIDISynth nimmt 250 ms; ohne Zuschlag \
         hält MIDI Studio die Verzögerung so klein wie möglich).\n\
         Abtastrate des Synthesizers: Weicht sie vom Audiogerät ab, rechnet MIDI Studio sauber um. 22.050 oder 32.000 Hz sparen \
         Rechenzeit und klingen dumpfer, 88.200 oder 96.000 Hz kosten mehr Rechenzeit.\n\
         Den Schalter für Hardware-Mixing aus VirtualMIDISynth gibt es hier absichtlich nicht: Seit Windows Vista mischt immer \
         Windows selbst, er hätte keine Wirkung.\n\
         Verzögerung externer MIDI-Ausgänge: So lange braucht ein externer Ausgang wie VirtualMIDISynth, bis ein Ton zu hören \
         ist. Spielt das Lied darüber, rechnet MIDI Studio diese Zeit bei der Aufnahme heraus und lässt das Metronom so viel \
         später klicken, damit Lied, Metronom und Aufnahme zusammenpassen. Zum Einstellen ein Lied mit Schlagzeug über den \
         Ausgang abspielen, im Track-Editor „Metronom bei der Wiedergabe“ einschalten und den Wert erhöhen, bis Klick und \
         Schlagzeug zusammen klingen. 0 lässt alles, wie es ist; für den eingebauten Synthesizer gilt der Wert nicht."
    }));

    // --- MIDI-Synthese -------------------------------------------------------
    let synth = Page::new(&nb, t("MIDI-Synthese"));
    let (fx_off, _) = synth.switch(tl!("MIDI-&Effekte nicht berechnen (Haltepedal, Hall, Chorus, Delay)"), o.midi_fx_off);
    let (mono, _) = synth.switch(tl!("Nur M&ono ausgeben (kein Stereo)"), o.mono);
    let voices = synth.row(tl!("Höchstzahl gleichzeitiger &Stimmen (Polyphonie, 16 bis 1.000.000):"), 16, crate::synth::MAX_VOICES_LIMIT as i32, o.voices);
    let (oldest, _) = synth.switch(tl!("Bei „Note aus“ nur die ä&lteste Note dieser Taste beenden"), o.note_off_oldest);
    let interp_items: Vec<String> = INTERPOLATION.iter().map(|(_, text)| t(text).to_string()).collect();
    let (_, interp) =
        synth.choice(t("&Interpolation (Klangqualität):"), &interp_items, INTERPOLATION.iter().position(|(m, _)| *m == o.interp()).unwrap_or(1));
    let cpu = synth.row(tl!("Höchste &Rechenzeit für die Stimmen in Prozent (0 = keine Grenze):"), 0, 100, o.cpu_limit);
    let bit_items: Vec<String> = BIT_DEPTHS.iter().map(|(_, text)| t(text).to_string()).collect();
    let (_, bits) = synth.choice(
        t("Bit-Tie&fe der Ausgabe (8 Bit entspricht „8-Bit-Rendering erzwingen“):"),
        &bit_items,
        BIT_DEPTHS.iter().position(|(b, _)| *b == o.bits()).unwrap_or(0),
    );
    let (sync, _) = synth.switch(tl!("&Asynchrone MIDI-Verarbeitung aus (ungenaueres Timing)"), o.sync_events);
    let gain = synth.row(tl!("Ausgangs&verstärkung in Prozent:"), 10, 400, o.gain);
    // Was zu einem Schalter gehört, erscheint erst, wenn er an ist
    let (black, _) = synth.switch(tl!("Black-&MIDI-Modus (schneller, etwas schlichterer Klang)"), o.black_midi);
    let min_vel = synth.row(tl!("Black-MIDI: Noten mit Anschlag &unter diesem Wert auslassen:"), 1, 127, o.black_min_vel);
    let black_items: Vec<String> = BLACK_RATES.iter().map(|(_, text)| t(text).to_string()).collect();
    let (black_rate_label, black_rate) = synth.choice(
        t("Black-MIDI: Abtastrate des Players (&Qualität):"),
        &black_items,
        BLACK_RATES.iter().position(|(hz, _)| *hz == o.black_rate).unwrap_or(0),
    );
    synth.finish(Some(if en() { HINT_SYNTH_EN } else {
        "Stimmen: bis 1.000.000 einstellbar. Live rechnet MIDI Studio so viele, wie der Prozessor schafft; braucht es mehr als \
         die höchste Rechenzeit, lässt der Überlastschutz die leisesten weg, statt zu stottern (Anzeige in der Statusleiste). \
         0 schaltet den Schutz ab; bei zu vielen Noten kann es dann stottern. Beim Export wird jede Stimme bis zur Höchstzahl \
         gerechnet, das dauert dann nur länger.\n\
         MIDI-Effekte nicht berechnen: Haltepedal, Hall, Chorus, Delay, Tremolo und Phaser entfallen. Nur die älteste Note \
         beenden: Wird eine Taste erneut angeschlagen, während ihre alte Note noch klingt (beide klingen, wie in \
         VirtualMIDISynth), beendet jedes „Note aus“ nur die jeweils älteste statt alle.\n\
         Interpolation: Sinc klingt am saubersten, vor allem bei hohen Tönen, braucht aber mehr Rechenzeit als kubisch; im \
         Black-MIDI-Modus wird immer linear gerechnet. Die Bit-Tiefe verringert die Auflösung der Ausgabe absichtlich, live und \
         beim Export: 8 Bit klingt wie eine alte Konsole. Ohne asynchrone Verarbeitung verarbeitet MIDI Studio die Noten des \
         Lieds nur am Anfang jedes Audioblocks, wie VirtualMIDISynth mit dieser Einstellung: etwas ungenaueres Timing.\n\
         Black-MIDI-Modus: Eine erneut angeschlagene Taste beendet ihre alten Stimmen sofort, sehr leise Noten entfallen, und \
         jede Stimme wird schlichter gerechnet (ohne Klangfilter, einfachere Interpolation, Ausklingen endet früher). Das \
         schafft ein Vielfaches an Noten, klingt aber etwas trockener."
    }));

    // --- Effekte -------------------------------------------------------------
    let fx = Page::new(&nb, t("Effekte"));
    let mode_items = vec![
        t("Eigener Hall (Raum, Dämpfung, Breite und Pegel einstellbar)").to_string(),
        t("MIDI-Hall wie VirtualMIDISynth (nur Pegel einstellbar)").to_string(),
    ];
    let (_, mode) = fx.choice(t("Hall&art:"), &mode_items, o.midi_reverb_mode() as usize);
    let (rev_on, _) = fx.switch(tl!("&Hall einschalten"), o.reverb_on);
    let rev = [
        fx.row(tl!("Hall: &Raumgröße in Prozent:"), 0, 100, o.reverb_room),
        fx.row(tl!("Hall: &Dämpfung in Prozent:"), 0, 100, o.reverb_damp),
        fx.row(tl!("Hall: &Breite in Prozent:"), 0, 100, o.reverb_width),
        fx.row(tl!("Hall: &Pegel in Prozent:"), 0, 200, o.reverb_level),
    ];
    let midi_rev = fx.row(tl!("Hall-Le&vel (0 bis 127, wie „Hall Max-Level“):"), 0, 127, o.midi_reverb);
    let from_file = fx.switch(tl!("Hall- und Chorus-Angaben aus der MIDI-Datei über&nehmen (GS und XG)"), o.reverb_from_file);
    let (cho_on, _) = fx.switch(tl!("&Chorus einschalten"), o.chorus_on);
    let cho = [
        fx.row(tl!("Chorus: P&egel in Prozent:"), 0, 200, o.chorus_level),
        fx.row(tl!("Chorus: &Geschwindigkeit in Hundertstel Hertz:"), 5, 500, o.chorus_rate),
        fx.row(tl!("Chorus: &Tiefe in Zehntel Millisekunden:"), 1, 200, o.chorus_depth),
    ];
    let midi_cho = fx.row(tl!("Ch&orus-Level (0 bis 127, wie „Chorus Max-Level“):"), 0, 127, o.midi_chorus);
    let sysex = fx.switch(tl!("MIDI-&SysEx-Nachrichten übersteuern (Hall- und Chorus-Angaben der Datei übergehen)"), o.sysex_override);
    let (del_on, _) = fx.switch(tl!("Dela&y einschalten"), o.delay_on);
    let del = [
        fx.row(tl!("Delay: &Zeit in Millisekunden:"), 20, 2000, o.delay_ms),
        fx.row(tl!("Delay: Rüc&kkopplung in Prozent:"), 0, 95, o.delay_feedback),
        fx.row(tl!("Delay: Pege&l in Prozent:"), 0, 200, o.delay_level),
    ];
    fx.finish(Some(if en() { HINT_EFFECTS_EN } else {
        "Hall, Chorus und Delay wirken je Kanal über die MIDI-Regler 91, 93 und 94; die Regler eines Effekts erscheinen, sobald \
         er eingeschaltet ist.\n\
         Eigener Hall: Diese Werte bestimmen den Klang der Effekte. Enthält eine MIDI-Datei eigene Hall- oder Chorus-Angaben \
         (Halltyp, Nachhallzeit, Chorus-Art, Pegel nach GS oder XG), gelten sie relativ zu diesen Werten.\n\
         MIDI-Hall wie VirtualMIDISynth: Hall und Chorus klingen wie bei VirtualMIDISynth (Nachhallzeit etwa 2 Sekunden), \
         einstellbar sind nur die beiden Pegel von 0 bis 127 (64 ist der Standard von GS). Setzt die Datei per SysEx einen \
         eigenen Pegel oder Halltyp, gilt dieser, außer „SysEx-Nachrichten übersteuern“ ist eingeschaltet."
    }));

    // --- Darstellung ---------------------------------------------------------
    let look = Page::new(&nb, t("Darstellung"));
    // Sprache: immer zweisprachig beschriftet; wirkt nach einem Neustart
    let lang_items: Vec<String> = ["Wie Windows / Same as Windows", "Deutsch", "English"].iter().map(|s| s.to_string()).collect();
    let lang_sel = match language.as_str() {
        "de" => 1,
        "en" => 2,
        _ => 0,
    };
    let (_, lang_choice) = look.choice("Sprache / &Language:", &lang_items, lang_sel);
    let (activity, _) = look.switch(tl!("&Aktivitätsanzeige ausblenden (Stimmen und Last in der Statusleiste)"), hide_activity);
    let (snap, _) = look.switch(tl!("Fenster an Bildschirmrändern &einrasten (Umschalttaste beim Verschieben setzt es aus)"), snap_windows);
    let (paths, _) = look.switch(tl!("Volle &Ordnerpfade im Baum der Wiedergabeliste anzeigen (sonst nur den Ordnernamen)"), full_paths);
    look.finish(None);

    let pages = [device, synth, fx, look];
    let update = move || {
        let b = black.get_value();
        show_row(&min_vel, b);
        black_rate_label.show(b);
        black_rate.show(b);
        let midi = mode.get_selection() == Some(1);
        let (r, c) = (rev_on.get_value(), cho_on.get_value());
        rev.iter().for_each(|x| show_row(x, r && !midi));
        show_row(&midi_rev, r && midi);
        from_file.0.show((r || c) && !midi);
        from_file.1.show((r || c) && !midi);
        cho.iter().for_each(|x| show_row(x, c && !midi));
        show_row(&midi_cho, c && midi);
        sysex.0.show((r || c) && midi);
        sysex.1.show((r || c) && midi);
        del.iter().for_each(|x| show_row(x, del_on.get_value()));
        for p in &pages {
            p.panel.layout();
        }
        dlg.layout();
        dlg.fit();
    };
    for c in [black, rev_on, cho_on, del_on] {
        c.on_toggled(move |_| update());
    }
    mode.on_selection_changed(move |_| update());

    let defaults = Button::builder(&dlg).with_label(t("Standard&werte")).build();
    defaults.on_click(move |_| {
        let d = SynthOptions::default();
        let set = |r: &Row, v: u32| r.1.set_value(v as i32);
        dev_choice.set_selection(0);
        set(&buffer, d.extra_buffer_ms);
        set(&out_delay, d.midi_out_delay_ms);
        synth_rate.set_selection(0);
        fx_off.set_value(d.midi_fx_off);
        mono.set_value(d.mono);
        set(&voices, d.voices);
        oldest.set_value(d.note_off_oldest);
        interp.set_selection(INTERPOLATION.iter().position(|(m, _)| *m == d.interp()).unwrap_or(1) as u32);
        set(&cpu, d.cpu_limit);
        bits.set_selection(0);
        sync.set_value(d.sync_events);
        set(&gain, d.gain);
        black.set_value(d.black_midi);
        set(&min_vel, d.black_min_vel);
        black_rate.set_selection(0);
        mode.set_selection(d.reverb_mode);
        rev_on.set_value(d.reverb_on);
        for (r, v) in rev.iter().zip([d.reverb_room, d.reverb_damp, d.reverb_width, d.reverb_level]) {
            set(r, v);
        }
        set(&midi_rev, d.midi_reverb);
        from_file.0.set_value(d.reverb_from_file);
        cho_on.set_value(d.chorus_on);
        for (r, v) in cho.iter().zip([d.chorus_level, d.chorus_rate, d.chorus_depth]) {
            set(r, v);
        }
        set(&midi_cho, d.midi_chorus);
        sysex.0.set_value(d.sysex_override);
        del_on.set_value(d.delay_on);
        for (r, v) in del.iter().zip([d.delay_ms, d.delay_feedback, d.delay_level]) {
            set(r, v);
        }
        activity.set_value(false);
        snap.set_value(false);
        paths.set_value(false);
        update();
        announce_in(&dlg, t("Standardwerte eingesetzt"));
    });
    let root = BoxSizer::builder(Orientation::Vertical).build();
    root.add(&nb, 1, SizerFlag::Expand | SizerFlag::All, dip(10));
    root.add(&defaults, 0, SizerFlag::Left | SizerFlag::Bottom, dip(10));
    root.add_sizer(&button_row(dlg, Some("OK"), t("Abbrechen")), 0, SizerFlag::Expand | SizerFlag::Left | SizerFlag::Right | SizerFlag::Bottom, dip(10));
    finish(dlg, root);
    update();
    dlg.centre();
    crate::a11y::count_tabs_only(&nb);
    nb.set_selection(page.min(3));
    // Fokus auf das erste Bedienelement des gezeigten Reiters
    match page {
        1 => fx_off.set_focus(),
        2 => mode.set_focus(),
        3 => lang_choice.set_focus(),
        _ => dev_choice.set_focus(),
    }
    let ok = dlg.show_modal() == ID_OK;
    let pick = |c: &Choice, len: usize| c.get_selection().map_or(0, |i| i as usize).min(len - 1);
    let new = SynthOptions {
        voices: row_value(&voices),
        gain: row_value(&gain),
        reverb_room: row_value(&rev[0]),
        reverb_damp: row_value(&rev[1]),
        reverb_width: row_value(&rev[2]),
        reverb_level: row_value(&rev[3]),
        chorus_level: row_value(&cho[0]),
        chorus_rate: row_value(&cho[1]),
        chorus_depth: row_value(&cho[2]),
        delay_ms: row_value(&del[0]),
        delay_feedback: row_value(&del[1]),
        delay_level: row_value(&del[2]),
        black_midi: black.get_value(),
        black_min_vel: row_value(&min_vel),
        black_rate: BLACK_RATES[pick(&black_rate, BLACK_RATES.len())].0,
        interpolation: INTERPOLATION[pick(&interp, INTERPOLATION.len())].0 as u32,
        bit_depth: BIT_DEPTHS[pick(&bits, BIT_DEPTHS.len())].0 as u32,
        reverb_on: rev_on.get_value(),
        chorus_on: cho_on.get_value(),
        delay_on: del_on.get_value(),
        reverb_from_file: from_file.0.get_value(),
        extra_buffer_ms: row_value(&buffer),
        midi_out_delay_ms: row_value(&out_delay),
        output_rate: crate::settings::OUTPUT_RATES[pick(&synth_rate, crate::settings::OUTPUT_RATES.len())],
        midi_fx_off: fx_off.get_value(),
        mono: mono.get_value(),
        note_off_oldest: oldest.get_value(),
        cpu_limit: row_value(&cpu),
        sync_events: sync.get_value(),
        reverb_mode: pick(&mode, 2) as u32,
        midi_reverb: row_value(&midi_rev),
        midi_chorus: row_value(&midi_cho),
        sysex_override: sysex.0.get_value(),
    };
    let new_dev = match dev_choice.get_selection() {
        Some(0) | None => None,
        Some(i) => dev_choice.get_string(i),
    };
    let new_language = match lang_choice.get_selection() {
        Some(1) => "de",
        Some(2) => "en",
        _ => "",
    };
    let (new_activity, new_snap, new_paths) = (activity.get_value(), snap.get_value(), paths.get_value());
    dlg.destroy();
    if !ok {
        return;
    }
    let language_changed = new_language != language;
    with(rc, |a| {
        lock(&a.shared).set_synth_options(&new);
        a.audio.set_extra_buffer(new.extra_buffer_ms);
        a.s.synth = new;
        a.level_update();
        if new_dev != a.s.audio_device {
            a.s.audio_device = new_dev.clone();
            a.audio.set_device(new_dev);
        }
        a.s.language = new_language.to_string();
        a.s.hide_activity = new_activity;
        a.s.snap_windows = new_snap;
        super::snap::ENABLED.store(new_snap, std::sync::atomic::Ordering::Relaxed);
        a.set_tree_full_paths(new_paths);
        a.mark_settings();
        // Häkchen im Effekte-Menü nachführen
        a.sync_menus();
        a.message(t("Einstellungen übernommen."), true);
    });
    if language_changed {
        // Die Sprache wirkt erst nach einem Neustart; die Meldung ist deshalb zweisprachig
        message_box(
            frame,
            "Die Sprache wird nach einem Neustart von MIDI Studio übernommen.\n\nThe language will change after MIDI Studio is restarted.",
            "Sprache / Language",
        );
    }
}

// ---------------------------------------------------------------------------
// Spur bearbeiten
// ---------------------------------------------------------------------------

/// Erste Werte von Lautstärke, Panorama, Hall und Chorus vor der ersten Note
fn initial_ccs(song: &Song, t: usize) -> [Option<u8>; 4] {
    let mut out = [None; 4];
    let Some(tr) = song.tracks.get(t) else { return out };
    for e in &tr.events {
        if let EvData::Midi(d, _) = &e.data {
            match d[0] & 0xF0 {
                0x90 if d[2] > 0 => break,
                0xB0 => {
                    let k = match d[1] {
                        7 => 0,
                        10 => 1,
                        91 => 2,
                        93 => 3,
                        _ => continue,
                    };
                    out[k].get_or_insert(d[2]);
                }
                _ => {}
            }
        }
    }
    out
}

/// Auswahl für die Instrumentfelder: GM-Instrumente oder Schlagzeugsätze
#[derive(Clone)]
struct Instruments {
    tl: Arc<Timeline>,
    /// GS-Schlagzeugsätze und alle weiteren aus den geladenen SoundFonts
    kits: BTreeMap<u8, String>,
}

impl Instruments {
    fn new(tl: Arc<Timeline>, fonts: &FontSet) -> Instruments {
        let mut kits: BTreeMap<u8, String> =
            fonts.presets_in_bank(128).into_iter().map(|(p, name, _)| (p, format!("{} {}", p + 1, name))).collect();
        kits.extend(gm::DRUM_KITS.iter().map(|k| (k.0, gm::label(k.0, true))));
        Instruments { tl, kits }
    }

    /// Spielt der Kanal an dieser Stelle Schlagzeug?
    fn is_drum(&self, ch: u8, tick: u64) -> bool {
        self.tl.parts.at(ch, tick).drum
    }

    fn name(&self, p: u8, drum: bool) -> String {
        self.kits.get(&p).filter(|_| drum).cloned().unwrap_or_else(|| gm::label(p, drum))
    }

    fn programs(&self, drum: bool) -> Vec<u8> {
        if drum {
            self.kits.keys().copied().collect()
        } else {
            (0..128).collect()
        }
    }
}

pub(super) fn track_dialog(rc: &AppRc, frame: Frame) {
    let Ok(Some((t, st, ccs, ins))) = rc.try_borrow().map(|a| {
        let t = a.selected_track()?;
        let song = a.song.as_ref()?;
        Some((t, song.track_stats(t), initial_ccs(song, t), Instruments::new(a.timeline.clone()?, &a.fonts)))
    }) else {
        with(rc, |a| a.message(crate::i18n::t("Zuerst eine Datei laden und eine Spur auswählen."), true));
        return;
    };
    let dlg = dialog(&frame, &tf!("Spur {} bearbeiten", t + 1));
    let dip = |v: i32| dlg.from_dip_int(v);
    let grid = FlexGridSizer::builder(0, 2).with_hgap(dip(8)).with_vgap(dip(6)).build();
    grid.add_growable_col(1, 1);

    let name_l = StaticText::builder(&dlg).with_label(crate::i18n::t("&Name:")).build();
    let name = TextCtrl::builder(&dlg).with_value(&st.name).build();
    name.set_min_size(Size::new(dip(320), -1));

    let chans = st.channel_list();
    let ch_l = StaticText::builder(&dlg).with_label(crate::i18n::t("&Kanal:")).build();
    let ch = Choice::builder(&dlg).build();
    ch.append(&if chans.is_empty() {
        crate::i18n::t("Unverändert (keine Kanalereignisse)").to_string()
    } else {
        tf!("Unverändert ({})", chans.iter().map(|c| tf!("Kanal {}", c + 1)).collect::<Vec<_>>().join(", "))
    });
    for c in 1..=16 {
        ch.append(&if c == 10 { tf!("Kanal {} (Schlagzeug)", c) } else { tf!("Kanal {}", c) });
    }
    ch.set_selection(0);

    let prog_l = StaticText::builder(&dlg).with_label(crate::i18n::t("&Instrument:")).build();
    let prog = Choice::builder(&dlg).build();
    // Was die Spur jetzt spielt; `programs` gehört zu den Zeilen nach „Unverändert“
    let part = st.part(&ins.tl.parts);
    let programs: Rc<RefCell<Vec<u8>>> = Rc::default();
    let fill_programs = {
        let (programs, ins) = (programs.clone(), ins.clone());
        let has_program = st.program.is_some();
        move |drum: bool| {
            prog.clear();
            prog.append(&match part {
                Some((_, _, p)) if has_program => tf!("Unverändert ({})", ins.name(p.program, drum)),
                Some((_, _, p)) => tf!("Unverändert ({}, kein Programmwechsel)", ins.name(p.program, drum)),
                None => crate::i18n::t("Unverändert (kein Programmwechsel)").to_string(),
            });
            let list = ins.programs(drum);
            for &p in &list {
                prog.append(&ins.name(p, drum));
            }
            *programs.borrow_mut() = list;
            prog.set_selection(0);
        }
    };
    let drum = part.is_some_and(|(_, _, p)| p.drum);
    fill_programs(drum);
    // Anderer Kanal gewählt: Schlagzeugsätze oder Instrumente anbieten, je nachdem, was er spielt
    {
        let shown = Cell::new(drum);
        let tick = part.map_or(0, |p| p.1);
        ch.on_selection_changed(move |_| {
            let now = match ch.get_selection().unwrap_or(0) {
                0 => drum,
                c => ins.is_drum((c - 1) as u8, tick),
            };
            if shown.replace(now) != now {
                fill_programs(now);
            }
        });
    }
    // Bank, die auf dem Kanal gilt (bei XG hat Kanal 10 auch ohne Bankwahl die 127)
    let (msb0, lsb0) = part.map(|(_, _, p)| (p.msb, p.lsb)).unwrap_or((0, 0));
    let msb_l = StaticText::builder(&dlg).with_label(crate::i18n::t("Bank &MSB (Regler 0):")).build();
    let msb = spin(&dlg, 0, 127, msb0 as i32);
    let lsb_l = StaticText::builder(&dlg).with_label(crate::i18n::t("Bank LS&B (Regler 32):")).build();
    let lsb = spin(&dlg, 0, 127, lsb0 as i32);
    let tr_l = StaticText::builder(&dlg).with_label(crate::i18n::t("&Transponieren in Halbtönen (Kanal 10 bleibt):")).build();
    let tr = spin(&dlg, -48, 48, 0);
    let vel_l = StaticText::builder(&dlg).with_label(crate::i18n::t("&Anschlag in Prozent:")).build();
    let vel = spin(&dlg, 10, 300, 100);

    // Kontrollkästchen, dann Beschriftung und Feld (die Beschriftung direkt davor gibt dem Feld seinen Namen)
    let mut cc_rows = Vec::new();
    for (k, (label, value_label, cc, def)) in [
        (tl!("Anfangs-&Lautstärke festlegen"), tl!("Lautstärke (Regler 7):"), 7u8, 100u8),
        (tl!("Anfangs-&Panorama festlegen"), tl!("Panorama (Regler 10, 64 = Mitte):"), 10, 64),
        (tl!("Anfangs-&Hall festlegen"), tl!("Hall (Regler 91):"), 91, 40),
        (tl!("Anfangs-&Chorus festlegen"), tl!("Chorus (Regler 93):"), 93, 0),
    ]
    .into_iter()
    .enumerate()
    {
        let cb = CheckBox::builder(&dlg).with_label(crate::i18n::t(label)).with_value(ccs[k].is_some()).build();
        let l = StaticText::builder(&dlg).with_label(crate::i18n::t(value_label)).build();
        let s = spin(&dlg, 0, 127, ccs[k].unwrap_or(def) as i32);
        s.enable(cb.is_checked());
        cb.on_toggled(move |e| s.enable(e.is_checked()));
        cc_rows.push((cb, l, s, cc));
    }

    let lf = SizerFlag::AlignCenterVertical;
    grid.add(&name_l, 0, lf, 0);
    grid.add(&name, 1, SizerFlag::Expand, 0);
    grid.add(&ch_l, 0, lf, 0);
    grid.add(&ch, 1, SizerFlag::Expand, 0);
    grid.add(&prog_l, 0, lf, 0);
    grid.add(&prog, 1, SizerFlag::Expand, 0);
    grid.add(&msb_l, 0, lf, 0);
    grid.add(&msb, 1, SizerFlag::Expand, 0);
    grid.add(&lsb_l, 0, lf, 0);
    grid.add(&lsb, 1, SizerFlag::Expand, 0);
    grid.add(&tr_l, 0, lf, 0);
    grid.add(&tr, 1, SizerFlag::Expand, 0);
    grid.add(&vel_l, 0, lf, 0);
    grid.add(&vel, 1, SizerFlag::Expand, 0);
    for (cb, l, s, _) in &cc_rows {
        grid.add(cb, 0, SizerFlag::AlignCenterVertical, 0);
        let row = BoxSizer::builder(Orientation::Horizontal).build();
        row.add(l, 0, SizerFlag::AlignCenterVertical | SizerFlag::Right, dip(6));
        row.add(s, 1, SizerFlag::Expand, 0);
        grid.add_sizer(&row, 1, SizerFlag::Expand, 0);
    }
    let root = BoxSizer::builder(Orientation::Vertical).build();
    root.add_sizer(&grid, 1, SizerFlag::Expand | SizerFlag::All, dip(10));
    root.add_sizer(&button_row(dlg, Some("OK"), crate::i18n::t("Abbrechen")), 0, SizerFlag::Expand | SizerFlag::Left | SizerFlag::Right | SizerFlag::Bottom, dip(10));
    finish(dlg, root);
    name.set_focus();
    name.select_all();
    let ok = dlg.show_modal() == ID_OK;
    let new_name = name.get_value();
    let ch_sel = ch.get_selection().unwrap_or(0);
    let prog_sel = prog.get_selection().unwrap_or(0) as usize;
    let (m, l) = (msb.value() as u8, lsb.value() as u8);
    let semis = tr.value();
    let pct = vel.value();
    // Nur gesetzte und tatsächlich geänderte Anfangswerte schreiben
    let cc_set: Vec<(u8, u8)> = cc_rows
        .iter()
        .enumerate()
        .filter(|(k, (cb, _, s, _))| cb.is_checked() && ccs[*k] != Some(s.value() as u8))
        .map(|(_, (_, _, s, cc))| (*cc, s.value().clamp(0, 127) as u8))
        .collect();
    dlg.destroy();
    if !ok {
        return;
    }
    let name_changed = new_name.trim() != st.name.trim();
    let prog_changed = prog_sel > 0 || (m, l) != (msb0, lsb0);
    // None: nur die Bank ändern, jeder Programmwechsel behält sein Instrument
    let program = prog_sel.checked_sub(1).and_then(|i| programs.borrow().get(i).copied());
    if !name_changed && ch_sel == 0 && !prog_changed && semis == 0 && pct == 100 && cc_set.is_empty() {
        return;
    }
    with(rc, |a| {
        a.apply_edit(&tf!("Spur {} bearbeitet", t + 1), |s| {
            if name_changed {
                s.set_track_name(t, new_name.trim());
            }
            if ch_sel > 0 {
                s.set_track_channel(t, (ch_sel - 1) as u8);
            }
            if prog_changed {
                s.set_track_program(t, m, l, program);
            }
            if semis != 0 {
                s.transpose_track(t, semis);
            }
            if pct != 100 {
                s.scale_velocity(t, pct as u32);
            }
            for (cc, v) in &cc_set {
                s.set_track_initial_cc(t, *cc, *v);
            }
        });
        a.select_track(t);
        a.message(&tf!("Spur {} geändert. Strg+S speichert, Strg+Z macht rückgängig.", t + 1), true);
    });
}

// ---------------------------------------------------------------------------
// Ereignisse einer Spur
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
enum EvKind {
    Note,
    Cc,
    Program,
    Pitch,
    Pressure,
    Tempo,
    Text,
    Lyric,
    Marker,
}

const KINDS: [(EvKind, &str); 9] = [
    (EvKind::Note, tl!("Note")),
    (EvKind::Cc, tl!("Regler (Control Change)")),
    (EvKind::Program, tl!("Programmwechsel")),
    (EvKind::Pitch, tl!("Pitchbend")),
    (EvKind::Pressure, tl!("Kanaldruck (Aftertouch)")),
    (EvKind::Tempo, tl!("Tempo")),
    (EvKind::Text, tl!("Text")),
    (EvKind::Lyric, tl!("Liedtext")),
    (EvKind::Marker, tl!("Marker")),
];

#[derive(Clone)]
struct EvForm {
    kind: EvKind,
    tick: u64,
    ch: u8,
    key: u8,
    vel: u8,
    len: u64,
    cc: u8,
    val: u8,
    prog: u8,
    bend: i32,
    bpm: i32,
    text: String,
}

impl EvForm {
    fn new(tick: u64, ch: u8, ppq: u32) -> EvForm {
        EvForm {
            kind: EvKind::Note,
            tick,
            ch,
            key: 60,
            vel: 100,
            len: ppq as u64,
            cc: 7,
            val: 100,
            prog: 0,
            bend: 0,
            bpm: 120,
            text: String::new(),
        }
    }
}

fn is_note_off(d: &[u8; 3]) -> bool {
    d[0] & 0xF0 == 0x80 || (d[0] & 0xF0 == 0x90 && d[2] == 0)
}

/// Zugehöriges Note-Off zu einem Note-On
pub(super) fn note_off_index(events: &[TEvent], i: usize) -> Option<usize> {
    let EvData::Midi(on, _) = &events.get(i)?.data else { return None };
    let (ch, key) = (on[0] & 0x0F, on[1]);
    events.iter().enumerate().skip(i + 1).find_map(|(j, e)| match &e.data {
        EvData::Midi(d, _) if is_note_off(d) && d[0] & 0x0F == ch && d[1] == key => Some(j),
        _ => None,
    })
}

fn form_from_event(events: &[TEvent], i: usize, ppq: u32) -> Option<EvForm> {
    let e = events.get(i)?;
    let mut f = EvForm::new(e.tick, 0, ppq);
    match &e.data {
        EvData::Midi(d, _) => {
            f.ch = d[0] & 0x0F;
            match d[0] & 0xF0 {
                0x90 if d[2] > 0 => {
                    f.kind = EvKind::Note;
                    f.key = d[1];
                    f.vel = d[2];
                    f.len = note_off_index(events, i).map(|j| events[j].tick.saturating_sub(e.tick)).unwrap_or(ppq as u64).max(1);
                }
                0xB0 => {
                    f.kind = EvKind::Cc;
                    f.cc = d[1];
                    f.val = d[2];
                }
                0xC0 => {
                    f.kind = EvKind::Program;
                    f.prog = d[1];
                }
                0xE0 => {
                    f.kind = EvKind::Pitch;
                    f.bend = ((d[2] as i32) << 7 | d[1] as i32) - 8192;
                }
                0xD0 => {
                    f.kind = EvKind::Pressure;
                    f.val = d[1];
                }
                _ => return None,
            }
        }
        EvData::Meta(0x51, d) if d.len() >= 3 => {
            f.kind = EvKind::Tempo;
            let t = ((d[0] as u32) << 16) | ((d[1] as u32) << 8) | d[2] as u32;
            f.bpm = (60_000_000.0 / t.max(1) as f64).round() as i32;
        }
        EvData::Meta(k @ (1 | 5 | 6), d) => {
            f.kind = match k {
                5 => EvKind::Lyric,
                6 => EvKind::Marker,
                _ => EvKind::Text,
            };
            f.text = midifile::decode_text(d);
        }
        _ => return None,
    }
    Some(f)
}

fn form_to_events(f: &EvForm) -> Vec<TEvent> {
    let ch = f.ch & 0x0F;
    let one = |data: EvData| vec![TEvent { tick: f.tick, data }];
    match f.kind {
        EvKind::Note => vec![
            TEvent { tick: f.tick, data: EvData::Midi([0x90 | ch, f.key & 0x7F, f.vel.clamp(1, 127)], 2) },
            TEvent { tick: f.tick + f.len.max(1), data: EvData::Midi([0x80 | ch, f.key & 0x7F, 0], 2) },
        ],
        EvKind::Cc => one(EvData::Midi([0xB0 | ch, f.cc & 0x7F, f.val & 0x7F], 2)),
        EvKind::Program => one(EvData::Midi([0xC0 | ch, f.prog & 0x7F, 0], 1)),
        EvKind::Pitch => {
            let v = (f.bend + 8192).clamp(0, 16383) as u16;
            one(EvData::Midi([0xE0 | ch, (v & 0x7F) as u8, (v >> 7) as u8], 2))
        }
        EvKind::Pressure => one(EvData::Midi([0xD0 | ch, f.val & 0x7F, 0], 1)),
        EvKind::Tempo => {
            let t = (60_000_000.0 / f.bpm.clamp(10, 1000) as f64).round() as u32;
            one(EvData::Meta(0x51, vec![(t >> 16) as u8, (t >> 8) as u8, t as u8].into()))
        }
        EvKind::Text => one(EvData::Meta(1, midifile::encode_text(&f.text).into())),
        EvKind::Lyric => one(EvData::Meta(5, midifile::encode_text(&f.text).into())),
        EvKind::Marker => one(EvData::Meta(6, midifile::encode_text(&f.text).into())),
    }
}

/// Fügt ein Ereignis zeitlich sortiert ein (hinter Ereignisse mit gleichem Tick)
fn insert_event(events: &mut Vec<TEvent>, ev: TEvent) -> usize {
    let tick = ev.tick;
    let pos = events.partition_point(|e| e.tick <= ev.tick && !matches!(e.data, EvData::Meta(0x2F, _)));
    events.insert(pos, ev);
    // Liegt das neue Ereignis hinter dem Spurende, wandert das Spurende mit
    if let Some(last) = events.last_mut().filter(|e| matches!(e.data, EvData::Meta(0x2F, _))) {
        last.tick = last.tick.max(tick);
    }
    pos
}

/// Ersetzt Ereignis `i` (samt Note-Off) durch die Ereignisse aus `f`; gibt den neuen Index zurück
fn replace_event(events: &mut Vec<TEvent>, i: Option<usize>, f: &EvForm) -> usize {
    if let Some(i) = i {
        if let Some(j) = note_off_index(events, i).filter(|_| matches!(&events[i].data, EvData::Midi(d, _) if d[0] & 0xF0 == 0x90)) {
            events.remove(j);
        }
        events.remove(i);
    }
    let mut new = form_to_events(f).into_iter();
    let first = new.next().map(|e| insert_event(events, e)).unwrap_or(0);
    for e in new {
        insert_event(events, e);
    }
    first
}

pub(super) fn time_sigs(song: &Song) -> Vec<(u64, u32, u32)> {
    let mut v: Vec<(u64, u32, u32)> = song
        .tracks
        .iter()
        .flat_map(|t| t.events.iter())
        .filter_map(|e| match &e.data {
            EvData::Meta(0x58, d) if d.len() >= 2 && d[0] > 0 => Some((e.tick, d[0] as u32, 1u32 << d[1].min(6))),
            _ => None,
        })
        .collect();
    v.sort_by_key(|s| s.0);
    v
}

/// Takt.Schlag.Tick
fn bar_beat(sigs: &[(u64, u32, u32)], ppq: u32, tick: u64) -> String {
    let (mut bar, mut start, mut num, mut den) = (1u64, 0u64, 4u32, 4u32);
    for &(st, n, d) in sigs {
        if st > tick {
            break;
        }
        let tpb = (ppq as u64 * 4 / den.max(1) as u64).max(1);
        let bar_len = (tpb * num as u64).max(1);
        bar += (st - start).div_ceil(bar_len);
        start = st;
        num = n;
        den = d;
    }
    let tpb = (ppq as u64 * 4 / den.max(1) as u64).max(1);
    let bar_len = (tpb * num as u64).max(1);
    let off = tick - start;
    let in_bar = off % bar_len;
    format!("{}.{}.{:03}", bar + off / bar_len, in_bar / tpb + 1, in_bar % tpb)
}

fn fmt_ms(s: f64) -> String {
    let ms = (s.max(0.0) * 1000.0).round() as u64;
    format!("{}:{:02},{:03}", ms / 60000, ms / 1000 % 60, ms % 1000)
}

/// Sichtbare Zeilen: Index des Ereignisses und Zellen (Note-Offs und Spurende ausgeblendet)
fn event_rows(song: &Song, tl: &Timeline, t: usize) -> Vec<(usize, [String; 5])> {
    let Some(tr) = song.tracks.get(t) else { return Vec::new() };
    let sigs = time_sigs(song);
    let ppq = song.ppq();
    let mut out = Vec::new();
    for (i, e) in tr.events.iter().enumerate() {
        let (kind, ch, desc) = match &e.data {
            EvData::Midi(d, _) if is_note_off(d) => continue,
            EvData::Meta(0x2F, _) => continue,
            EvData::Midi(d, _) if d[0] & 0xF0 == 0x90 => {
                let len = note_off_index(&tr.events, i).map(|j| tr.events[j].tick - e.tick);
                (
                    crate::i18n::t("Note").to_string(),
                    ((d[0] & 0x0F) + 1).to_string(),
                    tf!(
                        "{} ({}), Anschlag {}, Länge {}",
                        note_name(d[1]),
                        d[1],
                        d[2],
                        len.map(|l| tf!("{} Ticks", l)).unwrap_or_else(|| crate::i18n::t("offen").into())
                    ),
                )
            }
            other => {
                let drum = matches!(other, EvData::Midi(d, _) if tl.parts.at(d[0] & 0x0F, e.tick).drum);
                describe(other, drum)
            }
        };
        let pos = if tl.smpte { e.tick.to_string() } else { bar_beat(&sigs, ppq, e.tick) };
        out.push((i, [pos, fmt_ms(tl.tick_to_secs(e.tick)), kind, ch, desc]));
    }
    out
}

/// Eingabemaske für ein Ereignis; `None` = abgebrochen
fn event_form(parent: &Dialog, title: &str, mut f: EvForm, fixed_kind: bool, ppq: u32, ins: Instruments) -> Option<EvForm> {
    let dlg = dialog(parent, title);
    let dip = |v: i32| dlg.from_dip_int(v);
    let grid = FlexGridSizer::builder(0, 3).with_hgap(dip(8)).with_vgap(dip(6)).build();
    grid.add_growable_col(1, 1);
    let label = |text: &str| StaticText::builder(&dlg).with_label(text).build();
    let extra = || StaticText::builder(&dlg).with_label("").build();

    let kind_l = label(t("&Art:"));
    let kind = Choice::builder(&dlg).with_choices(KINDS.iter().map(|&(_, l)| t(l).to_string()).collect()).build();
    kind.set_selection(KINDS.iter().position(|(k, _)| *k == f.kind).unwrap_or(0) as u32);
    kind.enable(!fixed_kind);
    let pos_l = label(&tf!("P&osition in Ticks ({} pro Viertelnote):", ppq));
    let pos = spin(&dlg, 0, i32::MAX, f.tick.min(i32::MAX as u64) as i32);
    let ch_l = label(t("&Kanal:"));
    let ch = spin(&dlg, 1, 16, f.ch as i32 + 1);
    let key_l = label(t("&Taste (60 = C4):"));
    let key = spin(&dlg, 0, 127, f.key as i32);
    let key_x = extra();
    let vel_l = label(t("A&nschlag:"));
    let vel = spin(&dlg, 1, 127, f.vel as i32);
    let len_l = label(t("&Länge in Ticks:"));
    let len = spin(&dlg, 1, i32::MAX, f.len.min(i32::MAX as u64) as i32);
    let cc_l = label(t("&Regler-Nummer:"));
    let cc = spin(&dlg, 0, 127, f.cc as i32);
    let cc_x = extra();
    let val_l = label(t("&Wert:"));
    let val = spin(&dlg, 0, 127, f.val as i32);
    let prog_l = label(t("&Programm:"));
    let prog = Choice::builder(&dlg).build();
    // Auf einem Schlagzeugkanal stehen Schlagzeugsätze zur Wahl; das gewählte Programm bleibt
    let programs: Rc<RefCell<Vec<u8>>> = Rc::default();
    let fill_programs = {
        let programs = programs.clone();
        let shown = Cell::new(None);
        let initial = f.prog;
        Rc::new(move || {
            let drum = ins.is_drum((ch.value() - 1).clamp(0, 15) as u8, pos.value().max(0) as u64);
            if shown.replace(Some(drum)) == Some(drum) {
                return;
            }
            let cur = prog.get_selection().and_then(|i| programs.borrow().get(i as usize).copied()).unwrap_or(initial);
            let mut list = ins.programs(drum);
            if let Err(i) = list.binary_search(&cur) {
                list.insert(i, cur);
            }
            prog.clear();
            for &p in &list {
                prog.append(&ins.name(p, drum));
            }
            prog.set_selection(list.iter().position(|&p| p == cur).unwrap_or(0) as u32);
            *programs.borrow_mut() = list;
        })
    };
    fill_programs();
    {
        let (f1, f2) = (fill_programs.clone(), fill_programs);
        ch.on_value_changed(move |_| f1());
        pos.on_value_changed(move |_| f2());
    }
    let bend_l = label(t("Pitch&bend (−8192 bis 8191, 0 = Mitte):"));
    let bend = spin(&dlg, -8192, 8191, f.bend);
    let bpm_l = label(t("T&empo in Schlägen pro Minute:"));
    let bpm = spin(&dlg, 10, 1000, f.bpm);
    let text_l = label(t("Te&xt:"));
    let text = TextCtrl::builder(&dlg).with_value(&f.text).build();
    text.set_min_size(Size::new(dip(300), -1));

    key_x.set_label(&note_name(f.key));
    cc_x.set_label(midifile::cc_name(f.cc));
    {
        key.on_value_changed(move |e| {
            let n = note_name(e.get_value().clamp(0, 127) as u8);
            key_x.set_label(&n);
            announce_in(&dlg, &n);
        });
        cc.on_value_changed(move |e| {
            let n = midifile::cc_name(e.get_value().clamp(0, 127) as u8);
            cc_x.set_label(n);
            announce_in(&dlg, n);
        });
    }

    // Zeilen anordnen; Sichtbarkeit hängt von der Art des Ereignisses ab (leer = immer)
    type ShowFn = Box<dyn Fn(bool)>;
    let mut vis: Vec<(ShowFn, Vec<EvKind>)> = Vec::new();
    macro_rules! row {
        ($l:expr, $w:expr, $x:expr, $k:expr) => {{
            let (l, w, x): (StaticText, _, Option<StaticText>) = ($l, $w, $x);
            grid.add(&l, 0, SizerFlag::AlignCenterVertical, 0);
            grid.add(&w, 1, SizerFlag::Expand, 0);
            match x {
                Some(x) => {
                    grid.add(&x, 0, SizerFlag::AlignCenterVertical, 0);
                }
                None => {
                    grid.add_spacer(0);
                }
            }
            let show: ShowFn = Box::new(move |s: bool| {
                l.show(s);
                w.show(s);
                if let Some(x) = x {
                    x.show(s);
                }
            });
            vis.push((show, $k.to_vec()));
        }};
    }
    use EvKind as K;
    row!(kind_l, kind, None, [] as [EvKind; 0]);
    row!(pos_l, pos, None, [] as [EvKind; 0]);
    row!(ch_l, ch, None, [K::Note, K::Cc, K::Program, K::Pitch, K::Pressure]);
    row!(key_l, key, Some(key_x), [K::Note]);
    row!(vel_l, vel, None, [K::Note]);
    row!(len_l, len, None, [K::Note]);
    row!(cc_l, cc, Some(cc_x), [K::Cc]);
    row!(val_l, val, None, [K::Cc, K::Pressure]);
    row!(prog_l, prog, None, [K::Program]);
    row!(bend_l, bend, None, [K::Pitch]);
    row!(bpm_l, bpm, None, [K::Tempo]);
    row!(text_l, text, None, [K::Text, K::Lyric, K::Marker]);
    let vis = Rc::new(vis);
    let root = BoxSizer::builder(Orientation::Vertical).build();
    root.add_sizer(&grid, 1, SizerFlag::Expand | SizerFlag::All, dip(10));
    root.add_sizer(&button_row(dlg, Some("OK"), t("Abbrechen")), 0, SizerFlag::Expand | SizerFlag::Left | SizerFlag::Right | SizerFlag::Bottom, dip(10));
    let apply_vis = {
        let vis = vis.clone();
        move |k: EvKind| {
            for (show, kinds) in vis.iter() {
                show(kinds.is_empty() || kinds.contains(&k));
            }
            dlg.layout();
            dlg.fit();
        }
    };
    apply_vis(f.kind);
    {
        let apply_vis = apply_vis.clone();
        kind.on_selection_changed(move |_| {
            let k = KINDS[kind.get_selection().unwrap_or(0) as usize % KINDS.len()].0;
            apply_vis(k);
        });
    }
    finish(dlg, root);
    if fixed_kind {
        pos.set_focus();
    } else {
        kind.set_focus();
    }
    let ok = dlg.show_modal() == ID_OK;
    if ok {
        f.kind = KINDS[kind.get_selection().unwrap_or(0) as usize % KINDS.len()].0;
        f.tick = pos.value().max(0) as u64;
        f.ch = (ch.value() - 1).clamp(0, 15) as u8;
        f.key = key.value().clamp(0, 127) as u8;
        f.vel = vel.value().clamp(1, 127) as u8;
        f.len = len.value().max(1) as u64;
        f.cc = cc.value().clamp(0, 127) as u8;
        f.val = val.value().clamp(0, 127) as u8;
        f.prog = prog.get_selection().and_then(|i| programs.borrow().get(i as usize).copied()).unwrap_or(f.prog);
        f.bend = bend.value();
        f.bpm = bpm.value();
        f.text = text.get_value();
    }
    dlg.destroy();
    ok.then_some(f)
}

// ---------------------------------------------------------------------------
// Quantisieren
// ---------------------------------------------------------------------------

/// Raster zum Quantisieren: Beschriftung und Teiler der Viertelnote
const GRIDS: [(&str, u64); 6] = [
    (tl!("Viertel (1/4)"), 1),
    (tl!("Achtel (1/8)"), 2),
    (tl!("Achteltriolen (1/8 T)"), 3),
    (tl!("Sechzehntel (1/16)"), 4),
    (tl!("Sechzehnteltriolen (1/16 T)"), 6),
    (tl!("Zweiunddreißigstel (1/32)"), 8),
];

/// Track-Editor, Strg+Q: Notenanfänge der ausgewählten Spur aufs Raster rücken
pub(super) fn quantize_dialog(rc: &AppRc, frame: Frame) {
    let info = rc.try_borrow().ok().and_then(|a| {
        let tr = a.selected_track()?;
        Some((tr, a.track_label(tr), a.song.as_ref()?.ppq(), a.s.quant_grid, a.s.quant_strength, a.s.quant_lengths))
    });
    let Some((track, label, ppq, grid_sel, strength, lengths)) = info else {
        with(rc, |a| a.message(t("Zuerst eine Datei laden und eine Spur auswählen."), true));
        return;
    };
    let dlg = dialog(&frame, &tf!("{} quantisieren", label));
    let dip = |v: i32| dlg.from_dip_int(v);
    let grid = FlexGridSizer::builder(0, 2).with_hgap(dip(8)).with_vgap(dip(6)).build();
    grid.add_growable_col(1, 1);
    let grid_l = StaticText::builder(&dlg).with_label(t("&Raster:")).build();
    let choice = Choice::builder(&dlg).with_choices(GRIDS.iter().map(|&(l, _)| t(l).to_string()).collect()).build();
    choice.set_selection(grid_sel.min(GRIDS.len() as u32 - 1));
    let strength_l = StaticText::builder(&dlg).with_label(t("&Stärke in Prozent:")).build();
    let strength_s = spin(&dlg, 1, 100, strength as i32);
    grid.add(&grid_l, 0, SizerFlag::AlignCenterVertical, 0);
    grid.add(&choice, 1, SizerFlag::Expand, 0);
    grid.add(&strength_l, 0, SizerFlag::AlignCenterVertical, 0);
    grid.add(&strength_s, 1, SizerFlag::Expand, 0);
    let lengths_c = CheckBox::builder(&dlg).with_label(t("Auch die Noten&längen aufs Raster")).build();
    lengths_c.set_value(lengths);
    let hint = StaticText::builder(&dlg)
        .with_label(t("Rückt die Notenanfänge der Spur auf das nächste Rasterfeld. Mit weniger als 100 Prozent nur ein Stück dorthin, das Gespielte bleibt lebendiger. Strg+Z nimmt es zurück."))
        .build();
    hint.wrap(dip(380));
    let root = BoxSizer::builder(Orientation::Vertical).build();
    root.add_sizer(&grid, 0, SizerFlag::Expand | SizerFlag::All, dip(10));
    root.add(&lengths_c, 0, SizerFlag::Left | SizerFlag::Right | SizerFlag::Bottom, dip(10));
    root.add(&hint, 0, SizerFlag::Left | SizerFlag::Right | SizerFlag::Bottom, dip(10));
    root.add_sizer(&button_row(dlg, Some("OK"), t("Abbrechen")), 0, SizerFlag::Expand | SizerFlag::Left | SizerFlag::Right | SizerFlag::Bottom, dip(10));
    finish(dlg, root);
    choice.set_focus();
    let ok = dlg.show_modal() == ID_OK;
    let sel = choice.get_selection().unwrap_or(3).min(GRIDS.len() as u32 - 1);
    let pct = strength_s.value().clamp(1, 100);
    let len = lengths_c.get_value();
    dlg.destroy();
    if !ok {
        return;
    }
    with(rc, |a| {
        (a.s.quant_grid, a.s.quant_strength, a.s.quant_lengths) = (sel, pct as u32, len);
        a.mark_settings();
        let step = (ppq as u64 / GRIDS[sel as usize].1).max(1);
        let mut moved = 0;
        a.apply_edit(&tf!("{} quantisiert", label), |s| {
            if let Some(tr) = s.tracks.get_mut(track) {
                moved = crate::recorder::quantize(tr, step, pct as f64 / 100.0, len);
            }
        });
        a.select_track(track);
        a.message(&if moved == 1 { t("1 Note verschoben.").to_string() } else { tf!("{} Noten verschoben.", moved) }, true);
    });
}

pub(super) fn events_dialog(rc: &AppRc, frame: Frame) {    let Ok(Some((t, title, ppq))) = rc.try_borrow().map(|a| {
        let t = a.selected_track()?;
        Some((t, a.track_label(t), a.song.as_ref()?.ppq()))
    }) else {
        with(rc, |a| a.message(crate::i18n::t("Zuerst eine Datei laden und eine Spur auswählen."), true));
        return;
    };
    let heading = if title == tf!("Spur {}", t + 1) { title.clone() } else { tf!("Spur {}: {}", t + 1, title) };
    let dlg = dialog(&frame, &tf!("Ereignisse – {}", heading));
    let dip = |v: i32| dlg.from_dip_int(v);
    let hint = StaticText::builder(&dlg)
        .with_label(crate::i18n::t("Eingabetaste: bearbeiten, Einfg: neues Ereignis, Entf: löschen. Änderungen wirken sofort und lassen sich im Track-Editor mit Strg+Z rückgängig machen."))
        .build();
    hint.wrap(dip(760));
    let list_label = StaticText::builder(&dlg).with_label(crate::i18n::t("&Ereignisse:")).build();
    let list = ListCtrl::builder(&dlg)
        .with_style(ListCtrlStyle::Report | ListCtrlStyle::SingleSel | ListCtrlStyle::Virtual)
        .build();
    for (k, (name, w)) in [(tl!("Takt"), 90), (tl!("Zeit"), 90), (tl!("Art"), 150), (tl!("Kanal"), 50), (tl!("Beschreibung"), 380)]
        .into_iter()
        .enumerate()
    {
        list.insert_column(k as i64, crate::i18n::t(name), ListColumnFormat::Left, dip(w));
    }
    list.set_min_size(Size::new(dip(780), dip(380)));
    list.set_accessibility_label(crate::i18n::t("Ereignisse"));
    let mk = |l: &str| Button::builder(&dlg).with_label(l).build();
    let b_edit = mk(crate::i18n::t("&Bearbeiten …"));
    let b_new = mk(crate::i18n::t("&Neu …"));
    let b_del = mk(crate::i18n::t("&Löschen"));
    let b_play = mk(crate::i18n::t("Ab hier &abspielen"));

    let root = BoxSizer::builder(Orientation::Vertical).build();
    root.add(&hint, 0, SizerFlag::Expand | SizerFlag::All, dip(10));
    root.add(&list_label, 0, SizerFlag::Left | SizerFlag::Right, dip(10));
    root.add(&list, 1, SizerFlag::Expand | SizerFlag::All, dip(10));
    let br = BoxSizer::builder(Orientation::Horizontal).build();
    for b in [b_edit, b_new, b_del, b_play] {
        br.add(&b, 0, SizerFlag::Right, dip(6));
    }
    root.add_sizer(&br, 0, SizerFlag::Left | SizerFlag::Right | SizerFlag::Bottom, dip(10));
    root.add_sizer(&button_row(dlg, None, crate::i18n::t("&Schließen")), 0, SizerFlag::Expand | SizerFlag::Left | SizerFlag::Right | SizerFlag::Bottom, dip(10));
    finish(dlg, root);

    // Zeilen der Liste: (Index, Spaltentexte)
    type Rows = Vec<(usize, [String; 5])>;
    let rows: Rc<RefCell<Rows>> = Rc::new(RefCell::new(Vec::new()));
    {
        let rows = rows.clone();
        list.set_virtual_text_callback(move |item, col| {
            rows.borrow()
                .get(item as usize)
                .and_then(|(_, c)| c.get(col as usize).cloned())
                .unwrap_or_default()
        });
    }
    let selected = move || usize::try_from(list.get_first_selected_item()).ok();
    // Neu einlesen; danach die Zeile des Ereignisses `sel_event` (oder Zeile `fallback`) auswählen
    let fill: Rc<dyn Fn(Option<usize>, usize)> = {
        let rows = rows.clone();
        let h = rc.clone();
        Rc::new(move |sel_event: Option<usize>, fallback: usize| {
            let new = h
                .try_borrow()
                .ok()
                .and_then(|a| Some(event_rows(a.song.as_ref()?, a.timeline.as_ref()?, t)))
                .unwrap_or_default();
            let n = new.len();
            let row = sel_event.and_then(|ev| new.iter().position(|(i, _)| *i == ev)).unwrap_or(fallback.min(n.saturating_sub(1)));
            *rows.borrow_mut() = new;
            list.set_item_count(n as i64);
            if n > 0 {
                list.refresh_items(0, n as i64 - 1);
                let st = ListItemState::Selected | ListItemState::Focused;
                list.set_item_state(row as i64, st, st);
                list.ensure_visible(row as i64);
            }
        })
    };
    fill(None, 0);

    let event_at = {
        let rows = rows.clone();
        move |row: usize| rows.borrow().get(row).map(|(i, _)| *i)
    };
    let instruments = |h: &AppRc| h.try_borrow().ok().and_then(|a| Some(Instruments::new(a.timeline.clone()?, &a.fonts)));
    // Bearbeiten
    let edit: Rc<dyn Fn()> = {
        let h = rc.clone();
        let fill = fill.clone();
        let event_at = event_at.clone();
        Rc::new(move || {
            let Some(row) = selected() else { return };
            let Some(i) = event_at(row) else { return };
            let form = h.try_borrow().ok().and_then(|a| form_from_event(&a.song.as_ref()?.tracks.get(t)?.events, i, ppq));
            let Some(form) = form else {
                announce_in(&dlg, crate::i18n::t("Dieses Ereignis lässt sich nur löschen."));
                return;
            };
            let Some(ins) = instruments(&h) else { return };
            let Some(new) = event_form(&dlg, crate::i18n::t("Ereignis bearbeiten"), form, true, ppq, ins) else { return };
            let mut new_idx = None;
            with(&h, |a| {
                a.apply_edit(crate::i18n::t("Ereignis geändert"), |s| {
                    if let Some(tr) = s.tracks.get_mut(t) {
                        new_idx = Some(replace_event(&mut tr.events, Some(i), &new));
                    }
                });
            });
            fill(new_idx, row);
            list.set_focus();
        })
    };
    {
        let e1 = edit.clone();
        b_edit.on_click(move |_| e1());
        let e2 = edit.clone();
        list.on_item_activated(move |_| e2());
    }
    // Neu
    let insert: Rc<dyn Fn()> = {
        let h = rc.clone();
        let fill = fill.clone();
        let event_at = event_at.clone();
        Rc::new(move || {
            let (tick, ch) = h
                .try_borrow()
                .ok()
                .and_then(|a| {
                    let tr = a.song.as_ref()?.tracks.get(t)?;
                    let ch = tr.events.iter().find_map(|e| match &e.data {
                        EvData::Midi(d, _) => Some(d[0] & 0x0F),
                        _ => None,
                    });
                    let tick = selected().and_then(&event_at).and_then(|i| tr.events.get(i)).map(|e| e.tick);
                    Some((tick.unwrap_or(0), ch.unwrap_or(0)))
                })
                .unwrap_or((0, 0));
            let Some(ins) = instruments(&h) else { return };
            let Some(new) = event_form(&dlg, crate::i18n::t("Neues Ereignis"), EvForm::new(tick, ch, ppq), false, ppq, ins) else { return };
            let mut new_idx = None;
            with(&h, |a| {
                a.apply_edit(crate::i18n::t("Ereignis eingefügt"), |s| {
                    if let Some(tr) = s.tracks.get_mut(t) {
                        new_idx = Some(replace_event(&mut tr.events, None, &new));
                    }
                });
            });
            fill(new_idx, 0);
            list.set_focus();
            announce_in(&dlg, crate::i18n::t("Eingefügt"));
        })
    };
    {
        let insert = insert.clone();
        b_new.on_click(move |_| insert());
    }
    // Löschen
    let delete: Rc<dyn Fn()> = {
        let h = rc.clone();
        let fill = fill.clone();
        let event_at = event_at.clone();
        Rc::new(move || {
            let Some(row) = selected() else { return };
            let Some(i) = event_at(row) else { return };
            with(&h, |a| {
                a.apply_edit(crate::i18n::t("Ereignis gelöscht"), |s| {
                    if let Some(tr) = s.tracks.get_mut(t) {
                        if i < tr.events.len() {
                            let is_on = matches!(&tr.events[i].data, EvData::Midi(d, _) if d[0] & 0xF0 == 0x90 && d[2] > 0);
                            if let Some(j) = note_off_index(&tr.events, i).filter(|_| is_on) {
                                tr.events.remove(j);
                            }
                            tr.events.remove(i);
                        }
                    }
                });
            });
            fill(None, row);
            announce_in(&dlg, crate::i18n::t("Gelöscht"));
        })
    };
    {
        let delete = delete.clone();
        b_del.on_click(move |_| delete());
    }
    {
        let delete = delete.clone();
        let insert = insert.clone();
        on_list_key(&list, move |key, _, _| {
            match key {
                WXK_DELETE => delete(),
                WXK_INSERT => insert(),
                _ => return false,
            }
            true
        });
    }
    // Ab hier abspielen
    {
        let h = rc.clone();
        let event_at = event_at.clone();
        b_play.on_click(move |_| {
            let Some(i) = selected().and_then(&event_at) else { return };
            with(&h, |a| {
                let Some(tick) = a.song.as_ref().and_then(|s| s.tracks.get(t)).and_then(|tr| tr.events.get(i)).map(|e| e.tick) else {
                    return;
                };
                let Some(secs) = a.timeline.as_ref().map(|tl| tl.tick_to_secs(tick)) else { return };
                let ports = a.ports.clone();
                let mut e = lock(&a.shared);
                e.seek(secs, &ports);
                e.play(&ports);
            });
            list.set_focus();
        });
    }

    list.set_focus();
    dlg.show_modal();
    list.clear_virtual_text_callback();
    dlg.destroy();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(tick: u64, data: EvData) -> TEvent {
        TEvent { tick, data }
    }

    fn track() -> Vec<TEvent> {
        vec![
            ev(0, EvData::Midi([0x90, 60, 100], 2)),
            ev(100, EvData::Midi([0xB0, 7, 90], 2)),
            ev(480, EvData::Midi([0x80, 60, 0], 2)),
            ev(480, EvData::Midi([0x90, 62, 80], 2)),
            ev(960, EvData::Midi([0x90, 62, 0], 2)),
            ev(960, EvData::Meta(0x2F, vec![].into())),
        ]
    }

    #[test]
    fn note_off_is_found() {
        let t = track();
        assert_eq!(note_off_index(&t, 0), Some(2));
        assert_eq!(note_off_index(&t, 3), Some(4), "Note-On mit Anschlag 0 zählt als Note-Off");
    }

    #[test]
    fn editing_a_note_moves_its_note_off() {
        let mut t = track();
        let mut f = form_from_event(&t, 0, 480).unwrap();
        assert_eq!((f.kind == EvKind::Note, f.key, f.vel, f.len), (true, 60, 100, 480));
        f.tick = 200;
        f.len = 100;
        f.key = 61;
        let i = replace_event(&mut t, Some(0), &f);
        assert_eq!(t[i].tick, 200);
        assert_eq!(t[i].data, EvData::Midi([0x90, 61, 100], 2));
        assert_eq!(note_off_index(&t, i).map(|j| t[j].tick), Some(300));
        assert_eq!(t.len(), 6, "alte Note samt Note-Off ersetzt, nichts verdoppelt");
        assert!(matches!(t.last().unwrap().data, EvData::Meta(0x2F, _)), "Spurende bleibt am Schluss");
        assert!(t.windows(2).all(|w| w[0].tick <= w[1].tick));
    }

    #[test]
    fn new_events_are_sorted_in() {
        let mut t = track();
        let mut f = EvForm::new(480, 0, 480);
        f.kind = EvKind::Cc;
        f.cc = 10;
        f.val = 0;
        let i = replace_event(&mut t, None, &f);
        assert_eq!(i, 4, "hinter Ereignisse mit gleichem Tick");
        assert!(t.windows(2).all(|w| w[0].tick <= w[1].tick));
        // Note hinter dem Spurende: Spurende wandert mit, Reihenfolge bleibt sortiert
        let mut n = EvForm::new(2000, 0, 480);
        n.len = 240;
        replace_event(&mut t, None, &n);
        assert!(matches!(t.last().unwrap().data, EvData::Meta(0x2F, _)));
        assert_eq!(t.last().unwrap().tick, 2240);
        assert!(t.windows(2).all(|w| w[0].tick <= w[1].tick));
    }

    #[test]
    fn forms_reproduce_events() {
        let cases = [
            EvData::Midi([0xB3, 74, 20], 2),
            EvData::Midi([0xC3, 41, 0], 1),
            EvData::Midi([0xE3, 0, 0x40], 2),
            EvData::Midi([0xE3, 0x7F, 0x7F], 2),
            EvData::Midi([0xD3, 55, 0], 1),
            EvData::Meta(0x51, vec![0x07, 0xA1, 0x20].into()),
            EvData::Meta(5, midifile::encode_text("Grüße").into()),
            EvData::Meta(6, b"Refrain".to_vec().into()),
        ];
        for data in cases {
            let t = vec![ev(42, data.clone())];
            let f = form_from_event(&t, 0, 480).unwrap();
            let back = form_to_events(&f);
            assert_eq!(back.len(), 1);
            assert_eq!((back[0].tick, &back[0].data), (42, &data));
        }
        // nicht bearbeitbar
        assert!(form_from_event(&[ev(0, EvData::SysEx(vec![0xF0, 0xF7].into()))], 0, 480).is_none());
    }

    #[test]
    fn bar_and_beat() {
        assert_eq!(bar_beat(&[], 480, 0), "1.1.000");
        assert_eq!(bar_beat(&[], 480, 480), "1.2.000");
        assert_eq!(bar_beat(&[], 480, 2000), "2.1.080");
        let sigs = [(0, 4, 4), (1920, 3, 4)];
        assert_eq!(bar_beat(&sigs, 480, 1920), "2.1.000");
        assert_eq!(bar_beat(&sigs, 480, 3360), "3.1.000");
        assert_eq!(bar_beat(&[(0, 6, 8)], 480, 240), "1.2.000");
        assert_eq!(fmt_ms(61.5), "1:01,500");
    }
}
