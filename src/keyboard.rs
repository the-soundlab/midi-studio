//! PC-Tastatur als Klaviatur – nur solange der Spielbereich den Fokus hat.
//!
//! Die Tasten werden über ihre Scancodes (physische Lage) zugeordnet, deshalb passt die
//! Belegung zu jedem Tastaturlayout. Ein thread-lokaler Tastatur-Hook fängt die Tasten ab,
//! bevor Windows daraus Zeichen macht: So gibt es keine Systemtöne, keine Tottasten (^ und ´)
//! und Bildschirmleser sagen die Buchstaben nicht an.
//!
//! Belegung (deutsche Beschriftung):
//! * obere Hälfte: Q-Reihe = weiße Tasten ab C, Zahlenreihe ^ … ´ = schwarze Tasten
//! * untere Hälfte (eine Oktave tiefer): Y-Reihe (< … -) = weiße Tasten, Y = C, < = H darunter;
//!   A-Reihe (A … #) = schwarze Tasten
//!   Schwarze Tasten liegen jeweils zwischen zwei weißen; wo auf dem Klavier keine schwarze
//!   Taste ist (zwischen E/F und H/C), bleibt die Taste stumm.

use crate::engine::{inst_send, Shared};
use crate::midiio::PortHub;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::{CallNextHookEx, SetWindowsHookExW, UnhookWindowsHookEx, HHOOK, WH_KEYBOARD};

const WHITE: [i32; 7] = [0, 2, 4, 5, 7, 9, 11];

fn white(w: i32) -> i32 {
    WHITE[w.rem_euclid(7) as usize] + 12 * w.div_euclid(7)
}

/// Schwarze Taste zwischen den weißen Tasten `w` und `w+1`
fn black(w: i32) -> Option<i32> {
    match w.rem_euclid(7) {
        0 | 1 | 3 | 4 | 5 => Some(white(w) + 1),
        _ => None,
    }
}

/// Halbtonabstand zum C der oberen Reihe (Taste Q) für einen Scancode
pub fn note_offset(scan: u32) -> Option<i32> {
    match scan {
        // Zahlenreihe: ^ 1 2 … 0 ß ´
        0x29 => black(-2),
        0x02..=0x0D => black(scan as i32 - 0x02 + 1 - 2),
        // Q-Reihe: Q … +
        0x10..=0x1B => Some(white(scan as i32 - 0x10)),
        // A-Reihe: A … Ä, #
        0x1E..=0x28 => black(scan as i32 - 0x1E - 1).map(|n| n - 12),
        0x2B => black(11 - 1).map(|n| n - 12),
        // Y-Reihe: < Y … -
        0x56 => Some(white(-1) - 12),
        0x2C..=0x35 => Some(white(scan as i32 - 0x2C) - 12),
        _ => None,
    }
}

/// Aktionen, die die Oberfläche ausführt (als Menübefehl an das Hauptfenster gesendet)
pub const ID_KEY_CH_UP: i32 = 7100;
pub const ID_KEY_CH_DOWN: i32 = 7101;
pub const ID_KEY_OCT_UP: i32 = 7102;
pub const ID_KEY_OCT_DOWN: i32 = 7103;
pub const ID_KEY_VEL_UP: i32 = 7104;
pub const ID_KEY_VEL_DOWN: i32 = 7105;
pub const ID_KEY_PROG_UP: i32 = 7106;
pub const ID_KEY_PROG_DOWN: i32 = 7107;
pub const ID_KEY_BANK_UP: i32 = 7108;
pub const ID_KEY_BANK_DOWN: i32 = 7109;
pub const ID_KEY_VEL_UP_FINE: i32 = 7110;
pub const ID_KEY_VEL_DOWN_FINE: i32 = 7111;
pub const ID_KEY_SUSTAIN_STATE: i32 = 7112;
/// Die Transponierung (KeyState::transpose) hat sich geändert
pub const ID_KEY_TRANSPOSE: i32 = 7113;
pub const ID_KEY_TRANSPOSE_SAY: i32 = 7114;

/// Höchstens so viele Halbtöne in jede Richtung
pub const MAX_TRANSPOSE: i32 = 24;

const SCAN_SHIFT_LEFT: u32 = 0x2A;
const SCAN_SHIFT_RIGHT: u32 = 0x36;

