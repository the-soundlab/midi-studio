//! Track-Editor: eigenes Fenster mit Spurliste, Bearbeiten, Rückgängig und Speichern.
//!
//! Der Reiter „MIDI-Player“ bleibt dadurch ein schlichter Player; alles, was die Datei
//! verändert, liegt hier. Das Fenster gehört zum Hauptfenster (kein eigener Taskleisten-
//! Eintrag, schließt mit ihm) und schickt seine Befehle an denselben `dispatch`, Dialoge
//! öffnen sich aber über ihm.

use super::*;
use wxdragon::accessible::AccRole;

#[derive(Clone, Copy)]
pub(crate) struct EditorW {
    pub frame: Frame,
    pub headline: StaticText,
    pub play: Button,
    pub rec: Button,
    pub tracks: ListCtrl,
    /// Spielfläche: hier spielt die PC-Tastatur wie im Instrument-Reiter (für die Aufnahme)
    pub area: Panel,
    pub status: StatusBar,
}

const EDITOR_HELP: &str = "Track-Editor

Spuren (in der Spurliste)
Eingabetaste oder F2: Spur bearbeiten (Name, Kanal, Instrument, Transponieren, Anschlag, Lautstärke)
Strg+E: Ereignisse der Spur anzeigen und bearbeiten
Strg+M: Spur stumm, Strg+Umschalt+M: Spur solo
Entf: Spur löschen
Leertaste: Abspielen oder Pause
Kontextmenütaste oder Umschalt+F10: weitere Aktionen

Aufnahme und Komponieren
Strg+R: Aufnahme starten oder beenden. Das Gespielte wird eine neue Spur, mit Kanal, Instrument und Reglern wie im Instrument-Reiter. Mit „In die gewählte Spur aufnehmen“ im Menü Aufnahme kommt es stattdessen in die ausgewählte Spur; dort werden nur geänderte Einstellungen mitgeschrieben.
Gespielt wird in der Spielfläche des Track-Editors (Tasten wie im Instrument-Reiter: Buchstaben und Ziffern spielen, Pfeile wechseln Kanal und Oktave, Bild auf/ab das Instrument, Leertaste ist das Pedal), im Instrument-Reiter oder am MIDI-Eingang.
Steht das Lied, zählt das Metronom einen Takt vor; die Aufnahme beginnt am Anfang des Takts. Läuft das Lied schon, beginnt sie sofort. Metronom und Vorzähler im Menü Aufnahme.
Pause oder Stopp beenden die Aufnahme ebenfalls. Pitchbend, Pedal und Regler werden mit aufgenommen.
Strg+N: neue, leere MIDI-Datei zum Komponieren (120 Schläge pro Minute, 4/4-Takt)
Strg+Q: ausgewählte Spur quantisieren (Notenanfänge aufs Raster)
Strg+I: Noten von Hand eingeben, Note für Note. Im Dialog Takt, Schlag, Tonhöhe, Länge und Anschlag wählen; die Eingabetaste fügt die Note ein und rückt weiter, „Pause“ rückt ohne Note weiter, „Letzte zurücknehmen“ nimmt die letzte Note oder Pause zurück. Auf der Spielfläche des Dialogs (und im Instrument-Reiter) gespielte Töne werden direkt eingefügt; gleichzeitig gehaltene Tasten ergeben einen Akkord.
Strg+L: Notenliste der Spur. Pfeiltasten wählen (mit Umschalt mehrere, Strg+A alle); Strg+Pfeil hoch/runter: Halbton (mit Umschalt Oktave), Strg+Pfeil links/rechts: um das Raster verschieben (mit Umschalt um einen Takt), Alt+Pfeil links/rechts: kürzer/länger, Alt+Pfeil hoch/runter: Anschlag; Leertaste: anhören, Eingabetaste: bearbeiten, Einfg: neue Note, Entf: löschen, Strg+Z: zurücknehmen. Alles auch im Kontextmenü.
Strg+Umschalt+L: Reglerkurven der Spur (Lautstärke, Ausdruck, Panorama, Pitchbend, Pedal und andere). Oben den Regler wählen, darunter steht jeder Wert mit seiner Position. Tasten wie in der Notenliste: Strg+Pfeil hoch/runter ändert den Wert (mit Umschalt in großen Schritten), Strg+Pfeil links/rechts die Position (mit Umschalt um einen Takt), Eingabetaste: bearbeiten, Einfg: neuer Wert, Entf: löschen, Leertaste: ab hier abspielen. Strg+R schreibt eine Rampe: ein gleichmäßiger Verlauf von einem Wert zum anderen, zum Beispiel zum Ausblenden. Sind mehrere Werte ausgewählt, reicht sie vom ersten bis zum letzten.
Menü Spur, „Leere Spur hinzufügen“: neue Spur ohne Noten, zum Beispiel für die Noteneingabe
Menü Wiedergabe, „Metronom bei der Wiedergabe“: klickt auch beim normalen Abspielen auf den Schlägen des Lieds

