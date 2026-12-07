<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import qrcode from "qrcode-generator";
  import { color, radius } from "../theme.js";

  let { url, size }: { url: string; size: number } = $props();
  const code = $derived.by(() => {
    const qr = qrcode(0, "M");
    qr.addData(url);
    qr.make();
    const count = qr.getModuleCount();
    const module = Math.floor(size / (count + 8));
    const inset = Math.floor((size - module * count) / 2);
    const runs: { x: number; y: number; width: number }[] = [];
    for (let row = 0; row < count; row++) {
      for (let col = 0; col < count; col++) {
        if (!qr.isDark(row, col)) continue;
        const start = col;
        while (col + 1 < count && qr.isDark(row, col + 1)) col++;
        runs.push({ x: inset + start * module, y: inset + row * module, width: (col - start + 1) * module });
      }
    }
    return { module, runs };
  });
</script>

<view width={size} height={size} color={0xffffffff} borderRadius={radius.m} skipFocus>
  {#each code.runs as { x, y, width }}
    <view {x} {y} {width} height={code.module} color={color.black} />
  {/each}
</view>
