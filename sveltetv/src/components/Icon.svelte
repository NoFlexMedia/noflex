<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { View } from "svelte-tv-native";
  import { ICON_VECTORS } from "$lib/icons.js";
  import { color as palette } from "$theme";

  /** @type {{name: string, size?: number, color?: number, x?: number, y?: number}} */
  let { name, size = 36, color = palette.text, x = 0, y = 0 } = $props();
  const vector = $derived(Object.prototype.hasOwnProperty.call(ICON_VECTORS, name)
    ? ICON_VECTORS[/** @type {import('$lib/icons.js').IconName} */ (name)]
    : undefined);
</script>

{#if vector}
  <View {vector} {x} {y} width={size} height={size} {color} skipFocus />
{/if}
