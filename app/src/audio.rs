use std::ffi::c_void;
use std::mem::transmute;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use windows_sys::core::GUID;
use windows_sys::Win32::Media::Audio::WAVEFORMATEX;
use windows_sys::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED};

pub const TARGET_RATE: u32 = 16_000;

const CLSID_MM_DEVICE_ENUMERATOR: GUID = GUID {
    data1: 0xBCDE0395,
    data2: 0xE52F,
    data3: 0x467C,
    data4: [0x8E, 0x3D, 0xC4, 0x57, 0x92, 0x91, 0x69, 0x2E],
};
const IID_IMM_DEVICE_ENUMERATOR: GUID = GUID {
    data1: 0xA95664D2,
    data2: 0x9614,
    data3: 0x4F35,
    data4: [0xA7, 0x46, 0xDE, 0x8D, 0xB6, 0x36, 0x17, 0xE6],
};
const IID_IAUDIO_CLIENT: GUID = GUID {
    data1: 0x1CB9AD4C,
    data2: 0xDBFA,
    data3: 0x4C32,
    data4: [0xB1, 0x78, 0xC2, 0xF5, 0x68, 0xA7, 0x03, 0xB2],
};
const IID_IAUDIO_CAPTURE_CLIENT: GUID = GUID {
    data1: 0xC8ADBD64,
    data2: 0xE71E,
    data3: 0x48A0,
    data4: [0xA4, 0xDE, 0x18, 0x5C, 0x39, 0x5C, 0xD3, 0x17],
};

const E_CAPTURE: i32 = 1;
const E_CONSOLE: i32 = 0;
const SHARED_MODE: i32 = 0;

type Hr = i32;

unsafe fn vtbl(this: *mut c_void) -> *const *const c_void {
    *(this as *const *const *const c_void)
}

unsafe fn release(this: *mut c_void) {
    if !this.is_null() {
        let f: unsafe extern "system" fn(*mut c_void) -> u32 = transmute(*vtbl(this).add(2));
        f(this);
    }
}

/// A running WASAPI capture on the default microphone.
pub struct Recording {
    stop: Arc<AtomicBool>,
    level: Arc<AtomicU32>,
    join: Option<JoinHandle<Vec<f32>>>,
}

impl Recording {
    /// Smoothed input level (0..1) for the UI meter.
    pub fn level(&self) -> f32 {
        f32::from_bits(self.level.load(Ordering::Relaxed))
    }

    /// Stops capturing and returns the recording as 16 kHz mono floats.
    pub fn stop(mut self) -> Vec<f32> {
        self.stop.store(true, Ordering::SeqCst);
        self.join.take().map(|j| j.join().unwrap_or_default()).unwrap_or_default()
    }
}

/// Opens the default capture device and starts recording.
pub fn start() -> Result<Recording, String> {
    #[cfg(feature = "dev-fake")]
    if let Some(path) = std::env::var_os("TINYVOICE_FAKE_WAV") {
        return start_fake(std::path::PathBuf::from(path));
    }
    let stop = Arc::new(AtomicBool::new(false));
    let level = Arc::new(AtomicU32::new(0));
    let (tx, rx) = mpsc::channel::<Result<(), String>>();
    let (stop_worker, level_worker) = (stop.clone(), level.clone());

    let tx_ready = tx.clone();
    let join = thread::spawn(move || {
        let mut out: Vec<f32> = Vec::new();
        let mut announced = false;
        let result = capture(&stop_worker, &level_worker, &mut |pcm| out = pcm, &mut |r| {
            announced = true;
            let _ = tx_ready.send(r);
        });
        if !announced {
            let _ = tx.send(result);
        }
        out
    });

    match rx.recv_timeout(Duration::from_secs(6)) {
        Ok(Ok(())) => Ok(Recording { stop, level, join: Some(join) }),
        Ok(Err(e)) => {
            let _ = join.join();
            Err(e)
        }
        Err(_) => {
            stop.store(true, Ordering::SeqCst);
            let _ = join.join();
            Err("microphone did not start".to_string())
        }
    }
}

