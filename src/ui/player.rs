//! Reiter „MIDI-Player“: Transport, Suche, Wiedergabeliste und Dateiangaben.
//! Aufgebaut wie der MOD Player; alles zum Bearbeiten liegt im Track-Editor (editor.rs).

use super::*;
use crate::gm;
use crate::midifile::{self, TlKind};
use crate::playlist::{self, Checker};
use crate::playtree::{self, Sel, SortKey};
use std::collections::HashSet;
use std::path::Path;
use wxdragon::accessible::AccRole;

#[derive(Clone, Copy)]
pub(crate) struct PlayerW {
    pub panel: Panel,
    pub out: Choice,
    pub headline: StaticText,
    pub subline: StaticText,
    pub play: Button,
    pub pos: Slider,
    pub time: StaticText,
    pub vol: Slider,
    pub tempo: SpinCtrl,
    pub transpose: SpinCtrl,
    pub mixer: CheckBox,
    pub channels: Button,
    pub search: TextCtrl,
    pub tree: TreeCtrl,
    pub info: TextCtrl,
    pub lyric: StaticText,
    pub buttons: [Button; 4],
}

// Reihenfolge in `buttons`
const B_PREV: usize = 0;
const B_STOP: usize = 1;
const B_NEXT: usize = 2;
const B_EDITOR: usize = 3;

pub(crate) struct Entry {
    pub path: PathBuf,
    pub name: String,
    /// Titel aus der Datei (Spurname der ersten Spur), sonst leer
    pub title: String,
    pub duration: Option<f64>,
    pub kind: String,
    pub error: Option<String>,
    /// Gerade nicht auffindbar (USB-Stick, anderer Computer): ausgeblendet, aber gespeichert
    pub missing: bool,
}

impl Entry {
    fn new(path: PathBuf) -> Entry {
        let name = path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
        Entry { path, name, title: String::new(), duration: None, kind: String::new(), error: None, missing: false }
    }
}

/// Beschriftung eines Ordners im Baum: Name und Zahl aller Titel darin
fn folder_label(name: &str, files: usize) -> String {
    if files == 1 {
        tf!("{}, 1 Titel", name)
    } else {
        tf!("{}, {} Titel", name, files)
    }
}

/// Sortierungen im Kontextmenü der Wiedergabeliste (IDs ab `ID_SORT_NAME`): Name in den
/// Einstellungen, Menüeintrag, Wort für die Ansage
const SORTS: [(&str, &str, &str); 6] = [
    ("name", tl!("Nach &Name"), tl!("nach Name")),
    ("title", tl!("Nach &Titel aus der Datei"), tl!("nach Titel")),
    ("date", tl!("Nach &Datum"), tl!("nach Datum")),
    ("duration", tl!("Nach Da&uer"), tl!("nach Dauer")),
    ("size", tl!("Nach &Größe"), tl!("nach Größe")),
    ("format", tl!("Nach &Format"), tl!("nach Format")),
];

/// Untermenü „Sortieren“; die zuletzt gewählte Sortierung und Richtung haben ein Häkchen.
/// Jeder Eintrag sortiert sofort.
fn sort_menu(by: &str, desc: bool) -> Menu {
    let m = Menu::builder().build();
    for (k, (code, label, _)) in SORTS.iter().enumerate() {
        super::checkable(&m, ID_SORT_NAME + k as i32, label, "", ItemKind::Radio).check(*code == by);
    }
    m.append_separator();
    super::checkable(&m, ID_SORT_ASC, tl!("&Aufsteigend"), "", ItemKind::Radio).check(!desc);
    super::checkable(&m, ID_SORT_DESC, tl!("A&bsteigend"), "", ItemKind::Radio).check(desc);
    m.append_separator();
    super::item(&m, ID_SORT_ALL, tl!("Ganze &Liste sortieren"), "");
    m
}

/// Sortierschlüssel aller Einträge für eine Sortierung aus `SORTS`. Datum und Größe kommen von
/// der Platte, bei Titeln in einem ZIP-Archiv aus dem Archiv (jedes Archiv nur einmal gelesen).
/// Unbekanntes (fehlende Datei, noch keine Dauer, kein Titel) ist `None` und kommt ans Ende.
fn sort_keys(entries: &[Entry], code: &str) -> Vec<Option<SortKey>> {
    let mut zips: HashMap<PathBuf, HashMap<String, (u64, Option<f64>)>> = HashMap::new();
    let mut stat = |p: &Path| -> Option<(u64, Option<f64>)> {
        match crate::archive::split(p) {
            Some((zip, name)) => zips.entry(zip).or_insert_with_key(|z| crate::archive::member_stats(z)).get(&name.to_lowercase()).copied(),
            None => {
                let m = std::fs::metadata(p).ok()?;
                let secs = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs_f64());
                Some((m.len(), secs))
            }
        }
    };
    entries
        .iter()
        .map(|e| match code {
            "title" => Some(e.title.trim()).filter(|t| !t.is_empty()).map(|t| SortKey::Text(t.to_string())),
            "date" => stat(&e.path).and_then(|s| s.1).map(SortKey::Num),
            "duration" => e.duration.map(SortKey::Num),
            "size" => stat(&e.path).map(|s| SortKey::Num(s.0 as f64)),
            "format" => {
                let ext = e.path.extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default();
                Some(SortKey::Text(format!("{ext}\u{1}{}", e.name)))
            }
            _ => Some(SortKey::Text(e.name.clone())),
        })
        .collect()
}

/// Titel für die Liste: sehr lange „Titel“ sind meist Copyright-Texte und werden weggelassen
fn list_title(song: &Song) -> String {
    let t = song.texts().title;
    let t = t.trim();
    if t.chars().count() > 80 {
        String::new()
    } else {
        t.to_string()
    }
}

pub(super) fn build(nb: &Notebook, s: &Settings) -> (PlayerW, Panel) {
    let panel = Panel::builder(nb).build();
    panel.set_accessibility_role(AccRole::Pane);
    let dip = |v: i32| panel.from_dip_int(v);
    let label = |t: &str| StaticText::builder(&panel).with_label(t).build();

    // Reihenfolge der Erzeugung = Tab-Reihenfolge; Beschriftung jeweils direkt davor.
    // Die Knöpfe nennen ihr Strg-Kürzel statt einer Alt-Zugriffstaste, wie in jedem Player.
    let out_label = label(t("Aus&gang:"));
    let out = Choice::builder(&panel).build();
    let headline = StaticText::builder(&panel).with_label(t("Keine Datei geladen")).build();
    if let Some(f) = Font::builder().with_face_name("Segoe UI").with_point_size(13).with_weight(FontWeight::Bold).build() {
        headline.set_font(&f);
    }
    let subline = label("");
    for t in [headline, subline] {
        t.set_min_size(Size::new(dip(120), -1));
    }
    let prev = Button::builder(&panel).with_label(t("Vorherige (Strg+B)")).build();
    let play = Button::builder(&panel).with_label(t("Abspielen (Strg+P)")).build();
    let stop = Button::builder(&panel).with_label(t("Stopp (Strg+S)")).build();
    let next = Button::builder(&panel).with_label(t("Nächste (Strg+F)")).build();
    let editor = Button::builder(&panel).with_label(t("Track-Editor … (Strg+D)")).build();
    editor.set_tooltip(t("Spuren bearbeiten, Ereignisse ändern und speichern – im eigenen Fenster"));
    let pos_label = label(t("P&osition:"));
    let pos = Slider::builder(&panel).with_min_value(0).with_max_value(1).with_value(0).with_natural_keys(true).build();
    let time = label("0:00 / 0:00");
    time.set_min_size(Size::new(dip(110), -1));
    let vol_label = label(t("Lautstär&ke:"));
    let vol_pct = (s.volume * 100.0).round() as i32;
    let vol = Slider::builder(&panel).with_min_value(0).with_max_value(100).with_value(vol_pct).with_natural_keys(true).build();
    vol.set_min_size(Size::new(dip(130), -1));
    let tempo_label = label(t("T&empo (%):"));
    let tempo = SpinCtrl::builder(&panel).with_range(25, 400).with_initial_value(s.speed_percent as i32).build();
    let transpose_label = label(t("T&ransponieren (Halbtöne):"));
    let transpose = SpinCtrl::builder(&panel).with_range(-24, 24).with_initial_value(s.transpose).build();
    let mixer = CheckBox::builder(&panel).with_label(t("Kanal&mixer an")).with_value(s.mix.on).build();
    let channels = Button::builder(&panel).with_label(t("Ka&näle einstellen …")).build();

    let search_label = label(t("&Suchen:"));
    let search = TextCtrl::builder(&panel).build();
    let list_label = label(t("Wiedergabe&liste:"));
    // Ordner und ZIP-Archive als Knoten, die Titel darunter (playtree.rs)
    let tree = TreeCtrl::builder(&panel)
        .with_style(TreeCtrlStyle::HasButtons | TreeCtrlStyle::LinesAtRoot | TreeCtrlStyle::HideRoot | TreeCtrlStyle::Single)
        .build();

    let info_label = label(t("Info und Liedte&xt:"));
    let info = TextCtrl::builder(&panel)
        .with_style(TextCtrlStyle::MultiLine | TextCtrlStyle::ReadOnly)
        .build();
    let lyric = label("");

    pos.set_accessibility_label(t("Position"));
    vol.set_accessibility_label(t("Lautstärke"));
    search.set_accessibility_label(t("Suchen"));
    tree.set_accessibility_label(t("Wiedergabeliste"));
    info.set_accessibility_label(t("Info und Liedtext"));

    // --- Layout ---
    let root = BoxSizer::builder(Orientation::Vertical).build();
    let row = BoxSizer::builder(Orientation::Horizontal).build();
    row.add(&out_label, 0, SizerFlag::AlignCenterVertical | SizerFlag::Right, dip(6));
    row.add(&out, 1, SizerFlag::AlignCenterVertical, 0);
    root.add_sizer(&row, 0, SizerFlag::Expand | SizerFlag::All, dip(8));
    root.add(&headline, 0, SizerFlag::Expand | SizerFlag::Left | SizerFlag::Right, dip(8));
    root.add(&subline, 0, SizerFlag::Expand | SizerFlag::Left | SizerFlag::Right | SizerFlag::Bottom, dip(8));

    let tr = BoxSizer::builder(Orientation::Horizontal).build();
    for b in [prev, play, stop, next] {
        tr.add(&b, 0, SizerFlag::AlignCenterVertical | SizerFlag::Right, dip(4));
    }
    tr.add_stretch_spacer(1);
    tr.add(&editor, 0, SizerFlag::AlignCenterVertical, 0);
    root.add_sizer(&tr, 0, SizerFlag::Expand | SizerFlag::Left | SizerFlag::Right | SizerFlag::Bottom, dip(8));

    let pr = BoxSizer::builder(Orientation::Horizontal).build();
    pr.add(&pos_label, 0, SizerFlag::AlignCenterVertical | SizerFlag::Right, dip(6));
    pr.add(&pos, 1, SizerFlag::AlignCenterVertical, 0);
    pr.add(&time, 0, SizerFlag::AlignCenterVertical | SizerFlag::Left | SizerFlag::Right, dip(6));
    pr.add(&vol_label, 0, SizerFlag::AlignCenterVertical | SizerFlag::Right, dip(4));
    pr.add(&vol, 0, SizerFlag::AlignCenterVertical, 0);
    root.add_sizer(&pr, 0, SizerFlag::Expand | SizerFlag::Left | SizerFlag::Right | SizerFlag::Bottom, dip(8));

    let opts = BoxSizer::builder(Orientation::Horizontal).build();
    let lf = SizerFlag::AlignCenterVertical | SizerFlag::Right;
    opts.add(&tempo_label, 0, lf, dip(4));
    opts.add(&tempo, 0, lf, dip(16));
    opts.add(&transpose_label, 0, lf, dip(4));
    opts.add(&transpose, 0, lf, dip(16));
    opts.add(&mixer, 0, lf, dip(6));
    opts.add(&channels, 0, lf, 0);
    root.add_sizer(&opts, 0, SizerFlag::Expand | SizerFlag::Left | SizerFlag::Right | SizerFlag::Bottom, dip(8));

    let body = BoxSizer::builder(Orientation::Horizontal).build();
    let left = BoxSizer::builder(Orientation::Vertical).build();
    let srow = BoxSizer::builder(Orientation::Horizontal).build();
    srow.add(&search_label, 0, SizerFlag::AlignCenterVertical | SizerFlag::Right, dip(6));
    srow.add(&search, 1, SizerFlag::AlignCenterVertical, 0);
    left.add_sizer(&srow, 0, SizerFlag::Expand | SizerFlag::Bottom, dip(8));
    left.add(&list_label, 0, SizerFlag::Bottom, dip(3));
    left.add(&tree, 1, SizerFlag::Expand, 0);
    body.add_sizer(&left, 3, SizerFlag::Expand | SizerFlag::Right, dip(10));

    let right = BoxSizer::builder(Orientation::Vertical).build();
    right.add(&info_label, 0, SizerFlag::Bottom, dip(3));
    right.add(&info, 1, SizerFlag::Expand | SizerFlag::Bottom, dip(4));
    right.add(&lyric, 0, SizerFlag::Expand, 0);
    body.add_sizer(&right, 2, SizerFlag::Expand, 0);
    root.add_sizer(&body, 1, SizerFlag::Expand | SizerFlag::Left | SizerFlag::Right | SizerFlag::Bottom, dip(8));
    panel.set_sizer(root, true);

    let w = PlayerW {
        panel,
        out,
        headline,
        subline,
        play,
        pos,
        time,
        vol,
        tempo,
        transpose,
        mixer,
        channels,
        search,
        tree,
        info,
        lyric,
        buttons: [prev, stop, next, editor],
    };
    (w, panel)
}

