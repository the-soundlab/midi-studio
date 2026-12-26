# MIDI Studio 1.1.1

[English below](#english)

Erste öffentliche Fassung von MIDI Studio: ein barrierefreier MIDI-Player, ein Instrument und ein Track-Editor für
Windows mit eigenem SoundFont-Synthesizer, gebaut für die Bedienung mit Tastatur und Bildschirmleser.

**Was es kann**

- MIDI-Dateien mit eigenen SoundFonts (SF2, SF3, SFZ) oder über einen MIDI-Ausgang abspielen, auch direkt aus
  ZIP-Archiven; Wiedergabeliste als Baum mit Suche und Sortieren.
- Mit der PC-Tastatur oder einem MIDI-Keyboard spielen.
- Spuren aufnehmen, quantisieren und in einer Notenliste bearbeiten.
- Als WAV, FLAC oder MP3 exportieren.

**Neu in 1.1.1**

- Sehr große Black-MIDI-Dateien brauchen etwa halb so viel Arbeitsspeicher.
- Die Deinstallation erkennt auch Verknüpfungen, die als Netzwerkpfad gespeichert sind.

**Dateien**

- `MidiStudio-Setup-1.1.1.exe`: Setup, ohne Administratorrechte.
- `MidiStudio-1.1.1-portabel.zip`: entpacken und `MidiStudio.exe` starten.
- `MidiStudio-1.1.1-LGPL-Quelltext.zip`: Quelltext der Bibliothek LAME (GNU LGPL, für den MP3-Export). Zum Benutzen
  des Programms brauchst du ihn nicht.
- `SHA256SUMS.txt`: Prüfsummen.

**Gut zu wissen**

- Voraussetzung: Windows 10 oder 11, 64 Bit. Die Oberfläche gibt es auf Deutsch und Englisch.
- SoundFonts sind nicht dabei. Du brauchst mindestens eine eigene oder einen MIDI-Ausgang wie VirtualMIDISynth.
- Die Programme sind nicht digital signiert. Windows kann deshalb beim ersten Start warnen („Der Computer wurde durch
  Windows geschützt“). Über „Weitere Informationen“ und „Trotzdem ausführen“ geht es weiter.

Lizenz: Apache 2.0. Entwickelt von the-soundlab.

## English

First public release of MIDI Studio: an accessible MIDI player, instrument and track editor for Windows with its own
SoundFont synthesizer, built for keyboard and screen reader use.

**What it does**

- Plays MIDI files with your own SoundFonts (SF2, SF3, SFZ) or through a MIDI output, also straight from ZIP archives;
  playlist as a tree with search and sorting.
- Lets you play with the computer keyboard or a MIDI keyboard.
- Records tracks, quantizes them and lets you edit them in a note list.
- Exports to WAV, FLAC or MP3.

**New in 1.1.1**

- Very large Black MIDI files need about half as much memory.
- The uninstaller also recognizes shortcuts that are stored as a network path.

**Files**

- `MidiStudio-Setup-1.1.1.exe`: setup, no administrator rights needed.
- `MidiStudio-1.1.1-portabel.zip`: portable version, unpack it and start `MidiStudio.exe`.
- `MidiStudio-1.1.1-LGPL-Quelltext.zip`: source code of the library LAME (GNU LGPL, used for MP3 export). You do not
  need it to use the program.
- `SHA256SUMS.txt`: checksums.

**Good to know**

- Requirement: Windows 10 or 11, 64-bit. The user interface is available in German and English.
- No SoundFonts are included. You need at least one of your own or a MIDI output such as VirtualMIDISynth.
- The programs are not digitally signed, so Windows may show a warning on first start ("Windows protected your PC").
  Choose "More info" and then "Run anyway".

Licence: Apache 2.0. Developed by the-soundlab.
