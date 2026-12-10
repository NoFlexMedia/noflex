<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts" module>
  export const WAVE_HEIGHT = 72;
</script>

<script lang="ts">
  import { onDestroy } from "svelte";
  import { View, type ElementNode } from "svelte-tv-native";
  import { timecode } from "$format";
  import { pixelRatio } from "$lib/canvasText.js";
  import { music, seek } from "$lib/music/engine.svelte.js";
  import { scrubStep, waveformTexture } from "$lib/music/waveform.js";
  import { color, duration, ease, motion, radius, richMotion, type, weight } from "$theme";

  /**
   * Now playing's seek bar (DESIGN.md Music): the playing track's waveform,
   * peaks the faint outline and loudness the body, mirrored about the middle;
   * played is the accent, the rest quiet white. It rises in when the server
   * has read it, and until then it's a plain bar that works the same.
   *
   * Focused, Left and Right carry a scrub head with its time in a bubble over
   * it, a held key going further each step; the seek lands when the keys
   * stop, or at once on OK. Back puts the head back.
   */
  let { width, id = "music-seek", ref, onDown }: { width: number; id?: string; ref?: (node: ElementNode) => void; onDown?: () => boolean } = $props();
  const HEIGHT = WAVE_HEIGHT;
  const BUBBLE = 48;
  const LAND_MS = 650;

  const wave = $derived(music.waveform);
  const key = $derived(wave && music.current ? `${music.current.track?.id}:${Math.round(width)}` : null);
  const texture = $derived(wave && key ? waveformTexture(key, wave, width, HEIGHT, pixelRatio()) : null);

  let focused = $state(false);
  /** Where the scrub head is, in ms, while keys move it. */
  let scrub = $state<number | null>(null);
  let repeats = 0;
  let land: ReturnType<typeof setTimeout> | undefined;
  const length = $derived(Math.max(0, music.durationMs));
  const at = $derived(scrub ?? music.positionMs);
  const played = $derived(length ? Math.min(1, Math.max(0, at / length)) : 0);
  const head = $derived(played * width);

  // Rise in: mounted flat, then grown to full height, once per waveform that arrives.
  let risen = $state(false);
  $effect(() => {
    if (!texture) { risen = false; return; }
    if (!richMotion()) { risen = true; return; }
    risen = false;
    const timer = setTimeout(() => { risen = true; }, 34);
    return () => clearTimeout(timer);
  });
  const rise = { scaleY: { duration: duration.slow, easing: ease.spring }, alpha: motion.out };

  function commit(): void {
    clearTimeout(land);
    if (scrub == null) return;
    seek(scrub);
    scrub = null;
    repeats = 0;
  }
  function move(by: -1 | 1, event: KeyboardEvent): boolean {
    if (!length) return true;
    repeats = event?.repeat ? repeats + 1 : 0;
    scrub = Math.max(0, Math.min(length - 1_000, (scrub ?? music.positionMs) + by * scrubStep(repeats)));
    clearTimeout(land);
    land = setTimeout(commit, LAND_MS);
    return true;
  }
  onDestroy(() => clearTimeout(land));

  const bubbleWidth = $derived(Math.max(96, timecode(at).length * 17 + 40));
  const bubbleX = $derived(Math.max(0, Math.min(width - bubbleWidth, head - bubbleWidth / 2)));
</script>

<View {id} {width} height={HEIGHT} ref={(node) => ref?.(node)} announce={`Seek, ${timecode(at)} of ${timecode(length)}`}
  onFocusChanged={(has) => { focused = has; if (!has) commit(); }}
  onLeft={(event) => move(-1, event as KeyboardEvent)} onRight={(event) => move(1, event as KeyboardEvent)}
  onDown={() => { commit(); return onDown?.() ?? false; }}
  onEnter={() => { commit(); return true; }}
  onKeyPress={(_event, name) => {
    if (name !== "Back" || scrub == null) return false;
    clearTimeout(land);
    scrub = null;
    return true;
  }}>
  {#if texture}
    <view width={width} height={HEIGHT} pivotY={0.5} scaleY={risen ? 1 : 0.06} alpha={risen ? 1 : 0}
      transition={richMotion() ? rise : undefined} skipFocus>
      <view width={width} height={HEIGHT} texture={texture as never} color={focused ? 0xffffff73 : 0xffffff4d} />
      <view width={head} height={HEIGHT} clipping>
        <view width={width} height={HEIGHT} texture={texture as never} color={color.accent} />
      </view>
    </view>
  {:else}
    <!-- Until the waveform is read: the plain bar, which works the same. -->
    <view y={HEIGHT / 2 - (focused ? 7 : 4)} width={width} height={focused ? 14 : 8} borderRadius={7} color={color.surface3} skipFocus
      transition={richMotion() ? { y: motion.fast, height: motion.fast } : undefined}>
      <view width={head} height={focused ? 14 : 8} borderRadius={7} color={color.accent} />
    </view>
  {/if}
  {#if focused}
    <view x={head - 2} y={-6} width={4} height={HEIGHT + 12} borderRadius={2} color={color.text} skipFocus />
  {/if}
  <view x={bubbleX} y={-BUBBLE - 14} width={bubbleWidth} height={BUBBLE} borderRadius={radius.pill} color={color.text}
    alpha={scrub != null ? 1 : 0} scale={scrub != null ? 1 : 0.7} pivotY={1}
    transition={richMotion() ? { alpha: motion.fast, scale: motion.spring } : undefined} skipFocus>
    <text width={bubbleWidth} height={BUBBLE} lineHeight={BUBBLE} textAlign="center" contain="width" fontSize={type.caption}
      fontWeight={weight.semibold} color={color.lightInk}>{timecode(at)}</text>
  </view>
</View>
