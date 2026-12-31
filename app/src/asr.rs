use std::path::PathBuf;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use tinyasr::{Models, Transcription, DEFAULT_BEAM};
use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

/// Posted to the floating window when a transcription job has finished.
pub const WM_ASR_DONE: u32 = WM_APP + 1;

/// The single language this app recognizes in.
const LANG: &str = "fa";

#[derive(Clone, PartialEq, Eq)]
pub enum Status {
    Loading,
    Ready,
    Failed(String),
}

pub struct Asr {
    tx: Sender<Vec<f32>>,
    status: Arc<Mutex<Status>>,
    result: Arc<Mutex<Option<Result<String, String>>>>,
    _worker: Option<JoinHandle<()>>,
}

impl Asr {
    /// Starts the recognition worker. Models are loaded once at startup and kept in memory.
    pub fn spawn(hwnd: isize, asr_path: PathBuf, vad_path: PathBuf) -> Asr {
        let (tx, rx) = mpsc::channel::<Vec<f32>>();
        let status = Arc::new(Mutex::new(Status::Loading));
        let result: Arc<Mutex<Option<Result<String, String>>>> = Arc::new(Mutex::new(None));
        let (st, res) = (status.clone(), result.clone());

        let worker = thread::spawn(move || {
            if !asr_path.is_file() || !vad_path.is_file() {
                *st.lock().unwrap() = Status::Failed(format!(
                    "model files not found:\n{}\n{}",
                    asr_path.display(),
                    vad_path.display()
                ));
                return;
            }
            let mut models = match Models::load_file(&asr_path, &vad_path) {
                Ok(m) => m,
                Err(e) => {
                    *st.lock().unwrap() = Status::Failed(e.to_string());
                    return;
                }
            };
            let threads = thread::available_parallelism().map(|n| n.get().clamp(1, 8)).unwrap_or(1);
            models.set_threads(threads);
            *st.lock().unwrap() = Status::Ready;
            crate::log("models ready");

            while let Ok(pcm) = rx.recv() {
                let r = transcribe(&models, &pcm);
                *res.lock().unwrap() = Some(r);
                unsafe {
                    PostMessageW(hwnd as _, WM_ASR_DONE, 0, 0);
                }
            }
        });

        Asr { tx, status, result, _worker: Some(worker) }
    }

    pub fn status(&self) -> Status {
        self.status.lock().unwrap().clone()
    }

    pub fn submit(&self, pcm: Vec<f32>) {
        let _ = self.tx.send(pcm);
    }

    pub fn take_result(&self) -> Option<Result<String, String>> {
        self.result.lock().unwrap().take()
    }
}

fn transcribe(models: &Models, pcm: &[f32]) -> Result<String, String> {
    let mut t = Transcription::new(models, LANG, DEFAULT_BEAM).map_err(|e| e.to_string())?;
    t.push(pcm);
    t.finish();
    let mut text = String::new();
    for piece in t.by_ref() {
        for w in piece {
            if !w.join && !text.is_empty() {
                text.push(' ');
            }
            text.push_str(&w.text);
        }
    }
    Ok(text.trim().to_string())
}
