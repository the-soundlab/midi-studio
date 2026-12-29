//! Exportdialog (WAV, FLAC, MP3, auch viele Dateien auf einmal) und Fortschrittsfenster.
//! Der Export läuft im Hintergrund weiter; das Fortschrittsfenster lässt sich ausblenden.

use super::*;
use crate::export::{self as ex, BatchMsg, ExportOptions, Format, Job, RenderOptions, Source, Split};
use crate::settings::ExportSettings;
use std::path::Path;
use std::sync::atomic::Ordering;

const RATES: [u32; 3] = [44100, 48000, 96000];

/// Fortschrittsfenster (nicht modal: das Hauptfenster bleibt bedienbar)
pub(super) struct ProgressWin {
    dlg: Dialog,
    text: StaticText,
    gauge: Gauge,
    shown_text: String,
}

pub(crate) struct ExportRun {
    rx: Receiver<BatchMsg>,
    cancel: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
    names: Vec<String>,
    pub progress: f64,
    pub done: usize,
    files: usize,
    errors: Vec<String>,
    cancelled: bool,
    started: Instant,
    first_dir: Option<PathBuf>,
    win: ProgressWin,
}

impl ExportRun {
    pub(super) fn total(&self) -> usize {
        self.names.len()
    }
}

fn display(p: &Path) -> String {
    let name = p.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let dir = p.parent().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
    format!("{name}  –  {dir}")
}

