//! Übersetzungen für `ui/knobs.rs`: Regler eines MIDI-Keyboards zuweisen

pub const PAIRS: &[(&str, &str)] = &[
    // Menü Instrument (R und D / C und L)
    ("MIDI-&Regler zuweisen …\tCtrl+Shift+M", "Assign MIDI &Controllers …\tCtrl+Shift+M"),
    ("Drehknöpfe und Fader des Keyboards steuern Lautstärke, Hall und mehr", "Knobs and faders of the keyboard control volume, reverb and more"),
    ("&Drehknopf für diesen Regler lernen\tCtrl+Shift+L", "&Learn Knob for This Control\tCtrl+Shift+L"),
    ("Für den Regler, auf dem gerade der Fokus liegt", "For the control that has the focus"),
    // Dialog (Z N B L S / G N I D C)
    ("MIDI-Regler zuweisen", "Assign MIDI Controllers"),
    (
        "Drehknöpfe, Fader und Tasten eines MIDI-Keyboards steuern MIDI Studio. Ein zugewiesener Regler wirkt nur noch auf seine Funktion. Schneller geht es mit Strg+Umschalt+L: zu einem Regler gehen, die Tasten drücken und den Drehknopf bewegen.",
        "Knobs, faders and buttons of a MIDI keyboard control MIDI Studio. An assigned controller then only affects its function. A faster way is Ctrl+Shift+L: go to a control, press the keys and move the knob.",
    ),
    ("&Zuordnungen:", "Assi&gnments:"),
    ("Regler {} auf Kanal {}: {}", "Controller {} on channel {}: {}"),
    ("Bereich {} bis {} Prozent", "range {} to {} percent"),
    ("Zuordnung gelöscht", "Assignment deleted"),
    // Formular (B F K N L A E / A F C N L S E)
    ("MIDI-Regler", "MIDI Controller"),
    ("&Bereich:", "&Area:"),
    ("&Funktion:", "&Function:"),
    ("MIDI-&Kanal:", "MIDI &channel:"),
    ("&Nummer des Reglers:", "Controller &number:"),
    ("&Lernen: danach den Drehknopf bewegen", "&Learn: then move the knob"),
    ("&Anfang des Reglerwegs in Prozent:", "&Start of the range in percent:"),
    ("&Ende des Reglerwegs in Prozent (kleiner als der Anfang: umgekehrt):", "&End of the range in percent (below the start: reversed):"),
    ("Player", "Player"),
    ("Befehle", "Commands"),
    ("Transponierung", "Transposition"),
    ("Delay", "Delay"),
    ("Abspielen oder Pause", "Play or pause"),
    ("Stopp", "Stop"),
    ("Nächste Datei", "Next file"),
    ("Vorherige Datei", "Previous file"),
    ("Aufnahme starten oder beenden", "Start or stop recording"),
    // Meldungen
    ("Jetzt den Drehknopf bewegen.", "Now move the knob."),
    ("{}: Jetzt den Drehknopf am Keyboard bewegen.", "{}: now move the knob on the keyboard."),
    ("Gelernt: Regler {} auf Kanal {}.", "Learned: controller {} on channel {}."),
    ("Regler {} auf Kanal {} steuert jetzt: {}", "Controller {} on channel {} now controls: {}"),
    ("Lernen abgebrochen: kein Drehknopf bewegt.", "Learning cancelled: no knob was moved."),
    ("Kein MIDI-Eingang verbunden. Der Eingang wird im Reiter Instrument gewählt.", "No MIDI input connected. Choose the input on the Instrument tab."),
    (
        "Zuerst zu einem Regler gehen, zum Beispiel zur Lautstärke im Player oder zu einem Effektregler des Instruments. Alles andere mit Strg+Umschalt+M zuweisen.",
        "First go to a control, for example the volume in the player or an effect slider of the instrument. Assign everything else with Ctrl+Shift+M.",
    ),
];
