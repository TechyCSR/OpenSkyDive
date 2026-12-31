use crate::types::Point;
use crate::types::Rect;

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

#[cfg(test)]
mod tests {
    use super::*;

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
}
