use clap::{Parser, Subcommand, ValueEnum};
use serde_json::{Value, json};
use sky_ai::{
    encode_crop_for_model, encode_frame_for_model, format_ocr_summary, format_ui_tree_summary,
};
use sky_core::{
    ActionSpec, FastCommand, OverlayCommand, OverlayTone, PixelFormat, Point, Rect, RiskLevel,
    SafetyMode, SpeedProfile, classify_action, parse_fast_command,
};
use sky_os::{create_driver, resolve_fast_action};
use sky_overlay::show_overlay_window;
use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::time::Instant;

#[derive(Debug, Parser)]
#[command(name = "openskydive", about = "OpenSkyDive CLI and MCP Desktop Agent")]
struct Cli {
    #[command(subcommand)]
    cmd: Commands,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum SafetyArg {
    ReadOnly,
    Ask,
    Auto,
}

impl From<SafetyArg> for SafetyMode {
    fn from(v: SafetyArg) -> Self {
        match v {
            SafetyArg::ReadOnly => Self::ReadOnlyGuide,
            SafetyArg::Ask => Self::AskHighRisk,
            SafetyArg::Auto => Self::AutoApproveAll,
        }
    }
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Inspect display, UI tree, capture, input, and overlay capabilities.
    Doctor,
    /// Dump interactive controls from the foreground UI Accessibility tree.
    Tree {
        #[arg(long, default_value_t = 50)]
        limit: usize,
    },
    /// Capture primary screen frame and report latency.
    Capture {
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Run zero-LLM local OS OCR (WinRT Windows.Media.Ocr / Linux tesseract) on the primary display.
    Ocr {
        #[arg(long, default_value_t = 40)]
        limit: usize,
    },
    /// List visible top-level windows with focus and bounds.
    Windows,
    /// Focus the first top-level window matching a title hint.
    Focus { title: String },
    /// Extract and encode a zoomed high-DPI crop around (x, y) for precision verification.
    Crop {
        x: i32,
        y: i32,
        #[arg(long, default_value_t = 240)]
        size: u32,
    },
    /// Show a click-through tiny-skia highlight box on screen.
    Highlight {
        x: i32,
        y: i32,
        width: u32,
        height: u32,
        #[arg(long)]
        label: Option<String>,
        #[arg(long, default_value_t = 1800)]
        ms: u64,
    },
    /// Parse and execute a deterministic fast-path voice/text command.
    Fast {
        command: String,
        #[arg(long, value_enum, default_value_t = SafetyArg::Ask)]
        safety: SafetyArg,
    },
    /// Run JSON-RPC 2.0 stdio MCP server for coding agents.
    Mcp,
}

fn main() {
    let cli = Cli::parse();
    let driver = create_driver();

    match cli.cmd {
        Commands::Doctor => {
            let report = driver.doctor();
            println!(
                "{}",
                serde_json::to_string_pretty(&report).unwrap_or_else(|_| "{}".to_string())
            );
        }
        Commands::Tree { limit } => {
            let t0 = Instant::now();
            match driver.read_ui_tree(limit) {
                Ok(nodes) => {
                    let ms = t0.elapsed().as_millis();
                    println!(
                        "UI Tree ({} interactive nodes in {} ms):\n{}",
                        nodes.len(),
                        ms,
                        format_ui_tree_summary(&nodes, limit)
                    );
                }
                Err(e) => {
                    eprintln!("Tree error: {e}");
                    std::process::exit(1);
                }
            }
        }
        Commands::Capture { out } => {
            let t0 = Instant::now();
            match driver.capture_screen(None) {
                Ok(frame) => {
                    let cap_ms = t0.elapsed().as_millis();
                    if let Some(path) = out {
                        let mut rgba = frame.pixels.clone();
                        if frame.format == PixelFormat::Bgra8 {
                            for px in rgba.as_chunks_mut::<4>().0 {
                                px.swap(0, 2);
                            }
                        }
                        if let Some(img) =
                            image::RgbaImage::from_raw(frame.width, frame.height, rgba)
                        {
                            if let Err(e) = img.save(&path) {
                                eprintln!("Failed to save image: {e}");
                                std::process::exit(1);
                            }
                            println!(
                                "Captured {}x{} (scale {:.2}) in {} ms -> {}",
                                frame.width,
                                frame.height,
                                frame.scale_factor,
                                cap_ms,
                                path.display()
                            );
                        }
                    } else {
                        println!(
                            "Captured {}x{} (scale {:.2}, {} bytes) in {} ms",
                            frame.width,
                            frame.height,
                            frame.scale_factor,
                            frame.pixels.len(),
                            cap_ms
                        );
                    }
                }
                Err(e) => {
                    eprintln!("Capture error: {e}");
                    std::process::exit(1);
                }
            }
        }
        Commands::Ocr { limit } => {
            let t0 = Instant::now();
            let frame = match driver.capture_screen(None) {
                Ok(f) => f,
                Err(e) => {
                    eprintln!("Capture error: {e}");
                    std::process::exit(1);
                }
            };
            match driver.ocr_frame(&frame) {
                Ok(ocr) => {
                    println!(
                        "OCR extracted {} spans in {} ms (capture+ocr {} ms):\n{}",
                        ocr.spans.len(),
                        ocr.latency_ms,
                        t0.elapsed().as_millis(),
                        format_ocr_summary(&ocr.spans, limit)
                    );
                }
                Err(e) => {
                    eprintln!("OCR error: {e}");
                    std::process::exit(1);
                }
            }
        }
        Commands::Windows => match driver.list_windows() {
            Ok(wins) => {
                for w in &wins {
                    let focus_mark = if w.focused { "*" } else { " " };
                    println!(
                        "[{focus_mark}] {} ({}) @ ({},{} {}x{}) - {}",
                        w.id,
                        w.process_name,
                        w.bounds.x,
                        w.bounds.y,
                        w.bounds.width,
                        w.bounds.height,
                        w.title
                    );
                }
                println!("Total visible windows: {}", wins.len());
            }
            Err(e) => {
                eprintln!("Windows list error: {e}");
                std::process::exit(1);
            }
        },
        Commands::Focus { title } => match driver.focus_window(&title) {
            Ok(focused) => println!("Focus \"{title}\": {focused}"),
            Err(e) => {
                eprintln!("Focus error: {e}");
                std::process::exit(1);
            }
        },
        Commands::Crop { x, y, size } => {
            let t0 = Instant::now();
            let frame = match driver.capture_screen(None) {
                Ok(f) => f,
                Err(e) => {
                    eprintln!("Capture error: {e}");
                    std::process::exit(1);
                }
            };
            match encode_crop_for_model(&frame, Point { x, y }, size) {
                Ok((rect, b64)) => {
                    println!(
                        "Crop rect=({},{},{}x{}) encoded {} base64 chars in {} ms",
                        rect.x,
                        rect.y,
                        rect.width,
                        rect.height,
                        b64.len(),
                        t0.elapsed().as_millis()
                    );
                }
                Err(e) => {
                    eprintln!("Crop error: {e}");
                    std::process::exit(1);
                }
            }
        }
        Commands::Highlight {
            x,
            y,
            width,
            height,
            label,
            ms,
        } => {
            let doctor = driver.doctor();
            let bounds = doctor.displays.first().map(|d| d.bounds).unwrap_or(Rect {
                x: 0,
                y: 0,
                width: 1920,
                height: 1080,
            });
            let rel = Rect {
                x: x - bounds.x,
                y: y - bounds.y,
                width,
                height,
            };
            let cmds = vec![
                OverlayCommand::HighlightBox {
                    rect: rel,
                    label,
                    tone: OverlayTone::GuideCyan,
                },
                OverlayCommand::VirtualCursor {
                    pos: Point {
                        x: rel.x + (rel.width as i32) / 2,
                        y: rel.y + (rel.height as i32) / 2,
                    },
                    clicking: false,
                },
            ];
            match show_overlay_window(bounds, cmds, ms, false) {
                Ok(_handle) => {
                    std::thread::sleep(std::time::Duration::from_millis(ms.saturating_add(80)));
                }
                Err(e) => {
                    eprintln!("Overlay error: {e}");
                    std::process::exit(1);
                }
            }
        }
        Commands::Fast { command, safety } => {
            let mode: SafetyMode = safety.into();
            let out = run_fast_command(driver.as_ref(), &command, mode);
            println!(
                "{}",
                serde_json::to_string_pretty(&out).unwrap_or_else(|_| "{}".to_string())
            );
        }
        Commands::Mcp => {
            run_mcp_server(driver.as_ref());
        }
    }
}

fn run_fast_command(driver: &dyn sky_os::OsDriver, raw: &str, mode: SafetyMode) -> Value {
    let t0 = Instant::now();
    let Some(cmd) = parse_fast_command(raw) else {
        return json!({
            "matched": false,
            "reason": "Requires Tier-2 LLM planner (no deterministic local fast-path match)"
        });
    };

    let spec = match cmd {
        FastCommand::Stop => ActionSpec::StopAll,
        FastCommand::HideNumbers => ActionSpec::ClearOverlay,
        FastCommand::ShowNumbers => {
            let nodes = driver.read_ui_tree(40).unwrap_or_default();
            return json!({
                "matched": true,
                "action": "show_numbers",
                "count": nodes.len(),
                "latency_ms": t0.elapsed().as_millis(),
                "nodes": nodes,
            });
        }
        other => match resolve_fast_action(driver, other) {
            Ok(spec) => spec,
            Err(err) => {
                return json!({
                    "matched": true,
                    "executed": false,
                    "error": err,
                });
            }
        },
    };

    let decision = classify_action(&spec, None, mode);
    if decision.risk != RiskLevel::Safe {
        return json!({
            "matched": true,
            "executed": false,
            "safety": decision,
            "spec": spec,
        });
    }

    match spec {
        ActionSpec::HighlightOverlay { rect, label, tone } => {
            let doctor = driver.doctor();
            let bounds = doctor.displays.first().map(|d| d.bounds).unwrap_or(Rect {
                x: 0,
                y: 0,
                width: 1920,
                height: 1080,
            });
            let _ = show_overlay_window(
                bounds,
                vec![OverlayCommand::HighlightBox {
                    rect: Rect {
                        x: rect.x - bounds.x,
                        y: rect.y - bounds.y,
                        width: rect.width,
                        height: rect.height,
                    },
                    label,
                    tone,
                }],
                1600,
                false,
            );
            json!({
                "matched": true,
                "executed": true,
                "latency_ms": t0.elapsed().as_millis(),
                "message": "Displayed guide highlight"
            })
        }
        other => match driver.dispatch_action(&other, SpeedProfile::Balanced) {
            Ok(outcome) => json!({
                "matched": true,
                "executed": outcome.executed,
                "latency_ms": t0.elapsed().as_millis(),
                "message": outcome.message
            }),
            Err(e) => json!({
                "matched": true,
                "executed": false,
                "error": e.to_string()
            }),
        },
    }
}

fn run_mcp_server(driver: &dyn sky_os::OsDriver) {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = stdout.lock();

    for line in stdin.lock().lines().map_while(Result::ok) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(req) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        let id = req.get("id").cloned();
        let method = req.get("method").and_then(Value::as_str).unwrap_or("");
        if id.is_none() {
            continue;
        }

        let resp = match method {
            "initialize" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": "2024-11-05",
                    "capabilities": { "tools": {} },
                    "serverInfo": { "name": "openskydive", "version": "0.1.0" }
                }
            }),
            "tools/list" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "tools": [
                        {
                            "name": "sky_doctor",
                            "description": "Inspect OpenSkyDive OS backends (capture, UI tree, input, overlay).",
                            "inputSchema": { "type": "object", "properties": {} }
                        },
                        {
                            "name": "sky_get_ui_tree",
                            "description": "Read interactive OS UI controls from the foreground window.",
                            "inputSchema": {
                                "type": "object",
                                "properties": { "limit": { "type": "integer", "default": 50 } }
                            }
                        },
                        {
                            "name": "sky_capture_screen",
                            "description": "Capture scaled JPEG screenshot + dimensions.",
                            "inputSchema": { "type": "object", "properties": {} }
                        },
                        {
                            "name": "sky_ocr_screen",
                            "description": "Run local OS OCR on primary display and return text + word bounding boxes.",
                            "inputSchema": {
                                "type": "object",
                                "properties": { "limit": { "type": "integer", "default": 80 } }
                            }
                        },
                        {
                            "name": "sky_capture_crop",
                            "description": "Capture a zoomed native-DPI JPEG crop around a screen coordinate.",
                            "inputSchema": {
                                "type": "object",
                                "properties": {
                                    "x": { "type": "integer" },
                                    "y": { "type": "integer" },
                                    "size": { "type": "integer", "default": 240 }
                                },
                                "required": ["x", "y"]
                            }
                        },
                        {
                            "name": "sky_list_windows",
                            "description": "List visible top-level windows across Windows/X11/Wayland.",
                            "inputSchema": { "type": "object", "properties": {} }
                        },
                        {
                            "name": "sky_focus_window",
                            "description": "Focus the top-level window matching `title`.",
                            "inputSchema": {
                                "type": "object",
                                "properties": { "title": { "type": "string" } },
                                "required": ["title"]
                            }
                        },
                        {
                            "name": "sky_run_fast_command",
                            "description": "Execute a deterministic local voice/text command without an LLM.",
                            "inputSchema": {
                                "type": "object",
                                "properties": {
                                    "command": { "type": "string" },
                                    "safety": { "type": "string", "enum": ["read_only", "ask", "auto"] }
                                },
                                "required": ["command"]
                            }
                        }
                    ]
                }
            }),
            "tools/call" => {
                let name = req
                    .pointer("/params/name")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let args = req
                    .pointer("/params/arguments")
                    .cloned()
                    .unwrap_or(json!({}));
                let payload = handle_mcp_tool(driver, name, &args);
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "content": [{ "type": "text", "text": payload.to_string() }]
                    }
                })
            }
            _ => json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32601, "message": format!("Method not found: {method}") }
            }),
        };

        let _ = writeln!(out, "{resp}");
        let _ = out.flush();
    }
}

