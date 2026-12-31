#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! Resident listener for the microphone shortcut.
//!
//! Reads `shortcut.txt` next to the executable (default: `F4`, the laptop's microphone key).
//! First press: starts the floating microphone window in recording mode.
//! Second press: closes it again.

use std::fs;
use std::mem::size_of;
use std::path::PathBuf;
use std::ptr;
use std::sync::Mutex;
use std::time::SystemTime;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateWindowExW, DefWindowProcW, DispatchMessageW, FindWindowW, GetMessageW, KBDLLHOOKSTRUCT,
    KillTimer, PostMessageW, PostQuitMessage, RegisterClassExW, SetTimer, SetWindowsHookExW, TranslateMessage,
    WH_KEYBOARD_LL, WM_APP, WM_TIMER, WNDCLASSEXW, WS_POPUP,
};

const MAIN_CLASS: &str = "TinyVoiceFloatingMic";
/// Posted to the floating window to make it close (stops any recording first).
const WM_CLOSE_APP: u32 = WM_APP + 2;
const TIMER_RELOAD: usize = 1;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Hotkey {
    vk: u32,
    ctrl: bool,
    alt: bool,
    shift: bool,
    win: bool,
}

impl Default for Hotkey {
    fn default() -> Self {
        Hotkey { vk: 0x73, ctrl: false, alt: false, shift: false, win: false } // F4
    }
}

static HOTKEY: Mutex<Hotkey> = Mutex::new(Hotkey { vk: 0x73, ctrl: false, alt: false, shift: false, win: false });
static LAST_READ: Mutex<Option<SystemTime>> = Mutex::new(None);

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn shortcut_file() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    Some(exe.parent()?.join("shortcut.txt"))
}

fn parse_hotkey(text: &str) -> Option<Hotkey> {
    let mut hk = Hotkey { vk: 0, ctrl: false, alt: false, shift: false, win: false };
    for raw in text.split('+') {
        let token = raw.trim().to_ascii_uppercase();
        if token.is_empty() {
            continue;
        }
        match token.as_str() {
            "CTRL" | "CONTROL" => hk.ctrl = true,
            "ALT" => hk.alt = true,
            "SHIFT" => hk.shift = true,
            "WIN" | "WINDOWS" | "SUPER" => hk.win = true,
            "SPACE" => hk.vk = 0x20,
            "TAB" => hk.vk = 0x09,
            "ENTER" | "RETURN" => hk.vk = 0x0D,
            "ESC" | "ESCAPE" => hk.vk = 0x1B,
            "BACKSPACE" => hk.vk = 0x08,
            "INSERT" => hk.vk = 0x2D,
            "DELETE" => hk.vk = 0x2E,
            "HOME" => hk.vk = 0x24,
            "END" => hk.vk = 0x23,
            "PGUP" | "PAGEUP" => hk.vk = 0x21,
            "PGDN" | "PAGEDOWN" => hk.vk = 0x22,
            "UP" => hk.vk = 0x26,
            "DOWN" => hk.vk = 0x28,
            "LEFT" => hk.vk = 0x25,
            "RIGHT" => hk.vk = 0x27,
            "PAUSE" => hk.vk = 0x13,
            "PRINTSCREEN" | "PRTSC" => hk.vk = 0x2C,
            _ => {
                if let Some(rest) = token.strip_prefix('F') {
                    if let Ok(n) = rest.parse::<u32>() {
                        if (1..=24).contains(&n) {
                            hk.vk = 0x70 + (n - 1);
                            continue;
                        }
                    }
                }
                let bytes = token.as_bytes();
                if bytes.len() == 1 && (bytes[0].is_ascii_alphanumeric()) {
                    hk.vk = bytes[0] as u32;
                } else {
                    return None;
                }
            }
        }
    }
    if hk.vk == 0 {
        None
    } else {
        Some(hk)
    }
}

