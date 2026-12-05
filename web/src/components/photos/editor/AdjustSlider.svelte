<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import ArrowCounterClockwise from "phosphor-svelte/lib/ArrowCounterClockwise";

  /**
   * One adjustment from `min` to `max` around 0. `oninput(value)` follows
   * the drag, `onchange()` lands it; a double-click or the reset button
   * puts it back to 0 and lands that.
   */
  let { label, value, min = -1, max = 1, step = 0.01, scale = 100, unit = "", oninput, onchange } = $props();
  const id = `adjust-${Math.random().toString(36).slice(2, 8)}`;
  let shown = $derived(Math.round(value * scale * 10) / 10);
  // The track fills from the middle toward the value.
  let from = $derived(((Math.min(0, value) - min) / (max - min)) * 100);
  let to = $derived(((Math.max(0, value) - min) / (max - min)) * 100);

  function reset() {
    if (value === 0) return;
    oninput(0);
    onchange();
  }
</script>

<div class="slider" class:changed={value !== 0}>
  <div class="head">
    <label for={id}>{label}</label>
    <span class="value">{shown > 0 ? "+" : ""}{shown}{unit}</span>
    <button class="icon-btn sm" type="button" aria-label={`Reset ${label.toLowerCase()}`} disabled={value === 0} onclick={reset}><ArrowCounterClockwise size={16} /></button>
  </div>
  <input
    {id}
    type="range"
    {min}
    {max}
    {step}
    {value}
    style:--from="{from}%"
    style:--to="{to}%"
    oninput={(event) => oninput(Number(event.currentTarget.value))}
    onchange={() => onchange()}
    ondblclick={reset}
  />
</div>

<style>
  .slider { display: grid; gap: 2px; }
  .head { display: flex; align-items: center; gap: 8px; min-height: 32px; }
  label { flex: 1; font-size: 0.86rem; color: var(--text-2); }
  .changed label { color: var(--text); }
  .value { font-variant-numeric: tabular-nums; font-size: 0.82rem; color: var(--text-3); min-width: 3.5ch; text-align: right; }
  .changed .value { color: var(--accent); }
  .icon-btn:disabled { opacity: 0; pointer-events: none; }
  input { appearance: none; width: 100%; height: 22px; margin: 0; background: transparent; cursor: pointer; }
  input::-webkit-slider-runnable-track { height: 4px; border-radius: 2px; background: linear-gradient(to right, var(--surface-3) var(--from), var(--accent) var(--from), var(--accent) var(--to), var(--surface-3) var(--to)); }
  input::-moz-range-track { height: 4px; border-radius: 2px; background: linear-gradient(to right, var(--surface-3) var(--from), var(--accent) var(--from), var(--accent) var(--to), var(--surface-3) var(--to)); }
  input::-webkit-slider-thumb { appearance: none; width: 16px; height: 16px; margin-top: -6px; border-radius: 50%; background: var(--text); box-shadow: 0 1px 4px rgb(0 0 0 / 0.5); transition: transform var(--t-fast) var(--ease-out); }
  input::-moz-range-thumb { width: 16px; height: 16px; border: 0; border-radius: 50%; background: var(--text); }
  input:active::-webkit-slider-thumb { transform: scale(1.2); }
  input:focus-visible { outline: 2px solid var(--focus); outline-offset: 2px; border-radius: 4px; }
</style>