/// Datei, Exportieren … (Strg+Umschalt+W)
pub(super) fn export_dialog(rc: &AppRc, frame: Frame) {
    // Läuft schon ein Export: dessen Fortschritt zeigen
    if with(rc, |a| a.export.as_ref().map(|e| e.win.reveal()).is_some()).unwrap_or(false) {
        return;
    }
    let Ok((es, fonts_ok, current, playlist, last_dir, synth)) = rc.try_borrow().map(|a| {
        let current = a.current.and_then(|c| a.entries.get(c)).map(|e| e.path.clone());
        let playlist: Vec<PathBuf> = a.entries.iter().filter(|e| !e.missing).map(|e| e.path.clone()).collect();
        (a.s.export.clone(), !a.fonts.fonts.is_empty(), current, playlist, a.s.last_dir.clone(), a.s.synth.clone())
    }) else {
        return;
    };
    if !fonts_ok {
        with(rc, |a| a.message(t("Für den Export wird mindestens eine SoundFont gebraucht (Strg+Umschalt+K)."), true));
        return;
    }
    let items: Rc<RefCell<Vec<PathBuf>>> = Rc::new(RefCell::new(current.iter().cloned().collect()));
    let last_dir = Rc::new(RefCell::new(last_dir));

    let dlg = Dialog::builder(&frame, t("Exportieren")).with_style(DialogStyle::DefaultDialogStyle | DialogStyle::ResizeBorder).build();
    let dip = |v: i32| dlg.from_dip_int(v);

    let list_label = StaticText::builder(&dlg).with_label(t("Zu exportierende &Dateien:")).build();
    let list = ListBox::builder(&dlg).build();
    list.set_min_size(Size::new(dip(520), dip(180)));
    list.set_accessibility_label(t("Zu exportierende Dateien"));
    let mk = |l: &str| Button::builder(&dlg).with_label(l).build();
    let b_add = mk(t("&Hinzufügen …"));
    let b_folder = mk(t("&Ordner hinzufügen …"));
    let b_playlist = mk(t("&Wiedergabeliste übernehmen"));
    let b_remove = mk(t("&Entfernen"));
    let b_clear = mk(t("Liste &leeren"));

    let grid = FlexGridSizer::builder(0, 2).with_hgap(dip(8)).with_vgap(dip(6)).build();
    grid.add_growable_col(1, 1);
    let l_format = StaticText::builder(&dlg).with_label(t("&Format:")).build();
    let format = Choice::builder(&dlg).build();
    for f in Format::ALL {
        format.append(t(f.label()));
    }
    format.set_selection(Format::ALL.iter().position(|&f| f == es.format).unwrap_or(0) as u32);
    let l_rate = StaticText::builder(&dlg).with_label(t("&Abtastrate:")).build();
    let rate = Choice::builder(&dlg).build();
    for r in RATES {
        rate.append(&format!("{} Hz", group_digits(r as usize)));
    }
    rate.set_selection(RATES.iter().position(|&r| r == es.sample_rate).unwrap_or(0) as u32);
    let l_split = StaticText::builder(&dlg).with_label(t("&Kanäle:")).build();
    let split = Choice::builder(&dlg).build();
    for s in Split::ALL {
        split.append(t(s.label()));
    }
    split.set_selection(Split::ALL.iter().position(|&s| s == es.split).unwrap_or(0) as u32);
    for (l, c) in [(&l_format, &format), (&l_rate, &rate), (&l_split, &split)] {
        grid.add(l, 0, SizerFlag::AlignCenterVertical, 0);
        grid.add(c, 1, SizerFlag::Expand, 0);
    }

    let normalize = CheckBox::builder(&dlg).with_label(t("&Normalisieren (lauteste Stelle auf −1 dB, verhindert Übersteuern)")).build();
    normalize.set_value(es.normalize);
    let black = CheckBox::builder(&dlg).with_label(t("&Black-MIDI-Modus (schneller, etwas schlichterer Klang)")).build();
    black.set_value(es.black_midi);
    let next_to = CheckBox::builder(&dlg).with_label(t("Neben der jeweiligen MIDI-Datei &speichern")).build();
    next_to.set_value(es.next_to_source);
    let l_folder = StaticText::builder(&dlg).with_label(t("&Zielordner:")).build();
    let folder = TextCtrl::builder(&dlg).with_value(&es.folder.as_ref().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()).build();
    folder.set_accessibility_label(t("Zielordner"));
    let b_browse = mk(t("D&urchsuchen …"));
    let overwrite = CheckBox::builder(&dlg).with_label(t("Vorhandene Dateien übe&rschreiben")).build();
    overwrite.set_value(es.overwrite);
    let set_folder_enabled = move || {
        let on = !next_to.is_checked();
        folder.enable(on);
        b_browse.enable(on);
        l_folder.enable(on);
    };
    set_folder_enabled();
    next_to.on_toggled(move |_| set_folder_enabled());

    let hint = StaticText::builder(&dlg)
        .with_label(&tf!(
            "Es gelten die Klangeinstellungen aus Datei, Einstellungen: bis zu {} Stimmen, Hall, Chorus, Delay und Verstärkung. Beim Export gibt es keinen Überlastschutz, jede Stimme wird gerechnet. Mehrere Dateien werden gleichzeitig bearbeitet. „Jeden MIDI-Kanal als eigene Datei“ ergibt Einzelspuren (zum Beispiel „Lied - Kanal 01.wav“) zum Weiterbearbeiten; beim Normalisieren erhalten alle Dateien eines Lieds denselben Faktor, damit sie zusammenpassen. MP3 geht bis 48 kHz. Für das gerade geöffnete Lied werden auch ungespeicherte Änderungen exportiert.",
            group_digits(synth.voices as usize)
        ))
        .build();
    hint.wrap(dip(620));

    let b_ok = Button::builder(&dlg).with_id(ID_OK).with_label(t("E&xportieren")).build();
    let b_cancel = Button::builder(&dlg).with_id(ID_CANCEL).with_label(t("Abbrechen")).build();
    b_ok.set_default();

    let root = BoxSizer::builder(Orientation::Vertical).build();
    root.add(&list_label, 0, SizerFlag::Left | SizerFlag::Right | SizerFlag::Top, dip(10));
    let mid = BoxSizer::builder(Orientation::Horizontal).build();
    mid.add(&list, 1, SizerFlag::Expand | SizerFlag::Right, dip(8));
    let col = BoxSizer::builder(Orientation::Vertical).build();
    for b in [b_add, b_folder, b_playlist, b_remove, b_clear] {
        col.add(&b, 0, SizerFlag::Expand | SizerFlag::Bottom, dip(4));
    }
    mid.add_sizer(&col, 0, SizerFlag::Expand, 0);
    root.add_sizer(&mid, 1, SizerFlag::Expand | SizerFlag::All, dip(10));
    root.add_sizer(&grid, 0, SizerFlag::Expand | SizerFlag::Left | SizerFlag::Right, dip(10));
    for c in [normalize, black, next_to] {
        root.add(&c, 0, SizerFlag::Left | SizerFlag::Right | SizerFlag::Top, dip(10));
    }
    let frow = BoxSizer::builder(Orientation::Horizontal).build();
    frow.add(&l_folder, 0, SizerFlag::AlignCenterVertical | SizerFlag::Right, dip(8));
    frow.add(&folder, 1, SizerFlag::Expand | SizerFlag::Right, dip(8));
    frow.add(&b_browse, 0, SizerFlag::AlignCenterVertical, 0);
    root.add_sizer(&frow, 0, SizerFlag::Expand | SizerFlag::Left | SizerFlag::Right | SizerFlag::Top, dip(10));
    root.add(&overwrite, 0, SizerFlag::Left | SizerFlag::Right | SizerFlag::Top, dip(10));
    root.add(&hint, 0, SizerFlag::Expand | SizerFlag::All, dip(10));
    let brow = BoxSizer::builder(Orientation::Horizontal).build();
    brow.add_stretch_spacer(1);
    brow.add(&b_ok, 0, SizerFlag::Right, dip(6));
    brow.add(&b_cancel, 0, SizerFlag::Right, 0);
    root.add_sizer(&brow, 0, SizerFlag::Expand | SizerFlag::Left | SizerFlag::Right | SizerFlag::Bottom, dip(10));
    dlg.set_sizer(root, true);
    dlg.fit();
    dlg.centre();

    // Schreibt, was noch fehlt, in die Liste. Bei vielen tausend dauert das; darum nur kurz am
    // Stück, den Rest holt der Zeitgeber nach.
    let fill = move |v: &[PathBuf]| {
        let mut from = list.get_count() as usize;
        if from >= v.len() {
            return;
        }
        let start = Instant::now();
        list.freeze();
        while from < v.len() && start.elapsed() < Duration::from_millis(30) {
            let to = (from + 50).min(v.len());
            let names: Vec<String> = v[from..to].iter().map(|p| display(p)).collect();
            list.append_items(&names.iter().map(String::as_str).collect::<Vec<_>>());
            from = to;
        }
        list.thaw();
    };
    let select = move |i: usize| {
        list.set_selection(i as u32, true);
        list.ensure_visible(i as i32);
    };
    if !items.borrow().is_empty() {
        fill(&items.borrow());
        select(0);
    }
    // Gefundene Dateien anhängen (doppelte übergehen) und ansagen
    let add_found: Rc<dyn Fn(Vec<PathBuf>)> = {
        let items = items.clone();
        Rc::new(move |found: Vec<PathBuf>| {
            let (added, total) = {
                let mut v = items.borrow_mut();
                let first = v.len();
                let mut known: std::collections::HashSet<PathBuf> = v.iter().cloned().collect();
                v.extend(found.into_iter().filter(|p| known.insert(p.clone())));
                fill(&v);
                if (first as u32) < list.get_count() {
                    select(first);
                }
                (v.len() - first, v.len())
            };
            announce_in(&dlg, &match added {
                0 => t("Keine neuen MIDI-Dateien gefunden.").to_string(),
                1 => tf!("1 Datei hinzugefügt, {} in der Liste.", total),
                n => tf!("{} Dateien hinzugefügt, {} in der Liste.", n, total),
            });
        })
    };
    // Gesucht wird im Hintergrund; was nicht gleich fertig ist, holt der Zeitgeber ab. Beim
    // Schließen des Dialogs brechen die Suchen ab.
    let searches: Rc<RefCell<VecDeque<scan::Search>>> = Rc::default();
    let said = Rc::new(std::cell::Cell::new(Instant::now()));
    let say_searching = {
        let (searches, said) = (searches.clone(), said.clone());
        move || {
            said.set(Instant::now());
            let n = searches.borrow().front().map_or(0, |s| s.count());
            announce_in(&dlg, &tf!("Ordner wird durchsucht, bisher {} Dateien.", n));
        }
    };
    let add: Rc<dyn Fn(Vec<PathBuf>)> = {
        let (searches, add_found, say_searching) = (searches.clone(), add_found.clone(), say_searching.clone());
        Rc::new(move |paths: Vec<PathBuf>| {
            let s = super::player::search(&paths);
            if searches.borrow().is_empty() {
                if let Ok(f) = s.rx.recv_timeout(Duration::from_millis(200)) {
                    add_found(f.files);
                    return;
                }
            }
            searches.borrow_mut().push_back(s);
            say_searching();
        })
    };
    let timer = Timer::new(&dlg);
    {
        let (items, searches, say_searching) = (items.clone(), searches.clone(), say_searching.clone());
        timer.on_tick(move |_| {
            fill(&items.borrow());
            let done = searches.borrow().front().map(|s| s.rx.try_recv());
            match done {
                Some(Ok(f)) => {
                    searches.borrow_mut().pop_front();
                    add_found(f.files);
                }
                Some(Err(_)) if said.get().elapsed() > Duration::from_secs(10) => say_searching(),
                _ => {}
            }
        });
    }
    timer.start(60, false);
    {
        let add = add.clone();
        let last_dir = last_dir.clone();
        b_add.on_click(move |_| {
            let mut b = FileDialog::builder(&dlg)
                .with_message(t("MIDI-Dateien zum Exportieren"))
                .with_wildcard(&super::player::midi_wildcard())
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
            add(paths);
        });
    }
    {
        let add = add.clone();
        let last_dir = last_dir.clone();
        b_folder.on_click(move |_| {
            let start = last_dir.borrow().as_ref().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
            let dd = DirDialog::builder(&dlg, t("Ordner mit MIDI-Dateien (samt Unterordnern)"), &start).build();
            if dd.show_modal() != ID_OK {
                return;
            }
            if let Some(p) = dd.get_path().map(PathBuf::from) {
                *last_dir.borrow_mut() = Some(p.clone());
                add(vec![p]);
            }
        });
    }
    {
        let add = add.clone();
        b_playlist.on_click(move |_| add(playlist.clone()));
    }
    let remove: Rc<dyn Fn()> = {
        let items = items.clone();
        Rc::new(move || {
            let Some(i) = list.get_selection().map(|i| i as usize) else { return };
            let name = {
                let mut v = items.borrow_mut();
                if i >= v.len() {
                    return;
                }
                v.remove(i).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
            };
            let left = items.borrow().len();
            list.delete(i as u32);
            let shown = list.get_count() as usize;
            if shown > 0 {
                select(i.min(shown - 1));
            }
            announce_in(&dlg, &tf!("{} entfernt, {} in der Liste.", name, left));
        })
    };
    {
        let remove = remove.clone();
        b_remove.on_click(move |_| remove());
    }
    list.on_key_down(move |e| {
        match &e {
            WindowEventData::Keyboard(k) if matches!(k.get_key_code(), Some(WXK_DELETE | WXK_NUMPAD_DELETE)) => {
                e.skip(false);
                remove();
            }
            // Pfeiltasten und alles andere wie gewohnt
            _ => e.skip(true),
        }
    });
    {
        let (items, searches) = (items.clone(), searches.clone());
        b_clear.on_click(move |_| {
            searches.borrow_mut().clear();
            items.borrow_mut().clear();
            list.clear();
            announce_in(&dlg, t("Liste geleert."));
        });
    }
    b_browse.on_click(move |_| {
        let dd = DirDialog::builder(&dlg, t("Zielordner für den Export"), &folder.get_value()).build();
        if dd.show_modal() == ID_OK {
            if let Some(p) = dd.get_path() {
                folder.set_value(&p);
            }
        }
    });
    {
        let items = items.clone();
        b_ok.on_click(move |_| {
            // Erst exportieren, wenn alles Gefundene in der Liste steht
            if !searches.borrow().is_empty() {
                say_searching();
                return;
            }
            if items.borrow().is_empty() {
                announce_in(&dlg, t("Die Liste ist leer. Bitte zuerst Dateien hinzufügen."));
                b_add.set_focus();
                return;
            }
            if !next_to.is_checked() && folder.get_value().trim().is_empty() {
                announce_in(&dlg, t("Bitte einen Zielordner angeben."));
                folder.set_focus();
                return;
            }
            dlg.end_modal(ID_OK);
        });
    }
    b_cancel.on_click(move |_| dlg.end_modal(ID_CANCEL));

    if items.borrow().is_empty() {
        b_add.set_focus();
    } else {
        list.set_focus();
    }
    let ok = dlg.show_modal() == ID_OK;
    timer.stop();
    let new = ExportSettings {
        format: Format::ALL[format.get_selection().unwrap_or(0) as usize % Format::ALL.len()],
        sample_rate: RATES[rate.get_selection().unwrap_or(0) as usize % RATES.len()],
        normalize: normalize.is_checked(),
        split: Split::ALL[split.get_selection().unwrap_or(0) as usize % Split::ALL.len()],
        black_midi: black.is_checked(),
        next_to_source: next_to.is_checked(),
        folder: Some(folder.get_value().trim().to_string()).filter(|s| !s.is_empty()).map(PathBuf::from),
        overwrite: overwrite.is_checked(),
    };
    dlg.destroy();
    let paths = items.borrow().clone();
    with(rc, |a| {
        a.s.export = new.clone();
        if let Some(d) = last_dir.borrow().clone() {
            a.s.last_dir = Some(d);
        }
        a.mark_settings();
        if ok {
            a.start_export(paths, &new, frame);
        }
    });
}