pub struct KeyState {
    pub play_hwnd: HWND,
    /// Zweite Spielfläche (Track-Editor), solange er offen ist
    pub play_hwnd2: HWND,
    /// Fenster, an das Befehle gesendet werden
    pub post: Option<Box<dyn Fn(i32)>>,
    pub shared: Shared,
    pub ports: Arc<PortHub>,
    pub channel: u8,
    pub octave: i32,
    pub velocity: u8,
    pub sustain_toggle: bool,
    pub sustain: bool,
    /// Transponierung in Halbtönen: Umschalt links tiefer, Umschalt rechts höher
    pub transpose: i32,
    /// Umschalt ist gedrückt und hat gerade transponiert: der Wert davor. War Umschalt nur
    /// Zusatztaste (Umschalt+Tab, Umschalt+Pos1 …), gilt er wieder.
    shift_from: Option<i32>,
    held: HashMap<u32, (u8, u8)>,
    space_down: bool,
}

impl KeyState {
    pub fn new(shared: Shared, ports: Arc<PortHub>) -> KeyState {
        KeyState {
            play_hwnd: std::ptr::null_mut(),
            play_hwnd2: std::ptr::null_mut(),
            post: None,
            shared,
            ports,
            channel: 0,
            octave: 4,
            velocity: 100,
            sustain_toggle: false,
            sustain: false,
            transpose: 0,
            shift_from: None,
            held: HashMap::new(),
            space_down: false,
        }
    }

    fn send(&self, msg: &[u8]) {
        inst_send(&self.shared, &self.ports, msg);
    }

    fn set_sustain(&mut self, on: bool) {
        self.sustain = on;
        self.send(&[0xB0 | self.channel, 64, if on { 127 } else { 0 }]);
    }

    /// Alle gehaltenen Noten loslassen (Fokus verloren, Kanalwechsel …)
    pub fn release_all(&mut self) {
        let held: Vec<(u8, u8)> = self.held.drain().map(|(_, v)| v).collect();
        for (ch, n) in held {
            self.send(&[0x80 | ch, n, 0]);
        }
        if self.sustain && !self.sustain_toggle {
            self.set_sustain(false);
        }
        self.space_down = false;
    }

    /// Beim Kanalwechsel: Sustain auf dem alten Kanal lösen
    pub fn change_channel(&mut self, ch: u8) {
        self.release_all();
        if self.sustain {
            self.set_sustain(false);
        }
        self.channel = ch & 0x0F;
    }

    fn post(&self, id: i32) {
        if let Some(p) = &self.post {
            p(id);
        }
    }

    /// Umschalt links oder rechts gedrückt: sofort einen Halbton tiefer oder höher.
    /// Angesagt wird erst beim Loslassen, dann steht fest, dass keine Tastenkombination folgt.
    fn shift_down(&mut self, scan: u32) {
        let step = match scan {
            SCAN_SHIFT_LEFT => -1,
            SCAN_SHIFT_RIGHT => 1,
            _ => return,
        };
        self.shift_from = Some(self.transpose);
        self.transpose = (self.transpose + step).clamp(-MAX_TRANSPOSE, MAX_TRANSPOSE);
        self.post(ID_KEY_TRANSPOSE);
    }

    /// Umschalt gehörte zu einer Tastenkombination: den Halbtonschritt zurücknehmen
    fn shift_was_modifier(&mut self) {
        if let Some(t) = self.shift_from.take() {
            self.transpose = t;
            self.post(ID_KEY_TRANSPOSE);
        }
    }

