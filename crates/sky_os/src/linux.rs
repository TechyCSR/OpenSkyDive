use crate::{EnvironmentReport, OsDriver, OsError, PhysicalPoll, now_epoch_ms};
use serde_json::Value;
use sky_core::{
    ActionOutcome, ActionSpec, CapturedFrame, DisplayInfo, MouseButton, OcrResult, OcrSpan,
    PixelFormat, Point, Rect, SpeedProfile, UiNode, UiRole, WindowInfo, filter_interactive_nodes,
};
use std::collections::{BTreeMap, VecDeque};
use std::io::{BufWriter, Write};
use std::path::PathBuf;
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};
use x11rb::connection::Connection;
use x11rb::protocol::randr::ConnectionExt as RandrExt;
use x11rb::protocol::xproto::{
    AtomEnum, ClientMessageEvent, ConnectionExt as XprotoExt, EventMask, ImageFormat, InputFocus,
};
use x11rb::protocol::xtest::ConnectionExt as XtestExt;

#[derive(Debug, Default)]
pub struct LinuxDriver;

impl LinuxDriver {
    #[must_use]
    pub fn new() -> Self {
        Self
    }

    fn detect_session() -> (String, String) {
        let session = std::env::var("XDG_SESSION_TYPE")
            .unwrap_or_else(|_| {
                if std::env::var_os("WAYLAND_DISPLAY").is_some() {
                    "wayland".to_string()
                } else if std::env::var_os("DISPLAY").is_some() {
                    "x11".to_string()
                } else {
                    "headless".to_string()
                }
            })
            .to_ascii_lowercase();

        let compositor = if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some() {
            "hyprland".to_string()
        } else if std::env::var_os("SWAYSOCK").is_some() {
            "sway".to_string()
        } else {
            std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_else(|_| "unknown".to_string())
        };

        (session, compositor)
    }
}

struct TempFileGuard(PathBuf);

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

impl OsDriver for LinuxDriver {
    fn doctor(&self) -> EnvironmentReport {
        let (session_type, compositor) = Self::detect_session();
        let mut warnings = Vec::new();
        let mut displays = Vec::new();

        let x11_available = if let Ok((conn, screen_num)) = x11rb::connect(None) {
            let setup = conn.setup();
            if let Some(screen) = setup.roots.get(screen_num) {
                if let Ok(res_cookie) = conn.randr_get_screen_resources_current(screen.root)
                    && let Ok(res) = res_cookie.reply()
                {
                    for (idx, crtc) in res.crtcs.iter().enumerate() {
                        if let Ok(c_cookie) = conn.randr_get_crtc_info(*crtc, 0)
                            && let Ok(info) = c_cookie.reply()
                            && info.width > 0
                            && info.height > 0
                        {
                            displays.push(DisplayInfo {
                                id: format!("x11_display_{idx}"),
                                name: format!("CRTC-{idx}"),
                                bounds: Rect {
                                    x: i32::from(info.x),
                                    y: i32::from(info.y),
                                    width: u32::from(info.width),
                                    height: u32::from(info.height),
                                },
                                scale_factor: 1.0,
                                primary: idx == 0,
                            });
                        }
                    }
                }
                if displays.is_empty() {
                    displays.push(DisplayInfo {
                        id: "x11_root".to_string(),
                        name: "X11 Root".to_string(),
                        bounds: Rect {
                            x: 0,
                            y: 0,
                            width: u32::from(screen.width_in_pixels),
                            height: u32::from(screen.height_in_pixels),
                        },
                        scale_factor: 1.0,
                        primary: true,
                    });
                }
            }
            true
        } else {
            false
        };

        let atspi_bus = std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_some();
        if !atspi_bus {
            warnings.push(
                "No DBUS_SESSION_BUS_ADDRESS; AT-SPI2 & Wayland Portals unavailable.".to_string(),
            );
        }
        if session_type == "wayland" && !x11_available {
            warnings.push("Pure Wayland without XWayland: requires xdg-desktop-portal ScreenCast & RemoteDesktop/libei.".to_string());
        } else if session_type == "headless" {
            warnings.push("No graphical DISPLAY or WAYLAND_DISPLAY detected.".to_string());
        }
        if !has_binary("tesseract") {
            warnings.push(
                "Local Linux OCR (`tesseract` binary) not found in PATH; Tier-1.5 OCR fallback disabled.".to_string(),
            );
        }

        let (capture_backend, input_backend, overlay_backend) = if session_type == "wayland" {
            (
                if x11_available {
                    "xwayland_or_xdg_portal_pipewire".to_string()
                } else {
                    "xdg_portal_pipewire_or_wlr_screencopy".to_string()
                },
                if x11_available {
                    "xwayland_xtest_or_libei".to_string()
                } else {
                    "xdg_portal_remotedesktop_libei".to_string()
                },
                if x11_available {
                    "x11rb_xshape_input_mask".to_string()
                } else {
                    "wayland_empty_wl_region_layer_shell".to_string()
                },
            )
        } else if x11_available {
            (
                "x11rb_get_image_shm".to_string(),
                "x11rb_xtest".to_string(),
                "x11rb_xshape_input_mask".to_string(),
            )
        } else {
            ("none".to_string(), "none".to_string(), "none".to_string())
        };

        EnvironmentReport {
            os: "linux".to_string(),
            arch: std::env::consts::ARCH.to_string(),
            session_type,
            compositor,
            capture_backend,
            ui_tree_backend: if atspi_bus {
                "atspi2_zbus".to_string()
            } else {
                "unavailable".to_string()
            },
            input_backend,
            overlay_backend,
            display_count: displays.len(),
            displays,
            ready: x11_available || atspi_bus,
            warnings,
        }
    }

