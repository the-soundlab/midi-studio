//! Übungsmodus (Strg+U): eine Spur selbst spielen, das Lied wartet auf die richtigen Töne.
//! Nach jedem guten Durchgang wird es ein Stück schneller.

use super::dialogs::Form;
use super::notes::pitch_name;
use super::*;
use crate::gm;
use crate::practice::Pass;
use crate::settings::PracticeOptions;

/// Wartet das Lied so lange auf denselben Ton, werden die fehlenden Töne angesagt
const HINT_AFTER: Duration = Duration::from_millis(2500);

/// Laufende Übung
pub struct Run {
    label: String,
    percent: i32,
    /// Klang des Instruments davor: gewählter Kanal, benutzter Kanal, dessen Bank und Programm
    sound: Option<(u8, u8, (u16, u8))>,
    count: usize,
    /// Schritt, vor dem das Lied steht, seit wann, und ob er schon angesagt ist
    wait: Option<(usize, Instant, bool)>,
}

/// Eine Spur mit Noten: Nummer, Beschriftung, Kanal und Tick der ersten Note
type TrackRow = (usize, String, u8, u64);

/// Töne für die Ansage, zum Beispiel „C4, E4“
fn names(keys: &[(u8, bool)]) -> String {
    keys.iter().map(|&(k, drum)| pitch_name(k, drum)).collect::<Vec<_>>().join(", ")
}

impl App {
    fn practice_tracks(&self) -> Vec<TrackRow> {
        let (Some(song), Some(tl)) = (&self.song, &self.timeline) else { return Vec::new() };
        (0..song.tracks.len())
            .filter_map(|i| {
                let s = song.track_stats(i);
                let (tick, ch) = (0..16u8).filter_map(|c| Some((s.first_note(c)?, c))).min()?;
                let p = tl.parts.at(ch, tick);
                Some((i, tf!("{}: {}, {}, {} Noten", i + 1, self.track_label(i), gm::label(p.program, p.drum), s.notes), ch, tick))
            })
            .collect()
    }

    fn practice_speed(&self, pct: i32) {
        if let Some(seq) = lock(&self.shared).seq.as_mut() {
            seq.speed = pct as f64 / 100.0;
        }
        self.pw.tempo.set_value(pct);
    }

    fn start_practice(&mut self, row: &TrackRow) {
        self.finish_recording();
        self.end_practice(false);
        let o = self.s.practice.clone();
        let ports = self.ports.clone();
        if !lock(&self.shared).start_practice(row.0, o.any_octave, &ports) {
            return;
        }
        let mut sound = None;
        if o.take_sound {
            if let Some(p) = self.timeline.as_ref().map(|tl| tl.parts.at(row.2, row.3)) {
                let old = self.s.channel;
                // Schlagzeug auf Kanal 10, alles andere auf dem gewählten Kanal (nur nicht dort)
                let ch = match (p.drum, old) {
                    (true, _) => 9,
                    (false, 9) => 0,
                    _ => old,
                };
                sound = Some((old, ch, self.s.programs[ch as usize]));
                self.set_channel(ch, false);
                self.set_bank(if p.drum { 128 } else { 0 }, false);
                self.set_program(p.program, false);
            }
        }
        let percent = o.start as i32;
        self.practice = Some(Run { label: self.track_label(row.0), percent, sound, count: 0, wait: None });
        self.practice_speed(percent);
        self.sync_practice_shift();
        lock(&self.shared).play(&ports);
        self.m.practice.check(true);
        // Gespielt wird im Spielbereich (oder auf dem MIDI-Keyboard, dem der Fokus egal ist)
        self.w.notebook.set_selection(1);
        self.iw.play.set_focus();
        let first = names(&self.practice_missing().1);
        self.message(&tf!("Übung mit „{}“, Tempo {} Prozent. Zuerst: {}", self.track_label(row.0), percent, first), true);
        self.update_transport();
    }