    /// Verarbeitet eine Taste; `true` = abgefangen
    fn key(&mut self, vk: u32, lparam: u32) -> bool {
        let scan = (lparam >> 16) & 0xFF;
        let extended = lparam & (1 << 24) != 0;
        let up = lparam & (1 << 31) != 0;
        let repeat = !up && lparam & (1 << 30) != 0;
        // Loslassen immer zuerst behandeln, auch wenn inzwischen Strg oder Alt gedrückt ist
        // (sonst hingen Töne oder das Sustain)
        if up {
            if let Some((ch, n)) = self.held.remove(&scan) {
                self.send(&[0x80 | ch, n, 0]);
                return true;
            }
            if vk as u16 == VK_SPACE && self.space_down {
                self.space_down = false;
                if !self.sustain_toggle {
                    self.set_sustain(false);
                }
                return true;
            }
        }
        if vk as u16 == VK_SHIFT {
            let down = |k: u16| unsafe { GetKeyState(k as i32) } < 0;
            if up {
                if self.shift_from.take().is_some() {
                    self.post(ID_KEY_TRANSPOSE_SAY);
                }
            } else if !repeat && ![VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN].into_iter().any(down) {
                self.shift_down(scan);
            }
            return false;
        }
        // Pos1, Ende, Tab, Funktionstasten, Strg, Alt … bei gedrückter Umschalttaste
        if !up
            && matches!(
                vk as u16,
                VK_HOME | VK_END | VK_TAB | VK_ESCAPE | VK_APPS | VK_MENU | VK_LMENU | VK_RMENU | VK_CONTROL | VK_LCONTROL
                    | VK_RCONTROL | VK_LWIN | VK_RWIN | VK_INSERT | VK_CAPITAL | VK_F1..=VK_F24
            )
        {
            self.shift_was_modifier();
        }
        // Alt (auch allein gedrückt und losgelassen) gehört immer der Menüleiste
        if matches!(vk as u16, VK_MENU | VK_LMENU | VK_RMENU) {
            return false;
        }
        let down = |k: i32| unsafe { GetKeyState(k) } < 0;
        let ctrl = down(VK_CONTROL as i32);
        let alt = down(VK_MENU as i32) || lparam & (1 << 29) != 0;
        let shift = down(VK_SHIFT as i32);
        if alt {
            return false;
        }
        let vk16 = vk as u16;
        // Navigation
        let nav = match vk16 {
            VK_UP => Some(ID_KEY_CH_UP),
            VK_DOWN => Some(ID_KEY_CH_DOWN),
            VK_RIGHT => Some(ID_KEY_OCT_UP),
            VK_LEFT => Some(ID_KEY_OCT_DOWN),
            VK_HOME => Some(if shift { ID_KEY_VEL_UP_FINE } else { ID_KEY_VEL_UP }),
            VK_END => Some(if shift { ID_KEY_VEL_DOWN_FINE } else { ID_KEY_VEL_DOWN }),
            VK_PRIOR => Some(if ctrl { ID_KEY_BANK_UP } else { ID_KEY_PROG_UP }),
            VK_NEXT => Some(if ctrl { ID_KEY_BANK_DOWN } else { ID_KEY_PROG_DOWN }),
            _ => None,
        };
        if let Some(id) = nav {
            if !up {
                self.post(id);
            }
            return true;
        }
        if ctrl {
            return false; // Tastenkürzel der Menüs
        }
        match vk16 {
            VK_TAB | VK_ESCAPE | VK_APPS | VK_SHIFT | VK_LSHIFT | VK_RSHIFT | VK_CONTROL | VK_LCONTROL | VK_RCONTROL
            | VK_LWIN | VK_RWIN | VK_CAPITAL | VK_NUMLOCK | VK_INSERT | VK_SNAPSHOT => return false,
            v if (VK_F1..=VK_F24).contains(&v) => return false,
            _ => {}
        }
        if vk16 == VK_SPACE {
            if up {
                self.space_down = false;
                if !self.sustain_toggle {
                    self.set_sustain(false);
                }
            } else if !repeat && !self.space_down {
                self.space_down = true;
                if self.sustain_toggle {
                    let on = !self.sustain;
                    self.set_sustain(on);
                    self.post(ID_KEY_SUSTAIN_STATE);
                } else {
                    self.set_sustain(true);
                }
            }
            return true;
        }
        if !extended {
            if let Some(off) = note_offset(scan) {
                if up {
                    if let Some((ch, n)) = self.held.remove(&scan) {
                        self.send(&[0x80 | ch, n, 0]);
                    }
                } else if !repeat && !self.held.contains_key(&scan) {
                    let note = 12 * (self.octave + 1) + off;
                    if (0..=127).contains(&note) {
                        let n = note as u8;
                        self.send(&[0x90 | self.channel, n, self.velocity.max(1)]);
                        self.held.insert(scan, (self.channel, n));
                    }
                }
                return true;
            }
        }
        // Sonstige Zeichentasten schlucken (kein Systemton)
        true
    }
}

thread_local! {
    static STATE: RefCell<Option<Rc<RefCell<KeyState>>>> = const { RefCell::new(None) };
    static HOOK: RefCell<HHOOK> = const { RefCell::new(std::ptr::null_mut()) };
}