    fn capture_screen(&self, _display_id: Option<&str>) -> Result<CapturedFrame, OsError> {
        if let Ok((conn, screen_num)) = x11rb::connect(None) {
            let screen = &conn.setup().roots[screen_num];
            let w = screen.width_in_pixels;
            let h = screen.height_in_pixels;
            let reply = conn
                .get_image(ImageFormat::Z_PIXMAP, screen.root, 0, 0, w, h, u32::MAX)
                .map_err(|e| OsError::Driver(format!("X11 get_image failed: {e}")))?
                .reply()
                .map_err(|e| OsError::Driver(format!("X11 get_image reply failed: {e}")))?;

            return Ok(CapturedFrame {
                width: u32::from(w),
                height: u32::from(h),
                scale_factor: 1.0,
                captured_at_ms: now_epoch_ms(),
                format: PixelFormat::Bgra8,
                pixels: reply.data,
            });
        }

        Err(OsError::Unsupported(
            "X11/XWayland display unavailable (pure Wayland capture requires compositor ScreenCast consent)".to_string(),
        ))
    }

    fn ocr_frame(&self, frame: &CapturedFrame) -> Result<OcrResult, OsError> {
        let started = Instant::now();
        if frame.width == 0 || frame.height == 0 || frame.pixels.is_empty() {
            return Err(OsError::Driver(
                "Empty frame passed to Linux OCR".to_string(),
            ));
        }

        let ppm_path = std::env::temp_dir().join(format!(
            "openskydive_ocr_{}_{}.ppm",
            std::process::id(),
            now_epoch_ms()
        ));
        let _cleanup = TempFileGuard(ppm_path.clone());
        write_ppm(frame, &ppm_path)?;

        let out = Command::new("tesseract")
            .arg(&ppm_path)
            .args(["stdout", "--psm", "11", "tsv"])
            .output()
            .map_err(|e| {
                if e.kind() == std::io::ErrorKind::NotFound {
                    OsError::Unsupported(
                        "Local Linux OCR requires `tesseract` (e.g. apt install tesseract-ocr)"
                            .to_string(),
                    )
                } else {
                    OsError::Driver(format!("tesseract invocation failed: {e}"))
                }
            })?;

        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            return Err(OsError::Driver(format!("tesseract failed: {err}")));
        }

