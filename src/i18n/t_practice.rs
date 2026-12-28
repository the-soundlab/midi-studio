//! Übersetzungen für `ui/practice.rs`: Übungsmodus

pub const PAIRS: &[(&str, &str)] = &[
    // Menü Wiedergabe (Ü und D / G und Y)
    ("&Übungsmodus …\tCtrl+U", "Play-Alon&g Practice …\tCtrl+U"),
    (
        "Eine Spur selbst spielen: das Lied wartet auf die richtigen Töne; noch einmal beendet die Übung",
        "Play one track yourself: the song waits for the right notes; once more ends the practice",
    ),
    ("Fehlen&de Töne ansagen\tCtrl+Shift+U", "Sa&y Missing Notes\tCtrl+Shift+U"),
    ("Im Übungsmodus: worauf das Lied wartet", "In practice mode: what the song is waiting for"),
    // Dialog (S T N H O F I Ü / T S F H O M I P)
    ("Übungsmodus", "Play-Along Practice"),
    ("&Spur, die du spielst:", "&Track you play:"),
    ("&Tempo am Anfang in Prozent:", "&Starting tempo in percent:"),
    ("&Nach jedem guten Durchgang schneller um Prozent:", "&Faster after each good pass by percent:"),
    ("&Höchstes Tempo in Prozent:", "&Highest tempo in percent:"),
    ("&Oktave ist egal", "Any &octave counts"),
    ("&Fehlende Töne ansagen, wenn das Lied wartet", "Say &missing notes while the song waits"),
    ("&Instrument der Spur zum Spielen übernehmen", "Use the &instrument of the track for playing"),
    ("&Üben starten", "Start &Practicing"),
    (
        "Die gewählte Spur schweigt, du spielst sie selbst: im Spielbereich oder auf einem MIDI-Keyboard. Vor jedem Ton wartet das Lied, bis er richtig gespielt ist. Mit einer A-B-Schleife übst du nur diesen Abschnitt, sonst das ganze Lied, immer wieder von vorn. Strg+Umschalt+U nennt die fehlenden Töne, Strg+U beendet die Übung.",
        "The chosen track is silent and you play it yourself: in the play area or on a MIDI keyboard. Before every note the song waits until it is played correctly. With an A-B loop you practice only that section, otherwise the whole song, over and over. Ctrl+Shift+U tells the missing notes, Ctrl+U ends the practice.",
    ),
    ("{}: {}, {}, {} Noten", "{}: {}, {}, {} notes"),
    ("Zuerst eine Datei laden.", "Load a file first."),
    // Meldungen
    ("Übung mit „{}“, Tempo {} Prozent. Zuerst: {}", "Practicing “{}”, tempo {} percent. First: {}"),
    ("Übung mit „{}“, Tempo {} Prozent.", "Practicing “{}”, tempo {} percent."),
    ("Als Nächstes: {}.", "Next: {}."),
    ("Übung beendet. Tempo wieder {} Prozent.", "Practice ended. Tempo back to {} percent."),
    ("Der Übungsmodus ist aus.", "Practice mode is off."),
    ("In diesem Durchgang fehlt kein Ton mehr.", "No more notes missing in this pass."),
    ("Durchgang {} ohne Fehler.", "Pass {} without mistakes."),
    ("Durchgang {}: ein falscher Ton.", "Pass {}: one wrong note."),
    ("Durchgang {}: {} falsche Töne.", "Pass {}: {} wrong notes."),
    ("Jetzt {} Prozent.", "Now {} percent."),
    ("Tempo bleibt bei {} Prozent.", "Tempo stays at {} percent."),
];
