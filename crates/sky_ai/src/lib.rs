use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use image::{DynamicImage, ImageFormat, RgbaImage, imageops::FilterType};
use serde::{Deserialize, Serialize};
use sky_core::{
    CapturedFrame, OcrSpan, PixelFormat, Point, Rect, SpeedProfile, UiNode, compute_crop_rect,
    crop_frame, redact_secrets,
};
use std::io::Cursor;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum AiError {
    #[error("Image encoding error: {0}")]
    ImageEncode(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderId {
    OpenAi,
    GeminiLive,
    Anthropic,
    OpenRouter,
    Groq,
    Ollama,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelRoute {
    pub provider: ProviderId,
    pub endpoint: String,
    pub actor_model: String,
    pub planner_model: String,
}

impl Default for ModelRoute {
    fn default() -> Self {
        Self {
            provider: ProviderId::GeminiLive,
            endpoint: "https://generativelanguage.googleapis.com".to_string(),
            actor_model: "gemini-2.5-flash".to_string(),
            planner_model: "gemini-2.5-pro".to_string(),
        }
    }
}

fn encode_jpeg_base64(
    frame: &CapturedFrame,
    max_dim: Option<u32>,
) -> Result<(u32, u32, String), AiError> {
    let mut rgba = frame.pixels.clone();
    if frame.format == PixelFormat::Bgra8 {
        for px in rgba.as_chunks_mut::<4>().0 {
            px.swap(0, 2);
        }
    }
    let img_buf = RgbaImage::from_raw(frame.width, frame.height, rgba)
        .ok_or_else(|| AiError::ImageEncode("Invalid frame dimensions".to_string()))?;
    let dyn_img = DynamicImage::ImageRgba8(img_buf);

    let scaled = match max_dim {
        Some(limit) if frame.width > limit || frame.height > limit => {
            dyn_img.resize(limit, limit, FilterType::Triangle)
        }
        _ => dyn_img,
    };

    let out_w = scaled.width();
    let out_h = scaled.height();
    let rgb = scaled.to_rgb8();
    let mut jpeg_bytes = Vec::with_capacity(64 * 1024);
    let mut cursor = Cursor::new(&mut jpeg_bytes);
    DynamicImage::ImageRgb8(rgb)
        .write_to(&mut cursor, ImageFormat::Jpeg)
        .map_err(|e| AiError::ImageEncode(format!("JPEG encode failed: {e}")))?;

    Ok((out_w, out_h, STANDARD.encode(&jpeg_bytes)))
}

/// Converts a captured BGRA/RGBA frame into a compact scaled JPEG base64 string sized for SpeedProfile.
pub fn encode_frame_for_model(
    frame: &CapturedFrame,
    speed: SpeedProfile,
) -> Result<(u32, u32, String), AiError> {
    encode_jpeg_base64(frame, Some(speed.target_max_dimension()))
}

/// Extracts and encodes a native-resolution zoomed crop around `target` for high-DPI verification.
pub fn encode_crop_for_model(
    frame: &CapturedFrame,
    target: Point,
    crop_size: u32,
) -> Result<(Rect, String), AiError> {
    let rect = compute_crop_rect(target, frame.width, frame.height, crop_size.max(32));
    let cropped = crop_frame(frame, rect)
        .ok_or_else(|| AiError::ImageEncode("Crop out of frame bounds".to_string()))?;
    let (_, _, b64) = encode_jpeg_base64(&cropped, None)?;
    Ok((rect, b64))
}

/// Formats compact, secret-scrubbed UI tree lines for Tier-2 grounded multimodal prompts.
#[must_use]
pub fn format_ui_tree_summary(nodes: &[UiNode], limit: usize) -> String {
    let mut lines = Vec::with_capacity(nodes.len().min(limit));
    for n in nodes.iter().take(limit) {
        if n.is_sensitive {
            continue;
        }
        let safe_name = redact_secrets(n.name.trim());
        lines.push(format!(
            "[{}] {:?} \"{}\" @ ({},{} {}x{})",
            n.index, n.role, safe_name, n.bounds.x, n.bounds.y, n.bounds.width, n.bounds.height
        ));
    }
    lines.join("\n")
}

/// Formats secret-scrubbed local OCR word spans with coordinates for compact grounding prompts.
#[must_use]
pub fn format_ocr_summary(spans: &[OcrSpan], limit: usize) -> String {
    let mut lines = Vec::with_capacity(spans.len().min(limit));
    for s in spans.iter().take(limit) {
        let safe_text = redact_secrets(s.text.trim());
        if safe_text.is_empty() {
            continue;
        }
        lines.push(format!(
            "\"{}\" @ ({},{} {}x{})",
            safe_text, s.bounds.x, s.bounds.y, s.bounds.width, s.bounds.height
        ));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_bgra_frame_down_to_target_max_dimension() {
        let frame = CapturedFrame {
            width: 2048,
            height: 1024,
            scale_factor: 1.0,
            captured_at_ms: 0,
            format: PixelFormat::Bgra8,
            pixels: vec![120u8; 2048 * 1024 * 4],
        };
        let (w, h, b64) = encode_frame_for_model(&frame, SpeedProfile::Fastest).expect("encode ok");
        assert_eq!(w, 1024);
        assert_eq!(h, 512);
        assert!(!b64.is_empty());
    }

    #[test]
    fn encodes_high_dpi_crop_around_target() {
        let frame = CapturedFrame {
            width: 800,
            height: 600,
            scale_factor: 1.0,
            captured_at_ms: 0,
            format: PixelFormat::Rgba8,
            pixels: vec![88u8; 800 * 600 * 4],
        };
        let (rect, b64) =
            encode_crop_for_model(&frame, Point { x: 400, y: 300 }, 200).expect("crop ok");
        assert_eq!(rect.width, 200);
        assert_eq!(rect.height, 200);
        assert!(!b64.is_empty());
    }
}
