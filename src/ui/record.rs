//! Aufnahme im Track-Editor: Strg+R startet und beendet, das Gespielte (PC-Tastatur in der
//! Spielfläche oder im Instrument-Reiter, MIDI-Eingang) wird eine neue Spur mit dem Klang, den
//! das Instrument dabei hatte. Metronom und Vorzähler lassen sich abschalten.

use super::*;
use crate::midifile::{encode_text, EvData, TEvent, Track};
use crate::recorder::{self, ChannelSetup};

impl App {
    pub(super) fn rec_command(&mut self, id: i32) -> bool {
        match id {
            ID_REC_TOGGLE => {
                if lock(&self.shared).recording() {
                    self.finish_recording();
                } else {
                    self.start_recording();
                }
            }
            ID_REC_METRONOME => {
                self.s.rec_metronome = !self.s.rec_metronome;
                self.mark_settings();
                self.announce(if self.s.rec_metronome { t("Metronom bei der Aufnahme an") } else { t("Metronom bei der Aufnahme aus") });
            }
            ID_REC_COUNT_IN => {
                self.s.rec_count_in = !self.s.rec_count_in;
                self.mark_settings();
                self.announce(if self.s.rec_count_in { t("Vorzähler an") } else { t("Vorzähler aus") });
            }
            ID_REC_INTO_SELECTED => {
                self.s.rec_into_selected = !self.s.rec_into_selected;
                self.mark_settings();
                self.announce(if self.s.rec_into_selected {
                    t("Aufnahme in die gewählte Spur")
                } else {
                    t("Jede Aufnahme wird eine neue Spur")
                });
            }
            ID_REC_PUNCH => {
                self.s.rec_punch = !self.s.rec_punch;
                self.mark_settings();
                self.announce(if self.s.rec_punch { t("Punch-in an: mit A-B-Schleife wird nur zwischen A und B aufgenommen") } else { t("Punch-in aus") });
            }
            ID_REC_TAKES => {
                self.s.rec_takes = !self.s.rec_takes;
                self.mark_settings();
                self.announce(if self.s.rec_takes {
                    t("Jeder Schleifendurchgang wird eine eigene Spur")
                } else {
                    t("Schleifendurchgänge werden übereinandergelegt")
                });
            }
            ID_TRACK_ADD => self.add_empty_track(),
            ID_PLAY_METRONOME => {
                self.s.play_metronome = !self.s.play_metronome;
                self.mark_settings();
                lock(&self.shared).set_metronome_play(self.s.play_metronome);
                self.announce(if self.s.play_metronome { t("Metronom bei der Wiedergabe an") } else { t("Metronom bei der Wiedergabe aus") });
            }
            _ => return false,
        }
        true
    }

    fn start_recording(&mut self) {
        if self.song.is_none() {
            self.message(t("Zuerst eine MIDI-Datei laden oder im Track-Editor mit Strg+N eine neue anlegen."), true);
            return;
        }
        self.end_practice(false);
        let ports = self.ports.clone();
        let started = lock(&self.shared).start_recording(self.s.rec_count_in, self.s.rec_metronome, self.s.rec_punch, &ports);
        let Some(plan) = started else { return };
        let counting = lock(&self.shared).rec_info().is_some_and(|(c, _, _)| c);
        self.update_transport();
        self.update_editor();
        let (ch, sound) = (self.s.channel + 1, self.program_name());
        let mut text = match (plan.punch, plan.looped) {
            (Some((a, b)), _) => tf!("Punch-in von {} bis {} auf Kanal {}, {}. Das Lied läuft ab {}.", speak_time(a), speak_time(b), ch, sound, speak_time(plan.start)),
            (None, Some((a, b))) => tf!("Aufnahme in der Schleife von {} bis {} auf Kanal {}, {}.", speak_time(a), speak_time(b), ch, sound),
            _ => tf!("Aufnahme ab {} auf Kanal {}, {}.", speak_time(plan.start), ch, sound),
        };
        if self.s.rec_punch && plan.punch.is_none() {
            text += t(" Für den Punch-in fehlt die A-B-Schleife, es wird normal aufgenommen.");
        }
        if counting {
            text += t(" Ein Takt Vorzähler.");
        }
        // Kam der Befehl aus dem Track-Editor: gleich in seine Spielfläche, damit die
        // PC-Tastatur sofort spielt (im Instrument-Reiter bleibt der Fokus, wo er ist)
        if let Some(ed) = self.editor() {
            use windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
            if ed.frame.get_handle() == unsafe { GetForegroundWindow() } {
                ed.area.set_focus();
            }
        }
        self.announce(&text);
    }

