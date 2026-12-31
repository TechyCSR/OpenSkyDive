use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use image::{DynamicImage, ImageFormat, RgbaImage, imageops::FilterType};
use serde::{Deserialize, Serialize};
use sky_core::{CapturedFrame, PixelFormat, SpeedProfile, UiNode, redact_secrets};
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

/// Converts a captured BGRA/RGBA frame into a compact scaled JPEG base64 string sized for SpeedProfile.
pub fn encode_frame_for_model(
    frame: &CapturedFrame,
    speed: SpeedProfile,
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

    let max_dim = speed.target_max_dimension();
    let scaled = if frame.width > max_dim || frame.height > max_dim {
        dyn_img.resize(max_dim, max_dim, FilterType::Triangle)
    } else {
        dyn_img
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
}
