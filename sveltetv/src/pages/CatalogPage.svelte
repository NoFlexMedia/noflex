<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import type { Snippet } from "svelte";
  import { PAGE_WIDTH, PAGE_X, SCREEN, type, weight } from "$theme";

  let { title, children }: { title: string; children: Snippet } = $props();
</script>

<view x={PAGE_X} width={PAGE_WIDTH} height={SCREEN.height} forwardFocus={1}>
  <text y={48} fontSize={type.heading} fontWeight={weight.bold}>{title}</text>
  <view x={-28} y={136} width={PAGE_WIDTH + 28} height={SCREEN.height - 136} clipping forwardFocus={0}>
    <view x={28} y={28} width={PAGE_WIDTH} height={SCREEN.height - 164} forwardFocus={0}>
      {@render children()}
    </view>
  </view>
</view>
