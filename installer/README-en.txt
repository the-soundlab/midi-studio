MIDI Studio 1.2
===============

Accessible MIDI player and instrument for Windows with its own SoundFont synthesizer.
All controls are normal Windows controls with a label and an access key; changes of state
are announced to the screen reader. The complete list of keys is in the program under
Help, Keyboard Shortcuts (F1).

Language: the interface is available in German and English. Under File, Settings
(Ctrl+Shift+E) the first choice, "Sprache / Language", selects "Same as Windows",
"Deutsch" or "English". The change takes effect after MIDI Studio is restarted.
The German readme is LIESMICH.txt.

Installation
------------
MidiStudio-Setup-1.2.1.exe guides you through the setup: language, license, type of
installation, destination folder with options. Every page consists of normal Windows
controls in labelled groups; the focus is on the first field of each page, Next is Alt+N,
Back Alt+B.
- Regular installation (recommended): into %LOCALAPPDATA%\Programs\MIDI Studio, without
  administrator rights; with a Start menu entry and, if you like, a desktop shortcut and
  MIDI Studio as the default program for MIDI files. Remove it via Settings, Apps (or
  Uninstall.exe in the program folder); the uninstaller asks whether to delete the settings
  too. SoundFonts and MIDI files are always kept.
- Portable: everything in one folder (also on a USB stick), nothing is registered in
  Windows; to remove it, simply delete the folder.
A destination folder that needs administrator rights (such as C:\Program Files) works too;
Windows then asks you to confirm. The setup does not need an installed Visual C++ runtime.
For administrators: MidiStudio-Setup-1.2.1.exe --silent [--mode install|portable]
[--dir folder] [--lang de|en] [--desktop 0|1] [--start-menu 0|1] [--assoc 0|1];
Uninstall.exe --silent [--remove-settings].

Getting started
---------------
1. Set up SoundFonts: File, Manage SoundFonts (Ctrl+Shift+K).
   SF2, SF3 and SFZ are supported, at most 50 of them. They are loaded from top to bottom;
   a SoundFont further down overrides the same instruments of the ones above it (for
   example a GM or XG SoundFont at the top and a better saxophone below it).
   Lists from VirtualMIDISynth (.vmssf) can be imported and exported; if VirtualMIDISynth is
   installed, MIDI Studio offers to adopt its list on the first start.
   "Preload into RAM" reads a SoundFont completely into memory, otherwise it is read
   directly from disk as needed. Without preloading, MIDI Studio keeps only the beginning
   of each sample (SF2 and SFZ, a short fifth of a second) in memory; it loads the rest in
   the background when the note is struck, while the sound is already playing, and only as
   far as the notes actually get (a short note from a long piano sample occupies just its
   beginning). What no longer sounds is freed again after about 20 seconds, with at most
   about 512 MB kept in reserve; nothing is held for the whole length of a song. When the
   player or the instrument plays through a MIDI output (such as VirtualMIDISynth), the
   built-in synthesizer loads nothing for it.
   Preloading is rarely worthwhile for large, compressed libraries (FLAC, OGG): unpacked
   they need several times their file size, a piano with 2.4 GB of FLAC files for example
   about 9 GB.
2. Open MIDI files (Ctrl+O) or drag them into the window. Supported: MID, MIDI, KAR, RMI, SMF
   as well as MUS (Doom) and XMI (Miles).

