<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { untrack } from "svelte";
  import { Text, VirtualGrid, View } from "svelte-tv-native";
  import { useLocation } from "svelte-tv-native/primitives/router";
  import { createRollout } from "$lib/rollout.js";
  import type { Work } from "$lib/types.js";
  import Artwork, { ART_FOCUS } from "./Artwork.svelte";
  import { color, motion, radius, richMotion, SQUARE, type, weight } from "$theme";

  export interface Group { id: string; name: string; detail: string; works: readonly Work[] }

  /** Series or authors as tiles: their first few covers fanned out, a name and a count. */
  let { items, id, onOpen, onEndReached }: { items: readonly Group[]; id: string; onOpen: (group: Group) => void; onEndReached?: () => void } = $props();
  const COLUMNS = 5;
  const GAP = 36;
  const FAN = 22;
  const location = useLocation();
  const roll = untrack(() => createRollout(location().key, `grid:${id}`, "", items.slice(0, COLUMNS * 2).map((group) => group.id)));
  let focused = $state<string | null>(null);
  const cover = SQUARE.width - 2 * FAN;
</script>

<VirtualGrid {id} width={COLUMNS * (SQUARE.width + GAP)} columns={COLUMNS} rows={2} buffer={2} gap={GAP} scroll="always"
  each={items as Group[]} getKey={(group) => group.id} {onEndReached} onEndReachedThreshold={COLUMNS * 2}>
  {#snippet children(group)}
    {@const on = focused === group.id}
    <view width={SQUARE.width} height={SQUARE.total} forwardFocus={0} in:roll|global={group.id}>
      <View id={`${id}:${group.id}`} width={SQUARE.width} height={SQUARE.total} announce={`${group.name}, ${group.detail}`}
        scale={on ? 1.06 : 1} zIndex={on ? 5 : 1} transition={richMotion() ? { scale: motion.spring } : undefined}
        onFocusChanged={(has) => { if (has) focused = group.id; else if (focused === group.id) focused = null; }}
        onEnter={(event) => { if (!event?.repeat) onOpen(group); return true; }}>
        {#each group.works.slice(0, 3).reverse() as work, index (work.id)}
          {@const depth = Math.min(group.works.length, 3) - 1 - index}
          <view x={FAN * (2 - depth)} y={FAN * depth} width={cover} height={cover} alpha={1 - depth * 0.25} skipFocus>
            <Artwork {work} width={cover} height={cover} />
          </view>
        {/each}
        {#if !group.works.length}
          <view x={FAN} y={FAN} width={cover} height={cover} borderRadius={radius.m} color={color.surface2} skipFocus />
        {/if}
        <Text y={SQUARE.height + 16} width={SQUARE.width} contain="width" maxLines={1} fontSize={type.caption} fontWeight={weight.semibold} color={on ? color.text : color.text2}>{group.name}</Text>
        <Text y={SQUARE.height + 50} width={SQUARE.width} contain="width" maxLines={1} fontSize={22} color={color.text3}>{group.detail}</Text>
        <View x={2 * FAN - 6} y={-6} width={cover + 12} height={cover + 12} color={color.clear} borderRadius={radius.m + 6}
          border={{ width: 4, color: ART_FOCUS }} alpha={on ? 1 : 0} skipFocus />
      </View>
    </view>
  {/snippet}
</VirtualGrid>
