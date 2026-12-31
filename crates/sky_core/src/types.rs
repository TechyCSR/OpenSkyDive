use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl Rect {
    #[must_use]
    pub fn center(self) -> Point {
        Point {
            x: self.x + (self.width as i32) / 2,
            y: self.y + (self.height as i32) / 2,
        }
    }

    #[must_use]
    pub fn area(self) -> u64 {
        u64::from(self.width) * u64::from(self.height)
    }

    #[must_use]
    pub fn contains(self, p: Point) -> bool {
        p.x >= self.x
            && p.y >= self.y
            && p.x < self.x.saturating_add(self.width as i32)
            && p.y < self.y.saturating_add(self.height as i32)
    }

    #[must_use]
    pub fn union(self, other: Self) -> Self {
        let left = self.x.min(other.x);
        let top = self.y.min(other.y);
        let right = self
            .x
            .saturating_add(self.width as i32)
            .max(other.x.saturating_add(other.width as i32));
        let bottom = self
            .y
            .saturating_add(self.height as i32)
            .max(other.y.saturating_add(other.height as i32));
        Self {
            x: left,
            y: top,
            width: right.saturating_sub(left).max(0) as u32,
            height: bottom.saturating_sub(top).max(0) as u32,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DisplayInfo {
    pub id: String,
    pub name: String,
    pub bounds: Rect,
    pub scale_factor: f32,
    pub primary: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WindowInfo {
    pub id: String,
    pub title: String,
    pub process_name: String,
    pub bounds: Rect,
    pub focused: bool,
    pub minimized: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UiRole {
    Button,
    Input,
    Link,
    MenuItem,
    Tab,
    Checkbox,
    Radio,
    ComboBox,
    Slider,
    Window,
    Document,
    Text,
    ListItem,
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiNode {
    pub index: usize,
    pub id: String,
    pub name: String,
    pub role: UiRole,
    pub bounds: Rect,
    pub enabled: bool,
    pub focused: bool,
    pub is_sensitive: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PixelFormat {
    Rgba8,
    Bgra8,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CapturedFrame {
    pub width: u32,
    pub height: u32,
    pub scale_factor: f32,
    pub captured_at_ms: u64,
    pub format: PixelFormat,
    #[serde(skip_serializing)]
    pub pixels: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SpeedProfile {
    Fastest,
    #[default]
    Balanced,
    Accurate,
}

impl SpeedProfile {
    #[must_use]
    pub fn cursor_steps(self) -> usize {
        match self {
            Self::Fastest => 1,
            Self::Balanced => 8,
            Self::Accurate => 14,
        }
    }

    #[must_use]
    pub fn target_max_dimension(self) -> u32 {
        match self {
            Self::Fastest => 1024,
            Self::Balanced => 1280,
            Self::Accurate => 1920,
        }
    }

    #[must_use]
    pub fn verify_small_targets(self) -> bool {
        !matches!(self, Self::Fastest)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SafetyMode {
    ReadOnlyGuide,
    #[default]
    AskHighRisk,
    AutoApproveAll,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum MouseButton {
    #[default]
    Left,
    Right,
    Middle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum OverlayTone {
    #[default]
    SafeEmerald,
    GuideCyan,
    RiskAmber,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ActionSpec {
    MoveCursor {
        x: i32,
        y: i32,
    },
    Click {
        x: i32,
        y: i32,
        button: MouseButton,
        count: u8,
        #[serde(default)]
        target_label: Option<String>,
    },
    Drag {
        from: Point,
        to: Point,
    },
    Scroll {
        dx: i32,
        dy: i32,
    },
    TypeText {
        text: String,
    },
    PressHotkey {
        keys: Vec<String>,
    },
    LaunchApp {
        target: String,
    },
    FocusWindow {
        title_hint: String,
    },
    RunShell {
        command: String,
        #[serde(default)]
        cwd: Option<String>,
    },
    DeletePath {
        path: String,
    },
    HighlightOverlay {
        rect: Rect,
        label: Option<String>,
        tone: OverlayTone,
    },
    ClearOverlay,
    StopAll,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "shape", rename_all = "snake_case")]
pub enum OverlayCommand {
    HighlightBox {
        rect: Rect,
        label: Option<String>,
        tone: OverlayTone,
    },
    NumberedBadge {
        index: usize,
        rect: Rect,
        tone: OverlayTone,
    },
    Arrow {
        from: Point,
        to: Point,
        tone: OverlayTone,
    },
    VirtualCursor {
        pos: Point,
        clicking: bool,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActionOutcome {
    pub executed: bool,
    pub latency_ms: u64,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OcrSpan {
    pub text: String,
    pub bounds: Rect,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct OcrResult {
    pub text: String,
    pub spans: Vec<OcrSpan>,
    pub latency_ms: u64,
}
