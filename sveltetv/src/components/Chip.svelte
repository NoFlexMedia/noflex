<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import type { OnEvent } from "svelte-tv-native";
  import type { ChipTone } from "$status";
  import Icon from "$components/Icon.svelte";
  import { sized } from "$lib/images.js";
  import { chip, color, radius, weight } from "$theme";

  /**
   * The one chip (DESIGN.md, Chips and badges). A flex row with the same inset
   * on both sides, so its width is the label's as the renderer measures it,
   * never an estimate. One line: past `maxWidth` the label ends in an
   * ellipsis, and `fullLabel` (or `label`) is what's announced.
   *
   * `solid` sits over artwork; `onLight` inside a focused, white row;
   * `focused` is for a chip that is itself the focus, which fills white
   * without changing size.
   *
   * `art` leads with a picture in place of the icon, a line tall, so the
   * chip keeps its height (`round` for an artist); `removable` ends in an ✕
   * and is announced as "Remove …".
   */
  let {
    label, fullLabel, size = "compact", tone = "neutral", look = "fill", shape = "pill", icon, progress = null,
    solid = false, onLight = false, focused = false, maxWidth, x, y, art = null, round = false, removable = false,
  }: {
    label: string; fullLabel?: string; size?: "compact" | "regular"; tone?: ChipTone; look?: "fill" | "outline"; shape?: "pill" | "square";
    icon?: string; progress?: number | null; solid?: boolean; onLight?: boolean; focused?: boolean; maxWidth?: number; x?: number; y?: number;
    art?: string | null; round?: boolean; removable?: boolean;
  } = $props();

  const TONES: Record<ChipTone, { fill: number; ink: number }> = {
    neutral: { fill: color.surface2, ink: color.text2 },
    progress: { fill: color.accentSoft, ink: color.accent },
    success: { fill: color.successSoft, ink: color.success },
    warning: { fill: color.warningSoft, ink: color.warning },
    danger: { fill: color.dangerSoft, ink: color.danger },
  };

  const m = $derived(chip[size]);
  const height = $derived(m.line + 2 * m.insetY);
  const toned = $derived(TONES[tone]);
  const fill = $derived(focused ? color.focus : onLight ? 0x0b0c0f1a : solid ? 0x07080bc7 : look === "outline" ? color.clear : toned.fill);
  const ink = $derived(focused || onLight ? color.lightInk : solid ? color.text : toned.ink);
  const mark = $derived(focused || onLight ? color.lightInk : toned.ink);
  // Inside the edge, where the inset counts it: the renderer draws a border outside by
  // default, and the chip's own clipping would then cut all but its corners away.
  const border = $derived(look === "outline" && !focused ? { width: chip.border, color: onLight ? 0x0b0c0f33 : color.lineStrong, align: "inside" as const } : undefined);
  const lead = $derived(art ? m.line : icon ? m.icon : 0);
  const room = $derived(maxWidth === undefined ? undefined : Math.max(1, maxWidth - 2 * m.insetX - (lead ? lead + m.gap : 0) - (removable ? m.icon + m.gap : 0)));
  // The renderer lays a text with a maxWidth out at that width, which would
  // stretch the row to it: measure the label unconstrained, and cap it only
  // once it's measured wider than the room.
  let natural = $state.raw<{ label: string; font: number; width: number }>();
  const cap = $derived(room !== undefined && natural?.label === label && natural.font === m.font && natural.width > room ? room : 0);
  const measure: OnEvent = {
    loaded(_node, event) {
      if (cap === 0 && event?.type === "text" && !event.truncated) natural = { label, font: m.font, width: Math.ceil(event.dimensions.w) };
    },
  };
  let width = $state(0);
</script>

<!-- The default flex engine pads all sides alike: the inline inset, with the
     height set, centres the row just as the block inset would. -->
<view {x} {y} {height} display="flex" flexDirection="row" alignItems="center" padding={m.insetX} gap={m.gap}
  color={fill} {border} borderRadius={shape === "square" ? radius.xs : height / 2} clipping skipFocus
  announce={removable ? `Remove ${fullLabel ?? label}` : fullLabel ?? label}
  onLayout={(node) => { width = node.width; }}>
  {#if art}
    <view width={m.line} height={m.line} borderRadius={round ? m.line / 2 : radius.xs / 2} color={color.surface3}>
      <view width={m.line} height={m.line} borderRadius={round ? m.line / 2 : radius.xs / 2} src={sized(art, m.line, m.line)} />
    </view>
  {:else if icon}<Icon name={icon} size={m.icon} color={mark} />{/if}
  <!-- Leave contain unset: the renderer then measures the label's own width, which sizes the row. -->
  <text height={m.line} lineHeight={m.line} maxLines={1} maxWidth={cap} overflowSuffix="…" onEvent={measure}
    fontSize={m.font} fontWeight={shape === "square" ? weight.bold : weight.semibold} color={ink}>{label}</text>
  {#if removable}<Icon name="x" size={m.icon} color={mark} />{/if}
  {#if progress != null}
    <view flexItem={false} x={0} y={height - 4} width={width * Math.min(1, Math.max(0, progress))} height={4} color={color.accent} />
  {/if}
</view>
