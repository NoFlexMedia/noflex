<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script module>
  /** The play button's circle; the rest are smaller and centred on the same line. */
  export const TRANSPORT_HEIGHT = 84;
  const SMALL = 72;
  /** A transport button's width in the row. */
  export const transportWidth = (/** @type {boolean} */ primary) => primary ? TRANSPORT_HEIGHT : SMALL;
</script>

<script>
  import { onDestroy } from "svelte";
  import { Text, View } from "svelte-tv-native";
  import Icon from "$components/Icon.svelte";
  import { color, duration, motion, richMotion, type, weight } from "$theme";

  /**
   * `open`: its menu is showing, and holds the button lit while focus is in it.
   * `on`: what it controls is on (subtitles showing), in the accent as on the web.
   * @type {{id?: string, icon: string, label: string, announce?: string, primary?: boolean, open?: boolean, on?: boolean, onPress: () => void}}
   */
  let { id, icon, label, announce = label, primary = false, open = false, on = false, onPress } = $props();
  let focused = $state(false);
  let pressed = $state(false);
  /** @type {ReturnType<typeof setTimeout> | undefined} */
  let release;

  // Round, icon-only and bare until focused, play included, as on the web; the
  // focused one fills white and names itself underneath. Skip arrows carry their
  // step as part of the vector (seek-*), so they draw a little larger.
  const size = $derived(transportWidth(primary));
  const top = $derived((TRANSPORT_HEIGHT - size) / 2);
  const glyph = $derived(primary ? 40 : icon.startsWith("seek-") ? 50 : 36);
  const iconXY = $derived((size - glyph) / 2);
  const ink = $derived(focused ? color.lightInk : on ? color.accent : open ? color.text : 0xffffffe6);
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
  scale={pressed ? 0.92 : focused ? 1.06 : 1} transition={richMotion() ? transition : undefined}
  {announce} onEnter={press} onEnterRelease={() => { pressed = false; return true; }}
  onFocusChanged={(has) => { focused = has; if (!has) pressed = false; }}>
  <View y={top} width={size} height={size} borderRadius={size / 2} skipFocus
    color={focused ? color.focus : open ? 0xffffff29 : color.clear} transition={richMotion() ? transition : undefined}>
    <Icon name={icon} size={glyph} x={iconXY} y={iconXY} color={ink} />
  </View>
  <Text x={(size - LABEL) / 2} y={TRANSPORT_HEIGHT + (focused ? 12 : 4)} maxWidth={LABEL} maxHeight={30} contain="both" maxLines={1}
    textAlign="center" lineHeight={30} fontSize={type.caption - 2} fontWeight={weight.semibold} color={color.text}
    alpha={focused ? 1 : 0} transition={richMotion() ? reveal : undefined}>{label}</Text>
</View>
