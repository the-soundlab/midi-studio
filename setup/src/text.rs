//! Texte des Installers in den Sprachen des Programms (Deutsch, Englisch). `&` vor einem
//! Buchstaben ist die Zugriffstaste; sie ist je Seite und Sprache eindeutig (siehe Test).

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    De,
    En,
}

impl Lang {
    pub const ALL: [Lang; 2] = [Lang::De, Lang::En];

    pub fn code(self) -> &'static str {
        match self {
            Lang::De => "de",
            Lang::En => "en",
        }
    }

    pub fn from_code(code: &str) -> Option<Lang> {
        match code {
            "de" => Some(Lang::De),
            "en" => Some(Lang::En),
            _ => None,
        }
    }

    pub fn native_name(self) -> &'static str {
        match self {
            Lang::De => "Deutsch",
            Lang::En => "English",
        }
    }

    /// Wie das Programm: Deutsch, wenn Windows auf Deutsch läuft, sonst Englisch.
    pub fn system() -> Lang {
        #[link(name = "kernel32")]
        extern "system" {
            fn GetUserDefaultUILanguage() -> u16;
        }
        // Hauptsprache = untere 10 Bit; Deutsch = 0x07
        if unsafe { GetUserDefaultUILanguage() } & 0x3FF == 0x07 {
            Lang::De
        } else {
            Lang::En
        }
    }
}

