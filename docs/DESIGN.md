# Minimal UI & Visual Overlay Design (`DESIGN.md`)

Inspired by the tight product discipline of **OpenAI Skydive** and **`saadkamal/opensky`**, OpenSkyDive stays **out of the way until needed** and uses plain human language everywhere.

---

## 1. Core Design Rules

1. **Small Until Needed:** Idle state is a single floating pill (`260 x 44 px`, bottom-center above the taskbar/dock). It expands vertically only to show a concise reply, an action preview, or a Confirm prompt, then collapses cleanly.
2. **Never Steal Focus Passively:** Viewing screenshots, drawing visual guides, or listening for hotkeys never rips keyboard focus away from the user's active IDE, browser, or terminal.
3. **One Primary CTA Per State:** Confirmations show the exact target and action in plain words with one primary button (e.g., **`Run Command`**, **`Click Pay Now`**) and a clear **`Stop`** / **`Cancel`**. Never generic `"OK"`.
4. **Stop Always Within Reach:** Whenever OpenSkyDive is listening, thinking, or acting, a crisp white **`Stop`** circle (`Esc`) sits at the fixed right slot of the pill.
5. **No Technical Jargon in UI Errors:**
   * Bad: `"AT-SPI2 D-Bus timeout / Wayland RemoteDesktop portal denied"`
   * Good: `"Linux Wayland blocked input control. Enable Remote Desktop permission in the prompt or run under X11."`
6. **Zero Visual Clutter During Execution:** Clicking and typing show only the subtle **virtual AI pointer** and a tiny 1-line pill status (`"Clicking Send..."`), hiding bulky chat history until toggled open.

---

## 2. Visual Surface States

```text
1. Idle Pill (260x44)
   [ ● Sky ]  Ask or press Ctrl+Space...   [Mic] [⚙]

2. Listening (Live Waveform)
   [ ~~~~ ]   "Find the export button..."  [■ Stop]

3. Guiding / Drawing (Read-Only Overlay)
   - Transparent click-through layer highlights target box + arrow + label
   - Pill: "Click Export at top-right"     [Do it for me] [✕]

4. Acting (Active Plan)
   - Virtual blue/cyan cursor glides on click-through layer
   - Pill: "Opening Settings -> Audio..."  [■ Stop (Esc)]

5. Risky Confirm Gate
   [ ! ] Run `rm -rf ./dist` in terminal?
   [ Allow Once ]   [ Don't Run ]
```

---

## 3. Native `tiny-skia` Overlay Spec (`crates/overlay`)

Rendering annotations natively via `tiny-skia` + `cosmic-text` guarantees crisp 60+ FPS drawing and genuine zero-input click-through across **Windows** and **Linux (X11 + Wayland)**:

* **Target Highlights:** Rounded `2 px` stroke (`#10B981` emerald for safe targets, `#38BDF8` cyan for guidance, `#F59E0B` amber for risky actions) with soft 12% tinted fill.
* **Numbered Control Pills (`show numbers`):** High-contrast pill badges (`#0B1220` background, `#F8FAFC` bold monospace index `1..99`) pinned cleanly to top-left corners without overlapping sibling badges.
* **Virtual AI Cursor:** Smooth interpolated pointer glyph with subtle trailing ring so users track where clicks are about to land before impact.
* **Self-Exclusion:** On Windows, both the Tauri pill and the `tiny-skia` overlay window carry `WDA_EXCLUDEFROMCAPTURE` (optional toggle for demo recording); on capture pipelines, frames clip or skip OpenSkyDive window handles cleanly.