Takte (Menü Bearbeiten; Vorgabe ist der Takt der Abspielstelle)
Strg+C: Takte kopieren (gewählte Spur oder alle Spuren), Strg+X: ausschneiden
Strg+V: Takte einfügen, auch mehrmals hintereinander: dazumischen, ersetzen oder einfügen (alles dahinter rückt nach). Takte aus einer Spur kommen in die gewählte Spur, auf deren Kanal und mit deren Klang.
„Takte löschen“ (der Rest rückt nach vorn) und „Leere Takte einfügen“ wirken auf alle Spuren.

Schleife und Punch-in
Strg+Umschalt+1 und Strg+Umschalt+2 setzen die Punkte A und B, Strg+Umschalt+3 hebt die Schleife auf. Menü Wiedergabe, A-B-Schleife, „Schleife über Takte“: A und B genau auf Taktgrenzen.
Mit A-B-Schleife nimmt Strg+R in Durchgängen auf: alle übereinander, oder mit „Schleifendurchgänge als eigene Spuren“ (Menü Aufnahme) jeder Durchgang als eigene Spur. Knapp vor B angeschlagene Töne kommen auf A.
„Punch-in zwischen A und B“ (Menü Aufnahme): das Lied läuft einen Takt vor A los, aufgenommen wird nur zwischen A und B, bei B ist Schluss. Mit „In die gewählte Spur aufnehmen“ ersetzt das Gespielte dort den Bereich.

Datei
Strg+Z: Rückgängig (bis zu 50 Schritte)
Strg+S: Speichern, Strg+Umschalt+S: Speichern unter
Menü Datei, „Automatische Sicherung“: hält ungespeicherte Änderungen und eine laufende Aufnahme alle paar Sekunden fest. Nach einem Absturz bietet MIDI Studio sie beim Start an; „Sicherung wiederherstellen“ im selben Menü fragt noch einmal.
Escape: Track-Editor schließen (Änderungen bleiben erhalten, bis die Datei gewechselt wird)

Wiedergabe (wie in der DAW von SuperSynth)
Strg+Leertaste oder Strg+P: Abspielen oder Pause
Strg+Umschalt+Leertaste: Stopp und zurück zum Anfang
Strg+Umschalt+F und Strg+Umschalt+B: 10 Sekunden vor und zurück
Strg+G: Gehe zu Position
Strg+Umschalt+I: Was läuft gerade?
F12: Alle Noten aus

Die Statusleiste nennt Zustand, Position und ob es ungespeicherte Änderungen gibt (in NVDA mit NVDA+Ende vorlesen).";

const EDITOR_HELP_EN: &str = "Track Editor

Tracks (in the track list)
Enter or F2: edit track (name, channel, instrument, transpose, velocity, volume)
Ctrl+E: show and edit the events of the track
Ctrl+M: mute track, Ctrl+Shift+M: solo track
Del: delete track
Space: play or pause
Applications key or Shift+F10: more actions

