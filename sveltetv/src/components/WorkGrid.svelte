<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { untrack } from "svelte";
  import { VirtualGrid, type ElementNode, type KeyHandler, type NavigableElement } from "svelte-tv-native";
  import { useLocation, useNavigate } from "svelte-tv-native/primitives/router";
  import CardPlaceholder from "$components/CardPlaceholder.svelte";
  import WorkCard from "$components/WorkCard.svelte";
  import { createRollout } from "$lib/rollout.js";
  import type { Placeholder } from "$lib/sections.js";
  import { openWorkMenu } from "$lib/workMenu.svelte.js";
  import type { Work } from "$lib/types.js";
  import { COMPACT_POSTER, MATCH_LINE, POSTER, SQUARE } from "$theme";

  /** `onFocusItem`: the index of the card or placeholder taking focus. */
  let { items, columns = 6, rows = 2, id = "works-grid", square = false, round = false, onOpen, compact = false, gap = 36, captionFor, onEndReached, onFocusItem, ref }: {
    items: readonly (Work | Placeholder)[]; columns?: number; rows?: number; id?: string; square?: boolean; round?: boolean; onOpen?: (work: Work) => void; compact?: boolean; gap?: number;
    captionFor?: (work: Work) => string | undefined; onEndReached?: () => void; onFocusItem?: (index: number) => void;
    ref?: (node: ElementNode) => void;
  } = $props();
  const size = $derived(square || round ? SQUARE : compact ? COMPACT_POSTER : POSTER);
  const height = $derived(size.total + (captionFor ? MATCH_LINE : 0));
  const navigate = useNavigate();
  const location = useLocation();
  // Search mounts a fresh grid for new input; only that batch's visible rows roll in.
  const roll = untrack(() => createRollout(location().key, `grid:${id}`, "",
    items.slice(0, columns * rows).flatMap((item) => "placeholder" in item ? [] : [item.id])));

  // Let the outside edge reach the keyboard or nav, not the opposite end of another row.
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

<VirtualGrid {id} {ref} width={columns * (size.width + gap)} {columns} {rows} buffer={2} {gap}
  scroll="always" each={items} getKey={(item) => "placeholder" in item ? item.placeholder : item.id} {onEndReached} onEndReachedThreshold={columns * 2}
  onLeft={edge("onLeft", (index) => index % columns === 0)}
  onRight={edge("onRight", (index) => index % columns === columns - 1 || index === items.length - 1)}
  onDown={function () {
    if (((this as NavigableElement).cursor ?? 0) + columns >= items.length) onEndReached?.();
  }}>
  {#snippet children(item, index)}
    {#if "placeholder" in item}
      <view width={size.width} {height} forwardFocus={0} onFocusChanged={(has: boolean) => { if (has) onFocusItem?.(index); }}>
        <CardPlaceholder width={size.width} height={size.height} />
      </view>
    {:else}
      {@const work = item}
      {@const caption = captionFor?.(work)}
      <view width={size.width} {height} forwardFocus={0} onFocusChanged={(has: boolean) => { if (has) onFocusItem?.(index); }}>
        <view width={size.width} {height} forwardFocus={0} in:roll|global={work.id}>
          <WorkCard id={`work-${work.id}`} {work} {square} {round} {compact} match={caption}
            onOpen={() => onOpen ? onOpen(work) : navigate(`/works/${work.id}`)} onMenu={onOpen ? undefined : () => openWorkMenu(work)} />
        </view>
      </view>
    {/if}
  {/snippet}
</VirtualGrid>
