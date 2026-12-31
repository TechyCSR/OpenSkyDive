# Planned Features & Function Catalog

OpenSkyDive targets full functional parity with **OpenAI Skydive**, plus deeper local privacy, developer tooling (CLI + MCP), and native speed on **Windows** and **Linux**.

---

## 1. Compact Floating Bar & Seamless Input
* **260x44 Minimal Command Pill:** Floats cleanly at bottom-center without stealing active window focus until clicked or hotkey-triggered.
* **Fluid Voice + Text Switching:** Hold or tap global Talk hotkey (`Ctrl+Space` / configurable), type in the same pill, or enable optional local wake word (`"Hey Sky"`).
* **Mid-Flight Voice Interrupt:** Speak a correction while OpenSkyDive is clicking or typing; the active action pauses cleanly and replans on your latest words.
* **Instant Single-`Esc` Cancel:** One physical `Esc` press aborts audio listening, drops active model streams, halts input output, and clears overlays.

## 2. Live Screen Perception & Grounding
* **HUD-Excluded Continuous Capture:** Captures active monitor or active window in `<10 ms` while masking OpenSkyDive's own HUD and annotation layers so the AI never loops on its own overlay.
* **Tier-1 UI Accessibility Tree (`IUIAutomation` / `AT-SPI2`):** Reads real clickable buttons, menus, inputs, tabs, coordinates, and focused editor text directly from the OS in `5-25 ms` with zero vision tokens.
* **Tier-2 Native OCR & Crop Zoom:** Uses Windows WinRT OCR or Linux local OCR for canvas/legacy windows, plus cropped high-DPI visual inspection around small targets before clicking.
* **Pixel-Diff Frame Gating:** Only uploads new frames when visible regions change or right after an action completes.

## 3. Full-Access Execution Engine
Once authorized under the active safety policy, OpenSkyDive can act across the entire OS:
* **Mouse Precision:** Smooth or instant pointer moves, left/right/middle click, double/triple click, drag-and-drop, and calibrated horizontal/vertical scroll.
* **Keyboard & Shortcuts:** Unicode-safe text typing (works across symbols and non-ASCII text), arbitrary modifier combinations (`Ctrl`, `Alt`, `Shift`, `Win`/`Super`), key hold/release.
* **Window & Process Management:** List windows, bring app to front, snap/tile/resize windows, launch desktop apps by name or binary path, manage multi-monitor focus.
* **Shell, Filesystem & System Tools:** Read/write workspace files, inspect logs, run sandboxed or explicit shell commands with stdout/stderr streaming (strictly gated in non-auto mode).
* **Browser Fast Track:** Optional Chromium DevTools Protocol (CDP) bridge for instant DOM queries, selector clicks, tab switching, and form filling without pixel guessing.

## 4. Draw-on-Screen & Guide Mode ("Point Without Touching")
Matching Skydive's visual teaching abilities:
* **Target Highlighting:** Draw crisp rings, bounding boxes, and arrows around exact buttons (`"Click Export here"`).
* **Numbered Control Overlays:** Type or say `show numbers` to label every clickable UI control (`[1]`, `[2]`, `[3]`), then say `click 3` for 100% deterministic selection.
* **Virtual AI Cursor:** Displays a subtle secondary pointer gliding toward intended targets on the click-through overlay, while physical mouse movement immediately yields control back to you.

## 5. Multi-Model & 100% Offline Support
* **Realtime Multimodal:** Gemini Live WebSocket (audio + live frames) and OpenAI Realtime / ChatGPT Codex integrations.
* **BYOK Vision/Tool Models:** OpenAI, Anthropic Claude, Google Gemini, Groq, OpenRouter, or custom OpenAI-compatible gateways.
* **100% Local Offline Stack:** Bundled `Silero VAD v5` + `whisper.cpp` for local speech + Ollama / `llama.cpp` (`Qwen3-VL` / `Gemma` / local tool models) for fully air-gapped operation.

## 6. Workflows, CLI & MCP Server
* **Deterministic Fast-Path Commands (`<300 ms`):** `scroll up/down`, `stop`, `back`, `click <number>`, `open <app>` execute immediately without any cloud LLM round-trip.
* **Saved Replayable Macros:** Record verified command steps with UI assertions (`expect_text`, `expect_tab`) to replay daily tasks at zero token cost.
* **Headless CLI:** `openskydive doctor`, `openskydive tree`, `openskydive capture`, `openskydive act`, `openskydive run "..."`.
* **Stdio MCP Server:** `openskydive mcp` turns OpenSkyDive into desktop eyes and hands for **Claude Code**, **Codex**, **Antigravity**, and **Cursor**.