        let tsv = String::from_utf8_lossy(&out.stdout);
        let (text, spans) = parse_tesseract_tsv(&tsv);
        Ok(OcrResult {
            text,
            spans,
            latency_ms: started.elapsed().as_millis() as u64,
        })
    }

    fn list_windows(&self) -> Result<Vec<WindowInfo>, OsError> {
        let (_, compositor) = Self::detect_session();
        if let Ok(wins) = list_x11_windows()
            && !wins.is_empty()
        {
            return Ok(wins);
        }
        if compositor == "hyprland" {
            return list_hyprland_windows();
        }
        if compositor == "sway" {
            return list_sway_windows();
        }
        list_x11_windows()
    }

    fn focus_window(&self, title_hint: &str) -> Result<bool, OsError> {
        let needle = title_hint.trim().to_ascii_lowercase();
        if needle.is_empty() {
            return Ok(false);
        }
        let (_, compositor) = Self::detect_session();
        if let Ok(true) = focus_x11_window(&needle) {
            return Ok(true);
        }
        if compositor == "hyprland"
            && let Ok(out) = Command::new("hyprctl")
                .args(["dispatch", "focuswindow", &format!("title:{title_hint}")])
                .output()
            && out.status.success()
        {
            return Ok(true);
        }
        if compositor == "sway"
            && let Ok(out) = Command::new("swaymsg")
                .arg(format!("[title=\"{title_hint}\"] focus"))
                .output()
            && out.status.success()
        {
            return Ok(true);
        }
        Ok(false)
    }

    fn read_ui_tree(&self, max_nodes: usize) -> Result<Vec<UiNode>, OsError> {
        if std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_none() {
            return Err(OsError::Unsupported(
                "No session D-Bus active for AT-SPI2 UI tree".to_string(),
            ));
        }
        read_atspi_tree(max_nodes)
    }

    fn dispatch_action(
        &self,
        action: &ActionSpec,
        speed: SpeedProfile,
    ) -> Result<ActionOutcome, OsError> {
        let started = Instant::now();
        let (session_type, _) = Self::detect_session();

        let message = match action {
            ActionSpec::MoveCursor { x, y } => {
                let (conn, screen_num) = connect_x11(&session_type)?;
                let root = conn.setup().roots[screen_num].root;
                move_x11_pointer_smooth(&conn, root, *x, *y, speed)?;
                format!("Moved pointer to ({x}, {y})")
            }
            ActionSpec::Click {
                x,
                y,
                button,
                count,
                ..
            } => {
                let (conn, screen_num) = connect_x11(&session_type)?;
                let root = conn.setup().roots[screen_num].root;
                let btn_code = match button {
                    MouseButton::Left => 1,
                    MouseButton::Middle => 2,
                    MouseButton::Right => 3,
                };
                move_x11_pointer_smooth(&conn, root, *x, *y, speed)?;
                for _ in 0..(*count).clamp(1, 3) {
                    let _ = conn.xtest_fake_input(4, btn_code, 0, root, 0, 0, 0);
                    let _ = conn.xtest_fake_input(5, btn_code, 0, root, 0, 0, 0);
                }
                let _ = conn.flush();
                format!("Clicked ({x}, {y})")
            }
            ActionSpec::Drag { from, to } => {
                let (conn, screen_num) = connect_x11(&session_type)?;
                let root = conn.setup().roots[screen_num].root;
                move_x11_pointer_smooth(&conn, root, from.x, from.y, speed)?;
                conn.xtest_fake_input(4, 1, 0, root, 0, 0, 0)
                    .map_err(|e| OsError::Driver(format!("XTest mouse down failed: {e}")))?;
                let _ = conn.flush();
                thread::sleep(Duration::from_millis(25));
                move_x11_pointer_smooth(&conn, root, to.x, to.y, speed)?;
                conn.xtest_fake_input(5, 1, 0, root, 0, 0, 0)
                    .map_err(|e| OsError::Driver(format!("XTest mouse up failed: {e}")))?;
                let _ = conn.flush();
                format!("Dragged ({},{}) -> ({},{})", from.x, from.y, to.x, to.y)
            }
            ActionSpec::Scroll { dx, dy } => {
                let (conn, screen_num) = connect_x11(&session_type)?;
                let root = conn.setup().roots[screen_num].root;
                if *dy != 0 {
                    let btn = if *dy > 0 { 4 } else { 5 };
                    let steps = (dy.abs() / 120).clamp(1, 12);
                    for _ in 0..steps {
                        let _ = conn.xtest_fake_input(4, btn, 0, root, 0, 0, 0);
                        let _ = conn.xtest_fake_input(5, btn, 0, root, 0, 0, 0);
                    }
                }
                if *dx != 0 {
                    let btn = if *dx < 0 { 6 } else { 7 };
                    let steps = (dx.abs() / 120).clamp(1, 12);
                    for _ in 0..steps {
                        let _ = conn.xtest_fake_input(4, btn, 0, root, 0, 0, 0);
                        let _ = conn.xtest_fake_input(5, btn, 0, root, 0, 0, 0);
                    }
                }
                let _ = conn.flush();
                format!("Scrolled dx={dx}, dy={dy}")
            }
            ActionSpec::TypeText { text } => {
                let (conn, screen_num) = connect_x11(&session_type)?;
                let root = conn.setup().roots[screen_num].root;
                let typed = type_x11_text(&conn, root, text)?;
                format!("Typed {typed} characters")
            }
            ActionSpec::PressHotkey { keys } => {
                let (conn, screen_num) = connect_x11(&session_type)?;
                let root = conn.setup().roots[screen_num].root;
                press_x11_hotkey(&conn, root, keys)?;
                format!("Pressed {}", keys.join("+"))
            }
            ActionSpec::LaunchApp { target } => {
                self.launch_app(target)?;
                format!("Launched {target}")
            }
            ActionSpec::FocusWindow { title_hint } => {
                let ok = self.focus_window(title_hint)?;
                format!("Focus window '{title_hint}': {ok}")
            }
            ActionSpec::RunShell { command, cwd } => {
                let (code, stdout, stderr) = self.run_shell(command, cwd.as_deref())?;
                format!(
                    "Command exited {code} ({} out, {} err)",
                    stdout.len(),
                    stderr.len()
                )
            }
            ActionSpec::DeletePath { path } => {
                let p = std::path::Path::new(path);
                if p.is_dir() {
                    std::fs::remove_dir_all(p)
                        .map_err(|e| OsError::Driver(format!("Delete directory failed: {e}")))?;
                } else if p.exists() {
                    std::fs::remove_file(p)
                        .map_err(|e| OsError::Driver(format!("Delete file failed: {e}")))?;
                }
                format!("Deleted {path}")
            }
            ActionSpec::HighlightOverlay { .. }
            | ActionSpec::ClearOverlay
            | ActionSpec::StopAll => "Handled outside OS input driver".to_string(),
        };

        Ok(ActionOutcome {
            executed: true,
            latency_ms: started.elapsed().as_millis() as u64,
            message,
        })
    }

    fn poll_physical_input(&self) -> PhysicalPoll {
        if let Ok((conn, screen_num)) = x11rb::connect(None) {
            let root = conn.setup().roots[screen_num].root;
            let esc_pressed = check_x11_escape_pressed(&conn);
            if let Ok(cookie) = conn.query_pointer(root)
                && let Ok(reply) = cookie.reply()
            {
                return PhysicalPoll {
                    esc_pressed,
                    physical_key_pressed: esc_pressed,
                    cursor: Point {
                        x: i32::from(reply.root_x),
                        y: i32::from(reply.root_y),
                    },
                    mouse_button_down: (reply.mask.bits() & 0x700) != 0,
                };
            }
            return PhysicalPoll {
                esc_pressed,
                physical_key_pressed: esc_pressed,
                ..PhysicalPoll::default()
            };
        }
        PhysicalPoll::default()
    }

    fn launch_app(&self, target: &str) -> Result<(), OsError> {
        let trimmed = target.trim();
        if trimmed.is_empty() {
            return Err(OsError::Driver("Empty launch target".to_string()));
        }
        let launcher = if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
            "xdg-open"
        } else {
            trimmed
        };
        let mut cmd = Command::new(launcher);
        if launcher == "xdg-open" {
            cmd.arg(trimmed);
        }
        cmd.spawn()
            .map_err(|e| OsError::Driver(format!("Failed to launch '{trimmed}': {e}")))?;
        Ok(())
    }

    fn run_shell(
        &self,
        command: &str,
        cwd: Option<&str>,
    ) -> Result<(i32, String, String), OsError> {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", command]);
        if let Some(dir) = cwd {
            cmd.current_dir(dir);
        }
        let out = cmd
            .output()
            .map_err(|e| OsError::Driver(format!("Shell command failed: {e}")))?;
        Ok((
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout).to_string(),
            String::from_utf8_lossy(&out.stderr).to_string(),
        ))
    }
}

