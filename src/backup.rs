//! Automatische Sicherung: hält ungespeicherte Änderungen (und eine laufende Aufnahme) auf der
//! Platte fest, damit nach einem Absturz oder Stromausfall nichts verloren ist.
//!
//! Im Ordner „Sicherung“ neben den Einstellungen liegen je Programmfenster drei Dateien:
//! `<id>.mid` (das Lied), `<id>.json` (`Meta`: woher es kommt) und `<id>.lock`. Die Sperrdatei hält
//! das Programm gesperrt, solange es läuft; das Betriebssystem gibt sie auch nach einem Absturz
//! frei. Eine Sicherung ohne gesperrte Sperrdatei stammt also von einem Programm, das nicht
//! ordentlich beendet wurde (`orphans`).
//!
//! Geschrieben wird in einem eigenen Thread, erst in eine Nebendatei und dann umbenannt: Reißt es
//! mitten im Schreiben ab, bleibt die vorige Sicherung heil. Nur Standardbibliothek, also nicht an
//! Windows gebunden.

use crate::midifile::Song;
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// So lange nach einer Änderung wird gesichert (mehrere schnelle Änderungen zusammen) …
const DELAY: Duration = Duration::from_secs(5);
/// … und höchstens so oft
const INTERVAL: Duration = Duration::from_secs(15);

/// Was zum Lied dazugehört, aber nicht in der MIDI-Datei steht
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Meta {
    /// Datei, die bearbeitet wurde
    pub source: PathBuf,
    /// Ihr Name in der Wiedergabeliste
    pub name: String,
    pub kind: String,
    pub converted: bool,
    /// Zeitpunkt der Sicherung (Sekunden seit 1970)
    pub saved: u64,
}

pub fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

enum Job {
    Write(Box<(Meta, Song)>),
    Clear,
}

/// Sicherung des eigenen Programmfensters
pub struct Keeper {
    dir: PathBuf,
    id: String,
    worker: Option<(Sender<Job>, JoinHandle<()>)>,
    /// Erste noch nicht gesicherte Änderung
    changed: Option<Instant>,
    last: Option<Instant>,
    /// Abstand zwischen zwei Sicherungen; wächst, wenn schon das Kopieren des Lieds dauert
    interval: Duration,
    /// Es gibt eine Sicherung oder eine ist unterwegs
    exists: bool,
    busy: Arc<AtomicBool>,
    error: Arc<Mutex<Option<String>>>,
    /// Ein Fehler wurde schon gemeldet
    warned: bool,
    /// Noten der laufenden Aufnahme bei der letzten Prüfung
    rec_notes: usize,
}

impl Keeper {
    pub fn new(dir: PathBuf) -> Keeper {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        Keeper {
            dir,
            id: format!("{nanos:x}-{}", std::process::id()),
            worker: None,
            changed: None,
            last: None,
            interval: INTERVAL,
            exists: false,
            busy: Arc::default(),
            error: Arc::default(),
            warned: false,
            rec_notes: 0,
        }
    }

    /// Das Lied hat sich geändert
    pub fn touch(&mut self) {
        self.changed.get_or_insert_with(Instant::now);
    }

    /// Stand einer laufenden Aufnahme (Zahl der Noten; 0: keine)
    pub fn recorded(&mut self, notes: usize) {
        if std::mem::replace(&mut self.rec_notes, notes) != notes && notes > 0 {
            self.touch();
        }
    }

    /// Ist es Zeit für die nächste Sicherung?
    pub fn due(&self) -> bool {
        self.changed.is_some_and(|c| c.elapsed() >= DELAY)
            && self.last.is_none_or(|l| l.elapsed() >= self.interval)
            && !self.busy.load(Ordering::Acquire)
    }

    /// Sichert im Hintergrund. `prepared` ist die Zeit, die das Kopieren des Lieds gekostet hat.
    pub fn write(&mut self, meta: Meta, song: Song, prepared: Duration) {
        self.changed = None;
        self.last = Some(Instant::now());
        self.interval = INTERVAL.max(prepared * 100);
        self.exists = true;
        self.busy.store(true, Ordering::Release);
        self.send(Job::Write(Box::new((meta, song))));
    }

    /// Alles gespeichert oder verworfen: die Sicherung löschen
    pub fn clear(&mut self) {
        self.changed = None;
        if std::mem::take(&mut self.exists) {
            self.send(Job::Clear);
        }
    }

    /// Fehler der letzten Sicherung; nur der erste wird gemeldet
    pub fn take_error(&mut self) -> Option<String> {
        let e = self.error.lock().unwrap_or_else(|e| e.into_inner()).take()?;
        (!std::mem::replace(&mut self.warned, true)).then_some(e)
    }

    /// Wartet, bis die beauftragte Sicherung auf der Platte ist; `false` bei einem Fehler
    pub fn flush(&self) -> bool {
        while self.busy.load(Ordering::Acquire) {
            std::thread::sleep(Duration::from_millis(5));
        }
        self.error.lock().unwrap_or_else(|e| e.into_inner()).is_none()
    }