/// Nach dem Ende: Fehlerliste zeigen (ohne gehaltene Sperre)
pub(super) fn show_report(rc: &AppRc, frame: Frame) {
    if let Some(text) = with(rc, |a| a.export_report.take()).flatten() {
        super::dialogs::text_dialog(frame, t("Export – Bericht"), &text);
    }
}

fn announce_in(dlg: &Dialog, text: &str) {
    a11y::announce(dlg.get_handle(), text);
}

impl ProgressWin {
    fn new(frame: Frame, cancel: Arc<AtomicBool>, total: usize) -> ProgressWin {
        let dlg = Dialog::builder(&frame, t("Export läuft")).with_style(DialogStyle::DefaultDialogStyle).build();
        let dip = |v: i32| dlg.from_dip_int(v);
        let first = if total == 1 { t("Die Datei wird gerendert …").to_string() } else { tf!("{} Dateien werden gerendert …", total) };
        let text = StaticText::builder(&dlg).with_label(&first).build();
        text.set_min_size(Size::new(dip(440), -1));
        let gauge_label = StaticText::builder(&dlg).with_label(t("&Fortschritt:")).build();
        let gauge = Gauge::builder(&dlg).build();
        gauge.set_range(1000);
        gauge.set_accessibility_label(t("Fortschritt"));
        // Escape blendet nur aus; abgebrochen wird ausschließlich mit der Schaltfläche
        let b_hide = Button::builder(&dlg).with_id(ID_CANCEL).with_label(t("Im &Hintergrund weiterarbeiten")).build();
        let b_stop = Button::builder(&dlg).with_label(t("Export &abbrechen")).build();
        b_hide.on_click(move |_| dlg.show(false));
        b_stop.on_click(move |_| {
            cancel.store(true, Ordering::Relaxed);
            text.set_label(t("Wird abgebrochen …"));
            a11y::announce(dlg.get_handle(), t("Export wird abgebrochen."));
        });
        dlg.on_close(move |e| {
            if let WindowEventData::General(ev) = &e {
                if ev.can_veto() {
                    ev.veto();
                }
            }
            dlg.show(false);
        });
        let root = BoxSizer::builder(Orientation::Vertical).build();
        root.add(&text, 0, SizerFlag::Expand | SizerFlag::All, dip(10));
        root.add(&gauge_label, 0, SizerFlag::Left | SizerFlag::Right, dip(10));
        root.add(&gauge, 0, SizerFlag::Expand | SizerFlag::All, dip(10));
        let row = BoxSizer::builder(Orientation::Horizontal).build();
        row.add_stretch_spacer(1);
        row.add(&b_hide, 0, SizerFlag::Right, dip(6));
        row.add(&b_stop, 0, SizerFlag::Right, 0);
        root.add_sizer(&row, 0, SizerFlag::Expand | SizerFlag::Left | SizerFlag::Right | SizerFlag::Bottom, dip(10));
        dlg.set_sizer(root, true);
        dlg.fit();
        dlg.centre();
        dlg.show(true);
        b_hide.set_focus();
        ProgressWin { dlg, text, gauge, shown_text: first }
    }