pub(super) fn bind(rc: &AppRc, frame: Frame) {
    let w = rc.borrow().pw;
    let ids = [
        (w.play, ID_PLAY_PAUSE),
        (w.buttons[B_PREV], ID_PREV),
        (w.buttons[B_STOP], ID_STOP),
        (w.buttons[B_NEXT], ID_NEXT),
        (w.buttons[B_EDITOR], ID_EDITOR),
        (w.channels, ID_MIXER_CHANNELS),
    ];
    for (b, id) in ids {
        let h = rc.clone();
        b.on_click(move |_| dispatch(&h, frame, id));
    }
    {
        let h = rc.clone();
        w.out.on_selection_changed(move |_| {
            with(&h, |a| a.player_output_selected());
        });
    }
    {
        let h = rc.clone();
        w.pos.on_slider(move |e| {
            with(&h, |a| {
                a.seek_to(e.get_value() as f64);
                a.sync_pos_slider(false);
            });
        });
        let h = rc.clone();
        w.pos.on_key_down(move |e| {
            let handled = match &e {
                WindowEventData::Keyboard(k) if !k.control_down() && !k.alt_down() => {
                    let code = k.get_key_code().unwrap_or(0);
                    with(&h, |a| a.pos_key(code)).unwrap_or(false)
                }
                _ => false,
            };
            // wxDragon reicht jedes Ereignis weiter, das nicht ausdrücklich verbraucht wird
            e.skip(!handled);
        });
        let h = rc.clone();
        w.pos.on_set_focus(move |e| {
            with(&h, |a| a.sync_pos_slider(false));
            e.skip(true);
        });
    }
    {
        let h = rc.clone();
        w.vol.on_slider(move |e| {
            with(&h, |a| a.set_volume_pct(e.get_value(), false));
        });
    }
    {
        let h = rc.clone();
        w.tempo.on_value_changed(move |e| {
            let v = e.get_value();
            with(&h, |a| a.set_speed(v));
        });
        let h = rc.clone();
        w.transpose.on_value_changed(move |e| {
            let v = e.get_value();
            with(&h, |a| a.set_transpose(v));
        });
        // Den neuen Zustand meldet das Kontrollkästchen selbst
        let h = rc.clone();
        w.mixer.on_toggled(move |e| {
            let v = e.is_checked();
            with(&h, |a| a.set_mix(|m| m.on = v));
        });
    }
    {
        let h = rc.clone();
        w.search.on_text_updated(move |_| {
            with(&h, |a| {
                a.filter = a.pw.search.get_value();
                let keep = a.ptree.selection();
                a.rebuild_playlist(keep);
                a.search_changed = Some(Instant::now());
            });
        });
        let h = rc.clone();
        w.search.on_key_down(move |e| {
            let handled = match &e {
                WindowEventData::Keyboard(k) if !k.control_down() && !k.alt_down() => {
                    let code = k.get_key_code().unwrap_or(0);
                    with(&h, |a| a.search_key(code)).unwrap_or(false)
                }
                _ => false,
            };
            // wxDragon reicht jedes Ereignis weiter, das nicht ausdrücklich verbraucht wird
            e.skip(!handled);
        });
    }
    {
        // Bei sehr langen Listen kommt der Inhalt eines Ordners erst jetzt in den Baum
        let h = rc.clone();
        w.tree.on_item_expanding(move |e| {
            if let Some(it) = e.get_item() {
                with(&h, |a| a.ptree.expanding(&it));
            }
        });
        // Eingabetaste oder Doppelklick: den Titel abspielen, bei einem Ordner seinen ersten.
        // Verbraucht, damit ein Doppelklick den Ordner nicht nebenbei auf- oder zuklappt.
        let h = rc.clone();
        w.tree.on_item_activated(move |e| {
            let item = e.get_item();
            with(&h, |a| {
                let first = item.and_then(|it| a.ptree.node_of(&it)).and_then(|n| a.ptree.entries_under(n).first().copied());
                if let Some(i) = first {
                    a.play_entry(i, false);
                }
            });
            e.event.skip(false);
        });
        // Leertaste hier verbrauchen: sonst meldet wxWidgets sie zusätzlich als Aktivierung
        let h = rc.clone();
        on_list_key(&w.tree, move |key, ctrl, shift| {
            match key {
                WXK_DELETE => dispatch(&h, frame, ID_PLAYLIST_REMOVE),
                WXK_SPACE if !ctrl && !shift => dispatch(&h, frame, ID_PLAY_PAUSE),
                _ => return false,
            }
            true
        });
        let h = rc.clone();
        let tree = w.tree;
        tree.bind_internal(EventType::CONTEXT_MENU, move |_e| {
            let sort = h.try_borrow().ok().filter(|a| a.ptree.selected().is_some()).map(|a| (a.s.playlist_sort.clone(), a.s.playlist_sort_desc));
            let Some((by, desc)) = sort else { return };
            // Bei einem Ordner: ersten Titel abspielen, Ordner zeigen, Ordner sortieren, ganzen
            // Ordner entfernen; bei einem Titel sortiert „Sortieren“ seinen Ordner
            let mut menu = Menu::builder().build();
            super::item(&menu, ID_PLAYLIST_PLAY, tl!("&Abspielen"), "");
            super::item(&menu, ID_PLAYLIST_REVEAL, tl!("Im E&xplorer zeigen"), "");
            let _ = menu.append_submenu(sort_menu(&by, desc), t("&Sortieren"), "");
            menu.append_separator();
            super::item(&menu, ID_PLAYLIST_REMOVE, tl!("Aus der Liste &entfernen"), "");
            tree.popup_menu(&mut menu, None);
        });
    }
}

/// Öffnet den Ordner der Datei im Explorer und markiert sie dort
fn reveal(path: &Path) {
    use std::os::windows::process::CommandExt;
    let path = crate::archive::on_disk(path);
    let _ = std::process::Command::new("explorer.exe").raw_arg(format!("/select,\"{}\"", path.display())).spawn();
}

// ---------- Dialoge (ohne gehaltene Sperre aufgerufen) ----------

pub(super) fn midi_wildcard() -> String {
    let pat: Vec<String> = midifile::EXTENSIONS.iter().map(|e| format!("*.{e}")).collect();
    let pat = pat.join(";") + ";*.zip";
    format!("{} ({pat})|{pat}|{} (*.*)|*.*", t("MIDI-Dateien"), t("Alle Dateien"))
}

pub(super) fn open_files(rc: &AppRc, frame: Frame, play: bool) {
    let Ok(dir) = rc.try_borrow().map(|a| a.s.last_dir.clone()) else { return };
    let mut b = FileDialog::builder(&frame)
        .with_message(if play { t("MIDI-Datei öffnen") } else { t("Zur Wiedergabeliste hinzufügen") })
        .with_wildcard(&midi_wildcard())
        .with_style(FileDialogStyle::Open | FileDialogStyle::FileMustExist | FileDialogStyle::Multiple);
    if let Some(d) = &dir {
        b = b.with_default_dir(&d.to_string_lossy());
    }
    let dlg = b.build();
    if dlg.show_modal() != ID_OK {
        return;
    }
    let paths: Vec<PathBuf> = dlg.get_paths().into_iter().map(PathBuf::from).collect();
    with(rc, |a| {
        if let Some(parent) = paths.first().and_then(|p| p.parent()) {
            a.s.last_dir = Some(parent.to_path_buf());
        }
        a.add_paths(&paths, play);
    });
}

pub(super) fn add_folder(rc: &AppRc, frame: Frame) {
    let Ok(dir) = rc.try_borrow().map(|a| a.s.last_dir.clone()) else { return };
    let start = dir.map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
    let dlg = DirDialog::builder(&frame, t("Ordner mit MIDI-Dateien hinzufügen"), &start).build();
    if dlg.show_modal() != ID_OK {
        return;
    }
    let Some(path) = dlg.get_path().map(PathBuf::from) else { return };
    with(rc, |a| {
        a.s.last_dir = Some(path.clone());
        let play = a.current.is_none();
        a.add_paths(&[path], play);
    });
}

pub(super) fn save_as(rc: &AppRc, _frame: Frame) {
    with(rc, |a| {
        a.save_as_dialog();
    });
}

pub(super) fn goto_position(rc: &AppRc, frame: Frame) {
    let Ok(Some((pos, dur))) = rc.try_borrow().map(|a| lock(&a.shared).position()) else { return };
    let dlg = TextEntryDialog::builder(&frame, &tf!("Zeit eingeben, z. B. 1:30 (Länge {}):", fmt_time(dur)), t("Gehe zu Position"))
        .with_default_value(&fmt_time(pos))
        .build();
    if dlg.show_modal() != ID_OK {
        return;
    }
    let text = dlg.get_value().unwrap_or_default();
    with(rc, |a| match parse_time(&text) {
        Some(s) => {
            a.seek_to(s);
            a.sync_pos_slider(false);
            a.announce(&tf!("Position {}", speak_time(s.min(dur))));
        }
        None => a.message(t("Ungültige Zeitangabe. Beispiel: 1:30"), true),
    });
}

fn playlist_wildcard() -> String {
    format!("{} (*.m3u8;*.m3u)|*.m3u8;*.m3u|{} (*.*)|*.*", t("Wiedergabelisten"), t("Alle Dateien"))
}

/// Die Wiedergabeliste als Datei speichern, mit allen Einträgen, auch den ausgeblendeten
pub(super) fn export_playlist(rc: &AppRc, frame: Frame) {
    let Ok((items, dir)) = rc.try_borrow().map(|a| {
        let item = |e: &Entry| playlist::Item {
            path: e.path.clone(),
            title: if e.title.is_empty() { e.name.clone() } else { e.title.clone() },
            secs: e.duration,
        };
        (a.entries.iter().map(item).collect::<Vec<_>>(), a.s.last_dir.clone())
    }) else {
        return;
    };
    if items.is_empty() {
        with(rc, |a| a.message(t("Die Wiedergabeliste ist leer."), true));
        return;
    }
    let mut b = FileDialog::builder(&frame)
        .with_message(t("Wiedergabeliste exportieren"))
        .with_wildcard(&playlist_wildcard())
        .with_default_file(&format!("{}.m3u8", t("Wiedergabeliste")))
        .with_style(FileDialogStyle::Save | FileDialogStyle::OverwritePrompt);
    if let Some(d) = &dir {
        b = b.with_default_dir(&d.to_string_lossy());
    }
    let dlg = b.build();
    if dlg.show_modal() != ID_OK {
        return;
    }
    let Some(mut path) = dlg.get_path().map(PathBuf::from) else { return };
    if !playlist::is_playlist(&path) {
        let mut name = path.into_os_string();
        name.push(".m3u8");
        path = name.into();
    }
    let text = match playlist::write(&path, &items) {
        Ok(()) => tf!("Wiedergabeliste exportiert, Einträge: {}.", items.len()),
        Err(e) => tf!("Die Wiedergabeliste konnte nicht gespeichert werden: {}", e),
    };
    with(rc, |a| a.message(&text, true));
}