    /// Ordentliches Ende des Programms: Sicherung und Sperrdatei löschen. Bewusst nicht in
    /// `Drop`, das liefe auch beim Aufräumen nach einem Fehler.
    pub fn finish(&mut self) {
        self.clear();
        if let Some((tx, handle)) = self.worker.take() {
            drop(tx);
            let _ = handle.join();
        }
    }

    fn send(&mut self, job: Job) {
        let (dir, id, busy, error) = (&self.dir, &self.id, &self.busy, &self.error);
        let (tx, _) = self.worker.get_or_insert_with(|| {
            let (tx, rx) = channel::<Job>();
            let (dir, id, busy, error) = (dir.clone(), id.clone(), busy.clone(), error.clone());
            let handle = std::thread::spawn(move || {
                let mut lock: Option<File> = None;
                while let Ok(job) = rx.recv() {
                    match job {
                        Job::Write(b) => {
                            let r = write_files(&dir, &id, &mut lock, &b.0, &b.1);
                            // Schlägt es fehl, bleibt die Meldung stehen, bis sie jemand abholt
                            *error.lock().unwrap_or_else(|e| e.into_inner()) = r.err().map(|e| e.to_string());
                            busy.store(false, Ordering::Release);
                        }
                        Job::Clear => remove_data(&dir, &id),
                    }
                }
                if lock.take().is_some() {
                    let _ = std::fs::remove_file(file(&dir, &id, "lock"));
                }
            });
            (tx, handle)
        });
        if tx.send(job).is_err() {
            self.busy.store(false, Ordering::Release);
        }
    }
}

fn file(dir: &Path, id: &str, ext: &str) -> PathBuf {
    dir.join(format!("{id}.{ext}"))
}

fn remove_data(dir: &Path, id: &str) {
    // Zuerst die Angaben: ohne sie gilt das Lied nicht mehr als Sicherung
    for ext in ["json", "mid", "json.tmp", "mid.tmp"] {
        let _ = std::fs::remove_file(file(dir, id, ext));
    }
}

/// Schreibt vollständig auf die Platte, bevor die alte Fassung ersetzt wird
fn replace(path: &Path, tmp: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut f = File::create(tmp)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(tmp, path)
}

fn open_lock(dir: &Path, id: &str) -> std::io::Result<File> {
    File::options().read(true).write(true).create(true).truncate(false).open(file(dir, id, "lock"))
}

fn write_files(dir: &Path, id: &str, lock: &mut Option<File>, meta: &Meta, song: &Song) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    if lock.is_none() {
        let f = open_lock(dir, id)?;
        f.try_lock().map_err(std::io::Error::from)?;
        *lock = Some(f);
    }
    replace(&file(dir, id, "mid"), &file(dir, id, "mid.tmp"), &song.to_smf())?;
    let json = serde_json::to_vec_pretty(meta).map_err(std::io::Error::other)?;
    replace(&file(dir, id, "json"), &file(dir, id, "json.tmp"), &json)
}

/// Sicherung eines Programms, das nicht ordentlich beendet wurde. Solange sie gehalten wird, ist
/// sie gesperrt; ein zweites Fenster bietet sie dann nicht auch noch an.
pub struct Orphan {
    pub meta: Meta,
    dir: PathBuf,
    id: String,
    lock: File,
}

impl Orphan {
    pub fn load(&self) -> Result<Song, String> {
        let mut song = Song::load(&file(&self.dir, &self.id, "mid"))?;
        song.path = Some(self.meta.source.clone());
        song.kind = self.meta.kind.clone();
        song.converted = self.meta.converted;
        Ok(song)
    }

    pub fn remove(self) {
        remove_data(&self.dir, &self.id);
        drop(self.lock);
        let _ = std::fs::remove_file(file(&self.dir, &self.id, "lock"));
    }
}

/// Alle Sicherungen, die zu keinem laufenden Programm gehören, die neueste zuerst
pub fn orphans(dir: &Path) -> Vec<Orphan> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out: Vec<Orphan> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .filter_map(|p| {
            let id = p.file_stem()?.to_str()?.to_string();
            let lock = open_lock(dir, &id).ok()?;
            lock.try_lock().ok()?;
            // Erst nach dem Sperren lesen: vorher könnte sie gerade gelöscht worden sein
            let meta: Option<Meta> = std::fs::read(&p).ok().and_then(|b| serde_json::from_slice(&b).ok());
            match meta {
                Some(meta) if file(dir, &id, "mid").is_file() => Some(Orphan { meta, dir: dir.to_path_buf(), id, lock }),
                _ => {
                    drop(lock);
                    if !p.exists() {
                        let _ = std::fs::remove_file(file(dir, &id, "lock"));
                    }
                    None
                }
            }
        })
        .collect();
    out.sort_by_key(|o| std::cmp::Reverse(o.meta.saved));
    out
}

