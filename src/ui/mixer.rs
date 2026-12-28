//! Kanalmixer des Players: Kanäle stumm, solo oder leiser. Die Datei bleibt unverändert.

use super::*;
use crate::engine::ChannelMix;
use crate::gm;

/// Zeile der Kanalliste: Kanal (0..15), Instrument, Spuren
type Row = (u8, String, String);

const C_MUTE: i32 = 6301;
const C_SOLO: i32 = 6302;
const C_RESET: i32 = 6303;
const C_UP: i32 = 6304;
const C_DOWN: i32 = 6305;

impl App {
    /// Mixer ändern: Wiedergabe, Einstellungen, Menü und Schalter im Player folgen
    pub(super) fn set_mix(&mut self, f: impl FnOnce(&mut ChannelMix)) {
        f(&mut self.s.mix);
        let ports = self.ports.clone();
        lock(&self.shared).set_mix(self.s.mix.clone(), &ports);
        self.mark_settings();
        self.sync_mixer();
    }

    pub(super) fn sync_mixer(&self) {
        self.m.mixer.check(self.s.mix.on);
        if self.pw.mixer.is_checked() != self.s.mix.on {
            self.pw.mixer.set_value(self.s.mix.on);
        }
    }

    /// Schalter im Menü: An oder aus, mit dem, was der Mixer gerade verändert
    pub(super) fn toggle_mixer(&mut self) {
        self.set_mix(|m| m.on = !m.on);
        let text = match (self.s.mix.on, mix_text(&self.s.mix)) {
            (false, _) => t("Kanalmixer aus").to_string(),
            (true, s) if s.is_empty() => t("Kanalmixer an, alle Kanäle unverändert").to_string(),
            (true, s) => tf!("Kanalmixer an: {}", s),
        };
        self.message(&text, true);
    }

    /// Zusatz für „Was läuft gerade?“
    pub(super) fn mixer_info(&self) -> String {
        match mix_text(&self.s.mix) {
            s if self.s.mix.on && !s.is_empty() => format!(" {}", tf!("Kanalmixer: {}.", s)),
            _ => String::new(),
        }
    }

    /// Kanäle, auf denen das geladene Lied Noten hat; ohne Lied alle 16
    fn mixer_rows(&self) -> Vec<Row> {
        let (Some(song), Some(tl)) = (&self.song, &self.timeline) else {
            return (0..16).map(|c| (c, String::new(), String::new())).collect();
        };
        let stats: Vec<_> = (0..song.tracks.len()).map(|i| song.track_stats(i)).collect();
        (0..16u8)
            .filter_map(|c| {
                let tick = stats.iter().filter_map(|s| s.first_note(c)).min()?;
                let p = tl.parts.at(c, tick);
                let mut names: Vec<&str> = Vec::new();
                for s in stats.iter().filter(|s| s.first_note(c).is_some() && !s.name.is_empty()) {
                    if !names.contains(&s.name.as_str()) {
                        names.push(&s.name);
                    }
                }
                Some((c, gm::label(p.program, p.drum), names.join(", ")))
            })
            .collect()
    }
}

/// Zustand eines Kanals für die Liste
fn state_text(m: &ChannelMix, c: usize) -> &'static str {
    match (m.solo[c], m.mute[c]) {
        (true, _) => t("solo"),
        (_, true) => t("stumm"),
        _ if !m.audible(c) => t("aus wegen Solo"),
        _ => "",
    }
}

/// Was der Mixer verändert, zum Beispiel „Kanal 2 stumm, Kanal 5 40 Prozent“
fn mix_text(m: &ChannelMix) -> String {
    let mut parts = Vec::new();
    for c in 0..16 {
        if m.solo[c] {
            parts.push(tf!("Kanal {} solo", c + 1));
        } else if m.mute[c] {
            parts.push(tf!("Kanal {} stumm", c + 1));
        }
        if m.level[c] < 100 {
            parts.push(tf!("Kanal {} {} Prozent", c + 1, m.level[c]));
        }
    }
    parts.join(", ")
}