"MIDI Player" tab (Ctrl+1)
--------------------------
Built like the MOD Player: buttons for Previous, Play, Stop and Next, position, volume,
tempo, transpose, below them the search field and the playlist (a tree with folders; each
title names file, title, length, kind and state) and on the right info and lyrics.
The keys are the same as in other players: Ctrl+P play/pause (in the list also Space),
Ctrl+S stop, Ctrl+F/Ctrl+B next/previous file, Ctrl+T repeat, Ctrl+H shuffle, Ctrl+E search,
Ctrl+L list, Ctrl+J show current file. Media keys work while the window is active.
All shortcuts: F1.
A-B loop (Playback menu): Ctrl+Shift+1 sets point A, Ctrl+Shift+2 point B at the current
position; playback then keeps jumping from B back to A until Ctrl+Shift+3 clears the loop.
With the next song it is gone again.
Playlist as a tree: folders and ZIP archives are nodes with the number of their titles, the
titles hang below them. NVDA announces the level, expanded or collapsed and "x of y". Every
added folder and every ZIP archive is a node of its own at the top ("Midis, 57 titles"), even if
it is the only one; files added one by one sit directly at the top. Nodes show just the folder
name, never the whole path; two folders with the same name on one level get the folder above in
brackets ("Midis (Music)", "Midis (Desktop)"). A subfolder that only holds one more folder is
merged with it and named like the inner one. If you prefer full paths, turn them on in the View
menu ("Show Full Folder Paths in the Tree", also in Settings, Appearance); the tree changes at
once. Right and Left Arrow expand and collapse, Enter on a folder plays
its first title. Playback follows the order of the tree; new titles go into their folder.
While searching everything is expanded, afterwards it is as before. Del removes the selected
title from the list, on a folder all titles in it after asking (the files themselves are
kept).
Sorting: the context menu of the list (context menu key or Shift+F10) has "Sort" with name, title
from the file, date, duration, size and format, plus Ascending and Descending. Every entry sorts
the selected folder with all its subfolders at once, on a title its folder; "Sort the Whole List"
takes everything. Folders come before titles, numbers count by their value ("Song 2" before
"Song 10"), anything unknown (such as a duration not yet determined) goes last. For the date a
folder counts with its newest title, for duration and size with the sum. The selection stays on
its entry, NVDA announces how the list was sorted, and the order is saved; the files themselves
do not change. Files that are not there at the
moment (USB stick not plugged in, list from another computer) are only hidden and stay saved;
F5 (File menu: Refresh Playlist) checks again and shows what is back. The File menu can export
and import the list (M3U8, also M3U from other players); the export always contains all
entries, including the hidden ones. A playlist dropped onto the window is imported as well.
ZIP archives: if you open or drop a ZIP file (or a folder containing ZIP files), all MIDI files
in it are added to the list, also from subfolders. They play straight from the archive without
unpacking and are named "Archive.zip\Folder\Song.mid" in the list. Saving such a file creates a
new file (Save As), and an export goes next to the archive.
Effects menu: Ctrl+Shift+H, C and D switch reverb, chorus and delay on and off without the
settings dialog; the screen reader announces the new state. "What's playing?" (Ctrl+Shift+I)
also says whether the file is GS or XG and which reverb and chorus it asks for.
Channel mixer: Ctrl+M opens the channels of the song. In the list, M mutes a channel, S makes it
solo, plus and minus change its volume, Space pauses. Ctrl+K switches the whole mixer on or off. The
file stays unchanged, and exporting always uses it without the mixer.
Play tracks at equal loudness (Playback menu): MIDI Studio measures every track in the background and
evens out quiet and loud ones. This applies only to the built-in synthesizer; "What's playing?" tells
the adjustment in decibels.

Play-along practice (Ctrl+U)
----------------------------
One track is silent and you play it yourself: in the playing area of the Instrument tab or on a MIDI
keyboard. Before every note the song waits until it is played correctly. In the dialog you choose the
track, the tempo at the start, how much faster it gets after every good pass, and the highest tempo.
Good means: at most one note in ten with a mistake. Optionally the octave does not matter, NVDA tells
the missing notes as soon as the song waits, and the instrument takes on the sound of the track.
With an A-B loop you practice only that section, otherwise the whole song, again and again from the
start. Ctrl+Shift+U tells the missing notes, Ctrl+U again ends the practice; the previous tempo then
applies again.

