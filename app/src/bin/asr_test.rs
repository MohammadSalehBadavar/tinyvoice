//! Development harness: transcribe a 16 kHz mono WAV file with the bundled models.
//!
//!   cargo run --release --bin asr_test -- <file.wav> [models-dir]

use std::env;
use std::fs;
use std::time::Instant;

use tinyasr::{Models, Transcription, DEFAULT_BEAM};

fn read_wav(path: &str) -> Result<(Vec<f32>, u32, u16), String> {
    let data = fs::read(path).map_err(|e| e.to_string())?;
    if &data[0..4] != b"RIFF" || &data[8..12] != b"WAVE" {
        return Err("not a RIFF/WAVE file".into());
    }
    let mut pos = 12usize;
    let mut rate = 0u32;
    let mut channels = 0u16;
    let mut bits = 0u16;
    let mut format = 0u16;
    let mut samples: Vec<f32> = Vec::new();
    while pos + 8 <= data.len() {
        let id = &data[pos..pos + 4];
        let size = u32::from_le_bytes(data[pos + 4..pos + 8].try_into().unwrap()) as usize;
        let body = &data[pos + 8..(pos + 8 + size).min(data.len())];
        if id == b"fmt " {
            format = u16::from_le_bytes(body[0..2].try_into().unwrap());
            channels = u16::from_le_bytes(body[2..4].try_into().unwrap());
            rate = u32::from_le_bytes(body[4..8].try_into().unwrap());
            bits = u16::from_le_bytes(body[14..16].try_into().unwrap());
            if format == 0xFFFE && body.len() >= 26 {
                format = u16::from_le_bytes(body[24..26].try_into().unwrap());
            }
        } else if id == b"data" {
            if format == 3 && bits == 32 {
                for c in body.chunks_exact(4) {
                    samples.push(f32::from_le_bytes(c.try_into().unwrap()));
                }
            } else if format == 1 && bits == 16 {
                for c in body.chunks_exact(2) {
                    samples.push(i16::from_le_bytes(c.try_into().unwrap()) as f32 / 32768.0);
                }
            } else if format == 1 && bits == 24 {
                for c in body.chunks_exact(3) {
                    let raw = (c[0] as i32) | ((c[1] as i32) << 8) | ((c[2] as i32) << 16);
                    let v = if raw & 0x800000 != 0 { raw | !0xFFFFFF } else { raw };
                    samples.push(v as f32 / 8388608.0);
                }
            } else {
                return Err(format!("unsupported wav: format={format} bits={bits}"));
            }
        }
        pos += 8 + size + (size & 1);
    }
    if channels > 1 {
        let ch = channels as usize;
        samples = samples
            .chunks_exact(ch)
            .map(|frame| frame.iter().sum::<f32>() / ch as f32)
            .collect();
    }
    Ok((samples, rate, channels))
}

fn main() {
    let args: Vec<String> = env::args().collect();
    if args.len() < 2 {
        eprintln!("usage: asr_test <file.wav> [models-dir]");
        std::process::exit(2);
    }
    let dir = args.get(2).cloned().unwrap_or_else(|| "../models".to_string());
    let (pcm, rate, _) = read_wav(&args[1]).expect("wav");
    eprintln!("audio: {} samples @ {} Hz ({:.2} s)", pcm.len(), rate, pcm.len() as f32 / rate as f32);
    if rate != 16_000 {
        eprintln!("warning: input must be 16 kHz (convert with ffmpeg -ar 16000 -ac 1)");
    }

    let t0 = Instant::now();
    let mut models = Models::load_file(format!("{dir}/fa.tzf"), format!("{dir}/silero_vad.onnx")).expect("models");
    eprintln!("models loaded in {:.2} s; languages: {:?}", t0.elapsed().as_secs_f32(), models.langs());
    models.set_threads(std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1));

    let t1 = Instant::now();
    let mut t = Transcription::new(&models, "fa", DEFAULT_BEAM).expect("transcription");
    t.push(&pcm);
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
    let dur = t.duration();
    eprintln!("transcribed {:.2} s in {:.2} s ({:.1}x real time)", dur, t1.elapsed().as_secs_f32(), dur / t1.elapsed().as_secs_f32());
    println!("{}", text.trim());
}
