<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { View, type ElementNode } from "svelte-tv-native";
  import Icon from "./Icon.svelte";
  import { color as palette, richMotion } from "$theme";

  /**
   * Something underway: buffering, a channel starting. It turns once a second
   * while shown, and holds still where motion is reduced or the engine can't animate.
   */
  let { size = 72, color = palette.text, x = 0, y = 0 }: { size?: number; color?: number; x?: number; y?: number } = $props();
  let node = $state.raw<ElementNode>();

  $effect(() => {
    if (!node?.lng.animate || !richMotion()) return;
    node.rotation = 0;
    const turn = node.animate({ rotation: Math.PI * 2 }, { duration: 1000, loop: true, easing: "linear" }).start();
    return () => turn.stop();
  });
</script>

<View bind:ref={node} {x} {y} width={size} height={size} skipFocus>
  <Icon name="circle-notch" {size} {color} />
</View>
