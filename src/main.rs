#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[macro_use]
mod i18n;
mod a11y;
mod archive;
mod arrange;
mod audio;
mod backup;
mod engine;
mod export;
mod gm;
mod ipc;
mod keyboard;
mod knobs;
mod limiter;
mod loudness;
mod midifile;
mod midiio;
mod playlist;
mod playtree;
mod practice;
mod recorder;
mod scan;
mod sequencer;
mod settings;
mod synth;
#[cfg(test)]
mod testutil;
mod ui;
mod update;
mod vmssf;

use std::path::{Path, PathBuf};
use std::sync::Arc;

fn main() {
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();

    // MidiStudio --render eingabe.mid ausgabe.(wav|flac|mp3) [Optionen] soundfont1 [soundfont2 …]
    // Optionen: --voices N, --black [Mindestanschlag], --normalize, --channels, --both, --rate N,
    //           --interp 0..4 (keine, linear, kubisch, Sinc 8, Sinc 16), --bits N (Lo-Fi)
    if args.first().is_some_and(|a| a.as_os_str() == "--render") && args.len() >= 4 {
        let report_path = args[2].with_extension("txt");
        let code = match render_cli(&args[1], &args[2], &args[3..]) {
            Ok(report) => {
                let _ = std::fs::write(&report_path, report);
                0
            }
            Err(e) => {
                let _ = std::fs::write(&report_path, format!("FEHLER: {e}\n"));
                1
            }
        };
        std::process::exit(code);
    }

    // Läuft MIDI Studio schon, übernimmt das offene Fenster die Dateien.
    if !args.is_empty() && ipc::try_forward(&args) {
        return;
    }
    ui::run(args);
}