fn has_binary(name: &str) -> bool {
    std::env::var_os("PATH")
        .into_iter()
        .flat_map(|paths| std::env::split_paths(&paths).collect::<Vec<_>>())
        .any(|dir| dir.join(name).is_file())
}

fn connect_x11(
    session_type: &str,
) -> Result<(x11rb::rust_connection::RustConnection, usize), OsError> {
    x11rb::connect(None).map_err(|e| {
        OsError::Driver(format!(
            "Input connection unavailable ({session_type}): {e}"
        ))
    })
}

fn move_x11_pointer_smooth(
    conn: &x11rb::rust_connection::RustConnection,
    root: u32,
    tx: i32,
    ty: i32,
    speed: SpeedProfile,
) -> Result<(), OsError> {
    let steps = speed.cursor_steps();
    if steps <= 1 {
        conn.xtest_fake_input(6, 0, 0, root, tx as i16, ty as i16, 0)
            .map_err(|e| OsError::Driver(format!("XTest MotionNotify failed: {e}")))?;
        let _ = conn.flush();
        return Ok(());
    }

    let (sx, sy) = match conn.query_pointer(root).ok().and_then(|c| c.reply().ok()) {
        Some(p) => (i32::from(p.root_x), i32::from(p.root_y)),
        None => (tx, ty),
    };

    for step in 1..=steps {
        let t = (step as f32) / (steps as f32);
        let ease = 1.0 - (1.0 - t).powi(2);
        let cx = sx as f32 + ((tx - sx) as f32) * ease;
        let cy = sy as f32 + ((ty - sy) as f32) * ease;
        conn.xtest_fake_input(6, 0, 0, root, cx.round() as i16, cy.round() as i16, 0)
            .map_err(|e| OsError::Driver(format!("XTest smooth move failed: {e}")))?;
        let _ = conn.flush();
        thread::sleep(Duration::from_millis(6));
    }
    Ok(())
}

fn write_ppm(frame: &CapturedFrame, path: &std::path::Path) -> Result<(), OsError> {
    let file = std::fs::File::create(path)
        .map_err(|e| OsError::Driver(format!("Failed creating OCR temp frame: {e}")))?;
    let mut writer = BufWriter::new(file);
    writeln!(writer, "P6\n{} {}\n255", frame.width, frame.height)
        .map_err(|e| OsError::Driver(format!("Failed writing PPM header: {e}")))?;

    let max_pixels = (frame.width as usize).saturating_mul(frame.height as usize);
    let mut rgb = Vec::with_capacity(max_pixels.saturating_mul(3));
    for px in frame.pixels.as_chunks::<4>().0.iter().take(max_pixels) {
        match frame.format {
            PixelFormat::Bgra8 => {
                rgb.push(px[2]);
                rgb.push(px[1]);
                rgb.push(px[0]);
            }
            PixelFormat::Rgba8 => {
                rgb.push(px[0]);
                rgb.push(px[1]);
                rgb.push(px[2]);
            }
        }
    }
    writer
        .write_all(&rgb)
        .map_err(|e| OsError::Driver(format!("Failed writing PPM body: {e}")))?;
    writer
        .flush()
        .map_err(|e| OsError::Driver(format!("Failed flushing PPM file: {e}")))?;
    Ok(())
}

fn parse_tesseract_tsv(tsv: &str) -> (String, Vec<OcrSpan>) {
    let mut spans = Vec::new();
    let mut lines_map: BTreeMap<(i32, i32, i32, i32), Vec<String>> = BTreeMap::new();

    for raw_line in tsv.lines().skip(1) {
        let cols: Vec<&str> = raw_line.split('\t').collect();
        if cols.len() < 12 || cols[0] != "5" {
            continue;
        }
        let text = cols[11].trim();
        if text.is_empty() {
            continue;
        }
        let conf: f32 = cols[10].parse().unwrap_or(-1.0);
        if conf < 0.0 {
            continue;
        }
        let left: i32 = cols[6].parse().unwrap_or(0);
        let top: i32 = cols[7].parse().unwrap_or(0);
        let width: u32 = cols[8].parse().unwrap_or(0);
        let height: u32 = cols[9].parse().unwrap_or(0);
        if width == 0 || height == 0 {
            continue;
        }

        let page: i32 = cols[1].parse().unwrap_or(0);
        let block: i32 = cols[2].parse().unwrap_or(0);
        let par: i32 = cols[3].parse().unwrap_or(0);
        let line: i32 = cols[4].parse().unwrap_or(0);
        lines_map
            .entry((page, block, par, line))
            .or_default()
            .push(text.to_string());

        spans.push(OcrSpan {
            text: text.to_string(),
            bounds: Rect {
                x: left,
                y: top,
                width,
                height,
            },
        });
    }

    let full_text = lines_map
        .into_values()
        .map(|words| words.join(" "))
        .collect::<Vec<_>>()
        .join("\n");
    (full_text, spans)
}

