<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { untrack } from "svelte";
  import { VirtualGrid, type KeyHandler, type NavigableElement } from "svelte-tv-native";
  import { useLocation } from "svelte-tv-native/primitives/router";
  import { titleKeys } from "$lib/externalIds.js";
  import { createRollout } from "$lib/rollout.js";
  import type { DiscoverItem, WatchlistItem } from "$lib/types.js";
  import DiscoverCard from "./DiscoverCard.svelte";
  import { POSTER } from "$theme";

  type Item = DiscoverItem | WatchlistItem;
  let { items, columns = 6, rows = 2, id = "discover-grid", onEndReached }: {
    items: readonly Item[]; columns?: number; rows?: number; id?: string; onEndReached?: () => void;
  } = $props();
  const GAP = 36;
  const location = useLocation();
  const keyOf = (item: Item) => titleKeys(item.kind, item.externalIds)[0] ?? `${item.kind}:${item.title}`;
  const roll = untrack(() => createRollout(location().key, `grid:${id}`, "", items.slice(0, columns * rows).map(keyOf)));

  // The outside edge reaches the nav, not the opposite end of another row.
  function edge(direction: "onLeft" | "onRight", atEdge: (index: number) => boolean): KeyHandler {
    return function (event, target, handler, mapped) {
      const index = (this as NavigableElement).cursor ?? 0;
      if (!atEdge(index)) return false;
      for (let parent = this.parent; parent; parent = parent.parent) {
        const handle = parent[direction];
        if (typeof handle === "function" && handle.call(parent, event, target, handler, mapped) === true) return true;
      }
      return true;
    };
  }
</script>

<VirtualGrid {id} width={columns * (POSTER.width + GAP)} {columns} {rows} buffer={2} gap={GAP}
  scroll="always" each={items as Item[]} getKey={keyOf} {onEndReached} onEndReachedThreshold={columns * 2}
  onLeft={edge("onLeft", (index) => index % columns === 0)}
  onRight={edge("onRight", (index) => index % columns === columns - 1 || index === items.length - 1)}
  onDown={function () {
    if (((this as NavigableElement).cursor ?? 0) + columns >= items.length) onEndReached?.();
  }}>
  {#snippet children(item)}
    <view width={POSTER.width} height={POSTER.total} forwardFocus={0}>
      <view width={POSTER.width} height={POSTER.total} forwardFocus={0} in:roll|global={keyOf(item)}>
        <DiscoverCard id={`${id}:${keyOf(item)}`} {item} />
      </view>
    </view>
  {/snippet}
</VirtualGrid>
