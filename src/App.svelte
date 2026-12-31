<script lang="ts">
  import { onMount } from 'svelte';
  import { Eye, Mic, Settings2, ShieldAlert, Square, Zap } from 'lucide-svelte';

  type SafetyMode = 'read_only_guide' | 'ask_high_risk' | 'auto_approve_all';
  type SpeedProfile = 'fastest' | 'balanced' | 'accurate';

  interface ConfirmPrompt {
    action: Record<string, unknown>;
    preview: string;
    reason: string;
  }

  interface CommandResult {
    status: 'executed' | 'confirm_required' | 'blocked' | 'needs_llm';
    message: string;
    latencyMs: number;
    confirm?: ConfirmPrompt;
  }

  interface DoctorReport {
    os: string;
    session_type: string;
    compositor: string;
    capture_backend: string;
    ui_tree_backend: string;
    input_backend: string;
    overlay_backend: string;
    display_count: number;
    ready: boolean;
  }

  interface OcrPreview {
    spanCount: number;
    ocrMs: number;
    totalMs: number;
    preview: string;
  }

  let input = $state('');
  let statusText = $state('Ask or command (click X / scroll / show numbers)');
  let safetyMode = $state<SafetyMode>('ask_high_risk');
  let speedProfile = $state<SpeedProfile>('balanced');
  let busy = $state(false);
  let showDrawer = $state(false);
  let pendingConfirm = $state<ConfirmPrompt | null>(null);
  let doctor = $state<DoctorReport | null>(null);
  let ocrInfo = $state<OcrPreview | null>(null);
  let lastLatencyMs = $state<number | null>(null);

  const hasTauri = typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;

  async function invokeCmd<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
    if (!hasTauri) {
      throw new Error('Browser preview mode (run inside Tauri desktop)');
    }
    const { invoke } = await import('@tauri-apps/api/core');
    return invoke<T>(cmd, args);
  }

  async function refreshDoctor() {
    if (!hasTauri) return;
    try {
      doctor = await invokeCmd<DoctorReport>('sky_doctor');
    } catch {
      doctor = null;
    }
  }

  async function scanLocalOcr() {
    if (!hasTauri || busy) return;
    busy = true;
    try {
      ocrInfo = await invokeCmd<OcrPreview>('sky_ocr_preview');
      lastLatencyMs = ocrInfo.ocrMs;
      statusText = `OCR read ${ocrInfo.spanCount} spans in ${ocrInfo.ocrMs} ms`;
    } catch (err) {
      statusText = err instanceof Error ? err.message : String(err);
    } finally {
      busy = false;
    }
  }

  async function submitCommand() {
    const clean = input.trim();
    if (!clean || busy) return;
    busy = true;
    pendingConfirm = null;
    statusText = 'Running...';
    try {
      const res = await invokeCmd<CommandResult>('sky_run_command', {
        input: clean,
        safetyMode,
        speedProfile,
      });
      lastLatencyMs = res.latencyMs;
      if (res.status === 'confirm_required' && res.confirm) {
        pendingConfirm = res.confirm;
        statusText = res.confirm.preview;
      } else {
        statusText = res.message;
        if (res.status === 'executed') {
          input = '';
        }
      }
    } catch (err) {
      statusText = err instanceof Error ? err.message : String(err);
    } finally {
      busy = false;
    }
  }

  async function approvePending() {
    if (!pendingConfirm || busy) return;
    busy = true;
    try {
      const res = await invokeCmd<CommandResult>('sky_approve_pending', {
        action: pendingConfirm.action,
        speedProfile,
      });
      pendingConfirm = null;
      lastLatencyMs = res.latencyMs;
      statusText = res.message;
      input = '';
    } catch (err) {
      statusText = err instanceof Error ? err.message : String(err);
    } finally {
      busy = false;
    }
  }

  async function triggerStop() {
    pendingConfirm = null;
    busy = false;
    input = '';
    if (hasTauri) {
      try {
        await invokeCmd<void>('sky_stop_all');
      } catch {
        // Ignore stop errors
      }
    }
    statusText = 'Stopped cleanly.';
  }

  async function showUiNumbers() {
    input = 'show numbers';
    await submitCommand();
  }

  function handleKeydown(e: KeyboardEvent) {
    if (e.key === 'Escape') {
      e.preventDefault();
      void triggerStop();
    } else if (e.key === 'Enter' && !e.shiftKey) {
      e.preventDefault();
      void submitCommand();
    }
  }

  onMount(() => {
    void refreshDoctor();
    const onGlobalKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        void triggerStop();
      }
    };
    window.addEventListener('keydown', onGlobalKey);
    return () => window.removeEventListener('keydown', onGlobalKey);
  });
</script>