/// (Schlüssel, Deutsch, Englisch)
const TEXTS: &[(&str, &str, &str)] = &[
    ("setup-title", "MIDI Studio – Installation", "MIDI Studio – Setup"),
    (
        "setup-welcome",
        "Willkommen! Dieser Assistent richtet MIDI Studio {version} auf diesem Computer ein: normal installiert oder als portable Version in einem Ordner.",
        "Welcome! This wizard sets up MIDI Studio {version} on this computer: installed normally or as a portable version in one folder.",
    ),
    ("setup-lang-group", "Sprache (Language)", "Language"),
    ("setup-lang", "&Sprache des Installers und des Programms:", "&Language of the setup and the program:"),
    ("setup-license-group", "Lizenz", "License"),
    (
        "setup-license-hint",
        "MIDI Studio ist Open Source und steht unter der Apache-Lizenz 2.0. Du musst nichts bestätigen: Die Lizenz erlaubt dir, das Programm frei zu nutzen, und regelt, wie es weitergegeben werden darf. Nach der Installation liegen LICENSE und NOTICE im Programmordner, die Lizenzen der verwendeten Bibliotheken in THIRD-PARTY-LICENSES.txt.",
        "MIDI Studio is open source and licensed under the Apache License 2.0. You don't need to accept anything: the license lets you use the program freely and sets the terms for passing it on. After the installation, LICENSE and NOTICE are in the program folder, the licenses of the libraries used in THIRD-PARTY-LICENSES.txt.",
    ),
    ("setup-license-text", "&Lizenztext:", "License &text:"),
    ("setup-mode-group", "Art der Installation", "Type of installation"),
    ("setup-mode-install", "&Normal installieren (empfohlen)", "&Regular installation (recommended)"),
    (
        "setup-mode-install-hint",
        "Mit Eintrag im Startmenü, auf Wunsch Desktop-Verknüpfung und MIDI-Dateien per Doppelklick; deinstallierbar über die Windows-Einstellungen (Apps). Die Einstellungen liegen in deinem Benutzerprofil.",
        "With a Start menu entry and, if you like, a desktop shortcut and MIDI files opening on double-click; can be uninstalled via the Windows settings (Apps). Settings are kept in your user profile.",
    ),
    ("setup-mode-portable", "&Portabel (ohne Installation)", "&Portable (no installation)"),
    (
        "setup-mode-portable-hint",
        "Alles liegt in einem Ordner, auch auf einem USB-Stick; die Einstellungen werden im selben Ordner gespeichert. Nichts wird in Windows eingetragen; zum Entfernen löschst du einfach den Ordner.",
        "Everything is in one folder, also on a USB stick; the settings are saved in the same folder. Nothing is registered in Windows; to remove it, simply delete the folder.",
    ),
    ("setup-folder-group", "Zielordner", "Destination folder"),
    ("setup-folder", "&Ordner:", "&Folder:"),
    ("setup-browse", "&Durchsuchen …", "Bro&wse …"),
    ("setup-browse-title", "Ordner für MIDI Studio wählen", "Choose the folder for MIDI Studio"),
    ("setup-options-group", "Optionen", "Options"),
    ("setup-desktop", "Verknüpfung auf dem D&esktop", "&Desktop shortcut"),
    ("setup-startmenu", "Eintrag im S&tartmenü", "Start &menu entry"),
    (
        "setup-assoc",
        "Als Standard-&Player für MIDI-Dateien eintragen (MID, MIDI, KAR, RMI …)",
        "Make MIDI Studio the default &player for MIDI files (MID, MIDI, KAR, RMI …)",
    ),
    (
        "setup-assoc-hint",
        "Unter „Öffnen mit“ und in den Standard-Apps von Windows steht MIDI Studio in jedem Fall. Hat Windows für MIDI-Dateien schon ein anderes Standardprogramm festgelegt, bleibt es dabei; ändern kannst du das in den Windows-Einstellungen unter Apps, Standard-Apps.",
        "MIDI Studio is always listed under \"Open with\" and in the Windows default apps. If Windows already has another default program for MIDI files, it stays; you can change that in the Windows settings under Apps, Default apps.",
    ),
    ("setup-back", "&Zurück", "&Back"),
    ("setup-next", "&Weiter", "&Next"),
    ("setup-install", "&Installieren", "&Install"),
    ("setup-cancel", "&Abbrechen", "&Cancel"),
    ("setup-progress-group", "Installation läuft", "Installing"),
    ("setup-copying", "Kopiere {name} …", "Copying {name} …"),
    ("setup-admin-wait", "Installation mit Administratorrechten läuft …", "Installing with administrator rights …"),
    ("setup-done-group", "Fertig", "Done"),
    ("setup-done", "MIDI Studio {version} wurde installiert in:\n{dir}", "MIDI Studio {version} was installed in:\n{dir}"),
    (
        "setup-done-portable",
        "Die portable Version von MIDI Studio {version} liegt in:\n{dir}\nGestartet wird sie mit MidiStudio.exe in diesem Ordner.",
        "The portable version of MIDI Studio {version} is in:\n{dir}\nStart it with MidiStudio.exe in that folder.",
    ),
    ("setup-start-now", "MIDI Studio jetzt &starten", "&Start MIDI Studio now"),
    ("setup-finish", "&Fertigstellen", "&Finish"),
    ("setup-cancel-question", "Installation wirklich abbrechen?", "Really cancel the setup?"),
    ("setup-cancelled", "Die Installation wurde abgebrochen.", "The setup was cancelled."),
    ("setup-error", "Die Installation ist fehlgeschlagen:\n{error}", "The installation failed:\n{error}"),
    (
        "setup-folder-empty",
        "Bitte gib einen vollständigen Zielordner an (zum Beispiel C:\\Programme\\MIDI Studio).",
        "Please enter a complete destination folder (for example C:\\Program Files\\MIDI Studio).",
    ),
    (
        "setup-folder-not-empty",
        "Der Ordner „{dir}“ ist nicht leer und enthält kein MIDI Studio. Trotzdem dorthin installieren?",
        "The folder \"{dir}\" is not empty and does not contain MIDI Studio. Install there anyway?",
    ),
    (
        "setup-in-use",
        "MIDI Studio läuft gerade aus diesem Ordner. Bitte schließe das Programm und wähle dann OK.",
        "MIDI Studio is running from this folder. Please close the program and then choose OK.",
    ),
    (
        "setup-admin",
        "Für den Ordner „{dir}“ braucht die Installation Administratorrechte. Mit Administratorrechten installieren? Windows fragt danach um Bestätigung.\n\nMit „Nein“ kannst du einen anderen Ordner wählen.",
        "The folder \"{dir}\" needs administrator rights. Install with administrator rights? Windows will ask you to confirm.\n\nChoose \"No\" to pick another folder.",
    ),
    (
        "setup-admin-failed",
        "Die Installation mit Administratorrechten wurde abgelehnt oder ist fehlgeschlagen.",
        "The installation with administrator rights was refused or failed.",
    ),
    (
        "setup-damaged",
        "Die Installationsdatei ist beschädigt oder unvollständig. Bitte lade sie erneut herunter.",
        "The setup file is damaged or incomplete. Please download it again.",
    ),
    (
        "portable-note",
        "Diese Datei sorgt dafür, dass MIDI Studio seine Einstellungen in diesem Ordner speichert (settings.json).\r\nZum Entfernen löschst du einfach den ganzen Ordner.\r\n",
        "This file makes MIDI Studio keep its settings in this folder (settings.json).\r\nTo remove it, simply delete the whole folder.\r\n",
    ),
    ("file-type", "MIDI-Datei", "MIDI file"),
    (
        "app-description",
        "Barrierefreier MIDI-Player und Instrument mit eigenem SoundFont-Synthesizer",
        "Accessible MIDI player and instrument with its own SoundFont synthesizer",
    ),
    ("uninstall-title", "MIDI Studio – Deinstallation", "MIDI Studio – Uninstall"),
    (
        "uninstall-question",
        "MIDI Studio wirklich von diesem Computer entfernen?\n{dir}",
        "Really remove MIDI Studio from this computer?\n{dir}",
    ),
    (
        "uninstall-settings",
        "Auch deine Einstellungen löschen (etwa die SoundFont-Liste)?\n{dir}\n\nMit „Nein“ bleiben sie für eine spätere Installation erhalten. Deine SoundFonts und MIDI-Dateien selbst bleiben in jedem Fall erhalten.",
        "Also delete your settings (such as the SoundFont list)?\n{dir}\n\nChoose \"No\" to keep them for a later installation. Your SoundFonts and MIDI files themselves are kept in any case.",
    ),
    ("uninstall-done", "MIDI Studio wurde entfernt.", "MIDI Studio was removed."),
    ("uninstall-error", "Beim Entfernen ist ein Fehler aufgetreten:\n{error}", "An error occurred while removing it:\n{error}"),
];