    /// Wieder einblenden (Menü Exportieren während eines Exports)
    fn reveal(&self) {
        self.dlg.show(true);
        self.dlg.raise();
        self.dlg.set_focus();
    }

    fn update(&mut self, progress: f64, text: String) {
        self.gauge.set_value((progress * 1000.0).round().clamp(0.0, 1000.0) as i32);
        if text != self.shown_text {
            self.text.set_label(&text);
            self.shown_text = text;
        }
    }
}

impl App {
    /// Startet den Export im Hintergrund
    pub(super) fn start_export(&mut self, paths: Vec<PathBuf>, es: &ExportSettings, frame: Frame) {
        let current = self.current.and_then(|c| self.entries.get(c)).map(|e| e.path.clone());
        let mut used: Vec<(PathBuf, String)> = Vec::new();
        let mut names = Vec::new();
        let jobs: Vec<Job> = paths
            .iter()
            .map(|p| {
                let out_dir = match (&es.folder, es.next_to_source) {
                    (Some(f), false) => f.clone(),
                    _ => crate::archive::on_disk(p).parent().map(|d| d.to_path_buf()).unwrap_or_default(),
                };
                // Gleichnamige Dateien aus verschiedenen Ordnern im selben Zielordner unterscheiden
                let base = ex::safe_name(&p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default());
                let mut stem = base.clone();
                let mut k = 2;
                while used.iter().any(|(d, s)| *d == out_dir && s.eq_ignore_ascii_case(&stem)) {
                    stem = format!("{base} ({k})");
                    k += 1;
                }
                used.push((out_dir.clone(), stem.clone()));
                names.push(p.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default());
                // Das geöffnete Lied mit seinen (eventuell ungespeicherten) Änderungen
                let source = match (&self.timeline, &current) {
                    (Some(tl), Some(c)) if c == p => Source::Timeline(tl.clone()),
                    _ => Source::Path(p.clone()),
                };
                Job { source, stem, out_dir }
            })
            .collect();
        let mut render = RenderOptions::from_settings(&self.s.synth);
        // Black-MIDI-Modus beim Export eigens wählbar, mit dem eingestellten Mindestanschlag
        render.black = es.black_midi.then(|| self.s.synth.black_min_vel.clamp(1, 127) as u8);
        let opts = ExportOptions {
            format: es.format,
            sample_rate: es.sample_rate,
            normalize: es.normalize,
            split: es.split,
            overwrite: es.overwrite,
            render,
        };
        let (tx, rx) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let fonts = self.fonts.clone();
        let c2 = cancel.clone();
        let thread = std::thread::Builder::new()
            .name("export".into())
            .spawn(move || {
                ex::run_batch(jobs, fonts, opts, c2, move |m| {
                    let _ = tx.send(m);
                })
            })
            .ok();
        let total = names.len();
        let win = ProgressWin::new(frame, cancel.clone(), total);
        self.export = Some(ExportRun {
            rx,
            cancel,
            thread,
            names,
            progress: 0.0,
            done: 0,
            files: 0,
            errors: Vec::new(),
            cancelled: false,
            started: Instant::now(),
            first_dir: None,
            win,
        });
        let what = if total == 1 { t("1 Datei").to_string() } else { tf!("{} Dateien", total) };
        self.message(&tf!("Export von {} gestartet ({}).", what, t(es.format.label())), true);
    }

