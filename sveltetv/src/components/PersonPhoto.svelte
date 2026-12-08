<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script module lang="ts">
  /**
   * How a person's photo fills its box: cropped, never stretched, with the
   * crop a quarter of the way down, where a portrait's face is (the web's
   * `object-position: 50% 25%`, the app's `Alignment(0, -0.5)`).
   */
  export const FACE_CROP = { resizeMode: { type: "cover", clipY: 0.25 } } as const;
</script>

<script lang="ts">
  import { SvelteSet } from "svelte/reactivity";
  import { sized } from "$lib/images.js";
  import { mediaUrl } from "$lib/tokens.js";
  import { type, weight } from "$theme";

  /**
   * Every person's photo on the TV: cast and crew, a person's page. The
   * picture is asked for at the box's width only, so a portrait keeps its
   * shape and the renderer crops it to the face. Until it draws, or without
   * one, their initials on a tint picked from their name.
   */
  let { name, url, width, height, rounded }: { name: string; url?: string | null; width: number; height: number; rounded: number } = $props();
  const TINTS = [0x5a688cff, 0x7a5a8cff, 0x5a8c7aff, 0x8c7a5aff, 0x8c5a68ff, 0x5a7a8cff];
  const drawn = new SvelteSet<string>();
  const src = $derived(url ? sized(mediaUrl(url), width) : null);
  const initials = $derived(name.split(/\s+/).filter(Boolean).slice(0, 2).map((part) => part.charAt(0)).join("").toUpperCase());
  const tint = $derived(TINTS[name.split("").reduce((sum, char) => sum + char.charCodeAt(0), 0) % TINTS.length]);
</script>

<view {width} {height} borderRadius={rounded} color={tint} skipFocus>
  {#if src}
    {@const shown = src}
    <view src={shown} {width} {height} borderRadius={rounded} textureOptions={FACE_CROP}
      onEvent={{ loaded: () => { drawn.add(shown); }, failed: () => { drawn.delete(shown); } }} />
  {/if}
  {#if !src || !drawn.has(src)}
    <text {width} {height} lineHeight={height} contain="both" textAlign="center" fontSize={Math.min(type.title, Math.round(width / 3))} fontWeight={weight.bold}>{initials}</text>
  {/if}
</view>
