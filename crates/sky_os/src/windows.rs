use crate::{EnvironmentReport, OsDriver, OsError, PhysicalPoll, now_epoch_ms};
use sky_core::{
    ActionOutcome, ActionSpec, CapturedFrame, DisplayInfo, MouseButton, OcrResult, OcrSpan,
    PixelFormat, Point, Rect, SpeedProfile, UiNode, UiRole, WindowInfo, filter_interactive_nodes,
};
use std::borrow::Cow;
use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};
use windows::Globalization::Language;
use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Security::Cryptography::CryptographicBuffer;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, EnumDisplayMonitors, GetDC, GetDIBits, GetMonitorInfoW,
    HDC, HMONITOR, MONITORINFOEXW, ReleaseDC, SRCCOPY, SelectObject,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationTreeWalker,
    UIA_ButtonControlTypeId, UIA_CheckBoxControlTypeId, UIA_ComboBoxControlTypeId,
    UIA_DocumentControlTypeId, UIA_EditControlTypeId, UIA_HyperlinkControlTypeId,
    UIA_ListItemControlTypeId, UIA_MenuItemControlTypeId, UIA_RadioButtonControlTypeId,
    UIA_SliderControlTypeId, UIA_TabItemControlTypeId, UIA_TextControlTypeId,
    UIA_WindowControlTypeId,
};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor, MDT_EFFECTIVE_DPI,
    SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE,
    MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
    MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN,
    MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL, MOUSEINPUT, SendInput,
    VIRTUAL_KEY, VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME, VK_LBUTTON,
    VK_LEFT, VK_LWIN, VK_MENU, VK_NEXT, VK_PRIOR, VK_RBUTTON, VK_RETURN, VK_RIGHT, VK_SHIFT,
    VK_SPACE, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetCursorPos, GetForegroundWindow, GetSystemMetrics, GetWindowRect,
    GetWindowTextLengthW, GetWindowTextW, IsIconic, IsWindowVisible, SM_CXVIRTUALSCREEN,
    SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SW_RESTORE, SetForegroundWindow,
    ShowWindow,
};
use windows::core::{BOOL, HSTRING};

#[derive(Debug, Default)]
pub struct WindowsDriver;

impl WindowsDriver {
    #[must_use]
    pub fn new() -> Self {
        unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }
        Self
    }
}

impl OsDriver for WindowsDriver {
    fn doctor(&self) -> EnvironmentReport {
        let displays = enumerate_displays();
        let uia_ok = init_com_and_uia().is_ok();
        let mut warnings = Vec::new();
        if displays.is_empty() {
            warnings.push("No active display monitors detected.".to_string());
        }
        if !uia_ok {
            warnings.push(
                "IUIAutomation COM initialization failed; Tier-1 tree unavailable.".to_string(),
            );
        }
        EnvironmentReport {
            os: "windows".to_string(),
            arch: std::env::consts::ARCH.to_string(),
            session_type: "win32_desktop".to_string(),
            compositor: "dwm".to_string(),
            capture_backend: "win32_gdi_wgc_ready".to_string(),
            ui_tree_backend: if uia_ok {
                "uiautomation_com".to_string()
            } else {
                "unavailable".to_string()
            },
            input_backend: "send_input_virtualdesk".to_string(),
            overlay_backend: "win32_layered_transparent_tiny_skia".to_string(),
            display_count: displays.len(),
            displays,
            ready: uia_ok,
            warnings,
        }
    }

    fn capture_screen(&self, display_id: Option<&str>) -> Result<CapturedFrame, OsError> {
        let displays = enumerate_displays();
        let target = if let Some(id) = display_id {
            displays
                .iter()
                .find(|d| d.id == id)
                .cloned()
                .or_else(|| displays.first().cloned())
        } else {
            displays
                .iter()
                .find(|d| d.primary)
                .cloned()
                .or_else(|| displays.first().cloned())
        }
        .ok_or_else(|| OsError::Driver("No displays found to capture".to_string()))?;

        capture_rect(target.bounds, target.scale_factor)
    }

