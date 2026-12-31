use crate::types::{ActionSpec, Point, SafetyMode};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RiskLevel {
    Safe,
    ConfirmRequired,
    Blocked,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SafetyDecision {
    pub risk: RiskLevel,
    pub reason: String,
    pub preview_label: String,
}

/// Atomic <15 ms emergency abort flag shared across audio, AI streaming, and OS input threads.
#[derive(Debug, Clone, Default)]
pub struct StopLatch {
    tripped: Arc<AtomicBool>,
    tripped_at_ms: Arc<AtomicU64>,
}

impl StopLatch {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn trigger(&self, now_ms: u64) {
        self.tripped_at_ms.store(now_ms, Ordering::Release);
        self.tripped.store(true, Ordering::Release);
    }

    pub fn reset(&self) {
        self.tripped.store(false, Ordering::Release);
    }

    #[must_use]
    pub fn is_stopped(&self) -> bool {
        self.tripped.load(Ordering::Acquire)
    }

    #[must_use]
    pub fn tripped_at_ms(&self) -> u64 {
        self.tripped_at_ms.load(Ordering::Acquire)
    }
}

/// Prevents false physical-takeover aborts right when releasing the Talk shortcut.
#[derive(Debug, Clone)]
pub struct TakeoverGuard {
    grace_ms: u64,
    deadzone_px: i32,
    talk_released_at_ms: u64,
    expected_cursor: Option<Point>,
}

impl Default for TakeoverGuard {
    fn default() -> Self {
        Self {
            grace_ms: 500,
            deadzone_px: 18,
            talk_released_at_ms: 0,
            expected_cursor: None,
        }
    }
}

impl TakeoverGuard {
    #[must_use]
    pub fn new(grace_ms: u64, deadzone_px: i32) -> Self {
        Self {
            grace_ms,
            deadzone_px,
            talk_released_at_ms: 0,
            expected_cursor: None,
        }
    }

    pub fn mark_talk_end(&mut self, now_ms: u64) {
        self.talk_released_at_ms = now_ms;
    }

    pub fn set_expected_cursor(&mut self, pt: Point) {
        self.expected_cursor = Some(pt);
    }

    #[must_use]
    pub fn in_grace_window(&self, now_ms: u64) -> bool {
        now_ms.saturating_sub(self.talk_released_at_ms) < self.grace_ms
    }

    #[must_use]
    pub fn detect_physical_takeover(
        &self,
        observed_cursor: Point,
        physical_key_pressed: bool,
        now_ms: u64,
    ) -> bool {
        if self.in_grace_window(now_ms) {
            return false;
        }
        if physical_key_pressed {
            return true;
        }
        if let Some(exp) = self.expected_cursor {
            let dx = (observed_cursor.x - exp.x).abs();
            let dy = (observed_cursor.y - exp.y).abs();
            return dx > self.deadzone_px || dy > self.deadzone_px;
        }
        false
    }
}

const RISKY_KEYWORDS: &[&str] = &[
    "pay",
    "checkout",
    "purchase",
    "buy now",
    "place order",
    "delete",
    "remove",
    "erase",
    "format",
    "uninstall",
    "send",
    "publish",
    "post",
    "submit",
    "confirm order",
    "transfer",
    "shutdown",
    "restart",
];

#[must_use]
pub fn classify_action(
    action: &ActionSpec,
    context_hint: Option<&str>,
    mode: SafetyMode,
) -> SafetyDecision {
    match action {
        ActionSpec::HighlightOverlay { .. } | ActionSpec::ClearOverlay | ActionSpec::StopAll => {
            return SafetyDecision {
                risk: RiskLevel::Safe,
                reason: "Read-only visual overlay or stop control".to_string(),
                preview_label: "Overlay update".to_string(),
            };
        }
        _ => {}
    }

    if mode == SafetyMode::ReadOnlyGuide {
        return SafetyDecision {
            risk: RiskLevel::Blocked,
            reason: "Guide-only mode is active; synthetic input and shell actions are disabled."
                .to_string(),
            preview_label: preview_text(action),
        };
    }

    if mode == SafetyMode::AutoApproveAll {
        return SafetyDecision {
            risk: RiskLevel::Safe,
            reason: "Opt-in Auto-Approve mode is enabled.".to_string(),
            preview_label: preview_text(action),
        };
    }

    match action {
        ActionSpec::MoveCursor { .. }
        | ActionSpec::Scroll { .. }
        | ActionSpec::FocusWindow { .. } => SafetyDecision {
            risk: RiskLevel::Safe,
            reason: "Non-destructive navigation action".to_string(),
            preview_label: preview_text(action),
        },
        ActionSpec::RunShell { command, .. } => SafetyDecision {
            risk: RiskLevel::ConfirmRequired,
            reason: "Shell commands execute outside UI controls.".to_string(),
            preview_label: format!("Run shell: {command}"),
        },
        ActionSpec::DeletePath { path } => SafetyDecision {
            risk: RiskLevel::ConfirmRequired,
            reason: "Deleting files is destructive.".to_string(),
            preview_label: format!("Delete path: {path}"),
        },
        ActionSpec::Click { target_label, .. } => {
            let combined = format!(
                "{} {}",
                target_label.as_deref().unwrap_or(""),
                context_hint.unwrap_or("")
            )
            .to_ascii_lowercase();
            if RISKY_KEYWORDS.iter().any(|kw| combined.contains(kw)) {
                SafetyDecision {
                    risk: RiskLevel::ConfirmRequired,
                    reason: "Target suggests a payment, submission, send, or destructive step."
                        .to_string(),
                    preview_label: preview_text(action),
                }
            } else {
                SafetyDecision {
                    risk: RiskLevel::Safe,
                    reason: "Standard UI click".to_string(),
                    preview_label: preview_text(action),
                }
            }
        }
        ActionSpec::TypeText { text } => {
            if let Some(hint) = context_hint {
                let lower = hint.to_ascii_lowercase();
                if RISKY_KEYWORDS.iter().any(|kw| lower.contains(kw)) {
                    return SafetyDecision {
                        risk: RiskLevel::ConfirmRequired,
                        reason: "Typing in a sensitive submission or shell context.".to_string(),
                        preview_label: format!("Type {} chars", text.chars().count()),
                    };
                }
            }
            SafetyDecision {
                risk: RiskLevel::Safe,
                reason: "Text input".to_string(),
                preview_label: format!("Type {} chars", text.chars().count()),
            }
        }
        ActionSpec::Drag { .. } | ActionSpec::PressHotkey { .. } | ActionSpec::LaunchApp { .. } => {
            SafetyDecision {
                risk: RiskLevel::Safe,
                reason: "Standard desktop interaction".to_string(),
                preview_label: preview_text(action),
            }
        }
        ActionSpec::HighlightOverlay { .. } | ActionSpec::ClearOverlay | ActionSpec::StopAll => {
            unreachable!()
        }
    }
}

fn preview_text(action: &ActionSpec) -> String {
    match action {
        ActionSpec::MoveCursor { x, y } => format!("Move pointer to ({x}, {y})"),
        ActionSpec::Click {
            x, y, target_label, ..
        } => match target_label {
            Some(lbl) => format!("Click \"{lbl}\" at ({x}, {y})"),
            None => format!("Click at ({x}, {y})"),
        },
        ActionSpec::Drag { from, to } => {
            format!("Drag ({}, {}) -> ({}, {})", from.x, from.y, to.x, to.y)
        }
        ActionSpec::Scroll { dx, dy } => format!("Scroll ({dx}, {dy})"),
        ActionSpec::TypeText { text } => {
            format!("Type \"{}\"", text.chars().take(40).collect::<String>())
        }
        ActionSpec::PressHotkey { keys } => format!("Press {}", keys.join("+")),
        ActionSpec::LaunchApp { target } => format!("Launch {target}"),
        ActionSpec::FocusWindow { title_hint } => format!("Focus {title_hint}"),
        ActionSpec::RunShell { command, .. } => format!("Run `{command}`"),
        ActionSpec::DeletePath { path } => format!("Delete {path}"),
        ActionSpec::HighlightOverlay { .. } => "Highlight UI control".to_string(),
        ActionSpec::ClearOverlay => "Clear overlay".to_string(),
        ActionSpec::StopAll => "Emergency stop".to_string(),
    }
}

/// Redacts common API key / bearer token patterns before text context hits logs or cloud APIs.
#[must_use]
pub fn redact_secrets(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for word in input.split_inclusive(char::is_whitespace) {
        let trimmed =
            word.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-');
        let is_secret = (trimmed.starts_with("sk-")
            || trimmed.starts_with("AIza")
            || trimmed.starts_with("ghp_")
            || trimmed.starts_with("gho_")
            || trimmed.starts_with("github_pat_"))
            && trimmed.len() >= 18;
        if is_secret {
            let ws_suffix: String = word
                .chars()
                .rev()
                .take_while(|c| c.is_whitespace())
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            out.push_str("[REDACTED_SECRET]");
            out.push_str(&ws_suffix);
        } else {
            out.push_str(word);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::MouseButton;

    #[test]
    fn stop_latch_and_takeover_grace_work_correctly() {
        let latch = StopLatch::new();
        assert!(!latch.is_stopped());
        latch.trigger(1_000);
        assert!(latch.is_stopped());
        assert_eq!(latch.tripped_at_ms(), 1_000);
        latch.reset();
        assert!(!latch.is_stopped());

        let mut guard = TakeoverGuard::new(500, 18);
        guard.set_expected_cursor(Point { x: 400, y: 400 });
        guard.mark_talk_end(1_000);

        // Within 500ms talk release grace: ignore physical key or cursor jitter
        assert!(!guard.detect_physical_takeover(Point { x: 600, y: 600 }, true, 1_200));
        // Outside grace + minor jitter inside deadzone: safe
        assert!(!guard.detect_physical_takeover(Point { x: 410, y: 410 }, false, 1_600));
        // Outside grace + deliberate move: takeover triggers
        assert!(guard.detect_physical_takeover(Point { x: 450, y: 400 }, false, 1_600));
    }

    #[test]
    fn safety_modes_gate_actions_as_specified() {
        let pay_click = ActionSpec::Click {
            x: 100,
            y: 100,
            button: MouseButton::Left,
            count: 1,
            target_label: Some("Pay Now".to_string()),
        };
        assert_eq!(
            classify_action(&pay_click, None, SafetyMode::ReadOnlyGuide).risk,
            RiskLevel::Blocked
        );
        assert_eq!(
            classify_action(&pay_click, None, SafetyMode::AskHighRisk).risk,
            RiskLevel::ConfirmRequired
        );
        assert_eq!(
            classify_action(&pay_click, None, SafetyMode::AutoApproveAll).risk,
            RiskLevel::Safe
        );

        let shell = ActionSpec::RunShell {
            command: "echo hi".to_string(),
            cwd: None,
        };
        assert_eq!(
            classify_action(&shell, None, SafetyMode::AskHighRisk).risk,
            RiskLevel::ConfirmRequired
        );
    }

    #[test]
    fn redacts_tokens_cleanly() {
        let raw = "key is sk-proj-1234567890abcdefghij done";
        assert_eq!(redact_secrets(raw), "key is [REDACTED_SECRET] done");
    }
}