    /// Beendet eine laufende Aufnahme und legt das Gespielte als neue Spur an (oder fügt es in
    /// die gewählte Spur ein, wenn so eingestellt und die Spur Kanalereignisse hat). Schleifen-
    /// durchgänge liegen übereinander oder werden je eine eigene Spur; beim Punch-in ersetzt das
    /// Gespielte in der gewählten Spur den Bereich zwischen A und B.
    pub(super) fn finish_recording(&mut self) {
        let ports = self.ports.clone();
        let stopped = lock(&self.shared).stop_recording(&ports);
        let Some((rec, stop)) = stopped else { return };
        self.update_transport();
        self.update_editor();
        if rec.notes() == 0 {
            self.message(t("Aufnahme beendet. Es wurde nichts gespielt."), true);
            return;
        }
        let Some(tl) = self.timeline.clone() else { return };
        let passes = rec.pass() + 1;
        if self.s.rec_takes && rec.ab.is_some() && passes > 1 {
            self.finish_takes(&rec, stop, &tl);
            return;
        }
        let nothing = t("Zwischen A und B wurde nichts gespielt. Die Spur bleibt, wie sie war.");
        let laps = if rec.ab.is_some() && passes > 1 { tf!(" {} Durchgänge übereinander.", passes) } else { String::new() };
        let Some(song) = self.song.as_ref() else { return };
        // Nicht in die Taktspur einer Typ-1-Datei (dann wie sonst eine neue Spur)
        let conductor = |i: usize| i == 0 && song.format == 1 && !song.tracks[i].events.iter().any(|e| matches!(e.data, EvData::Midi(..)));
        let into = self.selected_track().filter(|&i| self.s.rec_into_selected && !conductor(i));
        if let Some(target) = into {
            // Beim Punch-in zählt der Klang kurz vor A: was bei A in der Spur steht, wird mit
            // dem Bereich ersetzt
            let start_tick = match rec.punch {
                Some((a, _)) => tl.secs_to_tick(a).saturating_sub(1),
                None => tl.secs_to_tick(rec.start),
            };
            let defaults = instrument::default_ccs();
            let track = recorder::to_track(&rec, stop, &tl, "", |ch| {
                let mut setup = self.channel_setup(ch);
                recorder::keep_changes(&mut setup, &recorder::channel_state(song, ch, start_tick, &defaults));
                setup
            });
            let notes = recorder::note_count(&track);
            if notes == 0 {
                self.message(nothing, true);
                return;
            }
            let label = self.track_label(target);
            let cut = rec.punch.map(|(a, b)| (tl.secs_to_tick(a), tl.secs_to_tick(b)));
            self.apply_edit(&tf!("Aufnahme in {}", label), |s| {
                if let Some(tr) = s.tracks.get_mut(target) {
                    if let Some((a, b)) = cut {
                        crate::arrange::clear(tr, a, b);
                    }
                    recorder::merge_into(tr, track);
                }
            });
            self.select_track(target);
            self.update_editor();
            let text = match rec.punch {
                Some((a, b)) => tf!(
                    "Punch-in beendet: {} zwischen {} und {} in Spur {}, „{}“ ersetzt. Strg+Z nimmt es zurück.",
                    super::bars::notes_text(notes),
                    speak_time(a),
                    speak_time(b),
                    target + 1,
                    label
                ),
                None if notes == 1 => tf!("Aufnahme beendet: 1 Note in Spur {}, „{}“ eingefügt. Strg+Z nimmt sie zurück.", target + 1, label),
                None => tf!("Aufnahme beendet: {} Noten in Spur {}, „{}“ eingefügt. Strg+Z nimmt sie zurück.", notes, target + 1, label),
            };
            self.message(&(text + &laps), true);
            return;
        }
        let name = tf!("Aufnahme {}", self.next_take_number());
        let index = song.tracks.len();
        let track = recorder::to_track(&rec, stop, &tl, &name, |ch| self.channel_setup(ch));
        let notes = recorder::note_count(&track);
        if notes == 0 {
            self.message(nothing, true);
            return;
        }
        self.apply_edit(&name, |s| s.tracks.push(track));
        self.select_track(index);
        self.update_editor();
        let text = match rec.punch {
            Some((a, b)) => tf!(
                "Punch-in beendet: {} zwischen {} und {} als neue Spur {}, „{}“. Strg+Z nimmt sie zurück.",
                super::bars::notes_text(notes),
                speak_time(a),
                speak_time(b),
                index + 1,
                name
            ),
            None if notes == 1 => tf!("Aufnahme beendet: 1 Note in Spur {}, „{}“. Strg+Z nimmt sie zurück.", index + 1, name),
            None => tf!("Aufnahme beendet: {} Noten in Spur {}, „{}“. Strg+Z nimmt sie zurück.", notes, index + 1, name),
        };
        self.message(&(text + &laps), true);
    }

