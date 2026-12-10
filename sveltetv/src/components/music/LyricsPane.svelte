<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { Column, View } from "svelte-tv-native";
  import type { ResultOf } from "$lib/graphql/document.js";
  import type { TRACK_LYRICS } from "$lib/graphql/documents.js";
  import { music, seek } from "$lib/music/engine.svelte.js";
  import { currentLine } from "$lib/music/lyrics.js";
  import ScriptText from "$components/ScriptText.svelte";
  import { color, motion, radius, richMotion, type, weight } from "$theme";
  import SourceCredit, { creditHeight } from "./SourceCredit.svelte";

  /**
   * Lyrics (DESIGN.md Music). Timed ones follow the song: the line being sung
   * in full white, the rest dimmed, the page easing to keep it a third of the
   * way down; OK on a line seeks there. Untimed lyrics are a plain page.
   * Lyrics found online end with their credit. `lyrics` is what Now playing
   * read for the playing track: undefined while it's asked for.
   */
  let { width, height, lyrics, failed = false }: {
    width: number; height: number; lyrics: ResultOf<typeof TRACK_LYRICS>["trackLyrics"] | undefined; failed?: boolean;
  } = $props();
  const lines = $derived(lyrics?.lines ?? []);
  const synced = $derived(!!lyrics?.synced && lines.some((line) => line.startMs != null));
  const at = $derived(synced ? currentLine(lines, music.positionMs) : -1);
  const LINE = 64;
  const GAP = 6;
  const offset = $derived(synced ? Math.max(0, at) * (LINE + GAP) - height / 3 : 0);
  let focusedIndex = $state<number | null>(null);
</script>

{#if lyrics === undefined && !failed}
  <text {width} y={height / 3} contain="width" textAlign="center" fontSize={type.body} color={color.text3}>Finding the lyrics…</text>
{:else if !lines.length}
  <text {width} y={height / 3} contain="width" textAlign="center" fontSize={type.body} color={color.text3}>{failed ? "Lyrics are out of reach" : "No lyrics for this track"}</text>
{:else if synced}
  <view {width} {height} clipping forwardFocus={0}>
    <!-- The page follows the song unless the listener is choosing a line. -->
    <Column id="lyrics" {width} height={lines.length * (LINE + GAP) + creditHeight(lyrics?.credit) + height} gap={GAP} scroll="none"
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
      <view {width} height={creditHeight(lyrics?.credit)} skipFocus><SourceCredit source={lyrics?.credit} lead="Lyrics from" x={16} width={width - 32} /></view>
    </Column>
  </view>
{:else}
  <view {width} {height} clipping skipFocus display="flex" flexDirection="column">
    <text {width} contain="width" lineHeight={48} fontSize={type.body} color={color.text2}>{lines.map((line) => line.text).join("\n")}</text>
    <view {width} height={creditHeight(lyrics?.credit)}><SourceCredit source={lyrics?.credit} lead="Lyrics from" width={width} /></view>
  </view>
{/if}
