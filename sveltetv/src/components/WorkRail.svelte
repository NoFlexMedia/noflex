<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { untrack } from "svelte";
  import { Row, Text, View } from "svelte-tv-native";
  import Button from "$components/Button.svelte";
  import WorkCard from "$components/WorkCard.svelte";
  import { useLocation } from "svelte-tv-native/primitives/router";
  import { createRollout } from "$lib/rollout.js";
  import { color, COMPACT_POSTER, GUTTER, MATCH_LINE, PAGE_WIDTH, POSTER, RAIL_GAP, RAIL_HEADING, railHeight, SQUARE, type, weight, WIDE } from "$theme";

  /** @typedef {import('$lib/types.js').Work} Work */
  /** `matchFor`: why search found a card, drawn under it (search's rails). `noteFor`: a fact ending a card's line ("3 versions"). `captions`: false where a hero names the focused card.
   * @type {{title: string, works: readonly Work[], onOpen: (work: Work) => void, onMenu?: (work: Work) => void, wide?: boolean, square?: boolean, round?: boolean, compact?: boolean, width?: number, id?: string, onMore?: () => void, matchFor?: (work: Work) => string | undefined, noteFor?: (work: Work) => string | undefined, captions?: boolean}} */
  let { title, works, onOpen, onMenu, wide = false, square = false, round = false, compact = false, width = PAGE_WIDTH, id, onMore, matchFor, noteFor, captions = true } = $props();
  const railId = $derived(id ?? `rail:${title}`);
  const size = $derived(wide ? WIDE : square || round ? SQUARE : compact ? COMPACT_POSTER : POSTER);
  const matches = $derived(!!matchFor && works.some((work) => matchFor(work)));
  const slot = $derived((captions || wide ? size.total : size.height) + (matches ? MATCH_LINE : 0));
  const location = useLocation();
  const roll = untrack(() => createRollout(location().key, `rail:${railId}`, title,
    works.slice(0, Math.ceil((width - GUTTER) / (size.width + RAIL_GAP))).map((work) => work.id)));
</script>

{#if works.length || onMore}
  <View id={railId} {width} height={railHeight(square || round ? "square" : compact ? "compact" : wide) + slot - size.total} forwardFocus={0} announceContext={title}>
    <Row id={`${railId}:items`} y={RAIL_HEADING} width={width - GUTTER} height={slot}
      gap={RAIL_GAP} scroll="auto" endOffset={GUTTER}>
      {#each works as work (work.id)}
        <view id={`${railId}:slot:${work.id}`} width={size.width} height={slot} forwardFocus={0}>
          <view width={size.width} height={slot} forwardFocus={0}
            in:roll|global={work.id}>
            <WorkCard id={`${railId}:${work.id}`} {work} {wide} {square} {round} {compact} caption={captions} match={matchFor?.(work)} note={noteFor?.(work)} {onOpen} {onMenu} />
          </view>
        </view>
      {/each}
      {#if onMore}
        <View id={`${railId}:more`} width={224} height={slot} forwardFocus={0}>
          <View y={(size.height - 64) / 2} width={224} height={64} forwardFocus={0}>
            <Button id={`${railId}:more-action`} label="See all" icon="caret-right" width={224} onPress={() => onMore?.()} />
          </View>
        </View>
      {/if}
    </Row>
    <Text width={width - GUTTER} height={56} lineHeight={56} contain="both" maxLines={1}
      fontSize={type.lead} fontWeight={weight.semibold} color={color.text}>{title}</Text>
  </View>
{/if}
