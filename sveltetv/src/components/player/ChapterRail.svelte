<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script module lang="ts">
  export const CHAPTER_WIDTH = 320;
  export const CHAPTER_THUMB = 180;
  export const CHAPTER_HEIGHT = CHAPTER_THUMB + 76;
</script>

<script lang="ts">
  import { onMount, untrack } from "svelte";
  import { View, type ElementNode, type ViewProps } from "svelte-tv-native";
  import { Row } from "svelte-tv-native/primitives";
  import { fly } from "svelte-tv-native/transition";
  import { expoOut } from "svelte/easing";
  import { timecode } from "$format";
  import type { Stop } from "$player";
  import type { Trickplay } from "$lib/types.js";
  import Icon from "$components/Icon.svelte";
  import { color, duration, motion, radius, richMotion, type, weight } from "../../theme.js";
  import { thumbnail } from "./playerScene.js";

  interface Props extends ViewProps {
    width: number;
    stops: Stop[];
    scenes?: boolean;
    trick?: Trickplay | null;
    playhead?: number;
    takeFocus?: boolean;
    rollout?: boolean;
    onFocused?: (stop: Stop) => void;
    onChosen?: (stop: Stop) => void;
  }

  let { width, stops, scenes, trick, playhead, takeFocus, rollout, onFocused, onChosen, ...props }: Props = $props();
  const RING = 6;
  const grow = { scale: motion.spring };
  let row: ElementNode | undefined;
  let focused = $state<number>();
  const current = $derived(stops.reduce((last, stop, index) => stop.positionMs <= (playhead ?? 0) * 1000 ? index : last, 0));
  const selected = untrack(() => current);
  const tiles = $derived(stops.map((stop) => thumbnail(trick, stop.positionMs)));

  onMount(() => { if (takeFocus) row?.setFocus(); });
</script>

<!-- Left and Right off its ends must not reach the timeline surrounding it. -->
<View {...props} {width} height={CHAPTER_HEIGHT} forwardFocus={0} onLeft={() => true} onRight={() => true}>
  <Row ref={(node) => { row = node; }} {width} height={CHAPTER_HEIGHT} gap={24} scroll="auto" {selected}>
    {#each stops as stop, index (stop.positionMs + ':' + index)}
      <view
        width={CHAPTER_WIDTH} height={CHAPTER_HEIGHT}
        scale={focused === index ? 1.05 : 1} zIndex={focused === index ? 5 : 1} transition={richMotion() ? grow : undefined}
        onFocusChanged={(has: boolean) => {
          if (has) { focused = index; onFocused?.(stop); }
          else if (focused === index) focused = undefined;
        }}
        onEnter={(event: KeyboardEvent) => { if (!event?.repeat) onChosen?.(stop); return true; }}
      >
        <view
          width={CHAPTER_WIDTH} height={CHAPTER_HEIGHT} skipFocus
          in:fly={{ y: rollout && richMotion() ? 14 : 0, duration: rollout && richMotion() ? duration.slow : 0, delay: rollout && richMotion() ? Math.min(index, 14) * 28 : 0, easing: expoOut }}
        >
          <view width={CHAPTER_WIDTH} height={CHAPTER_THUMB} borderRadius={radius.m} color={color.surface3}>
            {#if tiles[index]}
              <view width={CHAPTER_WIDTH} height={CHAPTER_THUMB} borderRadius={radius.m} texture={tiles[index]} />
            {:else}
              <view x={(CHAPTER_WIDTH - 48) / 2} y={(CHAPTER_THUMB - 48) / 2} width={48} height={48}>
                <Icon name="film-strip" size={48} color={color.text3} />
              </view>
            {/if}
          </view>
          <view
            x={-RING} y={-RING} width={CHAPTER_WIDTH + RING * 2} height={CHAPTER_THUMB + RING * 2}
            color={color.clear} borderRadius={radius.m + RING}
            border={{ width: 4, color: focused === index ? color.light : playhead !== undefined && index === current ? color.accent : color.clear }}
          />
          <text y={CHAPTER_THUMB + 12} width={CHAPTER_WIDTH} contain="width" maxLines={1} fontSize={type.caption} fontWeight={weight.semibold} color={focused === index ? color.text : color.text2}>
            {stop.title || `${scenes ? "Scene" : "Chapter"} ${index + 1}`}
          </text>
          <text y={CHAPTER_THUMB + 46} fontSize={22} color={color.text3}>{timecode(stop.positionMs)}</text>
        </view>
      </view>
    {/each}
  </Row>
</View>