    fn ocr_frame(&self, frame: &CapturedFrame) -> Result<OcrResult, OsError> {
        let started = Instant::now();
        if frame.width == 0 || frame.height == 0 || frame.pixels.is_empty() {
            return Err(OsError::Driver(
                "Empty frame passed to WinRT OCR".to_string(),
            ));
        }

        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };

        let bgra: Cow<'_, [u8]> = if frame.format == PixelFormat::Bgra8 {
            Cow::Borrowed(&frame.pixels)
        } else {
            let mut tmp = frame.pixels.clone();
            for px in tmp.as_chunks_mut::<4>().0 {
                px.swap(0, 2);
            }
            Cow::Owned(tmp)
        };

        let ibuffer = CryptographicBuffer::CreateFromByteArray(bgra.as_ref())
            .map_err(|e| OsError::Driver(format!("WinRT CryptographicBuffer failed: {e}")))?;
        let bitmap = SoftwareBitmap::CreateCopyWithAlphaFromBuffer(
            &ibuffer,
            BitmapPixelFormat::Bgra8,
            frame.width as i32,
            frame.height as i32,
            BitmapAlphaMode::Premultiplied,
        )
        .map_err(|e| OsError::Driver(format!("WinRT SoftwareBitmap failed: {e}")))?;

        let engine = OcrEngine::TryCreateFromUserProfileLanguages()
            .or_else(|_| {
                let lang = Language::CreateLanguage(&HSTRING::from("en-US"))?;
                OcrEngine::TryCreateFromLanguage(&lang)
            })
            .map_err(|e| OsError::Driver(format!("WinRT OcrEngine creation failed: {e}")))?;

        let async_op = engine
            .RecognizeAsync(&bitmap)
            .map_err(|e| OsError::Driver(format!("WinRT RecognizeAsync failed: {e}")))?;
        let result = async_op
            .join()
            .map_err(|e| OsError::Driver(format!("WinRT RecognizeAsync join failed: {e}")))?;

        let lines = result
            .Lines()
            .map_err(|e| OsError::Driver(format!("WinRT OcrResult Lines failed: {e}")))?;

        let mut line_texts = Vec::new();
        let mut spans = Vec::new();
        for line in &lines {
            if let Ok(text) = line.Text() {
                let s = text.to_string_lossy();
                let trimmed = s.trim();
                if !trimmed.is_empty() {
                    line_texts.push(trimmed.to_string());
                }
            }
            if let Ok(words) = line.Words() {
                for word in &words {
                    if let (Ok(wt), Ok(rect)) = (word.Text(), word.BoundingRect()) {
                        let text = wt.to_string_lossy().trim().to_string();
                        if !text.is_empty() && rect.Width > 0.0 && rect.Height > 0.0 {
                            spans.push(OcrSpan {
                                text,
                                bounds: Rect {
                                    x: rect.X.round() as i32,
                                    y: rect.Y.round() as i32,
                                    width: rect.Width.round().max(1.0) as u32,
                                    height: rect.Height.round().max(1.0) as u32,
                                },
                            });
                        }
                    }
                }
            }
        }

        Ok(OcrResult {
            text: line_texts.join("\n"),
            spans,
            latency_ms: started.elapsed().as_millis() as u64,
        })
    }

    fn list_windows(&self) -> Result<Vec<WindowInfo>, OsError> {
        let fg = unsafe { GetForegroundWindow() };
        let mut state = EnumWindowsState {
            fg,
            windows: Vec::new(),
        };
        unsafe {
            let ptr = &mut state as *mut EnumWindowsState as isize;
            let _ = EnumWindows(Some(enum_windows_cb), LPARAM(ptr));
        }
        Ok(state.windows)
    }

    fn focus_window(&self, title_hint: &str) -> Result<bool, OsError> {
        let needle = title_hint.trim().to_ascii_lowercase();
        if needle.is_empty() {
            return Ok(false);
        }
        let wins = self.list_windows()?;
        if let Some(hit) = wins
            .into_iter()
            .find(|w| w.title.to_ascii_lowercase().contains(&needle))
            && let Ok(raw) = hit.id.parse::<isize>()
        {
            let hwnd = HWND(raw as *mut c_void);
            unsafe {
                if IsIconic(hwnd).as_bool() {
                    let _ = ShowWindow(hwnd, SW_RESTORE);
                }
                let ok = SetForegroundWindow(hwnd).as_bool();
                return Ok(ok);
            }
        }
        Ok(false)
    }

    fn read_ui_tree(&self, max_nodes: usize) -> Result<Vec<UiNode>, OsError> {
        let uia = init_com_and_uia()?;
        let walker = unsafe {
            uia.ControlViewWalker()
                .map_err(|e| OsError::Driver(format!("ControlViewWalker failed: {e}")))?
        };
        let fg = unsafe { GetForegroundWindow() };
        let root = if !fg.is_invalid() {
            unsafe { uia.ElementFromHandle(fg) }.or_else(|_| unsafe { uia.GetRootElement() })
        } else {
            unsafe { uia.GetRootElement() }
        }
        .map_err(|e| OsError::Driver(format!("ElementFromHandle/Root failed: {e}")))?;

        let mut collected = Vec::with_capacity(max_nodes.min(256));
        walk_uia(
            &walker,
            &root,
            0,
            20,
            max_nodes.saturating_mul(4).max(240),
            &mut collected,
        );
        Ok(filter_interactive_nodes(collected, max_nodes))
    }

    fn dispatch_action(
        &self,
        action: &ActionSpec,
        speed: SpeedProfile,
    ) -> Result<ActionOutcome, OsError> {
        let started = Instant::now();
        let message = match action {
            ActionSpec::MoveCursor { x, y } => {
                move_pointer_smooth(*x, *y, speed)?;
                format!("Moved pointer to ({x}, {y})")
            }
            ActionSpec::Click {
                x,
                y,
                button,
                count,
                target_label,
            } => {
                move_pointer_smooth(*x, *y, speed)?;
                let clicks = (*count).clamp(1, 3);
                for _ in 0..clicks {
                    click_mouse(*button)?;
                }
                match target_label {
                    Some(lbl) => format!("Clicked \"{lbl}\" at ({x}, {y})"),
                    None => format!("Clicked at ({x}, {y})"),
                }
            }
            ActionSpec::Drag { from, to } => {
                move_pointer_smooth(from.x, from.y, speed)?;
                send_mouse_flags(MOUSEEVENTF_LEFTDOWN, 0)?;
                move_pointer_smooth(to.x, to.y, SpeedProfile::Balanced)?;
                send_mouse_flags(MOUSEEVENTF_LEFTUP, 0)?;
                format!("Dragged ({}, {}) -> ({}, {})", from.x, from.y, to.x, to.y)
            }
            ActionSpec::Scroll { dx, dy } => {
                if *dy != 0 {
                    send_mouse_flags(MOUSEEVENTF_WHEEL, *dy)?;
                }
                if *dx != 0 {
                    send_mouse_flags(MOUSEEVENTF_HWHEEL, *dx)?;
                }
                format!("Scrolled ({dx}, {dy})")
            }
            ActionSpec::TypeText { text } => {
                type_unicode_text(text)?;
                format!("Typed {} characters", text.chars().count())
            }
            ActionSpec::PressHotkey { keys } => {
                press_key_combo(keys)?;
                format!("Pressed {}", keys.join("+"))
            }
            ActionSpec::LaunchApp { target } => {
                self.launch_app(target)?;
                format!("Launched {target}")
            }
            ActionSpec::FocusWindow { title_hint } => {
                let ok = self.focus_window(title_hint)?;
                if ok {
                    format!("Focused window matching \"{title_hint}\"")
                } else {
                    format!("No visible window matched \"{title_hint}\"")
                }
            }
            ActionSpec::RunShell { command, cwd } => {
                let (code, stdout, stderr) = self.run_shell(command, cwd.as_deref())?;
                format!(
                    "Command exited {code} ({} bytes out, {} bytes err)",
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
        unsafe {
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let esc = (GetAsyncKeyState(i32::from(VK_ESCAPE.0)) as u16 & 0x8000) != 0;
            let lbtn = (GetAsyncKeyState(i32::from(VK_LBUTTON.0)) as u16 & 0x8000) != 0;
            let rbtn = (GetAsyncKeyState(i32::from(VK_RBUTTON.0)) as u16 & 0x8000) != 0;
            PhysicalPoll {
                esc_pressed: esc,
                physical_key_pressed: esc,
                cursor: Point { x: pt.x, y: pt.y },
                mouse_button_down: lbtn || rbtn,
            }
        }
    }

    fn launch_app(&self, target: &str) -> Result<(), OsError> {
        let trimmed = target.trim();
        if trimmed.is_empty() {
            return Err(OsError::Driver("Empty launch target".to_string()));
        }
        Command::new("cmd")
            .args(["/C", "start", "", trimmed])
            .spawn()
            .map_err(|e| OsError::Driver(format!("Failed launching '{trimmed}': {e}")))?;
        Ok(())
    }

    fn run_shell(
        &self,
        command: &str,
        cwd: Option<&str>,
    ) -> Result<(i32, String, String), OsError> {
        let mut cmd = Command::new("powershell");
        cmd.args(["-NoProfile", "-NonInteractive", "-Command", command]);
        if let Some(dir) = cwd {
            cmd.current_dir(dir);
        }
        let out = cmd
            .output()
            .map_err(|e| OsError::Driver(format!("Shell execution failed: {e}")))?;
        let code = out.status.code().unwrap_or(-1);
        Ok((
            code,
            String::from_utf8_lossy(&out.stdout).to_string(),
            String::from_utf8_lossy(&out.stderr).to_string(),
        ))
    }
}

fn init_com_and_uia() -> Result<IUIAutomation, OsError> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
            .map_err(|e| OsError::Driver(format!("CoCreateInstance(CUIAutomation) failed: {e}")))
    }
}

