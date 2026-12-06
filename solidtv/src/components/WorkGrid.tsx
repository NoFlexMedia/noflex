// SPDX-License-Identifier: AGPL-3.0-only

import { chainRefs, VirtualGrid } from "@solidtv/solid/primitives";
import { activeElement, type ElementNode, type NodeProps } from "@solidtv/solid";
import { onMount } from "solid-js";
import { claim, reveal } from "$lib/focus.js";
import type { Work } from "$lib/types.js";
import WorkCard, { POSTER } from "$components/WorkCard.js";

const GAP = 36;

// The grid moves through one flat list, so Left at a row's start went to the end of the
// row above, and Right at its end to the next row. At an edge the key goes on instead to
// whatever holds the grid, as the focus manager would from a Row: the keyboard beside
// Search's results, the nav beside a library.
function edge(name: "onLeft" | "onRight", atEdge: (column: number) => boolean) {
  return function (this: ElementNode, event: KeyboardEvent) {
    const column = Math.round((this.children[this.selected ?? 0]?.x ?? 0) / (POSTER.width + GAP));
    if (!atEdge(column)) return false;
    for (let node = this.parent; node; node = node.parent) {
      const handler = node[name] as ((this: ElementNode, ...args: unknown[]) => unknown) | undefined;
      if (typeof handler === "function" && handler.call(node, event, node, activeElement()) === true) return true;
    }
    return true;
  };
}

/** A grid's columns unless it says otherwise, for its skeleton too. */
export const GRID_COLUMNS = 6;

/** How long after the grid appears its cards still count as appearing with it. */
const ROLLOUT_WINDOW_MS = 300;

/** Only what's near the viewport is ever built, so a library of thousands costs what a screenful does. */
export default function WorkGrid(props: NodeProps & { items: Work[]; columns?: number; onEndReached?: () => void }) {
  const columns = () => props.columns ?? GRID_COLUMNS;
  const onLeft = edge("onLeft", (column) => column === 0);
  const onRight = edge("onRight", (column) => column === columns() - 1);
  // Only what's near the viewport is built, so Back finds its card by position: the grid
  // opens there, and pages in what it needs to (`createPagedWorks` keeps what it had).
  const back = Number(claim("grid:")?.slice("grid:".length));
  const selected = back >= 0 ? back : undefined;
  let grid: ElementNode | undefined;
  onMount(() => { if (selected !== undefined && grid) reveal(grid); });
  // The rollout plays for what's there as the grid appears. Cards built as it scrolls
  // just appear, as the web's would have finished, rather than fade in mid-scroll.
  const appeared = performance.now();
  let rolled = 0;
  const rollout = () => (performance.now() - appeared < ROLLOUT_WINDOW_MS ? rolled++ : undefined);
  return (
    <VirtualGrid
      {...props}
      ref={chainRefs((node: ElementNode) => { grid = node; }, props.ref)}
      selected={selected}
      width={columns() * (POSTER.width + GAP)}
      columns={columns()}
      rows={2}
      buffer={2}
      gap={GAP}
      scroll="always"
      each={props.items}
      onEndReached={props.onEndReached}
      onEndReachedThreshold={columns() * 2}
      onLeft={onLeft}
      onRight={onRight}
    >
      {(work) => <WorkCard work={work()} place={`grid:${props.items.indexOf(work())}`} rollout={rollout()} />}
    </VirtualGrid>
  );
}
