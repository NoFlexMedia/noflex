<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script module lang="ts">
  export const GRID_CAPTION_HEIGHT = 40;
</script>

<script lang="ts">
  import { untrack } from "svelte";
  import { VirtualGrid, type KeyHandler, type NavigableElement } from "svelte-tv-native";
  import { useLocation, useNavigate } from "svelte-tv-native/primitives/router";
  import WorkCard from "$components/WorkCard.svelte";
  import { createRollout } from "$lib/rollout.js";
  import { openWorkMenu } from "$lib/workMenu.svelte.js";
  import type { Work } from "$lib/types.js";
  import { color, COMPACT_POSTER, POSTER, SQUARE, type } from "$theme";

  let { items, columns = 6, rows = 2, id = "works-grid", square = false, compact = false, gap = 36, captionFor, onEndReached }: {
    items: Work[]; columns?: number; rows?: number; id?: string; square?: boolean; compact?: boolean; gap?: number;
    captionFor?: (work: Work) => string | undefined; onEndReached?: () => void;
  } = $props();
  const size = $derived(square ? SQUARE : compact ? COMPACT_POSTER : POSTER);
  const height = $derived(size.total + (captionFor ? GRID_CAPTION_HEIGHT : 0));
  const navigate = useNavigate();
  const location = useLocation();
  // Search mounts a fresh grid for new input; only that batch's visible rows roll in.
  const roll = untrack(() => createRollout(location().key, `grid:${id}`, "",
    items.slice(0, columns * rows).map((work) => work.id)));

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

<VirtualGrid {id} width={columns * (size.width + gap)} {columns} {rows} buffer={2} {gap}
  scroll="always" each={items} getKey={(work) => work.id} {onEndReached} onEndReachedThreshold={columns * 2}
  onLeft={edge("onLeft", (index) => index % columns === 0)}
  onRight={edge("onRight", (index) => index % columns === columns - 1 || index === items.length - 1)}
  onDown={function () {
    if (((this as NavigableElement).cursor ?? 0) + columns >= items.length) onEndReached?.();
  }}>
  {#snippet children(work)}
    {@const caption = captionFor?.(work)}
    <view width={size.width} {height} forwardFocus={0}>
      <view width={size.width} {height} forwardFocus={0} announceContext={caption}
        in:roll|global={work.id}>
        <WorkCard id={`work-${work.id}`} {work} {square} {compact} onOpen={() => navigate(`/works/${work.id}`)} onMenu={() => openWorkMenu(work)} />
        {#if caption}
          <text y={size.total + 8} width={size.width} contain="width" maxLines={1} fontSize={type.caption} color={color.text2}>{caption}</text>
        {/if}
      </view>
    </view>
  {/snippet}
</VirtualGrid>
