pub mod delta;
pub mod fast_path;
pub mod grounding;
pub mod safety;
pub mod types;
pub mod workflows;

pub use delta::{compute_crop_rect, compute_frame_delta_ratio, crop_frame, should_emit_frame};
pub use fast_path::{FastCommand, parse_fast_command};
pub use grounding::{filter_interactive_nodes, match_ocr_span, match_ui_node};
pub use safety::{
    RiskLevel, SafetyDecision, StopLatch, TakeoverGuard, classify_action, redact_secrets,
};
pub use types::*;
pub use workflows::{Workflow, WorkflowAssertion, WorkflowStep};
