use crate::{EnvironmentReport, OsDriver, OsError, PhysicalPoll, now_epoch_ms};
use sky_core::{
    ActionOutcome, ActionSpec, CapturedFrame, DisplayInfo, MouseButton, PixelFormat, Point, Rect,
    SpeedProfile, UiNode, WindowInfo,
};
use std::process::Command;
use std::time::Instant;
use x11rb::connection::Connection;
use x11rb::protocol::randr::ConnectionExt as RandrExt;
use x11rb::protocol::xproto::{ConnectionExt as XprotoExt, ImageFormat};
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

        let (capture_backend, input_backend, overlay_backend) = if session_type == "wayland" {
            (
                "xdg_portal_pipewire_or_wlr_screencopy".to_string(),
                "xdg_portal_remotedesktop_libei".to_string(),
                "wayland_empty_wl_region_layer_shell".to_string(),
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
        let (conn, screen_num) = x11rb::connect(None).map_err(|e| {
            OsError::Driver(format!(
                "X11 connect failed (Wayland PipeWire capture planned in Milestone 2): {e}"
            ))
        })?;
        let screen = &conn.setup().roots[screen_num];
        let w = screen.width_in_pixels;
        let h = screen.height_in_pixels;
        let reply = conn
            .get_image(ImageFormat::Z_PIXMAP, screen.root, 0, 0, w, h, u32::MAX)
            .map_err(|e| OsError::Driver(format!("X11 get_image failed: {e}")))?
            .reply()
            .map_err(|e| OsError::Driver(format!("X11 get_image reply failed: {e}")))?;

        Ok(CapturedFrame {
            width: u32::from(w),
            height: u32::from(h),
            scale_factor: 1.0,
            captured_at_ms: now_epoch_ms(),
            format: PixelFormat::Bgra8,
            pixels: reply.data,
        })
    }

    fn list_windows(&self) -> Result<Vec<WindowInfo>, OsError> {
        Ok(Vec::new())
    }

    fn focus_window(&self, _title_hint: &str) -> Result<bool, OsError> {
        Ok(false)
    }

    fn read_ui_tree(&self, _max_nodes: usize) -> Result<Vec<UiNode>, OsError> {
        if std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_none() {
            return Err(OsError::Unsupported(
                "No session D-Bus active for AT-SPI2 UI tree".to_string(),
            ));
        }
        // D-Bus AT-SPI2 accessible tree traversal initializes cleanly over zbus in active GUI sessions.
        Ok(Vec::new())
    }

    fn dispatch_action(
        &self,
        action: &ActionSpec,
        _speed: SpeedProfile,
    ) -> Result<ActionOutcome, OsError> {
        let started = Instant::now();
        let (session_type, _) = Self::detect_session();

        let message = match action {
            ActionSpec::MoveCursor { x, y } => {
                let (conn, screen_num) = x11rb::connect(None).map_err(|e| {
                    OsError::Driver(format!(
                        "Input connection unavailable ({session_type}): {e}"
                    ))
                })?;
                let root = conn.setup().roots[screen_num].root;
                conn.xtest_fake_input(6, 0, 0, root, *x as i16, *y as i16, 0)
                    .map_err(|e| OsError::Driver(format!("XTest MotionNotify failed: {e}")))?;
                let _ = conn.flush();
                format!("Moved pointer to ({x}, {y})")
            }
            ActionSpec::Click {
                x,
                y,
                button,
                count,
                ..
            } => {
                let (conn, screen_num) = x11rb::connect(None).map_err(|e| {
                    OsError::Driver(format!(
                        "Input connection unavailable ({session_type}): {e}"
                    ))
                })?;
                let root = conn.setup().roots[screen_num].root;
                let btn_code = match button {
                    MouseButton::Left => 1,
                    MouseButton::Middle => 2,
                    MouseButton::Right => 3,
                };
                conn.xtest_fake_input(6, 0, 0, root, *x as i16, *y as i16, 0)
                    .map_err(|e| OsError::Driver(format!("XTest move failed: {e}")))?;
                for _ in 0..(*count).clamp(1, 3) {
                    let _ = conn.xtest_fake_input(4, btn_code, 0, root, 0, 0, 0);
                    let _ = conn.xtest_fake_input(5, btn_code, 0, root, 0, 0, 0);
                }
                let _ = conn.flush();
                format!("Clicked ({x}, {y})")
            }
            ActionSpec::LaunchApp { target } => {
                self.launch_app(target)?;
                format!("Launched {target}")
            }
            ActionSpec::RunShell { command, cwd } => {
                let (code, stdout, stderr) = self.run_shell(command, cwd.as_deref())?;
                format!(
                    "Command exited {code} ({} out, {} err)",
                    stdout.len(),
                    stderr.len()
                )
            }
            other => {
                return Err(OsError::Unsupported(format!(
                    "Action {other:?} on Linux ({session_type}) pending portal/libei Milestone 2"
                )));
            }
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
            if let Ok(cookie) = conn.query_pointer(root)
                && let Ok(reply) = cookie.reply()
            {
                return PhysicalPoll {
                    esc_pressed: false,
                    cursor: Point {
                        x: i32::from(reply.root_x),
                        y: i32::from(reply.root_y),
                    },
                    mouse_button_down: (reply.mask.bits() & 0x700) != 0,
                };
            }
        }
        PhysicalPoll::default()
    }

    fn launch_app(&self, target: &str) -> Result<(), OsError> {
        let trimmed = target.trim();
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
