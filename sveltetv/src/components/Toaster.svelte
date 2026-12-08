<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { View } from "svelte-tv-native";
  import { ui } from "$lib/ui.svelte.js";
  import { color, GUTTER, radius, SCREEN, type } from "$theme";
</script>

{#if ui.toast}
  <View x={SCREEN.width - GUTTER - 620} y={GUTTER} width={620} height={112}
    zIndex={200} color={color.bgRaised} borderRadius={radius.m}
    border={{ width: 2, color: ui.toast.kind === "error" ? color.danger : ui.toast.kind === "success" ? color.success : color.lineStrong }}
    skipFocus>
    <text x={24} y={21} width={572} contain="width" maxLines={2} lineHeight={34}
      fontSize={type.caption}>{ui.toast.message}</text>
  </View>
{/if}
