//! Fenster beim Verschieben an den Bildschirmrändern einrasten lassen (wie „Fenster
//! automatisch docken“ in VirtualMIDISynth). Wer beim Ziehen die Umschalttaste hält, setzt das
//! Einrasten so lange aus. Liest nur den Zustand der Umschalttaste, sendet nie Tastendrücke.

use std::sync::atomic::{AtomicBool, Ordering};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromRect, MONITORINFO, MONITOR_DEFAULTTONEAREST};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_SHIFT};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::WM_MOVING;

/// Einstellung „Fenster einrasten“
pub static ENABLED: AtomicBool = AtomicBool::new(false);

/// Abstand in Pixeln, ab dem ein Rand das Fenster anzieht
const RANGE: i32 = 16;

/// Kennung der Unterklasse (beliebig, aber fest)
const ID: usize = 0x4D53_534E;

/// Einrasten für ein Fenster einrichten (wirkt nur, solange die Einstellung an ist)
pub fn attach(hwnd: isize) {
    unsafe {
        SetWindowSubclass(hwnd as HWND, Some(proc), ID, 0);
    }
}

/// Verschiebt `r` an die Ränder von `work`, wenn eine Kante näher als `RANGE` liegt (Größe bleibt)
fn snap(r: &mut RECT, work: &RECT) {
    let dx = if (r.left - work.left).abs() < RANGE {
        work.left - r.left
    } else if (r.right - work.right).abs() < RANGE {
        work.right - r.right
    } else {
        0
    };
    let dy = if (r.top - work.top).abs() < RANGE {
        work.top - r.top
    } else if (r.bottom - work.bottom).abs() < RANGE {
        work.bottom - r.bottom
    } else {
        0
    };
    r.left += dx;
    r.right += dx;
    r.top += dy;
    r.bottom += dy;
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _id: usize, _data: usize) -> LRESULT {
    if msg == WM_MOVING && lp != 0 && ENABLED.load(Ordering::Relaxed) && GetKeyState(VK_SHIFT as i32) >= 0 {
        let r = &mut *(lp as *mut RECT);
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(MonitorFromRect(r, MONITOR_DEFAULTTONEAREST), &mut mi) != 0 {
            snap(r, &mi.rcWork);
            return 1;
        }
    }
    DefSubclassProc(hwnd, msg, wp, lp)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(l: i32, t: i32, r: i32, b: i32) -> RECT {
        RECT { left: l, top: t, right: r, bottom: b }
    }

    #[test]
    fn snaps_near_edges_and_keeps_size() {
        let work = rect(0, 0, 1920, 1040);
        let mut r = rect(10, 500, 810, 1100);
        snap(&mut r, &work);
        assert_eq!((r.left, r.top, r.right, r.bottom), (0, 500, 800, 1100), "links angezogen, Größe gleich");
        let mut r = rect(1100, 1030, 1910, 1430);
        snap(&mut r, &work);
        assert_eq!((r.left, r.right, r.top), (1110, 1920, 1030), "rechts angezogen, oben weit weg");
        let mut r = rect(1100, 1030 - 400, 1910, 1030);
        snap(&mut r, &work);
        assert_eq!((r.top, r.bottom), (640, 1040), "unten angezogen");
        let mut r = rect(300, 300, 900, 900);
        snap(&mut r, &work);
        assert_eq!((r.left, r.top), (300, 300), "mitten auf dem Bildschirm bleibt alles");
    }
}
