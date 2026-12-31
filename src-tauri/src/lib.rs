use serde::Serialize;
use serde_json::{Value, json};
use sky_core::{
    ActionSpec, FastCommand, OverlayCommand, OverlayTone, Point, Rect, RiskLevel, SafetyMode,
    SpeedProfile, StopLatch, TakeoverGuard, classify_action, parse_fast_command,
};
use sky_os::{
    EnvironmentReport, InterruptWatchdog, OsDriver, create_shared_driver, now_epoch_ms,
    resolve_fast_action, spawn_interrupt_watchdog,
};
use sky_overlay::{OverlayHandle, show_overlay_window};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tauri::State;

struct AppState {
    driver: Arc<dyn OsDriver>,
    stop_latch: StopLatch,
    takeover_guard: Arc<Mutex<TakeoverGuard>>,
    automation_active: Arc<AtomicBool>,
    active_overlay: Mutex<Option<OverlayHandle>>,
    _watchdog: InterruptWatchdog,
}

struct ActiveAutomationGuard<'a>(&'a AtomicBool);

impl Drop for ActiveAutomationGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ConfirmPrompt {
    action: ActionSpec,
    preview: String,
    reason: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct CommandResult {
    status: String,
    message: String,
    latency_ms: u64,
    confirm: Option<ConfirmPrompt>,
}

#[tauri::command]
fn sky_doctor(state: State<'_, AppState>) -> EnvironmentReport {
    state.driver.doctor()
}

#[tauri::command]
fn sky_status(state: State<'_, AppState>) -> bool {
    state.stop_latch.is_stopped()
}

#[tauri::command]
fn sky_ocr_preview(state: State<'_, AppState>) -> Result<Value, String> {
    let t0 = Instant::now();
    let frame = state.driver.capture_screen(None).map_err(|e| e.to_string())?;
    let ocr = state.driver.ocr_frame(&frame).map_err(|e| e.to_string())?;
    let preview: String = ocr.text.lines().take(3).collect::<Vec<_>>().join(" | ");
    Ok(json!({
        "spanCount": ocr.spans.len(),
        "ocrMs": ocr.latency_ms,
        "totalMs": t0.elapsed().as_millis() as u64,
        "preview": preview,
    }))
}

#[tauri::command]
fn sky_stop_all(state: State<'_, AppState>) {
    state.stop_latch.trigger(now_epoch_ms());
    if let Ok(mut guard) = state.active_overlay.lock()
        && let Some(h) = guard.take()
    {
        h.close();
    }
}

#[tauri::command]
fn sky_run_command(
    state: State<'_, AppState>,
    input: String,
    safety_mode: SafetyMode,
    speed_profile: SpeedProfile,
) -> Result<CommandResult, String> {
    state.stop_latch.reset();
    let t0 = Instant::now();

    let Some(cmd) = parse_fast_command(&input) else {
        return Ok(CommandResult {
            status: "needs_llm".to_string(),
            message: "No local fast-path match; Tier-2 multimodal planner runs in Milestone 3."
                .to_string(),
            latency_ms: t0.elapsed().as_millis() as u64,
            confirm: None,
        });
    };

    if matches!(cmd, FastCommand::Stop) {
        sky_stop_all(state);
        return Ok(CommandResult {
            status: "executed".to_string(),
            message: "Stopped cleanly.".to_string(),
            latency_ms: t0.elapsed().as_millis() as u64,
            confirm: None,
        });
    }

    if matches!(cmd, FastCommand::HideNumbers) {
        if let Ok(mut guard) = state.active_overlay.lock()
            && let Some(h) = guard.take()
        {
            h.close();
        }
        return Ok(CommandResult {
            status: "executed".to_string(),
            message: "Cleared overlays.".to_string(),
            latency_ms: t0.elapsed().as_millis() as u64,
            confirm: None,
        });
    }

    if matches!(cmd, FastCommand::ShowNumbers) {
        let nodes = state.driver.read_ui_tree(40).map_err(|e| e.to_string())?;
        let doctor = state.driver.doctor();
        let bounds = primary_bounds(&doctor);
        let cmds: Vec<OverlayCommand> = nodes
            .iter()
            .map(|n| OverlayCommand::NumberedBadge {
                index: n.index,
                rect: Rect {
                    x: n.bounds.x - bounds.x,
                    y: n.bounds.y - bounds.y,
                    width: n.bounds.width,
                    height: n.bounds.height,
                },
                tone: OverlayTone::GuideCyan,
            })
            .collect();
        let count = cmds.len();
        let handle = show_overlay_window(bounds, cmds, 3500, true).map_err(|e| e.to_string())?;
        if let Ok(mut guard) = state.active_overlay.lock() {
            *guard = Some(handle);
        }
        return Ok(CommandResult {
            status: "executed".to_string(),
            message: format!("Labeled {count} controls on screen."),
            latency_ms: t0.elapsed().as_millis() as u64,
            confirm: None,
        });
    }

    let spec = resolve_fast_action(state.driver.as_ref(), cmd)?;
    let decision = classify_action(&spec, None, safety_mode);
    match decision.risk {
        RiskLevel::Blocked => Ok(CommandResult {
            status: "blocked".to_string(),
            message: decision.reason,
            latency_ms: t0.elapsed().as_millis() as u64,
            confirm: None,
        }),
        RiskLevel::ConfirmRequired => Ok(CommandResult {
            status: "confirm_required".to_string(),
            message: decision.preview_label.clone(),
            latency_ms: t0.elapsed().as_millis() as u64,
            confirm: Some(ConfirmPrompt {
                action: spec,
                preview: decision.preview_label,
                reason: decision.reason,
            }),
        }),
        RiskLevel::Safe => execute_spec(&state, &spec, speed_profile, t0),
    }
}

#[tauri::command]
fn sky_approve_pending(
    state: State<'_, AppState>,
    action: ActionSpec,
    speed_profile: SpeedProfile,
) -> Result<CommandResult, String> {
    let t0 = Instant::now();
    execute_spec(&state, &action, speed_profile, t0)
}

fn execute_spec(
    state: &State<'_, AppState>,
    spec: &ActionSpec,
    speed: SpeedProfile,
    t0: Instant,
) -> Result<CommandResult, String> {
    if state.stop_latch.is_stopped() {
        return Ok(CommandResult {
            status: "blocked".to_string(),
            message: "Cancelled by stop switch.".to_string(),
            latency_ms: t0.elapsed().as_millis() as u64,
            confirm: None,
        });
    }

    if let ActionSpec::HighlightOverlay { rect, label, tone } = spec {
        let doctor = state.driver.doctor();
        let bounds = primary_bounds(&doctor);
        let handle = show_overlay_window(
            bounds,
            vec![OverlayCommand::HighlightBox {
                rect: Rect {
                    x: rect.x - bounds.x,
                    y: rect.y - bounds.y,
                    width: rect.width,
                    height: rect.height,
                },
                label: label.clone(),
                tone: *tone,
            }],
            2200,
            true,
        )
        .map_err(|e| e.to_string())?;
        if let Ok(mut guard) = state.active_overlay.lock() {
            *guard = Some(handle);
        }
        return Ok(CommandResult {
            status: "executed".to_string(),
            message: format!("Highlighted {}", label.as_deref().unwrap_or("target")),
            latency_ms: t0.elapsed().as_millis() as u64,
            confirm: None,
        });
    }

    let outcome = {
        if let Ok(mut guard) = state.takeover_guard.lock() {
            let expected = match spec {
                ActionSpec::MoveCursor { x, y } | ActionSpec::Click { x, y, .. } => {
                    Point { x: *x, y: *y }
                }
                ActionSpec::Drag { to, .. } => *to,
                _ => state.driver.poll_physical_input().cursor,
            };
            guard.set_expected_cursor(expected);
        }
        state.automation_active.store(true, Ordering::Release);
        let _active_guard = ActiveAutomationGuard(&state.automation_active);
        state
            .driver
            .dispatch_action(spec, speed)
            .map_err(|e| e.to_string())?
    };
    Ok(CommandResult {
        status: "executed".to_string(),
        message: outcome.message,
        latency_ms: t0.elapsed().as_millis() as u64,
        confirm: None,
    })
}

fn primary_bounds(report: &EnvironmentReport) -> Rect {
    report
        .displays
        .iter()
        .find(|d| d.primary)
        .or_else(|| report.displays.first())
        .map(|d| d.bounds)
        .unwrap_or(Rect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        })
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let driver = create_shared_driver();
    let stop_latch = StopLatch::new();
    let takeover_guard = Arc::new(Mutex::new(TakeoverGuard::default()));
    let automation_active = Arc::new(AtomicBool::new(false));
    let watchdog = spawn_interrupt_watchdog(
        Arc::clone(&driver),
        stop_latch.clone(),
        Arc::clone(&takeover_guard),
        Arc::clone(&automation_active),
        10,
    );

    let state = AppState {
        driver,
        stop_latch,
        takeover_guard,
        automation_active,
        active_overlay: Mutex::new(None),
        _watchdog: watchdog,
    };

    tauri::Builder::default()
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .manage(state)
        .invoke_handler(tauri::generate_handler![
            sky_doctor,
            sky_status,
            sky_ocr_preview,
            sky_run_command,
            sky_approve_pending,
            sky_stop_all,
        ])
        .run(tauri::generate_context!())
        .expect("error running OpenSkyDive desktop shell");
}
