<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { onDestroy, untrack } from "svelte";
  import { backOut, expoOut } from "svelte/easing";
  import { Tween } from "svelte/motion";
  import { isElementText, Text, type OnEvent } from "svelte-tv-native";
  import type { SeekBubbleState } from "$player";
  import { color, duration, motion, richMotion, type, weight } from "$theme";

  interface Props {
    x: number;
    y: number;
    width: number;
    played: number;
    buffered: number;
    marks: number[];
    zones: { from: number; to: number }[];
    active: boolean;
    seekBubble: SeekBubbleState;
  }

  let { x, y, width, played, buffered, marks, zones, active, seekBubble }: Props = $props();

  const HIT = 56;
  const KNOB = 28;
  const dot = { width: KNOB, height: KNOB };
  const geometry = new Tween(dot);
  const ink = new Tween(0);
  const railMotion = { y: motion.fast, height: motion.fast };
  const railFraction = (value: number) => Number.isFinite(value) ? Math.max(0, Math.min(1, value)) : 0;

  let measured = $state.raw<{ label: string; width: number }>();
  const measureLabel: OnEvent = {
    loaded(text, event) {
      if (!isElementText(text) || event?.type !== "text" || event.truncated) return;
      const width = event.dimensions.w;
      if (Number.isFinite(width) && width > 0) measured = { label: text.getText(), width: Math.ceil(width) };
    },
  };
  let animate = $state(richMotion());
  const phase = $derived(seekBubble.phase);
  const label = $derived(seekBubble.label);
  const pillWidth = $derived(Math.max(HIT, (measured?.label === label ? measured.width : label.length * type.caption * 0.7) + 40));
  const rail = $derived(active ? 14 : 8);
  const head = $derived(width * railFraction(played));
  const shape = $derived(geometry.current);
  const expansion = $derived(Math.max(0, Math.min(1, (shape.height - KNOB) / (HIT - KNOB))));
  const free = $derived(head - shape.width / 2);
  const inside = $derived(Math.max(0, Math.min(width - shape.width, free)));
  // Let the dot straddle the ends of the rail without letting the open pill do the same.
  const left = $derived(free + (inside - free) * expansion);

  $effect(() => {
    const preference = matchMedia("(prefers-reduced-motion: reduce)");
    const changed = () => { animate = richMotion(); };
    preference.addEventListener?.("change", changed);
    return () => preference.removeEventListener?.("change", changed);
  });

  $effect(() => {
    if (animate && phase !== "idle") void geometry.set(untrack(() => geometry.current), { duration: 0 });
    if (phase === "holding") {
      void geometry.set({ width: pillWidth, height: HIT }, { duration: animate ? duration.slow : 0, easing: backOut });
    } else if (phase === "settling" && animate) {
      const shrink = setTimeout(() => {
        void geometry.set(dot, { duration: duration.base, easing: expoOut });
      }, duration.fast);
      return () => clearTimeout(shrink);
    } else {
      void geometry.set(dot, { duration: 0 });
    }
  });

  $effect(() => {
    const opacity = untrack(() => ink.current);
    // Stop the outgoing fade now, not when the delayed reveal begins.
    if (animate && phase !== "idle") void ink.set(opacity, { duration: 0 });
    if (phase === "holding" && animate) {
      if (opacity === 1) return;
      const reveal = setTimeout(() => {
        void ink.set(1, { duration: duration.fast, easing: expoOut });
      }, 60);
      return () => clearTimeout(reveal);
    }
    void ink.set(phase === "holding" ? 1 : 0, {
      duration: phase === "settling" && animate ? duration.fast : 0, easing: expoOut,
    });
  });

  onDestroy(() => {
    void geometry.set(dot, { duration: 0 });
    void ink.set(0, { duration: 0 });
  });
</script>

<view {x} {y} {width} height={HIT} skipFocus>
  <view y={(HIT - rail) / 2} {width} height={rail} borderRadius={rail / 2} color={0xffffff2e} transition={richMotion() ? railMotion : undefined}>
    <view width={width * railFraction(buffered)} height={rail} borderRadius={rail / 2} color={0xffffff47} />
    {#each zones as { from, to }}
      <view x={width * from} width={width * (to - from)} height={rail} color={0xffffff33} />
    {/each}
    <view width={head} height={rail} borderRadius={rail / 2} color={color.accent} />
    {#each marks as mark}
      <view x={width * mark - 1.5} width={3} height={rail} color={0x000000a6} />
    {/each}
  </view>
  <view
    x={left} y={(HIT - shape.height) / 2} width={shape.width} height={shape.height} borderRadius={shape.height / 2}
    color={active ? color.light : color.accent} alpha={active || phase === "holding" ? 1 : expansion} clipping
  >
    {#if label}
      <Text
        x={shape.width / 2} y={(shape.height - HIT) / 2} mountX={0.5} height={HIT} lineHeight={HIT} verticalAlign="middle"
        fontSize={type.caption} fontWeight={weight.semibold} color={active ? color.lightInk : color.accentInk}
        alpha={ink.current} onEvent={measureLabel}
      >{label}</Text>
    {/if}
  </view>
</view>