fn walk_uia(
    walker: &IUIAutomationTreeWalker,
    elem: &IUIAutomationElement,
    depth: usize,
    max_depth: usize,
    limit: usize,
    out: &mut Vec<UiNode>,
) {
    if depth > max_depth || out.len() >= limit {
        return;
    }

    let is_password = unsafe { elem.CurrentIsPassword() }
        .map(|b| b.as_bool())
        .unwrap_or(false);
    let is_offscreen = unsafe { elem.CurrentIsOffscreen() }
        .map(|b| b.as_bool())
        .unwrap_or(false);

    if !is_offscreen {
        let enabled = unsafe { elem.CurrentIsEnabled() }
            .map(|b| b.as_bool())
            .unwrap_or(true);
        let focused = unsafe { elem.CurrentHasKeyboardFocus() }
            .map(|b| b.as_bool())
            .unwrap_or(false);
        let rect = unsafe { elem.CurrentBoundingRectangle() }.unwrap_or(RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        });
        let width = (rect.right - rect.left).max(0) as u32;
        let height = (rect.bottom - rect.top).max(0) as u32;

        if width >= 4 && height >= 4 {
            let ct = unsafe { elem.CurrentControlType() }
                .map(|v| v.0)
                .unwrap_or(0);
            let role = map_uia_role(ct);
            let name = if is_password {
                "[PROTECTED]".to_string()
            } else {
                unsafe { elem.CurrentName() }
                    .map(|s| s.to_string())
                    .unwrap_or_default()
            };
            let id = unsafe { elem.CurrentAutomationId() }
                .map(|s| s.to_string())
                .unwrap_or_default();

            if depth > 0 {
                out.push(UiNode {
                    index: out.len() + 1,
                    id,
                    name,
                    role,
                    bounds: Rect {
                        x: rect.left,
                        y: rect.top,
                        width,
                        height,
                    },
                    enabled,
                    focused,
                    is_sensitive: is_password,
                });
            }
        }
    }

    if let Ok(mut child) = unsafe { walker.GetFirstChildElement(elem) } {
        loop {
            if out.len() >= limit {
                break;
            }
            walk_uia(walker, &child, depth + 1, max_depth, limit, out);
            match unsafe { walker.GetNextSiblingElement(&child) } {
                Ok(next) => child = next,
                Err(_) => break,
            }
        }
    }
}

