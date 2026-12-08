<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { badge, color, weight } from "$theme";

  /**
   * A count (DESIGN.md, Chips and badges): the accent, at least as wide as
   * it's tall, so one digit is a circle; 100 and up read "99+".
   */
  let { count, x, y }: { count: number; x?: number; y?: number } = $props();
  const label = $derived(count > 99 ? "99+" : String(count));
  const height = badge.line + 2 * badge.insetY;
</script>

<view {x} {y} {height} display="flex" flexDirection="row" alignItems="center" padding={badge.insetX}
  color={color.accent} borderRadius={height / 2} skipFocus>
  <!-- One digit gets a box as wide as the badge is tall, less the inset, so it's a circle. -->
  <text height={badge.line} lineHeight={badge.line} maxLines={1} width={label.length === 1 ? height - 2 * badge.insetX : undefined}
    contain={label.length === 1 ? "width" : undefined} textAlign={label.length === 1 ? "center" : undefined}
    fontSize={badge.font} fontWeight={weight.bold} color={color.accentInk}>{label}</text>
</view>
