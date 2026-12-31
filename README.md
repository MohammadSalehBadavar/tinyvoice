# TinyVoice — Offline Persian Speech-to-Text for Windows

A tiny floating microphone button for Windows 10/11 that transcribes Persian speech locally with
[Telegram's official **TinyASR**](https://github.com/dkaraush/tinyasr) model (`fa.tzf`) and types the
text straight into whatever field you were typing in.

![Rust](https://img.shields.io/badge/language-Rust-orange)
![Platform](https://img.shields.io/badge/platform-Windows%2010%2F11-blue)
![ASR](https://img.shields.io/badge/engine-Telegram%20TinyASR-2CA5E0)
![Offline](https://img.shields.io/badge/network-none-brightgreen)
![License](https://img.shields.io/badge/license-Apache--2.0-lightgrey)

![idle](docs/ui/idle.png) ![recording](docs/ui/recording.png)

## Features

- **Offline & local**: no cloud, no network requests at runtime, audio is never written to disk.
- **Official Telegram TinyASR** engine (`fa.tzf` + `silero_vad.onnx`), Full-context decoding, `beam = 4`.
- **One-key workflow**: a global hotkey (default `F4`, the laptop's microphone key — `Fn+F4` on Lenovo)
  starts the app and recording; pressing it again stops everything and closes the app.
- **Types for you**: the UTF-8 result is placed on the clipboard and pasted with `Ctrl+V` into the control
  that had focus; if focus moved away, the text stays on the clipboard and a small check icon confirms it.
- **Never steals focus**: layered, always-on-top, `WS_EX_NOACTIVATE` + `MA_NOACTIVATE` window.
- **Minimal UI**: 36 px vector-drawn button (tiny-skia), pulsing red halo + live level meter while
  recording, spinning loader while decoding, tiny status glyphs for empty audio / errors.
- **Tiny footprint**: ~1.7 MB single exe, ~55 MB RAM with the model loaded, ~15× faster than real time
  on CPU (no GPU needed).

## Screens

| State | Visual |
|---|---|
| Idle | 36 px round button with a microphone icon |
| Recording | pill expands with a pulsing red halo and a 6-bar live input meter |
| Processing | small rotating spinner |
| Notice | green check (text kept in clipboard), amber (silence), red (error) |

## Quick start

1. Download the latest release zip (Windows x64) from **Releases** — it contains
   `tinyvoice.exe`, `tinyvoice-agent.exe`, `shortcut.txt` and the two model files.
2. Unzip it anywhere and run `tinyvoice-agent.exe` once (it registers itself in
   `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\TinyVoiceAgent` and listens for the hotkey).
3. Press **Fn+F4**: the mic button appears and recording starts. Press **Fn+F4** again to close.
   Click the microphone with the mouse to stop recording and paste the text.

> Windows must allow the microphone: **Settings → Privacy & security → Microphone** →
> *Microphone access*, *Let apps access your microphone*, *Let desktop apps access your microphone*.

### Change the hotkey

Edit `shortcut.txt` next to `tinyvoice-agent.exe`:

```
Ctrl+Alt+Space
```

Any of `A–Z`, `0–9`, `F1–F24`, `Space`, `Tab`, `Enter`, `Esc`, `Backspace`, `Insert`, `Delete`,
`Home`, `End`, `PageUp`, `PageDown`, `Up`, `Down`, `Left`, `Right`, `Pause`, `PrintScreen`
combined with `Ctrl`, `Alt`, `Shift`, `Win`. The file is re-read every second — no restart needed.

## How it works

```
 microphones ──► WASAPI capture ──► mono / 16 kHz / f32 ──┐
                                                          ▼
 Fn+F4 ──► tinyvoice-agent (low-level keyboard hook) ──► tinyvoice.exe (Win32 layered window)
                                                          │
                                                          ▼
                                       tinyasr crate  (fa.tzf + silero_vad.onnx, beam=4)
                                                          │
                                                          ▼
                          clipboard (CF_UNICODETEXT) ──► SendInput Ctrl+V into the focused control
```

- **Audio**: WASAPI shared-mode capture on the default microphone (handles float, 16/24/32-bit PCM and
  1–2 channels), down-mixed and box-resampled to 16 kHz mono float.
- **Recognition**: the official [`tinyasr`](https://github.com/dkaraush/tinyasr) Rust crate is linked
  directly; one dedicated worker thread owns the model, the UI thread never blocks.
- **Insertion**: the foreground window and its focused control are recorded when recording starts; after
  decoding they are verified again before the synthetised `Ctrl+V` is sent. The previous clipboard text
  is restored after 0.7 s.
- **Hotkey**: `tinyvoice-agent.exe` installs a `WH_KEYBOARD_LL` hook, so the shortcut works from any
  application, focused or not; it launches `tinyvoice.exe --record` when the window is closed and posts
  the close message when it is open.

## Project layout

```
app/                    the application (Rust, 0 external GUI toolkit)
  src/main.rs           window, message loop, state machine, position persistence
  src/agent.rs          resident hotkey listener (tinyvoice-agent)
  src/ui.rs             vector rendering with tiny-skia (button, mic, pulse, meter, spinner)
  src/audio.rs          WASAPI capture + resampling
  src/asr.rs            TinyASR worker thread, Persian (fa) transcription
  src/paste.rs          clipboard, focus check, Ctrl+V synthesis
  src/win.rs            layered window surface (UpdateLayeredWindow + 32-bit DIB)
  src/bin/asr_test.rs   dev tool: transcribe a 16 kHz mono WAV
  src/bin/render_test.rs dev tool: render every UI state to PNG
tinyasr/                vendored copy of the official engine (Apache-2.0)
scripts/fetch-models.ps1 downloads fa.tzf.gz + silero_vad.onnx.gz and unpacks them
docs/ui/                UI screenshots
```

## Build from source

Requirements: Rust 1.85+ (tested with 1.101) and the [models](https://huggingface.co/TelegramMessenger/TinyASR):

```powershell
git clone https://github.com/MohammadSalehBadavar/tinyvoice && cd tinyvoice
powershell -ExecutionPolicy Bypass -File scripts\fetch-models.ps1   # -> models\fa.tzf, models\silero_vad.onnx
cd app
cargo build --release                                                # -> app\target\release\tinyvoice.exe + tinyvoice-agent.exe
```

Copy the two exes next to `models\` and `shortcut.txt`, then run `tinyvoice.exe` (or
`tinyvoice-agent.exe` for the hotkey).

### Dev tools

```powershell
cargo run --release --bin asr_test -- ..\sample.wav ..\models   # transcribe a WAV file
cargo run --release --bin render_test -- ..\docs\ui             # render the UI states
cargo build --release --features dev-fake                       # feed a WAV instead of the mic (TINYVOICE_FAKE_WAV)
```

## Performance

| Metric | Value |
|---|---|
| Model load (once) | ~0.25 s |
| Transcription speed (CPU, 4 threads) | ~15× faster than real time (20 s audio → 1.3 s) |
| RAM, app with model loaded | ~55 MB (private ~49 MB) |
| RAM, hotkey agent | ~7 MB (private ~1 MB) |
| Binary size | ~1.7 MB + ~0.35 MB (agent) |

## Privacy

No network code, no telemetry, no audio files: the recording lives in RAM only and the recognised text
exists only in the clipboard / the window you paste into. The only files written are the button position
(`%APPDATA%\TinyVoice\position.txt`) and an optional debug log when `TINYVOICE_LOG=1` is set.

## License & credits

- Project code: **Apache-2.0** (see [LICENSE](LICENSE)).
- Speech engine: [dkaraush/tinyasr](https://github.com/dkaraush/tinyasr) (Apache-2.0), vendored in `tinyasr/`.
- Models: [TelegramMessenger/TinyASR](https://huggingface.co/TelegramMessenger/TinyASR) on Hugging Face.

---

## نسخه‌ی فارسی (خلاصه)

**TinyVoice** یک دکمه‌ی شناور ۳۶ پیکسلی روی ویندوز است که گفتار فارسی را کاملاً محلی و آفلاین با مدل رسمی
[تینک‌ای‌اس‌آر تلگرام](https://huggingface.co/TelegramMessenger/TinyASR) به متن تبدیل و در محل نشانگر تایپ
Paste می‌کند. با کلید میانبر (پیش‌فرض `Fn+F4` — کلید میکروفون لپ‌تاپ) برنامه اجرا و ضبط شروع می‌شود و با
همان کلید کامل بسته می‌شود؛ برای توقف و Paste روی خود میکروفون کلیک کنید. کلید میانبر از فایل `shortcut.txt`
قابل تغییر است. هیچ سرویس ابری، Whisper یا Vosk در کار نیست؛ مدل `fa.tzf` تلگرام و موتور Rust رسمی آن
مستقیماً لینک شده‌اند. مصرف رم حدود ۵۵ مگابایت با مدل بارگذاری‌شده و سرعت تشخیص حدود ۱۵ برابر زمان واقعی روی CPU است.