pub(super) fn import_dialog(rc: &AppRc, frame: Frame) {
    let Ok(dir) = rc.try_borrow().map(|a| a.s.last_dir.clone()) else { return };
    let mut b = FileDialog::builder(&frame)
        .with_message(t("Wiedergabeliste importieren"))
        .with_wildcard(&playlist_wildcard())
        .with_style(FileDialogStyle::Open | FileDialogStyle::FileMustExist);
    if let Some(d) = &dir {
        b = b.with_default_dir(&d.to_string_lossy());
    }
    let dlg = b.build();
    if dlg.show_modal() != ID_OK {
        return;
    }
    if let Some(p) = dlg.get_path().map(PathBuf::from) {
        import_playlist(rc, frame, &p, false);
    }
}

/// Liste einlesen; die gelesene Datei bleibt immer, wie sie ist. Was es hier gerade nicht gibt,
/// kommt ausgeblendet mit. `play`: die erste Datei spielen, wenn noch nichts geladen ist.
pub(super) fn import_playlist(rc: &AppRc, frame: Frame, file: &Path, play: bool) {
    let name = file.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
    let all = match playlist::read(file) {
        Ok(v) => v,
        Err(e) => {
            with(rc, |a| a.message(&tf!("„{}“ konnte nicht geladen werden: {}", name, e), true));
            return;
        }
    };
    let all: Vec<PathBuf> = all.into_iter().filter(|p| midifile::is_midi_file(p)).collect();
    if all.is_empty() {
        with(rc, |a| a.message(&tf!("In „{}“ stehen keine MIDI-Dateien.", name), true));
        return;
    }
    let Ok(empty) = rc.try_borrow().map(|a| a.entries.is_empty()) else { return };
    let replace = empty || {
        let text = tf!("Einträge in „{}“: {}.\n\nDie bisherige Wiedergabeliste ersetzen oder unten anhängen?", name, all.len());
        match ask_choice(&frame, &text, t("Wiedergabeliste importieren"), t("&Ersetzen"), t("&Anhängen")) {
            Some(r) => r,
            None => return,
        }
    };
    let mut check = Checker::default();
    let missing: HashSet<PathBuf> = all.iter().filter(|p| check.missing(p)).cloned().collect();
    with(rc, |a| {
        if replace {
            if !a.confirm_discard() {
                return;
            }
            a.unload();
            a.empty_list();
        }
        // Wie die Liste entstand, steht nicht in der Datei: Ordner wie bei alten Listen erraten
        for r in playtree::infer_roots(&all.iter().map(|p| p.as_path()).collect::<Vec<_>>()) {
            playtree::add_root(&mut a.roots, &r);
        }
        let mut text = tf!("Wiedergabeliste importiert, Einträge: {}.", all.len());
        if !missing.is_empty() {
            text += " ";
            text += &tf!("Ausgeblendet, weil nicht gefunden: {}. F5 prüft erneut.", missing.len());
        }
        let first = a.add_entries(all, &missing);
        a.message(&text, true);
        if let (true, None, Some(i)) = (play, a.loaded(), first) {
            a.play_entry(i, false);
        }
    });
}

pub(super) fn clear_playlist(rc: &AppRc, frame: Frame) {
    let Ok((all, hidden)) = rc.try_borrow().map(|a| (a.entries.len(), a.entries.iter().filter(|e| e.missing).count())) else { return };
    if all == 0 {
        return;
    }
    let text = if hidden == 0 {
        t("Alle Dateien aus der Wiedergabeliste entfernen?\n\nDie Dateien selbst bleiben erhalten.").to_string()
    } else {
        tf!("Alle Dateien aus der Wiedergabeliste entfernen, auch die ausgeblendeten ({}), die gerade nicht gefunden werden?\n\nDie Dateien selbst bleiben erhalten.", hidden)
    };
    if !ask_yes_no(frame, &text, t("Wiedergabeliste leeren")) {
        return;
    }
    with(rc, |a| {
        if !a.confirm_discard() {
            return;
        }
        a.unload();
        a.empty_list();
        a.rebuild_playlist(None);
        a.sync_playlist_settings();
        a.message(t("Wiedergabeliste geleert."), true);
    });
}

pub(super) fn delete_track(rc: &AppRc, frame: Frame) {
    let Ok(Some((t, name))) = rc.try_borrow().map(|a| a.selected_track().map(|t| (t, a.track_label(t)))) else {
        return;
    };
    if !ask_yes_no(
        frame,
        &tf!("Spur {} „{}“ löschen?\n\nMit Strg+Z lässt sich das rückgängig machen.", t + 1, name),
        crate::i18n::t("Spur löschen"),
    ) {
        return;
    }
    with(rc, |a| {
        {
            let mut e = lock(&a.shared);
            if let Some(seq) = e.seq.as_mut() {
                if t < seq.mute.len() {
                    seq.mute.remove(t);
                    seq.solo.remove(t);
                }
            }
        }
        a.apply_edit(&tf!("Spur {} gelöscht", t + 1), |s| {
            s.tracks.remove(t);
        });
        let n = a.song.as_ref().map(|s| s.tracks.len()).unwrap_or(0);
        if n > 0 {
            a.select_track(t.min(n - 1));
        }
        a.announce(&tf!("Spur {} gelöscht", t + 1));
    });
}

pub(super) fn scale_tempo(rc: &AppRc, frame: Frame) {
    if rc.try_borrow().map(|a| a.song.is_none()).unwrap_or(true) {
        return;
    }
    let dlg = TextEntryDialog::builder(
        &frame,
        t("Neues Tempo in Prozent des bisherigen (z. B. 120 für schneller, 80 für langsamer):"),
        t("Tempo der Datei ändern"),
    )
    .with_default_value("100")
    .build();
    if dlg.show_modal() != ID_OK {
        return;
    }
    let text = dlg.get_value().unwrap_or_default();
    with(rc, |a| match text.trim().trim_end_matches('%').trim().replace(',', ".").parse::<f64>() {
        Ok(p) if (5.0..=1000.0).contains(&p) => {
            a.apply_edit(&tf!("Tempo {} %", p), |s| s.scale_tempo(p / 100.0));
            a.message(&tf!("Tempo auf {} Prozent geändert.", p), true);
        }
        _ => a.message(t("Bitte eine Zahl zwischen 5 und 1000 eingeben."), true),
    });
}

impl App {
    // ---------- Anfangszustand ----------

    pub(super) fn player_init(&mut self, args: &[PathBuf]) {
        self.fill_player_outputs();
        let list = std::mem::take(&mut self.s.playlist);
        self.entries = list.into_iter().map(|p| self.new_entry(p)).collect();
        self.roots = match self.s.playlist_roots.take() {
            Some(r) => r,
            // Ältere Einstellungen ohne Wurzeln: erraten, wie die Liste entstand
            None => playtree::infer_roots(&self.entries.iter().map(|e| e.path.as_path()).collect::<Vec<_>>()),
        };
        self.ptree.full_paths = self.s.tree_full_paths;
        self.s.current = self.s.current.filter(|&c| c < self.entries.len());
        self.regroup();
        self.scan_all(false);
        let keep = self.s.current.map(Sel::File);
        self.rebuild_playlist(keep);
        self.s.playlist = self.entries.iter().map(|e| e.path.clone()).collect();
        self.s.playlist_roots = Some(self.roots.clone());
        self.set_volume_pct((self.s.volume * 100.0).round() as i32, false);
        lock(&self.shared).set_mix(self.s.mix.clone(), &self.ports);
        self.sync_mixer();
        if !args.is_empty() {
            // SoundFonts und .vmssf-Listen in die SoundFont-Liste, alles andere abspielen
            self.dropped(args.to_vec(), true);
        }
        self.show_song_info();
        self.update_transport();
    }

    pub(super) fn fill_player_outputs(&mut self) {
        let c = self.pw.out;
        c.clear();
        c.append(crate::i18n::t("Interner SoundFont-Synthesizer"));
        let mut sel = 0;
        for (i, name) in crate::midiio::output_ports().into_iter().enumerate() {
            if self.s.player_output == Output::Port(name.clone()) {
                sel = i as u32 + 1;
            }
            c.append(&Output::Port(name).label());
        }
        c.set_selection(sel);
    }

    fn player_output_selected(&mut self) {
        let Some(sel) = self.pw.out.get_selection() else { return };
        let out = if sel == 0 {
            Output::Internal
        } else {
            match self.pw.out.get_string(sel) {
                Some(n) => Output::Port(n),
                None => return,
            }
        };
        if let Output::Port(n) = &out {
            if let Err(e) = self.ports.open(n) {
                self.message(&e, true);
                self.fill_player_outputs();
                return;
            }
        }
        let ports = self.ports.clone();
        lock(&self.shared).set_player_out(out.clone(), &ports);
        self.s.player_output = out;
        self.level_update();
        self.close_unused_ports();
        self.mark_settings();
    }

    pub(super) fn focus_playlist(&mut self) {
        self.pw.tree.set_focus();
        if self.ptree.selected().is_none() && !self.ptree.is_empty() {
            match self.current.filter(|&c| self.ptree.has_entry(c)) {
                Some(c) => {
                    self.ptree.select_entry(c);
                }
                None => self.ptree.select_node(0),
            }
        }
    }

    // ---------- Wiedergabeliste ----------
    // Die Liste ist ein Baum (playtree.rs): Ordner und ZIP-Archive als Knoten, darunter die
    // Titel. `entries` steht immer in Baumreihenfolge (siehe `regroup`), `view` sind die
    // sichtbaren Titel darin (ohne fehlende und ohne die, die die Suche ausblendet).

    /// Neuer Eintrag, mit Dauer, Art und Titel vom letzten Mal; ob sie noch stimmen, prüft der
    /// Leser im Hintergrund
    fn new_entry(&self, path: PathBuf) -> Entry {
        let mut e = Entry::new(path);
        match scan::lock(&self.titles).get(&e.path) {
            Some(Ok(m)) => (e.duration, e.kind, e.title) = (Some(m.secs), m.kind.clone(), m.title.clone()),
            Some(Err(err)) => e.error = Some(err.clone()),
            None => {}
        }
        e
    }

    /// Nummer des Eintrags zu einem Pfad. Über den Schlüssel, damit es auch bei sehr langen
    /// Listen sofort geht.
    fn find(&mut self, p: &Path) -> Option<usize> {
        let entries = &self.entries;
        let index = self.index.get_or_insert_with(|| entries.iter().enumerate().map(|(i, e)| (scan::key(&e.path), i)).collect());
        index.get(&scan::key(p)).copied().filter(|&i| entries.get(i).is_some_and(|e| e.path == p))
    }

    /// Alles aus der Liste nehmen; auch laufende Suchen und das Lesen im Hintergrund enden
    fn empty_list(&mut self) {
        self.searches.clear();
        self.later.clear();
        let _ = self.scanner.tx.send(scan::Job { paths: Vec::new(), all: true, report: false });
        self.index = None;
        self.entries.clear();
        self.roots.clear();
        self.history.clear();
    }

    /// Eintrag der geladenen Datei
    pub(super) fn loaded(&self) -> Option<usize> {
        self.current.filter(|_| self.timeline.is_some())
    }

    /// Der Titel, auf den sich Befehle für eine einzelne Datei beziehen: der ausgewählte, bei
    /// einem Ordner sein erster
    pub(super) fn selected_entry(&self) -> Option<usize> {
        self.ptree.selected().and_then(|n| self.ptree.entries_under(n).first().copied())
    }

    /// Wählt den Eintrag im Baum aus, falls ihn die Suche nicht ausblendet
    fn select_entry(&mut self, i: usize) -> bool {
        self.ptree.select_entry(i)
    }

    /// Die Liste in Baumreihenfolge bringen, also die Titel eines Ordners zusammen. So spielt
    /// sie so ab, wie der Baum sie zeigt. Gibt für jeden alten Eintrag den neuen zurück; was
    /// der Baum noch an Nummern trägt, gilt erst nach `rebuild_playlist` wieder.
    fn regroup(&mut self) -> Vec<usize> {
        let order = {
            let paths: Vec<&Path> = self.entries.iter().map(|e| e.path.as_path()).collect();
            playtree::order(&paths, &self.roots)
        };
        self.reorder(&order)
    }