Recording and composing
Ctrl+R: start or stop recording. What you play becomes a new track, with channel, instrument and controllers as in the Instrument tab. With “Record Into the Selected Track” in the Record menu it goes into the selected track instead; only changed settings are written there.
Play in the play area of the track editor (keys as in the Instrument tab: letters and digits play, arrows change channel and octave, Page Up/Down the instrument, Space is the pedal), in the Instrument tab or on the MIDI input.
If the song is stopped, the metronome counts in one bar; recording starts at the beginning of the bar. If the song is already playing, it starts at once. Metronome and count-in in the Record menu.
Pause or stop also end the recording. Pitch bend, pedal and controllers are recorded too.
Ctrl+N: new, empty MIDI file for composing (120 beats per minute, 4/4 time)
Ctrl+Q: quantize the selected track (note starts onto the grid)
Ctrl+I: enter notes by hand, one by one. In the dialog choose bar, beat, pitch, length and velocity; Enter inserts the note and moves on, “Rest” moves on without a note, “Undo Last” takes back the last note or rest. Notes played in the dialog's play area (and in the Instrument tab) are inserted directly; keys held together make a chord.
Ctrl+L: note list of the track. Arrow keys select (with Shift several, Ctrl+A all); Ctrl+Up/Down arrow: semitone (with Shift octave), Ctrl+Left/Right arrow: move by the grid (with Shift by one bar), Alt+Left/Right arrow: shorter/longer, Alt+Up/Down arrow: velocity; Space: listen, Enter: edit, Ins: new note, Del: delete, Ctrl+Z: undo. Everything is also in the context menu.
Ctrl+Shift+L: controller curves of the track (volume, expression, pan, pitch bend, pedal and others). Choose the controller at the top; below it every value is listed with its position. Keys as in the note list: Ctrl+Up/Down arrow changes the value (with Shift in large steps), Ctrl+Left/Right arrow the position (with Shift by one bar), Enter: edit, Ins: new value, Del: delete, Space: play from here. Ctrl+R writes a ramp: an even change from one value to another, for example to fade out. If several values are selected, it runs from the first to the last.
Track menu, “Add Empty Track”: a new track without notes, for example for note entry
Playback menu, “Metronome During Playback”: clicks on the beats of the song during normal playback too

Bars (Edit menu; the default is the bar of the playback position)
Ctrl+C: copy bars (selected track or all tracks), Ctrl+X: cut
Ctrl+V: paste bars, also several times in a row: mix in, replace or insert (everything after it moves back). Bars from one track go into the selected track, on its channel and with its sound.
“Delete Bars” (the rest moves forward) and “Insert Empty Bars” work on all tracks.

Loop and punch-in
Ctrl+Shift+1 and Ctrl+Shift+2 set points A and B, Ctrl+Shift+3 clears the loop. Playback menu, A-B Loop, “Loop Over Bars”: A and B exactly on bar lines.
With an A-B loop, Ctrl+R records in passes: all layered, or with “Loop Passes as Separate Tracks” (Record menu) each pass as a track of its own. Notes struck just before B go to A.
“Punch In Between A and B” (Record menu): the song starts one bar before A, only the part between A and B is recorded, and it stops at B. With “Record Into the Selected Track” what you play replaces that range there.

File
Ctrl+Z: undo (up to 50 steps)
Ctrl+S: save, Ctrl+Shift+S: save as
File menu, “Automatic Backup”: keeps unsaved changes and a running recording safe every few seconds. After a crash MIDI Studio offers them at the next start; “Restore Backup” in the same menu asks again.
Escape: close the track editor (changes are kept until the file is changed)

Playback (as in the SuperSynth DAW)
Ctrl+Space or Ctrl+P: play or pause
Ctrl+Shift+Space: stop and return to the start
Ctrl+Shift+F and Ctrl+Shift+B: 10 seconds forward and back
Ctrl+G: go to position
Ctrl+Shift+I: what is playing right now?
F12: all notes off

The status bar shows the state, the position and whether there are unsaved changes (in NVDA read it with NVDA+End).";

