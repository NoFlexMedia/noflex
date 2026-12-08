<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import ArrowCounterClockwise from "phosphor-svelte/lib/ArrowCounterClockwise";
  import Minus from "phosphor-svelte/lib/Minus";
  import Plus from "phosphor-svelte/lib/Plus";
  import { nudge, STEP_REPEAT_MS } from "$listening";
  import Chip from "$components/ui/Chip.svelte";

  /**
   * The one selector for a number the viewer tunes (a book's speed, the sleep
   * timer): the value large, a fine stepper, a slider, presets, and Reset.
   * Steps follow `stepper` from `$listening`, so a held button or key speeds
   * up and lands on round values as the TV's D-pad does. The value can be
   * typed when `parse` is given, and a wheel over it steps.
   *
   * `compact` draws only the stepper, inline. A preset calls `onpick` when
   * given (an action, as starting a timer), else `onchange`.
   *
   * @type {{
   *   value: number,
   *   stepper: import("$listening").Stepper,
   *   format: (value: number) => string,
   *   onchange: (value: number) => void,
   *   label: string,
   *   presets?: readonly number[],
   *   presetLabel?: (value: number) => string,
   *   onpick?: (value: number) => void,
   *   selected?: number | null,
   *   reset?: number | null,
   *   resetLabel?: string,
   *   parse?: ((text: string) => number | null) | null,
   *   slider?: boolean,
   *   compact?: boolean,
   *   hint?: string,
   * }}
   */
  let { value, stepper, format, onchange, label, presets = [], presetLabel = format, onpick, selected = value, reset = null, resetLabel = "Reset", parse = null, slider = true, compact = false, hint = "" } = $props();

  const step = (direction, repeats = 0) => {
    const next = nudge(stepper, value, direction, repeats);
    if (next !== value) onchange(next);
  };

  // ---- holding a stepper button repeats, coarsening as a held key does ---------------
  let holdTimer;
  let repeats = 0;
  function hold(event, direction) {
    if (event.button !== 0) return;
    event.currentTarget.setPointerCapture?.(event.pointerId);
    repeats = 0;
    step(direction);
    clearTimeout(holdTimer);
    const again = () => { repeats++; step(direction, repeats); holdTimer = setTimeout(again, STEP_REPEAT_MS); };
    holdTimer = setTimeout(again, 400);
  }
  const release = () => clearTimeout(holdTimer);
  $effect(() => release);

  // ---- keys and the wheel over the value ----------------------------------------------
  let keyRepeats = 0;
  let lastRepeat = 0;
  function keys(event) {
    if (editing) return;
    const direction = event.key === "ArrowUp" || event.key === "ArrowRight" ? 1 : event.key === "ArrowDown" || event.key === "ArrowLeft" ? -1 : 0;
    if (event.key === "Home") onchange(stepper.min);
    else if (event.key === "End") onchange(stepper.max);
    else if ((event.key === "Enter" || event.key === " ") && parse) startEditing();
    else if (!direction) return;
    else {
      const now = Date.now();
      if (event.repeat && now - lastRepeat < STEP_REPEAT_MS) { event.preventDefault(); return; }
      keyRepeats = event.repeat ? keyRepeats + 1 : 0;
      lastRepeat = now;
      step(direction, keyRepeats);
    }
    event.preventDefault();
  }
  let wheelAt = 0;
  function wheel(event) {
    if (!event.deltaY) return;
    event.preventDefault();
    const now = Date.now();
    if (now - wheelAt < 40) return;
    wheelAt = now;
    step(event.deltaY < 0 ? 1 : -1);
  }

  // ---- typing a value -------------------------------------------------------------------
  let editing = $state(false);
  let draft = $state("");
  let input = $state();
  function startEditing() {
    draft = format(value);
    editing = true;
    queueMicrotask(() => { input?.focus(); input?.select(); });
  }
  function commit() {
    const parsed = parse?.(draft);
    editing = false;
    if (parsed != null && Number.isFinite(parsed)) onchange(parsed);
  }

  const sliderStep = $derived(stepper.unit);
</script>

