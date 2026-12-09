<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import SkeletonPulse from "$components/SkeletonPulse.svelte";
  import { color, POSTER, radius } from "$theme";

  /** `pulse={false}` inside a page's own SkeletonPulse, which breathes it already. */
  let { columns = 6, rows = 2, width = POSTER.width, height = POSTER.height, gap = 36, captions = true, y = 0, pulse = true }: {
    columns?: number; rows?: number; width?: number; height?: number; gap?: number; captions?: boolean; y?: number; pulse?: boolean;
  } = $props();
</script>

<SkeletonPulse {y} still={!pulse}>
  {#each Array.from({ length: columns * rows }) as _, index (index)}
    <view x={(index % columns) * (width + gap)} y={Math.floor(index / columns) * (height + gap + (captions ? POSTER.total - POSTER.height : 0))}>
      <view {width} {height} borderRadius={radius.m} color={color.surface2} />
      {#if captions}
        <view y={height + 20} width={width * 0.72} height={24} borderRadius={radius.xs} color={color.surface2} />
        <view y={height + 56} width={width * 0.45} height={18} borderRadius={radius.xs} color={color.surface2} />
      {/if}
    </view>
  {/each}
</SkeletonPulse>