unsafe extern "system" fn hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // Nur HC_ACTION (Nachricht wird entnommen). Bei HC_NOREMOVE schaut jemand nur in die
    // Warteschlange; dieselbe Taste kommt später noch einmal mit HC_ACTION.
    if code == 0 {
        let handled = STATE.with(|s| {
            let Some(st) = s.borrow().clone() else { return false };
            let Ok(mut k) = st.try_borrow_mut() else { return false };
            let focus = GetFocus();
            if focus.is_null() || focus != k.play_hwnd && focus != k.play_hwnd2 {
                return false;
            }
            k.key(wparam as u32, lparam as u32)
        });
        if handled {
            return 1;
        }
    }
    CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam)
}

/// Installiert den Hook für den aktuellen (Oberflächen-)Thread.
pub fn install(state: Rc<RefCell<KeyState>>) {
    STATE.with(|s| *s.borrow_mut() = Some(state));
    HOOK.with(|h| {
        if h.borrow().is_null() {
            let hook = unsafe { SetWindowsHookExW(WH_KEYBOARD, Some(hook_proc), std::ptr::null_mut(), GetCurrentThreadId()) };
            *h.borrow_mut() = hook;
        }
    });
}

pub fn uninstall() {
    HOOK.with(|h| {
        let hook = *h.borrow();
        if !hook.is_null() {
            unsafe { UnhookWindowsHookEx(hook) };
            *h.borrow_mut() = std::ptr::null_mut();
        }
    });
    STATE.with(|s| *s.borrow_mut() = None);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout() {
        // Q = C, 2 = Cis, W = D, 3 = Dis, E = E, 4 = stumm, R = F
        assert_eq!(note_offset(0x10), Some(0));
        assert_eq!(note_offset(0x03), Some(1));
        assert_eq!(note_offset(0x11), Some(2));
        assert_eq!(note_offset(0x04), Some(3));
        assert_eq!(note_offset(0x12), Some(4));
        assert_eq!(note_offset(0x05), None);
        assert_eq!(note_offset(0x13), Some(5));
        assert_eq!(note_offset(0x02), None); // 1 zwischen H und C
        assert_eq!(note_offset(0x29), Some(-2)); // ^ = B darunter
        assert_eq!(note_offset(0x0D), Some(18)); // ´ = Fis
        // Untere Reihe: Y = C (−12), S = Cis, < = H darunter, A stumm
        assert_eq!(note_offset(0x2C), Some(-12));
        assert_eq!(note_offset(0x1F), Some(-11));
        assert_eq!(note_offset(0x56), Some(-13));
        assert_eq!(note_offset(0x1E), None);
        assert_eq!(note_offset(0x35), Some(4)); // - = E
        assert_eq!(note_offset(0x2B), Some(6)); // # = Fis
        assert_eq!(note_offset(0x28), None); // Ä zwischen E und F
    }

    // Künstliche Tastennachrichten (lParam wie bei WM_KEYDOWN/WM_KEYUP), ohne echte Tastatur
    fn press(scan: u32) -> u32 {
        1 | (scan << 16)
    }
    fn repeat(scan: u32) -> u32 {
        press(scan) | (1 << 30)
    }
    fn release(scan: u32) -> u32 {
        press(scan) | (1 << 30) | (1 << 31)
    }
    fn sounding(k: usize) -> u8 {
        crate::engine::KEYS[k].load(std::sync::atomic::Ordering::Relaxed)
    }

    fn state() -> KeyState {
        let fonts = Arc::new(crate::synth::fontset::FontSet::default());
        let shared: Shared = Arc::new(std::sync::Mutex::new(crate::engine::Engine::new(fonts)));
        KeyState::new(shared, Arc::new(PortHub::default()))
    }

    #[test]
    fn notes_start_once_and_always_stop() {
        let mut k = state();
        const Q: (u32, u32) = (0x51, 0x10);
        assert!(k.key(Q.0, press(Q.1)));
        assert_eq!(sounding(60), 1, "Q spielt C4 in Oktave 4");
        assert!(k.key(Q.0, repeat(Q.1)));
        assert_eq!(sounding(60), 1, "Tastenwiederholung schlägt nicht neu an");
        // Oktave wechselt, während die Taste gehalten wird: losgelassen wird der gespielte Ton
        k.octave = 5;
        assert!(k.key(Q.0, release(Q.1)));
        assert_eq!((sounding(60), sounding(72)), (0, 0));
        // Y-Reihe eine Oktave tiefer, „4“ ist stumm, wird aber geschluckt (kein Systemton)
        assert!(k.key(0x59, press(0x2C)));
        assert_eq!(sounding(60), 1, "Y = C eine Oktave unter Q (Oktave 5)");
        assert!(k.key(0x59, release(0x2C)));
        assert_eq!(sounding(60), 0);
        assert!(k.key(0x34, press(0x05)));
        assert!(k.key(VK_RETURN as u32, press(0x1C)), "sonstige Zeichentasten werden geschluckt");
        assert!((0..128).all(|n| sounding(n) == 0));
    }

    #[test]
    fn sustain_hold_and_toggle() {
        let mut k = state();
        let space = VK_SPACE as u32;
        assert!(k.key(space, press(0x39)));
        assert!(k.sustain);
        assert!(k.key(space, repeat(0x39)));
        assert!(k.sustain);
        assert!(k.key(space, release(0x39)));
        assert!(!k.sustain, "Halten: Loslassen beendet Sustain");
        k.sustain_toggle = true;
        k.key(space, press(0x39));
        k.key(space, release(0x39));
        assert!(k.sustain, "Umschalten: bleibt an");
        k.key(space, press(0x39));
        k.key(space, release(0x39));
        assert!(!k.sustain);
    }

    #[test]
    fn shift_transposes_by_semitones() {
        let mut k = state();
        let posted = Rc::new(RefCell::new(Vec::new()));
        let p = posted.clone();
        k.post = Some(Box::new(move |id| p.borrow_mut().push(id)));
        let shift = VK_SHIFT as u32;
        let (left, right) = (SCAN_SHIFT_LEFT, SCAN_SHIFT_RIGHT);
        // Rechts zweimal, links einmal: zusammen ein Halbton höher; Halten wiederholt nicht
        assert!(!k.key(shift, press(right)), "Umschalt bleibt für Windows sichtbar");
        assert_eq!(k.transpose, 1, "wirkt schon beim Drücken");
        k.key(shift, repeat(right));
        k.key(shift, release(right));
        k.key(shift, press(right));
        k.key(shift, release(right));
        k.key(shift, press(left));
        k.key(shift, release(left));
        assert_eq!(k.transpose, 1);
        assert_eq!(posted.borrow().as_slice(), [ID_KEY_TRANSPOSE, ID_KEY_TRANSPOSE_SAY].repeat(3));
        // Umschalt+Pos1 stellt den Anschlag fein, Umschalt+Tab verlässt den Spielbereich
        posted.borrow_mut().clear();
        k.key(shift, press(left));
        assert!(k.key(VK_HOME as u32, press(0x47)));
        k.key(VK_HOME as u32, release(0x47));
        k.key(shift, release(left));
        k.key(shift, press(left));
        assert!(!k.key(VK_TAB as u32, press(0x0F)));
        k.key(shift, release(left));
        assert_eq!(k.transpose, 1, "als Zusatztaste nicht transponieren");
        assert!(!posted.borrow().contains(&ID_KEY_TRANSPOSE_SAY));
        // Töne während Umschalt gedrückt ist: transponieren und spielen
        k.key(shift, press(right));
        assert!(k.key(0x51, press(0x10)));
        k.key(shift, release(right));
        assert_eq!((k.transpose, k.held.len()), (2, 1));
        assert!(k.key(0x51, release(0x10)));
        assert!(k.held.is_empty(), "nichts bleibt hängen");
        for _ in 0..40 {
            k.key(shift, press(right));
            k.key(shift, release(right));
        }
        assert_eq!(k.transpose, MAX_TRANSPOSE);
    }

    #[test]
    fn menu_keys_pass_through() {
        let mut k = state();
        assert!(!k.key(VK_MENU as u32, press(0x38) | (1 << 29)), "Alt gedrückt");
        assert!(!k.key(VK_MENU as u32, release(0x38)), "Alt losgelassen (Menüleiste)");
        assert!(!k.key(VK_TAB as u32, press(0x0F)), "Tab verlässt den Spielbereich");
        assert!(!k.key(VK_F1 as u32, press(0x3B)));
        assert!(!k.key(VK_ESCAPE as u32, press(0x01)));
    }
}