fn capture(
    stop: &AtomicBool,
    level: &AtomicU32,
    done: &mut dyn FnMut(Vec<f32>),
    ready: &mut dyn FnMut(Result<(), String>),
) -> Result<(), String> {
    unsafe {
        let _ = CoInitializeEx(ptr::null_mut(), COINIT_MULTITHREADED as u32);

        let mut enumerator: *mut c_void = ptr::null_mut();
        let hr = CoCreateInstance(
            &CLSID_MM_DEVICE_ENUMERATOR,
            ptr::null_mut(),
            CLSCTX_ALL,
            &IID_IMM_DEVICE_ENUMERATOR,
            &mut enumerator,
        );
        if hr < 0 || enumerator.is_null() {
            let msg = format!("audio device enumerator failed (0x{hr:08X})");
            ready(Err(msg.clone()));
            return Err(msg);
        }

        let mut device: *mut c_void = ptr::null_mut();
        let get_default: unsafe extern "system" fn(*mut c_void, i32, i32, *mut *mut c_void) -> Hr =
            transmute(*vtbl(enumerator).add(4));
        let hr = get_default(enumerator, E_CAPTURE, E_CONSOLE, &mut device);
        release(enumerator);
        if hr < 0 || device.is_null() {
            ready(Err("no microphone found".to_string()));
            return Err("no microphone".to_string());
        }

        let mut client: *mut c_void = ptr::null_mut();
        let activate: unsafe extern "system" fn(*mut c_void, *const GUID, u32, *mut c_void, *mut *mut c_void) -> Hr =
            transmute(*vtbl(device).add(3));
        let hr = activate(device, &IID_IAUDIO_CLIENT, CLSCTX_ALL, ptr::null_mut(), &mut client);
        release(device);
        if hr < 0 || client.is_null() {
            ready(Err("microphone is unavailable".to_string()));
            return Err("microphone unavailable".to_string());
        }

        let mut fmt: *mut WAVEFORMATEX = ptr::null_mut();
        let get_mix_format: unsafe extern "system" fn(*mut c_void, *mut *mut WAVEFORMATEX) -> Hr =
            transmute(*vtbl(client).add(8));
        let hr = get_mix_format(client, &mut fmt);
        if hr < 0 || fmt.is_null() {
            release(client);
            ready(Err("microphone format is unavailable".to_string()));
            return Err("format".to_string());
        }
        let wfx = *fmt;
        let rate = wfx.nSamplesPerSec;
        let channels = wfx.nChannels as usize;
        let bits = wfx.wBitsPerSample;
        let extensible = wfx.wFormatTag == 0xFFFE;
        let is_float = wfx.wFormatTag == 3 || (extensible && bits == 32);
        if rate == 0 || channels == 0 || (!is_float && !matches!(bits, 16 | 24 | 32)) {
            release(client);
            ready(Err("unsupported microphone format".to_string()));
            return Err("format".to_string());
        }

        let initialize: unsafe extern "system" fn(*mut c_void, i32, u32, i64, i64, *const WAVEFORMATEX, *const GUID) -> Hr =
            transmute(*vtbl(client).add(3));
        let hr = initialize(client, SHARED_MODE, 0, 0, 0, fmt, ptr::null());
        let tag = wfx.wFormatTag;
        crate::log(&format!("audio: mix format tag={tag:#x} ch={channels} rate={rate} bits={bits} init=0x{hr:08X}"));
        if hr < 0 {
            release(client);
            ready(Err(format!("microphone could not start (0x{hr:08X})")));
            return Err("initialize".to_string());
        }

        let mut capture_client: *mut c_void = ptr::null_mut();
        let get_service: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> Hr =
            transmute(*vtbl(client).add(14));
        let hr = get_service(client, &IID_IAUDIO_CAPTURE_CLIENT, &mut capture_client);
        crate::log(&format!("audio: get_service hr=0x{hr:08X}"));
        if hr < 0 || capture_client.is_null() {
            release(client);
            ready(Err(format!("microphone service failed (0x{hr:08X})")));
            return Err("service".to_string());
        }

        let start: unsafe extern "system" fn(*mut c_void) -> Hr = transmute(*vtbl(client).add(10));
        let hr = start(client);
        crate::log(&format!("audio: start hr=0x{hr:08X}"));
        if hr < 0 {
            release(capture_client);
            release(client);
            ready(Err(format!("microphone could not start (0x{hr:08X})")));
            return Err("start".to_string());
        }
        // the device is live: let the UI switch to the recording state
        ready(Ok(()));

        let get_buffer: unsafe extern "system" fn(*mut c_void, *mut *mut u8, *mut u32, *mut u32, *mut u64, *mut u64) -> Hr =
            transmute(*vtbl(capture_client).add(3));
        let release_buffer: unsafe extern "system" fn(*mut c_void, u32) -> Hr = transmute(*vtbl(capture_client).add(4));
        let next_packet: unsafe extern "system" fn(*mut c_void, *mut u32) -> Hr = transmute(*vtbl(capture_client).add(5));

        let mut samples: Vec<f32> = Vec::with_capacity(rate as usize * 20);
        let mut smooth = 0.0f32;

        loop {
            let mut packet = 0u32;
            let mut got_packet = false;
            if next_packet(capture_client, &mut packet) >= 0 {
                while packet > 0 {
                    let mut data: *mut u8 = ptr::null_mut();
                    let mut frames = 0u32;
                    let mut flags = 0u32;
                    if get_buffer(capture_client, &mut data, &mut frames, &mut flags, ptr::null_mut(), ptr::null_mut()) < 0 {
                        break;
                    }
                    got_packet = true;
                    let silent = flags & 2 != 0; // AUDCLNT_BUFFERFLAGS_SILENT
                    let mut sum_sq = 0f64;
                    let n = frames as usize;
                    if silent || data.is_null() {
                        samples.extend(std::iter::repeat(0.0).take(n));
                    } else if is_float {
                        let p = data as *const f32;
                        for i in 0..n {
                            let mut s = 0f32;
                            for c in 0..channels {
                                s += *p.add(i * channels + c);
                            }
                            let v = s / channels as f32;
                            sum_sq += (v as f64) * (v as f64);
                            samples.push(v);
                        }
                    } else if bits == 16 {
                        let p = data as *const i16;
                        for i in 0..n {
                            let mut s = 0f32;
                            for c in 0..channels {
                                s += *p.add(i * channels + c) as f32 / 32768.0;
                            }
                            let v = s / channels as f32;
                            sum_sq += (v as f64) * (v as f64);
                            samples.push(v);
                        }
                    } else if bits == 32 {
                        let p = data as *const i32;
                        for i in 0..n {
                            let mut s = 0f32;
                            for c in 0..channels {
                                s += *p.add(i * channels + c) as f32 / 2147483648.0;
                            }
                            let v = s / channels as f32;
                            sum_sq += (v as f64) * (v as f64);
                            samples.push(v);
                        }
                    } else {
                        for i in 0..n {
                            let mut s = 0f32;
                            for c in 0..channels {
                                let o = (i * channels + c) * 3;
                                let raw = (*data.add(o) as i32)
                                    | ((*data.add(o + 1) as i32) << 8)
                                    | ((*data.add(o + 2) as i32) << 16);
                                let v24 = if raw & 0x800000 != 0 { raw | !0xFFFFFF } else { raw };
                                s += v24 as f32 / 8388608.0;
                            }
                            let v = s / channels as f32;
                            sum_sq += (v as f64) * (v as f64);
                            samples.push(v);
                        }
                    }
                    release_buffer(capture_client, frames);

                    let rms = (sum_sq / n.max(1) as f64).sqrt() as f32;
                    let norm = (rms * 14.0).min(1.0);
                    smooth += (norm - smooth) * if norm > smooth { 0.55 } else { 0.18 };
                    level.store(smooth.to_bits(), Ordering::Relaxed);

                    if next_packet(capture_client, &mut packet) < 0 {
                        break;
                    }
                }
            }
            if !got_packet {
                smooth *= 0.8;
                level.store(smooth.to_bits(), Ordering::Relaxed);
            }
            if stop.load(Ordering::Relaxed) {
                break;
            }
            thread::sleep(Duration::from_millis(4));
        }

        let stop_stream: unsafe extern "system" fn(*mut c_void) -> Hr = transmute(*vtbl(client).add(11));
        stop_stream(client);
        release(capture_client);
        release(client);

        done(resample(&samples, rate));
        Ok(())
    }
}