Track editor (Ctrl+D)
---------------------
A separate window for everything that changes the file: track list with mute and solo,
edit track (F2 or Enter), event list (Ctrl+E), delete track (Del), change the tempo of the
file, undo (Ctrl+Z), save (Ctrl+S) and save as.
Playback as in the DAW of SuperSynth: Ctrl+Space (or Ctrl+P) plays or pauses,
Ctrl+Shift+Space stops and jumps to the start. Escape closes the window; changes are kept
until another file is loaded (MIDI Studio then asks). The track editor has its own
shortcuts, F1 shows them.
Automatic backup: every few seconds MIDI Studio stores unsaved changes and a running recording
in the folder "Sicherung" next to the settings. After a crash or power failure it asks at the
next start whether to restore them. "Later" keeps the backup; "Restore Backup" in the File menu
of the track editor asks again. Your file only changes when you save. The backup can be switched
off in the same menu.

Recording and composing (in the track editor)
---------------------------------------------
Ctrl+R starts recording and stops it again. Play with the PC keyboard in the track editor's
"play area" (after Ctrl+R the focus is there; Tab reaches it too), in the Instrument tab or
with a MIDI keyboard. Set channel, instrument, octave and transposition beforehand in the
Instrument tab (Ctrl+2); the recording takes this sound along.
When you stop, what you played becomes a new track "Recording 1", "Recording 2" … with the
bank, program, controllers and tuning of the instrument at its start; notes, velocity, pitch
bend, pedal and controllers are kept accurate to the tick. Ctrl+Z takes a recording back,
Ctrl+S saves.
If the song is stopped when you start, one bar of metronome counts in (time signature and tempo
from the file) and recording begins at the start of the bar; if it is already playing,
recording begins right away at the current position. While recording, the song plays along,
even past its end. Metronome and count-in can be switched off in the "Record" menu; the
metronome follows the volume control. Pause, stop or loading another file also stop recording.
Ctrl+N (File menu of the track editor) creates and loads an empty MIDI file (120 beats per
minute, 4/4 time), to compose from scratch.
Ctrl+Q (Track menu) quantizes the selected track: note starts move to the nearest grid position
(quarter notes to thirty-second notes, also triplets); with less than 100 percent strength only
part of the way, so the playing stays more lively. Optionally the note lengths are snapped to
the grid too.
Optionally into the selected track: if "Record Into the Selected Track" is checked in the
"Record" menu, what you play goes into the selected track instead of a new one. Existing notes
stay, and bank, program and controllers are only written if they differ from the track's state
at that position. Recording never goes into the conductor track (track 1 of a type 1 file);
then a new track is created as usual.

Loop recording and punch-in
---------------------------
Set the A-B loop with Ctrl+Shift+1 (point A) and Ctrl+Shift+2 (point B), or exactly on bar lines
in the track editor via Playback, A-B Loop, "Loop Over Bars" (from bar, to bar). Ctrl+Shift+3
clears it. The loop may also lie past the end of the song, for example in a new, empty file;
there it only runs while recording.
With a loop set, Ctrl+R records in passes: recording starts at A (with a count-in if switched
on), jumps back at B and keeps recording until you stop it. The status bar names the pass.
Normally all passes are layered in one track, so you can build a drum pattern layer by layer,
for example. With "Loop Passes as Separate Tracks" in the "Record" menu, every pass in which
you played becomes a track of its own, "Recording 1, Pass 1" and so on; keep the good ones and
delete the others. Every pass is complete in itself: whatever still sounds at B ends there; a
held pedal carries on into the next pass. Notes you strike up to about 60 milliseconds before B
count for the next pass and land exactly on A, because aiming for the downbeat often means
hitting just before it.
Punch-in: with "Punch In Between A and B" ticked in the "Record" menu, Ctrl+R starts the song
one bar before A (at the start of the song without a pre-roll), only the part between A and B
is recorded, and recording stops by itself at B. The loop rests meanwhile and applies again
afterwards. Anything set or pressed during the pre-roll (controllers, pedal) applies from A on.
With "Record Into the Selected Track", what you play replaces everything between A and B in the
selected track; controller and program changes from the replaced range still apply from B on
as before. Without that tick the punch-in becomes a new track. If nothing was played between A
and B, everything stays as it was.

