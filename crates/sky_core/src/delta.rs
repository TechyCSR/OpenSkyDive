use crate::types::{CapturedFrame, Point, Rect};

/// Computes fast sampled pixel change ratio in [0.0, 1.0] across 4-byte RGBA/BGRA frames.
#[must_use]
pub fn compute_frame_delta_ratio(
    prev: &[u8],
    next: &[u8],
    width: u32,
    height: u32,
    sample_stride_px: usize,
) -> f32 {
    let expected = (width as usize)
        .saturating_mul(height as usize)
        .saturating_mul(4);
    if expected == 0 || prev.len() < expected || next.len() < expected || prev.len() != next.len() {
        return 1.0;
    }

    let step = sample_stride_px.max(1) * 4;
    let mut sampled = 0usize;
    let mut changed = 0usize;

    let mut i = 0usize;
    while i + 3 < expected {
        let dr = prev[i].abs_diff(next[i]);
        let dg = prev[i + 1].abs_diff(next[i + 1]);
        let db = prev[i + 2].abs_diff(next[i + 2]);
        if dr > 14 || dg > 14 || db > 14 {
            changed += 1;
        }
        sampled += 1;
        i += step;
    }

    if sampled == 0 {
        1.0
    } else {
        changed as f32 / sampled as f32
    }
}

#[must_use]
pub fn should_emit_frame(delta_ratio: f32, threshold: f32) -> bool {
    delta_ratio >= threshold
}

/// Computes a clamped high-DPI zoom rectangle around small UI targets.
#[must_use]
pub fn compute_crop_rect(target: Point, screen_w: u32, screen_h: u32, crop_size: u32) -> Rect {
    let w = crop_size.min(screen_w.max(1));
    let h = crop_size.min(screen_h.max(1));
    let half_w = (w as i32) / 2;
    let half_h = (h as i32) / 2;

    let max_x = screen_w.saturating_sub(w) as i32;
    let max_y = screen_h.saturating_sub(h) as i32;

    Rect {
        x: (target.x - half_w).clamp(0, max_x),
        y: (target.y - half_h).clamp(0, max_y),
        width: w,
        height: h,
    }
}

/// Extracts a bounds-clamped sub-frame around `rect` for high-DPI verification without modifying format.
#[must_use]
pub fn crop_frame(frame: &CapturedFrame, rect: Rect) -> Option<CapturedFrame> {
    if frame.width == 0 || frame.height == 0 || rect.width == 0 || rect.height == 0 {
        return None;
    }
    let expected_len = (frame.width as usize)
        .checked_mul(frame.height as usize)?
        .checked_mul(4)?;
    if frame.pixels.len() < expected_len {
        return None;
    }

    let x0 = rect.x.max(0) as u32;
    let y0 = rect.y.max(0) as u32;
    if x0 >= frame.width || y0 >= frame.height {
        return None;
    }

    let w = rect.width.min(frame.width - x0);
    let h = rect.height.min(frame.height - y0);
    if w == 0 || h == 0 {
        return None;
    }

    let src_stride = (frame.width as usize) * 4;
    let copy_bytes = (w as usize) * 4;
    let mut pixels = Vec::with_capacity((w as usize) * (h as usize) * 4);
    for row in y0..(y0 + h) {
        let start = (row as usize) * src_stride + (x0 as usize) * 4;
        pixels.extend_from_slice(&frame.pixels[start..start + copy_bytes]);
    }

    Some(CapturedFrame {
        width: w,
        height: h,
        scale_factor: frame.scale_factor,
        captured_at_ms: frame.captured_at_ms,
        format: frame.format,
        pixels,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::PixelFormat;

    #[test]
    fn identical_frames_skip_upload_and_changed_frames_trigger() {
        let a = vec![24u8; 64 * 64 * 4];
        let mut b = a.clone();
        assert!(!should_emit_frame(
            compute_frame_delta_ratio(&a, &b, 64, 64, 4),
            0.005
        ));
        for px in b[0..4000].as_chunks_mut::<4>().0 {
            px[0] = 240;
            px[1] = 240;
            px[2] = 240;
        }
        assert!(should_emit_frame(
            compute_frame_delta_ratio(&a, &b, 64, 64, 4),
            0.005
        ));
    }

    #[test]
    fn crop_rect_clamps_to_screen_bounds() {
        let r = compute_crop_rect(Point { x: 10, y: 10 }, 1920, 1080, 240);
        assert_eq!(r.x, 0);
        assert_eq!(r.y, 0);
        assert_eq!(r.width, 240);

        let r2 = compute_crop_rect(Point { x: 1915, y: 1075 }, 1920, 1080, 240);
        assert_eq!(r2.x, 1920 - 240);
        assert_eq!(r2.y, 1080 - 240);
    }

    #[test]
    fn crop_frame_slices_expected_pixels() {
        let mut pixels = vec![0u8; 10 * 10 * 4];
        // Mark pixel (4, 3) uniquely.
        let idx = (3 * 10 + 4) * 4;
        pixels[idx] = 42;
        pixels[idx + 1] = 99;
        pixels[idx + 2] = 17;
        pixels[idx + 3] = 255;

        let frame = CapturedFrame {
            width: 10,
            height: 10,
            scale_factor: 1.5,
            captured_at_ms: 123,
            format: PixelFormat::Bgra8,
            pixels,
        };
        let cropped = crop_frame(
            &frame,
            Rect {
                x: 3,
                y: 2,
                width: 4,
                height: 4,
            },
        )
        .expect("valid crop");
        assert_eq!(cropped.width, 4);
        assert_eq!(cropped.height, 4);
        // Pixel (4,3) is now (1,1) inside the 4x4 crop.
        let c_idx = (4 + 1) * 4;
        assert_eq!(&cropped.pixels[c_idx..c_idx + 4], &[42, 99, 17, 255]);
    }
}
