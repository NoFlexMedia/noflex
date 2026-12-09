<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { Column, View } from "svelte-tv-native";
  import { TRACK_LYRICS } from "$lib/graphql/documents.js";
  import { createQuery } from "$lib/graphql.svelte.js";
  import { music, seek } from "$lib/music/engine.svelte.js";
  import { currentLine } from "$lib/music/lyrics.js";
  import ScriptText from "$components/ScriptText.svelte";
  import { color, motion, radius, richMotion, type, weight } from "$theme";

  /**
   * Lyrics (DESIGN.md Music). Timed ones follow the song: the line being sung
   * in full white, the rest dimmed, the page easing to keep it a third of the
   * way down; OK on a line seeks there. Untimed lyrics are a plain page.
   */
  let { width, height }: { width: number; height: number } = $props();
  const track = $derived(music.current?.track);
  const query = createQuery(TRACK_LYRICS, () => (track?.musicTrack?.hasLyrics ? { id: track.id } : null));
  const lyrics = $derived(track?.musicTrack?.hasLyrics ? query.data()?.trackLyrics : null);
  const lines = $derived(lyrics?.lines ?? []);
  const synced = $derived(!!lyrics?.synced && lines.some((line) => line.startMs != null));
  const at = $derived(synced ? currentLine(lines, music.positionMs) : -1);
  const LINE = 64;
  const GAP = 6;
  const offset = $derived(synced ? Math.max(0, at) * (LINE + GAP) - height / 3 : 0);
  let focusedIndex = $state<number | null>(null);
</script>

{#if !track?.musicTrack?.hasLyrics}
  <text {width} y={height / 3} contain="width" textAlign="center" fontSize={type.body} color={color.text3}>No lyrics for this track</text>
{:else if !lyrics}
  <text {width} y={height / 3} contain="width" textAlign="center" fontSize={type.body} color={color.text3}>{query.error() ? "Lyrics are out of reach" : "Finding the lyrics…"}</text>
{:else if synced}
  <view {width} {height} clipping forwardFocus={0}>
    <!-- The page follows the song unless the listener is choosing a line. -->
    <Column id="lyrics" {width} height={lines.length * (LINE + GAP) + height} gap={GAP} scroll="none"
      y={focusedIndex == null ? -Math.max(0, offset) : -Math.max(0, focusedIndex * (LINE + GAP) - height / 3)}
      transition={richMotion() ? { y: motion.out } : undefined} selected={Math.max(0, at)}>
      {#each lines as line, index (index)}
        {@const sung = index === at}
        <View id={`lyric-${index}`} {width} height={LINE} borderRadius={radius.s}
          onFocusChanged={(has) => { if (has) focusedIndex = index; else if (focusedIndex === index) focusedIndex = null; }}
          onEnter={() => { if (line.startMs != null) seek(line.startMs); focusedIndex = null; return true; }}
          color={focusedIndex === index ? color.surface3 : color.clear}>
          <ScriptText x={16} y={(LINE - 48) / 2} width={width - 32} lineHeight={48} text={line.text || "…"}
            fontSize={type.title} fontWeight={weight.bold} color={sung ? color.text : color.text3} />
        </View>
      {/each}
    </Column>
  </view>
{:else}
  <view {width} {height} clipping skipFocus>
    <text {width} contain="width" lineHeight={48} fontSize={type.body} color={color.text2}>{lines.map((line) => line.text).join("\n")}</text>
  </view>
{/if}