/// Schalter der Menüs: Metronom bei der Aufnahme, Vorzähler, in die gewählte Spur, Metronom
/// bei der Wiedergabe, Punch-in, Durchgänge als Spuren, automatische Sicherung
fn build_menus(frame: &Frame, [metronome, count_in, into_selected, play_metronome, punch, takes, autosave]: [bool; 7]) {
    let file = Menu::builder().build();
    item(&file, ID_NEW_FILE, tl!("&Neue MIDI-Datei …\tCtrl+N"), tl!("Legt eine leere MIDI-Datei zum Komponieren an"));
    file.append_separator();
    item(&file, ID_SAVE, tl!("&Speichern\tCtrl+S"), tl!("Speichert die bearbeitete MIDI-Datei"));
    item(&file, ID_SAVE_AS, tl!("Speichern &unter …\tCtrl+Shift+S"), "");
    file.append_separator();
    checkable(
        &file,
        ID_AUTOSAVE,
        tl!("&Automatische Sicherung"),
        tl!("Sichert ungespeicherte Änderungen, damit nach einem Absturz nichts verloren ist"),
        ItemKind::Check,
    )
    .check(autosave);
    item(&file, ID_BACKUP_RESTORE, tl!("Sicherung &wiederherstellen …"), tl!("Lädt Änderungen, die bei einem Absturz nicht gespeichert waren"));
    file.append_separator();
    item(
        &file,
        ID_EDITOR_CLOSE,
        tl!("Track-Editor schl&ießen"),
        tl!("Auch mit Escape; die Änderungen bleiben erhalten"),
    );

    let edit = Menu::builder().build();
    item(&edit, ID_UNDO, tl!("&Rückgängig\tCtrl+Z"), "");
    edit.append_separator();
    item(&edit, ID_TEMPO_SCALE, tl!("&Tempo der Datei ändern …"), tl!("Ändert alle Tempoangaben dauerhaft"));
    edit.append_separator();
    item(&edit, ID_BARS_COPY, tl!("Takte &kopieren …\tCtrl+C"), tl!("Merkt sich Takte der gewählten Spur oder aller Spuren"));
    item(&edit, ID_BARS_CUT, tl!("Takte a&usschneiden …\tCtrl+X"), tl!("Merkt sich die Takte und leert sie"));
    item(&edit, ID_BARS_PASTE, tl!("Takte &einfügen …\tCtrl+V"), tl!("Dazumischen, ersetzen oder einfügen, auch mehrmals hintereinander"));
    edit.append_separator();
    item(&edit, ID_BARS_DELETE, tl!("Takte lö&schen …"), tl!("In allen Spuren; alles dahinter rückt nach vorn"));
    item(&edit, ID_BARS_INSERT, tl!("&Leere Takte einfügen …"), tl!("In allen Spuren; alles dahinter rückt nach hinten"));

    let track = Menu::builder().build();
    item(
        &track,
        ID_TRACK_EDIT,
        tl!("Spur &bearbeiten …\tF2"),
        tl!("Name, Kanal, Instrument, Transponieren, Anschlag"),
    );
    item(&track, ID_TRACK_EVENTS, tl!("&Ereignisse …\tCtrl+E"), tl!("Noten, Regler und Texte ansehen und ändern"));
    item(&track, ID_TRACK_MUTE, tl!("&Stumm\tCtrl+M"), "");
    item(&track, ID_TRACK_SOLO, tl!("S&olo\tCtrl+Shift+M"), "");
    item(&track, ID_NOTE_ENTRY, tl!("&Noten eingeben …\tCtrl+I"), tl!("Note für Note mit Tonhöhe, Länge und Position, auch mit der Klaviatur"));
    item(&track, ID_NOTE_LIST, tl!("No&tenliste …\tCtrl+L"), tl!("Alle Noten der Spur als Liste: auswählen, anhören, ändern"));
    item(&track, ID_CURVES, tl!("&Reglerkurven …\tCtrl+Shift+L"), tl!("Lautstärke, Panorama, Pitchbend, Pedal und andere Regler als Liste, mit Rampen"));
    item(&track, ID_QUANTIZE, tl!("&Quantisieren …\tCtrl+Q"), tl!("Rückt die Notenanfänge der Spur auf ein Raster"));
    track.append_separator();
    item(&track, ID_TRACK_ADD, tl!("Leere Spur &hinzufügen"), tl!("Für eine weitere Stimme, die du mit Strg+I eingibst oder aufnimmst"));
    item(&track, ID_TRACK_DELETE, tl!("Spur &löschen …"), tl!("Auch mit Entf in der Spurliste"));

    let rec = Menu::builder().build();
    item(&rec, ID_REC_TOGGLE, tl!("Aufnahme &starten/beenden\tCtrl+R"), tl!("Nimmt das Gespielte in eine Spur auf"));
    rec.append_separator();
    checkable(&rec, ID_REC_INTO_SELECTED, tl!("In die &gewählte Spur aufnehmen"), tl!("Sonst wird jede Aufnahme eine neue Spur"), ItemKind::Check).check(into_selected);
    checkable(&rec, ID_REC_METRONOME, tl!("&Metronom bei der Aufnahme"), "", ItemKind::Check).check(metronome);
    checkable(&rec, ID_REC_COUNT_IN, tl!("&Vorzähler (ein Takt)"), tl!("Nur wenn das Lied beim Start steht"), ItemKind::Check).check(count_in);
    rec.append_separator();
    checkable(
        &rec,
        ID_REC_PUNCH,
        tl!("&Punch-in zwischen A und B"),
        tl!("Mit A-B-Schleife: nur zwischen A und B aufnehmen; das Lied läuft einen Takt vorher los und hält bei B an"),
        ItemKind::Check,
    )
    .check(punch);
    checkable(
        &rec,
        ID_REC_TAKES,
        tl!("Schleifen&durchgänge als eigene Spuren"),
        tl!("Mit A-B-Schleife: jeder Durchgang wird eine eigene Spur, sonst liegen alle übereinander"),
        ItemKind::Check,
    )
    .check(takes);

    // Wie in der DAW von SuperSynth: Strg+Leertaste spielt/hält an, mit Umschalt Stopp und Anfang.
    // Strg+P gilt zusätzlich wie im Hauptfenster.
    let play = Menu::builder().build();
    item(&play, ID_PLAY_PAUSE, tl!("&Abspielen/Pause\tCtrl+Space"), tl!("Auch Strg+P"));
    item(&play, ID_STOP, tl!("S&topp und zum Anfang\tCtrl+Shift+Space"), "");
    play.append_separator();
    item(&play, ID_FORWARD, tl!("Vor&spulen (10 Sekunden)\tCtrl+Shift+F"), "");
    item(&play, ID_BACKWARD, tl!("&Zurückspulen (10 Sekunden)\tCtrl+Shift+B"), "");
    item(&play, ID_GOTO, tl!("Gehe zu &Position …\tCtrl+G"), "");
    item(&play, ID_SAY_STATUS, tl!("Was läuft &gerade?\tCtrl+Shift+I"), "");
    item(&play, ID_PANIC, tl!("Alle &Noten aus\tF12"), "");
    play.append_separator();
    let ab = Menu::builder().build();
    item(&ab, ID_LOOP_A, tl!("Punkt &A auf die aktuelle Stelle setzen\tCtrl+Shift+1"), "");
    item(&ab, ID_LOOP_B, tl!("Punkt &B auf die aktuelle Stelle setzen\tCtrl+Shift+2"), tl!("Die Wiedergabe springt danach immer wieder von B zurück zu A"));
    item(&ab, ID_LOOP_BARS, tl!("Schleife über &Takte …"), tl!("A an den Anfang des ersten, B an das Ende des letzten Takts"));
    item(&ab, ID_LOOP_CLEAR, tl!("Schleife auf&heben\tCtrl+Shift+3"), "");
    let _ = play.append_submenu(ab, t("A-&B-Schleife"), "");
    checkable(&play, ID_PLAY_METRONOME, tl!("&Metronom bei der Wiedergabe"), tl!("Klickt auf den Schlägen des Lieds"), ItemKind::Check).check(play_metronome);

    let help = Menu::builder().build();
    item(&help, ID_EDITOR_HELP, tl!("&Tastenkürzel\tF1"), "");

    let bar = MenuBar::builder()
        .append(file, t("&Datei"))
        .append(edit, t("&Bearbeiten"))
        .append(track, t("&Spur"))
        .append(play, t("&Wiedergabe"))
        .append(rec, t("&Aufnahme"))
        .append(help, t("&Hilfe"))
        .build();
    frame.set_menu_bar(bar);
}

