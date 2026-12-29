# MIDI Studio

Barrierefreier MIDI-Player, Instrument und Track-Editor für Windows mit eigenem SoundFont-Synthesizer.
Entwickelt von the-soundlab.

Accessible MIDI player, instrument and track editor for Windows with its own SoundFont synthesizer.
Developed by the-soundlab.

- [Deutsch](#deutsch)
- [English](#english)

## Deutsch

### Was ist MIDI Studio?

MIDI Studio spielt MIDI-Dateien mit deinen eigenen SoundFonts ab, macht die PC-Tastatur zum Instrument und
bearbeitet, nimmt auf und exportiert MIDI-Musik. Es ist von Anfang an für die Bedienung mit Tastatur und
Bildschirmleser gebaut. Die Oberfläche gibt es auf Deutsch und Englisch.

SoundFonts sind nicht dabei. Du brauchst mindestens eine eigene (SF2, SF3 oder SFZ) oder einen MIDI-Ausgang wie
VirtualMIDISynth.

### Funktionen

- **Player:** MID, MIDI, KAR, RMI, SMF, MUS (Doom) und XMI (Miles), auch direkt aus ZIP-Archiven. Wiedergabeliste
  als Baum mit Ordnern, Suche und Sortieren; Import und Export als M3U8. Tempo, Transponieren, A-B-Schleife,
  Liedtext. Kanalmixer: Kanäle stumm, solo oder leiser, ohne die Datei zu ändern. Lautstärkeausgleich zwischen den
  Titeln. Übungsmodus: eine Spur selbst spielen, das Lied wartet auf die richtigen Töne und wird Schritt für Schritt
  schneller.
- **Große Sammlungen:** Ordner mit vielen tausend Dateien werden im Hintergrund durchsucht. Die Statuszeile sagt
  zwischendurch an, wie viele gefunden sind, und Escape bricht ab. Titel und Dauer merkt sich das Programm in
  `titel.txt` neben den Einstellungen; neu gelesen wird nur, was neu ist oder sich geändert hat.
- **Synthesizer:** SF2, SF3 und SFZ, bis zu 50 SoundFonts übereinander, Listen von VirtualMIDISynth (`.vmssf`).
  Samples werden bei Bedarf von der Platte gelesen, das spart Arbeitsspeicher. Hall, Chorus und Delay, auch mit den
  Angaben aus der MIDI-Datei (GS und XG). Interpolation wählbar, Black-MIDI-Modus für sehr dichte Dateien.
- **Instrument:** Spielen mit der PC-Tastatur oder einem MIDI-Keyboard, mit Reglern für die gängigen MIDI-Effekte.
  Drehknöpfe und Fader des Keyboards lassen sich Funktionen zuweisen (Lautstärke, Hall, Mixer, Abspielen …).
- **Track-Editor:** Spuren aufnehmen (auch in Schleife und als Punch-in), quantisieren, Noten eingeben und in einer
  Notenliste bearbeiten, Takte kopieren und einfügen, Metronom, Rückgängig.
- **Export:** WAV, FLAC und MP3, einzeln oder viele Dateien auf einmal, auf Wunsch jeder MIDI-Kanal als eigene Datei.
- **Ausgabe:** eingebauter Synthesizer oder ein beliebiger MIDI-Ausgang.
- **Neue Versionen:** Das Menü Hilfe fragt auf Wunsch GitHub nach der neuesten Version, einmalig oder bei jedem Start
  (anfangs aus). Heruntergeladen wird nichts, es öffnet sich nur auf Nachfrage die Download-Seite.

Die ausführliche Anleitung ist [installer/LIESMICH.txt](installer/LIESMICH.txt); sie liegt auch neben dem Programm.

### Barrierefreiheit

- Nur native Windows-Steuerelemente, jedes mit Beschriftung. Die Zugriffstasten sind auf Deutsch und Englisch
  eindeutig.
- Alles ist mit der Tastatur erreichbar. F1 zeigt alle Tastenkürzel.
- Zustandswechsel (Pause, neuer Titel, geänderte Note, Sortierung …) werden über UI Automation an den
  Bildschirmleser gemeldet. MIDI Studio spricht nicht selbst, es bleibt bei der Stimme deines Bildschirmlesers.
- Die Wiedergabeliste ist ein echter Baum: NVDA nennt Ebene, auf- oder zugeklappt und „x von y“.
- Farben kommen aus dem System, auch bei Hochkontrast. Ausnahme sind die Spielflächen im Track-Editor und bei der
  Noteneingabe, sie haben feste Farben.
- Auch das Setup und die Deinstallation sind so gebaut.

Entwickelt und geprüft wird mit NVDA als Maßstab. Wenn etwas mit deinem Bildschirmleser nicht gut funktioniert, ist
das ein Fehler: Bitte melde ihn.

### Installation

Voraussetzung: Windows 10 oder 11, 64 Bit.

- **Setup** (`MidiStudio-Setup-x.y.z.exe`): installiert ohne Administratorrechte nach
  `%LOCALAPPDATA%\Programs\MIDI Studio`, auf Wunsch mit Desktop-Verknüpfung und als Standardprogramm für
  MIDI-Dateien. Entfernen über die Windows-Einstellungen, Apps. Im Setup lässt sich auch „Portabel“ wählen.
- **Portables ZIP** (`MidiStudio-x.y.z-portabel.zip`): entpacken und `MidiStudio.exe` starten. Alle Einstellungen
  bleiben in diesem Ordner.

Danach über Datei, SoundFonts verwalten (Strg+Umschalt+K) eine SoundFont hinzufügen und mit Strg+O eine MIDI-Datei
öffnen.

### Selbst bauen

Voraussetzungen: Rust (MSVC-Toolchain) und Visual Studio mit dem Workload „Desktopentwicklung mit C++“ (liefert auch
CMake und Ninja). wxWidgets wird beim ersten Bauen aus dem Quelltext übersetzt, das dauert einige Minuten.

```powershell
.\build.ps1                  # lädt die Entwicklerumgebung und ruft cargo build --release auf
.\build.ps1 test --release   # Tests
.\tools\make_dist.ps1        # Programm und Setup bauen, alles nach dist\ packen
```

- Gebaut wird in den Ordner `..\shared-target` neben dem Projekt (siehe `.cargo\config.toml`), das Setup in
  `..\shared-target-static`.
- **Visual-C++-Runtime:** Die drei DLLs, die neben dem Programm ausgeliefert werden, liegen nicht im Repository.
  `make_dist.ps1` holt sie mit `tools\get_vcruntime.ps1` aus deiner Visual-Studio-Installation nach
  `vendor\vcruntime`. Heruntergeladen wird nichts.
- **Lizenzliste:** nach Änderungen an den Abhängigkeiten `python -E -P tools\third_party_licenses.py` ausführen.
- **Bei einer Veröffentlichung** gehört das `MidiStudio-x.y.z-LGPL-Quelltext.zip` aus `dist\` mit zu den Dateien zum
  Herunterladen (siehe Lizenz).

### Aufbau des Quelltexts

- `src/synth/`: Synthesizer (SF2, SF3, SFZ, Stimmen, Effekte)
- `src/engine.rs`, `src/sequencer.rs`, `src/midifile.rs`: Audioausgabe, Ablauf, MIDI-Dateien
- `src/recorder.rs`, `src/arrange.rs`: Aufnahme, Takte bearbeiten
- `src/export.rs`: WAV, FLAC, MP3
- `src/ui/`: Oberfläche (wxWidgets über wxDragon), `src/a11y.rs`: Ansagen, `src/i18n/`: Texte
- `src/playtree.rs`, `src/playlist.rs`, `src/archive.rs`: Wiedergabeliste und ZIP-Archive
- `src/scan.rs`: Ordner durchsuchen, Titel und Dauer im Hintergrund lesen und in `titel.txt` merken (dieselbe Datei wie
  im MOD Player)
- `setup/`: Installer und Deinstallation

### Lizenz

Copyright 2026 the-soundlab. MIDI Studio steht unter der [Apache-Lizenz 2.0](LICENSE). Wer es weitergibt, auch
verändert, muss den Inhalt der Datei [NOTICE](NOTICE) mitliefern und damit the-soundlab als Urheber nennen.

Die Lizenzen der verwendeten Bibliotheken stehen in
[installer/THIRD-PARTY-LICENSES.txt](installer/THIRD-PARTY-LICENSES.txt). Der MP3-Export verwendet LAME (GNU LGPL);
der Quelltext dazu liegt in [vendor/lgpl-source](vendor/lgpl-source).

## English

### What is MIDI Studio?

MIDI Studio plays MIDI files with your own SoundFonts, turns the computer keyboard into an instrument, and edits,
records and exports MIDI music. It has been built for keyboard and screen reader use from the start. The interface is
available in German and English.

No SoundFonts are included. You need at least one of your own (SF2, SF3 or SFZ) or a MIDI output such as
VirtualMIDISynth.

### Features

- **Player:** MID, MIDI, KAR, RMI, SMF, MUS (Doom) and XMI (Miles), also straight from ZIP archives. Playlist as a
  tree with folders, search and sorting; import and export as M3U8. Tempo, transpose, A-B loop, lyrics. Channel
  mixer: mute, solo or turn down channels without changing the file. Equal loudness across tracks. Practice
  mode: play one track yourself, the song waits for the right notes and gets faster step by step.
- **Large collections:** folders with many thousands of files are searched in the background. The status bar announces
  how many were found so far, and Escape cancels. Titles and durations are remembered in `titel.txt` next to the
  settings, so only new or changed files are read again.
- **Synthesizer:** SF2, SF3 and SFZ, up to 50 layered SoundFonts, VirtualMIDISynth lists (`.vmssf`). Samples are read
  from disk as needed, which saves memory. Reverb, chorus and delay, also following the settings in the MIDI file (GS
  and XG). Selectable interpolation, Black MIDI mode for very dense files.
- **Instrument:** play with the computer keyboard or a MIDI keyboard, with controls for the common MIDI effects.
  Knobs and faders of the keyboard can be assigned to functions (volume, reverb, mixer, playback …).
- **Track editor:** record tracks (also in a loop and as punch-in), quantize, enter notes and edit them in a note
  list, copy and paste bars, metronome, undo.
- **Export:** WAV, FLAC and MP3, one file or many at once, optionally every MIDI channel as a separate file.
- **Output:** built-in synthesizer or any MIDI output.
- **New versions:** on request, the Help menu asks GitHub for the latest version, once or at every start (off by
  default). Nothing is downloaded; the download page only opens if you agree.

The full manual is [installer/README-en.txt](installer/README-en.txt); it is also next to the program.

### Accessibility

- Native Windows controls only, each with a label. Access keys are unique in German and English.
- Everything can be reached with the keyboard. F1 shows all shortcuts.
- Changes of state (pause, new track, edited note, sorting …) are reported to the screen reader through UI Automation.
  MIDI Studio does not speak by itself; you keep the voice of your screen reader.
- The playlist is a real tree view: NVDA announces the level, expanded or collapsed, and "x of y".
- Colours come from the system, also in high contrast mode. The exceptions are the play areas in the track editor and
  in note entry, which have fixed colours.
- The setup and the uninstaller are built the same way.

NVDA is the yardstick for development and testing. If something does not work well with your screen reader, that is a
bug: please report it.

### Installation

Requirement: Windows 10 or 11, 64-bit.

- **Setup** (`MidiStudio-Setup-x.y.z.exe`): installs without administrator rights into
  `%LOCALAPPDATA%\Programs\MIDI Studio`, optionally with a desktop shortcut and as the default program for MIDI files.
  Remove it via the Windows settings, Apps. The setup also offers a portable installation.
- **Portable ZIP** (`MidiStudio-x.y.z-portabel.zip`): unpack it and start `MidiStudio.exe`. All settings stay in that
  folder.

Then add a SoundFont via File, Manage SoundFonts (Ctrl+Shift+K) and open a MIDI file with Ctrl+O.

### Building it yourself

Requirements: Rust (MSVC toolchain) and Visual Studio with the workload "Desktop development with C++" (it includes
CMake and Ninja). wxWidgets is compiled from source during the first build, which takes a few minutes.

```powershell
.\build.ps1                  # loads the developer environment and runs cargo build --release
.\build.ps1 test --release   # tests
.\tools\make_dist.ps1        # build the program and the setup, package everything into dist\
```

- The build output goes to the folder `..\shared-target` next to the project (see `.cargo\config.toml`), the setup to
  `..\shared-target-static`.
- **Visual C++ runtime:** the three DLLs shipped next to the program are not in the repository. `make_dist.ps1` runs
  `tools\get_vcruntime.ps1`, which copies them from your Visual Studio installation to `vendor\vcruntime`. Nothing is
  downloaded.
- **List of licences:** run `python -E -P tools\third_party_licenses.py` after changing dependencies.
- **When publishing a release**, include `MidiStudio-x.y.z-LGPL-Quelltext.zip` from `dist\` among the downloads (see
  Licence).

Comments in the source code are in German.

### Licence

Copyright 2026 the-soundlab. MIDI Studio is licensed under the [Apache License 2.0](LICENSE). Anyone who redistributes
it, modified or not, must include the contents of the [NOTICE](NOTICE) file and thereby credit the-soundlab as the
original author.

The licences of the libraries used are in
[installer/THIRD-PARTY-LICENSES.txt](installer/THIRD-PARTY-LICENSES.txt). MP3 export uses LAME (GNU LGPL); its source
code is in [vendor/lgpl-source](vendor/lgpl-source).
