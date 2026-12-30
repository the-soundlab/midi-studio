# MIDI Studio 1.2.2

[English below](#english)

MIDI Studio ist ein barrierefreier MIDI-Player, ein Instrument und ein Track-Editor für Windows mit eigenem
SoundFont-Synthesizer, gebaut für die Bedienung mit Tastatur und Bildschirmleser.

**Neu in 1.2.2**

- Ansagen beim Durchsuchen großer Ordner kommen jetzt zuverlässig beim Bildschirmleser an: Beginn, Zwischenstand und am
  Ende die Zahl der neuen Dateien.
- Ist gerade ein anderes Fenster vorn, wird die letzte Ansage nachgeholt, sobald du zurückkommst.

**Schon seit 1.2.1 dabei**

- Sehr große Sammlungen (viele tausend Dateien) lassen sich zügig laden: Ordner werden im Hintergrund durchsucht, das
  Fenster bleibt dabei bedienbar.
- Während einer langen Suche wird angesagt, wie viele Dateien gefunden sind. Escape bricht die Suche ab.
- Titel und Dauer merkt sich das Programm. Nach einem Neustart liest es nur, was neu ist oder sich geändert hat.
- Der Export-Dialog bleibt auch mit vielen tausend Dateien bedienbar.

**Schon seit 1.2.0 dabei**

- Übungsmodus (Strg+U): Du spielst eine Spur selbst, das Lied wartet vor jedem Ton. Nach jedem guten Durchgang wird es
  schneller.
- Kanalmixer (Strg+M und Strg+K): Kanäle stumm, solo oder leiser, ohne die Datei zu ändern.
- Titel gleich laut spielen (Menü Wiedergabe), mit dem eingebauten Synthesizer.
- Drehknöpfe, Fader und Tasten eines MIDI-Keyboards Funktionen zuweisen (Strg+Umschalt+M).
- Reglerkurven im Track-Editor (Strg+Umschalt+L): Lautstärke, Panorama, Pitchbend und andere Regler als Liste
  bearbeiten, auch mit Rampen.
- Automatische Sicherung im Track-Editor: Nach einem Absturz lassen sich ungespeicherte Änderungen wiederherstellen.
- Auf Wunsch sucht das Menü Hilfe auf GitHub nach einer neuen Version.

**Dateien**

- `MidiStudio-Setup-1.2.2.exe`: Setup, ohne Administratorrechte.
- `MidiStudio-1.2.2-portabel.zip`: entpacken und `MidiStudio.exe` starten.
- `MidiStudio-1.2.2-LGPL-Quelltext.zip`: Quelltext der Bibliothek LAME (GNU LGPL, für den MP3-Export). Zum Benutzen
  des Programms brauchst du ihn nicht.
- `SHA256SUMS.txt`: Prüfsummen.

**Gut zu wissen**

- Voraussetzung: Windows 10 oder 11, 64 Bit. Die Oberfläche gibt es auf Deutsch und Englisch.
- SoundFonts sind nicht dabei. Du brauchst mindestens eine eigene oder einen MIDI-Ausgang wie VirtualMIDISynth.
- Die Programme sind nicht digital signiert. Windows kann deshalb beim ersten Start warnen („Der Computer wurde durch
  Windows geschützt“). Über „Weitere Informationen“ und „Trotzdem ausführen“ geht es weiter.

Lizenz: Apache 2.0. Entwickelt von the-soundlab.

## English

MIDI Studio is an accessible MIDI player, instrument and track editor for Windows with its own SoundFont synthesizer,
built for keyboard and screen reader use.

**New in 1.2.2**

- Announcements while searching large folders now reliably reach the screen reader: start, progress and, at the end, the
  number of new files.
- If another window is in front, the last announcement is spoken as soon as you return.

**Already new in 1.2.1**

- Very large collections (many thousands of files) load quickly: folders are searched in the background and the window
  stays responsive.
- During a long search, the number of files found so far is announced. Escape cancels the search.
- The program remembers titles and durations. After a restart it only reads files that are new or have changed.
- The export dialog stays responsive even with many thousands of files.

**Already new in 1.2.0**

- Play-along practice (Ctrl+U): you play one track yourself and the song waits before every note. It gets faster after
  every good pass.
- Channel mixer (Ctrl+M and Ctrl+K): mute channels, play them solo or turn them down without changing the file.
- Play tracks at equal loudness (Playback menu), with the built-in synthesizer.
- Assign knobs, faders and buttons of a MIDI keyboard to functions (Ctrl+Shift+M).
- Controller curves in the track editor (Ctrl+Shift+L): edit volume, pan, pitch bend and other controllers as a list,
  also with ramps.
- Automatic backup in the track editor: unsaved changes can be restored after a crash.
- On request, the Help menu checks GitHub for a new version.

**Files**

- `MidiStudio-Setup-1.2.2.exe`: setup, no administrator rights needed.
- `MidiStudio-1.2.2-portabel.zip`: portable version, unpack it and start `MidiStudio.exe`.
- `MidiStudio-1.2.2-LGPL-Quelltext.zip`: source code of the library LAME (GNU LGPL, used for MP3 export). You do not
  need it to use the program.
- `SHA256SUMS.txt`: checksums.

**Good to know**

- Requirement: Windows 10 or 11, 64-bit. The user interface is available in German and English.
- No SoundFonts are included. You need at least one of your own or a MIDI output such as VirtualMIDISynth.
- The programs are not digitally signed, so Windows may show a warning on first start ("Windows protected your PC").
  Choose "More info" and then "Run anyway".

Licence: Apache 2.0. Developed by the-soundlab.
