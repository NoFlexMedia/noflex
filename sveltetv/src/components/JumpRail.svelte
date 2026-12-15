<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { Text, View, type ElementNode, type KeyHandler } from "svelte-tv-native";
  import { color, motion, richMotion, type, weight } from "$theme";

  /**
   * A long grid's sections, centred in the `room` beside it. `current` is lit, and is where focus enters. Up and
   * Down step between sections, handing each to `onMove` while focus stays here; OK or Left hands one to `onPick`.
   */
  let { x = 0, y = 0, room, height, sections, current, onMove, onPick }: {
    x?: number; y?: number; room: number; height: number; sections: readonly { key: string; label: string }[]; current: number;
    onMove: (index: number) => void; onPick: (index: number) => void;
  } = $props();
  let focused = $state(-1);
  const labels: ElementNode[] = [];
  // Letters keep to a narrow column; decades and "No year" need the room.
  const width = $derived(sections.some((section) => section.label.length > 1) ? 132 : 56);
  const row = $derived(Math.max(30, Math.min(44, Math.floor(height / sections.length))));
  const slide = { y: motion.fast };

  function step(delta: -1 | 1): KeyHandler {
    return () => {
      const next = focused + delta;
      if (focused < 0 || next < 0 || next >= sections.length) return false;
      labels[next]?.setFocus();
      onMove(next);
      return true;
    };
  }
</script>

<View x={x + Math.round((room - width) / 2)} {y} {width} height={row * sections.length} announce="Jump to"
  forwardFocus={() => { labels[Math.min(current, sections.length - 1)]?.setFocus(); return true; }}
  onUp={step(-1)} onDown={step(1)} onLeft={() => { if (focused >= 0) onPick(focused); return true; }} onRight={() => true}>
  <View y={(focused < 0 ? current : focused) * row} {width} height={row} borderRadius={row / 2} color={color.focus}
    alpha={focused < 0 ? 0 : 1} transition={richMotion() ? slide : undefined} skipFocus />
  {#each sections as section, index (section.key)}
    <View y={index * row} {width} height={row} announce={section.label} ref={(node) => { labels[index] = node; }}
      onFocusChanged={(has) => { if (has) focused = index; else if (focused === index) focused = -1; }}
      onEnter={(event) => { if (!event?.repeat) onPick(index); return true; }}>
      <Text {width} height={row} lineHeight={row} contain="width" maxLines={1} textAlign="center" fontSize={type.caption}
        fontWeight={focused === index || (focused < 0 && current === index) ? weight.semibold : weight.regular}
        color={focused === index ? color.lightInk : focused < 0 && current === index ? color.accent : focused < 0 ? color.text3 : color.text2}>
        {section.label}
      </Text>
    </View>
  {/each}
</View>