/// Öffnet den Track-Editor oder holt ihn nach vorn.
pub(super) fn open(rc: &AppRc, main: Frame) {
    let existing = rc.try_borrow().ok().and_then(|a| a.editor());
    if let Some(ed) = existing {
        if ed.frame.is_iconized() {
            ed.frame.iconize(false);
        }
        ed.frame.raise();
        ed.tracks.set_focus();
        return;
    }

    let frame = Frame::builder().with_parent(&main).with_title(t("Track-Editor")).with_size(Size::new(900, 600)).build();
    frame.set_size(frame.from_dip(Size::new(900, 600)));
    frame.set_min_size(frame.from_dip(Size::new(560, 380)));
    if let Some(bmp) = Bitmap::from_rgba(include_bytes!("../../assets/icon_128.rgba"), 128, 128) {
        frame.set_icon(&bmp);
    }
    let switches = rc.try_borrow().map(|a| [a.s.rec_metronome, a.s.rec_count_in, a.s.rec_into_selected, a.s.play_metronome, a.s.rec_punch, a.s.rec_takes, a.s.autosave]).unwrap_or([true, true, false, false, false, false, true]);
    build_menus(&frame, switches);

    let panel = Panel::builder(&frame).build();
    panel.set_accessibility_role(AccRole::Pane);
    let dip = |v: i32| panel.from_dip_int(v);

    let headline = StaticText::builder(&panel).with_label(t("Keine Datei geladen")).build();
    if let Some(f) = Font::builder().with_face_name("Segoe UI").with_point_size(13).with_weight(FontWeight::Bold).build() {
        headline.set_font(&f);
    }
    let tracks_label = StaticText::builder(&panel).with_label(t("Sp&uren:")).build();
    let tracks = ListCtrl::builder(&panel).with_style(ListCtrlStyle::Report | ListCtrlStyle::SingleSel).build();
    for (k, (name, fmt, w)) in [
        (tl!("Nr."), ListColumnFormat::Right, 40),
        (tl!("Name"), ListColumnFormat::Left, 190),
        (tl!("Kanal"), ListColumnFormat::Left, 60),
        (tl!("Instrument"), ListColumnFormat::Left, 220),
        (tl!("Noten"), ListColumnFormat::Right, 70),
        (tl!("Zustand"), ListColumnFormat::Left, 80),
    ]
    .into_iter()
    .enumerate()
    {
        tracks.insert_column(k as i64, t(name), fmt, dip(w));
    }
    tracks.set_accessibility_label(t("Spuren"));

    let mk = |l: &str| Button::builder(&panel).with_label(l).build();
    let edit = mk(t("Bearbeiten … (F2)"));
    let events = mk(t("Ereignisse … (Strg+E)"));
    let mute = mk(t("Stumm (Strg+M)"));
    let solo = mk(t("Solo (Strg+Umschalt+M)"));
    let delete = mk(t("Löschen … (Entf)"));
    let play = mk(t("Abspielen (Strg+Leertaste)"));
    let rec = mk(t("Aufnahme (Strg+R)"));
    let save = mk(t("Speichern (Strg+S)"));
    let area_label = StaticText::builder(&panel).with_label(t("Spiel&fläche (PC-Tastatur, für die Aufnahme):")).build();
    let area = Panel::builder(&panel).build();
    area.set_can_focus(true);
    area.set_min_size(Size::new(dip(300), dip(48)));
    area.set_background_color(Colour::rgb(40, 44, 52));
    area.set_accessibility_label(t("Spielfläche"));
    area.set_accessibility_role(AccRole::Client);
    let close = mk(t("Schließen (Esc)"));

    let root = BoxSizer::builder(Orientation::Vertical).build();
    root.add(&headline, 0, SizerFlag::Expand | SizerFlag::All, dip(8));
    root.add(&tracks_label, 0, SizerFlag::Left | SizerFlag::Right | SizerFlag::Bottom, dip(8));
    root.add(&tracks, 1, SizerFlag::Expand | SizerFlag::Left | SizerFlag::Right | SizerFlag::Bottom, dip(8));
    let row1 = WrapSizer::builder(Orientation::Horizontal).build();
    for b in [edit, events, mute, solo, delete] {
        row1.add(&b, 0, SizerFlag::Right | SizerFlag::Bottom, dip(4));
    }
    root.add_sizer(&row1, 0, SizerFlag::Expand | SizerFlag::Left | SizerFlag::Right, dip(8));
    root.add(&area_label, 0, SizerFlag::Left | SizerFlag::Right | SizerFlag::Top, dip(8));
    root.add(&area, 0, SizerFlag::Expand | SizerFlag::Left | SizerFlag::Right | SizerFlag::Top, dip(8));
    let row2 = BoxSizer::builder(Orientation::Horizontal).build();
    row2.add(&play, 0, SizerFlag::Right, dip(4));
    row2.add(&rec, 0, SizerFlag::Right, dip(4));
    row2.add(&save, 0, SizerFlag::Right, dip(4));
    row2.add_stretch_spacer(1);
    row2.add(&close, 0, SizerFlag::AlignCenterVertical, 0);
    root.add_sizer(&row2, 0, SizerFlag::Expand | SizerFlag::All, dip(8));
    panel.set_sizer(root, true);

    let status = StatusBar::builder(&frame).with_fields_count(1).build();
    let ed = EditorW { frame, headline, play, rec, tracks, area, status };

    // --- Ereignisse ---
    {
        let h = rc.clone();
        // Erledigt: nicht ans Hauptfenster weiterreichen (wxDragon lässt Ereignisse sonst
        // aufsteigen, dann lief jeder Editor-Befehl zweimal: Strg+M hob sich selbst auf,
        // Dialoge kamen doppelt, die Aufnahme stoppte sofort wieder)
        frame.on_menu(move |e: Event| {
            e.skip(false);
            dispatch(&h, frame, e.get_id());
        });
    }
    for (b, id) in [
        (edit, ID_TRACK_EDIT),
        (events, ID_TRACK_EVENTS),
        (mute, ID_TRACK_MUTE),
        (solo, ID_TRACK_SOLO),
        (delete, ID_TRACK_DELETE),
        (play, ID_PLAY_PAUSE),
        (rec, ID_REC_TOGGLE),
        (save, ID_SAVE),
        (close, ID_EDITOR_CLOSE),
    ] {
        let h = rc.clone();
        b.on_click(move |_| dispatch(&h, frame, id));
    }
    {
        let h = rc.clone();
        tracks.on_item_activated(move |_| dispatch(&h, frame, ID_TRACK_EDIT));
        let h = rc.clone();
        on_list_key(&tracks, move |key, ctrl, _| {
            match key {
                WXK_DELETE => dispatch(&h, frame, ID_TRACK_DELETE),
                WXK_SPACE if !ctrl => dispatch(&h, frame, ID_PLAY_PAUSE),
                _ => return false,
            }
            true
        });
        let h = rc.clone();
        tracks.bind_internal(EventType::CONTEXT_MENU, move |_e| {
            if h.try_borrow().map(|a| a.selected_track().is_none()).unwrap_or(true) {
                return;
            }
            let mut menu = Menu::builder().build();
            item(&menu, ID_TRACK_EDIT, tl!("Spur &bearbeiten …\tF2"), "");
            item(&menu, ID_TRACK_EVENTS, tl!("&Ereignisse …\tCtrl+E"), "");
            item(&menu, ID_TRACK_MUTE, tl!("&Stumm\tCtrl+M"), "");
            item(&menu, ID_TRACK_SOLO, tl!("S&olo\tCtrl+Shift+M"), "");
            menu.append_separator();
            item(&menu, ID_TRACK_DELETE, tl!("Spur &löschen …"), "");
            tracks.popup_menu(&mut menu, None);
        });
    }
    {
        // Escape schließt, Strg+P spielt wie im Hauptfenster, Medientasten steuern die Wiedergabe
        let h = rc.clone();
        frame.on_char_hook(move |e| {
            let id = match &e {
                WindowEventData::Keyboard(k) => {
                    let code = k.get_key_code();
                    let plain = !k.control_down() && !k.alt_down() && !k.shift_down();
                    if plain && code == Some(WXK_ESCAPE) {
                        Some(ID_EDITOR_CLOSE)
                    } else if k.control_down() && !k.alt_down() && !k.shift_down() && code == Some('P' as i32) {
                        Some(ID_PLAY_PAUSE)
                    } else {
                        media_key(k.get_raw_key_code())
                    }
                }
                _ => None,
            };
            // Verbrauchte Tasten ausdrücklich nicht weiterreichen (sonst schaltete Strg+P doppelt)
            e.skip(id.is_none());
            if let Some(id) = id {
                dispatch(&h, frame, id);
            }
        });
    }
    {
        // Spielfläche: Fokus gibt der PC-Tastatur das Spielen frei; beim Verlassen loslassen
        area.on_set_focus(move |e| {
            e.skip(true);
            frame.post_menu_command(ID_INST_SAY);
        });
        let h = rc.clone();
        area.on_kill_focus(move |e| {
            with(&h, |a| a.keys.borrow_mut().release_all());
            e.skip(true);
        });
        area.on_mouse_left_down(move |_| area.set_focus());
    }
    {
        let h = rc.clone();
        frame.on_close(move |e| {
            with(&h, |a| {
                // Eine laufende Aufnahme nicht verlieren
                a.finish_recording();
                a.keys.borrow_mut().play_hwnd2 = std::ptr::null_mut();
                a.ed = None;
                a.editor_shown = Default::default();
            });
            e.skip(true);
        });
    }
    add_drop_target(&frame, rc);

    with(rc, |a| {
        a.keys.borrow_mut().play_hwnd2 = area.get_handle() as _;
        a.ed = Some(ed);
        a.editor_shown = Default::default();
        a.fill_tracks(None);
        a.update_editor();
    });
    frame.centre();
    super::snap::attach(frame.get_handle() as isize);
    frame.show(true);
    tracks.set_focus();
}