fn map_uia_role(ct: i32) -> UiRole {
    if ct == UIA_ButtonControlTypeId.0 {
        UiRole::Button
    } else if ct == UIA_EditControlTypeId.0 {
        UiRole::Input
    } else if ct == UIA_HyperlinkControlTypeId.0 {
        UiRole::Link
    } else if ct == UIA_MenuItemControlTypeId.0 {
        UiRole::MenuItem
    } else if ct == UIA_TabItemControlTypeId.0 {
        UiRole::Tab
    } else if ct == UIA_CheckBoxControlTypeId.0 {
        UiRole::Checkbox
    } else if ct == UIA_RadioButtonControlTypeId.0 {
        UiRole::Radio
    } else if ct == UIA_ComboBoxControlTypeId.0 {
        UiRole::ComboBox
    } else if ct == UIA_SliderControlTypeId.0 {
        UiRole::Slider
    } else if ct == UIA_WindowControlTypeId.0 {
        UiRole::Window
    } else if ct == UIA_DocumentControlTypeId.0 {
        UiRole::Document
    } else if ct == UIA_TextControlTypeId.0 {
        UiRole::Text
    } else if ct == UIA_ListItemControlTypeId.0 {
        UiRole::ListItem
    } else {
        UiRole::Unknown
    }
}

