use sky_core::{OverlayCommand, OverlayTone, Point, Rect};
use tiny_skia::{Color, FillRule, LineCap, Paint, PathBuilder, Pixmap, Stroke, Transform};

#[derive(Debug, Clone)]
pub struct OverlayBuffer {
    pub width: u32,
    pub height: u32,
    /// Premultiplied RGBA bytes produced directly by tiny-skia.
    pub rgba_premul: Vec<u8>,
}

impl OverlayBuffer {
    /// Converts premultiplied RGBA into premultiplied BGRA (required by Win32 UpdateLayeredWindow).
    #[must_use]
    pub fn to_bgra_premul(&self) -> Vec<u8> {
        let mut out = self.rgba_premul.clone();
        for px in out.as_chunks_mut::<4>().0 {
            px.swap(0, 2);
        }
        out
    }
}

fn tone_rgb(tone: OverlayTone) -> (u8, u8, u8) {
    match tone {
        OverlayTone::SafeEmerald => (16, 185, 129),
        OverlayTone::GuideCyan => (56, 189, 248),
        OverlayTone::RiskAmber => (245, 158, 11),
    }
}

/// Renders click-through boxes, numbered badges, arrows, and virtual pointer via tiny-skia.
#[must_use]
pub fn render_overlay(width: u32, height: u32, commands: &[OverlayCommand]) -> OverlayBuffer {
    let w = width.max(1);
    let h = height.max(1);
    let mut pixmap = Pixmap::new(w, h).unwrap_or_else(|| Pixmap::new(1, 1).expect("1x1 pixmap"));

    for cmd in commands {
        match cmd {
            OverlayCommand::HighlightBox { rect, label, tone } => {
                let (r, g, b) = tone_rgb(*tone);
                draw_highlight_box(&mut pixmap, *rect, r, g, b);
                if let Some(txt) = label
                    && !txt.trim().is_empty()
                {
                    let badge_y = (rect.y - 24).max(4);
                    draw_text_pill(&mut pixmap, rect.x.max(4), badge_y, txt, (r, g, b));
                }
            }
            OverlayCommand::NumberedBadge { index, rect, tone } => {
                let (r, g, b) = tone_rgb(*tone);
                draw_highlight_box(&mut pixmap, *rect, r, g, b);
                let tag = index.to_string();
                draw_text_pill(&mut pixmap, rect.x.max(2), rect.y.max(2), &tag, (r, g, b));
            }
            OverlayCommand::Arrow { from, to, tone } => {
                let (r, g, b) = tone_rgb(*tone);
                draw_arrow(&mut pixmap, *from, *to, r, g, b);
            }
            OverlayCommand::VirtualCursor { pos, clicking } => {
                draw_virtual_cursor(&mut pixmap, *pos, *clicking);
            }
        }
    }

    OverlayBuffer {
        width: pixmap.width(),
        height: pixmap.height(),
        rgba_premul: pixmap.take(),
    }
}

fn draw_highlight_box(pixmap: &mut Pixmap, rect: Rect, r: u8, g: u8, b: u8) {
    if rect.width == 0 || rect.height == 0 {
        return;
    }
    let Some(trect) = tiny_skia::Rect::from_xywh(
        rect.x as f32,
        rect.y as f32,
        rect.width as f32,
        rect.height as f32,
    ) else {
        return;
    };

    let mut fill_paint = Paint::default();
    fill_paint.set_color(Color::from_rgba8(r, g, b, 34));
    fill_paint.anti_alias = true;
    pixmap.fill_rect(trect, &fill_paint, Transform::identity(), None);

    let mut pb = PathBuilder::new();
    pb.push_rect(trect);
    if let Some(path) = pb.finish() {
        let mut stroke_paint = Paint::default();
        stroke_paint.set_color(Color::from_rgba8(r, g, b, 235));
        stroke_paint.anti_alias = true;
        let stroke = Stroke {
            width: 2.5,
            ..Stroke::default()
        };
        pixmap.stroke_path(&path, &stroke_paint, &stroke, Transform::identity(), None);
    }
}