impl App {
    /// Der Track-Editor, solange sein Fenster offen ist
    pub(super) fn editor(&self) -> Option<EditorW> {
        self.ed.filter(|e| e.frame.is_valid() && e.tracks.is_valid())
    }

    /// Fenster für Dialoge: der Track-Editor, wenn offen, sonst das Hauptfenster
    pub(super) fn dialog_parent(&self) -> Frame {
        self.editor().map(|e| e.frame).unwrap_or(self.w.frame)
    }

    /// Titel, Überschrift, Abspielknopf und Statusleiste des Track-Editors. Läuft mit dem
    /// Zeitgeber; jedes Element wird nur bei einer echten Änderung gesetzt, damit
    /// Bildschirmleser den fokussierten Knopf nicht immer wieder neu ansagen.
    pub(super) fn update_editor(&mut self) {
        let Some(ed) = self.editor() else { return };
        let (position, playing) = {
            let e = lock(&self.shared);
            (e.position(), e.is_playing())
        };
        let name = self.current.and_then(|c| self.entries.get(c)).map(|e| e.name.clone());
        let title = match (&name, self.song.is_some()) {
            (Some(n), true) => tf!("{}{} – Track-Editor", if self.dirty { "*" } else { "" }, n),
            _ => t("Track-Editor").to_string(),
        };
        let head = if self.song.is_some() { esc(&self.song_title()) } else { t("Keine Datei geladen").to_string() };
        let label =
            if playing { t("Pause (Strg+Leertaste)") } else { t("Abspielen (Strg+Leertaste)") }.to_string();
        let rec_status = self.rec_status();
        let rec_label = if rec_status.is_some() { t("Aufnahme beenden (Strg+R)") } else { t("Aufnahme (Strg+R)") }.to_string();
        let mut status = match (self.song.is_some(), position) {
            (true, Some((pos, dur))) => {
                tf!("{}: {} von {}", if playing { t("Wiedergabe") } else { t("Angehalten") }, fmt_time(pos), fmt_time(dur))
            }
            _ => t("Keine Datei geladen. Im Hauptfenster eine MIDI-Datei abspielen.").to_string(),
        };
        if let Some(r) = rec_status {
            status = format!("{r}  ·  {status}");
        }
        if self.dirty {
            status += t("  ·  ungespeicherte Änderungen");
        }
        let new = [title, head, label, status, rec_label];
        for (k, text) in new.into_iter().enumerate() {
            if self.editor_shown[k] == text {
                continue;
            }
            match k {
                0 => ed.frame.set_title(&text),
                1 => ed.headline.set_label(&text),
                2 => ed.play.set_label(&text),
                3 => ed.status.set_status_text(&text, 0),
                _ => ed.rec.set_label(&text),
            }
            self.editor_shown[k] = text;
        }
    }
}

pub(super) fn editor_help(frame: Frame) {
    dialogs::text_dialog(frame, t("Tastenkürzel im Track-Editor"), if en() { EDITOR_HELP_EN } else { EDITOR_HELP });
}
