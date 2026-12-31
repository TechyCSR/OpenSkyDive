<div align="center">

# OpenSkyDive

**Fast, minimal, open-source AI desktop agent for Linux and Windows.**

Real-time voice, live screen perception, native UI tree control, click-through visual annotations, and full desktop execution in one lightweight **Rust + Tauri v2 + native `tiny-skia` overlay** binary.

[Documentation](docs/README.md) · [Planned Features](docs/FEATURES.md) · [Architecture & Stack](docs/ARCHITECTURE.md) · [Speed Optimization](docs/SPEED_OPTIMIZATION.md) · [Capabilities & Safety](docs/CAPABILITIES_AND_SAFETY.md) · [Minimal UI Spec](docs/DESIGN.md) · [Roadmap](docs/ROADMAP.md)

</div>

---

## Why OpenSkyDive?

OpenAI's **Skydive** proved how fast computer control feels when voice, live screen context, visual pointing, and instant interrupts work together instead of slow screenshot-wait loops. Existing open-source clones often ship either 200-300 MB Electron installers or fragile Python virtual environments.

**OpenSkyDive** takes an **Option A Hybrid Native** approach built specifically for **Windows (10/11)** and **Linux (X11 + Wayland)**:

1. **Pure Rust Core & OS Drivers:** Native `IUIAutomation` / `SendInput` / WGC on Windows and `AT-SPI2` / `x11rb` / `xdg-desktop-portal` + `libei` on Linux, keeping installers small (~15-25 MB) and reaction times sub-20 ms.
2. **Native Click-Through Overlay (`tiny-skia` + `cosmic-text`):** Draws target boxes, arrows, numbered `[1] [2] [3]` badges, and a virtual AI cursor directly onto OS-level transparent click-through surfaces, sidestepping WebKitGTK pass-through bugs on Linux Wayland.
3. **Minimal Floating Pill (`Tauri v2 + Svelte 5`):** A clean `260x44` bar that expands only when showing replies, target previews, or quick confirmations, with a `<15 ms` single-`Esc` kill latch always active.
4. **CLI & Stdio MCP Built In:** Coding agents (Claude Code, Codex, Antigravity, Cursor) and benchmark scripts share the exact same engine over `openskydive mcp`.

---

## Platform Scope

| Platform | Capture & HUD Isolation | UI Tree (Zero-Token Grounding) | Input & Action Execution | Overlay Canvas |
| --- | --- | --- | --- | --- |
| **Windows 10 / 11 (x64 & ARM64)** | Windows Graphics Capture / DXGI + `WDA_EXCLUDEFROMCAPTURE` | Windows `IUIAutomation` COM (`WinRT OCR` fallback) | `SendInput` (Unicode + mouse curves) + Shell/App ops | `WS_EX_LAYERED \| WS_EX_TRANSPARENT \| WS_EX_NOACTIVATE` |
| **Linux X11** | `x11rb` SHM / Composite (HUD masked) | `AT-SPI2` via `zbus` (ONNX/Tesseract fallback) | `XTest` / `XInput2` via `x11rb` | `x11rb` XShape empty input region |
| **Linux Wayland** *(GNOME, KDE, Hyprland, Sway)* | `xdg-desktop-portal` ScreenCast + PipeWire (`wlr-screencopy` on wlroots) | `AT-SPI2` via `zbus` | `xdg-desktop-portal` RemoteDesktop + `libei` | `wayland-client` empty `wl_region` + `wlr-layer-shell` |

---

## Documentation Index

* **[docs/README.md](docs/README.md)** - Documentation hub
* **[docs/FEATURES.md](docs/FEATURES.md)** - Complete feature and tool specification
* **[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)** - Monorepo crate layout, OS drivers, and AI routing
* **[docs/SPEED_OPTIMIZATION.md](docs/SPEED_OPTIMIZATION.md)** - Sub-300 ms voice fast-paths, frame delta gating, and two-tier grounding
* **[docs/CAPABILITIES_AND_SAFETY.md](docs/CAPABILITIES_AND_SAFETY.md)** - Full-access action surface, `Esc` kill latch, physical takeover grace, and secret exclusion
* **[docs/DESIGN.md](docs/DESIGN.md)** - Minimal pill UX, state machine, and overlay visual language
* **[docs/ROADMAP.md](docs/ROADMAP.md)** - Milestone plan from Milestone 1 (core + overlay + MCP) to packaged releases

---

## License

MIT License. See [LICENSE](LICENSE).
