LAME-Quelltext zu MIDI Studio
=============================

MidiStudio.exe enthält für den MP3-Export die Bibliothek LAME 4.1 (libmp3lame, statisch
eingebunden). LAME steht unter der GNU Library General Public License, Version 2 oder später.
Hier liegt der vollständige Quelltext, aus dem sie gebaut wird:

  mp3lame-sys-0.2.1.crate   (tar.gz-Archiv: LAME im Ordner lame, Lizenztext in lame\COPYING,
                            Bauanleitung in build.rs, Konfiguration in src\include\config.h)
  SHA-256: 136782b3290b236e347af0397ae6a90459b53bf648cd25cc982bf4a027621101
  Herkunft: https://crates.io/crates/mp3lame-sys/0.2.1
  Projektseite von LAME: https://lame.sourceforge.io

Entpacken:  tar -xf mp3lame-sys-0.2.1.crate

MIDI Studio mit einer veränderten LAME bauen: das Archiv entpacken, LAME darin ändern und in
der Cargo.toml von MIDI Studio ergänzen

  [patch.crates-io]
  mp3lame-sys = { path = "Pfad/zu/mp3lame-sys-0.2.1" }

Danach wie gewohnt bauen (siehe README.md).


LAME source code for MIDI Studio
================================

For MP3 export, MidiStudio.exe contains the library LAME 4.1 (libmp3lame, linked statically).
LAME is licensed under the GNU Library General Public License, version 2 or later. This folder
holds the complete source code it is built from:

  mp3lame-sys-0.2.1.crate   (tar.gz archive: LAME in the folder lame, licence text in
                            lame\COPYING, build script build.rs, configuration in
                            src\include\config.h)
  SHA-256: 136782b3290b236e347af0397ae6a90459b53bf648cd25cc982bf4a027621101
  Origin: https://crates.io/crates/mp3lame-sys/0.2.1
  LAME project page: https://lame.sourceforge.io

To unpack:  tar -xf mp3lame-sys-0.2.1.crate

To build MIDI Studio with a modified LAME: unpack the archive, change LAME in it and add this
to the Cargo.toml of MIDI Studio

  [patch.crates-io]
  mp3lame-sys = { path = "path/to/mp3lame-sys-0.2.1" }

Then build as usual (see README.md).