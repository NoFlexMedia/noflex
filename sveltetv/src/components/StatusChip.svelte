<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<script lang="ts">
  import { reportChip, requestChip } from "$status";
  import Chip from "$components/Chip.svelte";

  /**
   * Where a request (`request`) or a problem report (`report`, its status)
   * is, in the words every client uses. Compact shows the short label and
   * announces the full one.
   */
  let { request, report, size = "compact", solid = false, onLight = false, maxWidth, x, y }: {
    request?: { status: string; progress?: number | null }; report?: string; size?: "compact" | "regular";
    solid?: boolean; onLight?: boolean; maxWidth?: number; x?: number; y?: number;
  } = $props();
  const shown = $derived(request ? requestChip(request) : reportChip(report ?? ""));
</script>

<Chip label={size === "compact" ? shown.short : shown.label} fullLabel={shown.label} tone={shown.tone} icon={shown.icon}
  progress={shown.progress} {size} {solid} {onLight} {maxWidth} {x} {y} />
