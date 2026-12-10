<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { onDestroy } from "svelte";
  import { isElementText, Text, View } from "svelte-tv-native";
  import Icon from "$components/Icon.svelte";
  import { color, duration, motion, richMotion, type, weight } from "../theme.js";

  /**
   * `quiet`: a lower-key fill for a row of secondary choices beside the actions.
   * `announce`: what's spoken, where the label alone wouldn't say what the button is for.
   * `ref`: hands over the focusable node, for a page that moves focus to it.
   * `repeats`: a held OK presses again with each of the remote's repeats, as a stepper's does.
   * @type {{label: string, onPress: () => void, primary?: boolean, quiet?: boolean, disabled?: boolean, width?: number, height?: number, icon?: string, iconOnly?: boolean, iconSize?: number, autofocus?: boolean, id?: string, announce?: string, ref?: (node: import('svelte-tv-native').ElementNode) => void, repeats?: boolean}}
   */
  let { label, onPress, primary = false, quiet = false, disabled = false, width, height = 64, icon, iconOnly = false, iconSize, autofocus = false, id, announce = label, ref, repeats = false } = $props();
  /** @type {import('svelte-tv-native').ElementNode | undefined} */
  let node = $state.raw();
  let focused = $state(false);
  let pressed = $state(false);
  /** @type {{label: string, fontSize: number, width: number} | undefined} */
  let measured = $state.raw();
  /** @type {ReturnType<typeof setTimeout> | undefined} */
  let release;

  const fontSize = $derived(height >= 76 ? type.body : type.caption);
  const glyph = $derived(iconSize ?? (height >= 76 ? 34 : 30));
  const pad = $derived(height >= 76 ? 34 : 26);
  const hasLabel = $derived(!!label && !iconOnly);
  // A fixed pill can borrow from its padding without letting the label touch the cap.
  const textInset = $derived(width === undefined ? pad : height / 4);
  const textX = $derived(icon ? pad + glyph + 14 : textInset);
  const naturalWidth = $derived(measured?.label === label && measured.fontSize === fontSize ? measured.width : Math.ceil(label.length * fontSize * 0.56));
  const buttonWidth = $derived(width ?? (hasLabel ? textX + naturalWidth + pad : height));
  const iconX = $derived(hasLabel ? pad : (buttonWidth - glyph) / 2);
  const iconY = $derived((height - glyph) / 2);
  const fill = $derived(focused ? color.focus : primary ? color.accent : quiet ? color.surface2 : color.lineStrong);
  const ink = $derived(focused ? color.lightInk : primary ? color.accentInk : quiet ? color.text2 : color.text);
  const transition = { scale: motion.spring, color: motion.fast };
  /** @type {import('svelte-tv-native').OnEvent} */
  const measureLabel = {
    loaded(text, event) {
      if (width === undefined && isElementText(text) && typeof text.fontSize === 'number' && event?.type === 'text' && !event.truncated) {
        measured = { label: text.getText(), fontSize: text.fontSize, width: Math.ceil(event.dimensions.w) };
      }
    },
  };

  $effect(() => { if (node) ref?.(node); });
  // The row needs to reflow after the atlas reports this label's natural width.
  $effect(() => { if (buttonWidth > 0) node?.parent?.updateLayout(); });
  onDestroy(() => clearTimeout(release));

  /** @param {KeyboardEvent} event */
  function press(event) {
    if (disabled || (event?.repeat && !repeats)) return true;
    pressed = true;
    clearTimeout(release);
    release = setTimeout(() => { pressed = false; }, duration.fast);
    onPress();
    return true;
  }
</script>

<View bind:ref={node} {id} width={buttonWidth} {height} color={fill} borderRadius={height / 2}
  alpha={disabled && !focused ? 0.45 : 1}
  scale={pressed ? 0.98 : focused ? 1.06 : 1}
  transition={richMotion() ? transition : undefined}
  autofocus={autofocus && !disabled} skipFocus={disabled && !focused}
  {announce} onEnter={press}
  onEnterRelease={() => { pressed = false; return true; }}
  onFocusChanged={(has) => { focused = has; if (!has) pressed = false; }}>
  {#if icon}
    <Icon name={icon} size={glyph} x={iconX} y={iconY} color={ink} />
  {/if}
  {#if hasLabel}
    <!-- Even contain="none" infers a maxWidth from the parent at mount. Leave contain unset to measure an unconstrained line. -->
    <Text x={textX} maxHeight={height} lineHeight={height} maxLines={1}
      maxWidth={width === undefined ? 0 : Math.max(1, width - textX - textInset)}
      contain={width === undefined ? undefined : 'both'}
      textAlign={width === undefined ? undefined : icon ? 'left' : 'center'} overflowSuffix="…"
      {fontSize} fontWeight={weight.semibold} color={ink}
      onEvent={measureLabel}>
      {label}
    </Text>
  {/if}
</View>