    /// Zeitgeber: Fortschritt übernehmen, am Ende Ergebnis melden
    pub(super) fn export_tick(&mut self) {
        let Some(run) = self.export.as_mut() else { return };
        let mut finished = false;
        while let Ok(m) = run.rx.try_recv() {
            match m {
                BatchMsg::Progress(p, done) => {
                    run.progress = p;
                    run.done = done;
                }
                BatchMsg::FileDone(i, r) => match r {
                    Ok(o) => {
                        run.files += o.files.len();
                        if run.first_dir.is_none() {
                            run.first_dir = o.files.first().and_then(|f| f.parent()).map(|d| d.to_path_buf());
                        }
                    }
                    Err(e) if e == "Abgebrochen" => run.cancelled = true,
                    Err(e) => run.errors.push(format!("{}: {e}", run.names.get(i).cloned().unwrap_or_default())),
                },
                BatchMsg::Finished => finished = true,
            }
        }
        if run.cancel.load(Ordering::Relaxed) {
            run.cancelled = true;
        }
        if !finished {
            let total = run.total();
            let pct = (run.progress * 100.0).floor() as u32;
            let elapsed = run.started.elapsed().as_secs_f64();
            let remaining = if run.progress > 0.03 && elapsed > 3.0 {
                tf!(", noch etwa {}", speak_time(elapsed * (1.0 - run.progress) / run.progress))
            } else {
                String::new()
            };
            let text = if run.cancelled {
                t("Wird abgebrochen …").to_string()
            } else if total == 1 {
                tf!("{} % gerendert{}.", pct, remaining)
            } else {
                tf!("{} von {} Dateien fertig, insgesamt {} %{}.", run.done, total, pct, remaining)
            };
            run.win.update(run.progress, text);
            return;
        }
        let Some(mut run) = self.export.take() else { return };
        if let Some(th) = run.thread.take() {
            let _ = th.join();
        }
        run.win.dlg.destroy();
        let where_ = run.first_dir.as_ref().map(|d| tf!(" in {}", d.display())).unwrap_or_default();
        let files = match run.files {
            1 => t("1 Datei").to_string(),
            n => tf!("{} Dateien", n),
        };
        let mut msg = if run.cancelled {
            tf!("Export abgebrochen. {} gespeichert{}.", files, where_)
        } else {
            tf!("Export fertig: {} gespeichert{}, Dauer {}.", files, where_, speak_time(run.started.elapsed().as_secs_f64()))
        };
        if !run.errors.is_empty() {
            msg += &tf!(" {} Fehler, siehe Bericht.", run.errors.len());
            self.export_report = Some(tf!("Fehler beim Export:\n\n{}", run.errors.join("\n")));
            self.w.frame.post_menu_command(ID_EXPORT_REPORT);
        }
        self.message(&msg, true);
    }

    /// Beim Beenden: laufenden Export abbrechen? (false: Fenster bleibt offen)
    pub(super) fn confirm_stop_export(&mut self) -> bool {
        let Some(run) = &self.export else { return true };
        if !ask_yes_no(self.w.frame, t("Ein Export läuft noch. Abbrechen und MIDI Studio beenden?"), APP_NAME) {
            return false;
        }
        run.cancel.store(true, Ordering::Relaxed);
        // Kurz warten, damit temporäre und halbfertige Dateien noch aufgeräumt werden
        if let Some(run) = self.export.take() {
            let t0 = Instant::now();
            while run.thread.as_ref().is_some_and(|t| !t.is_finished()) && t0.elapsed() < Duration::from_secs(5) {
                std::thread::sleep(Duration::from_millis(20));
            }
            run.win.dlg.destroy();
        }
        true
    }
}
