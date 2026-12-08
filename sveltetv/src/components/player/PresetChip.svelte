<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import Chip from "$components/Chip.svelte";
  import { chip } from "$theme";

  /**
   * A preset a press picks: a filter chip (DESIGN.md, Chips and badges),
   * outlined at rest and in the accent while it's the one that applies. Focus
   * fills it white without changing its size, so a row of them never shifts.
   */
  let { label, chosen, onPress, autofocus = false }: { label: string; chosen: boolean; onPress: () => void; autofocus?: boolean } = $props();
  let focused = $state(false);
</script>

<view display="flex" flexDirection="row" height={chip.regular.line + 2 * chip.regular.insetY} {autofocus} announce={label}
  onFocusChanged={(has: boolean) => { focused = has; }}
  onEnter={(event: KeyboardEvent) => { if (!event?.repeat) onPress(); return true; }}>
  <Chip {label} size="regular" look={chosen ? "fill" : "outline"} tone={chosen ? "progress" : "neutral"} {focused} />
</view>
