# Implementation Roadmap

## Milestone 1: Foundation, Native OS Drivers, Overlay & MCP CLI *(Starting Now)*
* [x] Create `TechyCSR/OpenSkyDive` repo & comprehensive architecture/feature/speed/safety/UI `/docs`
* [ ] Cargo workspace: `sky_core`, `sky_os`, `sky_overlay`, `sky_voice`, `sky_ai`, `sky_mcp`, `sky_bench`
* [ ] **`sky_core`:** Core data types, deterministic fast-path voice/text command parser (`<300 ms` path), pixel-diff delta detector, 3-mode safety guard (`ReadOnlyGuide`, `AskRisky`, `AutoApproveAll`), `StopSignal` + Talk takeover grace state machine + unit tests
* [ ] **`sky_os`:**
  * **Windows:** `IUIAutomation` live UI tree reader (skipping `IsPassword`), fast screen capture, `SendInput` mouse/keyboard + physical `Esc`/cursor takeover detector, `EnumWindows` / focus
  * **Linux:** X11/Wayland compositor detector (`doctor`), `x11rb` XShm/XTest + `AT-SPI2` (`zbus`) + `xdg-desktop-portal` / `libei` abstractions
* [ ] **`sky_overlay`:** Native `tiny-skia` bitmap rasterizer (`boxes`, `numbered [1][2][3] pills`, `arrows`, `virtual cursor`) + Windows `WS_EX_LAYERED | WS_EX_TRANSPARENT` click-through surface & Linux X11/Wayland surface wiring
* [ ] **`sky_mcp`:** Working CLI (`doctor`, `tree`, `capture`, `highlight`, `act`, `mcp`) + stdio JSON-RPC MCP server
* [ ] **Minimal Tauri v2 + Svelte 5 Pill UI** + dual-OS GitHub Actions CI (`windows-latest` + `ubuntu-latest`)

## Milestone 2: High-Speed Capture, OCR & Action Precision
* [ ] Windows `Windows.Graphics.Capture` (WGC) continuous frame stream + Linux PipeWire `ScreenCast` live buffer
* [ ] WinRT `Windows.Media.Ocr` + Linux local OCR fallback
* [ ] Cropped high-DPI vision verification zoom for `<36 px` UI elements
* [ ] Global `Esc` low-level hook + physical takeover interrupt tests (`sky_bench`)

## Milestone 3: Real-Time Voice & Two-Tier AI Engine
* [ ] `Silero VAD v5` + streaming `whisper.cpp` connected directly to `sky_core::fast_path` (`<300 ms` local voice actions)
* [ ] **Gemini Live** WebSocket (audio + pixel-diff screen stream) + **OpenAI Realtime / Codex** + **Anthropic / OpenRouter / Ollama (`Qwen3-VL`)**
* [ ] Speculative mid-speech lookahead + Browser CDP Fast Track

## Milestone 4: Workflows, Hardening & Releases
* [ ] Saved deterministic macro workflows with UI-tree assertions (`expect_text`, `expect_tab`)
* [ ] Pre-upload secret scrubber & OS Keyring integration (Credential Manager / Linux Secret Service)
* [ ] Authenticode Windows NSIS/ZIP + Linux `.AppImage` / `.deb` release pipelines + signed auto-updater
