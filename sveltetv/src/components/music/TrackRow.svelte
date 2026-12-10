<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts" module>
  export const ROW_HEIGHT = 96;
</script>

<script lang="ts">
  import { onDestroy } from "svelte";
  import { useHold, View } from "svelte-tv-native";
  import { timecode } from "$format";
  import { pickImage, sized } from "$lib/images.js";
  import { userDataOf } from "$lib/watch.svelte.js";
  import ScriptText from "$components/ScriptText.svelte";
  import Icon from "$components/Icon.svelte";
  import { color, duration, motion, radius, richMotion, type, weight } from "$theme";
  import EqGlyph from "./EqGlyph.svelte";

  export interface RowTrack {
    id: string;
    title: string;
    indexNumber?: number | null;
    runtimeMs?: number | null;
    images?: readonly { kind: string; url: string }[] | null;
    musicTrack?: { artistCredit: string } | null;
  }

  /**
   * One track as a list draws it (DESIGN.md Music): its number, or the live
   * equalizer while it's the one playing; title, performers in the secondary
   * tone, and length. OK plays it; held, or the menu key, opens its menu.
   * `art` puts its cover where the number would be, for lists that mix albums.
   * A track the listener hid ("Don't play this") is dimmed, with an eye-slash
   * before its length; `hidden` says so where the row knows better than the
   * track (a queue's entry), else its userData does.
   */
  let { track, width, id, number, art = null, playing = false, current = false, hidden: hiddenHere = undefined, detail, autofocus = false, onPlay, onMenu, onFocus }: {
    track: RowTrack; width: number; id?: string; number?: number | string | null; art?: string | null; playing?: boolean; current?: boolean;
    hidden?: boolean; detail?: string; autofocus?: boolean; onPlay: () => void; onMenu?: () => void; onFocus?: () => void;
  } = $props();
  const hidden = $derived(hiddenHere ?? !!(userDataOf(track as never) as { hidden?: boolean } | null)?.hidden);
  let focused = $state(false);
  let pressed = $state(false);
  const fill = $derived(focused ? color.light : current ? color.surface2 : color.clear);
  const ink = $derived(focused ? color.lightInk : current ? color.accent : hidden ? color.text3 : color.text);
  const dim = $derived(focused ? 0x0b0c0fb3 : hidden ? color.text3 : color.text2);
  const cover = $derived(art ?? pickImage(track.images as never, "poster"));
  const LEAD = 96;
  const TIME = 140;
  const credit = $derived(detail ?? track.musicTrack?.artistCredit ?? "");
  let release: ReturnType<typeof setTimeout> | undefined;
  onDestroy(() => clearTimeout(release));
  const [hold, letGo] = useHold({
    holdThreshold: 600,
    holdRequiresRepeat: typeof navigator !== "undefined" && /web[o0]s|netcast/i.test(navigator.userAgent),
    onEnter: () => { pressed = false; if (focused) onPlay(); },
    onHold: () => { pressed = false; if (focused) onMenu?.(); },
  });
</script>

<View {id} {width} height={ROW_HEIGHT} {autofocus} borderRadius={radius.m} color={fill}
  scale={pressed ? 0.99 : 1} transition={richMotion() ? { color: motion.fast, scale: motion.spring } : undefined}
  announce={[track.title, credit, hidden ? "Hidden from autoplay" : "", track.runtimeMs ? timecode(track.runtimeMs) : ""].filter(Boolean).join(", ")}
  onFocusChanged={(has) => { focused = has; if (!has) pressed = false; else onFocus?.(); }}
  onEnter={(event, target, node) => {
    if (!onMenu) { if (!event?.repeat) onPlay(); return true; }
    if (!event?.repeat) { pressed = true; clearTimeout(release); release = setTimeout(() => { pressed = false; }, duration.slow * 2); }
    return hold(event, target, node);
  }}
  onEnterRelease={(event, target, node) => (onMenu ? letGo(event, target, node) : true)}
  onKeyPress={(event, key) => {
    if (!onMenu || (key !== "Menu" && event.key !== "ContextMenu")) return false;
    if (!event.repeat) onMenu();
    return true;
  }}>
  {#if cover}
    <view x={16} y={12} width={72} height={72} borderRadius={radius.xs} color={color.surface2} skipFocus>
      <view width={72} height={72} borderRadius={radius.xs} src={sized(cover, 72, 72)} alpha={hidden ? 0.5 : 1} />
      {#if current}
        <view width={72} height={72} borderRadius={radius.xs} color={0x000000a0} />
        <EqGlyph x={22} y={22} size={28} {playing} color={color.accent} />
      {/if}
    </view>
  {:else if current}
    <EqGlyph x={34} y={34} size={28} {playing} color={focused ? color.lightInk : color.accent} />
  {:else if number != null}
    <text x={8} y={0} width={80} height={96} lineHeight={96} textAlign="center" fontSize={type.caption} color={dim}>{String(number)}</text>
  {:else}
    <Icon name="music-notes" size={32} x={32} y={32} color={dim} />
  {/if}
  <ScriptText x={LEAD + (cover ? 16 : 0)} y={credit ? 14 : 30} width={width - LEAD - TIME - (cover ? 16 : 0) - (hidden ? 44 : 0)} text={track.title}
    fontSize={type.caption} fontWeight={weight.semibold} color={ink} marquee={focused} />
  {#if credit}
    <ScriptText x={LEAD + (cover ? 16 : 0)} y={52} width={width - LEAD - TIME - (cover ? 16 : 0) - (hidden ? 44 : 0)} text={credit} fontSize={22} color={dim} />
  {/if}
  {#if hidden}
    <Icon name="eye-slash" size={28} x={width - TIME - 36} y={34} color={dim} />
  {/if}
  {#if track.runtimeMs}
    <text x={width - TIME} y={0} width={TIME - 28} height={96} lineHeight={96} textAlign="right" fontSize={type.caption} color={dim}>{timecode(track.runtimeMs)}</text>
  {/if}
</View>
