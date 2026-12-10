<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script module lang="ts">
  const ROW = 64;
  const GAP = 16;

  /** The page's height under a quick menu's header. */
  export const SUBTITLE_TIMING_HEIGHT = ROW * 2 + GAP;
</script>

<script lang="ts">
  import { Column, Row } from "svelte-tv-native";
  import { STEP_REPEAT_MS } from "$listening";
  import { SUBTITLE_STEP_MS, subtitleTiming } from "$player";
  import Button from "$components/Button.svelte";
  import { type, weight } from "$theme";

  /**
   * Subtitle timing, a page of the subtitles menu (DESIGN.md, The player): Earlier
   * and Later either side of the shift, stepping on while OK is held, and Reset.
   */
  let { width, shift, onShift }: { width: number; shift: number; onShift: (ms: number) => void } = $props();

  const STEP_WIDTH = 184;
  let stepped = 0;
  const reads = $derived(subtitleTiming(shift));

  function step(direction: 1 | -1) {
    // A held OK repeats faster than the shift can be read.
    const now = performance.now();
    if (now - stepped < STEP_REPEAT_MS) return;
    stepped = now;
    onShift(shift + direction * SUBTITLE_STEP_MS);
  }
</script>

<Column {width} height={SUBTITLE_TIMING_HEIGHT} gap={GAP} scroll="none">
  <Row {width} height={ROW} gap={0} scroll="none">
    <Button label="Earlier" icon="minus" iconSize={26} width={STEP_WIDTH} height={ROW} repeats autofocus announce={`Earlier, ${reads}`} onPress={() => step(-1)} />
    <view width={width - STEP_WIDTH * 2} height={ROW} skipFocus>
      <text width={width - STEP_WIDTH * 2} height={ROW} lineHeight={ROW} contain="width" maxLines={1} textAlign="center"
        fontSize={type.caption} fontWeight={weight.semibold}>{reads}</text>
    </view>
    <Button label="Later" icon="plus" iconSize={26} width={STEP_WIDTH} height={ROW} repeats announce={`Later, ${reads}`} onPress={() => step(1)} />
  </Row>
  <Row {width} height={ROW} scroll="none">
    <Button label="Reset" icon="arrow-counter-clockwise" height={ROW} disabled={shift === 0} onPress={() => onShift(0)} />
  </Row>
</Column>
