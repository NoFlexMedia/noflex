<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { color as palette, richMotion } from "$theme";

  /** The playing track's live equalizer, in place of its number: three bars that move while it plays. */
  let { size = 28, color = palette.accent, playing = true, x = 0, y = 0 }: { size?: number; color?: number; playing?: boolean; x?: number; y?: number } = $props();
  const BAR = $derived(Math.round(size / 5));
  const GAP = $derived((size - 3 * BAR) / 2);
  const REST = [0.45, 0.8, 0.6];
  let heights = $state(REST);
  $effect(() => {
    if (!playing || !richMotion()) { heights = REST; return; }
    // A slow step the renderer eases between: alive, not a full-rate animation.
    const timer = setInterval(() => { heights = REST.map(() => 0.25 + Math.random() * 0.75); }, 420);
    return () => clearInterval(timer);
  });
  const ease = { height: { duration: 400, easing: "ease-in-out" }, y: { duration: 400, easing: "ease-in-out" } };
</script>

<view {x} {y} width={size} height={size} skipFocus>
  {#each heights as height, index (index)}
    <view x={index * (BAR + GAP)} y={size * (1 - height)} width={BAR} height={size * height} borderRadius={BAR / 2} {color}
      transition={richMotion() ? ease : undefined} />
  {/each}
</view>
