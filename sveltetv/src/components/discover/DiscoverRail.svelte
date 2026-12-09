<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { untrack } from "svelte";
  import { Row, Text, View } from "svelte-tv-native";
  import { useLocation } from "svelte-tv-native/primitives/router";
  import { titleKeys } from "$lib/externalIds.js";
  import { createRollout } from "$lib/rollout.js";
  import type { DiscoverItem, WatchlistItem } from "$lib/types.js";
  import Button from "$components/Button.svelte";
  import DiscoverCard from "./DiscoverCard.svelte";
  import { color, COMPACT_POSTER, GUTTER, PAGE_WIDTH, POSTER, RAIL_GAP, RAIL_HEADING, railHeight, type, weight } from "$theme";

  let { title, items, id, onMore, width = PAGE_WIDTH, compact = false }: {
    title: string; items: readonly (DiscoverItem | WatchlistItem)[]; id: string; onMore?: () => void; width?: number; compact?: boolean;
  } = $props();
  const size = $derived(compact ? COMPACT_POSTER : POSTER);
  const keyOf = (item: DiscoverItem | WatchlistItem) => titleKeys(item.kind, item.externalIds)[0] ?? `${item.kind}:${item.title}`;
  // A provider's list can name one title twice.
  const shown = $derived([...new Map(items.map((item) => [keyOf(item), item])).values()]);
  const location = useLocation();
  const roll = untrack(() => createRollout(location().key, `rail:${id}`, title,
    shown.slice(0, Math.ceil((width - GUTTER) / ((compact ? COMPACT_POSTER : POSTER).width + RAIL_GAP))).map(keyOf)));
</script>

{#if shown.length}
  <View {id} {width} height={railHeight(compact ? "compact" : false)} forwardFocus={0} announceContext={title}>
    <Row id={`${id}:items`} y={RAIL_HEADING} width={width - GUTTER} height={size.total} gap={RAIL_GAP} scroll="auto" endOffset={GUTTER}>
      {#each shown as item (keyOf(item))}
        <view width={size.width} height={size.total} forwardFocus={0}>
          <view width={size.width} height={size.total} forwardFocus={0} in:roll|global={keyOf(item)}>
            <DiscoverCard id={`${id}:${keyOf(item)}`} {item} {compact} />
          </view>
        </view>
      {/each}
      {#if onMore}
        <View width={224} height={size.total} forwardFocus={0}>
          <View y={(size.height - 64) / 2} width={224} height={64} forwardFocus={0}>
            <Button id={`${id}:more`} label="See all" icon="caret-right" width={224} onPress={() => onMore?.()} />
          </View>
        </View>
      {/if}
    </Row>
    <Text width={width - GUTTER} height={56} lineHeight={56} contain="both" maxLines={1}
      fontSize={type.lead} fontWeight={weight.semibold} color={color.text}>{title}</Text>
  </View>
{/if}