fn read_x11_window_title(
    conn: &x11rb::rust_connection::RustConnection,
    win: u32,
    net_wm_name: u32,
    utf8_string: u32,
) -> String {
    if let Ok(cookie) = conn.get_property(false, win, net_wm_name, utf8_string, 0, 256)
        && let Ok(reply) = cookie.reply()
        && !reply.value.is_empty()
    {
        return String::from_utf8_lossy(&reply.value).trim().to_string();
    }
    if let Ok(cookie) = conn.get_property(false, win, AtomEnum::WM_NAME, AtomEnum::STRING, 0, 256)
        && let Ok(reply) = cookie.reply()
        && !reply.value.is_empty()
    {
        return String::from_utf8_lossy(&reply.value).trim().to_string();
    }
    String::new()
}

fn list_x11_windows() -> Result<Vec<WindowInfo>, OsError> {
    let (conn, screen_num) =
        x11rb::connect(None).map_err(|e| OsError::Driver(format!("X11 connect failed: {e}")))?;
    let root = conn.setup().roots[screen_num].root;

    let net_client_list = conn
        .intern_atom(false, b"_NET_CLIENT_LIST")
        .map_err(|e| OsError::Driver(e.to_string()))?
        .reply()
        .map_err(|e| OsError::Driver(e.to_string()))?
        .atom;
    let net_active_window = conn
        .intern_atom(false, b"_NET_ACTIVE_WINDOW")
        .map_err(|e| OsError::Driver(e.to_string()))?
        .reply()
        .map_err(|e| OsError::Driver(e.to_string()))?
        .atom;
    let net_wm_name = conn
        .intern_atom(false, b"_NET_WM_NAME")
        .map_err(|e| OsError::Driver(e.to_string()))?
        .reply()
        .map_err(|e| OsError::Driver(e.to_string()))?
        .atom;
    let utf8_string = conn
        .intern_atom(false, b"UTF8_STRING")
        .map_err(|e| OsError::Driver(e.to_string()))?
        .reply()
        .map_err(|e| OsError::Driver(e.to_string()))?
        .atom;
    let net_wm_pid = conn
        .intern_atom(false, b"_NET_WM_PID")
        .map_err(|e| OsError::Driver(e.to_string()))?
        .reply()
        .map_err(|e| OsError::Driver(e.to_string()))?
        .atom;

    let active_win = conn
        .get_property(false, root, net_active_window, AtomEnum::WINDOW, 0, 1)
        .ok()
        .and_then(|c| c.reply().ok())
        .and_then(|r| r.value32()?.next());

    let client_reply = conn
        .get_property(false, root, net_client_list, AtomEnum::WINDOW, 0, 1024)
        .map_err(|e| OsError::Driver(e.to_string()))?
        .reply()
        .map_err(|e| OsError::Driver(e.to_string()))?;

    let mut windows = Vec::new();
    let Some(ids) = client_reply.value32() else {
        return Ok(windows);
    };

    for win in ids {
        let title = read_x11_window_title(&conn, win, net_wm_name, utf8_string);
        if title.is_empty() {
            continue;
        }
        let Ok(geom_c) = conn.get_geometry(win) else {
            continue;
        };
        let Ok(geom) = geom_c.reply() else {
            continue;
        };
        let (rx, ry) = match conn
            .translate_coordinates(win, root, 0, 0)
            .ok()
            .and_then(|c| c.reply().ok())
        {
            Some(t) => (i32::from(t.dst_x), i32::from(t.dst_y)),
            None => (i32::from(geom.x), i32::from(geom.y)),
        };
        let pid = conn
            .get_property(false, win, net_wm_pid, AtomEnum::CARDINAL, 0, 1)
            .ok()
            .and_then(|c| c.reply().ok())
            .and_then(|r| r.value32()?.next())
            .unwrap_or(0);
        let process_name = if pid > 0 {
            std::fs::read_to_string(format!("/proc/{pid}/comm"))
                .map(|s| s.trim().to_string())
                .unwrap_or_else(|_| format!("pid:{pid}"))
        } else {
            "x11".to_string()
        };

        windows.push(WindowInfo {
            id: format!("0x{win:x}"),
            title,
            process_name,
            bounds: Rect {
                x: rx,
                y: ry,
                width: u32::from(geom.width),
                height: u32::from(geom.height),
            },
            focused: Some(win) == active_win,
            minimized: false,
        });
    }
    Ok(windows)
}

fn focus_x11_window(needle: &str) -> Result<bool, OsError> {
    let wins = list_x11_windows()?;
    let Some(target) = wins
        .into_iter()
        .find(|w| w.title.to_ascii_lowercase().contains(needle))
    else {
        return Ok(false);
    };

    let win_id = u32::from_str_radix(target.id.trim_start_matches("0x"), 16)
        .map_err(|e| OsError::Driver(format!("Invalid X11 window ID: {e}")))?;

    let (conn, screen_num) =
        x11rb::connect(None).map_err(|e| OsError::Driver(format!("X11 connect failed: {e}")))?;
    let root = conn.setup().roots[screen_num].root;
    let net_active = conn
        .intern_atom(false, b"_NET_ACTIVE_WINDOW")
        .map_err(|e| OsError::Driver(e.to_string()))?
        .reply()
        .map_err(|e| OsError::Driver(e.to_string()))?
        .atom;

    let ev = ClientMessageEvent::new(32, win_id, net_active, [2u32, 0, 0, 0, 0]);
    let _ = conn.send_event(
        false,
        root,
        EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
        ev,
    );
    let _ = conn.set_input_focus(InputFocus::POINTER_ROOT, win_id, x11rb::CURRENT_TIME);
    let _ = conn.flush();
    Ok(true)
}

