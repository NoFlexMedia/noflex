<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script module>
  /** The play button's circle; the rest are smaller and centred on the same line. */
  export const TRANSPORT_HEIGHT = 92;
  const SMALL = 76;
  /** A transport button's width in the row. */
  export const transportWidth = (/** @type {boolean} */ primary) => primary ? TRANSPORT_HEIGHT : SMALL;
</script>

<script>
  import { onDestroy } from "svelte";
  import { Text, View } from "svelte-tv-native";
  import Icon from "$components/Icon.svelte";
  import { baselineIn, CAP_HEIGHT, color, duration, motion, richMotion, type, weight } from "$theme";

  /**
   * `open`: its menu is showing, and holds the button lit while focus is in it.
   * `on`: what it controls is on (subtitles showing), in the accent as on the web.
   * @type {{id?: string, icon: string, label: string, announce?: string, iconText?: string, primary?: boolean, open?: boolean, on?: boolean, onPress: () => void}}
   */
  let { id, icon, label, announce = label, iconText, primary = false, open = false, on = false, onPress } = $props();
  let focused = $state(false);
  let pressed = $state(false);
  /** @type {ReturnType<typeof setTimeout> | undefined} */
  let release;

  // Round, icon-only and bare until focused, as on the web; the focused one names itself underneath.
  const size = $derived(transportWidth(primary));
  const top = $derived((TRANSPORT_HEIGHT - size) / 2);
  const glyph = $derived(primary ? 44 : iconText ? 44 : 36);
  const iconXY = $derived((size - glyph) / 2);
  // Let the figures clear the arrowhead as well as the ring.
  const figureSize = $derived(glyph * 0.3);
  const figureY = $derived(iconXY + glyph * 0.56 - baselineIn(figureSize, figureSize) + CAP_HEIGHT * figureSize / 2);
  const ink = $derived(focused ? color.lightInk : on ? color.accent : open ? color.text : 0xffffffe0);
  const LABEL = 220;
  const transition = { scale: motion.spring, color: motion.fast };
  const reveal = { alpha: motion.fast, y: motion.out };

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

<View {id} width={size} height={TRANSPORT_HEIGHT}
  scale={pressed ? 0.92 : focused ? 1.08 : 1} transition={richMotion() ? transition : undefined}
  {announce} onEnter={press} onEnterRelease={() => { pressed = false; return true; }}
  onFocusChanged={(has) => { focused = has; if (!has) pressed = false; }}>
  <View y={top} width={size} height={size} borderRadius={size / 2} skipFocus
    color={focused ? color.focus : open ? 0xffffff2e : primary ? 0xffffff14 : color.clear} transition={richMotion() ? transition : undefined}>
    <Icon name={icon} size={glyph} x={iconXY} y={iconXY} color={ink} />
    {#if iconText}
      <Text x={iconXY} y={figureY} maxWidth={glyph} maxHeight={figureSize} contain="both" maxLines={1} textAlign="center"
        lineHeight={figureSize} fontSize={figureSize} fontWeight={weight.bold} color={ink}>{iconText}</Text>
    {/if}
  </View>
  <Text x={(size - LABEL) / 2} y={TRANSPORT_HEIGHT + (focused ? 14 : 6)} maxWidth={LABEL} maxHeight={30} contain="both" maxLines={1}
    textAlign="center" lineHeight={30} fontSize={type.caption - 2} fontWeight={weight.semibold} color={color.text}
    alpha={focused ? 1 : 0} transition={richMotion() ? reveal : undefined}>{label}</Text>
</View>
