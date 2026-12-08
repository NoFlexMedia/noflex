<!-- SPDX-License-Identifier: AGPL-3.0-only -->

<script lang="ts">
  import { untrack } from "svelte";
  import { Row, renderer } from "svelte-tv-native";
  import { useLocation } from "svelte-tv-native/primitives/router";
  import { timecode } from "$format";
  import { createRollout } from "$lib/rollout.js";
  import { mediaUrl } from "$lib/tokens.js";
  import type { Trickplay } from "$lib/types.js";
  import type { Stop } from "$player";
  import { ART_FOCUS } from "./Artwork.svelte";
  import Icon from "./Icon.svelte";
  import { color, GUTTER, motion, PAGE_WIDTH, radius, richMotion, type, weight } from "$theme";

  let { stops, trick, onChoose }: { stops: Stop[]; trick?: Trickplay | null; onChoose: (stop: Stop) => void } = $props();
  const WIDTH = 320;
  const GAP = 24;
  const THUMB = 180;
  const HEIGHT = THUMB + 76;
  let focused = $state<number | null>(null);
  const grow = { scale: motion.spring };
  const location = useLocation();
  const keyOf = (stop: Stop, index: number) => `${stop.positionMs}:${index}`;
  const roll = untrack(() => createRollout(location().key, "title-chapters", "",
    stops.slice(0, Math.ceil((PAGE_WIDTH - GUTTER) / (WIDTH + GAP))).map(keyOf)));

  function thumbAt(positionMs: number) {
    if (!trick?.sheets?.length || !trick.intervalMs) return null;
    const perSheet = trick.tileColumns * trick.tileRows;
    const index = Math.floor(positionMs / trick.intervalMs);
    const page = trick.sheets.find((item) => item.index === Math.floor(index / perSheet));
    if (!page) return null;
    const within = index % perSheet;
    return renderer.createTexture("SubTexture", {
      texture: renderer.createTexture("ImageTexture", { src: mediaUrl(page.url) }),
      x: (within % trick.tileColumns) * trick.thumbWidth,
      y: Math.floor(within / trick.tileColumns) * trick.thumbHeight,
      w: trick.thumbWidth,
      h: trick.thumbHeight,
    });
  }
</script>

<view id="title-chapters" width={PAGE_WIDTH} height={72 + HEIGHT + 40} forwardFocus={1} onLeft={() => true} onRight={() => true}>
  <text height={56} lineHeight={56} fontSize={type.lead} fontWeight={weight.semibold}>Chapters</text>
  <Row y={72} width={PAGE_WIDTH - GUTTER} height={HEIGHT} gap={GAP} scroll="auto">
    {#each stops as stop, index (keyOf(stop, index))}
      {@const label = stop.title || `Chapter ${index + 1}`}
      {@const texture = thumbAt(stop.positionMs)}
      <view id={`chapter:${stop.positionMs}`} title={label} width={WIDTH} height={HEIGHT}
        scale={focused === index ? 1.05 : 1} zIndex={focused === index ? 5 : 1} transition={richMotion() ? grow : undefined}
        onFocusChanged={(has: boolean) => { if (has) focused = index; else if (focused === index) focused = null; }}
        onEnter={() => { onChoose(stop); return true; }}>
        <view width={WIDTH} height={HEIGHT} skipFocus in:roll|global={keyOf(stop, index)}>
          <view width={WIDTH} height={THUMB} borderRadius={radius.m} color={color.surface3}>
            {#if texture}
              <view {texture} width={WIDTH} height={THUMB} borderRadius={radius.m} />
            {:else}
              <Icon name="film-strip" size={48} x={(WIDTH - 48) / 2} y={(THUMB - 48) / 2} color={color.text3} />
            {/if}
          </view>
          {#if focused === index}
            <view x={-6} y={-6} width={WIDTH + 12} height={THUMB + 12} color={color.clear} borderRadius={radius.m + 6} border={{ width: 4, color: ART_FOCUS }} />
          {/if}
          <text y={THUMB + 12} width={WIDTH} contain="width" maxLines={1} fontSize={type.caption} fontWeight={weight.semibold}
            color={focused === index ? color.text : color.text2}>{label}</text>
          <text y={THUMB + 46} fontSize={22} color={color.text3}>{timecode(stop.positionMs)}</text>
        </view>
      </view>
    {/each}
  </Row>
</view>