fn list_hyprland_windows() -> Result<Vec<WindowInfo>, OsError> {
    let out = Command::new("hyprctl")
        .args(["clients", "-j"])
        .output()
        .map_err(|e| OsError::Driver(format!("hyprctl failed: {e}")))?;
    if !out.status.success() {
        return Ok(Vec::new());
    }
    let items: Vec<Value> = serde_json::from_slice(&out.stdout).unwrap_or_default();
    let mut windows = Vec::new();
    for item in items {
        let title = item
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_string();
        if title.is_empty() {
            continue;
        }
        let at = item.get("at").and_then(Value::as_array);
        let size = item.get("size").and_then(Value::as_array);
        let x = at
            .and_then(|a| a.first())
            .and_then(Value::as_i64)
            .unwrap_or(0) as i32;
        let y = at
            .and_then(|a| a.get(1))
            .and_then(Value::as_i64)
            .unwrap_or(0) as i32;
        let width = size
            .and_then(|a| a.first())
            .and_then(Value::as_u64)
            .unwrap_or(0) as u32;
        let height = size
            .and_then(|a| a.get(1))
            .and_then(Value::as_u64)
            .unwrap_or(0) as u32;
        windows.push(WindowInfo {
            id: item
                .get("address")
                .and_then(Value::as_str)
                .unwrap_or("hypr")
                .to_string(),
            title,
            process_name: item
                .get("class")
                .and_then(Value::as_str)
                .unwrap_or("wayland")
                .to_string(),
            bounds: Rect {
                x,
                y,
                width,
                height,
            },
            focused: item
                .get("focusHistoryID")
                .and_then(Value::as_i64)
                .is_some_and(|v| v == 0),
            minimized: false,
        });
    }
    Ok(windows)
}

fn list_sway_windows() -> Result<Vec<WindowInfo>, OsError> {
    let out = Command::new("swaymsg")
        .args(["-t", "get_tree"])
        .output()
        .map_err(|e| OsError::Driver(format!("swaymsg failed: {e}")))?;
    if !out.status.success() {
        return Ok(Vec::new());
    }
    let root: Value = serde_json::from_slice(&out.stdout).unwrap_or(Value::Null);
    let mut windows = Vec::new();
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        if node.get("pid").and_then(Value::as_u64).is_some()
            && let Some(title) = node.get("name").and_then(Value::as_str)
            && !title.trim().is_empty()
        {
            let rect = node.get("rect");
            windows.push(WindowInfo {
                id: node
                    .get("id")
                    .and_then(Value::as_u64)
                    .map(|id| id.to_string())
                    .unwrap_or_default(),
                title: title.to_string(),
                process_name: node
                    .get("app_id")
                    .and_then(Value::as_str)
                    .unwrap_or("sway")
                    .to_string(),
                bounds: Rect {
                    x: rect
                        .and_then(|r| r.get("x"))
                        .and_then(Value::as_i64)
                        .unwrap_or(0) as i32,
                    y: rect
                        .and_then(|r| r.get("y"))
                        .and_then(Value::as_i64)
                        .unwrap_or(0) as i32,
                    width: rect
                        .and_then(|r| r.get("width"))
                        .and_then(Value::as_u64)
                        .unwrap_or(0) as u32,
                    height: rect
                        .and_then(|r| r.get("height"))
                        .and_then(Value::as_u64)
                        .unwrap_or(0) as u32,
                },
                focused: node
                    .get("focused")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                minimized: false,
            });
        }
        if let Some(children) = node.get("nodes").and_then(Value::as_array) {
            stack.extend(children.iter().cloned());
        }
        if let Some(floating) = node.get("floating_nodes").and_then(Value::as_array) {
            stack.extend(floating.iter().cloned());
        }
    }
    Ok(windows)
}

