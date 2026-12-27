//! Automatische Sicherung in der Oberfläche: regelmäßig sichern, beim Start nach Sicherungen eines
//! abgestürzten Programms fragen und sie wieder laden (siehe `backup.rs`).

use super::*;
use crate::backup::{self, Meta, Orphan};
use std::collections::HashSet;

pub(super) fn dir() -> PathBuf {
    crate::settings::data_dir().join("Sicherung")
}

/// Bietet gefundene Sicherungen an, die neueste zuerst. `startup`: nach dem Programmstart, sonst
/// aus dem Menü (dann gibt es auch eine Meldung, wenn keine da ist).
pub(super) fn restore_dialog(rc: &AppRc, startup: bool) {
    let Ok(parent) = rc.try_borrow().map(|a| a.dialog_parent()) else { return };
    let list = backup::orphans(&dir());
    if list.is_empty() {
        if !startup {
            with(rc, |a| a.message(t("Es gibt keine Sicherung zum Wiederherstellen."), true));
        }
        return;
    }
    let mut rest = list.len();
    for o in list {
        rest -= 1;
        let what = tf!(
            "Von „{}“ gibt es eine automatische Sicherung mit Änderungen, die nicht gespeichert wurden ({}).",
            o.meta.name,
            backup::age(o.meta.saved, backup::now_secs())
        );
        let mut text = String::new();
        if startup {
            text += t("MIDI Studio wurde beim letzten Mal nicht richtig beendet.");
            text += " ";
        }
        text += &what;
        text += "\n\n";
        text += t("Soll sie wiederhergestellt werden? Mit „Später“ bleibt sie erhalten.");
        let dlg = MessageDialog::builder(&parent, &text, t("Sicherung wiederherstellen"))
            .with_style(MessageDialogStyle::YesNo | MessageDialogStyle::Cancel | MessageDialogStyle::IconQuestion)
            .build();
        dlg.set_yes_no_labels(t("&Wiederherstellen"), t("&Löschen"));
        dlg.set_ok_cancel_labels("OK", t("S&päter"));
        match dlg.show_modal() {
            ID_YES => {
                let name = o.meta.name.clone();
                if with(rc, |a| a.restore_backup(o)) != Some(true) {
                    return;
                }
                // Gleich dorthin, wo die Arbeit weitergeht
                if let Ok(main) = rc.try_borrow().map(|a| a.w.frame) {
                    editor::open(rc, main);
                }
                // Ohne Rückgängig-Schritt ließ sich die ursprüngliche Datei nicht lesen
                let original = rc.try_borrow().map(|a| !a.undo.is_empty()).unwrap_or(true);
                let mut text = if original {
                    tf!("„{}“ wiederhergestellt. Strg+S speichert die Änderungen, Strg+Z führt zurück zur gespeicherten Datei.", name)
                } else {
                    tf!("„{}“ wiederhergestellt. Die ursprüngliche Datei fehlt; Strg+S legt sie neu an, Strg+Umschalt+S speichert unter einem anderen Namen.", name)
                };
                if rest > 0 {
                    text += &tf!(" Weitere Sicherungen: {}, im Track-Editor im Menü Datei unter „Sicherung wiederherstellen“.", rest);
                }
                with(rc, |a| a.message(&text, true));
                return;
            }
            ID_NO => {
                let ask = tf!("Die Sicherung von „{}“ endgültig löschen?", o.meta.name);
                if ask_yes_no(parent, &ask, t("Sicherung löschen")) {
                    o.remove();
                }
            }
            _ => {}
        }
    }
}

impl App {
    /// Mit dem Zeitgeber: ungespeicherte Änderungen und eine laufende Aufnahme sichern
    pub(super) fn backup_tick(&mut self) {
        if let Some(e) = self.backup.take_error() {
            self.message(&tf!("Automatische Sicherung nicht möglich: {}", e), true);
        }
        let notes = lock(&self.shared).rec_info().map(|(_, n, _)| n).unwrap_or(0);
        self.backup.recorded(notes);
        if self.song.is_none() || !self.dirty && notes == 0 {
            self.backup.clear();
        } else if self.s.autosave && self.backup.due() {
            self.write_backup();
        }
    }

    fn write_backup(&mut self) {
        let start = Instant::now();
        let Some((meta, mut song)) = self.song.as_ref().zip(self.current.and_then(|c| self.entries.get(c))).map(|(s, e)| {
            let meta = Meta { source: e.path.clone(), name: e.name.clone(), kind: s.kind.clone(), converted: s.converted, saved: backup::now_secs() };
            (meta, s.clone())
        }) else {
            return;
        };
        // Eine laufende Aufnahme kommt als eigene Spur in die Sicherung
        let rec = lock(&self.shared).rec_snapshot();
        if let (Some((rec, stop)), Some(tl)) = (rec, self.timeline.as_ref()) {
            let track = crate::recorder::to_track(&rec, stop, tl, t("Aufnahme aus der Sicherung"), |ch| self.channel_setup(ch));
            if crate::recorder::note_count(&track) > 0 {
                song.tracks.push(track);
            }
        }
        self.backup.write(meta, song, start.elapsed());
    }

    /// Lädt eine Sicherung als ungespeicherte Änderung ihrer Datei. Gibt es die Datei noch, führt
    /// Rückgängig zu ihrem gespeicherten Stand zurück.
    fn restore_backup(&mut self, o: Orphan) -> bool {
        self.finish_recording();
        let song = match o.load() {
            Ok(s) => s,
            Err(e) => {
                self.message(&tf!("Die Sicherung von „{}“ lässt sich nicht lesen: {}", o.meta.name, e), true);
                return false;
            }
        };
        if !self.confirm_discard() {
            return false;
        }
        let path = o.meta.source.clone();
        let saved = Song::load(&path).ok();
        let missing: HashSet<PathBuf> = if saved.is_none() { [path.clone()].into() } else { HashSet::new() };
        self.add_entries(vec![path.clone()], &missing);
        let Some(i) = self.entries.iter().position(|e| e.path == path) else { return false };
        if std::mem::take(&mut self.entries[i].missing) {
            self.refresh_view();
        }
        self.load_song(i, song, false);
        self.dirty = true;
        match saved {
            Some(s) => self.undo.push((s, t("Wiederherstellung").to_string())),
            None => self.clean_depth = None,
        }
        self.update_transport();
        // Erst die eigene Sicherung schreiben, dann die alte löschen
        self.write_backup();
        if self.backup.flush() {
            o.remove();
        }
        true
    }
}
