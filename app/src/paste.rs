use std::mem::size_of;
use std::ptr;
use std::thread::sleep;
use std::time::Duration;

use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VK_CONTROL, VK_V,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetGUIThreadInfo, GetWindowThreadProcessId, GUITHREADINFO,
};

const CF_UNICODETEXT: u32 = 13;

/// The window that had focus, and the control inside it that was about to receive the text.
#[derive(Clone, Copy, Default)]
pub struct Target {
    pub foreground: isize,
    pub focus: isize,
}

pub fn current_target() -> Target {
    unsafe {
        let fg = GetForegroundWindow();
        let tid = GetWindowThreadProcessId(fg, ptr::null_mut());
        let mut gti: GUITHREADINFO = std::mem::zeroed();
        gti.cbSize = size_of::<GUITHREADINFO>() as u32;
        GetGUIThreadInfo(tid, &mut gti);
        Target { foreground: fg as isize, focus: gti.hwndFocus as isize }
    }
}

/// True when the window and control the user was typing in are still the same.
pub fn still_focused(t: Target) -> bool {
    let now = current_target();
    now.foreground == t.foreground && (now.focus == t.focus || t.focus == 0)
}

fn clipboard_open(owner: HWND) -> bool {
    unsafe {
        for _ in 0..25 {
            if OpenClipboard(owner) != 0 {
                return true;
            }
            sleep(Duration::from_millis(12));
        }
        false
    }
}

unsafe fn read_text_locked() -> Option<String> {
    if IsClipboardFormatAvailable(CF_UNICODETEXT) == 0 {
        return None;
    }
    let handle = GetClipboardData(CF_UNICODETEXT);
    if handle.is_null() {
        return None;
    }
    let ptr = GlobalLock(handle) as *const u16;
    if ptr.is_null() {
        return None;
    }
    let mut len = 0usize;
    while *ptr.add(len) != 0 {
        len += 1;
    }
    let slice = std::slice::from_raw_parts(ptr, len);
    let text = String::from_utf16_lossy(slice);
    GlobalUnlock(handle);
    Some(text)
}

/// Puts `text` on the clipboard and returns whatever text was there before.
pub fn set_clipboard_text(owner: HWND, text: &str) -> Result<Option<String>, String> {
    unsafe {
        if !clipboard_open(owner) {
            return Err("clipboard is busy".into());
        }
        let previous = read_text_locked();
        EmptyClipboard();
        let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        let h = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2);
        if h.is_null() {
            CloseClipboard();
            return Err("clipboard allocation failed".into());
        }
        let p = GlobalLock(h) as *mut u16;
        if p.is_null() {
            CloseClipboard();
            return Err("clipboard lock failed".into());
        }
        ptr::copy_nonoverlapping(wide.as_ptr(), p, wide.len());
        GlobalUnlock(h);
        let ok = !SetClipboardData(CF_UNICODETEXT, h).is_null();
        CloseClipboard();
        if !ok {
            return Err("clipboard write failed".into());
        }
        Ok(previous)
    }
}

fn key(vk: u16, up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: if up { KEYEVENTF_KEYUP } else { 0 },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

/// Synthesizes Ctrl+V into the focused window.
pub fn send_ctrl_v() -> bool {
    let inputs = [key(VK_CONTROL as u16, false), key(VK_V as u16, false), key(VK_V as u16, true), key(VK_CONTROL as u16, true)];
    unsafe { SendInput(inputs.len() as u32, inputs.as_ptr(), size_of::<INPUT>() as i32) == inputs.len() as u32 }
}
