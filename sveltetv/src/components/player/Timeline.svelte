<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { Text, type OnEvent } from "sveltetv";
  import { color, duration, ease, motion, richMotion, type, weight } from "../../theme.js";

  interface Props {
    x: number;
    y: number;
    width: number;
    played: number;
    buffered: number;
    marks: number[];
    zones: { from: number; to: number }[];
    active: boolean;
    bubble: boolean;
    label: string;
  }

  let { x, y, width, played, buffered, marks, zones, active, bubble, label }: Props = $props();

  const HIT = 56;
  const KNOB = 28;
  const shrink = { duration: duration.base, easing: ease.out, delay: duration.fast };
  const growing = { x: motion.spring, y: motion.spring, width: motion.spring, height: motion.spring, borderRadius: motion.spring, alpha: motion.fast };
  const shrinking = { x: shrink, y: shrink, width: shrink, height: shrink, borderRadius: shrink, alpha: shrink };
  const fading = { alpha: motion.fast };
  const railMotion = { y: motion.fast, height: motion.fast };

  let measured = $state(0);
  const measureLabel: OnEvent = { loaded: (_node, event) => { if (event) measured = event.dimensions.w; } };
  const rail = $derived(active ? 14 : 8);
  const head = $derived(width * played);
  const pillWidth = $derived(bubble ? (measured || label.length * type.caption * 0.55) + 40 : KNOB);
  const pillHeight = $derived(bubble ? KNOB * 2 : KNOB);
  const pillX = $derived(bubble ? Math.max(-head, Math.min(width - head - pillWidth, -pillWidth / 2)) : -KNOB / 2);
  const pillMotion = $derived(!richMotion() ? undefined : bubble ? growing : shrinking);
</script>

<view {x} {y} {width} height={HIT} skipFocus>
  <view y={(HIT - rail) / 2} {width} height={rail} borderRadius={rail / 2} color={0xffffff2e} transition={richMotion() ? railMotion : undefined}>
    <view width={width * buffered} height={rail} borderRadius={rail / 2} color={0xffffff47} />
    {#each zones as { from, to }}
      <view x={width * from} width={width * (to - from)} height={rail} color={0xffffff33} />
    {/each}
    <view width={width * played} height={rail} borderRadius={rail / 2} color={color.accent} />
    {#each marks as mark}
      <view x={width * mark - 1.5} width={3} height={rail} color={0x000000a6} />
    {/each}
  </view>
  <view x={head} width={0} height={HIT}>
    <view
      x={pillX} y={(HIT - pillHeight) / 2} width={pillWidth} height={pillHeight} borderRadius={pillHeight / 2}
      color={color.light} alpha={active || bubble ? 1 : 0} transition={pillMotion}
    />
    <Text
      x={pillX + (pillWidth - measured) / 2} height={HIT} lineHeight={HIT} verticalAlign="middle"
      fontSize={type.caption} fontWeight={weight.semibold} color={color.bg}
      alpha={bubble ? 1 : 0.001} transition={richMotion() ? fading : undefined}
      onEvent={measureLabel}
    >{label}</Text>
  </view>
</view>
