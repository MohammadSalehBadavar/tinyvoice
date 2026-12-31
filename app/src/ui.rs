use tiny_skia::{Color, FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap, Stroke, Transform};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Notice {
    Copied,
    Empty,
    Error,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Visual {
    Idle,
    Recording,
    Processing,
    Notice(Notice),
}

/// Shadow margin around the visible button, in logical pixels.
pub const PAD: f32 = 4.0;
/// The round button.
pub const BUTTON: f32 = 36.0;
/// The expanded pill shown while recording.
pub const PILL_W: f32 = 108.0;

pub fn content_size(v: Visual) -> (f32, f32) {
    match v {
        Visual::Recording => (PILL_W, BUTTON),
        _ => (BUTTON, BUTTON),
    }
}

/// Window size in logical pixels (button plus shadow margin).
pub fn window_size(v: Visual) -> (f32, f32) {
    let (w, h) = content_size(v);
    (w + 2.0 * PAD, h + 2.0 * PAD)
}

const BG: (u8, u8, u8, u8) = (21, 23, 29, 232);
const ICON: (u8, u8, u8, u8) = (232, 235, 242, 255);
const RED: (u8, u8, u8, u8) = (255, 86, 86, 255);
const BLUE: (u8, u8, u8, u8) = (128, 172, 255, 255);
const GREEN: (u8, u8, u8, u8) = (92, 209, 140, 255);
const AMBER: (u8, u8, u8, u8) = (255, 186, 84, 255);

fn paint(rgba: (u8, u8, u8, u8)) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color_rgba8(rgba.0, rgba.1, rgba.2, rgba.3);
    p.anti_alias = true;
    p
}