struct EnumMonitorsState {
    displays: Vec<DisplayInfo>,
}

unsafe extern "system" fn enum_monitors_cb(
    hmon: HMONITOR,
    _hdc: HDC,
    _rect: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    unsafe {
        let state = &mut *(lparam.0 as *mut EnumMonitorsState);
        let mut info: MONITORINFOEXW = zeroed();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        if GetMonitorInfoW(hmon, &mut info.monitorInfo as *mut _).as_bool() {
            let r = info.monitorInfo.rcMonitor;
            let mut dpi_x: u32 = 96;
            let mut dpi_y: u32 = 96;
            let _ = GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
            let scale = (dpi_x as f32) / 96.0;
            let name_len = info
                .szDevice
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(info.szDevice.len());
            let name = String::from_utf16_lossy(&info.szDevice[..name_len]);
            let primary = (info.monitorInfo.dwFlags & 1) != 0;
            state.displays.push(DisplayInfo {
                id: format!("display_{}", state.displays.len()),
                name,
                bounds: Rect {
                    x: r.left,
                    y: r.top,
                    width: (r.right - r.left).max(0) as u32,
                    height: (r.bottom - r.top).max(0) as u32,
                },
                scale_factor: if scale > 0.5 { scale } else { 1.0 },
                primary,
            });
        }
        BOOL(1)
    }
}

fn enumerate_displays() -> Vec<DisplayInfo> {
    let mut state = EnumMonitorsState {
        displays: Vec::new(),
    };
    unsafe {
        let ptr = &mut state as *mut EnumMonitorsState as isize;
        let _ = EnumDisplayMonitors(None, None, Some(enum_monitors_cb), LPARAM(ptr));
    }
    state.displays
}

struct EnumWindowsState {
    fg: HWND,
    windows: Vec<WindowInfo>,
}

