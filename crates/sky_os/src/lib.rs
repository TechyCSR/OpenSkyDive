use serde::{Deserialize, Serialize};
use sky_core::{
    ActionOutcome, ActionSpec, CapturedFrame, DisplayInfo, FastCommand, MouseButton, OcrResult,
    OverlayTone, Point, Rect, SpeedProfile, StopLatch, TakeoverGuard, UiNode, WindowInfo,
    match_ocr_span, match_ui_node,
};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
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
    pub physical_key_pressed: bool,
    pub cursor: Point,
    pub mouse_button_down: bool,
}

pub trait OsDriver: Send + Sync {
    fn doctor(&self) -> EnvironmentReport;
    fn capture_screen(&self, display_id: Option<&str>) -> Result<CapturedFrame, OsError>;
    fn ocr_frame(&self, frame: &CapturedFrame) -> Result<OcrResult, OsError>;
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

/// Drops smoothly, signalling the background interrupt polling thread to exit.
pub struct InterruptWatchdog {
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl InterruptWatchdog {
    pub fn shutdown(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

impl Drop for InterruptWatchdog {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Spawns a non-blocking watchdog thread monitoring global Esc presses and physical takeover.
#[must_use]
pub fn spawn_interrupt_watchdog(
    driver: Arc<dyn OsDriver>,
    latch: StopLatch,
    takeover_guard: Arc<Mutex<TakeoverGuard>>,
    automation_active: Arc<AtomicBool>,
    poll_ms: u64,
) -> InterruptWatchdog {
    let stop = Arc::new(AtomicBool::new(false));
    let stop_flag = Arc::clone(&stop);
    let interval = Duration::from_millis(poll_ms.clamp(8, 100));

    let handle = thread::spawn(move || {
        while !stop_flag.load(Ordering::Acquire) {
            let poll = driver.poll_physical_input();
            let now = now_epoch_ms();
            if poll.esc_pressed {
                latch.trigger(now);
                automation_active.store(false, Ordering::Release);
            } else if automation_active.load(Ordering::Acquire)
                && let Ok(guard) = takeover_guard.lock()
                && guard.detect_physical_takeover(
                    poll.cursor,
                    poll.physical_key_pressed || poll.mouse_button_down,
                    now,
                )
            {
                latch.trigger(now);
                automation_active.store(false, Ordering::Release);
            }
            thread::sleep(interval);
        }
    });

    InterruptWatchdog {
        stop,
        handle: Some(handle),
    }
}

/// Creates a thread-safe shared OS driver suitable for concurrent command execution and watchdogs.
#[must_use]
pub fn create_shared_driver() -> Arc<dyn OsDriver> {
    #[cfg(windows)]
    {
        Arc::new(windows::WindowsDriver::new())
    }
    #[cfg(target_os = "linux")]
    {
        Arc::new(linux::LinuxDriver::new())
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        Arc::new(UnsupportedDriver)
    }
}

/// Resolves a visible target label via Tier-1 UI tree lookup, falling back to Tier-1.5 local OCR.
pub fn resolve_label_bounds(
    driver: &dyn OsDriver,
    label: &str,
) -> Result<(Rect, String, &'static str), String> {
    if let Ok(nodes) = driver.read_ui_tree(100)
        && let Some(node) = match_ui_node(&nodes, label)
    {
        return Ok((node.bounds, node.name.clone(), "ui_tree"));
    }

    let frame = driver.capture_screen(None).map_err(|e| e.to_string())?;
    let ocr = driver.ocr_frame(&frame).map_err(|e| e.to_string())?;
    let span = match_ocr_span(&ocr.spans, label)
        .ok_or_else(|| format!("No visible control or text matched \"{label}\""))?;

    let report = driver.doctor();
    let origin = report
        .displays
        .iter()
        .find(|d| d.primary)
        .or_else(|| report.displays.first())
        .map(|d| (d.bounds.x, d.bounds.y))
        .unwrap_or((0, 0));

    Ok((
        Rect {
            x: span.bounds.x + origin.0,
            y: span.bounds.y + origin.1,
            width: span.bounds.width,
            height: span.bounds.height,
        },
        span.text,
        "local_ocr",
    ))
}

/// Resolves deterministic local fast-path commands across CLI, MCP, and HUD without LLM calls.
pub fn resolve_fast_action(driver: &dyn OsDriver, cmd: FastCommand) -> Result<ActionSpec, String> {
    let _started = Instant::now();
    match cmd {
        FastCommand::Scroll { dx, dy } => Ok(ActionSpec::Scroll { dx, dy }),
        FastCommand::Launch { target } => Ok(ActionSpec::LaunchApp { target }),
        FastCommand::Hotkey { keys } => Ok(ActionSpec::PressHotkey { keys }),
        FastCommand::Type { text } => Ok(ActionSpec::TypeText { text }),
        FastCommand::ClickNumber { index } => {
            let nodes = driver.read_ui_tree(80).map_err(|e| e.to_string())?;
            let node = nodes
                .into_iter()
                .find(|n| n.index == index)
                .ok_or_else(|| format!("Control #{index} not found on screen"))?;
            let center = node.bounds.center();
            Ok(ActionSpec::Click {
                x: center.x,
                y: center.y,
                button: MouseButton::Left,
                count: 1,
                target_label: Some(node.name),
            })
        }
        FastCommand::ClickLabel { label } => {
            let (bounds, matched_name, _) = resolve_label_bounds(driver, &label)?;
            let center = bounds.center();
            Ok(ActionSpec::Click {
                x: center.x,
                y: center.y,
                button: MouseButton::Left,
                count: 1,
                target_label: Some(matched_name),
            })
        }
        FastCommand::PointLabel { label } => {
            let (bounds, matched_name, _) = resolve_label_bounds(driver, &label)?;
            Ok(ActionSpec::HighlightOverlay {
                rect: bounds,
                label: Some(matched_name),
                tone: OverlayTone::GuideCyan,
            })
        }
        FastCommand::Stop | FastCommand::ShowNumbers | FastCommand::HideNumbers => {
            Ok(ActionSpec::ClearOverlay)
        }
    }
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

    fn ocr_frame(&self, _frame: &CapturedFrame) -> Result<OcrResult, OsError> {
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

#[cfg(test)]
mod tests {
    use super::*;
    use sky_core::{OcrSpan, PixelFormat, UiRole};

    struct MockDriver {
        nodes: Vec<UiNode>,
        ocr_spans: Vec<OcrSpan>,
        poll: Mutex<PhysicalPoll>,
    }

    impl OsDriver for MockDriver {
        fn doctor(&self) -> EnvironmentReport {
            EnvironmentReport {
                os: "test".to_string(),
                arch: "x86_64".to_string(),
                session_type: "test".to_string(),
                compositor: "test".to_string(),
                capture_backend: "mock".to_string(),
                ui_tree_backend: "mock".to_string(),
                input_backend: "mock".to_string(),
                overlay_backend: "mock".to_string(),
                display_count: 1,
                displays: vec![DisplayInfo {
                    id: "disp0".to_string(),
                    name: "Primary".to_string(),
                    bounds: Rect {
                        x: 100,
                        y: 50,
                        width: 1920,
                        height: 1080,
                    },
                    scale_factor: 1.0,
                    primary: true,
                }],
                ready: true,
                warnings: vec![],
            }
        }

        fn capture_screen(&self, _display_id: Option<&str>) -> Result<CapturedFrame, OsError> {
            Ok(CapturedFrame {
                width: 400,
                height: 300,
                scale_factor: 1.0,
                captured_at_ms: 0,
                format: PixelFormat::Rgba8,
                pixels: vec![255; 400 * 300 * 4],
            })
        }

        fn ocr_frame(&self, _frame: &CapturedFrame) -> Result<OcrResult, OsError> {
            Ok(OcrResult {
                text: "Save Draft".to_string(),
                spans: self.ocr_spans.clone(),
                latency_ms: 4,
            })
        }

        fn list_windows(&self) -> Result<Vec<WindowInfo>, OsError> {
            Ok(vec![])
        }

        fn focus_window(&self, _title_hint: &str) -> Result<bool, OsError> {
            Ok(true)
        }

        fn read_ui_tree(&self, _max_nodes: usize) -> Result<Vec<UiNode>, OsError> {
            Ok(self.nodes.clone())
        }

        fn dispatch_action(
            &self,
            _action: &ActionSpec,
            _speed: SpeedProfile,
        ) -> Result<ActionOutcome, OsError> {
            Ok(ActionOutcome {
                executed: true,
                latency_ms: 1,
                message: "ok".to_string(),
            })
        }

        fn poll_physical_input(&self) -> PhysicalPoll {
            *self.poll.lock().expect("poll lock")
        }

        fn launch_app(&self, _target: &str) -> Result<(), OsError> {
            Ok(())
        }

        fn run_shell(
            &self,
            _command: &str,
            _cwd: Option<&str>,
        ) -> Result<(i32, String, String), OsError> {
            Ok((0, String::new(), String::new()))
        }
    }

    #[test]
    fn resolves_via_ui_tree_then_falls_back_to_local_ocr() {
        let driver = MockDriver {
            nodes: vec![UiNode {
                index: 1,
                id: "btn1".to_string(),
                name: "Export PDF".to_string(),
                role: UiRole::Button,
                bounds: Rect {
                    x: 10,
                    y: 20,
                    width: 80,
                    height: 30,
                },
                enabled: true,
                focused: false,
                is_sensitive: false,
            }],
            ocr_spans: vec![OcrSpan {
                text: "Checkout".to_string(),
                bounds: Rect {
                    x: 300,
                    y: 220,
                    width: 90,
                    height: 24,
                },
            }],
            poll: Mutex::new(PhysicalPoll::default()),
        };

        let (bounds, name, source) = resolve_label_bounds(&driver, "export").expect("ui tree hit");
        assert_eq!(source, "ui_tree");
        assert_eq!(name, "Export PDF");
        assert_eq!(bounds.x, 10);

        let (ocr_bounds, ocr_name, ocr_source) =
            resolve_label_bounds(&driver, "checkout").expect("ocr fallback hit");
        assert_eq!(ocr_source, "local_ocr");
        assert_eq!(ocr_name, "Checkout");
        // Offset by primary display origin (100, 50)
        assert_eq!(ocr_bounds.x, 400);
        assert_eq!(ocr_bounds.y, 270);
    }

    #[test]
    fn interrupt_watchdog_trips_latch_on_esc() {
        let driver = Arc::new(MockDriver {
            nodes: vec![],
            ocr_spans: vec![],
            poll: Mutex::new(PhysicalPoll {
                esc_pressed: true,
                ..PhysicalPoll::default()
            }),
        });
        let latch = StopLatch::new();
        let guard = Arc::new(Mutex::new(TakeoverGuard::default()));
        let active = Arc::new(AtomicBool::new(false));
        let mut watchdog = spawn_interrupt_watchdog(driver, latch.clone(), guard, active, 10);
        thread::sleep(Duration::from_millis(35));
        assert!(latch.is_stopped());
        watchdog.shutdown();
    }
}