Entering notes by hand (Ctrl+I, Track menu)
-------------------------------------------
Ctrl+I opens the "Enter Notes" dialog for the selected track, note by note without real time.
It starts after the last note of the track. Bar, beat and ticks set the position, together
with pitch (with note names, drum names on channel 10), length (whole to thirty-second notes,
dotted and triplets), velocity and channel. Choosing a pitch plays it briefly. Enter inserts
the note and moves on by its length; "Rest" moves on without a note, "Undo Last" takes back the
last note or rest. It is faster with the PC keyboard in the dialog's play area (or in the
Instrument tab, or on a MIDI keyboard): every note you play is inserted at the position, keys
held together make a chord, and after you let go the position moves on. NVDA announces each
inserted note and the next position. "Play from Position" plays the song from the chosen
position. If the conductor track is selected, the notes go into a new track. Everything can
be taken back with Ctrl+Z.
In the Track menu, "Add Empty Track" creates a new track without notes, for example for note
entry; F2 names it.

Note list (Ctrl+L, Track menu)
------------------------------
Ctrl+L shows all notes of the selected track as a list: position (bar, beat, ticks), pitch,
length, velocity and channel, in time order. The arrow keys select a note, with Shift several
(Ctrl+A all). The keys change the selected notes right away:
  Ctrl+Up/Down arrow              a semitone up/down (with Shift an octave)
  Ctrl+Left/Right arrow           earlier/later by the grid (with Shift by one bar)
  Alt+Left/Right arrow            shorter/longer by the grid
  Alt+Up/Down arrow               velocity 10 louder/softer
  Space                           listen (a chord sounds together)
  Enter                           edit the note (bar, beat, pitch, length, velocity, channel)
  Ins                             new note after the selected one
  Del                             delete
  Ctrl+Z                          undo
The grid (whole to thirty-second notes) is below the list. NVDA announces every change, and
the changed notes stay selected. All commands are also in the context menu (context menu key
or Shift+F10). "Play from Here" plays from the first selected note.

Controller curves (Ctrl+Shift+L in the track editor, Track menu)
----------------------------------------------------------------
Shows the values of one controller of the selected track as a list: volume, expression, pan, pitch
bend, sustain pedal, modulation, reverb, chorus and any other controller used in the track. Choose
the controller at the top; below, each line is one value with its position and channel.
  Ctrl+Up/Down Arrow              change the value (with Shift in large steps)
  Ctrl+Left/Right Arrow           move by the grid (with Shift by one bar)
  Ctrl+R                          ramp: evenly from one value to another
  Enter, Ins, Del                 edit, new value, delete
  Space                           play from here
  Ctrl+Z                          undo
A volume ramp can fade out a track, for example. If several values are selected, the ramp suggests
the start and end of the selection.

Copying and pasting bars (Edit menu of the track editor)
--------------------------------------------------------
Ctrl+C copies bars, Ctrl+X cuts them: from bar, to bar (the default is the bar of the playback
position), from the selected track or from all tracks. Ctrl+V pastes them at a bar, several
times in a row if you like, in three ways:
  Mix in    existing notes stay, the bars are added
  Replace   existing notes in the range give way
  Insert    everything from that point on moves back in all tracks
Bars from one track go into the selected track, on its channel and without the source's
program, bank, volume, pan, reverb and chorus settings, so the target track keeps its sound.
Bars from several tracks go back into the same tracks. Notes, controllers, pitch bend and
texts are copied, tempo and time signature are not. Notes that sound past the end stop there;
a held pedal is taken along. A track's setup at the start of the song (instrument, volume and
so on) always stays in place.
"Delete Bars" removes bars from all tracks and everything after them moves forward; tempo and
time signature changes from the range then apply from its start. "Insert Empty Bars" makes
room in all tracks. Everything can be taken back with Ctrl+Z.

