<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script module lang="ts">
  export interface TextSource { name: string; url?: string | null; license?: string | null; licenseUrl?: string | null }
  /** How tall the line stands, for laying out what's under it; 0 without a source. */
  export const creditHeight = (source: TextSource | null | undefined): number => (source?.name ? 56 : 0);
</script>

<script lang="ts">
  import { color } from "$theme";

  /**
   * Credit for quoted text (DESIGN.md Music, Quoted text is credited where it
   * shows): one quiet line, "From Wikipedia · CC BY-SA 4.0" under a biography's
   * full text, "Lyrics from LRCLIB" under lyrics found online. Nothing is
   * followed ten feet away, so it's text, never a link.
   */
  let { source, lead = "From", width, x = 0, y = 0 }: { source: TextSource | null | undefined; lead?: string; width: number; x?: number; y?: number } = $props();
  const line = $derived(source?.name ? [`${lead} ${source.name}`, source.license].filter(Boolean).join(" · ") : "");
</script>

{#if line}
  <text {x} y={y + 16} {width} contain="width" maxLines={1} lineHeight={32} fontSize={22} color={color.text3} skipFocus>{line}</text>
{/if}
