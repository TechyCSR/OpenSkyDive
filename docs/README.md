# OpenSkyDive Documentation

Welcome to the engineering and product specifications for **OpenSkyDive**, an ultra-fast, minimal open-source OpenAI Skydive alternative engineered for **Linux (X11 + Wayland)** and **Windows (10/11)**.

## Guides & Specifications

1. **[Planned Features & Function Catalog](FEATURES.md)** - Complete breakdown of voice control, live perception, desktop/browser/shell execution, visual draw-on-screen guidance, saved workflows, CLI, and MCP tools.
2. **[Tech Stack & Architecture (Option A)](ARCHITECTURE.md)** - Workspace crates, OS trait abstractions, Windows & Linux native drivers, and AI/voice pipelines.
3. **[Speed & Latency Optimization Playbook](SPEED_OPTIMIZATION.md)** - How OpenSkyDive avoids slow screenshot loops: deterministic `<300 ms` local voice fast-paths, `0-token` UI-tree grounding, pixel-diff capture gating, and cropped zoom verification.
4. **[Full-Access Capabilities & Safety](CAPABILITIES_AND_SAFETY.md)** - Unrestricted action execution paired with `Read-Only Guide`, `Ask High-Risk` (default), and `Opt-In Auto-Approve` modes, single-`Esc` emergency kill, physical takeover + talk grace windows, and credential protection.
5. **[Minimal UI & Visual Overlay Design](DESIGN.md)** - Strict compact bar ergonomics (`260x44`), single-action clarity, never-stuck error states, and native `tiny-skia` click-through drawing rules.
6. **[Implementation Roadmap](ROADMAP.md)** - Phased milestones and verification benchmarks.
