#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod asr;
mod audio;
mod paste;
mod ui;
mod win;

use std::cell::RefCell;
use std::mem::size_of;
use std::path::PathBuf;
use std::ptr;
use std::time::{Duration, Instant};

use tiny_skia::Pixmap;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetCursorPos, GetMessageW, KillTimer, LoadCursorW, MSG,
    PostMessageW, PostQuitMessage, RegisterClassExW, SetTimer, SetWindowPos, ShowWindow, TranslateMessage, HWND_TOPMOST,
    IDC_HAND, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SW_SHOWNOACTIVATE, WM_APP, WM_DESTROY, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_RBUTTONUP, WM_TIMER, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use asr::{Asr, Status, WM_ASR_DONE};
use ui::{Notice, Visual};
use win::LayeredSurface;

const TIMER_ANIM: usize = 1;
const WM_TOGGLE: u32 = WM_APP + 2;


const NOTICE_MS: u64 = 1800;
const RESTORE_DELAY_MS: u64 = 700;
const CLASS_NAME: &str = "TinyVoiceFloatingMic";

thread_local! {
    static APP: RefCell<Option<Box<App>>> = const { RefCell::new(None) };
}

struct Press {
    cursor: POINT,
    origin: (i32, i32),
    moved: bool,
}

struct App {
    hwnd: HWND,
    scale: f32,
    pos: (i32, i32),
    visual: Visual,
    since: Instant,
    recording: Option<audio::Recording>,
    asr: Asr,
    target: paste::Target,
    press: Option<Press>,
    clipboard_backup: Option<String>,
    restore_at: Option<Instant>,
    surface: LayeredSurface,
    pixmap: Pixmap,
    animating: bool,
}

fn exe_dir() -> PathBuf {
    std::env::current_exe().ok().and_then(|p| p.parent().map(|p| p.to_path_buf())).unwrap_or_else(|| PathBuf::from("."))
}

fn find_model(name: &str) -> PathBuf {
    let dir = exe_dir();
    let candidates = [
        dir.join("models").join(name),
        dir.join("..").join("..").join("models").join(name),
        PathBuf::from("models").join(name),
    ];
    for c in &candidates {
        if c.is_file() {
            return c.clone();
        }
    }
    dir.join("models").join(name)
}

fn position_file() -> Option<PathBuf> {
    let base = std::env::var_os("APPDATA")?;
    let mut p = PathBuf::from(base);
    p.push("TinyVoice");
    Some(p)
}

fn load_position() -> Option<(i32, i32)> {
    let mut p = position_file()?;
    p.push("position.txt");
    let text = std::fs::read_to_string(p).ok()?;
    let mut it = text.split_whitespace();
    let x: i32 = it.next()?.parse().ok()?;
    let y: i32 = it.next()?.parse().ok()?;
    Some((x, y))
}

fn save_position(pos: (i32, i32)) {
    if let Some(mut dir) = position_file() {
        let _ = std::fs::create_dir_all(&dir);
        dir.push("position.txt");
        let _ = std::fs::write(dir, format!("{} {}", pos.0, pos.1));
    }
}

impl App {
    fn px(&self, logical: f32) -> i32 {
        (logical * self.scale).round() as i32
    }

    fn apply_layout(&mut self) {
        let (lw, lh) = ui::window_size(self.visual);
        let (w, h) = (self.px(lw), self.px(lh));
        let (vx, vy, vw, vh) = win::virtual_screen();
        self.pos.0 = self.pos.0.clamp(vx, (vx + vw - w).max(vx));
        self.pos.1 = self.pos.1.clamp(vy, (vy + vh - h).max(vy));
        unsafe {
            SetWindowPos(self.hwnd, HWND_TOPMOST, self.pos.0, self.pos.1, w, h, SWP_NOACTIVATE);
        }
    }

    fn present(&self) {
        let (lw, lh) = ui::window_size(self.visual);
        self.surface.present(self.hwnd, &self.pixmap, self.pos.0, self.pos.1, self.px(lw), self.px(lh));
    }

    fn redraw(&mut self) {
        let elapsed = self.since.elapsed().as_secs_f32();
        let level = self.recording.as_ref().map(|r| r.level()).unwrap_or(0.0);
        ui::render(&mut self.pixmap, self.scale, self.visual, elapsed, level);
        self.present();
    }

    fn sync_timer(&mut self) {
        let animate = !matches!(self.visual, Visual::Idle) || self.restore_at.is_some();
        unsafe {
            if animate && !self.animating {
                SetTimer(self.hwnd, TIMER_ANIM, 16, None);
                self.animating = true;
            } else if !animate && self.animating {
                KillTimer(self.hwnd, TIMER_ANIM);
                self.animating = false;
            }
        }
    }