Metronome during playback
-------------------------
In the track editor's "Playback" menu, "Metronome During Playback" switches on a click on the
beats of the song, also without recording (accented click on the first beat of each bar). It
follows the file's time signature and tempo, the playback speed and the volume control. The
setting is saved.

Output
------
The output is the internal synthesizer or any MIDI output (for example VirtualMIDISynth or a
connected device). With a MIDI output, the volume slider and mute act through the channel
volume (controller 7) that the device receives; when quitting or changing the output, the
device gets the values of the song back undamped. The volume slider applies to the player;
the instrument has its own sliders.

"Instrument" tab (Ctrl+2)
-------------------------
In the playing area the PC keyboard becomes a piano keyboard (only there, so that no system
sounds occur):
  Q row (Q to +): white keys from C, number row (^ to ´): black keys
  Y row (< to -): white keys one octave lower, A row (A to #): black keys
  The keys count by their position and therefore work with any keyboard layout.
  Up/Down arrow: channel, Left/Right arrow: octave, Home/End: velocity,
  Page Up/Down: instrument, Ctrl+Page Up/Down: bank, Space: sustain.
  Left/Right Shift: transpose one semitone down/up. This stays until the other Shift key
  takes it back; sounding notes follow at once, drums do not.
  If Windows Sticky Keys is on, it speaks up after pressing Shift five times.
A MIDI keyboard, on the other hand, always plays, wherever the focus is (velocity, sustain
pedal, modulation wheel, pitch bend with an adjustable range). All common MIDI effects
(volume, expression, pan, reverb, chorus, delay, tremolo, phaser, modulation, filter,
envelope, vibrato, portamento, tuning) are available as sliders for the selected channel.
Assigning knobs, faders and buttons of a MIDI keyboard (Ctrl+Shift+M, Instrument menu): they then
control the volume, tempo and transposition of the player, the reverb, chorus and delay of the
program, the channels of the mixer, the sliders of the instrument, or commands such as play, stop and
record. An assignment holds the function, the MIDI channel and the controller number; "Learn" fills
in both as soon as you move the knob. Start and end limit the range, an end below the start reverses
it. A faster way is Ctrl+Shift+L in the main window: go to a control, press the keys and move the
knob. An assigned knob only affects its function and no longer the instrument. When it comes to rest,
the new value is announced.

Voices and overload protection
------------------------------
Under File, Settings (Ctrl+Shift+E), tab MIDI synthesis, the maximum number of simultaneous
voices can be set from 16 to 1,000,000. The voices are spread across all processor cores. Live, MIDI Studio calculates
as many as the processor can manage in real time; if it becomes too much, the overload
protection drops the quietest voices instead of stuttering. "Maximum rendering time for the
voices in percent" decides at which share of real time it steps in (default 70; 0 switches it
off, then too many notes may stutter). The status bar shows the number of voices, the load and "Overload protection active". During export the overload protection
does not apply: every voice up to the maximum is calculated, which takes correspondingly
longer for very dense files (Black MIDI).

Black MIDI mode (also in the settings): a key that is struck again immediately ends its old
voices, notes below an adjustable velocity are dropped, and every voice is calculated more
simply (no sound filter, simpler interpolation, decay ends at −60 dB). This sounds a little
drier, but manages many times as many notes: a test file with about 38,000 note-ons per
second was finished in 4 instead of 180 seconds when exported.
With Black MIDI mode switched on, the sample rate of the player can also be chosen
(32,000, 22,050, 16,000, 11,025 or 8,000 Hz instead of the output rate). A lower sample
rate means less computing time and a deliberately duller, older sound; 22,050 Hz needs about
half the computing time. This applies to playback through the built-in synthesizer and to
export with Black MIDI mode.

