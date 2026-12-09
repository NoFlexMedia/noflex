<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { Text, View } from "svelte-tv-native";
  import { Marquee } from "svelte-tv-native/primitives";
  import { canDrawRuns, drawRun } from "$lib/canvasText.js";
  import { atlasCovers, drawableName } from "$lib/scripts.js";
  import { color as palette, type as sizes, weight as weights } from "$theme";

  /**
   * Text that may be in any script: a title, a person's name. What the Inter
   * atlas holds is ordinary text; anything else (CJK, Hangul, Arabic, Hebrew,
   * Thai, Devanagari…) is drawn by the platform's fonts and tinted like text
   * (`$lib/scripts.ts`). Where nothing can draw it, the first of `alternatives`
   * the atlas can (an original or sort title) shows instead, never a blank.
   * One line by default, ending in an ellipsis past `width`. Given `marquee`
   * (a card's title, true while focused), a line that overflows scrolls while it's on.
   */
  let {
    text, alternatives = [], x, y, width, maxLines = 1, fontSize = sizes.body, fontWeight = weights.regular, lineHeight,
    color = palette.text, textAlign = "left", announce, marquee,
  }: {
    text: string; alternatives?: readonly (string | null | undefined)[]; x?: number; y?: number; width: number; maxLines?: number;
    fontSize?: number; fontWeight?: number; lineHeight?: number; color?: number; textAlign?: "left" | "center" | "right"; announce?: string;
    marquee?: boolean;
  } = $props();

  // The atlas's line: Inter's ascender to descender, as the renderer lays a line out.
  const line = $derived(lineHeight ?? Math.round(fontSize * 1.21));
  const canvas = canDrawRuns();
  const shown = $derived(atlasCovers(text) ? text : drawableName([text, ...alternatives], canvas));
  const run = $derived(atlasCovers(shown) ? null : drawRun(shown, { fontSize, fontWeight, lineHeight: line, width, maxLines }));
  const offset = $derived(!run ? 0 : textAlign === "center" ? (width - run.width) / 2 : textAlign === "right" ? width - run.width : 0);
</script>

{#if run}
  <View x={(x ?? 0) + offset} {y} width={run.width} height={run.height} texture={run.texture as never} {color} announce={announce ?? shown} skipFocus />
{:else if marquee !== undefined && maxLines === 1}
  <!-- Mounted whether or not it's on, so focus moving along a row toggles a prop and
       mounts nothing; it measures and clips only once on. -->
  <Marquee {x} {y} {width} height={line} {marquee} speed={120} delay={900} scrollGap={64}
    textProps={{ text: shown, fontSize, fontWeight, lineHeight, color }} />
{:else}
  <Text {x} {y} {width} contain="width" {maxLines} {fontSize} {fontWeight} lineHeight={lineHeight} {color} {textAlign}>{shown}</Text>
{/if}