unsafe extern "system" fn enum_windows_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    unsafe {
        let state = &mut *(lparam.0 as *mut EnumWindowsState);
        if !IsWindowVisible(hwnd).as_bool() {
            return BOOL(1);
        }
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return BOOL(1);
        }
        let mut buf = vec![0u16; (len as usize) + 1];
        let copied = GetWindowTextW(hwnd, &mut buf);
        if copied <= 0 {
            return BOOL(1);
        }
        let title = String::from_utf16_lossy(&buf[..copied as usize]);
        let mut r = RECT::default();
        if GetWindowRect(hwnd, &mut r).is_err() {
            return BOOL(1);
        }
        let w = (r.right - r.left).max(0) as u32;
        let h = (r.bottom - r.top).max(0) as u32;
        if w == 0 || h == 0 {
            return BOOL(1);
        }
        state.windows.push(WindowInfo {
            id: format!("{}", hwnd.0 as isize),
            title,
            process_name: String::new(),
            bounds: Rect {
                x: r.left,
                y: r.top,
                width: w,
                height: h,
            },
            focused: hwnd == state.fg,
            minimized: IsIconic(hwnd).as_bool(),
        });
        BOOL(1)
    }
}

fn capture_rect(rect: Rect, scale_factor: f32) -> Result<CapturedFrame, OsError> {
    if rect.width == 0 || rect.height == 0 {
        return Err(OsError::Driver(
            "Cannot capture zero-sized rect".to_string(),
        ));
    }
    unsafe {
        let hdc_screen = GetDC(None);
        if hdc_screen.is_invalid() {
            return Err(OsError::Driver("GetDC failed".to_string()));
        }
        let hdc_mem = CreateCompatibleDC(Some(hdc_screen));
        if hdc_mem.is_invalid() {
            let _ = ReleaseDC(None, hdc_screen);
            return Err(OsError::Driver("CreateCompatibleDC failed".to_string()));
        }
        let hbmp = CreateCompatibleBitmap(hdc_screen, rect.width as i32, rect.height as i32);
        if hbmp.is_invalid() {
            let _ = DeleteDC(hdc_mem);
            let _ = ReleaseDC(None, hdc_screen);
            return Err(OsError::Driver("CreateCompatibleBitmap failed".to_string()));
        }
        let old = SelectObject(hdc_mem, hbmp.into());
        let bitblt_res = BitBlt(
            hdc_mem,
            0,
            0,
            rect.width as i32,
            rect.height as i32,
            Some(hdc_screen),
            rect.x,
            rect.y,
            SRCCOPY,
        );

        let mut pixels = vec![0u8; (rect.width as usize) * (rect.height as usize) * 4];
        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: rect.width as i32,
                biHeight: -(rect.height as i32), // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let lines = if bitblt_res.is_ok() {
            GetDIBits(
                hdc_mem,
                hbmp,
                0,
                rect.height,
                Some(pixels.as_mut_ptr().cast()),
                &mut bmi,
                DIB_RGB_COLORS,
            )
        } else {
            0
        };

        let _ = SelectObject(hdc_mem, old);
        let _ = DeleteObject(hbmp.into());
        let _ = DeleteDC(hdc_mem);
        let _ = ReleaseDC(None, hdc_screen);

        if lines == 0 {
            return Err(OsError::Driver("BitBlt / GetDIBits failed".to_string()));
        }

        Ok(CapturedFrame {
            width: rect.width,
            height: rect.height,
            scale_factor,
            captured_at_ms: now_epoch_ms(),
            format: PixelFormat::Bgra8,
            pixels,
        })
    }
}

fn normalize_virtual_coords(x: i32, y: i32) -> (i32, i32) {
    unsafe {
        let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1);
        let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN).max(1);
        let nx = (((x - vx) as i64) * 65535 / ((vw - 1).max(1) as i64)).clamp(0, 65535) as i32;
        let ny = (((y - vy) as i64) * 65535 / ((vh - 1).max(1) as i64)).clamp(0, 65535) as i32;
        (nx, ny)
    }
}

fn move_pointer_smooth(tx: i32, ty: i32, speed: SpeedProfile) -> Result<(), OsError> {
    let steps = speed.cursor_steps().max(1);
    if steps == 1 {
        return set_pointer_abs(tx, ty);
    }
    let mut cur = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut cur);
    }
    for s in 1..=steps {
        let t = s as f32 / steps as f32;
        let ix = cur.x + ((tx - cur.x) as f32 * t).round() as i32;
        let iy = cur.y + ((ty - cur.y) as f32 * t).round() as i32;
        set_pointer_abs(ix, iy)?;
        thread::sleep(Duration::from_millis(6));
    }
    Ok(())
}