fn handle_mcp_tool(driver: &dyn sky_os::OsDriver, name: &str, args: &Value) -> Value {
    match name {
        "sky_doctor" => json!(driver.doctor()),
        "sky_get_ui_tree" => {
            let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(50) as usize;
            match driver.read_ui_tree(limit) {
                Ok(nodes) => json!({ "nodes": nodes }),
                Err(e) => json!({ "error": e.to_string() }),
            }
        }
        "sky_capture_screen" => match driver.capture_screen(None) {
            Ok(frame) => match encode_frame_for_model(&frame, SpeedProfile::Balanced) {
                Ok((w, h, b64)) => json!({ "width": w, "height": h, "jpeg_base64": b64 }),
                Err(e) => json!({ "error": e.to_string() }),
            },
            Err(e) => json!({ "error": e.to_string() }),
        },
        "sky_ocr_screen" => {
            let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(80) as usize;
            match driver.capture_screen(None) {
                Ok(frame) => match driver.ocr_frame(&frame) {
                    Ok(ocr) => {
                        let spans: Vec<_> = ocr.spans.into_iter().take(limit).collect();
                        json!({
                            "text": ocr.text,
                            "latency_ms": ocr.latency_ms,
                            "spans": spans,
                        })
                    }
                    Err(e) => json!({ "error": e.to_string() }),
                },
                Err(e) => json!({ "error": e.to_string() }),
            }
        }
        "sky_capture_crop" => {
            let x = args.get("x").and_then(Value::as_i64).unwrap_or(0) as i32;
            let y = args.get("y").and_then(Value::as_i64).unwrap_or(0) as i32;
            let size = args.get("size").and_then(Value::as_u64).unwrap_or(240) as u32;
            match driver.capture_screen(None) {
                Ok(frame) => match encode_crop_for_model(&frame, Point { x, y }, size) {
                    Ok((rect, b64)) => json!({ "rect": rect, "jpeg_base64": b64 }),
                    Err(e) => json!({ "error": e.to_string() }),
                },
                Err(e) => json!({ "error": e.to_string() }),
            }
        }
        "sky_list_windows" => match driver.list_windows() {
            Ok(windows) => json!({ "windows": windows }),
            Err(e) => json!({ "error": e.to_string() }),
        },
        "sky_focus_window" => {
            let title = args.get("title").and_then(Value::as_str).unwrap_or("");
            match driver.focus_window(title) {
                Ok(focused) => json!({ "focused": focused }),
                Err(e) => json!({ "error": e.to_string() }),
            }
        }
        "sky_run_fast_command" => {
            let cmd = args.get("command").and_then(Value::as_str).unwrap_or("");
            let mode = match args.get("safety").and_then(Value::as_str).unwrap_or("ask") {
                "read_only" => SafetyMode::ReadOnlyGuide,
                "auto" => SafetyMode::AutoApproveAll,
                _ => SafetyMode::AskHighRisk,
            };
            run_fast_command(driver, cmd, mode)
        }
        _ => json!({ "error": format!("Unknown tool: {name}") }),
    }
}