    /// Einträge in die Reihenfolge `order` bringen (`order[neu] = alt`, jeder genau einmal).
    /// Laufende Datei, gemerkte Stelle und Verlauf bleiben bei ihren Dateien. Gibt für jeden
    /// alten Eintrag den neuen zurück.
    fn reorder(&mut self, order: &[usize]) -> Vec<usize> {
        let mut map = vec![0; order.len()];
        for (new, &old) in order.iter().enumerate() {
            map[old] = new;
        }
        if order.iter().enumerate().any(|(k, &o)| k != o) {
            self.index = None;
            let mut old: Vec<Option<Entry>> = std::mem::take(&mut self.entries).into_iter().map(Some).collect();
            self.entries = order.iter().filter_map(|&o| old[o].take()).collect();
            self.current = self.current.and_then(|c| map.get(c).copied());
            self.s.current = self.s.current.and_then(|c| map.get(c).copied());
            self.history = self.history.iter().filter_map(|&h| map.get(h).copied()).collect();
        }
        map
    }

    /// Wiedergabeliste sortieren (Kontextmenü; Sortierung und Richtung aus den Einstellungen):
    /// den gewählten Ordner mit allen Unterordnern, bei einem Titel seinen Ordner, auf der
    /// obersten Ebene oder mit `whole` die ganze Liste. Die Auswahl bleibt beim selben Eintrag;
    /// an den Dateien selbst ändert sich nichts, nur die Reihenfolge der Liste.
    fn sort_playlist(&mut self, whole: bool) {
        let k = SORTS.iter().position(|s| s.0 == self.s.playlist_sort).unwrap_or(0);
        let (code, desc) = (SORTS[k].0, self.s.playlist_sort_desc);
        let folder = if whole { None } else { self.ptree.selected().and_then(|n| self.ptree.folder_of(n)) };
        let keys = sort_keys(&self.entries, code);
        let order = {
            let paths: Vec<&Path> = self.entries.iter().map(|e| e.path.as_path()).collect();
            let folders = match code {
                "date" => playtree::FolderKey::Max,
                "duration" | "size" => playtree::FolderKey::Sum,
                _ => playtree::FolderKey::Name,
            };
            playtree::sort(&paths, &self.roots, folder.as_ref().map(|f| f.0.as_path()), |i| keys[i].clone(), folders, desc)
        };
        let keep = self.ptree.selection();
        let map = self.reorder(&order);
        self.rebuild_playlist(keep.and_then(|s| s.remap(&map)));
        self.sync_playlist_settings();
        let scope = match &folder {
            Some((_, name)) => tf!("Ordner {}", name),
            None => t("ganze Liste").to_string(),
        };
        let dir = if desc { t("absteigend") } else { t("aufsteigend") };
        self.message(&tf!("Sortiert {}, {}: {}.", t(SORTS[k].2), dir, scope), true);
    }

    /// Steht der Eintrag in der Liste (vorhanden und von der Suche nicht ausgeblendet)?
    fn is_visible(&self, e: &Entry) -> bool {
        matches(e, &self.filter.trim().to_lowercase())
    }

    /// Suchfeld: Eingabetaste oder Pfeil runter springt in die Liste, Escape leert die Suche
    fn search_key(&mut self, code: i32) -> bool {
        match code {
            WXK_RETURN | WXK_NUMPAD_ENTER | WXK_DOWN => {
                self.focus_playlist();
                true
            }
            WXK_ESCAPE if !self.filter.is_empty() => {
                // change_value löst kein Textereignis aus; die Liste wird hier selbst neu aufgebaut.
                self.filter.clear();
                self.pw.search.change_value("");
                let keep = self.ptree.selection();
                self.rebuild_playlist(keep);
                self.announce(t("Suche geleert"));
                true
            }
            _ => false,
        }
    }

    fn show_current(&mut self) {
        let Some(c) = self.current.filter(|_| self.timeline.is_some()) else {
            self.announce(t("Es läuft keine Datei."));
            return;
        };
        self.w.notebook.set_selection(0);
        if !self.ptree.has_entry(c) && !self.filter.is_empty() {
            // Suche leeren, damit die Datei sichtbar wird
            self.filter.clear();
            self.pw.search.change_value("");
            self.rebuild_playlist(Some(Sel::File(c)));
        }
        self.select_entry(c);
        self.pw.tree.set_focus();
    }

    fn entry_state(&self, i: usize) -> String {
        if self.current == Some(i) && self.timeline.is_some() {
            if lock(&self.shared).is_playing() {
                t("läuft").into()
            } else {
                t("geladen").into()
            }
        } else if self.entries[i].error.is_some() {
            t("Fehler").into()
        } else {
            String::new()
        }
    }

    /// Beschriftung eines Titels im Baum: Datei, Titel, Dauer, Art und Zustand, soweit bekannt
    fn entry_label(&self, i: usize) -> String {
        let Some(e) = self.entries.get(i) else { return String::new() };
        let parts = [e.name.clone(), e.title.clone(), e.duration.map(fmt_time).unwrap_or_default(), e.kind.clone(), self.entry_state(i)];
        parts.into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(", ")
    }

    /// Beschriftung des Eintrags `i` auffrischen (nur wenn sie sich ändert, damit NVDA ruhig bleibt)
    pub(super) fn fill_row(&mut self, i: usize) {
        let text = self.entry_label(i);
        self.ptree.set_label(i, &text);
    }

    /// Baum neu aufbauen (nach Suche, Hinzufügen, Entfernen); `keep` bleibt ausgewählt, wenn
    /// sichtbar. Während einer Suche ist alles aufgeklappt, danach wieder wie vorher.
    pub(super) fn rebuild_playlist(&mut self, keep: Option<Sel>) {
        let needle = self.filter.trim().to_lowercase();
        self.view = (0..self.entries.len()).filter(|&i| matches(&self.entries[i], &needle)).collect();
        let labels: Vec<String> = self.view.iter().map(|&i| self.entry_label(i)).collect();
        let entries = &self.entries;
        let items: Vec<(usize, &Path, String)> =
            self.view.iter().zip(labels).map(|(&i, l)| (i, entries[i].path.as_path(), l)).collect();
        let searching = !self.filter.trim().is_empty();
        self.ptree.rebuild(&items, &self.roots, folder_label, searching, keep.as_ref());
    }

    /// Ordner im Baum mit vollem Pfad oder nur mit Namen beschriften (Einstellung, gilt sofort)
    pub(super) fn set_tree_full_paths(&mut self, on: bool) {
        self.m.full_paths.check(on);
        if self.s.tree_full_paths == on {
            return;
        }
        self.s.tree_full_paths = on;
        self.ptree.full_paths = on;
        self.mark_settings();
        let keep = self.ptree.selection();
        self.rebuild_playlist(keep);
    }

    /// Fehlende Titel aus- und wieder vorhandene einblenden
    pub(super) fn refresh_view(&mut self) {
        let keep = self.ptree.keep_after(|i| !self.is_visible(&self.entries[i]));
        self.rebuild_playlist(keep);
    }

    /// Einträge herausnehmen (Nummern aufsteigend). Auswahl, laufende Datei und Verlauf bleiben
    /// bei ihren Dateien; die geladene Datei muss vorher entladen sein.
    fn take_entries(&mut self, gone: &[usize]) -> Vec<Entry> {
        let is_gone = |i: &usize| gone.binary_search(i).is_ok();
        let keep = self.ptree.keep_after(|i| is_gone(&i));
        let mut next = 0..;
        let map: Vec<Option<usize>> = (0..self.entries.len()).map(|i| if is_gone(&i) { None } else { next.next() }).collect();
        self.current = self.current.and_then(|c| map[c]);
        self.history = self.history.iter().filter_map(|&h| map.get(h).copied().flatten()).collect();
        self.index = None;
        let (stay, out): (Vec<_>, Vec<_>) = std::mem::take(&mut self.entries).into_iter().zip(&map).partition(|(_, m)| m.is_some());
        self.entries = stay.into_iter().map(|x| x.0).collect();
        let keep = match keep {
            Some(Sel::File(e)) => map.get(e).copied().flatten().map(Sel::File),
            other => other,
        };
        self.rebuild_playlist(keep);
        self.sync_playlist_settings();
        out.into_iter().map(|x| x.0).collect()
    }

    /// Ergebnis der Prüfung übernehmen: fehlende Dateien ausblenden, wieder vorhandene zeigen.
    /// Die geladene Datei bleibt sichtbar, sie spielt aus dem Speicher.
    fn apply_check(&mut self, found: HashSet<PathBuf>, missing: HashSet<PathBuf>, report: bool) {
        let loaded = self.loaded();
        let (mut back, mut gone) = (0, 0);
        for (i, e) in self.entries.iter_mut().enumerate() {
            if e.missing && found.contains(&e.path) {
                e.missing = false;
                e.error = None;
                back += 1;
            } else if !e.missing && Some(i) != loaded && missing.contains(&e.path) {
                e.missing = true;
                gone += 1;
            }
        }
        if back + gone > 0 {
            self.refresh_view();
        }
        let hidden = self.entries.iter().filter(|e| e.missing).count();
        if report {
            let text = match (back, hidden) {
                (0, 0) => t("Liste aktualisiert, keine Datei fehlt.").to_string(),
                (_, 0) => tf!("Liste aktualisiert. Wieder da: {}. Keine Datei fehlt mehr.", back),
                _ => tf!("Liste aktualisiert. Wieder da: {}. Ausgeblendet, weil nicht gefunden: {}.", back, hidden),
            };
            self.message(&text, true);
        } else if gone > 0 {
            self.message(&tf!("Ausgeblendet, weil nicht gefunden: {}. F5 prüft erneut.", hidden), false);
        }
    }

    pub(super) fn sync_playlist_settings(&mut self) {
        playtree::prune_roots(&mut self.roots, &self.entries.iter().map(|e| e.path.as_path()).collect::<Vec<_>>());
        self.s.playlist_roots = Some(self.roots.clone());
        self.s.playlist = self.entries.iter().map(|e| e.path.clone()).collect();
        self.s.current = self.current;
        self.mark_settings();
    }

    /// Alle Einträge prüfen; `report`: danach ansagen, wie viele wieder da sind und fehlen
    fn scan_all(&self, report: bool) {
        let paths = self.entries.iter().map(|e| (e.path.clone(), e.duration.is_some() || e.error.is_some())).collect();
        let _ = self.scanner.tx.send(scan::Job { paths, all: true, report });
    }

    /// Dateien und Ordner hinzufügen; `play`: erste neue Datei abspielen. Gesucht wird im
    /// Hintergrund; kleine Ordner sind so schnell fertig, dass es hier gleich weitergeht, bei
    /// großen übernimmt der Zeitgeber.
    pub(super) fn add_paths(&mut self, paths: &[PathBuf], play: bool) {
        let s = search(paths);
        if self.searches.is_empty() {
            if let Ok(f) = s.rx.recv_timeout(Duration::from_millis(200)) {
                self.add_found(f, play, false);
                return;
            }
        }
        self.searches.push_back((s, play));
        self.search_next = Instant::now() + Duration::from_secs(5);
        self.message_later(t("Ordner wird durchsucht … Escape bricht ab."));
    }

    fn search_tick(&mut self) {
        let Some((s, play)) = self.searches.front() else { return };
        if let Ok(f) = s.rx.try_recv() {
            // Nach langer Suche nicht unterbrechen, was inzwischen läuft
            let play = *play && !(s.is_long() && lock(&self.shared).is_playing());
            self.searches.pop_front();
            self.search_next = Instant::now() + Duration::from_secs(5);
            self.add_found(f, play, true);
        } else if Instant::now() >= self.search_next {
            let text = tf!("Ordner wird durchsucht, bisher {} Dateien.", s.count());
            self.search_next = Instant::now() + Duration::from_secs(10);
            self.message_later(&text);
        }
    }

    /// Meldung zu einer Suche: sofort in der Statusleiste, angesagt im nächsten ruhigen Moment
    fn message_later(&mut self, text: &str) {
        self.message(text, false);
        self.later.set(text.to_string());
    }

    /// Laufende Suchen abbrechen; `false`, wenn keine läuft
    pub(super) fn stop_search(&mut self) -> bool {
        if self.searches.is_empty() {
            return false;
        }
        self.searches.clear();
        self.later.clear();
        self.message(t("Suche im Ordner abgebrochen."), true);
        true
    }

