use serde::{Deserialize, Serialize};
use sky_core::{
    ActionOutcome, ActionSpec, CapturedFrame, DisplayInfo, Point, SpeedProfile, UiNode, WindowInfo,
};
use std::time::{SystemTime, UNIX_EPOCH};
use thiserror::Error;

#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(windows)]
pub mod windows;

#[derive(Debug, Error)]
pub enum OsError {
    #[error("OS driver error: {0}")]
    Driver(String),
    #[error("Operation cancelled by emergency stop")]
    Stopped,
    #[error("Unsupported on current session: {0}")]
    Unsupported(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnvironmentReport {
    pub os: String,
    pub arch: String,
    pub session_type: String,
    pub compositor: String,
    pub capture_backend: String,
    pub ui_tree_backend: String,
    pub input_backend: String,
    pub overlay_backend: String,
    pub display_count: usize,
    pub displays: Vec<DisplayInfo>,
    pub ready: bool,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct PhysicalPoll {
    pub esc_pressed: bool,
    pub cursor: Point,
    pub mouse_button_down: bool,
}

pub trait OsDriver: Send + Sync {
    fn doctor(&self) -> EnvironmentReport;
    fn capture_screen(&self, display_id: Option<&str>) -> Result<CapturedFrame, OsError>;
    fn list_windows(&self) -> Result<Vec<WindowInfo>, OsError>;
    fn focus_window(&self, title_hint: &str) -> Result<bool, OsError>;
    fn read_ui_tree(&self, max_nodes: usize) -> Result<Vec<UiNode>, OsError>;
    fn dispatch_action(
        &self,
        action: &ActionSpec,
        speed: SpeedProfile,
    ) -> Result<ActionOutcome, OsError>;
    fn poll_physical_input(&self) -> PhysicalPoll;
    fn launch_app(&self, target: &str) -> Result<(), OsError>;
    fn run_shell(&self, command: &str, cwd: Option<&str>)
    -> Result<(i32, String, String), OsError>;
}

#[must_use]
pub fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[must_use]
pub fn create_driver() -> Box<dyn OsDriver> {
    #[cfg(windows)]
    {
        Box::new(windows::WindowsDriver::new())
    }
    #[cfg(target_os = "linux")]
    {
        Box::new(linux::LinuxDriver::new())
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        Box::new(UnsupportedDriver)
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
struct UnsupportedDriver;

#[cfg(not(any(windows, target_os = "linux")))]
impl OsDriver for UnsupportedDriver {
    fn doctor(&self) -> EnvironmentReport {
        EnvironmentReport {
            os: std::env::consts::OS.to_string(),
            arch: std::env::consts::ARCH.to_string(),
            session_type: "unsupported".to_string(),
            compositor: "none".to_string(),
            capture_backend: "none".to_string(),
            ui_tree_backend: "none".to_string(),
            input_backend: "none".to_string(),
            overlay_backend: "none".to_string(),
            display_count: 0,
            displays: vec![],
            ready: false,
            warnings: vec![
                "OpenSkyDive targets Windows (10/11) and Linux (X11/Wayland).".to_string(),
            ],
        }
    }

    fn capture_screen(&self, _display_id: Option<&str>) -> Result<CapturedFrame, OsError> {
        Err(OsError::Unsupported(
            "Current OS is not supported".to_string(),
        ))
    }

    fn list_windows(&self) -> Result<Vec<WindowInfo>, OsError> {
        Err(OsError::Unsupported(
            "Current OS is not supported".to_string(),
        ))
    }

    fn focus_window(&self, _title_hint: &str) -> Result<bool, OsError> {
        Err(OsError::Unsupported(
            "Current OS is not supported".to_string(),
        ))
    }

    fn read_ui_tree(&self, _max_nodes: usize) -> Result<Vec<UiNode>, OsError> {
        Err(OsError::Unsupported(
            "Current OS is not supported".to_string(),
        ))
    }

    fn dispatch_action(
        &self,
        _action: &ActionSpec,
        _speed: SpeedProfile,
    ) -> Result<ActionOutcome, OsError> {
        Err(OsError::Unsupported(
            "Current OS is not supported".to_string(),
        ))
    }

    fn poll_physical_input(&self) -> PhysicalPoll {
        PhysicalPoll::default()
    }

    fn launch_app(&self, _target: &str) -> Result<(), OsError> {
        Err(OsError::Unsupported(
            "Current OS is not supported".to_string(),
        ))
    }

    fn run_shell(
        &self,
        _command: &str,
        _cwd: Option<&str>,
    ) -> Result<(i32, String, String), OsError> {
        Err(OsError::Unsupported(
            "Current OS is not supported".to_string(),
        ))
    }
}
