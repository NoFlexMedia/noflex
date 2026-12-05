// SPDX-License-Identifier: AGPL-3.0-only

import { VirtualGrid } from "@solidtv/solid/primitives";
import { activeElement, type ElementNode, type NodeProps } from "@solidtv/solid";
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

/** Only what's near the viewport is ever built, so a library of thousands costs what a screenful does. */
export default function WorkGrid(props: NodeProps & { items: Work[]; columns?: number; onEndReached?: () => void }) {
  const columns = () => props.columns ?? 6;
  const onLeft = edge("onLeft", (column) => column === 0);
  const onRight = edge("onRight", (column) => column === columns() - 1);
  return (
    <VirtualGrid
      {...props}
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
      {(work) => <WorkCard work={work()} />}
    </VirtualGrid>
  );
}