    /// Gefundene Dateien in die Liste nehmen. Jeder Ordner und jedes ZIP-Archiv wird ein eigener
    /// Knoten im Baum, einzelne Dateien stehen oben. `waited`: Die Suche dauerte so lange, dass sie
    /// angekündigt wurde.
    fn add_found(&mut self, f: scan::Found, play: bool, waited: bool) {
        self.later.clear();
        if f.files.is_empty() {
            let text = t("Keine MIDI-Dateien gefunden.");
            if waited {
                self.message_later(text);
            } else {
                self.message(text, true);
            }
            return;
        }
        for p in &f.roots {
            playtree::add_root(&mut self.roots, p);
        }
        let before = self.entries.len();
        let first = self.add_entries(f.files, &HashSet::new());
        let added = self.entries.len() - before;
        let text = match added {
            0 => t("Die Dateien sind bereits in der Wiedergabeliste.").to_string(),
            1 => t("1 Datei hinzugefügt.").to_string(),
            n => tf!("{} Dateien hinzugefügt.", n),
        };
        match (play, first) {
            (true, Some(i)) => {
                self.play_entry(i, !waited);
                if waited {
                    // Die Zahl der Dateien auch dann, wenn gleich die erste spielt
                    let title = if self.loaded() == Some(i) { self.song_title() } else { String::new() };
                    self.later.set(format!("{text} {title}").trim_end().to_string());
                }
            }
            _ if waited => self.message_later(&text),
            _ => self.message(&text, true),
        }
    }

    /// Dateien hinten anhängen, soweit sie noch nicht in der Liste sind. Gibt den Eintrag der
    /// ersten vorhandenen zurück (neu oder schon da); die in `missing` bleiben ausgeblendet.
    pub(super) fn add_entries(&mut self, files: Vec<PathBuf>, missing: &HashSet<PathBuf>) -> Option<usize> {
        let loaded = self.loaded();
        let mut first = None;
        let mut new = Vec::new();
        for f in files {
            let i = match self.find(&f) {
                Some(i) => i,
                None => {
                    let i = self.entries.len();
                    self.entries.push(self.new_entry(f.clone()));
                    if let Some(index) = &mut self.index {
                        index.insert(scan::key(&f), i);
                    }
                    i
                }
            };
            let e = &mut self.entries[i];
            e.missing = Some(i) != loaded && missing.contains(&f);
            if !e.missing {
                first.get_or_insert(i);
                new.push((f, e.duration.is_some() || e.error.is_some()));
            }
        }
        let _ = self.scanner.tx.send(scan::Job { paths: new, all: false, report: false });
        // Neue Titel kommen in ihren Ordner im Baum; die Nummern ändern sich dabei
        let keep = self.ptree.selection();
        let map = self.regroup();
        let keep = keep.and_then(|k| k.remap(&map));
        self.rebuild_playlist(keep);
        self.sync_playlist_settings();
        first.and_then(|f| map.get(f).copied())
    }

    /// Entf: den ausgewählten Titel entfernen, bei einem Ordner alle Titel darin (nach Rückfrage)
    fn remove_selected(&mut self) {
        let Some(n) = self.ptree.selected() else {
            self.message(t("Keine Datei ausgewählt."), true);
            return;
        };
        let mut gone = self.ptree.entries_under(n);
        let folder = self.ptree.node(n).and_then(|x| match x.kind {
            playtree::Kind::Folder { .. } => Some(x.name.clone()),
            playtree::Kind::File(_) => None,
        });
        if gone.is_empty() {
            self.message(t("Keine Datei ausgewählt."), true);
            return;
        }
        if let Some(name) = folder.as_ref().filter(|_| gone.len() > 1) {
            let ask = tf!(
                "Den Ordner „{}“ mit {} Titeln aus der Wiedergabeliste entfernen?\n\nDie Dateien selbst bleiben erhalten.",
                name,
                gone.len()
            );
            if !ask_yes_no(self.w.frame, &ask, t("Wiedergabeliste")) {
                return;
            }
        }
        gone.sort_unstable();
        if self.current.is_some_and(|c| gone.contains(&c)) {
            if !self.confirm_discard() {
                return;
            }
            self.unload();
        }
        let out = self.take_entries(&gone);
        self.message(
            &match (folder, out.as_slice()) {
                (Some(name), [_]) => tf!("Ordner „{}“ mit 1 Titel aus der Wiedergabeliste entfernt.", name),
                (Some(name), _) => tf!("Ordner „{}“ mit {} Titeln aus der Wiedergabeliste entfernt.", name, out.len()),
                (None, [e]) => tf!("„{}“ aus der Wiedergabeliste entfernt.", e.name),
                (None, _) => tf!("{} Dateien aus der Wiedergabeliste entfernt.", out.len()),
            },
            true,
        );
    }

    // ---------- Laden und Abspielen ----------

    /// Fragt bei ungespeicherten Änderungen nach. `false` = abbrechen.
    pub(super) fn confirm_discard(&mut self) -> bool {
        if !self.dirty || self.song.is_none() {
            return true;
        }
        let name = self.current.and_then(|c| self.entries.get(c)).map(|e| e.name.clone()).unwrap_or_default();
        let parent = self.dialog_parent();
        match ask_choice(&parent, &tf!("Die Änderungen an „{}“ speichern?", name), APP_NAME, t("&Ja"), t("&Nein")) {
            Some(true) => self.save_current(),
            Some(false) => {
                self.dirty = false;
                true
            }
            None => false,
        }
    }

    pub(super) fn play_entry(&mut self, i: usize, announce: bool) {
        // Eine laufende Aufnahme gehört noch zum bisherigen Lied
        self.finish_recording();
        if i >= self.entries.len() || !self.confirm_discard() {
            return;
        }
        let path = self.entries[i].path.clone();
        match Song::load(&path) {
            Ok(song) => {
                self.load_song(i, song, true);
                if announce || !self.pw.tree.has_focus() {
                    let t = self.song_title();
                    self.announce(&t);
                }
            }
            Err(_) if self.loaded() != Some(i) && Checker::default().missing(&path) => {
                self.entries[i].missing = true;
                self.refresh_view();
                let text = tf!("„{}“ wurde nicht gefunden und ist jetzt ausgeblendet. F5 prüft erneut.", self.entries[i].name);
                self.message(&text, true);
            }
            Err(e) => {
                self.entries[i].error = Some(e.clone());
                self.fill_row(i);
                let name = self.entries[i].name.clone();
                self.message(&tf!("„{}“ konnte nicht geladen werden: {}", name, e), true);
            }
        }
    }

    /// Übernimmt ein gelesenes Lied als Eintrag `i` der Wiedergabeliste, ohne Rückgängig-Schritte
    pub(super) fn load_song(&mut self, i: usize, song: Song, play: bool) {
        let tl = Arc::new(Timeline::build(&song));
        let path = self.entries[i].path.clone();
        self.level_before(&path, &tl);
        {
            let e = &mut self.entries[i];
            e.duration = Some(tl.duration);
            e.kind = song.kind.clone();
            e.title = list_title(&song);
            e.error = None;
        }
        {
            let ports = self.ports.clone();
            let mut e = lock(&self.shared);
            e.load(tl.clone(), self.s.speed_percent as f64 / 100.0, self.s.transpose, &ports);
            if play {
                e.play(&ports);
            }
        }
        let old = self.current.replace(i);
        self.song = Some(song);
        self.timeline = Some(tl);
        self.dirty = false;
        self.undo.clear();
        self.clean_depth = Some(0);
        self.lyric_line.clear();
        self.pw.lyric.set_label("");
        self.level_update();
        if let Some(o) = old {
            self.fill_row(o);
        }
        self.fill_row(i);
        // Die Auswahl folgt der Wiedergabe, außer man sieht sich gerade woanders im Baum
        // um. Bei einem ausgewählten Ordner mit dem Titel darin geht sie zum Titel.
        let follow = !self.pw.tree.has_focus()
            || self.ptree.selected().is_none_or(|n| {
                let under = self.ptree.entries_under(n);
                under.contains(&i) || old.is_some_and(|o| under == [o])
            });
        if follow {
            self.select_entry(i);
        }
        self.fill_tracks(None);
        self.show_song_info();
        self.update_transport();
        self.sync_playlist_settings();
    }

    fn unload(&mut self) {
        self.finish_recording();
        let ports = self.ports.clone();
        lock(&self.shared).unload(&ports);
        let old = self.current.take();
        self.song = None;
        self.timeline = None;
        self.dirty = false;
        self.undo.clear();
        self.clean_depth = Some(0);
        if let Some(o) = old {
            self.fill_row(o);
        }
        self.fill_tracks(None);
        self.show_song_info();
        self.update_transport();
    }

    pub(super) fn song_title(&self) -> String {
        let texts = self.song.as_ref().map(|s| s.texts()).unwrap_or_default();
        let name = self.current.and_then(|c| self.entries.get(c)).map(|e| e.name.clone()).unwrap_or_default();
        if texts.title.is_empty() || texts.title.len() > 80 {
            name
        } else {
            format!("{} ({name})", texts.title)
        }
    }

    pub(super) fn play_pause(&mut self) {
        let ports = self.ports.clone();
        if self.timeline.is_some() {
            let playing = {
                let mut e = lock(&self.shared);
                if e.is_playing() {
                    e.pause(&ports);
                    false
                } else {
                    e.play(&ports);
                    true
                }
            };
            self.update_transport();
            if let Some(c) = self.current {
                self.fill_row(c);
            }
            self.announce(if playing { t("Wiedergabe") } else { t("Pause") });
        } else if let Some(i) = self.selected_entry().or(self.view.first().copied()) {
            self.play_entry(i, true);
        } else if self.entries.iter().any(|e| e.missing) {
            self.message(t("Keine Datei der Wiedergabeliste ist gerade da. F5 prüft erneut."), true);
        } else {
            self.message(t("Die Wiedergabeliste ist leer. Mit Strg+O eine MIDI-Datei öffnen."), true);
        }
    }

    /// Zufallszahl (xorshift64) für die zufällige Reihenfolge
    fn rand(&mut self) -> u64 {
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.rng = x;
        x
    }

    fn play_next(&mut self, wrap: bool) -> bool {
        if self.entries.is_empty() {
            return false;
        }
        // Nur einmal nach ungespeicherten Änderungen fragen, nicht bei jedem Versuch
        if !self.confirm_discard() {
            return true;
        }
        let n = self.entries.len();
        let mut order: Vec<usize> = if self.s.shuffle && n > 1 {
            // Zufällig, aber nicht dieselbe Datei noch einmal
            let mut v: Vec<usize> = (0..n).filter(|&i| Some(i) != self.current).collect();
            for k in (1..v.len()).rev() {
                let j = (self.rand() % (k as u64 + 1)) as usize;
                v.swap(k, j);
            }
            v
        } else {
            let start = self.current.map(|c| c + 1).unwrap_or(0);
            (start..n).chain(0..if wrap { start.min(n) } else { 0 }).collect()
        };
        order.retain(|&i| self.entries[i].error.is_none() && !self.entries[i].missing);
        let loaded = self.loaded();
        let mut check = Checker::default();
        let mut hidden = 0;
        let mut found = false;
        for i in order {
            if Some(i) != loaded && check.missing(&self.entries[i].path) {
                // Inzwischen verschwunden: still ausblenden und weiter
                self.entries[i].missing = true;
                hidden += 1;
                continue;
            }
            self.play_entry(i, true);
            if self.loaded() == Some(i) {
                self.history.extend(loaded);
                found = true;
                break;
            }
        }
        if hidden > 0 {
            self.refresh_view();
            self.message(&tf!("Ausgeblendet, weil nicht gefunden: {}. F5 prüft erneut.", hidden), false);
        }
        found
    }

    fn play_prev(&mut self) {
        let pos = lock(&self.shared).position().map(|p| p.0).unwrap_or(0.0);
        if pos > 3.0 || self.entries.len() < 2 {
            self.seek_to(0.0);
            self.sync_pos_slider(false);
            self.announce(t("Anfang"));
            return;
        }
        // Bei zufälliger Reihenfolge zurück zur zuletzt gespielten Datei, sonst die davor in der
        // Liste (vom Anfang ans Ende); ausgeblendete überspringen
        let n = self.entries.len();
        let c = self.current.unwrap_or(0);
        let mut order: Vec<usize> = (1..=n).map(|k| (c + n - k) % n).collect();
        if self.s.shuffle {
            let mut h = self.history.pop();
            while h.is_some_and(|h| self.entries[h].missing) {
                h = self.history.pop();
            }
            order.splice(0..0, h);
        }
        let mut check = Checker::default();
        for i in order {
            if self.entries[i].missing {
                continue;
            }
            if self.loaded() != Some(i) && check.missing(&self.entries[i].path) {
                self.entries[i].missing = true;
                self.refresh_view();
                continue;
            }
            self.play_entry(i, true);
            return;
        }
        self.message(t("Keine abspielbare Datei gefunden."), true);
    }