Sound quality
-------------
In the settings (Ctrl+Shift+E) you can choose the interpolation, that is, how the samples
are converted to other pitches:
- Sinc with 16 taps: cleanest, needs the most computing time.
- Sinc with 8 taps (default): very clean. High notes sound clear, without the faint
  jangling and hissing of the simpler methods.
- Cubic: the previous sound of MIDI Studio.
- Linear: fastest.
- None: crisp and rough like old trackers.
Measured on a high note, the distance between the note and the noise is about 68 dB with
Sinc 8 and about 28 dB with cubic. Sinc 8 needs about 15 % more computing time than cubic,
Sinc 16 about 45 % more. In Black MIDI mode, linear interpolation is always used.
Notes start exactly on their sample, without delay or fade-in, like in VirtualMIDISynth
(in Black MIDI mode and with "disable asynchronous MIDI processing" at the start of each block).
Bit depth (lo-fi effect): deliberately reduces the resolution of the output, in playback and
in export. 16 bit sounds like a CD, 12 bit like an old sampler, 8 bit like an old game
console, 4 bit completely broken. "Full quality" switches the effect off.

Settings like in VirtualMIDISynth
--------------------------------
The settings dialog has four tabs like the options of VirtualMIDISynth (Ctrl+Tab switches
between them):
- Device: audio device; additional output buffer (0 to 1000 ms, prevents dropouts during short
  overloads but delays everything, including playing with the keyboard; VirtualMIDISynth uses
  250 ms, MIDI Studio without an extra buffer as little as possible); synthesizer sample rate
  (same as the audio device or 22,050 to 96,000 Hz, converted cleanly to the device rate; the
  status bar shows it when it differs); delay of external MIDI outputs (0 to 1000 ms): the time
  an external output such as VirtualMIDISynth needs before a note can be heard. When the song
  plays through it, MIDI Studio takes this time out of recordings and the metronome clicks that
  much later, so song, metronome and recording line up. To set it, play a song with drums
  through the output, switch on "Metronome During Playback" in the track editor and raise the
  value until click and drums sound together. 0 leaves everything as it is; the value does not
  apply to the built-in synthesizer.
- MIDI synthesis: disable MIDI effects rendering (sustain pedal, reverb, chorus, delay, tremolo
  and phaser are left out); mono output only; polyphony; on note-off release only the oldest
  instance of the note (when a key is struck again, both notes ring on as in VirtualMIDISynth;
  otherwise a note-off ends both at once); interpolation;
  maximum rendering time; bit depth (8 bit equals "force 8-bit rendering"); disable asynchronous
  MIDI event processing (the notes of the song are then processed only at the start of each
  audio block, slightly less exact timing); output gain; Black MIDI mode.
- Effects: kind of reverb, reverb, chorus and delay (see below).
- Appearance: language; hide the activity display (voices and load in the status bar); snap
  windows to the screen edges while moving (holding Shift suspends it).
Not taken over: hardware mixing (since Windows Vista, Windows always mixes by itself, so the
switch would have no effect), number of devices, the MIDI client blacklist, the "device already
in use" message and starting at logon. "Reset to defaults" resets all tabs except the language.