/// Der Text zu `key` (fehlt er, der Schlüssel selbst – ein Test verhindert das).
pub fn t(lang: Lang, key: &str) -> &'static str {
    match TEXTS.iter().find(|(k, _, _)| *k == key) {
        Some((_, de, en)) => match lang {
            Lang::De => de,
            Lang::En => en,
        },
        None => {
            debug_assert!(false, "Text fehlt: {key}");
            ""
        }
    }
}

/// Text mit Werten für `{name}`-Platzhalter.
pub fn tf(lang: Lang, key: &str, values: &[(&str, String)]) -> String {
    let mut text = t(lang, key).to_string();
    for (name, value) in values {
        text = text.replace(&format!("{{{name}}}"), value);
    }
    text
}

/// Ohne Zugriffstaste (für zugängliche Namen): „&Ordner:“ → „Ordner“.
pub fn plain(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '&' {
            if chars.peek() == Some(&'&') {
                out.push('&');
                chars.next();
            }
            continue;
        }
        out.push(c);
    }
    out.trim_end_matches(':').trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mnemonic(text: &str) -> Option<char> {
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '&' {
                match chars.next() {
                    Some('&') => continue,
                    Some(m) => return Some(m.to_lowercase().next().unwrap()),
                    None => return None,
                }
            }
        }
        None
    }

    /// Was auf einer Seite gleichzeitig sichtbar ist (Seite + Knöpfe unten).
    const PAGES: &[&[&str]] = &[
        &["setup-lang", "setup-next", "setup-cancel"],
        &["setup-license-text", "setup-back", "setup-next", "setup-cancel"],
        &["setup-mode-install", "setup-mode-portable", "setup-back", "setup-next", "setup-cancel"],
        &[
            "setup-folder",
            "setup-browse",
            "setup-desktop",
            "setup-startmenu",
            "setup-assoc",
            "setup-back",
            "setup-install",
            "setup-cancel",
        ],
        &["setup-cancel"],
        &["setup-start-now", "setup-finish"],
    ];

    #[test]
    fn mnemonics_are_unique_per_page() {
        for lang in Lang::ALL {
            for page in PAGES {
                let mut seen = Vec::new();
                for key in *page {
                    let m = mnemonic(t(lang, key)).unwrap_or_else(|| panic!("{lang:?} {key}: keine Zugriffstaste"));
                    assert!(!seen.contains(&m), "{lang:?}: Zugriffstaste {m} doppelt auf der Seite {page:?}");
                    seen.push(m);
                }
            }
        }
    }

    #[test]
    fn every_key_is_once_in_the_table() {
        for (i, (key, de, en)) in TEXTS.iter().enumerate() {
            assert!(!de.is_empty() && !en.is_empty(), "{key}");
            assert!(TEXTS[i + 1..].iter().all(|(k, _, _)| k != key), "{key} doppelt");
        }
    }

    #[test]
    fn placeholders_and_plain() {
        assert_eq!(tf(Lang::De, "setup-done", &[("version", "1.0.0".into()), ("dir", "C:\\X".into())]), "MIDI Studio 1.0.0 wurde installiert in:\nC:\\X");
        assert_eq!(plain("&Ordner:"), "Ordner");
        assert_eq!(plain("Warm && leise"), "Warm & leise");
        assert_eq!(plain("License &text:"), "License text");
    }
}