fn round_rect_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<Path> {
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let r = r.min(w / 2.0).min(h / 2.0);
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.quad_to(x + w, y, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.quad_to(x + w, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.quad_to(x, y + h, x, y + h - r);
    pb.line_to(x, y + r);
    pb.quad_to(x, y, x + r, y);
    pb.close();
    pb.finish()
}

fn circle_path(cx: f32, cy: f32, r: f32) -> Option<Path> {
    let mut pb = PathBuilder::new();
    pb.push_circle(cx, cy, r);
    pb.finish()
}

fn arc_path(cx: f32, cy: f32, r: f32, start: f32, sweep: f32) -> Option<Path> {
    let mut pb = PathBuilder::new();
    let n = ((sweep.abs() / std::f32::consts::FRAC_PI_2).ceil() as usize).max(1);
    let step = sweep / n as f32;
    let k = 4.0 / 3.0 * (step / 4.0).tan();
    let mut a = start;
    pb.move_to(cx + r * a.cos(), cy + r * a.sin());
    for _ in 0..n {
        let b = a + step;
        let (sa, ca) = a.sin_cos();
        let (sb, cb) = b.sin_cos();
        pb.cubic_to(
            cx + r * (ca - k * sa),
            cy + r * (sa + k * ca),
            cx + r * (cb + k * sb),
            cy + r * (sb - k * cb),
            cx + r * cb,
            cy + r * sb,
        );
        a = b;
    }
    pb.finish()
}

fn fill(pix: &mut Pixmap, path: &Option<Path>, p: &Paint, tr: Transform) {
    if let Some(path) = path {
        pix.fill_path(path, p, FillRule::Winding, tr, None);
    }
}

fn stroke(pix: &mut Pixmap, path: &Option<Path>, p: &Paint, width: f32, tr: Transform) {
    if let Some(path) = path {
        let s = Stroke { width, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Stroke::default() };
        pix.stroke_path(path, p, &s, tr, None);
    }
}

fn draw_mic(pix: &mut Pixmap, tr: Transform, cx: f32, cy: f32, size: f32, rgba: (u8, u8, u8, u8)) {
    let k = size / 16.0;
    let ox = cx - 8.0 * k;
    let oy = cy - 8.0 * k;

    let capsule = round_rect_path(ox + 6.2 * k, oy + 1.4 * k, 3.6 * k, 7.2 * k, 1.8 * k);
    fill(pix, &capsule, &paint(rgba), tr);

    let mut pb = PathBuilder::new();
    pb.move_to(ox + 4.2 * k, oy + 7.4 * k);
    pb.cubic_to(ox + 4.2 * k, oy + 9.5 * k, ox + 5.9 * k, oy + 11.2 * k, ox + 8.0 * k, oy + 11.2 * k);
    pb.cubic_to(ox + 10.1 * k, oy + 11.2 * k, ox + 11.8 * k, oy + 9.5 * k, ox + 11.8 * k, oy + 7.4 * k);
    pb.move_to(ox + 8.0 * k, oy + 11.2 * k);
    pb.line_to(ox + 8.0 * k, oy + 13.5 * k);
    pb.move_to(ox + 6.5 * k, oy + 13.5 * k);
    pb.line_to(ox + 9.5 * k, oy + 13.5 * k);
    let stand = pb.finish();
    stroke(pix, &stand, &paint(rgba), 1.55 * k, tr);
}

/// Draws one frame. `t` is seconds since the current visual started, `level` is the
/// smoothed microphone level (0..1).
pub fn render(pix: &mut Pixmap, scale: f32, visual: Visual, t: f32, level: f32) {
    pix.fill(Color::TRANSPARENT);
    let tr = Transform::from_scale(scale, scale);
    let (cw, ch) = content_size(visual);
    let r = ch / 2.0;

    // soft, very subtle shadow
    for (i, e) in [1.0f32, 2.0, 3.0].into_iter().enumerate() {
        let alpha = 9 - i as u8 * 3;
        let p = round_rect_path(PAD - e, PAD - e + 0.5, cw + 2.0 * e, ch + 2.0 * e, r + e);
        fill(pix, &p, &paint((0, 0, 0, alpha)), tr);
    }

    // body
    let body = round_rect_path(PAD, PAD, cw, ch, r);
    fill(pix, &body, &paint(BG), tr);

    // hairline border
    let border = Paint { anti_alias: true, ..paint((255, 255, 255, 26)) };
    stroke(pix, &body, &border, 1.0, tr);

    match visual {
        Visual::Idle => {
            draw_mic(pix, tr, PAD + cw / 2.0, PAD + ch / 2.0, 17.0, ICON);
        }
        Visual::Recording => {
            let (mx, my) = (PAD + 18.0, PAD + ch / 2.0);
            // pulsing red halo behind the microphone
            let pulse = 0.5 - 0.5 * (t * 2.0 * std::f32::consts::PI / 1.6).cos();
            let halo_r = 9.0 + pulse * 3.5;
            fill(pix, &circle_path(mx, my, halo_r), &paint((RED.0, RED.1, RED.2, 30 + (pulse * 45.0) as u8)), tr);
            draw_mic(pix, tr, mx, my, 16.0, ICON);

            // live level meter
            let n = 6;
            let x0 = PAD + 40.0;
            let w = 4.0;
            let gap = 6.4;
            let cy = PAD + ch / 2.0;
            for i in 0..n {
                let phase = i as f32 * 1.13;
                let shape = 0.55 + 0.45 * (t * 5.5 + phase).sin().abs();
                let l = (level * shape).clamp(0.0, 1.0);
                let h = 3.0 + l * 17.0;
                let x = x0 + i as f32 * (w + gap);
                let p = round_rect_path(x, cy - h / 2.0, w, h, w / 2.0);
                let a = (110.0 + 110.0 * l) as u8;
                fill(pix, &p, &paint((RED.0, RED.1, RED.2, a)), tr);
            }
        }
        Visual::Processing => {
            let (cx, cy) = (PAD + cw / 2.0, PAD + ch / 2.0);
            stroke(pix, &circle_path(cx, cy, 7.0), &paint((255, 255, 255, 22)), 2.0, tr);
            let a0 = t * std::f32::consts::TAU / 0.9;
            let arc = arc_path(cx, cy, 7.0, a0, 4.2);
            stroke(pix, &arc, &paint(BLUE), 2.0, tr);
        }
        Visual::Notice(kind) => {
            let (cx, cy) = (PAD + cw / 2.0, PAD + ch / 2.0);
            match kind {
                Notice::Copied => {
                    let mut pb = PathBuilder::new();
                    pb.move_to(cx - 6.5, cy + 0.3);
                    pb.line_to(cx - 2.2, cy + 4.6);
                    pb.line_to(cx + 6.5, cy - 4.2);
                    let check = pb.finish();
                    stroke(pix, &check, &paint(GREEN), 2.0, tr);
                }
                Notice::Empty | Notice::Error => {
                    let c = if matches!(kind, Notice::Error) { RED } else { AMBER };
                    let bar = round_rect_path(cx - 0.9, cy - 7.0, 1.8, 8.2, 0.9);
                    fill(pix, &bar, &paint(c), tr);
                    fill(pix, &circle_path(cx, cy + 5.2, 1.25), &paint(c), tr);
                }
            }
        }
    }
}