    pub(super) fn seek_to(&mut self, t: f64) {
        let ports = self.ports.clone();
        lock(&self.shared).seek(t.max(0.0), &ports);
        self.lyric_line.clear();
    }

    fn seek_by(&mut self, d: f64) {
        let Some((pos, dur)) = lock(&self.shared).position() else { return };
        self.seek_to((pos + d).clamp(0.0, dur));
        let focused = self.pw.pos.has_focus();
        self.sync_pos_slider(focused);
        if !focused {
            let pos = lock(&self.shared).position();
            if let Some((p, _)) = pos {
                self.announce(&speak_time(p));
            }
        }
    }

    /// A-B-Schleife: Punkt A oder B auf die aktuelle Stelle setzen oder die Schleife aufheben.
    /// Ist nur A gesetzt, liegt B im Unendlichen – dann gibt es noch keine Schleife.
    fn loop_command(&mut self, id: i32) {
        let (position, cur) = {
            let e = lock(&self.shared);
            (e.position(), e.loop_range())
        };
        let Some((pos, _)) = position.filter(|_| self.timeline.is_some()) else {
            self.announce(t("Es läuft keine Datei."));
            return;
        };
        let range = |a: f64, b: f64| tf!("A-B-Schleife von {} bis {}", speak_time(a), speak_time(b));
        let text = match id {
            ID_LOOP_A => {
                let b = cur.map(|(_, b)| b).filter(|&b| b.is_finite() && b > pos + 0.1).unwrap_or(f64::INFINITY);
                lock(&self.shared).set_loop(Some((pos, b)));
                if b.is_finite() {
                    range(pos, b)
                } else {
                    tf!("Punkt A bei {}. Jetzt Punkt B setzen.", speak_time(pos))
                }
            }
            ID_LOOP_B => {
                let a = cur.map(|(a, _)| a).unwrap_or(0.0);
                if pos <= a + 0.1 {
                    t("Punkt B muss hinter Punkt A liegen.").to_string()
                } else {
                    lock(&self.shared).set_loop(Some((a, pos)));
                    // Die Schleife beginnt sofort: zurück zu A
                    self.seek_to(a);
                    self.sync_pos_slider(false);
                    range(a, pos)
                }
            }
            _ => {
                lock(&self.shared).set_loop(None);
                if cur.is_some() { t("A-B-Schleife aufgehoben") } else { t("Es ist keine A-B-Schleife gesetzt.") }.to_string()
            }
        };
        self.announce(&text);
    }

    /// Zusatz für „Was läuft gerade?“: A-B-Schleife, GS/XG und die Effekte, die die Datei verlangt
    fn loop_and_fx_info(&self) -> String {
        let e = lock(&self.shared);
        let mut out = String::new();
        if self.timeline.is_none() {
            return out;
        }
        match e.loop_range() {
            Some((a, b)) if b.is_finite() => {
                out += " ";
                out += &tf!("A-B-Schleife von {} bis {}.", speak_time(a), speak_time(b));
            }
            Some((a, _)) => {
                out += " ";
                out += &tf!("Punkt A bei {}.", speak_time(a));
            }
            None => {}
        }
        let (mode, reverb, chorus) = e.file_fx_info();
        match mode {
            crate::synth::SysMode::Gs => out += " GS.",
            crate::synth::SysMode::Xg => out += " XG.",
            crate::synth::SysMode::Gm => {}
        }
        if let Some(r) = reverb {
            out += " ";
            out += &tf!("Hall aus der Datei: {}.", r);
        }
        if let Some(c) = chorus {
            out += " ";
            out += &tf!("Chorus aus der Datei: {}.", c);
        }
        out
    }

    /// Effekte-Menü: Hall, Chorus, Delay oder die Angaben aus der Datei ein- und ausschalten
    fn toggle_fx(&mut self, id: i32) {
        let o = &mut self.s.synth;
        let text = match id {
            ID_FX_REVERB => {
                o.reverb_on = !o.reverb_on;
                if o.reverb_on { t("Hall ein") } else { t("Hall aus") }
            }
            ID_FX_CHORUS => {
                o.chorus_on = !o.chorus_on;
                if o.chorus_on { t("Chorus ein") } else { t("Chorus aus") }
            }
            ID_FX_DELAY => {
                o.delay_on = !o.delay_on;
                if o.delay_on { t("Delay ein") } else { t("Delay aus") }
            }
            _ => {
                o.reverb_from_file = !o.reverb_from_file;
                if o.reverb_from_file {
                    t("Hall und Chorus aus der MIDI-Datei werden übernommen")
                } else {
                    t("Hall und Chorus aus der MIDI-Datei werden nicht übernommen")
                }
            }
        };
        lock(&self.shared).set_fx(&self.s.synth);
        self.level_update();
        self.mark_settings();
        self.sync_menus();
        self.announce(text);
    }

    pub(super) fn set_speed(&mut self, pct: i32) {
        let pct = pct.clamp(25, 400);
        if let Some(seq) = lock(&self.shared).seq.as_mut() {
            seq.speed = pct as f64 / 100.0;
        }
        // Während einer Übung gilt das Tempo nur für sie
        if !self.practice_tempo(pct) {
            self.s.speed_percent = pct as u32;
            self.mark_settings();
        }
    }

    pub(super) fn set_transpose(&mut self, semis: i32) {
        let semis = semis.clamp(-24, 24);
        self.s.transpose = semis;
        lock(&self.shared).set_transpose(semis);
        self.mark_settings();
    }

    fn set_repeat(&mut self, mode: RepeatMode, announce: bool) {
        self.s.repeat = mode;
        self.mark_settings();
        self.sync_menus();
        if announce {
            self.announce(match mode {
                RepeatMode::Off => t("Wiederholen: aus"),
                RepeatMode::All => t("Wiederholen: ganze Liste"),
                RepeatMode::One => t("Wiederholen: aktuelle Datei"),
            });
        }
    }

    // ---------- Lautstärke und Position ----------

    pub(super) fn set_volume_pct(&mut self, pct: i32, announce: bool) {
        let pct = pct.clamp(0, 100);
        {
            let mut e = lock(&self.shared);
            let changed = e.volume != pct as f32 / 100.0 || e.muted;
            e.volume = pct as f32 / 100.0;
            e.muted = false;
            // Externer MIDI-Ausgang (etwa VirtualMIDISynth): dort über die Kanallautstärke
            if changed {
                e.apply_port_volume(&self.ports);
            }
        }
        self.m.mute.check(false);
        let s = self.pw.vol;
        s.set_value(pct);
        self.slider_value(&s, &tf!("{} Prozent", pct), true);
        if announce && !s.has_focus() {
            self.announce(&tf!("Lautstärke {} Prozent", pct));
        }
        self.s.volume = pct as f32 / 100.0;
        self.mark_settings();
    }

    fn pos_text(&self) -> String {
        match lock(&self.shared).position() {
            Some((pos, dur)) => tf!("{} von {}", speak_time(pos), speak_time(dur)),
            None => t("Keine Datei geladen").to_string(),
        }
    }

    fn update_position(&mut self) {
        let (pos, dur) = lock(&self.shared).position().unwrap_or((0.0, 0.0));
        let key = (pos as i64, dur.ceil() as i64);
        if key == self.shown {
            return;
        }
        self.shown = key;
        let w = self.pw;
        w.time.set_label(&format!("{} / {}", fmt_time(pos), fmt_time(dur)));
        let max = (dur.ceil() as i32).max(1);
        if max != self.pos_max {
            w.pos.set_range(0, max);
            self.pos_max = max;
        }
        // Hat der Regler den Fokus, bleibt er ruhig: sonst würde jede Sekunde angesagt.
        if !w.pos.has_focus() {
            w.pos.set_value(pos as i32);
            w.pos.set_accessibility_value(&self.pos_text());
        }
    }

    pub(super) fn sync_pos_slider(&mut self, notify: bool) {
        let pos = lock(&self.shared).position().map(|p| p.0).unwrap_or(0.0);
        self.pw.pos.set_value(pos.round() as i32);
        let text = self.pos_text();
        let s = self.pw.pos;
        self.slider_value(&s, &text, notify);
        self.shown = (-1, -1);
        self.update_position();
    }

    fn pos_key(&mut self, code: i32) -> bool {
        let Some((pos, dur)) = lock(&self.shared).position() else {
            return matches!(code, WXK_LEFT | WXK_RIGHT | WXK_UP | WXK_DOWN | WXK_PAGEUP | WXK_PAGEDOWN | WXK_HOME | WXK_END);
        };
        let target = match code {
            WXK_LEFT | WXK_DOWN => pos - 5.0,
            WXK_RIGHT | WXK_UP => pos + 5.0,
            WXK_PAGEDOWN => pos - 30.0,
            WXK_PAGEUP => pos + 30.0,
            WXK_HOME => 0.0,
            WXK_END => (dur - 5.0).max(0.0),
            _ => return false,
        };
        self.seek_to(target.clamp(0.0, dur));
        self.sync_pos_slider(true);
        true
    }

    // ---------- Anzeige ----------

    pub(super) fn update_transport(&mut self) {
        let playing = lock(&self.shared).is_playing();
        if self.play_label != Some(playing) {
            self.play_label = Some(playing);
            self.pw.play.set_label(if playing { t("Pause (Strg+P)") } else { t("Abspielen (Strg+P)") });
            if let Some(c) = self.current {
                self.fill_row(c);
            }
        }
        self.update_editor();
        let title = match self.current.and_then(|c| self.entries.get(c)) {
            Some(e) if self.timeline.is_some() => {
                format!("{}{} – {APP_NAME}", if self.dirty { "*" } else { "" }, e.name)
            }
            _ => APP_NAME.to_string(),
        };
        if title != self.title {
            self.w.frame.set_title(&title);
            self.title = title;
        }
    }

    pub(super) fn player_status(&self) -> String {
        // Sperre nicht im match-Ausdruck halten (der Guard lebte sonst bis zum Ende des match)
        let (position, playing, waiting) = {
            let e = lock(&self.shared);
            (e.position(), e.is_playing(), e.waiting())
        };
        if let Some((done, total)) = waiting.filter(|w| w.1 > 0) {
            return tf!("Klänge werden geladen: {} von {}", done, total);
        }
        match (self.current.and_then(|c| self.entries.get(c)), position) {
            (Some(e), Some((pos, dur))) => tf!(
                "{}: {}  –  {} von {}",
                if playing { t("Wiedergabe") } else { t("Angehalten") },
                e.name,
                fmt_time(pos),
                fmt_time(dur)
            ),
            _ => match self.scanner.waiting() {
                n if n > 200 => tf!("Keine Datei geladen, noch {} Dateien zu lesen", n),
                _ => t("Keine Datei geladen").to_string(),
            },
        }
    }

    pub(super) fn show_song_info(&mut self) {
        let w = self.pw;
        let (Some(song), Some(tl)) = (&self.song, &self.timeline) else {
            w.headline.set_label(t("Keine Datei geladen"));
            w.subline.set_label("");
            w.info.change_value(if self.entries.is_empty() {
                t("Mit Strg+O eine MIDI-Datei öffnen oder Dateien ins Fenster ziehen.")
            } else {
                t("Datei in der Wiedergabeliste auswählen und die Eingabetaste drücken.")
            });
            w.panel.layout();
            return;
        };
        let tx = song.texts();
        let name = self.current.and_then(|c| self.entries.get(c)).map(|e| e.name.clone()).unwrap_or_default();
        let title = list_title(song);
        w.headline.set_label(&esc(if title.is_empty() { &name } else { &title }));
        // Zweite Zeile wie im MOD Player: Datei · Art · Dauer · Spuren
        let mut sub = Vec::new();
        if !title.is_empty() {
            sub.push(name.clone());
        }
        sub.push(song.kind.clone());
        sub.push(fmt_time(tl.duration));
        sub.push(if song.tracks.len() == 1 {
            t("1 Spur").to_string()
        } else {
            tf!("{} Spuren", song.tracks.len())
        });
        w.subline.set_label(&esc(&sub.join("   ·   ")));
        let mut info = String::new();
        let mut line = |k: &str, v: &str| {
            if !v.trim().is_empty() {
                info += &format!("{k}: {v}\n");
            }
        };
        line(t("Titel"), &tx.title);
        line(t("Datei"), &name);
        line("Copyright", &tx.copyright);
        line(t("Art"), &song.kind);
        line(t("Spuren"), &song.tracks.len().to_string());
        line(t("Dauer"), &fmt_time(tl.duration));
        line(t("Tempo am Anfang"), &tf!("{} Schläge pro Minute", format!("{:.0}", tl.tempo_at(0.0))));
        if !tl.smpte {
            line(t("Auflösung"), &tf!("{} Ticks pro Viertel", tl.ppq));
        }
        if let Some(ts) = time_signature(song) {
            line(t("Taktart"), &ts);
        }
        line(t("Liedtext"), if tx.has_lyrics { t("ja") } else { "" });
        if let Some(p) = song.path.as_ref().or(self.current.and_then(|c| self.entries.get(c)).map(|e| &e.path)) {
            line(t("Pfad"), &p.display().to_string());
        }
        if !tx.texts.is_empty() {
            info += &format!("\n{}\n", t("Texte in der Datei:"));
            for s in &tx.texts {
                info += s;
                info += "\n";
            }
        }
        w.info.change_value(info.trim_end());
        w.panel.layout();
    }