pub(super) fn mixer_dialog(rc: &AppRc, frame: Frame) {
    let Ok((rows, mix)) = rc.try_borrow().map(|a| (a.mixer_rows(), a.s.mix.clone())) else { return };
    if rows.is_empty() {
        with(rc, |a| a.message(t("Diese Datei hat keine Noten."), true));
        return;
    }
    let dlg = Dialog::builder(&frame, t("Kanalmixer")).build();
    let dip = |v: i32| dlg.from_dip_int(v);
    let root = BoxSizer::builder(Orientation::Vertical).build();
    let on = CheckBox::builder(&dlg).with_label(t("Kanalmi&xer an")).with_value(mix.on).build();
    root.add(&on, 0, SizerFlag::Left | SizerFlag::Right | SizerFlag::Top, dip(10));
    let label = StaticText::builder(&dlg).with_label(t("&Kanäle (M stumm, S solo, Plus lauter, Minus leiser, Leertaste Pause):")).build();
    root.add(&label, 0, SizerFlag::Left | SizerFlag::Right | SizerFlag::Top, dip(10));
    let list = ListCtrl::builder(&dlg).with_style(ListCtrlStyle::Report | ListCtrlStyle::SingleSel).build();
    list.set_accessibility_label(t("Kanäle"));
    list.set_min_size(Size::new(dip(620), dip(300)));
    for (i, (name, width)) in [(t("Kanal"), 70), (t("Lautstärke"), 90), (t("Zustand"), 110), (t("Instrument"), 180), (t("Spur"), 160)].into_iter().enumerate() {
        list.insert_column(i as i64, name, ListColumnFormat::Left, dip(width));
    }
    root.add(&list, 1, SizerFlag::Expand | SizerFlag::All, dip(10));

    let vrow = BoxSizer::builder(Orientation::Horizontal).build();
    let vlabel = StaticText::builder(&dlg).with_label(t("&Lautstärke des Kanals:")).build();
    let vol = Slider::builder(&dlg).with_min_value(0).with_max_value(100).with_value(100).with_natural_keys(true).build();
    vol.set_accessibility_label(t("Lautstärke des Kanals"));
    vrow.add(&vlabel, 0, SizerFlag::AlignCenterVertical | SizerFlag::Right, dip(6));
    vrow.add(&vol, 1, SizerFlag::AlignCenterVertical, 0);
    root.add_sizer(&vrow, 0, SizerFlag::Expand | SizerFlag::Left | SizerFlag::Right | SizerFlag::Bottom, dip(10));

    let row = BoxSizer::builder(Orientation::Horizontal).build();
    let button = |id: i32, text: &str| {
        let b = Button::builder(&dlg).with_id(id).with_label(text).build();
        row.add(&b, 0, SizerFlag::Right, dip(6));
        b
    };
    let mute = button(C_MUTE, t("Stu&mm"));
    let solo = button(C_SOLO, t("S&olo"));
    let reset = button(C_RESET, t("Alles &zurücksetzen"));
    row.add_stretch_spacer(1);
    let close = button(ID_CANCEL, t("Schl&ießen"));
    root.add_sizer(&row, 0, SizerFlag::Expand | SizerFlag::Left | SizerFlag::Right | SizerFlag::Bottom, dip(10));

    for (i, (c, instrument, tracks)) in rows.iter().enumerate() {
        list.insert_item(i as i64, &(c + 1).to_string(), None);
        list.set_item_text_by_column(i as i64, 3, instrument);
        list.set_item_text_by_column(i as i64, 4, tracks);
    }
    let channels: Rc<Vec<usize>> = Rc::new(rows.iter().map(|r| r.0 as usize).collect());
    let selected = {
        let channels = channels.clone();
        move || usize::try_from(list.get_first_selected_item()).ok().and_then(|i| channels.get(i).copied())
    };
    // Liste, Schalter und Regler auf den Stand der Einstellungen bringen
    let show: Rc<dyn Fn()> = {
        let (h, channels, selected) = (rc.clone(), channels.clone(), selected.clone());
        Rc::new(move || {
            let Ok(mix) = h.try_borrow().map(|a| a.s.mix.clone()) else { return };
            for (i, &c) in channels.iter().enumerate() {
                for (col, text) in [(1, tf!("{} %", mix.level[c])), (2, state_text(&mix, c).to_string())] {
                    if list.get_item_text(i as i64, col) != text {
                        list.set_item_text_by_column(i as i64, col, &text);
                    }
                }
            }
            if on.is_checked() != mix.on {
                on.set_value(mix.on);
            }
            if let Some(c) = selected() {
                let v = mix.level[c] as i32;
                if vol.value() != v {
                    vol.set_value(v);
                }
                vol.set_accessibility_value(&tf!("{} Prozent", v));
            }
        })
    };
    let st = ListItemState::Selected | ListItemState::Focused;
    list.set_item_state(0, st, st);
    show();

    // Wer etwas einstellt, will es hören: der Mixer geht dabei von selbst an
    let run: Rc<dyn Fn(i32)> = {
        let (h, show, selected) = (rc.clone(), show.clone(), selected.clone());
        Rc::new(move |cmd: i32| {
            let c = selected();
            let text = with(&h, |a| {
                if cmd == C_RESET {
                    a.set_mix(|m| *m = ChannelMix { on: m.on, ..Default::default() });
                    return t("Alle Kanäle sind wieder unverändert.").to_string();
                }
                let Some(c) = c else { return t("Kein Kanal ausgewählt.").to_string() };
                let was_on = a.s.mix.on;
                a.set_mix(|m| {
                    m.on = true;
                    match cmd {
                        C_MUTE => m.mute[c] = !m.mute[c],
                        C_SOLO => m.solo[c] = !m.solo[c],
                        C_UP => m.level[c] = (m.level[c] + 5).min(100),
                        _ => m.level[c] = m.level[c].saturating_sub(5),
                    }
                });
                let m = &a.s.mix;
                let text = match (cmd, m.mute[c], m.solo[c]) {
                    (C_MUTE, true, _) => tf!("Kanal {} stumm", c + 1),
                    (C_MUTE, false, _) => tf!("Kanal {} nicht mehr stumm", c + 1),
                    (C_SOLO, _, true) => tf!("Kanal {} solo", c + 1),
                    (C_SOLO, _, false) => tf!("Kanal {} nicht mehr solo", c + 1),
                    _ => tf!("Kanal {} {} Prozent", c + 1, m.level[c]),
                };
                if was_on { text } else { format!("{}. {text}", t("Kanalmixer an")) }
            });
            show();
            if let Some(text) = text {
                a11y::announce(dlg.get_handle(), &text);
            }
        })
    };
    for (b, id) in [(mute, C_MUTE), (solo, C_SOLO), (reset, C_RESET)] {
        let run = run.clone();
        b.on_click(move |_| run(id));
    }
    close.on_click(move |_| dlg.end_modal(ID_CANCEL));
    {
        let (h, show) = (rc.clone(), show.clone());
        on.on_toggled(move |e| {
            let v = e.is_checked();
            with(&h, |a| a.set_mix(|m| m.on = v));
            show();
        });
    }
    {
        let show = show.clone();
        list.on_item_selected(move |_| show());
    }
    {
        let (h, show, selected) = (rc.clone(), show.clone(), selected.clone());
        vol.on_slider(move |e| {
            let v = e.get_value().clamp(0, 100);
            if let Some(c) = selected() {
                with(&h, |a| {
                    a.set_mix(|m| {
                        m.on = true;
                        m.level[c] = v as u8;
                    });
                    a.slider_value(&vol, &tf!("{} Prozent", v), true);
                });
                show();
            }
        });
    }
    {
        let (h, run) = (rc.clone(), run.clone());
        on_list_key(&list, move |key, ctrl, shift| {
            if ctrl {
                return false;
            }
            match key {
                // Plus und Minus auch auf dem Ziffernblock; mit Umschalt auf manchen Tastaturen
                0x2B | WXK_NUMPAD_ADD => run(C_UP),
                0x2D | WXK_NUMPAD_SUBTRACT => run(C_DOWN),
                _ if shift => return false,
                0x4D => run(C_MUTE),
                0x53 => run(C_SOLO),
                WXK_SPACE => dispatch(&h, frame, ID_PLAY_PAUSE),
                _ => return false,
            }
            true
        });
    }
    dlg.set_sizer_and_fit(root, true);
    dlg.centre();
    list.set_focus();
    dlg.show_modal();
    dlg.destroy();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts_name_only_what_is_changed() {
        let mut m = ChannelMix::default();
        assert_eq!(mix_text(&m), "");
        m.mute[1] = true;
        m.level[4] = 40;
        assert_eq!(mix_text(&m), "Kanal 2 stumm, Kanal 5 40 Prozent");
        m.solo[4] = true;
        assert_eq!((state_text(&m, 1), state_text(&m, 4), state_text(&m, 0)), ("stumm", "solo", "aus wegen Solo"));
    }
}