fn draw_arrow(pixmap: &mut Pixmap, from: Point, to: Point, r: u8, g: u8, b: u8) {
    let mut pb = PathBuilder::new();
    pb.move_to(from.x as f32, from.y as f32);
    pb.line_to(to.x as f32, to.y as f32);

    let dx = (to.x - from.x) as f32;
    let dy = (to.y - from.y) as f32;
    let len = (dx * dx + dy * dy).sqrt().max(1.0);
    let ux = dx / len;
    let uy = dy / len;
    let head_len = 14.0_f32;
    let left_x = to.x as f32 - head_len * (ux * 0.85 - uy * 0.5);
    let left_y = to.y as f32 - head_len * (uy * 0.85 + ux * 0.5);
    let right_x = to.x as f32 - head_len * (ux * 0.85 + uy * 0.5);
    let right_y = to.y as f32 - head_len * (uy * 0.85 - ux * 0.5);

    pb.move_to(to.x as f32, to.y as f32);
    pb.line_to(left_x, left_y);
    pb.move_to(to.x as f32, to.y as f32);
    pb.line_to(right_x, right_y);

    if let Some(path) = pb.finish() {
        let mut paint = Paint::default();
        paint.set_color(Color::from_rgba8(r, g, b, 245));
        paint.anti_alias = true;
        let stroke = Stroke {
            width: 3.0,
            line_cap: LineCap::Round,
            ..Stroke::default()
        };
        pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
    }
}

fn draw_virtual_cursor(pixmap: &mut Pixmap, pos: Point, clicking: bool) {
    let x = pos.x as f32;
    let y = pos.y as f32;

    if clicking {
        let mut pb = PathBuilder::new();
        pb.push_circle(x, y, 16.0);
        if let Some(ring) = pb.finish() {
            let mut ring_paint = Paint::default();
            ring_paint.set_color(Color::from_rgba8(56, 189, 248, 220));
            ring_paint.anti_alias = true;
            let stroke = Stroke {
                width: 2.5,
                ..Stroke::default()
            };
            pixmap.stroke_path(&ring, &ring_paint, &stroke, Transform::identity(), None);
        }
    }

    let mut pb = PathBuilder::new();
    pb.move_to(x, y);
    pb.line_to(x + 15.0, y + 11.0);
    pb.line_to(x + 7.5, y + 12.5);
    pb.line_to(x + 4.0, y + 19.5);
    pb.close();

    if let Some(path) = pb.finish() {
        let mut fill = Paint::default();
        fill.set_color(Color::from_rgba8(56, 189, 248, 255));
        fill.anti_alias = true;
        pixmap.fill_path(&path, &fill, FillRule::Winding, Transform::identity(), None);

        let mut border = Paint::default();
        border.set_color(Color::from_rgba8(10, 15, 28, 255));
        border.anti_alias = true;
        let stroke = Stroke {
            width: 1.5,
            ..Stroke::default()
        };
        pixmap.stroke_path(&path, &border, &stroke, Transform::identity(), None);
    }
}

fn draw_text_pill(pixmap: &mut Pixmap, x: i32, y: i32, text: &str, border_rgb: (u8, u8, u8)) {
    let clipped: String = text.chars().take(24).collect();
    let scale = 2i32;
    let char_adv = 4 * scale;
    let pill_w = (clipped.chars().count() as i32 * char_adv + 10).max(20) as f32;
    let pill_h = 18.0_f32;

    if let Some(bg_rect) = tiny_skia::Rect::from_xywh(x as f32, y as f32, pill_w, pill_h) {
        let mut bg = Paint::default();
        bg.set_color(Color::from_rgba8(11, 18, 32, 235));
        pixmap.fill_rect(bg_rect, &bg, Transform::identity(), None);

        let mut pb = PathBuilder::new();
        pb.push_rect(bg_rect);
        if let Some(path) = pb.finish() {
            let mut bpaint = Paint::default();
            bpaint.set_color(Color::from_rgba8(
                border_rgb.0,
                border_rgb.1,
                border_rgb.2,
                235,
            ));
            pixmap.stroke_path(
                &path,
                &bpaint,
                &Stroke {
                    width: 1.5,
                    ..Stroke::default()
                },
                Transform::identity(),
                None,
            );
        }
    }

    let mut text_paint = Paint::default();
    text_paint.set_color(Color::from_rgba8(248, 250, 252, 255));

    let mut cx = x + 5;
    let cy = y + 4;
    for ch in clipped.chars() {
        let rows = glyph_3x5(ch.to_ascii_uppercase());
        for (ry, row_bits) in rows.iter().enumerate() {
            for rx in 0..3 {
                if (row_bits >> (2 - rx)) & 1 == 1
                    && let Some(px) = tiny_skia::Rect::from_xywh(
                        (cx + rx * scale) as f32,
                        (cy + (ry as i32) * scale) as f32,
                        scale as f32,
                        scale as f32,
                    )
                {
                    pixmap.fill_rect(px, &text_paint, Transform::identity(), None);
                }
            }
        }
        cx += char_adv;
    }
}