fn read_atspi_tree(max_nodes: usize) -> Result<Vec<UiNode>, OsError> {
    let session = zbus::blocking::Connection::session()
        .map_err(|e| OsError::Driver(format!("Session D-Bus connection failed: {e}")))?;
    let addr_reply = session
        .call_method(
            Some("org.a11y.Bus"),
            "/org/a11y/bus",
            Some("org.a11y.Bus"),
            "GetAddress",
            &(),
        )
        .map_err(|e| OsError::Unsupported(format!("AT-SPI2 org.a11y.Bus unavailable: {e}")))?;
    let a11y_addr: String = addr_reply
        .body()
        .deserialize()
        .map_err(|e| OsError::Driver(format!("AT-SPI2 GetAddress decode failed: {e}")))?;

    let a11y = zbus::blocking::connection::Builder::address(a11y_addr.as_str())
        .map_err(|e| OsError::Driver(format!("Invalid AT-SPI2 bus address: {e}")))?
        .build()
        .map_err(|e| OsError::Driver(format!("AT-SPI2 connect failed: {e}")))?;

    let budget = max_nodes.saturating_mul(4).max(240);
    let mut collected = Vec::with_capacity(max_nodes.min(128));
    let mut queue = VecDeque::new();
    queue.push_back((
        "org.a11y.atspi.Registry".to_string(),
        "/org/a11y/atspi/accessible/root".to_string(),
        0usize,
    ));

    while let Some((bus_name, path, depth)) = queue.pop_front() {
        if collected.len() >= budget {
            break;
        }
        if depth > 0 {
            let name = a11y
                .call_method(
                    Some(bus_name.as_str()),
                    path.as_str(),
                    Some("org.freedesktop.DBus.Properties"),
                    "Get",
                    &("org.a11y.atspi.Accessible", "Name"),
                )
                .ok()
                .and_then(|m| m.body().deserialize::<zbus::zvariant::OwnedValue>().ok())
                .and_then(|v| String::try_from(v).ok())
                .unwrap_or_default();

            let role_name = a11y
                .call_method(
                    Some(bus_name.as_str()),
                    path.as_str(),
                    Some("org.a11y.atspi.Accessible"),
                    "GetRoleName",
                    &(),
                )
                .ok()
                .and_then(|m| m.body().deserialize::<String>().ok())
                .unwrap_or_default();

            let states = a11y
                .call_method(
                    Some(bus_name.as_str()),
                    path.as_str(),
                    Some("org.a11y.atspi.Accessible"),
                    "GetState",
                    &(),
                )
                .ok()
                .and_then(|m| m.body().deserialize::<Vec<u32>>().ok())
                .unwrap_or_default();

            let state_word = states.first().copied().unwrap_or(0);
            let enabled = (state_word & (1 << 8)) != 0;
            let focused = (state_word & (1 << 12)) != 0;
            let visible = (state_word & (1 << 30)) != 0;
            let role = map_atspi_role(&role_name);
            let is_sensitive = role_name.eq_ignore_ascii_case("password text");

            if visible
                && let Ok(ext_msg) = a11y.call_method(
                    Some(bus_name.as_str()),
                    path.as_str(),
                    Some("org.a11y.atspi.Component"),
                    "GetExtents",
                    &(0u32,),
                )
                && let Ok((x, y, w, h)) = ext_msg.body().deserialize::<(i32, i32, i32, i32)>()
                && w > 0
                && h > 0
                && (!name.trim().is_empty() || role.is_interactive())
            {
                collected.push(UiNode {
                    index: 0,
                    id: format!("atspi_{}", collected.len()),
                    name,
                    role,
                    bounds: Rect {
                        x,
                        y,
                        width: w as u32,
                        height: h as u32,
                    },
                    enabled,
                    focused,
                    is_sensitive,
                });
            }
        }

        if depth < 14
            && let Ok(children_msg) = a11y.call_method(
                Some(bus_name.as_str()),
                path.as_str(),
                Some("org.a11y.atspi.Accessible"),
                "GetChildren",
                &(),
            )
            && let Ok(children) = children_msg
                .body()
                .deserialize::<Vec<(String, zbus::zvariant::OwnedObjectPath)>>()
        {
            for (c_bus, c_path) in children.into_iter().take(48) {
                queue.push_back((c_bus, c_path.as_str().to_string(), depth + 1));
            }
        }
    }

    Ok(filter_interactive_nodes(collected, max_nodes))
}

fn map_atspi_role(role_name: &str) -> UiRole {
    match role_name.trim().to_ascii_lowercase().as_str() {
        "push button" | "toggle button" => UiRole::Button,
        "text" | "entry" | "password text" => UiRole::Input,
        "link" => UiRole::Link,
        "menu item" | "check menu item" | "radio menu item" => UiRole::MenuItem,
        "page tab" => UiRole::Tab,
        "check box" => UiRole::CheckBox,
        "radio button" => UiRole::RadioButton,
        "combo box" => UiRole::ComboBox,
        "slider" => UiRole::Slider,
        "list item" => UiRole::ListItem,
        "frame" | "window" | "dialog" => UiRole::Window,
        "label" | "static" | "heading" => UiRole::Text,
        _ => UiRole::Custom,
    }
}

fn resolve_x11_keysym(key: &str) -> Option<u32> {
    match key.trim().to_ascii_lowercase().as_str() {
        "ctrl" | "control" => Some(0xffe3),
        "shift" => Some(0xffe1),
        "alt" => Some(0xffe9),
        "win" | "super" | "meta" => Some(0xffeb),
        "enter" | "return" => Some(0xff0d),
        "esc" | "escape" => Some(0xff1b),
        "tab" => Some(0xff09),
        "space" => Some(0x0020),
        "backspace" => Some(0xff08),
        "delete" | "del" => Some(0xffff),
        "home" => Some(0xff50),
        "end" => Some(0xff57),
        "pageup" => Some(0xff55),
        "pagedown" => Some(0xff56),
        "left" => Some(0xff51),
        "up" => Some(0xff52),
        "right" => Some(0xff53),
        "down" => Some(0xff54),
        s if s.chars().count() == 1 => char_to_keysym(s.chars().next()?),
        _ => None,
    }
}

fn char_to_keysym(ch: char) -> Option<u32> {
    match ch {
        '\n' | '\r' => Some(0xff0d),
        '\t' => Some(0xff09),
        ' '..='~' => Some(u32::from(ch)),
        _ => Some(0x0100_0000 | u32::from(ch)),
    }
}

fn find_keycode_for_sym(
    min_keycode: u8,
    keysyms_per_keycode: usize,
    keysyms: &[u32],
    sym: u32,
) -> Option<(u8, bool)> {
    if keysyms_per_keycode == 0 {
        return None;
    }
    let keycode_count = keysyms.len() / keysyms_per_keycode;
    for idx in 0..keycode_count {
        let base = idx * keysyms_per_keycode;
        if keysyms[base] == sym {
            return Some((min_keycode.saturating_add(idx as u8), false));
        }
        if keysyms_per_keycode > 1 && keysyms[base + 1] == sym {
            return Some((min_keycode.saturating_add(idx as u8), true));
        }
    }
    None
}

