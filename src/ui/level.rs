//! Lautstärkeausgleich zwischen den Titeln der Wiedergabeliste (nur eingebauter Synthesizer)

use super::*;
use crate::export::RenderOptions;
use crate::i18n::dec;
use crate::loudness::{self, Source};

/// Größere Dateien (Black MIDI) nicht vorab ein zweites Mal einlesen
const PREFETCH_BYTES: u64 = 4 << 20;

impl App {
    /// Schlüssel des geladenen Lieds: (Datei, Lied)
    fn level_key(&self) -> Option<(String, String)> {
        let path = &self.entries.get(self.current?)?.path;
        let file = loudness::file_key(path, loudness::signature(&self.s))?;
        let song = loudness::song_key(&file, self.timeline.as_ref()?);
        Some((file, song))
    }

    /// Ausgleich für ein Lied, das gleich beginnt: schon bekannt gilt er ab dem ersten Ton
    pub(super) fn level_before(&mut self, path: &std::path::Path, tl: &Timeline) {
        let lufs = self
            .s
            .level
            .then(|| loudness::file_key(path, loudness::signature(&self.s)))
            .flatten()
            .and_then(|f| self.loud.get(&loudness::song_key(&f, tl)));
        lock(&self.shared).set_level(lufs.map_or(0.0, loudness::gain_db), true);
    }

    /// Ausgleich des geladenen Lieds anwenden (weich) oder messen lassen
    pub(super) fn level_update(&mut self) {
        let key = self.level_key().filter(|_| self.s.level);
        let lufs = key.as_ref().and_then(|(_, song)| self.loud.get(song));
        lock(&self.shared).set_level(lufs.map_or(0.0, loudness::gain_db), false);
        let (Some((file, _)), None) = (key, lufs) else { return };
        if self.fonts.fonts.is_empty() || self.s.player_output != Output::Internal {
            return;
        }
        if let Some(tl) = self.timeline.clone() {
            self.loud.request(file, Source::Timeline(tl), self.fonts.clone(), RenderOptions::from_settings(&self.s.synth));
        }
    }

    /// Aus dem Zeitgeber: Messungen übernehmen, danach den nächsten Titel vorab messen
    pub(super) fn level_tick(&mut self) {
        if !self.loud.poll() || !self.s.level {
            return;
        }
        self.level_update();
        if self.loud.busy() || self.s.shuffle || self.fonts.fonts.is_empty() || self.s.player_output != Output::Internal {
            return;
        }
        let from = self.current.map_or(0, |c| c + 1);
        let Some(path) = self.entries.iter().skip(from).find(|e| !e.missing && e.error.is_none()).map(|e| e.path.clone()) else { return };
        let small = std::fs::metadata(crate::archive::on_disk(&path)).is_ok_and(|m| m.len() <= PREFETCH_BYTES);
        if let Some(file) = loudness::file_key(&path, loudness::signature(&self.s)).filter(|f| small && !self.loud.known(f)) {
            self.loud.request(file, Source::Path(path), self.fonts.clone(), RenderOptions::from_settings(&self.s.synth));
        }
    }

    pub(super) fn toggle_level(&mut self) {
        self.s.level = !self.s.level;
        self.m.level.check(self.s.level);
        self.mark_settings();
        self.level_update();
        self.announce(if self.s.level { t("Titel werden gleich laut gespielt") } else { t("Titel in ihrer eigenen Lautstärke") });
    }

    /// Zusatz für „Was läuft gerade?“
    pub(super) fn level_info(&self) -> String {
        let Some((file, song)) = self.level_key().filter(|_| self.s.level && self.s.player_output == Output::Internal) else {
            return String::new();
        };
        let text = match self.loud.get(&song) {
            Some(l) => tf!("Lautstärkeausgleich {} dB.", dec(format!("{:+.1}", loudness::gain_db(l)))),
            None if self.loud.failed(&file) || self.fonts.fonts.is_empty() => return String::new(),
            None => t("Lautstärke wird gemessen.").to_string(),
        };
        format!(" {text}")
    }
}
