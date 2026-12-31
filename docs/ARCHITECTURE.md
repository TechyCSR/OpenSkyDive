# Tech Stack & Architecture (Option A)

OpenSkyDive uses **Option A: Hybrid Native Rust + Tauri v2 (`Svelte 5`) + Native `tiny-skia` Click-Through Overlay**, focused strictly on **Windows (10/11)** and **Linux (X11 + Wayland)**.

---

## 1. Why Option A Beats Pure Electron & Pure WebView Overlays

| Layer | Technology Choice | Rationale |
| --- | --- | --- |
| **Core Agent, Safety, OS Drivers, MCP** | **Pure Rust** (`Edition 2024`, `tokio`) | Deterministic sub-15 ms input/abort paths, small binary footprint (~15-25 MB), zero Python `.venv` breakage |
| **Interactive HUD & Settings UI** | **Tauri v2 + Svelte 5 + Tailwind CSS v4** | Fast UI iteration, native tray & global shortcuts, system WebView (no 200 MB Chromium shipping inside every release) |
| **Full-Screen Visual Overlay** | **Native Rust (`tiny-skia` + `cosmic-text`)** | Draws click-through boxes, arrows, number badges, and virtual cursor directly onto OS surfaces, avoiding `WebKitGTK` pass-through bugs on Wayland |

---

## 2. Monorepo Crate Breakdown

```text
OpenSkyDive/
├── crates/
│   ├── sky_core/       # Core types, fast-path command parser, frame-diff gate, safety classifier, Stop latch
│   ├── sky_os/         # Unified traits + windows/ (WGC, IUIAutomation, SendInput, WinRT) + linux/ (X11, Wayland Portal/libei, AT-SPI2)
│   ├── sky_overlay/    # Software anti-aliased RGBA renderer (tiny-skia + cosmic-text) & OS click-through window surfaces
│   ├── sky_voice/      # Audio ring buffers, Silero VAD v5, whisper.cpp bindings, live audio websocket streamers
│   ├── sky_ai/         # Unified OpenAI / Gemini Live / Anthropic / OpenRouter / Ollama tool-calling & vision adapters
│   ├── sky_mcp/        # CLI (`openskydive`) + stdio JSON-RPC MCP server + workflow runner
│   └── sky_bench/      # Offline deterministic benchmarks (latency, grounding accuracy, Stop latch, takeover grace)
├── src-tauri/          # Tauri v2 desktop binary bridging Svelte HUD to sky_core / sky_os / sky_overlay
└── src/                # Svelte 5 minimal floating bar, confirmation pill, onboarding & settings drawer
```

---

## 3. Platform Driver Matrix

### Windows 10 / 11 (`crates/sky_os/src/windows/`)
* **Display Capture:** `Windows.Graphics.Capture` (WGC) / DXGI Desktop Duplication (GDI BitBlt fallback in VM/headless tests), paired with `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)` on HUD/overlay windows.
* **UI Tree:** `IUIAutomation` COM via `windows` crate walking visible interactive controls, bounding boxes, states, and automatically skipping `IsPassword` elements.
* **OCR:** WinRT `Windows.Media.Ocr`.
* **Input & Stop Hook:** `SendInput` (fractional DPI scaling + `KEYEVENTF_UNICODE`) + physical keyboard/cursor poll (`GetAsyncKeyState` / `GetCursorPos`) for instant physical takeover and `Esc` abort.
* **Overlay Window:** Layered borderless topmost Win32 window with `WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE` updated via `UpdateLayeredWindow`.
* **Credentials:** Windows Credential Manager (`CredReadW` / `CredWriteW`).

### Linux (`crates/sky_os/src/linux/`)
OpenSkyDive detects session type cleanly at startup (`XDG_SESSION_TYPE`, `WAYLAND_DISPLAY`, `DISPLAY`, `HYPRLAND_INSTANCE_SIGNATURE`, `SWAYSOCK`) and adapts cleanly:
* **X11 Session:**
  * Capture: `x11rb` (`SHM` / `GetImage` with damage tracking).
  * Input: `x11rb` `XTest` / `XInput2`.
  * Overlay: `x11rb` borderless override-redirect window with empty `XShape` input region (`ShapeKind::Input`).
* **Wayland Session (GNOME, KDE, Hyprland, Sway):**
  * Capture: `xdg-desktop-portal` ScreenCast + PipeWire via `zbus` (plus `wlr-screencopy` fast-path on wlroots compositors).
  * Input: `xdg-desktop-portal` RemoteDesktop + `libei` (where global synthetic input is restricted by compositor security).
  * Overlay: `wayland-client` surface with empty `wl_region` input shape (+ `wlr-layer-shell` on wlroots/Hyprland/Sway).
* **Shared Linux Perception & Vault:**
  * UI Tree: `AT-SPI2` over session D-Bus via `zbus`.
  * Secrets: Secret Service API (`org.freedesktop.secrets`) over D-Bus.

---

## 4. Two-Tier Grounding + Dual-Model Execution

```text
Voice / Text Input
   │
   ├─► Local Deterministic Fast-Path (<300 ms) ──► scroll / stop / click #N / back / open app
   │
   ├─► Tier-1 UI Accessibility Tree (5-25 ms, $0) ──► exact element rect match? ──► Execute / Highlight
   │
   └─► Tier-2 Vision + Live Multimodal
          ├── Adaptive pixel-diff frame + compact UI tree summary
          ├── Fast Actor Model (Gemini Live / Realtime / Flash / local Qwen3-VL 2B)
          └── High-DPI Crop Zoom Verification for small targets (<32 px)
```
