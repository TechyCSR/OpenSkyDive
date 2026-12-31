use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VoiceBackend {
    LocalWhisper,
    GeminiLive,
    OpenAiRealtime,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VadConfig {
    pub sample_rate_hz: u32,
    pub frame_ms: u16,
    pub speech_rms_threshold: f32,
    pub hangover_frames: usize,
}

impl Default for VadConfig {
    fn default() -> Self {
        Self {
            sample_rate_hz: 16_000,
            frame_ms: 20,
            speech_rms_threshold: 0.015,
            hangover_frames: 15,
        }
    }
}

/// Computes fast normalized RMS energy over mono i16 PCM frames for pre-VAD gating.
#[must_use]
pub fn pcm_rms(samples: &[i16]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = samples
        .iter()
        .map(|&s| {
            let n = f64::from(s) / 32768.0;
            n * n
        })
        .sum();
    (sum_sq / samples.len() as f64).sqrt() as f32
}

/// Fixed-capacity ring buffer storing recent 16kHz PCM audio for speculative pre-roll.
#[derive(Debug)]
pub struct AudioRingBuffer {
    max_samples: usize,
    buf: VecDeque<i16>,
}

impl AudioRingBuffer {
    #[must_use]
    pub fn new(capacity_seconds: usize, sample_rate_hz: u32) -> Self {
        let max_samples = capacity_seconds
            .saturating_mul(sample_rate_hz as usize)
            .max(1600);
        Self {
            max_samples,
            buf: VecDeque::with_capacity(max_samples),
        }
    }

    pub fn push_slice(&mut self, samples: &[i16]) {
        for &s in samples {
            if self.buf.len() >= self.max_samples {
                self.buf.pop_front();
            }
            self.buf.push_back(s);
        }
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.buf.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }

    #[must_use]
    pub fn drain_all(&mut self) -> Vec<i16> {
        self.buf.drain(..).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_buffer_caps_memory_and_rms_distinguishes_speech() {
        let silence = vec![0i16; 320];
        let tone = vec![2000i16; 320];
        assert!(pcm_rms(&silence) < 0.001);
        assert!(pcm_rms(&tone) > 0.05);

        let mut rb = AudioRingBuffer::new(1, 1600);
        rb.push_slice(&vec![1i16; 2000]);
        assert_eq!(rb.len(), 1600);
    }
}