fn check_x11_escape_pressed(conn: &x11rb::rust_connection::RustConnection) -> bool {
    let setup = conn.setup();
    let min_kc = setup.min_keycode;
    let count = setup.max_keycode.saturating_sub(min_kc).saturating_add(1);
    let Ok(kb_cookie) = conn.get_keyboard_mapping(min_kc, count) else {
        return false;
    };
    let Ok(kb) = kb_cookie.reply() else {
        return false;
    };
    let Some((esc_kc, _)) = find_keycode_for_sym(
        min_kc,
        usize::from(kb.keysyms_per_keycode),
        &kb.keysyms,
        0xff1b,
    ) else {
        return false;
    };
    let Ok(km_cookie) = conn.query_keymap() else {
        return false;
    };
    let Ok(km) = km_cookie.reply() else {
        return false;
    };
    let byte_idx = usize::from(esc_kc / 8);
    let bit_mask = 1u8 << (esc_kc % 8);
    km.keys.get(byte_idx).is_some_and(|b| (b & bit_mask) != 0)
}

fn press_x11_hotkey(
    conn: &x11rb::rust_connection::RustConnection,
    root: u32,
    keys: &[String],
) -> Result<(), OsError> {
    let setup = conn.setup();
    let min_kc = setup.min_keycode;
    let count = setup.max_keycode.saturating_sub(min_kc).saturating_add(1);
    let kb = conn
        .get_keyboard_mapping(min_kc, count)
        .map_err(|e| OsError::Driver(format!("get_keyboard_mapping failed: {e}")))?
        .reply()
        .map_err(|e| OsError::Driver(format!("get_keyboard_mapping reply failed: {e}")))?;

    let mut codes = Vec::with_capacity(keys.len());
    for key in keys {
        let sym = resolve_x11_keysym(key)
            .ok_or_else(|| OsError::Driver(format!("Unsupported X11 key name: {key}")))?;
        let (kc, _) = find_keycode_for_sym(
            min_kc,
            usize::from(kb.keysyms_per_keycode),
            &kb.keysyms,
            sym,
        )
        .ok_or_else(|| {
            OsError::Driver(format!("Keysym 0x{sym:x} not mapped on active X11 keymap"))
        })?;
        codes.push(kc);
    }

    for &kc in &codes {
        conn.xtest_fake_input(2, kc, 0, root, 0, 0, 0)
            .map_err(|e| OsError::Driver(format!("XTest KeyPress failed: {e}")))?;
    }
    for &kc in codes.iter().rev() {
        conn.xtest_fake_input(3, kc, 0, root, 0, 0, 0)
            .map_err(|e| OsError::Driver(format!("XTest KeyRelease failed: {e}")))?;
    }
    let _ = conn.flush();
    Ok(())
}

fn type_x11_text(
    conn: &x11rb::rust_connection::RustConnection,
    root: u32,
    text: &str,
) -> Result<usize, OsError> {
    let setup = conn.setup();
    let min_kc = setup.min_keycode;
    let count = setup.max_keycode.saturating_sub(min_kc).saturating_add(1);
    let kb = conn
        .get_keyboard_mapping(min_kc, count)
        .map_err(|e| OsError::Driver(format!("get_keyboard_mapping failed: {e}")))?
        .reply()
        .map_err(|e| OsError::Driver(format!("get_keyboard_mapping reply failed: {e}")))?;

    let shift_kc = find_keycode_for_sym(
        min_kc,
        usize::from(kb.keysyms_per_keycode),
        &kb.keysyms,
        0xffe1,
    )
    .map(|(kc, _)| kc);

    let mut typed = 0usize;
    for ch in text.chars() {
        let Some(sym) = char_to_keysym(ch) else {
            continue;
        };
        if let Some((kc, needs_shift)) = find_keycode_for_sym(
            min_kc,
            usize::from(kb.keysyms_per_keycode),
            &kb.keysyms,
            sym,
        ) {
            if needs_shift && let Some(sk) = shift_kc {
                let _ = conn.xtest_fake_input(2, sk, 0, root, 0, 0, 0);
            }
            let _ = conn.xtest_fake_input(2, kc, 0, root, 0, 0, 0);
            let _ = conn.xtest_fake_input(3, kc, 0, root, 0, 0, 0);
            if needs_shift && let Some(sk) = shift_kc {
                let _ = conn.xtest_fake_input(3, sk, 0, root, 0, 0, 0);
            }
            typed += 1;
        }
    }
    let _ = conn.flush();
    Ok(typed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_tesseract_tsv_lines_and_spans() {
        let tsv = concat!(
            "level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext\n",
            "4\t1\t1\t1\t1\t0\t10\t20\t200\t24\t-1\t\n",
            "5\t1\t1\t1\t1\t1\t10\t20\t50\t24\t96.5\tSave\n",
            "5\t1\t1\t1\t1\t2\t68\t20\t60\t24\t95.0\tDraft\n",
            "5\t1\t1\t2\t1\t1\t10\t60\t90\t22\t92.1\tPublish\n"
        );
        let (text, spans) = parse_tesseract_tsv(tsv);
        assert_eq!(text, "Save Draft\nPublish");
        assert_eq!(spans.len(), 3);
        assert_eq!(spans[0].bounds.x, 10);
        assert_eq!(spans[1].text, "Draft");
        assert_eq!(spans[2].bounds.y, 60);
    }

    #[test]
    fn maps_x11_keysyms_and_atspi_roles() {
        assert_eq!(resolve_x11_keysym("esc"), Some(0xff1b));
        assert_eq!(resolve_x11_keysym("ctrl"), Some(0xffe3));
        assert_eq!(resolve_x11_keysym("a"), Some(u32::from('a')));
        assert_eq!(map_atspi_role("push button"), UiRole::Button);
        assert_eq!(map_atspi_role("password text"), UiRole::Input);
    }
}
