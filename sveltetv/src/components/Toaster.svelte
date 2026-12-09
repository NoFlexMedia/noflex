<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script>
  import { expoOut, backOut } from "svelte/easing";
  import { fly } from "svelte-tv-native/transition";
  import Icon from "$components/Icon.svelte";
  import { ui } from "$lib/ui.svelte.js";
  import { color, duration, GUTTER, radius, richMotion, SCREEN, type } from "$theme";

  // Sized to its message, as the web's toasts are: one line hugs its words, a long one wraps at CAP.
  const ROOM = 760;
  const INSET_X = 24;
  const INSET_Y = 18;
  const GLYPH = 30;
  const GAP = 14;
  const LINE = 34;
  const CAP = ROOM - 2 * INSET_X - GLYPH - GAP;
  const ICON = { info: "info", success: "check-circle", error: "warning-circle" };
  const TINT = { info: color.text2, success: color.success, error: color.danger };

  /** @type {{message: string, width: number} | undefined} */
  let measured = $state.raw();
  const message = $derived(ui.toast?.message ?? "");
  const wraps = $derived(measured?.message === message && measured.width > CAP);
  const height = $derived((wraps ? 2 * LINE : LINE) + 2 * INSET_Y);
  /** @type {import('svelte-tv-native').OnEvent} */
  const measure = {
    loaded(_node, event) {
      if (!wraps && event?.type === "text" && !event.truncated) measured = { message, width: Math.ceil(event.dimensions.w) };
    },
  };
  /** @param {import('svelte-tv-native').ElementNode} node */
  const arrive = (node) => richMotion() ? fly(node, { y: -24, duration: duration.slow, opacity: 0, easing: backOut }) : {};
  /** @param {import('svelte-tv-native').ElementNode} node */
  const leave = (node) => richMotion() ? fly(node, { y: -12, duration: duration.fast, opacity: 0, easing: expoOut }) : {};
</script>

{#if ui.toast}
  {@const kind = ui.toast.kind}
  {#key ui.toast.key}
    <!-- Right-aligned, so the row keeps its own width. -->
    <view x={SCREEN.width - GUTTER - ROOM} y={GUTTER} width={ROOM} {height} zIndex={200}
      display="flex" justifyContent="flexEnd" flexBoundary="fixed" skipFocus in:arrive out:leave>
      <view {height} display="flex" flexDirection="row" alignItems="center" padding={INSET_X} gap={GAP}
        color={0x1a1c22f2} borderRadius={radius.m} border={{ width: 2, color: color.lineStrong, align: "inside" }}>
        <Icon name={ICON[kind]} size={GLYPH} color={TINT[kind]} />
        <!-- Measured on one line first; past CAP it wraps to two at CAP. -->
        <text height={wraps ? 2 * LINE : LINE} lineHeight={LINE} maxLines={wraps ? 2 : 1} maxWidth={wraps ? CAP : 0}
          contain={wraps ? "width" : undefined} width={wraps ? CAP : undefined}
          fontSize={type.caption} color={color.text} onEvent={measure}>{message}</text>
      </view>
    </view>
  {/key}
{/if}