<div class="w-full h-screen flex flex-col items-center justify-end p-2 bg-transparent">
  {#if pendingConfirm}
    <div class="mb-2 w-full max-w-[460px] rounded-2xl border border-amber-400/40 bg-[#0b1220]/95 px-3.5 py-2.5 text-xs text-slate-100 shadow-2xl backdrop-blur-md">
      <div class="flex items-start gap-2">
        <ShieldAlert class="w-4 h-4 text-amber-400 shrink-0 mt-0.5" />
        <div class="flex-1 min-w-0">
          <div class="font-semibold text-amber-200 truncate">{pendingConfirm.preview}</div>
          <div class="text-[11px] text-slate-400 mt-0.5">{pendingConfirm.reason}</div>
        </div>
      </div>
      <div class="mt-2 flex items-center justify-end gap-2">
        <button
          type="button"
          onclick={triggerStop}
          class="px-2.5 py-1 rounded-lg bg-white/10 hover:bg-white/15 text-[11px] text-slate-200 cursor-pointer"
        >
          Cancel
        </button>
        <button
          type="button"
          onclick={approvePending}
          class="px-3 py-1 rounded-lg bg-white text-[#0b1220] font-semibold text-[11px] hover:bg-slate-200 cursor-pointer"
        >
          Allow Once
        </button>
      </div>
    </div>
  {/if}

  {#if showDrawer}
    <div class="mb-2 w-full max-w-[460px] rounded-2xl border border-white/15 bg-[#0b1220]/95 p-3 text-xs text-slate-200 shadow-2xl backdrop-blur-md space-y-2.5">
      <div class="flex items-center justify-between">
        <span class="font-semibold text-white">OpenSkyDive Controls</span>
        {#if lastLatencyMs !== null}
          <span class="font-mono text-[10px] text-emerald-300">{lastLatencyMs} ms</span>
        {/if}
      </div>

      <div class="grid grid-cols-2 gap-2">
        <label class="space-y-1">
          <span class="text-[10px] text-slate-400 block">Safety Mode</span>
          <select
            bind:value={safetyMode}
            class="w-full rounded-lg bg-black/40 border border-white/15 px-2 py-1 text-[11px] text-slate-100"
          >
            <option value="read_only_guide">Guide Only (No Clicks)</option>
            <option value="ask_high_risk">Ask High-Risk (Default)</option>
            <option value="auto_approve_all">Auto-Approve (Opt-In)</option>
          </select>
        </label>

        <label class="space-y-1">
          <span class="text-[10px] text-slate-400 block">Speed Profile</span>
          <select
            bind:value={speedProfile}
            class="w-full rounded-lg bg-black/40 border border-white/15 px-2 py-1 text-[11px] text-slate-100"
          >
            <option value="fastest">Fastest (1-step jump)</option>
            <option value="balanced">Balanced (Default)</option>
            <option value="accurate">Accurate (High-DPI verify)</option>
          </select>
        </label>
      </div>

      {#if doctor}
        <div class="rounded-lg bg-black/35 border border-white/10 px-2.5 py-1.5 text-[10px] font-mono text-slate-300 space-y-1">
          <div class="flex items-center justify-between gap-2">
            <span>{doctor.os} ({doctor.session_type} / {doctor.compositor}) · {doctor.display_count} display(s)</span>
            <button
              type="button"
              onclick={scanLocalOcr}
              class="px-2 py-0.5 rounded bg-white/10 hover:bg-white/20 text-[10px] text-cyan-200 cursor-pointer shrink-0"
            >
              Scan OCR
            </button>
          </div>
          <div class="text-slate-400 truncate">UI: {doctor.ui_tree_backend} · Overlay: {doctor.overlay_backend}</div>
          {#if ocrInfo}
            <div class="text-emerald-300/90 truncate">OCR: {ocrInfo.spanCount} spans in {ocrInfo.ocrMs} ms · {ocrInfo.preview}</div>
          {/if}
        </div>
      {/if}
    </div>
  {/if}

  <div
    data-tauri-drag-region
    class="w-full max-w-[460px] h-[46px] rounded-full border border-white/15 bg-[#090e1a]/95 px-2.5 flex items-center gap-2 shadow-2xl backdrop-blur-md"
  >
    <div class="h-7 w-7 rounded-full bg-emerald-500/20 border border-emerald-400/40 flex items-center justify-center shrink-0">
      <Zap class="w-3.5 h-3.5 text-emerald-300" />
    </div>

    <input
      type="text"
      bind:value={input}
      onkeydown={handleKeydown}
      placeholder={statusText}
      aria-label="OpenSkyDive command bar"
      class="flex-1 min-w-0 bg-transparent text-xs text-slate-100 placeholder:text-slate-400 focus:outline-none select-text"
    />

    <button
      type="button"
      title="Label clickable controls on screen"
      onclick={showUiNumbers}
      class="h-7 px-2 rounded-full border border-white/10 bg-white/5 hover:bg-white/10 text-slate-300 flex items-center gap-1 text-[11px] cursor-pointer shrink-0"
    >
      <Eye class="w-3.5 h-3.5 text-cyan-300" />
      <span>#</span>
    </button>

    <button
      type="button"
      title="Voice input (Milestone 3)"
      class="h-7 w-7 rounded-full border border-white/10 bg-white/5 hover:bg-white/10 text-slate-300 flex items-center justify-center cursor-pointer shrink-0"
    >
      <Mic class="w-3.5 h-3.5" />
    </button>

    <button
      type="button"
      title="Safety, speed, and OS status"
      onclick={() => {
        showDrawer = !showDrawer;
        if (showDrawer) void refreshDoctor();
      }}
      class="h-7 w-7 rounded-full border border-white/10 bg-white/5 hover:bg-white/10 text-slate-300 flex items-center justify-center cursor-pointer shrink-0"
    >
      <Settings2 class="w-3.5 h-3.5" />
    </button>

    <button
      type="button"
      title="Stop everything (Esc)"
      onclick={triggerStop}
      class="h-7 w-7 rounded-full bg-white text-[#090e1a] hover:bg-slate-200 flex items-center justify-center cursor-pointer shrink-0"
    >
      <Square class="w-3 h-3 fill-current" />
    </button>
  </div>
</div>
