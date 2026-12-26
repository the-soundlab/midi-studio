//! MIDI-Ein- und -Ausgänge von Windows (über midir/WinMM).

use midir::{Ignore, MidiInput, MidiInputConnection, MidiOutput, MidiOutputConnection};
use std::collections::HashMap;
use std::sync::Mutex;

const CLIENT: &str = "MIDI Studio";

pub fn output_ports() -> Vec<String> {
    let Ok(out) = MidiOutput::new(CLIENT) else { return Vec::new() };
    out.ports().iter().filter_map(|p| out.port_name(p).ok()).collect()
}

pub fn input_ports() -> Vec<String> {
    let Ok(inp) = MidiInput::new(CLIENT) else { return Vec::new() };
    inp.ports().iter().filter_map(|p| inp.port_name(p).ok()).collect()
}

/// Geöffnete MIDI-Ausgänge, von Player und Instrument gemeinsam genutzt
#[derive(Default)]
pub struct PortHub {
    conns: Mutex<HashMap<String, MidiOutputConnection>>,
}

impl PortHub {
    pub fn open(&self, name: &str) -> Result<(), String> {
        let mut c = self.conns.lock().unwrap_or_else(|e| e.into_inner());
        if c.contains_key(name) {
            return Ok(());
        }
        let out = MidiOutput::new(CLIENT).map_err(|e| e.to_string())?;
        let port = out
            .ports()
            .into_iter()
            .find(|p| out.port_name(p).ok().as_deref() == Some(name))
            .ok_or_else(|| tf!("MIDI-Ausgang „{}“ nicht gefunden", name))?;
        let conn = out.connect(&port, "MIDI Studio Ausgabe").map_err(|e| tf!("„{}“ kann nicht geöffnet werden: {}", name, e))?;
        c.insert(name.to_string(), conn);
        Ok(())
    }

    pub fn send(&self, name: &str, msg: &[u8]) {
        let mut c = self.conns.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(conn) = c.get_mut(name) {
            let _ = conn.send(msg);
        }
    }

    /// Schließt alle Ausgänge außer den genannten
    pub fn close_except(&self, keep: &[&str]) {
        let mut c = self.conns.lock().unwrap_or_else(|e| e.into_inner());
        let names: Vec<String> = c.keys().filter(|k| !keep.contains(&k.as_str())).cloned().collect();
        for n in names {
            if let Some(mut conn) = c.remove(&n) {
                for ch in 0..16u8 {
                    let _ = conn.send(&[0xB0 | ch, 64, 0]);
                    let _ = conn.send(&[0xB0 | ch, 123, 0]);
                }
                conn.close();
            }
        }
    }
}

pub struct InputConn {
    _conn: MidiInputConnection<()>,
    pub name: String,
}

/// Öffnet einen MIDI-Eingang; `cb` läuft im Thread des Treibers.
pub fn open_input(name: &str, mut cb: impl FnMut(&[u8]) + Send + 'static) -> Result<InputConn, String> {
    let mut inp = MidiInput::new(CLIENT).map_err(|e| e.to_string())?;
    // SysEx, Clock und Active Sensing werden nicht gebraucht
    inp.ignore(Ignore::All);
    let port = inp
        .ports()
        .into_iter()
        .find(|p| inp.port_name(p).ok().as_deref() == Some(name))
        .ok_or_else(|| tf!("MIDI-Eingang „{}“ nicht gefunden", name))?;
    let conn = inp
        .connect(&port, "MIDI Studio Eingang", move |_stamp, msg, _| cb(msg), ())
        .map_err(|e| tf!("„{}“ kann nicht geöffnet werden: {}", name, e))?;
    Ok(InputConn { _conn: conn, name: name.to_string() })
}