/// Box-filter resampling of mono floats to 16 kHz.
pub fn resample(input: &[f32], in_rate: u32) -> Vec<f32> {
    if in_rate == 0 || input.is_empty() {
        return Vec::new();
    }
    if in_rate == TARGET_RATE {
        return input.to_vec();
    }
    let ratio = in_rate as f64 / TARGET_RATE as f64;
    let out_len = (input.len() as f64 / ratio) as usize;
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let start = ((i as f64 * ratio) as usize).min(input.len());
        let end = (((i as f64 + 1.0) * ratio) as usize).min(input.len()).max((start + 1).min(input.len()));
        let slice = &input[start..end];
        let sum: f32 = slice.iter().sum();
        out.push(if slice.is_empty() { 0.0 } else { sum / slice.len() as f32 });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::resample;

    #[test]
    fn resample_halves_length() {
        let input: Vec<f32> = (0..48000).map(|i| (i as f32 / 48000.0).sin()).collect();
        let out = resample(&input, 48000);
        assert_eq!(out.len(), 16000);
    }
}

#[cfg(feature = "dev-fake")]
fn start_fake(path: std::path::PathBuf) -> Result<Recording, String> {
    let pcm = read_wav_16k(&path)?;
    let stop = Arc::new(AtomicBool::new(false));
    let level = Arc::new(AtomicU32::new(0));
    let (stop_worker, level_worker) = (stop.clone(), level.clone());
    let seconds = (pcm.len() as f32 / TARGET_RATE as f32).max(0.2);
    let join = thread::spawn(move || {
        let t0 = std::time::Instant::now();
        while !stop_worker.load(Ordering::Relaxed) {
            let t = t0.elapsed().as_secs_f32();
            let v = (t * 9.0).sin().abs() * 0.75 + 0.15 + (t / seconds).min(1.0) * 0.1;
            level_worker.store(v.to_bits(), Ordering::Relaxed);
            thread::sleep(Duration::from_millis(30));
        }
        pcm
    });
    Ok(Recording { stop, level, join: Some(join) })
}

#[cfg(feature = "dev-fake")]
fn read_wav_16k(path: &std::path::Path) -> Result<Vec<f32>, String> {
    let data = std::fs::read(path).map_err(|e| e.to_string())?;
    if data.len() < 44 || &data[0..4] != b"RIFF" {
        return Err("not a wav file".into());
    }
    let mut pos = 12usize;
    let mut samples = Vec::new();
    while pos + 8 <= data.len() {
        let id = &data[pos..pos + 4];
        let size = u32::from_le_bytes(data[pos + 4..pos + 8].try_into().unwrap()) as usize;
        let body = &data[pos + 8..(pos + 8 + size).min(data.len())];
        if id == b"data" {
            for c in body.chunks_exact(2) {
                samples.push(i16::from_le_bytes(c.try_into().unwrap()) as f32 / 32768.0);
            }
        }
        pos += 8 + size + (size & 1);
    }
    Ok(samples)
}
