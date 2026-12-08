<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script module>
  export const TRANSPORT_HEIGHT = 98;
</script>

<script>
  import { onDestroy } from "svelte";
  import { Text, View } from "svelte-tv-native";
  import Icon from "$components/Icon.svelte";
  import { baselineIn, CAP_HEIGHT, color, duration, motion, radius, richMotion, type, weight } from "$theme";

  /** @type {{id?: string, icon: string, label: string, announce?: string, iconText?: string, onPress: () => void}} */
  let { id, icon, label, announce = label, iconText, onPress } = $props();
  let focused = $state(false);
  let pressed = $state(false);
  /** @type {ReturnType<typeof setTimeout> | undefined} */
  let release;

  const WIDTH = 144;
  const ICON_CENTER = 30;
  const glyph = $derived(iconText ? 60 : 44);
  const iconX = $derived((WIDTH - glyph) / 2);
  const iconY = $derived(ICON_CENTER - glyph / 2);
  // Let the figures clear the arrowhead as well as the ring.
  const figureSize = $derived(glyph * 0.3);
  const figureY = $derived(iconY + glyph * 0.56 - baselineIn(figureSize, figureSize) + CAP_HEIGHT * figureSize / 2);
  const ink = $derived(focused ? color.lightInk : color.text);
  const transition = { scale: motion.spring, color: motion.fast };

  onDestroy(() => clearTimeout(release));

  /** @param {KeyboardEvent} event */
  function press(event) {
    if (event?.repeat) return true;
    pressed = true;
    clearTimeout(release);
    release = setTimeout(() => { pressed = false; }, duration.fast);
    onPress();
    return true;
  }
</script>

<View {id} width={WIDTH} height={TRANSPORT_HEIGHT} borderRadius={radius.l} color={focused ? color.focus : color.lineStrong}
  scale={pressed ? 0.98 : focused ? 1.06 : 1} transition={richMotion() ? transition : undefined}
  {announce} onEnter={press} onEnterRelease={() => { pressed = false; return true; }}
  onFocusChanged={(has) => { focused = has; if (!has) pressed = false; }}>
  {#if icon === "dots-three-vertical"}
    <!-- The dots aren't in the shared sprite. -->
    {#each [-11, 0, 11] as offset}
      <View x={WIDTH / 2 - 3} y={ICON_CENTER + offset - 3} width={6} height={6} borderRadius={3} color={ink} skipFocus />
    {/each}
  {:else}
    <Icon name={icon} size={glyph} x={iconX} y={iconY} color={ink} />
  {/if}
  {#if iconText}
    <Text x={iconX} y={figureY} maxWidth={glyph} maxHeight={figureSize} contain="both" maxLines={1} textAlign="center"
      lineHeight={figureSize} fontSize={figureSize} fontWeight={weight.bold} color={ink}>{iconText}</Text>
  {/if}
  <Text y={58} maxWidth={WIDTH} maxHeight={32} contain="both" maxLines={1} textAlign="center"
    lineHeight={32} fontSize={type.caption} fontWeight={weight.semibold} color={ink}>{label}</Text>
</View>
