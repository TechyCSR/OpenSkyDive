# Full-Access Capabilities & Safety Architecture

OpenSkyDive is designed to do **anything a human can do on their desktop** while keeping the user unmistakably in control. High capability requires equally fast safety controls.

---

## 1. Full-Access Capability Surface

When permitted by your active safety profile, OpenSkyDive executes across six domains:

1. **Mouse & Pointer Control:** Arbitrary screen/display coordinates, drag-and-drop, multi-button clicks, smooth scrolling, and virtual secondary pointer visualization.
2. **Keyboard Automation:** Full Unicode string injection, system hotkeys, modal navigation, and editor typing.
3. **Window & OS App Control:** Discover all top-level windows, switch focus, snap/minimize/maximize, launch applications, monitor display geometry & DPI scale.
4. **Browser & DOM Precision:** Optional CDP tab inspection, DOM element lookup, form autofill, link navigation.
5. **Shell, Code & Filesystem Execution:** Run commands, read/patch workspace files, tail process logs, inspect ports (strictly gated outside opt-in unattended mode).
6. **External Agent Integration (`MCP`):** Expose all desktop perception and action tools cleanly to Claude Code, Codex, Antigravity, or Cursor over `stdio`.

---

## 2. Three-Tier Permission Model (Inspired by `opensky` & `freefall` PR #3680)

Users choose how much autonomy OpenSkyDive has in **Settings -> Safety**:

| Mode | Behavior |
| --- | --- |
| **1. Guide Only (Read-Only)** | Zero synthetic clicks or keystrokes. Captures screen/UI tree, draws highlight boxes, arrows, and `[1][2][3]` numbers cleanly so *you* click. |
| **2. Ask on High-Risk (Default)** | Navigation, focus, reading, highlighting, and scrolling execute immediately; a compact **1-button local Confirm pill** pauses before:<br>- Shell commands / terminal execution<br>- File deletion, overwrite, or moves<br>- Form submissions, emails/messages sent, social posts<br>- Checkout, billing, payments, account/security settings |
| **3. Auto-Approve Everything (Opt-In)** | Explicit off-by-default Settings toggle for hands-free unattended workflows (still strictly obeys `Esc` kill switch and physical takeover pause). |

---

## 3. Instant Emergency Stop & Physical Takeover Grace

Real desktop agents fail badly when they either refuse to yield the mouse OR accidentally cancel themselves the moment you release a push-to-talk hotkey. OpenSkyDive handles both cleanly:

* **Single-`Esc` Global Kill Latch (`< 15 ms`):**
  * A single `Esc` keypress anywhere on the system immediately trips an atomic `StopSignal`, halts voice listening, cancels streaming model output, stops mouse/keyboard dispatch, and clears visual overlays.
* **Physical Input Takeover:**
  * While OpenSkyDive executes an action plan, moving your physical mouse beyond a small deadzone (`> 18 px`) or pressing a physical key immediately pauses the agent and yields control back to you.
* **Talk Hotkey Takeover Grace Window (~500 ms):**
  * Learned directly from real-world failures (`freefall` PR `#3680`): key-up events from releasing the Talk shortcut (or slight hand jitter while finishing speech) must **not** trigger a false physical takeover abort during the **500 ms grace window** right after `end_audio()` submits your command.

---

## 4. Privacy, Secrets & Signing Hygiene

* **Password & Secure Field Exclusion:** Both `IUIAutomation` (`IsPassword == true`) and `AT-SPI2` (`Role::PasswordText`) strictly redact node values and skip text extraction.
* **Pre-Upload Secret Redaction:** Optional regex + entropy scrubber blurs/masks API keys (`sk-`, `AIza`, `ghp_`, JWTs) in text payloads before sending context to cloud providers.
* **Local Key Vault:** API keys never sit in plain JSON files; stored in **Windows Credential Manager** or **Linux Secret Service (`D-Bus`)**.
* **Explicit Outbound Transparency:** The pill shows a crisp live dot whenever screen frames or audio leave the machine to a cloud provider vs staying 100% local.
* **Packaging & AV Honesty:** Synthetic input apps (`SendInput` / `libei`) trigger Windows SmartScreen/Defender heuristics when unsigned. Production Windows releases plan for **Authenticode code signing**, and Linux releases publish verified SHA-256 checksums for `.AppImage` / `.deb`.
