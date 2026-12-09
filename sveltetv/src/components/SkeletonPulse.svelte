<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import type { Snippet } from "svelte";
  import { View, type ElementNode } from "svelte-tv-native";
  import { ease, richMotion } from "$theme";

  /**
   * The shapes of what's loading, breathing so the page reads as on its way
   * rather than empty. Still where motion is reduced or the engine can't animate.
   */
  let { x, y, still = false, children }: { x?: number; y?: number; still?: boolean; children: Snippet } = $props();
  let node = $state.raw<ElementNode>();
  const DIM = 0.45;
  const BREATH = 900;

  $effect(() => {
    if (still || !node?.lng.animate || !richMotion()) return;
    node.alpha = 1;
    const breathe = node.animate({ alpha: DIM }, { duration: BREATH, loop: true, stopMethod: "reverse", easing: ease.inOut }).start();
    return () => breathe.stop();
  });
</script>

<View bind:ref={node} {x} {y} skipFocus>
  {@render children()}
</View>