    /// Schleifenaufnahme mit eigenen Spuren: jeder Durchgang, in dem gespielt wurde, wird eine
    /// Spur „Aufnahme N, Durchgang K“
    fn finish_takes(&mut self, rec: &recorder::Recorder, stop: f64, tl: &crate::midifile::Timeline) {
        let Some(index) = self.song.as_ref().map(|s| s.tracks.len()) else { return };
        let n = self.next_take_number();
        let mut tracks = Vec::new();
        for p in 0..=rec.pass() {
            let name = tf!("Aufnahme {}, Durchgang {}", n, p + 1);
            let tr = recorder::to_track_pass(rec, stop, tl, &name, |ch| self.channel_setup(ch), Some(p));
            if recorder::note_count(&tr) > 0 {
                tracks.push(tr);
            }
        }
        let notes: usize = tracks.iter().map(recorder::note_count).sum();
        let count = tracks.len();
        if count == 0 {
            self.message(t("Aufnahme beendet. Es wurde nichts gespielt."), true);
            return;
        }
        self.apply_edit(&tf!("Aufnahme {}", n), |s| s.tracks.extend(tracks));
        self.select_track(index);
        self.update_editor();
        let text = if count == 1 {
            tf!("Aufnahme beendet: {} in Spur {}. Nur in einem Durchgang wurde gespielt. Strg+Z nimmt sie zurück.", super::bars::notes_text(notes), index + 1)
        } else {
            tf!("Aufnahme beendet: {} Durchgänge mit {} als Spuren {} bis {}. Strg+Z nimmt sie zurück.", count, super::bars::notes_text(notes), index + 1, index + count)
        };
        self.message(&text, true);
    }

    /// Nächste freie Nummer für „Aufnahme N“ („Aufnahme N, Durchgang K“ belegt sie auch)
    fn next_take_number(&self) -> usize {
        let names: Vec<String> = self.song.as_ref().map(|s| (0..s.tracks.len()).map(|i| s.track_name(i)).collect()).unwrap_or_default();
        (1..)
            .find(|&n| {
                let base = tf!("Aufnahme {}", n);
                !names.iter().any(|s| *s == base || s.starts_with(&format!("{base},")))
            })
            .unwrap_or(1)
    }

    /// Mit dem Zeitgeber: wurde das Lied während der Aufnahme angehalten, ist sie zu Ende
    pub(super) fn rec_tick(&mut self) {
        if lock(&self.shared).rec_stalled() {
            self.finish_recording();
        }
    }

