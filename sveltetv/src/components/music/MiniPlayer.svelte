<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts" module>
  export const MINI_WIDTH = 520;
</script>

<script lang="ts">
  import { sized } from "$lib/images.js";
  import { coverOf, music } from "$lib/music/engine.svelte.js";
  import ScriptText from "$components/ScriptText.svelte";
  import { color, motion, radius, richMotion, type, weight } from "$theme";
  import Crossfade from "./Crossfade.svelte";
  import EqGlyph from "./EqGlyph.svelte";

  /**
   * Playing music shown wherever the listener is (DESIGN.md Music): the
   * cover with the equalizer bars, title and artist, and a hairline that
   * fills as the track plays, beside the clock. It's the TV's mini player
   * for looking at; the navigation's first entry is the one to press, and the
   * remote's media keys work from anywhere.
   */
  let { x, y, shown = true }: { x: number; y: number; shown?: boolean } = $props();
  const ART = 56;
  const track = $derived(music.current?.track ?? null);
  const cover = $derived(coverOf(track));
  const visible = $derived(shown && !!track && !music.expanded);
  const fraction = $derived(music.durationMs ? Math.min(1, music.positionMs / music.durationMs) : 0);
  const TEXT = MINI_WIDTH - ART - 16;
</script>

<view {x} {y} width={MINI_WIDTH} height={ART + 8} alpha={visible ? 1 : 0} transition={richMotion() ? { alpha: motion.out } : undefined} skipFocus>
  {#if track}
    <view width={ART} height={ART} borderRadius={radius.xs} color={color.surface2}>
      <Crossfade src={cover ? sized(cover, ART, ART) : null} width={ART} height={ART} borderRadius={radius.xs} />
      <view width={ART} height={ART} borderRadius={radius.xs} color={0x00000080} />
      <!-- Still bars: moving ones would redraw every page each frame for as long as music plays. -->
      <EqGlyph x={(ART - 26) / 2} y={(ART - 26) / 2} size={26} playing={false} />
    </view>
    <ScriptText x={ART + 16} y={2} width={TEXT} text={track.title} fontSize={type.caption} fontWeight={weight.semibold} />
    <ScriptText x={ART + 16} y={32} width={TEXT} text={track.musicTrack?.artistCredit ?? ""} fontSize={20} color={color.text2} />
    <view x={ART + 16} y={ART + 4} width={TEXT} height={3} borderRadius={2} color={color.surface3}>
      <!-- Whole pixels: a redraw only when the hairline visibly moves. -->
      <view width={Math.round(TEXT * fraction)} height={3} borderRadius={2} color={color.accent} />
    </view>
  {/if}
</view>
