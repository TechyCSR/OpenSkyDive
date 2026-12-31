# Speed & Latency Optimization Playbook

Most open-source desktop agents feel sluggish because every command triggers a multi-megabyte screenshot encode, a cold HTTPS handshake, and a 3-5 second frontier model round-trip.

OpenSkyDive matches **OpenAI Skydive** responsiveness by eliminating work at every stage of the loop.

---

## 1. End-to-End Latency Budgets

| Stage | Naive Agent | OpenSkyDive Target | How We Hit It |
| --- | --- | --- | --- |
| Voice endpoint to command | 800–1,800 ms | **< 280 ms** | Local Silero VAD v5 + streaming `whisper.cpp` + deterministic local intent grammar |
| Screen frame grab | 60–180 ms | **< 10 ms** | WGC/DXGI dirty rects (Win), `XShm` / `wlr-screencopy` / PipeWire zero-copy buffers (Linux) |
| Target control lookup | 1,500–4,000 ms (LLM) | **5–25 ms ($0)** | `IUIAutomation` / `AT-SPI2` tree indexing + fuzzy label match before vision fallback |
| Overlay highlight / virtual pointer | 50–150 ms (DOM reflow) | **< 4 ms** | `tiny-skia` software rasterizer pushing premultiplied BGRA dirty rect directly |
| Emergency `Esc` / physical takeover | 200–1,000 ms | **< 15 ms** | Atomic `CancellationToken` polled directly inside audio, stream, and input loops |

---

## 2. Ten Concrete Optimizations Built Into Core

1. **Zero-LLM Deterministic Fast-Path (`sky_core::fast_path`):**
   * Commands like `"scroll down"`, `"scroll up"`, `"stop"`, `"click 4"`, `"show numbers"`, `"go back"`, and `"switch to chrome"` parse in microseconds locally right after ASR and fire immediately with **zero model calls or screenshots**.
2. **Tier-1 UI Tree Before Vision:**
   * Keep a cached, pruned snapshot of the foreground window's `IUIAutomation` / `AT-SPI2` interactive nodes (skipping invisible/off-screen containers). When a control name matches unambiguously (e.g., `"Mute"`, `"New Tab"`), execute or highlight from live OS coordinates directly.
3. **Pixel-Diff Frame Gating (`sky_core::delta`):**
   * Compute fast perceptual block deltas over downsampled tiles (`16x16` blocks). If `< 0.5%` changed between frames while idle, skip JPEG/WebP encoding and skip uploading duplicate frames to Gemini Live / Vision endpoints.
4. **Adaptive Resolution Scaling + High-DPI Crop Zoom:**
   * Stream general context at `1024px–1280px` longest edge (`~45-80 KB` WebP/JPEG q75, ~3x faster to upload & tokenize than 4K), then issue a cheap second **cropped native-DPI zoom** only around small icons (`< 36 px`) to guarantee click precision.
5. **Speculative Streaming Lookahead:**
   * While speech is mid-sentence (`Silero VAD` active), warm TLS/WebSocket connections and pre-capture the active window's UI tree so the planner begins immediately on VAD speech-end.
6. **Two-Model Separation (Actor vs Planner):**
   * Route reactive clicks, scrolls, and short single-step confirmations through a low-latency model (`Gemini Live`, `GPT-4o/Realtime/Flash`, or local `Qwen3-VL 2B`); reserve heavy reasoning models only for multi-step planning.
7. **Persistent Connection Pools & Keepalive:**
   * Pre-warm `reqwest` HTTP/2 pools (`tcp_nodelay`, 90s idle pool) and maintain persistent **Gemini Live / OpenAI Realtime WebSockets** while a session is open (`0 ms` TLS handshake overhead per turn).
8. **Async Parallel Audio + Capture + Overlay:**
   * Never block the UI or input loop on image compression; encode frames on a dedicated Tokio blocking worker while the overlay thread paints at native refresh timing.
9. **Browser Fast Track (CDP):**
   * When automating Chromium browsers with DevTools enabled, execute selector queries and scrolls directly over local WebSocket (`1-3 ms`) instead of slow screen-capture + coordinate guessing.
10. **Regression Benchmarks (`crates/sky_bench`):**
    * Automated CI benchmarks assert deterministic fast-path parse latency, UI tree indexing throughput, `tiny-skia` rasterization timing, and `< 15 ms` stop-signal propagation.