{#if compact}
  <div class="stepper compact" role="group" aria-label={label}>
    <button type="button" class="icon-btn sm solid" aria-label="Less" disabled={value <= stepper.min} onpointerdown={(event) => hold(event, -1)} onpointerup={release} onpointercancel={release} onlostpointercapture={release} onkeydown={(event) => { if (event.key === "Enter" || event.key === " ") { event.preventDefault(); step(-1); } }}><Minus size={16} /></button>
    <span class="small-value tabular" role="spinbutton" tabindex="0" aria-label={label} aria-valuenow={value} aria-valuemin={stepper.min} aria-valuemax={stepper.max} aria-valuetext={format(value)} onkeydown={keys} onwheel={wheel}>{format(value)}</span>
    <button type="button" class="icon-btn sm solid" aria-label="More" disabled={value >= stepper.max} onpointerdown={(event) => hold(event, 1)} onpointerup={release} onpointercancel={release} onlostpointercapture={release} onkeydown={(event) => { if (event.key === "Enter" || event.key === " ") { event.preventDefault(); step(1); } }}><Plus size={16} /></button>
  </div>
{:else}
  <div class="selector">
    <div class="stepper">
      <button type="button" class="icon-btn solid" aria-label="Less" disabled={value <= stepper.min} onpointerdown={(event) => hold(event, -1)} onpointerup={release} onpointercancel={release} onlostpointercapture={release} onkeydown={(event) => { if (event.key === "Enter" || event.key === " ") { event.preventDefault(); step(-1); } }}><Minus size={18} /></button>
      {#if editing}
        <input class="value tabular" bind:this={input} bind:value={draft} aria-label={label} onblur={commit} onkeydown={(event) => { if (event.key === "Enter") { event.preventDefault(); commit(); } else if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); editing = false; } }} />
      {:else}
        <!-- svelte-ignore a11y_click_events_have_key_events -->
        <span class="value tabular" class:editable={!!parse} role="spinbutton" tabindex="0" aria-label={label} aria-valuenow={value} aria-valuemin={stepper.min} aria-valuemax={stepper.max} aria-valuetext={format(value)} title={parse ? "Type a value" : undefined} onclick={() => parse && startEditing()} onkeydown={keys} onwheel={wheel}>{format(value)}</span>
      {/if}
      <button type="button" class="icon-btn solid" aria-label="More" disabled={value >= stepper.max} onpointerdown={(event) => hold(event, 1)} onpointerup={release} onpointercancel={release} onlostpointercapture={release} onkeydown={(event) => { if (event.key === "Enter" || event.key === " ") { event.preventDefault(); step(1); } }}><Plus size={18} /></button>
    </div>
    {#if slider}
      <input type="range" min={stepper.min} max={stepper.max} step={sliderStep} {value} oninput={(event) => onchange(Number(event.currentTarget.value))} aria-label={label} aria-valuetext={format(value)} />
    {/if}
    {#if hint}<p class="hint">{hint}</p>{/if}
    {#if presets.length || reset != null}
      <div class="presets">
        {#each presets as preset}
          <Chip label={presetLabel(preset)} size="regular" look="outline" selected={selected === preset} onclick={() => (onpick ?? onchange)(preset)} />
        {/each}
        {#if reset != null}
          <button type="button" class="btn sm reset" disabled={value === reset} onclick={() => onchange(reset)}><ArrowCounterClockwise size={15} />{resetLabel}</button>
        {/if}
      </div>
    {/if}
  </div>
{/if}

<style>
  .selector { display: grid; gap: 12px; width: 100%; }
  .stepper { display: grid; grid-template-columns: auto minmax(0, 1fr) auto; align-items: center; gap: 12px; }
  .stepper.compact { display: inline-grid; grid-template-columns: auto auto auto; gap: 8px; }
  .value { justify-self: center; min-width: 6ch; padding: 2px 12px; border-radius: var(--r); font-size: clamp(1.9rem, 6vw, 2.4rem); font-weight: 750; letter-spacing: -0.03em; text-align: center; line-height: 1.15; background: transparent; border: 1px solid transparent; color: var(--text); transition: background var(--t), border-color var(--t); }
  .value.editable { cursor: text; }
  .value.editable:hover { background: var(--surface-2); }
  input.value { width: 7ch; border-color: var(--line-strong); background: var(--surface-2); outline: none; }
  .small-value { min-width: 5ch; text-align: center; font-weight: 700; font-size: 0.95rem; }
  .tabular { font-variant-numeric: tabular-nums; }
  input[type="range"] { width: 100%; height: 22px; accent-color: var(--accent); cursor: pointer; background: transparent; }
  .hint { color: var(--text-3); font-size: 0.8rem; text-align: center; }
  .presets { display: flex; flex-wrap: wrap; gap: 6px; justify-content: center; align-items: center; }
  .reset { color: var(--text-2); }
</style>
