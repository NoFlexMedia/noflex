<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { View } from "svelte-tv-native";
  import { pickImage, sized } from "$lib/images.js";
  import type { Work } from "$lib/types.js";
  import ScriptText from "./ScriptText.svelte";
  import { duration, ease, richMotion, type, weight } from "$theme";

  /**
   * A title as its artwork writes it: the logo, fitted into the box and sat on
   * its bottom left edge, or the name in display type where there's no logo
   * or it won't load. `fixed` holds the box's height whatever is drawn, so what
   * follows never moves; otherwise it takes the logo's or the name's own.
   */
  let { work, width, height, fontSize = type.display, lineHeight = 92, fixed = true }: {
    work: Pick<Work, "title" | "originalTitle" | "sortTitle" | "images">; width: number; height: number;
    fontSize?: number; lineHeight?: number; fixed?: boolean;
  } = $props();
  const logo = $derived(pickImage(work.images, "logo"));
  const src = $derived(logo ? sized(logo, width) : undefined);
  let fitted = $state.raw<{ src: string; width: number; height: number }>();
  let failed = $state<string>();
  const shown = $derived(fitted?.src === src ? fitted : undefined);
  const fade = { alpha: { duration: duration.base, easing: ease.out } };

  function fit(url: string, w: number, h: number) {
    const scale = Math.min(width / w, height / h);
    fitted = { src: url, width: Math.round(w * scale), height: Math.round(h * scale) };
  }
</script>

{#if src && failed !== src}
  {@const box = fixed ? height : shown?.height ?? height}
  <View {width} height={box} skipFocus>
    {#key src}
      {@const url = src}
      <View {src} y={shown ? box - shown.height : 0} width={shown?.width ?? width} height={shown?.height ?? height}
        alpha={shown ? 1 : 0.001} transition={richMotion() ? fade : undefined}
        onEvent={{
          loaded: (_node, event) => { if (event?.type === "texture") fit(url, event.dimensions.w, event.dimensions.h); },
          failed: () => { failed = url; },
        }} />
    {/key}
  </View>
{:else if fixed}
  <View {width} {height} display="flex" flexDirection="column" justifyContent="flexEnd" skipFocus>
    <ScriptText {width} maxLines={2} {lineHeight} {fontSize} fontWeight={weight.bold} text={work.title} alternatives={[work.originalTitle, work.sortTitle]} />
  </View>
{:else}
  <ScriptText {width} maxLines={2} {lineHeight} {fontSize} fontWeight={weight.bold} text={work.title} alternatives={[work.originalTitle, work.sortTitle]} />
{/if}
