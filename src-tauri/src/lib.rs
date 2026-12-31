use serde::Serialize;
use sky_core::{
    ActionSpec, FastCommand, MouseButton, OverlayCommand, OverlayTone, Rect, RiskLevel, SafetyMode,
    SpeedProfile, StopLatch, classify_action, match_ui_node, parse_fast_command,
};
use sky_os::{EnvironmentReport, OsDriver, create_driver, now_epoch_ms};
use sky_overlay::{OverlayHandle, show_overlay_window};
use std::sync::Mutex;
use std::time::Instant;
use tauri::State;

struct AppState {
    driver: Box<dyn OsDriver>,
    stop_latch: StopLatch,
    active_overlay: Mutex<Option<OverlayHandle>>,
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

    let outcome = state
        .driver
        .dispatch_action(spec, speed)
        .map_err(|e| e.to_string())?;
    Ok(CommandResult {
        status: "executed".to_string(),
        message: outcome.message,
        latency_ms: t0.elapsed().as_millis() as u64,
        confirm: None,
    })
}

fn resolve_fast_action(driver: &dyn OsDriver, cmd: FastCommand) -> Result<ActionSpec, String> {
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
            let nodes = driver.read_ui_tree(100).map_err(|e| e.to_string())?;
            let node = match_ui_node(&nodes, &label)
                .ok_or_else(|| format!("No visible control matched \"{label}\""))?;
            let center = node.bounds.center();
            Ok(ActionSpec::Click {
                x: center.x,
                y: center.y,
                button: MouseButton::Left,
                count: 1,
                target_label: Some(node.name.clone()),
            })
        }
        FastCommand::PointLabel { label } => {
            let nodes = driver.read_ui_tree(100).map_err(|e| e.to_string())?;
            let node = match_ui_node(&nodes, &label)
                .ok_or_else(|| format!("No visible control matched \"{label}\""))?;
            Ok(ActionSpec::HighlightOverlay {
                rect: node.bounds,
                label: Some(node.name.clone()),
                tone: OverlayTone::GuideCyan,
            })
        }
        FastCommand::Stop | FastCommand::ShowNumbers | FastCommand::HideNumbers => {
            Ok(ActionSpec::ClearOverlay)
        }
    }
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
    let state = AppState {
        driver: create_driver(),
        stop_latch: StopLatch::new(),
        active_overlay: Mutex::new(None),
    };

    tauri::Builder::default()
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .manage(state)
        .invoke_handler(tauri::generate_handler![
            sky_doctor,
            sky_run_command,
            sky_approve_pending,
            sky_stop_all,
        ])
        .run(tauri::generate_context!())
        .expect("error running OpenSkyDive desktop shell");
}
