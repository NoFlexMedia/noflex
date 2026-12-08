<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { Text, View, type ViewProps } from "svelte-tv-native";
  import Icon from "$components/Icon.svelte";
  import { color, motion, radius, richMotion, type, weight } from "$theme";

  let { label, icon, width = 76, height = 76, small = false, tone = "normal", pad = false,
    onPress, ...props }: ViewProps & {
    label: string;
    icon?: string;
    small?: boolean;
    tone?: "normal" | "accent" | "primary";
    pad?: boolean;
    onPress: (event: KeyboardEvent) => void;
  } = $props();
  let focused = $state(false);
  const glyph = $derived(pad ? 40 : 36);
  const ink = $derived(focused ? color.lightInk : tone === "accent" ? color.accent : tone === "primary" ? color.accentInk : color.text);
  const transition = { scale: motion.fast, color: motion.fast };
</script>

<View {...props} {width} {height} announce={label} borderRadius={pad ? radius.m : radius.s}
  color={focused ? color.text : tone === "primary" ? color.accent : color.surface2}
  scale={focused ? pad ? 1.06 : 1.08 : 1} zIndex={focused ? 2 : 1} transition={richMotion() ? transition : undefined}
  onFocusChanged={(has) => { focused = has; }} onEnter={(event) => { onPress(event); return true; }}>
  {#if icon}
    <Icon name={icon} size={glyph} x={(width - glyph) / 2} y={(height - glyph) / 2} color={ink} />
  {:else}
    <Text {width} {height} lineHeight={height} contain="both" textAlign="center"
      fontSize={pad ? type.title : small ? type.caption : type.body} fontWeight={weight.semibold} color={ink}>{label}</Text>
  {/if}
</View>
