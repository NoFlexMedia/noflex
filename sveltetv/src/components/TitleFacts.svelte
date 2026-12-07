<!-- SPDX-License-Identifier: AGPL-3.0-only -->

<script lang="ts">
  import { color, GUTTER, motion, PAGE_WIDTH, radius, type, weight } from "../theme.js";

  let { facts }: { facts: [string, string][] } = $props();
  const WIDTH = (PAGE_WIDTH - GUTTER) / 3;
  const ROW = 88;
  const height = $derived(72 + Math.ceil(facts.length / 3) * ROW);
  let focused = $state(false);
</script>

<!-- The column can only scroll to the facts if they can take focus. -->
<view id="title-facts" title="Technical details" width={PAGE_WIDTH} height={height + 200}
  onEnter={() => true} onFocusChanged={(has: boolean) => { focused = has; }}>
  <view x={-28} width={PAGE_WIDTH - 36} height={height + 52} color={color.clear} borderRadius={radius.l}
    border={{ width: 3, color: color.text }} alpha={focused ? 1 : 0} transition={{ alpha: motion.fast }} skipFocus />
  <text y={20} height={56} lineHeight={56} fontSize={type.lead} fontWeight={weight.semibold}>Technical details</text>
  {#each facts as [term, value], index}
    <view x={(index % 3) * WIDTH} y={92 + Math.floor(index / 3) * ROW} width={WIDTH - 32} height={ROW} skipFocus>
      <text fontSize={20} fontWeight={weight.semibold} letterSpacing={2} color={color.text3}>{term.toUpperCase()}</text>
      <text y={30} width={WIDTH - 32} contain="width" maxLines={1} fontSize={type.caption}>{value}</text>
    </view>
  {/each}
</view>
