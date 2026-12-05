<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import ArrowClockwise from "phosphor-svelte/lib/ArrowClockwise";
  import ArrowCounterClockwise from "phosphor-svelte/lib/ArrowCounterClockwise";

  /** A skip arrow with its step inside the circle. `back` mirrors it; `size` is the icon's, at least 28. */
  let { seconds, back = false, size = 28 } = $props();
  // A pair of digits at 0.3 of the icon reaches the arrowhead's bar, so it sets smaller.
  let fontSize = $derived(String(seconds).length > 1 ? 67 : 77);
  // The digits' middle (cap height 0.727 em) at 133 of 256.
  let baseline = $derived(Math.round(133 + (0.727 * fontSize) / 2));
</script>

<!-- The number sits in an overlay on the icon's own 256-unit grid, so it scales with it.
     Phosphor's ring leaves 80 units clear around the centre and the arrowhead's bar
     reaches in to x 176 at y 96–112, so the digits centre at 0.52 of its height, a
     little low, and keep 7.5 units or more from the bar (measured: "30" inks x 88–168). -->
<span class="skip-icon" style:width="{size}px" style:height="{size}px" aria-hidden="true">
  {#if back}<ArrowCounterClockwise {size} />{:else}<ArrowClockwise {size} />{/if}
  <svg viewBox="0 0 256 256" width={size} height={size}><text x="128" y={baseline} font-size={fontSize} font-weight="700" text-anchor="middle">{seconds}</text></svg>
</span>

<style>
  .skip-icon { position: relative; display: block; flex: none; }
  .skip-icon :global(svg) { position: absolute; inset: 0; }
  text { fill: currentColor; font-family: var(--font); font-variant-numeric: tabular-nums; }
</style>
