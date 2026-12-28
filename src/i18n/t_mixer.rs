//! Übersetzungen für `ui/mixer.rs`: Kanalmixer des Players

pub const PAIRS: &[(&str, &str)] = &[
    // Menü Wiedergabe (K und I / X und A) und Reiter MIDI-Player (M und N)
    ("&Kanalmixer an\tCtrl+K", "Channel Mi&xer On\tCtrl+K"),
    (
        "Schaltet die Einstellungen des Kanalmixers ein oder aus; die Datei bleibt unverändert",
        "Switches the channel mixer settings on or off; the file is not changed",
    ),
    ("Kanäle e&instellen …\tCtrl+M", "&Adjust Channels …\tCtrl+M"),
    ("Kanäle stumm, solo oder leiser, ohne die Datei zu ändern", "Mute, solo or turn down channels without changing the file"),
    ("Kanal&mixer an", "Channel &mixer on"),
    ("Ka&näle einstellen …", "Adjust cha&nnels …"),
    // Dialog (X K L M O Z I / X C V M O R S)
    ("Kanalmixer", "Channel Mixer"),
    ("Kanalmi&xer an", "Channel mi&xer on"),
    (
        "&Kanäle (M stumm, S solo, Plus lauter, Minus leiser, Leertaste Pause):",
        "&Channels (M mute, S solo, plus louder, minus softer, space bar pause):",
    ),
    ("Kanäle", "Channels"),
    ("Spur", "Track"),
    ("&Lautstärke des Kanals:", "Channel &volume:"),
    ("Lautstärke des Kanals", "Channel volume"),
    ("Stu&mm", "&Mute"),
    ("S&olo", "S&olo"),
    ("Alles &zurücksetzen", "&Reset all"),
    ("{} %", "{} %"),
    ("aus wegen Solo", "off because of solo"),
    // Ansagen
    ("Kanalmixer an", "Channel mixer on"),
    ("Kanalmixer aus", "Channel mixer off"),
    ("Kanalmixer an, alle Kanäle unverändert", "Channel mixer on, all channels unchanged"),
    ("Kanalmixer an: {}", "Channel mixer on: {}"),
    ("Kanalmixer: {}.", "Channel mixer: {}."),
    ("Kanal {} solo", "Channel {} solo"),
    ("Kanal {} stumm", "Channel {} muted"),
    ("Kanal {} {} Prozent", "Channel {} {} percent"),
    ("Kanal {} nicht mehr stumm", "Channel {} no longer muted"),
    ("Kanal {} nicht mehr solo", "Channel {} no longer solo"),
    ("Alle Kanäle sind wieder unverändert.", "All channels are unchanged again."),
    ("Kein Kanal ausgewählt.", "No channel selected."),
    ("Diese Datei hat keine Noten.", "This file has no notes."),
];