fn set_pointer_abs(x: i32, y: i32) -> Result<(), OsError> {
    let (nx, ny) = normalize_virtual_coords(x, y);
    let inp = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: nx,
                dy: ny,
                mouseData: 0,
                dwFlags: MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    send_inputs(&[inp])
}

fn send_mouse_flags(
    flags: windows::Win32::UI::Input::KeyboardAndMouse::MOUSE_EVENT_FLAGS,
    data: i32,
) -> Result<(), OsError> {
    let inp = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: 0,
                dy: 0,
                mouseData: data as u32,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    send_inputs(&[inp])
}

fn click_mouse(button: MouseButton) -> Result<(), OsError> {
    let (down, up) = match button {
        MouseButton::Left => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
        MouseButton::Right => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
        MouseButton::Middle => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP),
    };
    send_mouse_flags(down, 0)?;
    send_mouse_flags(up, 0)
}

fn type_unicode_text(text: &str) -> Result<(), OsError> {
    let mut batch = Vec::with_capacity(text.len() * 2);
    for unit in text.encode_utf16() {
        batch.push(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(0),
                    wScan: unit,
                    dwFlags: KEYEVENTF_UNICODE,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        });
        batch.push(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(0),
                    wScan: unit,
                    dwFlags: KEYEVENTF_UNICODE | KEYEVENTF_KEYUP,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        });
    }
    if !batch.is_empty() {
        send_inputs(&batch)?;
    }
    Ok(())
}

fn press_key_combo(keys: &[String]) -> Result<(), OsError> {
    let mut vks = Vec::with_capacity(keys.len());
    for k in keys {
        vks.push(parse_vk(k)?);
    }
    let mut batch = Vec::with_capacity(vks.len() * 2);
    for &vk in &vks {
        batch.push(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: Default::default(),
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        });
    }
    for &vk in vks.iter().rev() {
        batch.push(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: KEYEVENTF_KEYUP,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        });
    }
    if !batch.is_empty() {
        send_inputs(&batch)?;
    }
    Ok(())
}

fn parse_vk(key: &str) -> Result<VIRTUAL_KEY, OsError> {
    match key.trim().to_ascii_lowercase().as_str() {
        "ctrl" | "control" => Ok(VK_CONTROL),
        "alt" => Ok(VK_MENU),
        "shift" => Ok(VK_SHIFT),
        "win" | "super" | "meta" => Ok(VK_LWIN),
        "enter" | "return" => Ok(VK_RETURN),
        "esc" | "escape" => Ok(VK_ESCAPE),
        "tab" => Ok(VK_TAB),
        "space" => Ok(VK_SPACE),
        "backspace" => Ok(VK_BACK),
        "delete" | "del" => Ok(VK_DELETE),
        "home" => Ok(VK_HOME),
        "end" => Ok(VK_END),
        "pageup" => Ok(VK_PRIOR),
        "pagedown" => Ok(VK_NEXT),
        "left" => Ok(VK_LEFT),
        "right" => Ok(VK_RIGHT),
        "up" => Ok(VK_UP),
        "down" => Ok(VK_DOWN),
        s if s.len() == 1 => {
            let b = s.as_bytes()[0].to_ascii_uppercase();
            Ok(VIRTUAL_KEY(u16::from(b)))
        }
        other => Err(OsError::Driver(format!("Unsupported key name: {other}"))),
    }
}

fn send_inputs(inputs: &[INPUT]) -> Result<(), OsError> {
    let sent = unsafe { SendInput(inputs, size_of::<INPUT>() as i32) };
    if sent != inputs.len() as u32 {
        return Err(OsError::Driver(format!(
            "SendInput dispatched {sent} of {} events (target window may be elevated via UIPI)",
            inputs.len()
        )));
    }
    Ok(())
}
