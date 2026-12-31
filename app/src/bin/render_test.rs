//! Development harness: renders each UI state to a PNG for visual inspection.

#[path = "../ui.rs"]
mod ui;

use tiny_skia::Pixmap;

fn main() {
    let out = std::env::args().nth(1).unwrap_or_else(|| ".".to_string());
    let scale = 3.0f32;
    let states = [
        ("idle", ui::Visual::Idle, 0.0f32, 0.0f32),
        ("recording", ui::Visual::Recording, 0.4, 0.6),
        ("processing", ui::Visual::Processing, 0.3, 0.0),
        ("notice_copied", ui::Visual::Notice(ui::Notice::Copied), 0.0, 0.0),
        ("notice_error", ui::Visual::Notice(ui::Notice::Error), 0.0, 0.0),
        ("notice_empty", ui::Visual::Notice(ui::Notice::Empty), 0.0, 0.0),
    ];
    for (name, visual, t, level) in states {
        let (lw, lh) = ui::window_size(visual);
        let (pw, ph) = ((lw * scale).ceil() as u32, (lh * scale).ceil() as u32);
        let mut pix = Pixmap::new(pw, ph).unwrap();
        ui::render(&mut pix, scale, visual, t, level);
        let path = format!("{out}/{name}.png");
        pix.save_png(&path).unwrap();
        println!("{path} {pw}x{ph}");
    }
}