    // ---------- Spuren (Liste im Track-Editor) ----------

    pub(super) fn selected_track(&self) -> Option<usize> {
        let n = self.song.as_ref()?.tracks.len();
        let l = self.editor()?.tracks;
        usize::try_from(l.get_first_selected_item()).ok().filter(|&t| t < n)
    }

    pub(super) fn select_track(&self, t: usize) {
        let Some(ed) = self.editor() else { return };
        let st = ListItemState::Selected | ListItemState::Focused;
        ed.tracks.set_item_state(t as i64, st, st);
        ed.tracks.ensure_visible(t as i64);
    }

    pub(super) fn track_label(&self, t: usize) -> String {
        let name = self.song.as_ref().map(|s| s.track_name(t)).unwrap_or_default();
        if name.is_empty() {
            tf!("Spur {}", t + 1)
        } else {
            name
        }
    }

    fn track_state(&self, t: usize) -> String {
        let e = lock(&self.shared);
        let Some(seq) = e.seq.as_ref() else { return String::new() };
        let mut parts = Vec::new();
        if seq.mute.get(t).copied().unwrap_or(false) {
            parts.push(crate::i18n::t("stumm"));
        }
        if seq.solo.get(t).copied().unwrap_or(false) {
            parts.push(crate::i18n::t("solo"));
        }
        parts.join(", ")
    }

    fn track_cells(&self, t: usize) -> [String; 6] {
        let Some(song) = &self.song else { return Default::default() };
        let st = song.track_stats(t);
        let chans = st.channel_list();
        let channel_text = if chans.is_empty() {
            "–".to_string()
        } else {
            chans.iter().map(|c| (c + 1).to_string()).collect::<Vec<_>>().join(", ")
        };
        // Was der Synthesizer auf dem Kanal der Spur wirklich spielt (Schlagzeug oder Instrument)
        let instrument = match self.timeline.as_ref().and_then(|tl| st.part(&tl.parts)) {
            Some((_, _, p)) => {
                let mut s = gm::label(p.program, p.drum);
                if !p.drum && (p.msb != 0 || p.lsb != 0) {
                    s += &tf!(" (Bank {}/{})", p.msb, p.lsb);
                }
                s
            }
            None => String::new(),
        };
        [
            (t + 1).to_string(),
            if st.name.is_empty() { crate::i18n::t("(ohne Namen)").into() } else { st.name.clone() },
            channel_text,
            instrument,
            st.notes.to_string(),
            self.track_state(t),
        ]
    }

    pub(super) fn fill_tracks(&mut self, keep: Option<usize>) {
        let Some(ed) = self.editor() else { return };
        let l = ed.tracks;
        l.freeze();
        l.delete_all_items();
        let n = self.song.as_ref().map(|s| s.tracks.len()).unwrap_or(0);
        for t in 0..n {
            let cells = self.track_cells(t);
            l.insert_item(t as i64, &cells[0], None);
            for (c, text) in cells.iter().enumerate().skip(1) {
                l.set_item_text_by_column(t as i64, c as i32, text);
            }
        }
        l.thaw();
        if n > 0 {
            self.select_track(keep.unwrap_or(0).min(n - 1));
        }
    }

    fn refresh_track_row(&self, t: usize) {
        let Some(ed) = self.editor() else { return };
        let cells = self.track_cells(t);
        for (c, text) in cells.iter().enumerate() {
            if ed.tracks.get_item_text(t as i64, c as i32) != *text {
                ed.tracks.set_item_text_by_column(t as i64, c as i32, text);
            }
        }
    }

    fn toggle_track(&mut self, solo: bool) {
        let Some(t) = self.selected_track() else {
            self.message(crate::i18n::t("Keine Spur ausgewählt."), true);
            return;
        };
        let ports = self.ports.clone();
        let now = {
            let mut e = lock(&self.shared);
            let cur = e
                .seq
                .as_ref()
                .and_then(|s| if solo { s.solo.get(t) } else { s.mute.get(t) }.copied())
                .unwrap_or(false);
            if solo {
                e.set_track_state(t, None, Some(!cur), &ports);
            } else {
                e.set_track_state(t, Some(!cur), None, &ports);
            }
            !cur
        };
        // Solo kann den Zustand aller Spuren ändern
        let n = self.song.as_ref().map(|s| s.tracks.len()).unwrap_or(0);
        for k in 0..n {
            self.refresh_track_row(k);
        }
        let label = self.track_label(t);
        self.announce(&match (solo, now) {
            (true, true) => tf!("{} solo", label),
            (true, false) => tf!("{} nicht solo", label),
            (false, true) => tf!("{} stumm", label),
            (false, false) => tf!("{} nicht stumm", label),
        });
    }

    // ---------- Bearbeiten ----------

    /// Änderung an der Datei: Rückgängig-Schritt merken, Zeitleiste neu aufbauen
    pub(super) fn apply_edit(&mut self, desc: &str, f: impl FnOnce(&mut Song)) {
        let Some(song) = self.song.as_mut() else { return };
        let before = song.clone();
        f(song);
        // Nach Rückgängig unter den gespeicherten Stand und neuer Änderung ist dieser nicht mehr erreichbar
        if self.clean_depth.is_some_and(|d| d > self.undo.len()) {
            self.clean_depth = None;
        }
        self.undo.push((before, desc.to_string()));
        if self.undo.len() > 50 {
            self.undo.remove(0);
            self.clean_depth = self.clean_depth.and_then(|d| d.checked_sub(1));
        }
        self.dirty = self.clean_depth != Some(self.undo.len());
        self.after_song_change();
    }

    pub(super) fn after_song_change(&mut self) {
        let Some(song) = &self.song else { return };
        self.backup.touch();
        let tl = Arc::new(Timeline::build(song));
        let ports = self.ports.clone();
        lock(&self.shared).replace_timeline(tl.clone(), &ports);
        if let Some(c) = self.current {
            if let Some(e) = self.entries.get_mut(c) {
                e.duration = Some(tl.duration);
            }
            self.fill_row(c);
        }
        self.timeline = Some(tl);
        let keep = self.selected_track();
        self.fill_tracks(keep);
        self.show_song_info();
        self.shown = (-1, -1);
        self.update_position();
        self.update_transport();
    }

    fn undo(&mut self) {
        let Some(desc) = self.undo_quiet() else {
            self.message(t("Nichts rückgängig zu machen."), true);
            return;
        };
        let tail = if self.dirty { "" } else { t(" Die Datei entspricht wieder dem gespeicherten Stand.") };
        self.message(&format!("{}{tail}", tf!("Rückgängig: {}.", desc)), true);
    }

    /// Letzte Änderung zurücknehmen ohne Meldung (für Dialoge mit eigener Ansage); gibt ihre
    /// Beschreibung zurück
    pub(super) fn undo_quiet(&mut self) -> Option<String> {
        let (song, desc) = self.undo.pop()?;
        self.song = Some(song);
        self.dirty = self.clean_depth != Some(self.undo.len());
        self.after_song_change();
        self.update_transport();
        Some(desc)
    }

    fn save_current(&mut self) -> bool {
        let Some(song) = &self.song else { return false };
        let path = self.current.and_then(|c| self.entries.get(c)).map(|e| e.path.clone());
        let can_overwrite = !song.converted && path.as_ref().is_some_and(|p| crate::playlist::in_zip(p).is_none()) && path.as_ref().is_some_and(|p| {
            p.extension().and_then(|e| e.to_str()).is_some_and(|e| ["mid", "midi", "kar", "smf"].contains(&e.to_lowercase().as_str()))
        });
        match path {
            Some(p) if can_overwrite => self.write_song(&p),
            _ => self.save_as_dialog(),
        }
    }

    fn write_song(&mut self, path: &Path) -> bool {
        let Some(song) = &self.song else { return false };
        match song.save(path) {
            Ok(()) => {
                self.dirty = false;
                self.clean_depth = Some(self.undo.len());
                self.update_transport();
                let name = path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
                self.message(&tf!("„{}“ gespeichert.", name), true);
                true
            }
            Err(e) => {
                self.message(&tf!("Speichern fehlgeschlagen: {}", e), true);
                false
            }
        }
    }

    /// Track-Editor, Strg+N: leere MIDI-Datei anlegen, in die Wiedergabeliste aufnehmen und laden
    pub(super) fn new_file_dialog(&mut self) {
        self.finish_recording();
        if !self.confirm_discard() {
            return;
        }
        let dir = self.current.and_then(|c| self.entries.get(c)).and_then(|e| e.path.parent().map(|p| p.to_path_buf())).or_else(|| self.s.last_dir.clone());
        let parent = self.dialog_parent();
        let mut b = FileDialog::builder(&parent)
            .with_message(t("Neue MIDI-Datei anlegen"))
            .with_wildcard(&format!("{} (*.mid)|*.mid", t("Standard-MIDI-Datei")))
            .with_default_file(&format!("{}.mid", t("Neues Lied")))
            .with_style(FileDialogStyle::Save | FileDialogStyle::OverwritePrompt);
        if let Some(d) = &dir {
            b = b.with_default_dir(&d.to_string_lossy());
        }
        let dlg = b.build();
        if dlg.show_modal() != ID_OK {
            return;
        }
        let Some(mut path) = dlg.get_path().map(PathBuf::from) else { return };
        if path.extension().is_none() {
            path.set_extension("mid");
        }
        let title = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        if let Err(e) = Song::new_empty(&title).save(&path) {
            self.message(&e, true);
            return;
        }
        // Gleichnamige Datei überschrieben: den alten Eintrag neu laden
        self.dirty = false;
        let Some(i) = self.add_entries(vec![path], &HashSet::new()) else { return };
        self.play_entry(i, false);
        self.message(&tf!("„{}“ angelegt: leer, 120 Schläge pro Minute, 4/4-Takt. Strg+R nimmt auf.", title), true);
    }

