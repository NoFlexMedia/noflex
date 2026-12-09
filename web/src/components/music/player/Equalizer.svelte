<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- The equalizer (DESIGN.md Music): ten sliders under the curve they make,
     with the preamp beside them and the presets above; dragging a slider bends
     the curve, and the sound, live. The curve is the filters' own response. -->
<script>
  import ArrowCounterClockwise from "phosphor-svelte/lib/ArrowCounterClockwise";
  import { BANDS, logFrequencies, PRESETS, presetOf, RANGE_DB, response } from "$lib/music/eq.js";
  import Select from "$components/ui/Select.svelte";

  /** `eq` is the equalizer as set; `onchange` gets each change, as it's dragged. */
  let { eq, onchange } = $props();

  const WIDTH = 600, HEIGHT = 150, POINTS = 120;
  const frequencies = logFrequencies(POINTS);
  const x = (frequency) => (Math.log(frequency / 20) / Math.log(20_000 / 20)) * WIDTH;
  const y = (db) => HEIGHT / 2 - (db / (RANGE_DB * 1.5)) * (HEIGHT / 2);

  let curve = $derived.by(() => {
    const shown = { ...eq, enabled: true };
    return response(shown, frequencies).map((db, index) => `${index ? "L" : "M"}${x(frequencies[index]).toFixed(1)} ${y(db).toFixed(1)}`).join(" ");
  });
  let preset = $derived(presetOf(eq.gains)?.id ?? "custom");
  let presets = $derived([...PRESETS.map((item) => ({ value: item.id, label: item.label })), ...(preset === "custom" ? [{ value: "custom", label: "Custom" }] : [])]);

  const label = (frequency) => (frequency >= 1000 ? `${frequency / 1000}k` : String(frequency));
  const signed = (db) => (db > 0 ? `+${db}` : db < 0 ? `−${Math.abs(db)}` : "0");

  function setBand(index, value) {
    const gains = [...eq.gains];
    gains[index] = value;
    onchange({ ...eq, gains });
  }
  function pick(id) {
    const found = PRESETS.find((item) => item.id === id);
    if (found) onchange({ ...eq, gains: [...found.gains] });
  }
</script>

<div class="eq" class:off={!eq.enabled}>
  <div class="top">
    <label class="toggle"><input type="checkbox" class="switch" checked={eq.enabled} onchange={(event) => onchange({ ...eq, enabled: event.currentTarget.checked })} /><span><strong>Equalizer</strong></span></label>
    <span class="presets"><Select value={preset} items={presets} label="Equalizer preset" onchange={pick} disabled={!eq.enabled} /></span>
    <button class="btn ghost sm" onclick={() => onchange({ ...eq, preampDb: 0, gains: BANDS.map(() => 0) })} disabled={!eq.enabled}><ArrowCounterClockwise size={15} />Reset</button>
  </div>

  <svg class="curve" viewBox="0 0 {WIDTH} {HEIGHT}" preserveAspectRatio="none" aria-hidden="true">
    <line x1="0" x2={WIDTH} y1={y(0)} y2={y(0)} class="zero" />
    {#each BANDS as frequency (frequency)}<line x1={x(frequency)} x2={x(frequency)} y1="0" y2={HEIGHT} class="grid" />{/each}
    <path d={curve} class="line" />
  </svg>

  <div class="sliders">
    <div class="band preamp">
      <span class="db tabular">{signed(eq.preampDb)}</span>
      <input type="range" min={-RANGE_DB} max={RANGE_DB} step="0.5" value={eq.preampDb} disabled={!eq.enabled} oninput={(event) => onchange({ ...eq, preampDb: Number(event.currentTarget.value) })} aria-label="Preamp" aria-valuetext="{signed(eq.preampDb)} dB" />
      <span class="hz">Pre</span>
    </div>
    {#each BANDS as frequency, index (frequency)}
      <div class="band">
        <span class="db tabular">{signed(eq.gains[index])}</span>
        <input type="range" min={-RANGE_DB} max={RANGE_DB} step="0.5" value={eq.gains[index]} disabled={!eq.enabled} oninput={(event) => setBand(index, Number(event.currentTarget.value))} aria-label="{label(frequency)}Hz" aria-valuetext="{signed(eq.gains[index])} dB" />
        <span class="hz">{label(frequency)}</span>
      </div>
    {/each}
  </div>
</div>

<style>
  .eq { display: grid; gap: 12px; }
  .top { display: flex; flex-wrap: wrap; align-items: center; gap: 12px; }
  .top .toggle { flex: 1; }
  .presets { min-width: 180px; }
  .curve { width: 100%; height: 120px; border-radius: var(--r); background: var(--surface); border: 1px solid var(--line); }
  .zero { stroke: var(--line-strong); stroke-width: 1; vector-effect: non-scaling-stroke; }
  .grid { stroke: var(--line); stroke-width: 1; vector-effect: non-scaling-stroke; }
  .line { fill: none; stroke: var(--accent); stroke-width: 2.5; vector-effect: non-scaling-stroke; stroke-linejoin: round; transition: opacity var(--t); }
  .off .line { opacity: 0.35; }
  .sliders { display: grid; grid-template-columns: repeat(11, minmax(0, 1fr)); gap: 4px; }
  .band { display: grid; justify-items: center; gap: 6px; }
  .preamp { border-right: 1px solid var(--line); }
  .band input { writing-mode: vertical-lr; direction: rtl; width: 22px; height: 140px; accent-color: var(--accent); cursor: pointer; }
  .band input:disabled { cursor: default; opacity: 0.5; }
  .db { color: var(--text-2); font-size: 0.74rem; }
  .hz { color: var(--text-3); font-size: 0.72rem; }
  @media (max-width: 559px) { .band input { height: 110px; } .db { font-size: 0.66rem; } }
</style>