    /// Klang eines Kanals im Instrument, als Nachrichten für den Anfang der aufgenommenen Spur.
    /// Bank wie in Standard-MIDI-Dateien üblich (Schlagzeug außerhalb von Kanal 10 nach GM2).
    pub(super) fn channel_setup(&self, ch: u8) -> ChannelSetup {
        let c = ch as usize;
        let (bank, prog) = self.s.programs.get(c).copied().unwrap_or((0, 0));
        let drum = bank >= 128;
        let (msb, lsb) = match (drum, ch == 9) {
            (true, true) => (0, 0),
            (true, false) => (120, 0),
            (false, true) => (121, bank as u8),
            (false, false) => (bank as u8, 0),
        };
        let cc = |n: u8, v: u8| ([0xB0 | ch, n, v], 2u8);
        let mut msgs = vec![cc(0, msb), cc(32, lsb), ([0xC0 | ch, prog & 0x7F, 0], 1)];
        let rpn = |msgs: &mut Vec<([u8; 3], u8)>, p: u8, msb: u8, lsb: u8| {
            msgs.extend([cc(101, 0), cc(100, p), cc(6, msb), cc(38, lsb), cc(101, 127), cc(100, 127)]);
        };
        if self.s.pb_range != 2 {
            rpn(&mut msgs, 0, self.s.pb_range, 0);
        }
        let (fine, coarse) = self.inst_tune.get(c).copied().unwrap_or((0, 0));
        if fine != 0 {
            let v = (8192 + fine * 8192 / 100).clamp(0, 16383) as u16;
            rpn(&mut msgs, 1, (v >> 7) as u8, (v & 0x7F) as u8);
        }
        if drum && coarse != 0 {
            rpn(&mut msgs, 2, (64 + coarse).clamp(0, 127) as u8, 0);
        }
        let defaults = instrument::default_ccs();
        if let Some(cur) = self.inst_cc.get(c) {
            for f in instrument::FX.iter().filter(|f| f.cc < 128) {
                let (k, v) = (f.cc as usize, cur[f.cc as usize]);
                if v != defaults[k] || matches!(f.cc, 7 | 10 | 91 | 93) {
                    msgs.push(cc(f.cc, v));
                }
            }
            if cur[65] >= 64 {
                msgs.push(cc(65, 127));
            }
        }
        // Grobstimmung und Umschalttasten wirken im Instrument als Stimmung; in der Spur stehen
        // gleich die gehörten Tonhöhen
        let shift = if drum { 0 } else { coarse + self.keys.borrow().transpose };
        ChannelSetup { msgs, shift, drum }
    }

    /// Halbtöne, um die das Instrument auf Kanal `ch` gerade höher klingt als die gespielte Taste
    pub(super) fn played_shift(&self, ch: u8) -> i32 {
        self.channel_setup(ch).shift
    }

    /// Leere Spur anhängen und auswählen (zum Komponieren weiterer Stimmen)
    fn add_empty_track(&mut self) {
        let Some(n) = self.song.as_ref().map(|s| s.tracks.len()) else {
            self.message(t("Zuerst eine MIDI-Datei laden oder im Track-Editor mit Strg+N eine neue anlegen."), true);
            return;
        };
        let name = tf!("Spur {}", n + 1);
        self.apply_edit(&tf!("{} angelegt", name), |s| {
            s.tracks.push(Track {
                events: vec![TEvent { tick: 0, data: EvData::Meta(3, encode_text(&name).into()) }, TEvent { tick: 0, data: EvData::Meta(0x2F, Vec::new().into()) }],
            });
        });
        self.select_track(n);
        self.message(&tf!("Leere Spur {} angelegt. Strg+I gibt Noten ein, F2 benennt sie.", n + 1), true);
    }

    /// Zusatz für die Statusleiste des Track-Editors während einer Aufnahme
    pub(super) fn rec_status(&self) -> Option<String> {
        let (counting, notes, pass) = lock(&self.shared).rec_info()?;
        if counting {
            return Some(t("Vorzähler …").to_string());
        }
        let text = if notes == 1 { t("Aufnahme läuft, 1 Note").to_string() } else { tf!("Aufnahme läuft, {} Noten", notes) };
        Some(match pass {
            Some(p) => tf!("{}, Durchgang {}", text, p + 1),
            None => text,
        })
    }
}
