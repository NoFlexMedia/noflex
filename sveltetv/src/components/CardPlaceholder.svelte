<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { View } from "svelte-tv-native";
  import { ART_FOCUS } from "./Artwork.svelte";
  import { color, motion, radius, richMotion } from "$theme";

  /**
   * A card whose work is still on its way, in `CatalogSkeleton`'s shapes. It holds focus as a card does,
   * so the D-pad crosses a part of the grid that hasn't loaded and the work arrives under it.
   */
  let { width, height }: { width: number; height: number } = $props();
  let focused = $state(false);
  const RING = 6;
  const lift = { scale: motion.spring };
  const ringFade = { alpha: motion.fast };
</script>

<!-- NavLayout recovers focus from nodes that can't take OK. Keep it here until the card arrives. -->
<View {width} {height} scale={focused ? 1.07 : 1} zIndex={focused ? 5 : 1} transition={richMotion() ? lift : undefined}
  announce="Loading" onEnter={() => true} onFocusChanged={(has) => { focused = has; }}>
  <View {width} {height} borderRadius={radius.m} color={color.surface2} skipFocus />
  <View y={height + 20} width={width * 0.72} height={24} borderRadius={radius.xs} color={color.surface2} skipFocus />
  <View y={height + 56} width={width * 0.45} height={18} borderRadius={radius.xs} color={color.surface2} skipFocus />
  <View x={-RING} y={-RING} width={width + 2 * RING} height={height + 2 * RING}
    color={color.clear} borderRadius={radius.m + RING} border={{ width: 4, color: ART_FOCUS }}
    alpha={focused ? 1 : 0} transition={richMotion() ? ringFade : undefined} skipFocus />
</View>