    /// Übung beenden: Tempo und Klang des Instruments wie davor
    pub(super) fn end_practice(&mut self, speak: bool) {
        let Some(run) = self.practice.take() else { return };
        let ports = self.ports.clone();
        {
            let mut e = lock(&self.shared);
            // Beim Wechsel zu einem anderen Lied ist sie schon weg: dieses läuft weiter
            if e.end_practice() {
                e.pause(&ports);
            }
        }
        self.practice_speed(self.s.speed_percent as i32);
        if let Some((old, ch, (bank, prog))) = run.sound {
            self.set_channel(ch, false);
            self.set_bank(bank, false);
            self.set_program(prog, false);
            self.set_channel(old, false);
        }
        self.m.practice.check(false);
        self.update_transport();
        if speak {
            self.message(&tf!("Übung beendet. Tempo wieder {} Prozent.", self.s.speed_percent), true);
        }
    }

    /// Transponierung des Spielbereichs mitrechnen: Es zählt, was klingt
    fn sync_practice_shift(&self) {
        let drum = self.s.programs[self.s.channel as usize].0 >= 128;
        let shift = if drum { 0 } else { self.keys.borrow().transpose };
        if let Some(p) = lock(&self.shared).seq.as_mut().and_then(|s| s.practice.as_mut()) {
            p.shift = shift;
        }
    }

    fn practice_missing(&self) -> (usize, Vec<(u8, bool)>) {
        let e = lock(&self.shared);
        e.seq.as_ref().and_then(|s| Some(s.practice.as_ref()?.missing(s.transpose))).unwrap_or_default()
    }

    /// Strg+Umschalt+U
    pub(super) fn say_missing(&mut self) {
        let text = match (self.practice.is_some(), self.practice_missing().1) {
            (false, _) => t("Der Übungsmodus ist aus.").to_string(),
            (true, k) if k.is_empty() => t("In diesem Durchgang fehlt kein Ton mehr.").to_string(),
            (true, k) => names(&k),
        };
        self.message(&text, true);
    }

    /// Aus dem Zeitgeber: Durchgänge auswerten, fehlende Töne ansagen
    pub(super) fn practice_tick(&mut self) {
        if self.practice.is_none() {
            return;
        }
        self.sync_practice_shift();
        let state = {
            let mut e = lock(&self.shared);
            let recording = e.recording();
            let seq = e.seq.as_mut().filter(|_| !recording);
            seq.and_then(|s| {
                let playing = s.playing;
                s.practice.as_mut().map(|p| (std::mem::take(&mut p.passes), p.waiting && playing))
            })
        };
        // Anderes Lied, Spur weg oder Aufnahme begonnen
        let Some((passes, waiting)) = state else {
            self.end_practice(true);
            return;
        };
        for p in passes {
            self.practice_pass(p);
        }
        let (step, missing) = self.practice_missing();
        let hint = self.s.practice.hint;
        let Some(run) = &mut self.practice else { return };
        if !waiting {
            run.wait = None;
            return;
        }
        match &mut run.wait {
            Some((s, since, said)) if *s == step => {
                if hint && !*said && since.elapsed() >= HINT_AFTER {
                    *said = true;
                    self.message(&names(&missing), true);
                }
            }
            w => *w = Some((step, Instant::now(), false)),
        }
    }

    fn practice_pass(&mut self, p: Pass) {
        let (raise, target) = (self.s.practice.raise as i32, self.s.practice.target as i32);
        let Some(run) = &mut self.practice else { return };
        run.count += 1;
        let result = match p.wrong {
            0 => tf!("Durchgang {} ohne Fehler.", run.count),
            1 => tf!("Durchgang {}: ein falscher Ton.", run.count),
            n => tf!("Durchgang {}: {} falsche Töne.", run.count, n),
        };
        let next = (run.percent + raise).min(target).max(run.percent);
        let speed = if p.good() && next > run.percent {
            run.percent = next;
            tf!("Jetzt {} Prozent.", next)
        } else {
            tf!("Tempo bleibt bei {} Prozent.", run.percent)
        };
        let pct = run.percent;
        self.practice_speed(pct);
        self.message(&format!("{result} {speed}"), true);
    }

