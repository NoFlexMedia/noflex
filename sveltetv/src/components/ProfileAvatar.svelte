<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { mediaUrl } from "$lib/tokens.js";
  import { color, weight } from "../theme.js";

  let { name, url, size, dim = false }: { name: string; url?: string | null; size: number; dim?: boolean } = $props();
  let failed = $state<string>();
  const initials = $derived.by(() => {
    const words = name.trim().split(/\s+/);
    return (words.length > 1 ? words[0]!.charAt(0) + words[words.length - 1]!.charAt(0) : (words[0] ?? "").slice(0, 2)).toUpperCase();
  });
</script>

<view width={size} height={size} borderRadius={size / 2} color={dim ? color.surface3 : color.accent} skipFocus>
  {#if url && failed !== url}
    {#key url}
      {@const shown = url}
      <view width={size} height={size} borderRadius={size / 2} src={mediaUrl(shown)} textureOptions={{ resizeMode: { type: "cover" } }} alpha={dim ? 0.45 : 1} onEvent={{ failed: () => { failed = shown; } }} />
    {/key}
  {:else}
    <text width={size} height={size} lineHeight={size} contain="both" textAlign="center" fontSize={Math.round(size / 3)} fontWeight={weight.bold} color={dim ? color.text2 : color.accentInk}>{initials}</text>
  {/if}
</view>
