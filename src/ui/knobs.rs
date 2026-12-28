//! MIDI-Regler zuweisen (Strg+Umschalt+M): Drehknöpfe, Fader und Tasten eines MIDI-Keyboards
//! steuern Funktionen von MIDI Studio. Strg+Umschalt+L lernt direkt für den Regler mit Fokus.

use super::dialogs::{button_row, dialog, finish, Form};
use super::instrument::{fx_text, FX};
use super::*;
use crate::knobs::{Knob, MAX_CC, ROUTER};
use std::cell::Cell;

/// So lange wartet das Lernen auf einen Drehknopf
const LEARN_TIME: Duration = Duration::from_secs(15);
/// Steht ein Drehknopf so lange still, wird sein Wert angesagt
const SAY_AFTER: Duration = Duration::from_millis(450);

/// Zustand der Drehknöpfe in der Oberfläche
#[derive(Default)]
pub struct State {
    /// Letzte Stellung je (Kanal, Nummer)
    last: std::collections::HashMap<(u8, u8), u8>,
    /// Neue Stellungen seit dem letzten Zeitgeber, je Regler nur die jüngste
    moved: Vec<(u8, u8, u8)>,
    /// Direktes Lernen: für welche Funktion, seit wann
    learn: Option<(String, Instant)>,
    /// Wert, der noch angesagt werden soll
    say: Option<(String, Instant)>,
}

/// Beschriftung ohne Zugriffstaste und Doppelpunkt
fn clean(label: &'static str) -> String {
    t(label).replace('&', "").trim_end_matches(':').to_string()
}

const COMMANDS: [(&str, &str, i32); 5] = [
    ("play", tl!("Abspielen oder Pause"), ID_PLAY_PAUSE),
    ("stop", tl!("Stopp"), ID_STOP),
    ("next", tl!("Nächste Datei"), ID_NEXT),
    ("prev", tl!("Vorherige Datei"), ID_PREV),
    ("record", tl!("Aufnahme starten oder beenden"), ID_REC_TOGGLE),
];

