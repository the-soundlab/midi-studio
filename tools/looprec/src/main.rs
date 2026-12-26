//! Testwerkzeug: nimmt die Windows-Ausgabe auf (WASAPI-Loopback) oder spielt einen Ton
//! direkt auf einem MIDI-Ausgang.
//!   looprec rec <aus.wav> <sekunden>
//!   looprec note <port-teil> <kanal 0-15> <programm> <taste> <anschlag> <sekunden>
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::sync::{Arc, Mutex};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    match a.get(1).map(|s| s.as_str()) {
        Some("rec") => rec(&a[2], a[3].parse().unwrap()),
        Some("note") => note(&a[2], a[3].parse().unwrap(), a[4].parse().unwrap(), a[5].parse().unwrap(), a[6].parse().unwrap(), a[7].parse().unwrap()),
        Some("lat") => latency(&a[2], a[3].parse().unwrap(), &a[4]),
        _ => eprintln!("looprec rec <aus.wav> <s> | looprec note <port> <ch> <prog> <key> <vel> <s> | looprec lat <port> <durchgänge> <aus.wav>"),
    }
}

fn rec(out: &str, secs: f64) {
    let host = cpal::default_host();
    let dev = host.default_output_device().expect("kein Ausgabegerät");
    let cfg = dev.default_output_config().expect("kein Format");
    let ch = cfg.channels() as usize;
    let sr = cfg.sample_rate().0;
    println!("Gerät: {} ({} Hz, {} Kanäle, {:?})", dev.name().unwrap_or_default(), sr, ch, cfg.sample_format());
    let buf: Arc<Mutex<Vec<f32>>> = Arc::new(Mutex::new(Vec::new()));
    let b = buf.clone();
    let stream = match cfg.sample_format() {
        cpal::SampleFormat::F32 => dev.build_input_stream(
            &cfg.clone().into(),
            move |d: &[f32], _| b.lock().unwrap().extend_from_slice(d),
            |e| eprintln!("Fehler: {e}"),
            None,
        ),
        f => panic!("Format {f:?} nicht unterstützt"),
    }
    .expect("Loopback-Aufnahme");
    stream.play().unwrap();
    let t0 = std::time::Instant::now();
    println!("START {:?}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs_f64());
    while t0.elapsed().as_secs_f64() < secs {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    drop(stream);
    let data = buf.lock().unwrap();
    let spec = hound::WavSpec { channels: ch as u16, sample_rate: sr, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
    let mut w = hound::WavWriter::create(out, spec).unwrap();
    for &s in data.iter() {
        w.write_sample(s).unwrap();
    }
    w.finalize().unwrap();
    println!("{} Frames aufgenommen", data.len() / ch);
}

/// Verzögerung eines MIDI-Ausgangs gegenüber dem eigenen Audiogerät: Je Durchgang ein Klick über
/// cpal (wie das Metronom von MIDI Studio, im nächsten Audioblock) und genau 0,5 s danach ein Ton
/// am MIDI-Ausgang; die Loopback-Aufnahme zeigt, wie viel später als 0,5 s der Ton erscheint.
fn latency(port: &str, trials: usize, wav: &str) {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};
    let host = cpal::default_host();
    let dev = host.default_output_device().expect("kein Ausgabegerät");
    let cfg = dev.default_output_config().expect("kein Format");
    let ch = cfg.channels() as usize;
    let sr = cfg.sample_rate().0 as f32;
    println!("Gerät: {} ({} Hz)", dev.name().unwrap_or_default(), sr);
    let click = Arc::new(AtomicBool::new(false));
    let c2 = click.clone();
    let mut left = 0usize;
    let mut phase = 0f32;
    let total = (sr * 0.02) as usize;
    let out = dev
        .build_output_stream(
            &cfg.clone().into(),
            move |d: &mut [f32], _| {
                if c2.swap(false, Ordering::AcqRel) {
                    (left, phase) = (total, 0.0);
                }
                for frame in d.chunks_mut(ch) {
                    let v = if left > 0 {
                        left -= 1;
                        phase += std::f32::consts::TAU * 3000.0 / sr;
                        phase.sin() * 0.2 * (left as f32 / total as f32)
                    } else {
                        0.0
                    };
                    frame.iter_mut().for_each(|s| *s = v);
                }
            },
            |e| eprintln!("Fehler: {e}"),
            None,
        )
        .expect("Ausgabe");
    let buf: Arc<Mutex<Vec<f32>>> = Arc::new(Mutex::new(Vec::new()));
    let b = buf.clone();
    let inp = dev
        .build_input_stream(&cfg.clone().into(), move |d: &[f32], _| b.lock().unwrap().extend(d.chunks(ch).map(|f| f.iter().sum::<f32>())), |e| eprintln!("Fehler: {e}"), None)
        .expect("Loopback-Aufnahme");
    out.play().unwrap();
    inp.play().unwrap();
    let mo = midir::MidiOutput::new("looprec").unwrap();
    let p = mo.ports().into_iter().find(|p| mo.port_name(p).unwrap_or_default().contains(port)).expect("Port nicht gefunden");
    println!("Port: {}", mo.port_name(&p).unwrap_or_default());
    let mut c = mo.connect(&p, "looprec").unwrap();
    c.send(&[0xC0, 0]).unwrap();
    std::thread::sleep(Duration::from_millis(800));
    for _ in 0..trials {
        click.store(true, Ordering::Release);
        let t = Instant::now();
        while t.elapsed() < Duration::from_millis(500) {
            std::hint::spin_loop();
        }
        c.send(&[0x90, 72, 80]).unwrap();
        std::thread::sleep(Duration::from_millis(150));
        c.send(&[0x80, 72, 0]).unwrap();
        std::thread::sleep(Duration::from_millis(1350));
    }
    std::thread::sleep(Duration::from_millis(500));
    drop(inp);
    drop(out);
    let data = buf.lock().unwrap().clone();
    let spec = hound::WavSpec { channels: 1, sample_rate: sr as u32, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
    let mut w = hound::WavWriter::create(wav, spec).unwrap();
    for &s in &data {
        w.write_sample(s).unwrap();
    }
    w.finalize().unwrap();
    // Einsätze: erster Wert über der Schwelle nach mindestens 0,2 s Ruhe
    let peak = data.iter().fold(0f32, |m, v| m.max(v.abs()));
    let thr = peak * 0.05;
    let quiet = (sr * 0.2) as usize;
    let mut onsets = Vec::new();
    let mut calm = quiet;
    for (i, v) in data.iter().enumerate() {
        if v.abs() > thr {
            if calm >= quiet {
                onsets.push(i as f32 / sr);
            }
            calm = 0;
        } else {
            calm += 1;
        }
    }
    println!("Spitze {peak:.3}, Einsätze (s): {:?}", onsets.iter().map(|o| (o * 1000.0).round() / 1000.0).collect::<Vec<_>>());
    let diffs: Vec<f32> = onsets.chunks(2).filter(|p| p.len() == 2).map(|p| (p[1] - p[0] - 0.5) * 1000.0).collect();
    println!("MIDI-Ausgang später als der eigene Klick (ms): {:?}", diffs.iter().map(|d| d.round()).collect::<Vec<_>>());
}

fn note(port: &str, ch: u8, prog: u8, key: u8, vel: u8, secs: f64) {
    let out = midir::MidiOutput::new("looprec").unwrap();
    let p = out.ports().into_iter().find(|p| out.port_name(p).unwrap_or_default().contains(port)).expect("Port nicht gefunden");
    println!("Port: {}", out.port_name(&p).unwrap_or_default());
    let mut c = out.connect(&p, "looprec").unwrap();
    c.send(&[0xC0 | ch, prog]).unwrap();
    for k in [key, key + 4, key + 7] {
        c.send(&[0x90 | ch, k, vel]).unwrap();
    }
    std::thread::sleep(std::time::Duration::from_secs_f64(secs));
    for k in [key, key + 4, key + 7] {
        c.send(&[0x80 | ch, k, 0]).unwrap();
    }
    std::thread::sleep(std::time::Duration::from_millis(300));
}