Effects and reverb from the MIDI file
-------------------------------------
Kind of reverb: "Own reverb" is the previous, adjustable reverb. "MIDI reverb like
VirtualMIDISynth" sounds like the reverb and chorus of VirtualMIDISynth (measured: reverb time
about 2 seconds, onset after about 18 ms, highs above about 14 kHz damped; chorus 14 to 22 ms,
about 0.35 Hz); then only the reverb and chorus levels from 0 to 127 can be set (64 is the GS
default, like "reverb max level" and "chorus max level" in VirtualMIDISynth). If a MIDI file sets
its own level or reverb type via SysEx, that applies, unless "Override MIDI SysEx messages" is on.
In the settings, reverb, chorus and delay each have a checkbox to switch them on. The
controls of an effect only appear once it is switched on; likewise the minimum velocity
only when Black MIDI mode is switched on. Values that are switched off stay saved.
Many MIDI files define how the reverb should sound themselves (Roland GS: reverb type such
as room, hall or plate, reverb time, level, pre-filter; Yamaha XG: reverb type, reverb time,
level, also "no reverb"), and likewise the chorus (chorus type, level, rate, depth). MIDI
Studio adopts these settings with its own reverb as long as "Take reverb and chorus settings
from the MIDI file" is switched on (default). They act relative to your own values: the settings are the basic
sound, the file makes the room smaller, larger, quieter or louder. When jumping within a
song, exactly the settings up to the new position apply; for the next song your own basic
sound applies again.

Export (Ctrl+Shift+W)
---------------------
Renders one or any number of MIDI files with the SoundFonts into audio files: WAV (16 bit,
24 bit, 32 bit floating point), FLAC (16 or 24 bit, lossless compression) or MP3 (128 to
320 kbit/s), at 44.1, 48 or 96 kHz (MP3 at most 48 kHz). Files can be added one by one, as a
whole folder including subfolders, or as the complete playlist; several files are processed
at the same time. Files are saved next to the respective MIDI file or in a chosen folder;
existing files are kept ("Song (2).mp3") unless overwriting is switched on.
- Normalize: rendering is lossless first, then the loudest point is brought to −1 dB. This
  way nothing clips, not even with thousands of simultaneous notes. Without normalizing, the
  same limiter as in playback applies (except with 32 bit floating point).
- Channels: everything in one file, each MIDI channel as its own file ("Song - Kanal
  01.wav") for further editing, or both. When normalizing, all files of a song get the same
  factor; the single channels add up exactly to the full mix.
- Black MIDI mode can be switched on separately for the export.
The export runs in the background in a progress window; "Continue in the background" (or
Escape) hides it, Ctrl+Shift+W shows it again, "Cancel export" cancels without leaving
half-finished files behind. Playback continues undisturbed in the meantime.
The same sound settings apply as for playback (voices, effects, kind of reverb, gain,
interpolation, bit depth, mono and "release only the oldest instance"); the sample rate is chosen
in the export dialog itself.

Volume of the built-in synthesizer
----------------------------------
At 100 % output gain (settings) the built-in synthesizer is about as loud as
VirtualMIDISynth with the same SoundFonts. A limiter catches loud passages: it lowers the
volume gently just beforehand, so that nothing goes beyond −1 dB and nothing distorts.
Since 19 December 2026 the output is 5 dB quieter than before for this reason; if you want
it louder, set the output gain higher – the limiter still prevents clipping.

New versions
------------
"Check for New Version" in the Help menu asks GitHub for the latest version. If there is one, MIDI
Studio opens the download page in the browser if you agree; it downloads nothing itself. "Check for
New Version at Startup" is off by default; when it is on, a message appears only if there is
something new. All that is sent is an ordinary request with the name of the program.

Portable use
------------
If there is a file "portable.txt" (or already a "settings.json") next to MidiStudio.exe,
MIDI Studio saves its settings there. Otherwise they are in %APPDATA%\MidiStudio.
The portable ZIP file and the portable version from the setup already contain "portable.txt".

Command line
------------
MidiStudio.exe [files …]                 opens MIDI files, SoundFonts or .vmssf lists
MidiStudio.exe --render in.mid out.wav SoundFont …   renders without the interface
  The format follows the extension (.wav, .flac, .mp3). Additional options before the
  SoundFonts:
  --voices N  --rate 48000  --normalize  --black [minimum velocity]  --channels  --both

License: MIDI Studio is open source under the Apache License 2.0 (files LICENSE and NOTICE).
MP3 encoding uses LAME (GNU LGPL), FLAC is written with flacenc; the licenses of all libraries
used are in THIRD-PARTY-LICENSES.txt.