/// Bereiche mit ihren Funktionen: (Schlüssel, Beschriftung)
type Group = (&'static str, Vec<(String, String)>);

fn groups() -> Vec<Group> {
    let own = |v: &[(&str, &'static str)]| v.iter().map(|&(k, l)| (k.to_string(), t(l).to_string())).collect::<Vec<_>>();
    let mut inst = own(&[("velocity", tl!("Anschlag"))]);
    inst.extend(FX.iter().map(|f| (format!("fx:{}", f.cc), clean(f.label))));
    vec![
        (t("Player"), own(&[("volume", tl!("Lautstärke")), ("tempo", tl!("Tempo")), ("transpose", tl!("Transponierung"))])),
        (t("Instrument"), inst),
        (t("Effekte"), own(&[("reverb", tl!("Hall")), ("chorus", tl!("Chorus")), ("delay", tl!("Delay"))])),
        (t("Kanalmixer"), (0..16).map(|c| (format!("mixer:{c}"), tf!("Kanal {}", c + 1))).collect()),
        (t("Befehle"), COMMANDS.iter().map(|&(k, l, _)| (k.to_string(), t(l).to_string())).collect()),
    ]
}

/// „Instrument, Hall (CC 91)“; unbekannte Schlüssel (aus einer neueren Fassung) bleiben, wie sie sind
fn label_of(key: &str) -> String {
    groups()
        .into_iter()
        .find_map(|(g, items)| items.into_iter().find(|i| i.0 == key).map(|i| format!("{g}, {}", i.1)))
        .unwrap_or_else(|| key.to_string())
}

fn line(k: &Knob) -> String {
    let text = tf!("Regler {} auf Kanal {}: {}", k.cc, k.channel + 1, label_of(&k.key));
    if (k.lo, k.hi) == (0, 100) {
        text
    } else {
        format!("{text}, {}", tf!("Bereich {} bis {} Prozent", k.lo, k.hi))
    }
}

impl App {
    fn set_knobs(&mut self, f: impl FnOnce(&mut Vec<Knob>)) {
        f(&mut self.s.knobs);
        ROUTER.set(&self.s.knobs);
        self.mark_settings();
    }

    /// Vom MIDI-Eingang: ein zugeordneter Regler wurde bewegt
    pub(super) fn knob_moved(&mut self, ch: u8, cc: u8, v: u8) {
        let before = self.knob.last.insert((ch, cc), v).unwrap_or(0);
        // Befehle sofort, damit auch ein kurzer Tastendruck zählt
        let ids: Vec<i32> = self
            .s
            .knobs
            .iter()
            .filter(|k| (k.channel, k.cc) == (ch, cc) && k.pressed(before, v))
            .filter_map(|k| COMMANDS.iter().find(|c| c.0 == k.key).map(|c| c.2))
            .collect();
        for id in ids {
            self.command(id);
        }
        self.knob.moved.retain(|m| (m.0, m.1) != (ch, cc));
        self.knob.moved.push((ch, cc, v));
    }

    /// Aus dem Zeitgeber: neue Stellungen anwenden, Werte ansagen, Lernen abschließen
    pub(super) fn knob_tick(&mut self) {
        for (ch, cc, v) in std::mem::take(&mut self.knob.moved) {
            let hits: Vec<Knob> = self.s.knobs.iter().filter(|k| (k.channel, k.cc) == (ch, cc)).cloned().collect();
            for k in hits {
                if let Some(value) = self.knob_apply(&k, v) {
                    self.knob.say = Some((format!("{} {value}", short(&k.key)), Instant::now()));
                }
            }
        }
        if self.knob.say.as_ref().is_some_and(|s| s.1.elapsed() >= SAY_AFTER) {
            if let Some((text, _)) = self.knob.say.take() {
                self.message(&text, true);
            }
        }
        let Some((key, since)) = &self.knob.learn else { return };
        if let Some((ch, cc)) = ROUTER.learned() {
            let key = key.clone();
            self.knob.learn = None;
            let label = label_of(&key);
            self.set_knobs(|v| {
                v.retain(|k| (k.channel, k.cc) != (ch, cc));
                v.push(Knob { channel: ch, cc, key, ..Default::default() });
            });
            self.message(&tf!("Regler {} auf Kanal {} steuert jetzt: {}", cc, ch + 1, label), true);
        } else if since.elapsed() >= LEARN_TIME {
            self.knob.learn = None;
            ROUTER.arm(false);
            self.message(t("Lernen abgebrochen: kein Drehknopf bewegt."), true);
        }
    }

    /// Stellt die Funktion und liefert den neuen Wert als Text (Befehle: `None`)
    fn knob_apply(&mut self, k: &Knob, v: u8) -> Option<String> {
        let key = k.key.as_str();
        Some(match key {
            "volume" => {
                let n = k.scale(v, 0, 100);
                self.set_volume_pct(n, false);
                tf!("{} Prozent", n)
            }
            "tempo" => {
                let n = k.scale(v, 25, 200);
                self.set_speed(n);
                self.pw.tempo.set_value(n);
                tf!("{} Prozent", n)
            }
            "transpose" => {
                let n = k.scale(v, -12, 12);
                self.set_transpose(n);
                self.pw.transpose.set_value(n);
                tf!("{} Halbtöne", n)
            }
            "velocity" => {
                let n = k.scale(v, 1, 127);
                self.set_velocity(n, false);
                n.to_string()
            }
            "reverb" | "chorus" | "delay" => {
                let n = k.scale(v, 0, 200) as u32;
                let o = &mut self.s.synth;
                let (level, on) = match key {
                    "reverb" => (&mut o.reverb_level, &mut o.reverb_on),
                    "chorus" => (&mut o.chorus_level, &mut o.chorus_on),
                    _ => (&mut o.delay_level, &mut o.delay_on),
                };
                // Wer am Effekt dreht, will ihn hören, auch wenn er im Menü aus war
                (*level, *on) = (n, *on || n > 0);
                lock(&self.shared).set_fx(&self.s.synth);
                self.mark_settings();
                self.sync_menus();
                tf!("{} Prozent", n)
            }
            _ => match key.split_once(':') {
                Some(("fx", cc)) => {
                    let i = FX.iter().position(|f| f.cc.to_string() == cc)?;
                    let n = k.scale(v, FX[i].min, FX[i].max);
                    self.set_fx(i, n);
                    if let Some(s) = self.fx.get(i) {
                        s.set_value(n);
                    }
                    fx_text(&FX[i], n)
                }
                Some(("mixer", c)) => {
                    let c = c.parse::<usize>().ok().filter(|&c| c < 16)?;
                    let n = k.scale(v, 0, 100) as u8;
                    self.set_mix(|m| (m.level[c], m.on) = (n, true));
                    tf!("{} Prozent", n)
                }
                _ => return None,
            },
        })
    }

    /// Funktion des Reglers, auf dem gerade der Fokus liegt
    fn focused_key(&self) -> Option<String> {
        if self.pw.vol.has_focus() {
            Some("volume".into())
        } else if self.pw.tempo.has_focus() {
            Some("tempo".into())
        } else if self.pw.transpose.has_focus() {
            Some("transpose".into())
        } else if self.iw.velocity.has_focus() {
            Some("velocity".into())
        } else {
            let i = self.fx.iter().position(|s| s.has_focus())?;
            Some(format!("fx:{}", FX.get(i)?.cc))
        }
    }

    /// Strg+Umschalt+L
    pub(super) fn learn_focused(&mut self) {
        let Some(key) = self.focused_key() else {
            self.message(t("Zuerst zu einem Regler gehen, zum Beispiel zur Lautstärke im Player oder zu einem Effektregler des Instruments. Alles andere mit Strg+Umschalt+M zuweisen."), true);
            return;
        };
        if self.midi_in.is_none() {
            self.message(t("Kein MIDI-Eingang verbunden. Der Eingang wird im Reiter Instrument gewählt."), true);
            return;
        }
        let text = tf!("{}: Jetzt den Drehknopf am Keyboard bewegen.", label_of(&key));
        self.knob.learn = Some((key, Instant::now()));
        ROUTER.arm(true);
        self.message(&text, true);
    }
}

/// Name einer Funktion ohne ihren Bereich, für die Ansage beim Drehen
fn short(key: &str) -> String {
    groups().into_iter().flat_map(|g| g.1).find(|i| i.0 == key).map_or_else(|| key.to_string(), |i| i.1)
}

/// Formular für eine Zuordnung: Bereich, Funktion, Kanal, Nummer (oder lernen), Reglerweg
fn knob_form(rc: &AppRc, parent: &Dialog, start: Knob) -> Option<Knob> {
    let groups = Rc::new(groups());
    let f = Form::new(parent, t("MIDI-Regler"));
    let find = |key: &str| groups.iter().enumerate().find_map(|(g, x)| Some((g, x.1.iter().position(|i| i.0 == key)?)));
    let (g0, i0) = find(&start.key).unwrap_or((0, 0));
    let names = |g: usize| groups[g].1.iter().map(|i| i.1.clone()).collect::<Vec<_>>();
    f.label(t("&Bereich:"));
    let area = Choice::builder(&f.dlg).with_choices(groups.iter().map(|g| g.0.to_string()).collect()).build();
    area.set_selection(g0 as u32);
    f.field(&area);
    f.label(t("&Funktion:"));
    let func = Choice::builder(&f.dlg).with_choices(names(g0)).build();
    func.set_selection(i0 as u32);
    f.field(&func);
    {
        let groups = groups.clone();
        area.on_selection_changed(move |_| {
            func.clear();
            for i in &groups[area.get_selection().unwrap_or(0) as usize].1 {
                func.append(&i.1);
            }
            func.set_selection(0);
        });
    }
    let ch = f.spin(t("MIDI-&Kanal:"), 1, 16, start.channel as i32 + 1);
    let cc = f.spin(t("&Nummer des Reglers:"), 0, MAX_CC as i32, start.cc as i32);
    f.label("");
    let learn = Button::builder(&f.dlg).with_label(t("&Lernen: danach den Drehknopf bewegen")).build();
    f.field(&learn);
    let lo = f.spin(t("&Anfang des Reglerwegs in Prozent:"), 0, 100, start.lo as i32);
    let hi = f.spin(t("&Ende des Reglerwegs in Prozent (kleiner als der Anfang: umgekehrt):"), 0, 100, start.hi as i32);

    let waiting: Rc<Cell<Option<Instant>>> = Rc::default();
    let dlg = f.dlg;
    {
        let (h, waiting) = (rc.clone(), waiting.clone());
        learn.on_click(move |_| {
            if h.try_borrow().is_ok_and(|a| a.midi_in.is_none()) {
                super::dialogs::announce_in(&dlg, t("Kein MIDI-Eingang verbunden. Der Eingang wird im Reiter Instrument gewählt."));
                return;
            }
            ROUTER.arm(true);
            waiting.set(Some(Instant::now()));
            super::dialogs::announce_in(&dlg, t("Jetzt den Drehknopf bewegen."));
        });
    }
    let timer = Timer::new(&f.dlg);
    {
        let waiting = waiting.clone();
        timer.on_tick(move |_| {
            let Some(since) = waiting.get() else { return };
            if let Some((c, n)) = ROUTER.learned() {
                waiting.set(None);
                ch.set_value(c as i32 + 1);
                cc.set_value(n as i32);
                super::dialogs::announce_in(&dlg, &tf!("Gelernt: Regler {} auf Kanal {}.", n, c + 1));
            } else if since.elapsed() >= LEARN_TIME {
                waiting.set(None);
                ROUTER.arm(false);
                super::dialogs::announce_in(&dlg, t("Lernen abgebrochen: kein Drehknopf bewegt."));
            }
        });
    }
    timer.start(50, false);
    let ok = f.run(None, &[], "OK", &area);
    timer.stop();
    if waiting.get().is_some() {
        ROUTER.arm(false);
    }
    let key = groups[area.get_selection().unwrap_or(0) as usize].1.get(func.get_selection().unwrap_or(0) as usize).map(|i| i.0.clone());
    let knob = key.map(|key| Knob {
        channel: (ch.value() - 1).clamp(0, 15) as u8,
        cc: cc.value().clamp(0, MAX_CC as i32) as u8,
        key,
        lo: lo.value() as u32,
        hi: hi.value() as u32,
    });
    f.dlg.destroy();
    knob.filter(|_| ok)
}

pub(super) fn knobs_dialog(rc: &AppRc, frame: Frame) {
    let dlg = dialog(&frame, t("MIDI-Regler zuweisen"));
    let dip = |v: i32| dlg.from_dip_int(v);
    let hint = StaticText::builder(&dlg)
        .with_label(t("Drehknöpfe, Fader und Tasten eines MIDI-Keyboards steuern MIDI Studio. Ein zugewiesener Regler wirkt nur noch auf seine Funktion. Schneller geht es mit Strg+Umschalt+L: zu einem Regler gehen, die Tasten drücken und den Drehknopf bewegen."))
        .build();
    hint.wrap(dip(520));
    let label = StaticText::builder(&dlg).with_label(t("&Zuordnungen:")).build();
    let list = ListBox::builder(&dlg).build();
    list.set_min_size(Size::new(dip(520), dip(200)));
    let mk = |l: &str| Button::builder(&dlg).with_label(l).build();
    let (b_new, b_edit, b_del) = (mk(t("&Neu …")), mk(t("&Bearbeiten …")), mk(t("&Löschen")));
    let root = BoxSizer::builder(Orientation::Vertical).build();
    root.add(&hint, 0, SizerFlag::Expand | SizerFlag::All, dip(10));
    root.add(&label, 0, SizerFlag::Left | SizerFlag::Right, dip(10));
    root.add(&list, 1, SizerFlag::Expand | SizerFlag::All, dip(10));
    let br = BoxSizer::builder(Orientation::Horizontal).build();
    for b in [b_new, b_edit, b_del] {
        br.add(&b, 0, SizerFlag::Right, dip(6));
    }
    root.add_sizer(&br, 0, SizerFlag::Left | SizerFlag::Right | SizerFlag::Bottom, dip(10));
    root.add_sizer(&button_row(dlg, None, t("&Schließen")), 0, SizerFlag::Expand | SizerFlag::Left | SizerFlag::Right | SizerFlag::Bottom, dip(10));
    finish(dlg, root);

    let fill: Rc<dyn Fn(usize)> = {
        let h = rc.clone();
        Rc::new(move |sel: usize| {
            let lines: Vec<String> = h.try_borrow().map(|a| a.s.knobs.iter().map(line).collect()).unwrap_or_default();
            list.clear();
            for l in &lines {
                list.append(l);
            }
            if !lines.is_empty() {
                list.set_selection(sel.min(lines.len() - 1) as u32, true);
            }
        })
    };
    fill(0);
    // Neu oder ändern: dieselbe Zuordnung gibt es danach nur einmal
    let edit: Rc<dyn Fn(Option<usize>)> = {
        let (h, fill) = (rc.clone(), fill.clone());
        Rc::new(move |at: Option<usize>| {
            let start = h.try_borrow().ok().and_then(|a| a.s.knobs.get(at?).cloned());
            if at.is_some() && start.is_none() {
                return;
            }
            if let Some(k) = knob_form(&h, &dlg, start.unwrap_or_default()) {
                let mut sel = 0;
                with(&h, |a| {
                    a.set_knobs(|v| {
                        if let Some(i) = at.filter(|&i| i < v.len()) {
                            v.remove(i);
                        }
                        v.retain(|x| (x.channel, x.cc, &x.key) != (k.channel, k.cc, &k.key));
                        sel = at.unwrap_or(v.len()).min(v.len());
                        v.insert(sel, k);
                    });
                });
                fill(sel);
            }
            list.set_focus();
        })
    };
    let selected = move || list.get_selection().map(|i| i as usize);
    {
        let edit = edit.clone();
        b_new.on_click(move |_| edit(None));
    }
    {
        let edit = edit.clone();
        b_edit.on_click(move |_| {
            if let Some(i) = selected() {
                edit(Some(i));
            }
        });
    }
    {
        let (h, fill) = (rc.clone(), fill.clone());
        b_del.on_click(move |_| {
            let Some(i) = selected() else { return };
            with(&h, |a| {
                a.set_knobs(|v| {
                    if i < v.len() {
                        v.remove(i);
                    }
                })
            });
            fill(i);
            super::dialogs::announce_in(&dlg, t("Zuordnung gelöscht"));
            list.set_focus();
        });
    }
    if list.get_count() == 0 {
        b_new.set_focus();
    } else {
        list.set_focus();
    }
    dlg.show_modal();
    dlg.destroy();
}
