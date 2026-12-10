<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { onDestroy } from "svelte";
  import type { ElementNode } from "svelte-tv-native";
  import { duration, ease, richMotion } from "$theme";

  /**
   * A picture that changes by crossfading (DESIGN.md Music: changing tracks is
   * a crossfade, never a slide): the new one fades in over the last, which
   * goes once it's covered, so two layers are drawn only while they cross.
   * `settle` has the new one settle in from slightly large. `tint` colours it,
   * as a view's colour tints its texture.
   */
  let { src, width, height, alpha = 1, borderRadius = 0, settle = false, tint }: {
    src: string | null; width: number; height: number; alpha?: number; borderRadius?: number; settle?: boolean; tint?: number;
  } = $props();

  let layers = $state.raw<{ key: number; src: string }[]>([]);
  let next = 0;
  let drop: ReturnType<typeof setTimeout> | undefined;
  $effect(() => {
    const shown = src;
    const top = layers[layers.length - 1];
    if (top?.src === shown) return;
    clearTimeout(drop);
    if (!shown) { layers = []; return; }
    const incoming = { key: next++, src: shown };
    // Only the last layer stays under the one coming in.
    layers = top && richMotion() ? [top, incoming] : [incoming];
    if (layers.length > 1) drop = setTimeout(() => { layers = [incoming]; }, duration.slow + 40);
  });
  onDestroy(() => clearTimeout(drop));

  let first = true;
  function enter(node: ElementNode): void {
    if (first) { first = false; return; }
    if (!richMotion() || !node.lng?.animate) return;
    node.alpha = 0;
    const to: Record<string, number> = { alpha: 1 };
    if (settle) { node.scale = 1.06; to.scale = 1; }
    node.animate(to, { duration: duration.slow, easing: ease.out }).start();
  }
</script>

<view {width} {height} {alpha} skipFocus>
  {#each layers as layer (layer.key)}
    <view {width} {height} {borderRadius} src={layer.src} color={tint} pivot={0.5} onCreate={enter} />
  {/each}
</view>
