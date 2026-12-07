<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { untrack } from "svelte";
  import { VirtualGrid, type KeyHandler, type NavigableElement } from "sveltetv";
  import { useLocation, useNavigate } from "sveltetv/primitives/router";
  import WorkCard from "$components/WorkCard.svelte";
  import { createRollout } from "$lib/rollout.js";
  import { openWorkMenu } from "$lib/workMenu.svelte.js";
  import type { Work } from "$lib/types.js";
  import { POSTER } from "$theme";

  let { items, columns = 6, id = "works-grid", onEndReached }: {
    items: Work[]; columns?: number; id?: string; onEndReached?: () => void;
  } = $props();
  const navigate = useNavigate();
  const location = useLocation();
  const GAP = 36;
  const ROWS = 2;
  // Search mounts a fresh grid for new input; only that batch's visible rows roll in.
  const roll = untrack(() => createRollout(location().key, `grid:${id}`, "",
    items.slice(0, columns * ROWS).map((work) => work.id)));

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

<VirtualGrid {id} width={columns * (POSTER.width + GAP)} {columns} rows={ROWS} buffer={2} gap={GAP}
  scroll="always" each={items} getKey={(work) => work.id} {onEndReached} onEndReachedThreshold={columns * 2}
  onLeft={edge("onLeft", (index) => index % columns === 0)}
  onRight={edge("onRight", (index) => index % columns === columns - 1 || index === items.length - 1)}
  onDown={function () {
    if (((this as NavigableElement).cursor ?? 0) + columns >= items.length) onEndReached?.();
  }}>
  {#snippet children(work)}
    <view width={POSTER.width} height={POSTER.total} forwardFocus={0}>
      <view width={POSTER.width} height={POSTER.total} forwardFocus={0}
        in:roll|global={work.id}>
        <WorkCard id={`work-${work.id}`} {work} onOpen={() => navigate(`/works/${work.id}`)} onMenu={() => openWorkMenu(work)} />
      </view>
    </view>
  {/snippet}
</VirtualGrid>