    fn set_visual(&mut self, v: Visual) {
        self.visual = v;
        self.since = Instant::now();
        self.apply_layout();
        self.redraw();
        self.sync_timer();
    }

    fn notice(&mut self, kind: Notice) {
        self.set_visual(Visual::Notice(kind));
    }

    fn on_click(&mut self) {
        match self.visual {
            Visual::Idle | Visual::Notice(_) => self.start_recording(),
            Visual::Recording => self.stop_recording(),
            Visual::Processing => {}
        }
    }

    fn start_recording(&mut self) {
        if let Status::Failed(_) = self.asr.status() {
            log("cannot record: model failed to load");
            self.notice(Notice::Error);
            return;
        }
        self.target = paste::current_target();
        match audio::start() {
            Ok(rec) => {
                log("recording started");
                self.recording = Some(rec);
                self.set_visual(Visual::Recording);
            }
            Err(e) => {
                log(&format!("capture error: {e}"));
                self.notice(Notice::Error);
            }
        }
    }

    fn stop_recording(&mut self) {
        let Some(rec) = self.recording.take() else {
            self.set_visual(Visual::Idle);
            return;
        };
        let pcm = rec.stop();
        log(&format!("recording stopped: {:.2} s", pcm.len() as f32 / audio::TARGET_RATE as f32));
        if pcm.len() < 1600 {
            self.notice(Notice::Empty);
            return;
        }
        self.set_visual(Visual::Processing);
        self.asr.submit(pcm);
    }

    fn on_asr_done(&mut self) {
        let Some(result) = self.asr.take_result() else {
            return;
        };
        let text = match result {
            Ok(t) => t,
            Err(e) => {
                log(&format!("asr error: {e}"));
                self.notice(Notice::Error);
                return;
            }
        };
        log(&format!("recognized {} characters", text.chars().count()));
        if text.is_empty() {
            self.notice(Notice::Empty);
            return;
        }
        match paste::set_clipboard_text(self.hwnd, &text) {
            Ok(previous) => {
                if paste::still_focused(self.target) && paste::send_ctrl_v() {
                    self.clipboard_backup = previous;
                    self.restore_at = Some(Instant::now() + Duration::from_millis(RESTORE_DELAY_MS));
                    self.set_visual(Visual::Idle);
                } else {
                    // the target moved away: the text stays on the clipboard
                    self.clipboard_backup = None;
                    self.restore_at = None;
                    self.notice(Notice::Copied);
                }
            }
            Err(e) => {
                log(&format!("clipboard error: {e}"));
                self.notice(Notice::Error);
            }
        }
    }

    fn tick(&mut self) {
        if let Some(at) = self.restore_at {
            if Instant::now() >= at {
                self.restore_at = None;
                if let Some(prev) = self.clipboard_backup.take() {
                    let _ = paste::set_clipboard_text(self.hwnd, &prev);
                }
            }
        }
        match self.visual {
            Visual::Idle => self.sync_timer(),
            Visual::Notice(_) => {
                if self.since.elapsed() >= Duration::from_millis(NOTICE_MS) {
                    self.set_visual(Visual::Idle);
                    return;
                }
                self.redraw();
            }
            _ => self.redraw(),
        }
    }


}



unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_LBUTTONDOWN => {
            let mut pt = POINT { x: 0, y: 0 };
            unsafe {
                GetCursorPos(&mut pt);
                SetCapture(hwnd);
            }
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    log(&format!("press at ({}, {}) origin {:?}", pt.x, pt.y, app.pos));
                    app.press = Some(Press { cursor: pt, origin: app.pos, moved: false });
                }
            });
            0
        }
        WM_MOUSEMOVE => {
            let mut pt = POINT { x: 0, y: 0 };
            unsafe {
                GetCursorPos(&mut pt);
            }
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    let moved = match app.press.as_mut() {
                        Some(p) => {
                            let dx = pt.x - p.cursor.x;
                            let dy = pt.y - p.cursor.y;
                            if p.moved || dx.abs() + dy.abs() > 4 {
                                p.moved = true;
                                app.pos = (p.origin.0 + dx, p.origin.1 + dy);
                                true
                            } else {
                                false
                            }
                        }
                        None => false,
                    };
                    if moved {
                        let (x, y) = app.pos;
                        log(&format!("drag to ({x}, {y})"));
                        unsafe {
                            SetWindowPos(hwnd, ptr::null_mut(), x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
                        }
                        app.present();
                    }
                }
            });
            0
        }
        WM_LBUTTONUP => {
            unsafe {
                ReleaseCapture();
            }
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    if let Some(p) = app.press.take() {
                        if p.moved {
                            app.apply_layout();
                            app.present();
                            save_position(app.pos);
                        } else {
                            log("click");
                            app.on_click();
                        }
                    }
                }
            });
            0
        }
        WM_RBUTTONUP => {
            APP.with(|cell| {
                if let Some(app) = cell.borrow().as_ref() {
                    save_position(app.pos);
                }
            });
            unsafe {
                PostQuitMessage(0);
            }
            0
        }
        WM_TIMER => {
            if wparam == TIMER_ANIM {
                APP.with(|cell| {
                    if let Some(app) = cell.borrow_mut().as_mut() {
                        app.tick();
                    }
                });
            }
            0
        }
        WM_TOGGLE => {
            APP.with(|cell| {
                if let Some(app) = cell.borrow().as_ref() {
                    log("mic key: quit");
                    save_position(app.pos);
                }
            });
            unsafe {
                PostQuitMessage(0);
            }
            0
        }
        WM_ASR_DONE => {
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    app.on_asr_done();
                }
            });
            0
        }
        WM_MOUSEACTIVATE => 3, // MA_NOACTIVATE: clicking the button never steals focus
        WM_DESTROY => {
            APP.with(|cell| {
                if let Some(app) = cell.borrow().as_ref() {
                    save_position(app.pos);
                }
            });
            unsafe {
                PostQuitMessage(0);
            }
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn build_app(hwnd: HWND) -> App {
    let scale = win::dpi_scale(hwnd);
    let pos = load_position().unwrap_or_else(|| {
        let (vx, vy, vw, vh) = win::virtual_screen();
        (vx + vw - 170, vy + (vh as f32 * 0.72) as i32)
    });
    let (max_lw, max_lh) = ui::window_size(Visual::Recording);
    let (pw, ph) = (((max_lw * scale).ceil()) as u32, ((max_lh * scale).ceil()) as u32);
    let surface = LayeredSurface::new(pw, ph).expect("drawing surface");
    let pixmap = Pixmap::new(pw, ph).expect("pixmap");
    let asr = Asr::spawn(hwnd as isize, find_model("fa.tzf"), find_model("silero_vad.onnx"));

    let app = App {
        hwnd,
        scale,
        pos,
        visual: Visual::Idle,
        since: Instant::now(),
        recording: None,
        asr,
        target: paste::Target::default(),
        press: None,
        clipboard_backup: None,
        restore_at: None,
        surface,
        pixmap,
        animating: false,
    };
    app
}

fn log(msg: &str) {
    if std::env::var_os("TINYVOICE_LOG").is_none() {
        return;
    }
    use std::io::Write;
    let mut path = std::env::temp_dir();
    path.push("tinyvoice.log");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{msg}");
    }
}

fn main() {
    win::enable_dpi_awareness();

    let class = win::to_wide(CLASS_NAME);
    let title = win::to_wide("TinyVoice");

    unsafe {
        let instance = GetModuleHandleW(ptr::null());
        if instance.is_null() {
            log("cannot get module handle");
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
            hCursor: LoadCursorW(ptr::null_mut(), IDC_HAND),
            hbrBackground: ptr::null_mut(),
            lpszMenuName: ptr::null(),
            lpszClassName: class.as_ptr(),
            hIconSm: ptr::null_mut(),
        };
        if RegisterClassExW(&wc) == 0 {
            log("cannot register window class");
            return;
        }

        let (lw, lh) = ui::window_size(Visual::Idle);
        let (vx, vy, vw, vh) = win::virtual_screen();
        let (x, y) = load_position().unwrap_or((vx + vw - 170, vy + (vh as f32 * 0.72) as i32));

        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            class.as_ptr(),
            title.as_ptr(),
            WS_POPUP,
            x,
            y,
            lw as i32,
            lh as i32,
            ptr::null_mut(),
            ptr::null_mut(),
            instance,
            ptr::null(),
        );
        if hwnd.is_null() {
            log("cannot create window");
            return;
        }

        let mut app = build_app(hwnd);
        app.apply_layout();
        log(&format!("started: scale={} pos={:?}", app.scale, app.pos));
        APP.with(|cell| *cell.borrow_mut() = Some(Box::new(app)));
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        APP.with(|cell| {
            if let Some(app) = cell.borrow_mut().as_mut() {
                app.redraw();
                if std::env::args().any(|a| a == "--record") {
                    log("starting recording from the mic key");
                    app.start_recording();
                }
            }
        });

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
