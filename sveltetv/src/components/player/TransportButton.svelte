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
  import Spinner from "$components/Spinner.svelte";
  import { color, duration, ease, motion, richMotion, type, weight } from "$theme";

  /**
   * `open`: its menu is showing, and holds the button lit while focus is in it.
   * `on`: what it controls is on (subtitles showing), in the accent as on the web.
   * `busy`: a spinner in place of the icon (buffering). `nudge`: a press nudges the
   * icon that way and it springs back, as a skip does (DESIGN.md Music).
   * A new icon (play turning into pause) springs in from smaller. Each rise of
   * `pop` pops the icon with a ring bursting from it (the heart filling).
   * @type {{id?: string, icon: string, label: string, announce?: string, primary?: boolean, open?: boolean, on?: boolean, busy?: boolean, nudge?: -1 | 1, pop?: number, onPress: () => void}}
   */
  let { id, icon, label, announce = label, primary = false, open = false, on = false, busy = false, nudge, pop = 0, onPress } = $props();
  /** @type {import("svelte-tv-native").ElementNode | undefined} */
  let ring = $state.raw();
  // svelte-ignore state_referenced_locally
  let popped = pop;
  $effect(() => {
    if (pop === popped) return;
    popped = pop;
    if (!ring?.lng?.animate || !richMotion()) return;
    ring.scale = 1;
    ring.alpha = 0.6;
    const burst = ring.animate({ scale: 1.9, alpha: 0 }, { duration: duration.slow, easing: ease.out }).start();
    return () => burst.stop();
  });
  let shift = $state(0);
  /** @type {ReturnType<typeof setTimeout> | undefined} */
  let settle;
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

  onDestroy(() => { clearTimeout(release); clearTimeout(settle); });
  let mounted = false;
  /** @type {import("svelte-tv-native").ElementNode | undefined} */
  let iconNode;
  $effect(() => {
    if (!pop || !iconNode?.lng?.animate || !richMotion()) return;
    iconNode.scale = 1.4;
    iconNode.animate({ scale: 1 }, { duration: duration.slow, easing: ease.spring }).start();
  });
  /** A new icon springs in from smaller; the first one is simply there. @param {import("svelte-tv-native").ElementNode} node */
  function springIn(node) {
    if (!mounted) { mounted = true; return; }
    if (!richMotion() || !node.lng?.animate) return;
    node.scale = 0.55;
    node.alpha = 0;
    node.animate({ scale: 1, alpha: 1 }, { duration: duration.slow, easing: ease.spring }).start();
  }

  /** @param {KeyboardEvent} event */
  function press(event) {
    if (event?.repeat) return true;
    pressed = true;
    clearTimeout(release);
    release = setTimeout(() => { pressed = false; }, duration.fast);
    if (nudge && richMotion()) {
      shift = nudge * 10;
      clearTimeout(settle);
      settle = setTimeout(() => { shift = 0; }, duration.fast);
    }
    onPress();
    return true;
  }
</script>

<View {id} width={size} height={TRANSPORT_HEIGHT}
  scale={pressed ? 0.92 : focused ? 1.06 : 1} transition={richMotion() ? transition : undefined}
  {announce} onEnter={press} onEnterRelease={() => { pressed = false; return true; }}
  onFocusChanged={(has) => { focused = has; if (!has) pressed = false; }}>
  <View bind:ref={ring} y={top} width={size} height={size} borderRadius={size / 2} color={color.accent} alpha={0} pivot={0.5} skipFocus />
  <View y={top} width={size} height={size} borderRadius={size / 2} skipFocus
    color={focused ? color.focus : open ? 0xffffff29 : color.clear} transition={richMotion() ? transition : undefined}>
    {#if busy}
      <Spinner size={glyph} x={iconXY} y={iconXY} color={ink} />
    {:else}
      {#key icon}
        <View x={iconXY + shift} y={iconXY} width={glyph} height={glyph} skipFocus
          transition={richMotion() ? { x: motion.spring } : undefined} onCreate={(node) => { iconNode = node; springIn(node); }}>
          <Icon name={icon} size={glyph} color={ink} />
        </View>
      {/key}
    {/if}
  </View>
  <Text x={(size - LABEL) / 2} y={TRANSPORT_HEIGHT + (focused ? 12 : 4)} maxWidth={LABEL} maxHeight={30} contain="both" maxLines={1}
    textAlign="center" lineHeight={30} fontSize={type.caption - 2} fontWeight={weight.semibold} color={color.text}
    alpha={focused ? 1 : 0} transition={richMotion() ? reveal : undefined}>{label}</Text>
</View>
