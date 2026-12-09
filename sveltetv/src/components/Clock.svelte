<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { timeOfDay, wallClock } from "$lib/clock.svelte.js";
  import { color, GUTTER, motion, richMotion, SCREEN, weight } from "$theme";

  /** The time, in the top right corner of the pages under the navigation. */
  let { shown = true }: { shown?: boolean } = $props();
  const WIDTH = 240;
  const fade = { alpha: motion.out };
</script>

<text x={SCREEN.width - GUTTER - WIDTH} y={44} width={WIDTH} height={44} lineHeight={44} contain="width" maxLines={1} textAlign="right"
  fontSize={32} fontWeight={weight.semibold} color={color.text} alpha={shown ? 1 : 0} transition={richMotion() ? fade : undefined}
  skipFocus>{timeOfDay(wallClock())}</text>
