//! R2: telling numpad keys from the digit row, which egui cannot: egui-winit maps both `Numpad7` and `Digit7` to
//! `Key::Num7` (its `physical_key` too). Two ways in:
//! - With NumLock off (and on Windows with NumLock on while Shift is held, which Windows sends unshifted), a numpad
//!   key arrives as a navigation key (Home, End, the arrows, PageUp / PageDown, Insert) whose physical key is a digit:
//!   only the numpad does that, on every platform (`nav_digit`). Num 5 then sends Clear, which egui has no key for, so
//!   it arrives as the digit and cannot be told apart this way.
//! - On Windows, a thread keyboard hook (`install`, `WH_KEYBOARD` on the UI thread: it sees each key message as the
//!   event loop takes it, before winit turns it into an egui event) queues each digit key pressed with whether it came
//!   from the numpad (`VK_NUMPAD0`-`9`, or a navigation key without the extended-key flag). The keymap takes the queue's
//!   entries in order as the frame's digit presses arrive (`take`), so Num 1 and 1 bind apart with NumLock on too.
//!   Headless tests and other platforms install nothing and fall back to the first way.
use std::cell::RefCell;
use std::collections::VecDeque;
use eframe::egui::Key;

thread_local! {
    /// Digit presses the hook saw since the keymap last looked: (digit, from the numpad). Per thread: the hook runs on
    /// the UI thread that installed it, where the keymap polls (and each test has its own). Bounded, so frames that
    /// never poll cannot grow it.
    static QUEUE: RefCell<VecDeque<(u8, bool)>> = const { RefCell::new(VecDeque::new()) };
}
const MAX: usize = 64;

/// The digit of a digit key (Num0..Num9), else None.
pub fn digit(k: Key) -> Option<u8> {
    use Key::*;
    [Num0, Num1, Num2, Num3, Num4, Num5, Num6, Num7, Num8, Num9].iter().position(|d| *d == k).map(|d| d as u8)
}

/// The numpad digit a navigation key with a digit physical key stands for (NumLock off): None for any other press.
pub fn nav_digit(key: Key, physical: Option<Key>) -> Option<u8> {
    use Key::*;
    let d = digit(physical?)?;
    matches!(key, Home | End | PageUp | PageDown | ArrowLeft | ArrowRight | ArrowUp | ArrowDown | Insert).then_some(d)
}

/// Record a digit press from the hook (or a test).
pub fn push(d: u8, numpad: bool) {
    QUEUE.with_borrow_mut(|q| {
        if q.len() >= MAX {
            q.pop_front();
        }
        q.push_back((d, numpad));
    });
}

/// Whether the press of digit `d` arriving now came from the numpad: the hook's entries are taken in order up to the
/// first one for `d`. False when the hook saw none (no hook, or a press it missed).
pub fn take(d: u8) -> bool {
    QUEUE.with_borrow_mut(|q| {
        while let Some((x, num)) = q.pop_front() {
            if x == d {
                return num;
            }
        }
        false
    })
}

/// Forget what the hook queued (the keymap is blocked: a text field or dialog has the keys).
pub fn clear() {
    QUEUE.with_borrow_mut(|q| q.clear());
}

/// The digit and numpad-ness of a Windows key-down message (`vk`, the message's `lParam`), or None for any other key.
pub fn classify(vk: u16, lparam: isize) -> Option<(u8, bool)> {
    const EXTENDED: isize = 1 << 24;
    match vk {
        0x30..=0x39 => Some(((vk - 0x30) as u8, false)), // '0'..'9'
        0x60..=0x69 => Some(((vk - 0x60) as u8, true)),  // VK_NUMPAD0..9 (NumLock on)
        0x0C => Some((5, true)),                         // VK_CLEAR: Num 5 with NumLock off
        _ if lparam & EXTENDED != 0 => None,             // the arrows, Home, End... of the editing block
        0x2D => Some((0, true)),                         // VK_INSERT
        0x23 => Some((1, true)),                         // VK_END
        0x28 => Some((2, true)),                         // VK_DOWN
        0x22 => Some((3, true)),                         // VK_NEXT
        0x25 => Some((4, true)),                         // VK_LEFT
        0x27 => Some((6, true)),                         // VK_RIGHT
        0x24 => Some((7, true)),                         // VK_HOME
        0x26 => Some((8, true)),                         // VK_UP
        0x21 => Some((9, true)),                         // VK_PRIOR
        _ => None,
    }
}

/// Install the hook on the calling (UI) thread, once. Windows only; the real app's window, never tests.
#[cfg(windows)]
pub fn install() {
    use std::sync::Once;
    use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{CallNextHookEx, HC_ACTION, SetWindowsHookExW, WH_KEYBOARD};
    static ONCE: Once = Once::new();
    unsafe extern "system" fn hook(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
        // A key-down (bit 31 of lParam clear) taken off the queue (HC_ACTION, not a PM_NOREMOVE peek).
        if code == HC_ACTION as i32 && l & (1 << 31) == 0 {
            if let Some((d, num)) = classify(w as u16, l) {
                push(d, num);
            }
        }
        // SAFETY: passing the hook chain on, as every hook procedure must.
        unsafe { CallNextHookEx(std::ptr::null_mut(), code, w, l) }
    }
    ONCE.call_once(|| {
        // SAFETY: a thread hook (no module handle) on this thread; the procedure only touches this thread's queue.
        // It stays for the life of the process (the UI thread's).
        unsafe {
            SetWindowsHookExW(WH_KEYBOARD, Some(hook), std::ptr::null_mut(), GetCurrentThreadId());
        }
    });
}

#[cfg(not(windows))]
pub fn install() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numpad_keys_are_told_from_the_digit_row() {
        // NumLock off: the numpad's navigation keys carry a digit physical key; the editing block's do not.
        assert_eq!(nav_digit(Key::Home, Some(Key::Num7)), Some(7));
        assert_eq!(nav_digit(Key::ArrowLeft, Some(Key::Num4)), Some(4));
        assert_eq!(nav_digit(Key::Home, Some(Key::Home)), None);
        assert_eq!(nav_digit(Key::Num7, Some(Key::Num7)), None, "NumLock on: the hook's job");
        // The hook's messages.
        assert_eq!(classify(0x67, 0), Some((7, true)), "VK_NUMPAD7");
        assert_eq!(classify(0x37, 0), Some((7, false)), "the digit row's 7");
        assert_eq!(classify(0x24, 0), Some((7, true)), "Home without the extended flag: the numpad's");
        assert_eq!(classify(0x24, 1 << 24), None, "the editing block's Home");
        assert_eq!(classify(0x0C, 0), Some((5, true)), "Clear: Num 5 with NumLock off");
        assert_eq!(classify(0x41, 0), None, "A");
    }
}
