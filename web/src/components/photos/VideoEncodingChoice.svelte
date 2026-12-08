<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import Chip from "$components/ui/Chip.svelte";
  import Segmented from "$components/ui/Segmented.svelte";
  import { ENCODINGS, effortHint, effortsUpTo, whichVideos } from "$lib/photos/videoEncoding.js";

  /**
   * How the storage saver makes a library's video copies: one card per way
   * the administrator allows and the server runs, best first, each with what
   * it saves and how fast it is. A processor's card shows its effort when
   * picked. `choices` is the library's `videoChoices`.
   */
  let { choices, value = $bindable(), effort = $bindable() } = $props();

  let efforts = $derived(effortsUpTo(choices.maxEffort));
  let software = $derived(value === "AV1_SOFTWARE" || value === "H264_SOFTWARE");
  let which = $derived(whichVideos(value));
</script>

<div class="choices" role="radiogroup" aria-label="Videos are made as">
  {#each choices.offered as option (option.encoding)}
    {@const info = ENCODINGS[option.encoding]}
    <label class="choice" class:on={value === option.encoding}>
      <input type="radio" name="video-encoding" value={option.encoding} bind:group={value} />
      <span class="head">
        <strong>{info.title}</strong>
        {#if option.encoding === choices.recommended}<Chip label="Recommended" size="compact" tone="success" />{/if}
      </span>
      <small>{info.hint(option.hardware)}</small>
      {#if info.saves != null}
        <span class="rating">
          <span>Space saved <span class="dots" aria-label="{info.saves} of 4">{#each [1, 2, 3, 4] as n}<i class:full={n <= info.saves}></i>{/each}</span></span>
          <span>Speed <span class="dots" aria-label="{info.speed} of 4">{#each [1, 2, 3, 4] as n}<i class:full={n <= info.speed}></i>{/each}</span></span>
        </span>
      {/if}
      {#if value === option.encoding && software && efforts.length > 1}
        <span class="effort">
          <Segmented bind:value={effort} items={efforts} label="Effort" size="sm" />
          <small>{effortHint(value, effort)}</small>
        </span>
      {/if}
    </label>
  {/each}
</div>
{#if which}<p class="which">{which}</p>{/if}

<style>
  .choices { display: grid; gap: 8px; }
  .choice { position: relative; display: grid; gap: 4px; padding: 10px 12px; border-radius: var(--r); background: var(--surface); border: 1px solid var(--line); cursor: pointer; transition: background var(--t-fast), border-color var(--t-fast); }
  .choice:hover { background: var(--surface-2); border-color: var(--line-strong); }
  .choice.on { background: var(--accent-soft); border-color: rgb(212 255 90 / 0.5); }
  .choice:has(input:focus-visible) { outline: 2px solid var(--focus); outline-offset: 2px; }
  .choice input { position: absolute; opacity: 0; pointer-events: none; }
  .head { display: flex; align-items: center; gap: 8px; }
  .head strong { font-size: 0.9rem; font-weight: 600; }
  .choice.on .head strong { color: var(--accent); }
  .choice small { color: var(--text-3); font-size: 0.8rem; line-height: 1.35; }
  .rating { display: flex; flex-wrap: wrap; gap: 4px 16px; color: var(--text-3); font-size: 0.76rem; }
  .rating > span { display: inline-flex; align-items: center; gap: 6px; }
  .dots { display: inline-flex; gap: 3px; }
  .dots i { width: 6px; height: 6px; border-radius: 50%; background: var(--surface-3); }
  .dots i.full { background: var(--text-2); }
  .choice.on .dots i.full { background: var(--accent); }
  .effort { display: grid; gap: 4px; margin-top: 6px; cursor: default; }
  .which { margin: 2px 0 0; color: var(--text-3); font-size: 0.8rem; line-height: 1.45; }
</style>