/// Rendert eine MIDI-Datei offline (Prüfung und Export ohne Oberfläche).
fn render_cli(input: &Path, output: &Path, rest: &[PathBuf]) -> Result<String, String> {
    use export::{ExportOptions, Format, Job, RenderOptions, Source, Split};
    use synth::fontset::{FontSet, SoundFontEntry};
    let mut opts = ExportOptions {
        format: Format::from_path(output),
        sample_rate: 44100,
        normalize: false,
        split: Split::Mix,
        overwrite: true,
        render: RenderOptions::default(),
    };
    let mut fonts: Vec<(PathBuf, u32)> = Vec::new();
    let mut font_volume = 100;
    let mut it = rest.iter().peekable();
    let number = |p: Option<&&PathBuf>| p.and_then(|n| n.to_str()).and_then(|n| n.parse::<u32>().ok());
    while let Some(a) = it.next() {
        match a.to_str().unwrap_or("") {
            "--voices" => {
                if let Some(n) = number(it.peek()) {
                    opts.render.voices = n as usize;
                    it.next();
                }
            }
            // 0 keine, 1 linear, 2 kubisch, 3 Sinc 8, 4 Sinc 16
            "--interp" => {
                if let Some(n) = number(it.peek()) {
                    opts.render.interp = n.min(4) as u8;
                    it.next();
                }
            }
            // Black-MIDI-Modus: Abtastrate des Synthesizers
            "--black-rate" => {
                if let Some(n) = number(it.peek()) {
                    opts.render.black_rate = n.clamp(8000, 48000);
                    it.next();
                }
            }
            "--bits" => {
                if let Some(n) = number(it.peek()) {
                    opts.render.bits = n.min(24) as u8;
                    it.next();
                }
            }
            "--rate" => {
                if let Some(n) = number(it.peek()) {
                    opts.sample_rate = n;
                    it.next();
                }
            }
            // Prüfhilfe: Hall „Raum,Dämpfung,Breite,Pegel“ und Chorus „Pegel,Geschwindigkeit,Tiefe“
            // als Kommazahlen, ohne Hall-Angaben aus der Datei
            "--reverb" | "--chorus" => {
                let v: Vec<f32> = it.peek().and_then(|p| p.to_str()).unwrap_or("").split(',').filter_map(|x| x.parse().ok()).collect();
                let f = &mut opts.render.fx;
                match (a.to_str(), v.as_slice()) {
                    (Some("--reverb"), &[room, damp, width, level]) => {
                        (f.reverb_room, f.reverb_damp, f.reverb_width, f.reverb_level) = (room, damp, width, level);
                        f.reverb_from_file = false;
                    }
                    (Some("--chorus"), &[level, rate, depth]) => (f.chorus_level, f.chorus_rate, f.chorus_depth_ms) = (level, rate, depth),
                    _ => return Err(format!("{} braucht Zahlen mit Komma getrennt", a.display())),
                }
                it.next();
            }
            // MIDI-Hall wie VirtualMIDISynth: „Hallpegel,Choruspegel“ (je 0..127)
            "--midi-fx" => {
                let v: Vec<u8> = it.peek().and_then(|p| p.to_str()).unwrap_or("").split(',').filter_map(|x| x.parse().ok()).collect();
                let [rev, cho] = v[..] else { return Err("--midi-fx braucht zwei Zahlen mit Komma getrennt".into()) };
                let f = &mut opts.render.fx;
                (f.reverb_mode, f.midi_reverb, f.midi_chorus) = (synth::effects::REVERB_MIDI, rev.min(127), cho.min(127));
                (f.reverb_level, f.chorus_level) = (1.0, 1.0);
                it.next();
            }
            "--sysex-override" => opts.render.fx.sysex_override = true,
            "--mono" => opts.render.mono = true,
            "--note-off-oldest" => opts.render.note_off_oldest = true,
            "--midi-fx-off" => opts.render.fx.midi_fx_off = true,
            "--black" => {
                opts.render.black = Some(10);
                if let Some(n) = number(it.peek()) {
                    opts.render.black = Some(n.clamp(1, 127) as u8);
                    it.next();
                }
            }
            // 32 Bit Gleitkomma statt 16 Bit (für Messungen ohne Dither-Rauschen)
            "--float" => opts.format = Format::WavFloat,
            // Ohne Hall, Chorus und Delay
            "--dry" => {
                opts.render.fx.reverb_level = 0.0;
                opts.render.fx.chorus_level = 0.0;
                opts.render.fx.delay_level = 0.0;
            }
            // Lautstärke in Prozent für die nächste SoundFont (wie „volume“ in der Liste)
            "--vol" => {
                if let Some(n) = number(it.peek()) {
                    font_volume = n.min(400);
                    it.next();
                }
            }
            "--normalize" => opts.normalize = true,
            "--channels" => opts.split = Split::Channels,
            "--both" => opts.split = Split::Both,
            _ => fonts.push((a.clone(), std::mem::replace(&mut font_volume, 100))),
        }
    }

    let t0 = std::time::Instant::now();
    let entries: Vec<SoundFontEntry> = fonts
        .iter()
        .map(|(p, v)| {
            let mut e = SoundFontEntry::new(p.clone());
            e.volume = *v;
            e
        })
        .collect();
    let set = FontSet::load(&entries, |_, _, _| {});
    let mut report = String::new();
    for (slot, e) in &set.errors {
        report += &format!("SoundFont {} Fehler: {e}\n", slot + 1);
    }
    for f in &set.fonts {
        report += &format!("SoundFont „{}“: {} Presets, Bänke {:?}\n", f.name, f.presets.len(), {
            let mut b: Vec<u16> = f.index.keys().map(|k| k.0).collect();
            b.sort_unstable();
            b.dedup();
            b
        });
    }
    report += &format!("Laden: {:.2} s\n", t0.elapsed().as_secs_f64());
    let song = midifile::Song::load(input)?;
    let tl = Arc::new(midifile::Timeline::build(&song));
    report += &format!("Datei: {} – {} Spuren, {:.1} s, {} Ereignisse\n", song.kind, song.tracks.len(), tl.duration, tl.events.len());
    let job = Job {
        source: Source::Timeline(tl),
        stem: output.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "Export".into()),
        out_dir: output.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| PathBuf::from(".")),
    };
    let out = export::export_one(&job, &Arc::new(set), &opts, &mut |_| true)?;
    report += &out.report;
    Ok(report)
}