/// (Re)loads `shortcut.txt` when it changed, creating it with the default if it is missing.
fn load_shortcut(force: bool) {
    let Some(path) = shortcut_file() else { return };
    let meta = fs::metadata(&path).ok();
    let modified = meta.as_ref().and_then(|m| m.modified().ok());
    {
        let mut last = LAST_READ.lock().unwrap();
        if !force && last.is_some() && *last == modified {
            return;
        }
        *last = modified;
    }
    if meta.is_none() {
        let _ = fs::write(&path, "F4\r\n");
        return;
    }
    let text = fs::read_to_string(&path).unwrap_or_default();
    let parsed = text
        .lines()
        .map(|l| l.trim())
        .find(|l| !l.is_empty() && !l.starts_with('#'))
        .and_then(parse_hotkey);
    if let Some(hk) = parsed {
        *HOTKEY.lock().unwrap() = hk;
    }
}

unsafe fn toggle_main_window() {
    let class = to_wide(MAIN_CLASS);
    let main = FindWindowW(class.as_ptr(), ptr::null());
    if !main.is_null() {
        PostMessageW(main, WM_CLOSE_APP, 0, 0);
        return;
    }
    if let Ok(agent) = std::env::current_exe() {
        if let Some(dir) = agent.parent() {
            let exe = dir.join("tinyvoice.exe");
            let _ = std::process::Command::new(exe).arg("--record").current_dir(dir).spawn();
        }
    }
}

unsafe extern "system" fn hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 && (wparam == 0x0100 || wparam == 0x0104) {
        let info = &*(lparam as *const KBDLLHOOKSTRUCT);
        let injected = info.flags & 0x10 != 0; // LLKHF_INJECTED
        if !injected {
            let hk = *HOTKEY.lock().unwrap();
            if info.vkCode == hk.vk {
                let ctrl = GetAsyncKeyState(VK_CONTROL as i32) < 0;
                let alt = GetAsyncKeyState(VK_MENU as i32) < 0;
                let shift = GetAsyncKeyState(VK_SHIFT as i32) < 0;
                let win = GetAsyncKeyState(VK_LWIN as i32) < 0 || GetAsyncKeyState(VK_RWIN as i32) < 0;
                if ctrl == hk.ctrl && alt == hk.alt && shift == hk.shift && win == hk.win {
                    toggle_main_window();
                    return 1;
                }
            }
        }
    }
    CallNextHookEx(ptr::null_mut(), code, wparam, lparam)
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_TIMER && wparam == TIMER_RELOAD {
        load_shortcut(false);
        return 0;
    }
    if msg == 0x0010 {
        // WM_DESTROY
        PostQuitMessage(0);
        return 0;
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

fn main() {
    load_shortcut(true);
    let class = to_wide("TinyVoiceHotkeyAgent");
    unsafe {
        let instance = GetModuleHandleW(ptr::null());
        if instance.is_null() {
            return;
        }
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: 0,
            lpfnWndProc: Some(wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: instance,
            hIcon: ptr::null_mut(),
            hCursor: ptr::null_mut(),
            hbrBackground: ptr::null_mut(),
            lpszMenuName: ptr::null(),
            lpszClassName: class.as_ptr(),
            hIconSm: ptr::null_mut(),
        };
        if RegisterClassExW(&wc) == 0 {
            return;
        }
        let hwnd = CreateWindowExW(
            0,
            class.as_ptr(),
            class.as_ptr(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            ptr::null_mut(),
            ptr::null_mut(),
            instance,
            ptr::null(),
        );
        if hwnd.is_null() {
            return;
        }
        SetTimer(hwnd, TIMER_RELOAD, 1000, None);
        if SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook), ptr::null_mut(), 0).is_null() {
            let _ = KillTimer(hwnd, TIMER_RELOAD);
            return;
        }
        let mut msg: windows_sys::Win32::UI::WindowsAndMessaging::MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