    /// Zusatz für „Was läuft gerade?“
    pub(super) fn practice_info(&self) -> String {
        let Some(run) = &self.practice else { return String::new() };
        let text = tf!("Übung mit „{}“, Tempo {} Prozent.", run.label, run.percent);
        match names(&self.practice_missing().1) {
            k if k.is_empty() => format!(" {text}"),
            k => format!(" {text} {}", tf!("Als Nächstes: {}.", k)),
        }
    }

    /// Tempo während der Übung von Hand geändert: von dort aus geht es weiter
    pub(super) fn practice_tempo(&mut self, pct: i32) -> bool {
        let Some(run) = &mut self.practice else { return false };
        run.percent = pct;
        true
    }
}

pub(super) fn practice_dialog(rc: &AppRc, frame: Frame) {
    let info = rc.try_borrow().ok().map(|a| (a.practice.is_some(), a.practice_tracks(), a.s.practice.clone(), a.song.is_some()));
    let Some((active, rows, o, loaded)) = info else { return };
    if active {
        with(rc, |a| a.end_practice(true));
        return;
    }
    if rows.is_empty() {
        with(rc, |a| {
            a.m.practice.check(false);
            a.message(if loaded { t("Diese Datei hat keine Noten.") } else { t("Zuerst eine Datei laden.") }, true)
        });
        return;
    }
    let f = Form::new(&frame, t("Übungsmodus"));
    f.label(t("&Spur, die du spielst:"));
    let track = Choice::builder(&f.dlg).with_choices(rows.iter().map(|r| r.1.clone()).collect()).build();
    // Zuletzt geübte Spur, sonst die erste ohne Schlagzeug
    let pick = rows.iter().position(|r| r.0 == o.track as usize).or_else(|| rows.iter().position(|r| r.2 != 9)).unwrap_or(0);
    track.set_selection(pick as u32);
    f.field(&track);
    let start = f.spin(t("&Tempo am Anfang in Prozent:"), 25, 200, o.start as i32);
    let raise = f.spin(t("&Nach jedem guten Durchgang schneller um Prozent:"), 0, 50, o.raise as i32);
    let target = f.spin(t("&Höchstes Tempo in Prozent:"), 25, 200, o.target as i32);
    let check = |label: &str, v: bool| CheckBox::builder(&f.dlg).with_label(label).with_value(v).build();
    let octave = check(t("&Oktave ist egal"), o.any_octave);
    let hint = check(t("&Fehlende Töne ansagen, wenn das Lied wartet"), o.hint);
    let sound = check(t("&Instrument der Spur zum Spielen übernehmen"), o.take_sound);
    let intro = t("Die gewählte Spur schweigt, du spielst sie selbst: im Spielbereich oder auf einem MIDI-Keyboard. Vor jedem Ton wartet das Lied, bis er richtig gespielt ist. Mit einer A-B-Schleife übst du nur diesen Abschnitt, sonst das ganze Lied, immer wieder von vorn. Strg+Umschalt+U nennt die fehlenden Töne, Strg+U beendet die Übung.");
    let ok = f.run(Some(intro), &[octave, hint, sound], t("&Üben starten"), &track);
    let new = PracticeOptions {
        track: rows[track.get_selection().unwrap_or(0) as usize].0 as u32,
        start: start.value() as u32,
        raise: raise.value() as u32,
        target: target.value() as u32,
        any_octave: octave.is_checked(),
        hint: hint.is_checked(),
        take_sound: sound.is_checked(),
    };
    f.dlg.destroy();
    with(rc, |a| {
        a.m.practice.check(false);
        if ok {
            a.s.practice = new;
            a.mark_settings();
            if let Some(r) = rows.iter().find(|r| r.0 == a.s.practice.track as usize) {
                a.start_practice(r);
            }
        }
    });
}
