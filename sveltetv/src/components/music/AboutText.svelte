<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script module lang="ts">
  /**
   * Text cut into pieces a remote can step through: its paragraphs, and a
   * long one at the sentence nearest `max` characters.
   */
  export function readingChunks(text: string, max = 420): string[] {
    const chunks: string[] = [];
    for (const paragraph of text.split(/\n+/).map((part) => part.trim()).filter(Boolean)) {
      let rest = paragraph;
      while (rest.length > max) {
        const window = rest.slice(0, max);
        const stop = Math.max(window.lastIndexOf(". "), window.lastIndexOf("! "), window.lastIndexOf("? "));
        const cut = stop > max / 3 ? stop + 1 : Math.max(window.lastIndexOf(" "), max / 2);
        chunks.push(rest.slice(0, cut).trim());
        rest = rest.slice(cut).trim();
      }
      if (rest) chunks.push(rest);
    }
    return chunks;
  }

  /** How tall the block stands on a page. */
  export const aboutHeight = (text: string, detail: string, lines = 4): number => (text ? lines * 40 : 0) + (detail ? 44 : 0) + 48;
</script>

<script lang="ts">
  import { Text } from "svelte-tv-native";
  import Sheet from "$components/Sheet.svelte";
  import { color, SHEET_PAD, SHEET_WIDTH, type, weight } from "$theme";
  import SourceCredit, { creditHeight, type TextSource } from "./SourceCredit.svelte";

  /**
   * An album's description or an artist's bio, readable ten feet away: a few
   * lines on the page that take focus (white, as anything focused is), and on
   * OK the whole text in a sheet, a paragraph at a time with Up and Down.
   * `detail` is a quiet line under it, as an album's label and catalogue number.
   * `source` is where quoted text is from (`Work.overviewSource`), credited
   * at the end of the whole text.
   */
  let { id, text, title, width, lines = 4, detail = "", source = null, onUp, onDown }: {
    id: string; text: string; title: string; width: number; lines?: number; detail?: string; source?: TextSource | null;
    onUp?: () => boolean; onDown?: () => boolean;
  } = $props();
  const LINE = 40;
  const PAD = 24;
  let focused = $state(false);
  let reading = $state(false);
  const chunks = $derived(readingChunks(text));
  const height = $derived(aboutHeight(text, detail, lines));
  const READ_WIDTH = SHEET_WIDTH - 2 * SHEET_PAD - 28;
  let at = $state(0);
  /** Each piece's height as the renderer lays it out; a guess until then. */
  let measured = $state<Record<number, number>>({});
  const heightOf = (index: number, chunk: string) => measured[index] ?? Math.ceil(chunk.length / 46) * LINE;
</script>

<view {id} {width} {height} borderRadius={18} color={focused ? color.light : color.clear} announce={`${title}. ${text}`}
  onFocusChanged={(has) => { focused = has; }} onEnter={() => { if (text) reading = true; return true; }} {onUp} {onDown}>
  {#if text}
    <text x={PAD} y={PAD} width={width - 2 * PAD} contain="width" maxLines={lines} lineHeight={LINE} fontSize={type.body}
      color={focused ? color.lightInk : color.text2}>{text}</text>
  {/if}
  {#if detail}
    <text x={PAD} y={PAD + (text ? lines * LINE + 8 : 0)} width={width - 2 * PAD} contain="width" maxLines={1} fontSize={type.caption}
      fontWeight={weight.semibold} color={focused ? color.lightInk : color.text3}>{detail}</text>
  {/if}
</view>

{#if reading}
  <Sheet {title} subtitle={detail || undefined} onDismiss={() => { reading = false; }}>
    {#each chunks as chunk, index (index)}
      <view width={READ_WIDTH} height={heightOf(index, chunk) + 24} autofocus={index === 0}
        onFocusChanged={(has) => { if (has) at = index; }}>
        <view width={4} height={heightOf(index, chunk)} borderRadius={2} color={at === index ? color.light : color.clear} />
        <Text x={24} width={READ_WIDTH - 24} contain="width" lineHeight={LINE} fontSize={type.body} color={color.text}
          onEvent={{ loaded: (_node, event) => { if (event?.type === "text") measured = { ...measured, [index]: Math.ceil(event.dimensions.h) }; } }}>{chunk}</Text>
      </view>
    {/each}
    {#if source?.name}
      <!-- The credit is the last stop, so stepping down brings it into view. -->
      <view width={READ_WIDTH} height={creditHeight(source)} onFocusChanged={(has) => { if (has) at = chunks.length; }}>
        <view width={4} height={creditHeight(source) - 8} y={8} borderRadius={2} color={at === chunks.length ? color.light : color.clear} />
        <SourceCredit {source} x={24} width={READ_WIDTH - 24} />
      </view>
    {/if}
  </Sheet>
{/if}
