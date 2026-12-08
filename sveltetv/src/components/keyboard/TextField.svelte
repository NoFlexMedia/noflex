<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { isElementText, Text, View, type OnEvent, type ViewProps } from "svelte-tv-native";
  import Icon from "$components/Icon.svelte";
  import { color, radius, type, weight } from "$theme";

  let { value, width, height, placeholder = "", secret = false, active = false, focused = false,
    caret, fontSize = type.body, icon, ...props }: ViewProps & {
    value: string;
    width: number;
    height: number;
    placeholder?: string;
    secret?: boolean;
    active?: boolean;
    focused?: boolean;
    caret?: number;
    fontSize?: number;
    icon?: string;
  } = $props();

  const CARET = 3;
  const EDIT_BORDER = 0xa5dcffff;
  const pad = $derived(icon ? 80 : 24);
  const inner = $derived(width - pad - 24);
  const shown = $derived(secret ? "•".repeat(value.length) : value);
  const at = $derived(Math.max(0, Math.min(caret ?? value.length, value.length)));
  const before = $derived(active ? shown.slice(0, at) : shown);
  const after = $derived(active ? shown.slice(at) : "");
  let beforeWidth = $state(0);
  const caretX = $derived(before ? beforeWidth : 0);
  const slide = $derived(Math.min(0, inner - caretX - CARET));
  const measureBefore: OnEvent = {
    loaded(node, event) {
      if (isElementText(node) && node.getText() === before && event?.type === "text") beforeWidth = event.dimensions.w;
    },
  };
</script>

<View {...props} {width} {height} borderRadius={radius.m} color={color.surface2}
  border={{ width: 3, color: focused ? color.text : active ? EDIT_BORDER : color.line }} skipFocus>
  {#if icon}
    <Icon name={icon} size={36} x={26} y={(height - 36) / 2} color={color.text3} />
  {/if}
  <view x={pad} width={inner} {height} clipping>
    {#if shown}
      {#if before}
        <Text x={slide} {height} lineHeight={height} {fontSize} fontWeight={weight.regular} onEvent={measureBefore}>{before}</Text>
      {/if}
      {#if after}
        <text x={slide + caretX + CARET + 2} {height} lineHeight={height} {fontSize} fontWeight={weight.regular}>{after}</text>
      {/if}
    {:else}
      <text {height} lineHeight={height} {fontSize} color={color.text3}>{placeholder}</text>
    {/if}
    {#if active}
      <view x={slide + caretX + 1} y={(height - fontSize * 1.25) / 2} width={CARET} height={fontSize * 1.25} borderRadius={1} color={color.accent} />
    {/if}
  </view>
</View>