/// Alter zum Vorlesen, zum Beispiel „vor 5 Minuten“
pub fn age(saved: u64, now: u64) -> String {
    use crate::i18n::t;
    match now.saturating_sub(saved) {
        0..60 => t("vor weniger als einer Minute").to_string(),
        s @ 60..3600 => match s / 60 {
            1 => t("vor 1 Minute").to_string(),
            n => tf!("vor {} Minuten", n),
        },
        s @ 3600..86400 => match s / 3600 {
            1 => t("vor 1 Stunde").to_string(),
            n => tf!("vor {} Stunden", n),
        },
        s => match s / 86400 {
            1 => t("vor 1 Tag").to_string(),
            n => tf!("vor {} Tagen", n),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::midifile::{EvData, TEvent};

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("midistudio-sicherung-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn meta(name: &str, saved: u64) -> Meta {
        Meta { source: PathBuf::from(format!("C:\\Lieder\\{name}.mid")), name: name.into(), kind: "Standard-MIDI".into(), converted: false, saved }
    }

    fn song(note: u8) -> Song {
        let mut s = Song::new_empty("Probe");
        s.tracks[0].events.insert(0, TEvent { tick: 0, data: EvData::Midi([0x90, note, 100], 2) });
        s
    }

    fn files(d: &Path) -> usize {
        std::fs::read_dir(d).map(|r| r.count()).unwrap_or(0)
    }

    #[test]
    fn running_program_keeps_its_backup_to_itself() {
        let d = temp("eigene");
        let mut k = Keeper::new(d.clone());
        k.write(meta("A", 1), song(60), Duration::ZERO);
        assert!(k.flush());
        assert_eq!(files(&d), 3, "Lied, Angaben und Sperrdatei");
        assert!(orphans(&d).is_empty(), "gehört zum laufenden Programm");
        // Ordentliches Ende: nichts bleibt liegen
        k.finish();
        assert_eq!(files(&d), 0);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn crashed_backup_is_found_and_restored() {
        let d = temp("absturz");
        std::fs::create_dir_all(&d).unwrap();
        for (id, saved, note) in [("alt", 10, 60), ("neu", 20, 72)] {
            let mut lock = None;
            write_files(&d, id, &mut lock, &meta(id, saved), &song(note)).unwrap();
            // Eine zweite Sicherung ersetzt die erste
            write_files(&d, id, &mut lock, &meta(id, saved + 1), &song(note + 1)).unwrap();
            // Absturz: die Sperre fällt weg, die Dateien bleiben
        }
        let list = orphans(&d);
        assert_eq!(list.iter().map(|o| (o.meta.name.as_str(), o.meta.saved)).collect::<Vec<_>>(), [("neu", 21), ("alt", 11)]);
        assert!(orphans(&d).is_empty(), "schon in Bearbeitung, also nicht doppelt angeboten");
        let s = list[0].load().unwrap();
        assert_eq!(s.path.as_deref(), Some(Path::new("C:\\Lieder\\neu.mid")));
        assert!(s.tracks[0].events.iter().any(|e| e.data == EvData::Midi([0x90, 73, 100], 2)));
        for o in list {
            o.remove();
        }
        assert_eq!(files(&d), 0);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn broken_files_are_not_offered() {
        let d = temp("kaputt");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("x.json"), "{ kein json").unwrap();
        std::fs::write(d.join("y.json"), serde_json::to_vec(&meta("Y", 1)).unwrap()).unwrap();
        assert!(orphans(&d).is_empty());
        assert!(d.join("x.json").exists(), "nichts wird ungefragt gelöscht");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn waits_after_a_change_and_between_backups() {
        let mut k = Keeper::new(temp("takt"));
        assert!(!k.due());
        k.touch();
        assert!(!k.due(), "erst nach einer kurzen Pause");
        let Some(earlier) = Instant::now().checked_sub(DELAY) else { return };
        k.changed = Some(earlier);
        assert!(k.due());
        k.last = Some(Instant::now());
        assert!(!k.due(), "nicht zu oft");
        k.clear();
        k.last = None;
        assert!(!k.due());
        k.recorded(0);
        assert!(k.changed.is_none());
        k.recorded(3);
        assert!(k.changed.is_some());
    }

    #[test]
    fn unwritable_folder_reports_an_error() {
        let d = temp("fehler");
        std::fs::write(&d, "eine Datei statt eines Ordners").unwrap();
        let mut k = Keeper::new(d.clone());
        k.write(meta("A", 1), song(60), Duration::ZERO);
        assert!(!k.flush());
        assert!(k.take_error().is_some() && k.take_error().is_none());
        k.finish();
        let _ = std::fs::remove_file(&d);
    }

    #[test]
    fn age_is_spoken() {
        assert_eq!(age(100, 130), "vor weniger als einer Minute");
        assert_eq!(age(0, 60), "vor 1 Minute");
        assert_eq!(age(0, 7200), "vor 2 Stunden");
        assert_eq!(age(0, 86400 * 3), "vor 3 Tagen");
        assert_eq!(age(500, 100), "vor weniger als einer Minute");
    }
}