    pub(super) fn save_as_dialog(&mut self) -> bool {        if self.song.is_none() {
            self.message(t("Es ist keine Datei geladen."), true);
            return false;
        }
        let cur = self.current.and_then(|c| self.entries.get(c)).map(|e| e.path.clone());
        let stem = cur.as_ref().and_then(|p| p.file_stem()).map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| t("Neu").into());
        let parent = self.dialog_parent();
        let mut b = FileDialog::builder(&parent)
            .with_message(t("MIDI-Datei speichern unter"))
            .with_wildcard(&format!("{} (*.mid)|*.mid", t("Standard-MIDI-Datei")))
            .with_default_file(&format!("{stem}.mid"))
            .with_style(FileDialogStyle::Save | FileDialogStyle::OverwritePrompt);
        if let Some(d) = cur.as_ref().and_then(|p| p.parent()) {
            b = b.with_default_dir(&d.to_string_lossy());
        }
        let dlg = b.build();
        if dlg.show_modal() != ID_OK {
            return false;
        }
        let Some(mut path) = dlg.get_path().map(PathBuf::from) else { return false };
        if path.extension().is_none() {
            path.set_extension("mid");
        }
        if !self.write_song(&path) {
            return false;
        }
        if let Some(song) = self.song.as_mut() {
            song.converted = false;
            song.path = Some(path.clone());
        }
        // Die Wiedergabeliste zeigt ab jetzt die neue Datei
        if let Some(c) = self.current {
            let mut e = Entry::new(path);
            e.duration = self.timeline.as_ref().map(|t| t.duration);
            e.kind = t("Standard-MIDI").into();
            self.entries[c] = e;
            self.index = None;
            self.fill_row(c);
            self.sync_playlist_settings();
        }
        self.update_transport();
        true
    }

    // ---------- Befehle ----------

    pub(super) fn player_command(&mut self, id: i32) -> bool {
        match id {
            ID_NEW_FILE => self.new_file_dialog(),
            ID_PLAY_PAUSE => self.play_pause(),
            ID_STOP => {
                if self.timeline.is_some() {
                    let ports = self.ports.clone();
                    lock(&self.shared).stop(&ports);
                    self.lyric_line.clear();
                    self.pw.lyric.set_label("");
                    self.sync_pos_slider(false);
                    self.update_transport();
                    self.announce(t("Gestoppt"));
                }
            }
            ID_NEXT => {
                if !self.play_next(true) {
                    self.message(t("Keine abspielbare Datei gefunden."), true);
                }
            }
            ID_PREV => self.play_prev(),
            ID_FORWARD => self.seek_by(10.0),
            ID_BACKWARD => self.seek_by(-10.0),
            ID_SAY_STATUS => {
                let (position, playing) = {
                    let e = lock(&self.shared);
                    (e.position(), e.is_playing())
                };
                let visible = |e: &[Entry]| e.iter().filter(|e| !e.missing).count();
                let text = match (self.timeline.is_some(), position) {
                    (true, Some((pos, dur))) => tf!(
                        "{}. {}, {} von {}. Datei {} von {}.",
                        self.song_title(),
                        if playing { t("Läuft") } else { t("Angehalten") },
                        speak_time(pos),
                        speak_time(dur),
                        self.current.map(|c| visible(&self.entries[..=c])).unwrap_or(0),
                        visible(&self.entries)
                    ),
                    _ => tf!("Keine Wiedergabe. {} Dateien in der Wiedergabeliste.", visible(&self.entries)),
                };
                let text = format!("{text}{}{}{}{}", self.practice_info(), self.loop_and_fx_info(), self.mixer_info(), self.level_info());
                self.message(&text, true);
            }
            ID_LOOP_A | ID_LOOP_B | ID_LOOP_CLEAR => self.loop_command(id),
            ID_FX_REVERB | ID_FX_CHORUS | ID_FX_DELAY | ID_FX_FROM_FILE => self.toggle_fx(id),
            ID_REPEAT_OFF => self.set_repeat(RepeatMode::Off, true),
            ID_REPEAT_ALL => self.set_repeat(RepeatMode::All, true),
            ID_REPEAT_ONE => self.set_repeat(RepeatMode::One, true),
            ID_REPEAT_CYCLE => self.set_repeat(
                match self.s.repeat {
                    RepeatMode::Off => RepeatMode::All,
                    RepeatMode::All => RepeatMode::One,
                    RepeatMode::One => RepeatMode::Off,
                },
                true,
            ),
            ID_LYRICS => {
                self.s.announce_lyrics = !self.s.announce_lyrics;
                self.m.lyrics.check(self.s.announce_lyrics);
                self.mark_settings();
                self.announce(if self.s.announce_lyrics { t("Liedtext wird angesagt") } else { t("Liedtext wird nicht angesagt") });
            }
            ID_TREE_FULL_PATHS => {
                self.set_tree_full_paths(!self.s.tree_full_paths);
                self.announce(if self.s.tree_full_paths { t("Ordner mit vollem Pfad") } else { t("Ordner nur mit Namen") });
            }
            ID_VOL_UP | ID_VOL_DOWN => {
                let v = (lock(&self.shared).volume * 100.0).round() as i32;
                self.set_volume_pct(v + if id == ID_VOL_UP { 5 } else { -5 }, true);
            }
            ID_MUTE => {
                let muted = {
                    let mut e = lock(&self.shared);
                    e.muted = !e.muted;
                    e.apply_port_volume(&self.ports);
                    e.muted
                };
                self.m.mute.check(muted);
                self.announce(if muted { t("Stumm") } else { t("Ton an") });
            }
            ID_MIXER => self.toggle_mixer(),
            ID_LEVEL => self.toggle_level(),
            ID_PRACTICE_NOTES => self.say_missing(),
            ID_UNDO => self.undo(),
            ID_SAVE => {
                if self.song.is_some() {
                    self.save_current();
                } else {
                    self.message(t("Es ist keine Datei geladen."), true);
                }
            }
            ID_TRACK_MUTE => self.toggle_track(false),
            ID_TRACK_SOLO => self.toggle_track(true),
            ID_PLAYLIST_REMOVE => self.remove_selected(),
            ID_PLAYLIST_REFRESH => self.scan_all(true),
            ID_SORT_NAME..=ID_SORT_FORMAT => {
                self.s.playlist_sort = SORTS[(id - ID_SORT_NAME) as usize].0.into();
                self.sort_playlist(false);
            }
            ID_SORT_ASC | ID_SORT_DESC => {
                self.s.playlist_sort_desc = id == ID_SORT_DESC;
                self.sort_playlist(false);
            }
            ID_SORT_ALL => self.sort_playlist(true),
            ID_PLAYLIST_PLAY => {
                if let Some(i) = self.selected_entry() {
                    self.play_entry(i, false);
                }
            }
            ID_FOCUS_PLAYLIST => {
                self.w.notebook.set_selection(0);
                self.focus_playlist();
            }
            ID_FOCUS_SEARCH => {
                self.w.notebook.set_selection(0);
                self.pw.search.set_focus();
                self.pw.search.select_all();
            }
            ID_SHOW_CURRENT => self.show_current(),
            ID_SHUFFLE => {
                self.s.shuffle = !self.s.shuffle;
                self.history.clear();
                self.mark_settings();
                self.sync_menus();
                self.announce(if self.s.shuffle { t("Zufällige Reihenfolge an") } else { t("Zufällige Reihenfolge aus") });
            }
            ID_PLAYLIST_REVEAL => {
                // Bei einem Ordner den Ordner selbst zeigen
                let target = self.ptree.selected().and_then(|n| match &self.ptree.node(n)?.kind {
                    playtree::Kind::Folder { key, .. } => Some(key.clone()),
                    playtree::Kind::File(e) => self.entries.get(*e).map(|x| x.path.clone()),
                });
                if let Some(p) = target {
                    reveal(&p);
                }
            }
            _ => return false,
        }
        true
    }

    // ---------- Zeitgeber ----------

    pub(super) fn player_tick(&mut self) {
        self.search_tick();
        if let Some(text) = self.later.due() {
            self.announce(&text);
        }
        // Dauer der Dateien aus dem Hintergrund; je Takt nur so viele, dass das Fenster
        // bedienbar bleibt
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(12) {
            let (path, r) = match self.scanner.rx.try_recv() {
                Ok(scan::Reply::Info(path, r)) => (path, r),
                Ok(scan::Reply::Checked { found, missing, report }) => {
                    self.apply_check(found, missing, report);
                    continue;
                }
                Err(_) => break,
            };
            if let Some(i) = self.find(&path) {
                let e = &mut self.entries[i];
                match r {
                    Ok(m) => (e.duration, e.kind, e.title, e.error) = (Some(m.secs), m.kind, m.title, None),
                    Err(err) => e.error = Some(err),
                }
                self.fill_row(i);
            }
        }
        // Export im Hintergrund
        self.export_tick();
        self.rec_tick();
        self.backup_tick();
        self.level_tick();
        self.practice_tick();

        // Dauert das Laden der Klänge länger, die Stille einmal erklären
        if lock(&self.shared).waiting().is_none() {
            self.wait_since = None;
        } else if self.wait_since.get_or_insert((Instant::now(), false)).0.elapsed() > Duration::from_millis(1200) {
            if let Some((_, said @ false)) = &mut self.wait_since {
                *said = true;
                self.announce(t("Klänge werden geladen"));
            }
        }

        // Ende der Datei
        let ended = {
            let mut e = lock(&self.shared);
            match e.seq.as_mut() {
                Some(s) if s.ended => {
                    s.ended = false;
                    true
                }
                _ => false,
            }
        };
        if ended && self.practice.is_some() {
            // Übung ohne A-B-Schleife: das ganze Lied noch einmal
            let ports = self.ports.clone();
            let mut e = lock(&self.shared);
            e.seek(0.0, &ports);
            e.play(&ports);
        } else if ended {
            match self.s.repeat {
                RepeatMode::One => {
                    let ports = self.ports.clone();
                    let mut e = lock(&self.shared);
                    e.seek(0.0, &ports);
                    e.play(&ports);
                }
                mode => {
                    if !self.play_next(mode == RepeatMode::All) {
                        let ports = self.ports.clone();
                        lock(&self.shared).stop(&ports);
                        self.message(t("Ende der Wiedergabeliste."), true);
                    }
                }
            }
            self.update_transport();
        }

        // Trefferzahl der Suche ansagen, sobald nicht mehr getippt wird
        if self.search_changed.is_some_and(|t| t.elapsed() > Duration::from_millis(700)) {
            self.search_changed = None;
            if self.pw.search.has_focus() {
                self.announce(&match self.view.len() {
                    0 => t("Keine Treffer").to_string(),
                    1 => t("1 Treffer").to_string(),
                    n => tf!("{} Treffer", n),
                });
            }
        }

        self.poll_lyrics();
        self.update_position();
        self.update_transport();
    }

    fn poll_lyrics(&mut self) {
        let (chunks, pos) = {
            let mut e = lock(&self.shared);
            match e.seq.as_mut() {
                Some(s) => (s.take_lyrics(), s.pos),
                None => return,
            }
        };
        if chunks.is_empty() {
            return;
        }
        let mut new_line = false;
        for c in &chunks {
            let starts = c.starts_with('/') || c.starts_with('\\');
            if starts || self.lyric_line.ends_with('\n') {
                self.lyric_line.clear();
                new_line = true;
            }
            let t = c.trim_start_matches(['/', '\\']).replace('\r', "\n");
            if self.lyric_line.is_empty() {
                new_line = true;
            }
            self.lyric_line += &t;
        }
        self.pw.lyric.set_label(&esc(self.lyric_line.trim()));
        if new_line && self.s.announce_lyrics {
            if let Some(line) = self.upcoming_lyric_line(pos) {
                self.announce(&line);
            }
        }
    }

    /// Ganze Liedzeile ab der aktuellen Stelle (für die Ansage)
    fn upcoming_lyric_line(&self, pos: f64) -> Option<String> {
        let tl = self.timeline.as_ref()?;
        let start = tl.events.partition_point(|e| e.time < pos - 0.25);
        let mut line = String::new();
        for e in &tl.events[start..] {
            if let TlKind::Lyric(i) = e.kind {
                let s = tl.lyric(i);
                if !line.is_empty() && (s.starts_with('/') || s.starts_with('\\')) {
                    break;
                }
                line += s.trim_start_matches(['/', '\\']);
                if s.contains('\r') || s.contains('\n') || line.len() > 200 {
                    break;
                }
            }
        }
        let line = line.replace(['\r', '\n'], " ").trim().to_string();
        (!line.is_empty()).then_some(line)
    }
}

/// Erste Taktangabe der Datei, z. B. „4/4“
fn time_signature(song: &Song) -> Option<String> {
    song.tracks.iter().flat_map(|t| t.events.iter()).find_map(|e| match &e.data {
        midifile::EvData::Meta(0x58, d) if d.len() >= 2 => Some(format!("{}/{}", d[0], 1u32 << d[1].min(6))),
        _ => None,
    })
}

/// Sucht im Hintergrund MIDI-Dateien (Ordner mit Unterordnern, sortiert)
pub(super) fn search(paths: &[PathBuf]) -> scan::Search {
    scan::collect(paths, Arc::new(midifile::is_midi_file))
}

/// Dauer, Art und Titel einer Datei für die Liste
pub(super) fn read_info(_: &Path, data: &[u8]) -> scan::Info {
    let s = Song::parse(data)?;
    Ok(scan::Meta { title: list_title(&s), secs: Timeline::build(&s).duration, kind: s.kind })
}

/// Steht der Eintrag in der Liste (vorhanden und von der Suche `needle` nicht ausgeblendet)?
fn matches(e: &Entry, needle: &str) -> bool {
    !e.missing && (needle.is_empty() || e.name.to_lowercase().contains(needle) || e.title.to_lowercase().contains(needle))
}
