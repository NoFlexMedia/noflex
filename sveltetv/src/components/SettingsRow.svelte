<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import Icon from "$components/Icon.svelte";
  import { color, motion, radius, richMotion, SHEET_ROW, type, weight } from "../theme.js";

  let { width, label, detail, value, checked, id, kind = "setting", icon, selected = false, more = false, autofocus = false, onFocus, onPress }: {
    width: number; label: string; detail?: string; value?: string; checked?: boolean; id?: string;
    kind?: "setting" | "section" | "choice"; icon?: string; selected?: boolean; more?: boolean;
    autofocus?: boolean; onFocus?: () => void; onPress: () => void;
  } = $props();
  let focused = $state(false);
  const section = $derived(kind === "section");
  const choice = $derived(kind === "choice");
  const height = $derived(section ? 72 : choice ? SHEET_ROW : 100);
  const ink = $derived(focused ? color.lightInk : section ? selected ? color.accent : color.text2 : color.text);
  const fill = $derived(focused ? color.light : section && selected ? color.surface2 : kind === "setting" ? color.surface : color.clear);
  const dim = $derived(focused ? 0x0b0c0fb3 : color.text3);
  const textX = $derived(section ? 68 : choice ? 24 : icon ? 72 : 28);
  const textY = $derived(section ? 0 : choice ? detail ? 12 : 26 : detail ? 16 : 34);
  const textWidth = $derived(width - (section ? 88 : choice ? 100 : checked !== undefined ? 170 : value !== undefined ? 460 : 56));
  const transition = { color: motion.fast };
  const slide = { x: motion.fast };
</script>

<view {id} {width} {height} {autofocus} announce={label} borderRadius={radius.m} color={fill} transition={richMotion() ? transition : undefined}
  onFocusChanged={(has: boolean) => { focused = has; if (has) onFocus?.(); }} onEnter={(event: KeyboardEvent) => { if (!event?.repeat) onPress(); return true; }}>
  {#if icon}<Icon name={icon} size={32} x={20} y={20} color={ink} />{/if}
  <text x={textX} y={textY} width={textWidth} contain="width" maxLines={1} lineHeight={section ? height : undefined} fontSize={type.caption} fontWeight={weight.semibold} color={ink}>{label}</text>
  {#if detail}
    <text x={textX} y={choice ? 50 : 54} width={textWidth} contain="width" maxLines={1} fontSize={choice ? 22 : 21} color={dim}>{detail}</text>
  {/if}
  {#if choice}
    {#if selected}
      <Icon name="check" size={32} x={width - 56} y={30} color={focused ? color.lightInk : color.accent} />
    {:else if more}
      <Icon name="caret-right" size={30} x={width - 54} y={31} color={focused ? color.lightInk : color.text3} />
    {/if}
  {:else if checked !== undefined}
    <view x={width - 96} y={(height - 38) / 2} width={68} height={38} borderRadius={19} color={checked ? color.accent : focused ? 0x0b0c0f33 : color.surface3} transition={richMotion() ? transition : undefined}>
      <view x={checked ? 35 : 5} y={5} width={28} height={28} borderRadius={14} color={checked ? color.accentInk : focused ? color.lightInk : color.text} transition={richMotion() ? slide : undefined} />
    </view>
  {:else if value !== undefined}
    <text x={width - 420} y={(height - 32) / 2} width={350} contain="width" maxLines={1} textAlign="right" fontSize={type.caption} color={focused ? 0x0b0c0fcc : color.text2}>{value}</text>
    <Icon name="caret-right" size={26} x={width - 54} y={(height - 26) / 2} color={dim} />
  {/if}
</view>