fn glyph_3x5(c: char) -> [u8; 5] {
    match c {
        '0' => [0b111, 0b101, 0b101, 0b101, 0b111],
        '1' => [0b010, 0b110, 0b010, 0b010, 0b111],
        '2' => [0b111, 0b001, 0b111, 0b100, 0b111],
        '3' => [0b111, 0b001, 0b111, 0b001, 0b111],
        '4' => [0b101, 0b101, 0b111, 0b001, 0b001],
        '5' => [0b111, 0b100, 0b111, 0b001, 0b111],
        '6' => [0b111, 0b100, 0b111, 0b101, 0b111],
        '7' => [0b111, 0b001, 0b001, 0b010, 0b010],
        '8' => [0b111, 0b101, 0b111, 0b101, 0b111],
        '9' => [0b111, 0b101, 0b111, 0b001, 0b111],
        'A' => [0b010, 0b101, 0b111, 0b101, 0b101],
        'B' => [0b110, 0b101, 0b110, 0b101, 0b110],
        'C' => [0b111, 0b100, 0b100, 0b100, 0b111],
        'D' => [0b110, 0b101, 0b101, 0b101, 0b110],
        'E' => [0b111, 0b100, 0b110, 0b100, 0b111],
        'F' => [0b111, 0b100, 0b110, 0b100, 0b100],
        'G' => [0b111, 0b100, 0b101, 0b101, 0b111],
        'H' => [0b101, 0b101, 0b111, 0b101, 0b101],
        'I' => [0b111, 0b010, 0b010, 0b010, 0b111],
        'K' => [0b101, 0b101, 0b110, 0b101, 0b101],
        'L' => [0b100, 0b100, 0b100, 0b100, 0b111],
        'M' => [0b101, 0b111, 0b111, 0b101, 0b101],
        'N' => [0b101, 0b111, 0b111, 0b111, 0b101],
        'O' => [0b111, 0b101, 0b101, 0b101, 0b111],
        'P' => [0b111, 0b101, 0b111, 0b100, 0b100],
        'R' => [0b111, 0b101, 0b110, 0b101, 0b101],
        'S' => [0b111, 0b100, 0b111, 0b001, 0b111],
        'T' => [0b111, 0b010, 0b010, 0b010, 0b010],
        'U' => [0b101, 0b101, 0b101, 0b101, 0b111],
        'V' => [0b101, 0b101, 0b101, 0b101, 0b010],
        'W' => [0b101, 0b101, 0b111, 0b111, 0b101],
        'X' => [0b101, 0b101, 0b010, 0b101, 0b101],
        'Y' => [0b101, 0b101, 0b010, 0b010, 0b010],
        '-' => [0b000, 0b000, 0b111, 0b000, 0b000],
        ':' => [0b000, 0b010, 0b000, 0b010, 0b000],
        ' ' => [0b000, 0b000, 0b000, 0b000, 0b000],
        _ => [0b000, 0b111, 0b101, 0b111, 0b000],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sky_core::OverlayTone;

    #[test]
    fn renders_non_empty_pixels_for_highlight_and_cursor() {
        let cmds = vec![
            OverlayCommand::HighlightBox {
                rect: Rect {
                    x: 20,
                    y: 40,
                    width: 120,
                    height: 36,
                },
                label: Some("CLICK SAVE".to_string()),
                tone: OverlayTone::SafeEmerald,
            },
            OverlayCommand::VirtualCursor {
                pos: Point { x: 80, y: 58 },
                clicking: true,
            },
        ];
        let buf = render_overlay(320, 180, &cmds);
        assert_eq!(buf.rgba_premul.len(), 320 * 180 * 4);
        assert!(buf.rgba_premul.iter().any(|&v| v > 0));
    }
}
